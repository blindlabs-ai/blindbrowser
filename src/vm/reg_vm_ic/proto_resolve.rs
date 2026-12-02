use crate::constants::vm_sentinels::{
    CLS_ELEMENT, CLS_WEBSOCKET,
    SENTINEL_PROTO, SLOT_HIGH_BIT, SLOT_LEN_MASK, SLOT_TAG_MASK,
};
use crate::constants::webapi::FN_METHODS;
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, ProtoTier, SymId};
use crate::reg_vm::{BuiltInProtoKind, NativeFn, RegVm};
use crate::zero_js_ast::JsTrap;

impl RegVm {
    pub(crate) fn lookup_window_proto_prop(&mut self, sym: SymId, mut doc: Option<&mut Document>) -> Result<Option<JsWord>, JsTrap> {
        let Some(cid) = self
            .syms
            .get("Window")
            .and_then(|s| self.globals.get(&s))
            .and_then(|w| w.as_class_id())
        else {
            return Ok(None);
        };
        let key = SLOT_HIGH_BIT | (cid & SLOT_LEN_MASK);
        let mut cur = self.builtin_protos.get(&key).copied();
        let recv = JsWord::from_host(HostBuiltin::Window);
        for _ in 0..8 {
            let Some(poid) = cur else {
                break;
            };
            if !self.accessors.is_empty() {
                if let Some(v) = self.try_get_accessor_prop(recv, poid, sym, doc.as_deref_mut())? {
                    return Ok(Some(v));
                }
            }
            let Some(po) = self.objects.get(poid as usize) else {
                break;
            };
            if let Some(slot) = self.shapes.lookup(po.shape, sym) {
                return Ok(Some(po.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED)));
            }
            cur = po.proto;
        }
        Ok(None)
    }

    pub(crate) fn is_allowed_user_proto_target(&self, val: JsWord) -> bool {
        let mut cur = val.as_obj_id();
        for _ in 0..8 {
            let Some(oid) = cur else {
                return false;
            };
            let Some(o) = self.objects.get(oid as usize) else {
                return false;
            };
            if o.is_user_proto || o.proto_tier == ProtoTier::WebIdlIface {
                return true;
            }
            cur = o.proto;
        }
        false
    }

    pub(crate) fn is_allowed_user_proto_obj(&self, val: JsWord) -> bool {
        if val == JsWord::NULL {
            return true;
        }
        if val.as_host() == Some(HostBuiltin::Window) {
            return false;
        }
        val.as_obj_id().is_some_and(|oid| {
            !self.proxy_targets.contains_key(&oid) && self.objects.get(oid as usize).is_some()
        })
    }

    pub(crate) fn can_write_user_proto(&self, obj: JsWord, val: JsWord) -> bool {
        if obj.as_host() == Some(HostBuiltin::Window) {
            return false;
        }
        if self.user_ctor_key(obj).is_some() && self.is_allowed_super_ctor_proto(val) {
            return true;
        }
        if obj.as_elem_id().is_some() && self.is_allowed_user_proto_target(val) {
            return true;
        }
        let is_web_wrapper = obj.as_obj_id().is_some_and(|oid| {
            self.objects
                .get(oid as usize)
                .and_then(|o| o.class_id)
                .is_some_and(|cid| self.is_user_class(JsWord::from_class_id(cid)).is_none())
        });
        if is_web_wrapper {
            return self.is_allowed_user_proto_target(val);
        }
        let is_mutable_user_obj = obj.as_obj_id().is_some_and(|oid| {
            !self.proxy_targets.contains_key(&oid)
                && !self.is_intrinsic_proto(oid as usize)
                && self.objects.get(oid as usize).is_some_and(|o| {
                    o.proto_tier == ProtoTier::UserCtor && !o.sealed_proto && !o.frozen
                })
        });
        is_mutable_user_obj
            && (self.is_allowed_user_proto_obj(val) || self.is_allowed_user_proto_target(val))
    }

    pub(crate) fn try_write_user_ctor_super_proto(&mut self, obj: JsWord, val: JsWord) -> Result<bool, JsTrap> {
        if !self.can_write_user_proto(obj, val) {
            return Ok(false);
        }
        if let Some(eid) = obj.as_elem_id() {
            let sym = self.syms.intern(SENTINEL_PROTO);
            let oid = self.ensure_elem_expando_oid(eid)?;
            self.write_obj_slot_sym_raw(oid, sym, val)?;
            return Ok(true);
        }
        let Some(target_oid) = (if let Some(oid) = obj.as_obj_id() {
            Some(oid)
        } else {
            self.ensure_callable_props_oid(obj)?
        }) else {
            return Ok(false);
        };
        let proto_oid = if val == JsWord::NULL {
            None
        } else if let Some(poid) = val.as_obj_id() {
            Some(poid)
        } else {
            self.ensure_callable_props_oid(val)?
        };
        let mut cur = proto_oid;
        for _ in 0..64 {
            let Some(coid) = cur else { break; };
            if coid == target_oid {
                return Err(JsTrap::TypeError("Cyclic __proto__ value".to_string()));
            }
            cur = self.objects.get(coid as usize).and_then(|o| o.proto);
        }
        if let Some(o) = self.objects.get_mut(target_oid as usize) {
            o.proto = proto_oid;
        }
        self.set_obj_prop_name(JsWord::from_obj_id(target_oid), SENTINEL_PROTO, val)?;
        Ok(true)
    }

    fn builtin_proto_info(&self, obj: JsWord) -> Option<(u32, BuiltInProtoKind)> {
        if let Some(h) = obj.as_host() {
            let kind = match h {
                HostBuiltin::Object => BuiltInProtoKind::Object,
                HostBuiltin::Array => BuiltInProtoKind::Array,
                HostBuiltin::Promise => BuiltInProtoKind::Promise,
                HostBuiltin::MapCtor => BuiltInProtoKind::Map,
                HostBuiltin::SetCtor => BuiltInProtoKind::Set,
                HostBuiltin::Uint8ArrayCtor => BuiltInProtoKind::Uint8Array,
                HostBuiltin::Document => BuiltInProtoKind::Document,
                _ => return None,
            };
            return Some((0x4000_0000 | (h as u32), kind));
        }
        if let Some(nid) = obj.as_nat_id() {
            let kind = match self.native_fns.get(nid as usize)? {
                NativeFn::DateCtor => BuiltInProtoKind::Date,
                NativeFn::FunctionCtor => BuiltInProtoKind::Function,
                NativeFn::ErrorCtor(_) => BuiltInProtoKind::Error,
                NativeFn::ImageCtor => BuiltInProtoKind::Object,
                NativeFn::RegExpCtor => BuiltInProtoKind::RegExp,
                NativeFn::StringCtor => BuiltInProtoKind::String,
                NativeFn::NumberCtor => BuiltInProtoKind::Number,
                NativeFn::BooleanCtor => BuiltInProtoKind::Boolean,
                NativeFn::BigIntCtor => BuiltInProtoKind::BigInt,
                NativeFn::SymbolCtor => BuiltInProtoKind::Symbol,
                _ => return None,
            };
            return Some((nid & SLOT_LEN_MASK, kind));
        }
        if let Some(cid) = obj.as_class_id() {
            if self.is_user_class(obj).is_none() {
                return Some((SLOT_HIGH_BIT | (cid & SLOT_LEN_MASK), BuiltInProtoKind::WebClass(cid)));
            }
        }
        if let Some(fid) = obj.as_func_id() {
            if (fid as usize) < self.builtin_closure_count {
                return Some((SLOT_TAG_MASK | (fid & SLOT_LEN_MASK), BuiltInProtoKind::Function));
            }
        }
        None
    }

    fn decode_builtin_ctor_key(key: u32) -> Option<JsWord> {
        let tag = key & SLOT_TAG_MASK;
        let idx = key & SLOT_LEN_MASK;
        match tag {
            0x0000_0000 => Some(JsWord::from_nat_id(idx)),
            0x4000_0000 => HostBuiltin::from_u32(idx & 0xFF).map(JsWord::from_host),
            SLOT_HIGH_BIT => Some(JsWord::from_class_id(idx)),
            SLOT_TAG_MASK => Some(JsWord::from_func_id(idx)),
            _ => None,
        }
    }

    pub(crate) fn get_user_fn_proto_oid_ro(&self, obj: JsWord) -> Option<u32> {
        let key = self.user_ctor_key(obj)?;
        self.user_protos.get(&key).and_then(|w| w.as_obj_id())
    }

    pub(crate) fn get_or_create_user_proto(&mut self, obj: JsWord) -> Result<Option<JsWord>, JsTrap> {
        self.get_or_create_user_proto_depth(obj, 0)
    }

    fn get_or_create_user_proto_depth(&mut self, obj: JsWord, depth: usize) -> Result<Option<JsWord>, JsTrap> {
        let Some(key) = self.user_ctor_key(obj) else {
            return Ok(None);
        };
        if let Some(&w) = self.user_protos.get(&key) {
            return Ok(Some(w));
        }
        let parent_proto = if depth >= 64 {
            None
        } else if let Some(pw) = self.is_user_class(obj).and_then(|cid| self.resolve_parent_word(cid)) {
            if pw == JsWord::NULL {
                None
            } else {
                let target_pw = self.unwrap_bound_target_ro(pw);
                match self.resolve_proto_prop_mut_depth(target_pw, depth.saturating_add(1))?.and_then(|w| w.as_obj_id()) {
                    Some(oid) => Some(oid),
                    None => self
                        .resolve_proto_prop_mut_depth(JsWord::from_host(HostBuiltin::Object), depth.saturating_add(1))?
                        .and_then(|w| w.as_obj_id()),
                }
            }
        } else {
            self.resolve_proto_prop_mut_depth(JsWord::from_host(HostBuiltin::Object), depth.saturating_add(1))?
                .and_then(|w| w.as_obj_id())
        };
        let proto_w = self.alloc_obj_with_proto(None, parent_proto, false, true)?;
        if let Some(poid) = proto_w.as_obj_id() {
            let ctor_sym = self.syms.intern("constructor");
            self.set_obj_slot_sym(poid, ctor_sym, obj)?;
            self.set_prop_flags(poid, ctor_sym, 2);
            self.user_proto_owner.insert(poid, key);
        }
        self.user_protos.insert(key, proto_w);
        Ok(Some(proto_w))
    }

    pub(crate) fn resolve_proto_prop_mut(&mut self, obj: JsWord) -> Result<Option<JsWord>, JsTrap> {
        self.resolve_proto_prop_mut_depth(obj, 0)
    }

    fn resolve_proto_prop_mut_depth(&mut self, obj: JsWord, depth: usize) -> Result<Option<JsWord>, JsTrap> {
        if self.user_ctor_key(obj).is_some() {
            return self.get_or_create_user_proto_depth(obj, depth);
        }
        let Some((key, kind)) = self.builtin_proto_info(obj) else {
            return Ok(None);
        };
        if let Some(&oid) = self.builtin_protos.get(&key) {
            return Ok(Some(JsWord::from_obj_id(oid)));
        }
        let parent_proto = if kind == BuiltInProtoKind::Object || depth >= 64 {
            None
        } else if let BuiltInProtoKind::WebClass(cid) = kind {
            if let Some(pw) = self.resolve_parent_word(cid) {
                let target_pw = self.unwrap_bound_target_ro(pw);
                match self.resolve_proto_prop_mut_depth(target_pw, depth.saturating_add(1))?.and_then(|w| w.as_obj_id()) {
                    Some(oid) => Some(oid),
                    None => self.resolve_proto_prop_mut_depth(JsWord::from_host(HostBuiltin::Object), depth.saturating_add(1))?
                        .and_then(|w| w.as_obj_id()),
                }
            } else {
                self.resolve_proto_prop_mut_depth(JsWord::from_host(HostBuiltin::Object), depth.saturating_add(1))?
                    .and_then(|w| w.as_obj_id())
            }
        } else if kind == BuiltInProtoKind::Document {
            if let Some(nw) = self.syms.get("Node").and_then(|s| self.globals.get(&s).copied()) {
                match self.resolve_proto_prop_mut_depth(nw, depth.saturating_add(1))?.and_then(|w| w.as_obj_id()) {
                    Some(oid) => Some(oid),
                    None => self.resolve_proto_prop_mut_depth(JsWord::from_host(HostBuiltin::Object), depth.saturating_add(1))?
                        .and_then(|w| w.as_obj_id()),
                }
            } else {
                self.resolve_proto_prop_mut_depth(JsWord::from_host(HostBuiltin::Object), depth.saturating_add(1))?
                    .and_then(|w| w.as_obj_id())
            }
        } else {
            self.resolve_proto_prop_mut_depth(JsWord::from_host(HostBuiltin::Object), depth.saturating_add(1))?
                .and_then(|w| w.as_obj_id())
        };
        let proto_tier = match kind {
            BuiltInProtoKind::Document => ProtoTier::WebIdlIface,
            BuiltInProtoKind::WebClass(cid) => {
                let is_locked_ws = self
                    .classes
                    .get(cid as usize)
                    .is_some_and(|c| self.syms.resolve(c.name) == CLS_WEBSOCKET);
                if is_locked_ws {
                    ProtoTier::PrimordialCore
                } else {
                    ProtoTier::WebIdlIface
                }
            }
            _ => ProtoTier::PrimordialCore,
        };
        let proto_w = self.alloc_obj_with_proto(None, parent_proto, true, false)?;
        let Some(oid) = proto_w.as_obj_id() else {
            return Ok(None);
        };
        if let Some(o) = self.objects.get_mut(oid as usize) {
            o.proto_tier = proto_tier;
            o.frozen = proto_tier == ProtoTier::PrimordialCore;
        }
        self.builtin_protos.insert(key, oid);
        self.builtin_proto_kinds.insert(oid, kind);
        if proto_tier == ProtoTier::PrimordialCore {
            self.intrinsic_proto_oids.insert(oid);
        }
        Ok(Some(proto_w))
    }

    pub(crate) fn write_user_ctor_prototype(&mut self, obj: JsWord, val: JsWord) -> Result<bool, JsTrap> {
        let Some(key) = self.user_ctor_key(obj) else {
            return Ok(false);
        };
        if let Some(oid) = self.get_callable_props_oid(obj) {
            if let Some(sym) = self.syms.get("prototype") {
                if !self.is_prop_writable(oid, sym) {
                    return Ok(true);
                }
            }
        }
        if let Some(poid) = val.as_obj_id() {
            if let Some(o) = self.objects.get_mut(poid as usize) {
                if !o.sealed_proto {
                    o.is_user_proto = true;
                }
            }
            self.user_proto_owner.insert(poid, key);
        }
        self.user_protos.insert(key, val);
        Ok(true)
    }

    fn builtin_proto_method_name(kind: BuiltInProtoKind, name: &str) -> Option<(BuiltInProtoKind, &'static str)> {
        let name = crate::reg_intrinsics::normalize_builtin_method_name(name);
        const OBJECT_METHODS: &[&str] = &[
            "hasOwnProperty", "toString", "valueOf", "isPrototypeOf", "propertyIsEnumerable",
        ];
        const ARRAY_METHODS: &[&str] = &[
            "slice", "splice", "join", "filter", "map", "reduce", "reduceRight", "forEach",
            "indexOf", "lastIndexOf", "includes", "push", "pop", "shift", "unshift", "concat",
            "reverse", "sort", "find", "findIndex", "findLast", "findLastIndex",
            "toSorted", "toReversed", "toSpliced", "with",
            "some", "every", "flat", "flatMap", "at",
            "keys", "values", "entries", "fill", "copyWithin", "toString", "Symbol(Symbol.iterator)",
        ];
        const STRING_METHODS: &[&str] = &[
            "slice", "substring", "substr", "split", "trim", "trimStart", "trimEnd",
            "trimLeft", "trimRight", "toLowerCase", "toUpperCase",
            "toLocaleLowerCase", "toLocaleUpperCase", "indexOf", "lastIndexOf",
            "includes", "replace", "replaceAll", "match", "matchAll", "search", "charAt",
            "charCodeAt", "codePointAt", "startsWith", "endsWith", "padStart", "padEnd",
            "repeat", "concat", "localeCompare", "normalize", "at", "Symbol(Symbol.iterator)",
        ];
        const FUNCTION_METHODS: &[&str] = FN_METHODS;
        const REGEXP_METHODS: &[&str] = &["test", "exec", "toString"];
        const PROMISE_METHODS: &[&str] = &["then", "catch", "finally"];
        const MAP_METHODS: &[&str] = &[
            "get", "set", "has", "delete", "clear", "forEach", "keys", "values", "entries",
            "Symbol(Symbol.iterator)",
        ];
        const SET_METHODS: &[&str] = &[
            "add", "has", "delete", "clear", "forEach", "keys", "values", "entries",
            "union", "intersection", "difference", "symmetricDifference",
            "isSubsetOf", "isSupersetOf", "isDisjointFrom",
            "Symbol(Symbol.iterator)",
        ];
        const SYMBOL_METHODS: &[&str] = &["toString", "valueOf", "description"];
        const U8A_METHODS: &[&str] = &[
            "slice", "subarray", "set", "fill", "forEach", "map", "filter", "reduce",
            "indexOf", "includes", "join", "Symbol(Symbol.iterator)",
        ];
        const DATE_METHODS: &[&str] = &[
            "getTime", "setTime", "getTimezoneOffset", "toISOString", "toUTCString",
            "toGMTString", "toDateString", "toTimeString", "toJSON", "toString", "valueOf",
            "getFullYear", "getMonth", "getDate", "getDay", "getHours", "getMinutes",
            "getSeconds", "getMilliseconds", "getUTCFullYear", "getUTCMonth", "getUTCDate",
            "getUTCDay", "getUTCHours", "getUTCMinutes", "getUTCSeconds", "getUTCMilliseconds",
            "setMilliseconds", "setSeconds", "setMinutes", "setHours", "setDate", "setMonth",
            "setFullYear", "setYear", "setUTCMilliseconds", "setUTCSeconds", "setUTCMinutes",
            "setUTCHours", "setUTCDate", "setUTCMonth", "setUTCFullYear",
        ];
        const NUMBER_METHODS: &[&str] = &["toFixed", "toPrecision", "toExponential", "toString", "valueOf"];
        const BOOLEAN_METHODS: &[&str] = &["toString", "valueOf"];
        const BIGINT_METHODS: &[&str] = &["toString", "valueOf", "toLocaleString"];
        const ERROR_METHODS: &[&str] = &["toString"];
        const DOC_METHODS: &[&str] = &[
            "querySelector", "querySelectorAll", "getElementById",
            "getElementsByTagName", "getElementsByClassName",
            "createElement", "createTextNode",
        ];
        let table: &[&str] = match kind {
            BuiltInProtoKind::Object | BuiltInProtoKind::WebClass(_) => OBJECT_METHODS,
            BuiltInProtoKind::Array => ARRAY_METHODS,
            BuiltInProtoKind::String => STRING_METHODS,
            BuiltInProtoKind::Function => FUNCTION_METHODS,
            BuiltInProtoKind::RegExp => REGEXP_METHODS,
            BuiltInProtoKind::Promise => PROMISE_METHODS,
            BuiltInProtoKind::Map => MAP_METHODS,
            BuiltInProtoKind::Set => SET_METHODS,
            BuiltInProtoKind::Symbol => SYMBOL_METHODS,
            BuiltInProtoKind::Uint8Array => U8A_METHODS,
            BuiltInProtoKind::Date => DATE_METHODS,
            BuiltInProtoKind::Number => NUMBER_METHODS,
            BuiltInProtoKind::Boolean => BOOLEAN_METHODS,
            BuiltInProtoKind::BigInt => BIGINT_METHODS,
            BuiltInProtoKind::Error => ERROR_METHODS,
            BuiltInProtoKind::Document => DOC_METHODS,
        };
        if let Some(&m) = table.iter().find(|&&m| m == name) {
            return Some((kind, m));
        }
        if kind != BuiltInProtoKind::Object {
            if let Some(&m) = OBJECT_METHODS.iter().find(|&&m| m == name) {
                return Some((BuiltInProtoKind::Object, m));
            }
        }
        None
    }

    pub(crate) fn get_builtin_proto_method_mut(
        &mut self,
        oid: u32,
        name: &str,
    ) -> Result<Option<JsWord>, JsTrap> {
        let Some(&kind) = self.builtin_proto_kinds.get(&oid) else {
            return Ok(None);
        };
        if name == "constructor" {
            let ctor = self
                .builtin_protos
                .iter()
                .find_map(|(&k, &poid)| (poid == oid).then_some(k))
                .and_then(Self::decode_builtin_ctor_key);
            return Ok(ctor);
        }
        if let Some(sym) = self.syms.get(name) {
            if let Some(o) = self.objects.get(oid as usize) {
                if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                    return Ok(o.slots.get(usize::from(slot)).copied());
                }
            }
        }
        if let BuiltInProtoKind::WebClass(cid) = kind {
            let sym = self.syms.intern(name);
            if let Some(pid) = self.lookup_class_method(cid, sym) {
                let fw = self.alloc_method_closure(pid)?;
                self.set_sealed_proto_slot(oid, sym, fw)?;
                return Ok(Some(fw));
            }
            let web_method =
                crate::reg_intrinsics::reg_webapi::webapi_class_method_name(self, cid, name)
                    .or_else(|| {
                        let is_elem = self
                            .classes
                            .get(cid as usize)
                            .is_some_and(|c| self.syms.resolve(c.name) == CLS_ELEMENT);
                        is_elem
                            .then(|| crate::webapi::webapi_elem::elem_ns_method_name(name))
                            .flatten()
                    });
            if let Some(static_name) = web_method {
                let fn_w = self.alloc_native(NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::WebClass(cid),
                    method: static_name,
                })?;
                let cache_sym = self.syms.intern(static_name);
                self.set_sealed_proto_slot(oid, cache_sym, fn_w)?;
                return Ok(Some(fn_w));
            }
        }
        let Some((eff_kind, static_name)) = Self::builtin_proto_method_name(kind, name) else {
            return Ok(None);
        };
        if static_name != name {
            if let Some(sym) = self.syms.get(static_name) {
                if let Some(o) = self.objects.get(oid as usize) {
                    if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                        return Ok(o.slots.get(usize::from(slot)).copied());
                    }
                }
            }
        }
        let fn_w = self.alloc_native(NativeFn::ProtoTearOff {
            kind: eff_kind,
            method: static_name,
        })?;
        if !(eff_kind == BuiltInProtoKind::Symbol && static_name == "description") {
            let sym = self.syms.intern(static_name);
            self.set_sealed_proto_slot(oid, sym, fn_w)?;
        }
        Ok(Some(fn_w))
    }
}
