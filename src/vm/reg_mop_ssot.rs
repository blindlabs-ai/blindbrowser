//! Single Source of Truth (SSOT) for ECMA-262 intrinsic Meta-Object Protocol (MOP)
//! own-property existence, property descriptors, `in` / `Reflect.has` projection,
//! and brand-checked prototype getter tearoffs.

use crate::constants::vm_sentinels::{PREFIX_GET, PREFIX_SET, SENTINEL_CHAR};
use crate::constants::webapi::{CLS_ARRAY_BUFFER, CLS_DATA_VIEW, CLS_WINDOW, KEY_KIND};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_mop::PropDescKind;
use crate::reg_vm::{BuiltInProtoKind, NativeFn, RegVm};
use crate::zero_js_ast::JsTrap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SealedProtoOwnPropKind {
    CachedSlot,
    Constructor,
    GetterAccessor(BuiltInProtoKind, &'static str),
    BuiltinMethod,
    WebClassMember(u32),
}

const REGEXP_PROTO_GETTERS: [&str; 8] = [
    "source",
    "flags",
    "global",
    "ignoreCase",
    "multiline",
    "dotAll",
    "sticky",
    "unicode",
];

const DATA_VIEW_PROTO_GETTERS: [&str; 3] = ["buffer", "byteLength", "byteOffset"];

const TYPED_ARRAY_PROTO_GETTERS: [&str; 5] = [
    "buffer",
    "byteLength",
    "byteOffset",
    "length",
    "Symbol(Symbol.toStringTag)",
];

fn static_regexp_getter_name(prop: &str) -> Option<&'static str> {
    REGEXP_PROTO_GETTERS.iter().copied().find(|&g| g == prop)
}

fn static_dataview_getter_name(prop: &str) -> Option<&'static str> {
    DATA_VIEW_PROTO_GETTERS.iter().copied().find(|&g| g == prop)
}

fn static_typed_array_getter_name(prop: &str) -> Option<&'static str> {
    let norm = crate::reg_intrinsics::normalize_builtin_method_name(prop);
    TYPED_ARRAY_PROTO_GETTERS.iter().copied().find(|&g| g == norm)
}

fn is_weak_collection_tag(name: &str) -> bool {
    matches!(name, "\x01WeakMap" | "\x01WeakSet" | "\x01WeakRef")
}

impl RegVm {
    fn is_cached_obj_fallback_slot(&self, oid: u32, proto_kind: Option<BuiltInProtoKind>, prop: &str) -> bool {
        proto_kind.is_some_and(|k| k != BuiltInProtoKind::Object)
            && matches!(
                self.get_obj_prop_by_name(oid, prop)
                    .and_then(|w| w.as_nat_id())
                    .and_then(|nid| self.native_fns.get(nid as usize)),
                Some(NativeFn::ProtoTearOff { kind: BuiltInProtoKind::Object, .. })
            )
    }

    /// Canonical SSOT classifying whether `prop` is an own property on sealed prototype `oid`.
    pub(crate) fn sealed_proto_own_prop_kind(
        &mut self,
        oid: u32,
        prop: &str,
    ) -> Result<Option<SealedProtoOwnPropKind>, JsTrap> {
        if prop.starts_with(SENTINEL_CHAR) {
            return Ok(None);
        }
        let is_sealed = self.objects.get(oid as usize).is_some_and(|o| o.sealed_proto);
        let proto_kind = is_sealed
            .then(|| self.builtin_proto_kinds.get(&oid).copied())
            .flatten();
        if let Some(BuiltInProtoKind::WebClass(cid)) = proto_kind {
            crate::webapi::webidl_nonnode_proto::ensure_webidl_iface_proto(self, cid, oid)?;
        }
        if let Some(sym) = self.syms.get(prop) {
            if !self.accessors.is_empty() && self.get_accessor(oid, sym).is_some() {
                return Ok(Some(SealedProtoOwnPropKind::CachedSlot));
            }
            if self
                .objects
                .get(oid as usize)
                .is_some_and(|o| self.shapes.lookup(o.shape, sym).is_some())
                && !self.is_cached_obj_fallback_slot(oid, proto_kind, prop)
            {
                return Ok(Some(SealedProtoOwnPropKind::CachedSlot));
            }
        }
        if self.syms.get(prop).is_some_and(|s| self.user_proto_method_pid(oid, s).is_some())
            || self.syms.get(&format!("{PREFIX_GET}{prop}")).is_some_and(|s| self.user_proto_method_pid(oid, s).is_some())
            || self.syms.get(&format!("{PREFIX_SET}{prop}")).is_some_and(|s| self.user_proto_method_pid(oid, s).is_some())
        {
            return Ok(Some(SealedProtoOwnPropKind::CachedSlot));
        }
        let Some(kind) = proto_kind else {
            return Ok(None);
        };
        if prop == "constructor"
            && (kind != BuiltInProtoKind::Object || self.builtin_protos.values().any(|&p| p == oid))
        {
            return Ok(Some(SealedProtoOwnPropKind::Constructor));
        }
        match kind {
            BuiltInProtoKind::WebClass(cid) => {
                let cls_name = self.classes.get(cid as usize).map(|c| self.syms.resolve(c.name));
                if cls_name == Some(CLS_ARRAY_BUFFER) && prop == "byteLength" {
                    return Ok(Some(SealedProtoOwnPropKind::GetterAccessor(kind, "byteLength")));
                }
                if cls_name == Some(CLS_DATA_VIEW) {
                    if let Some(g) = static_dataview_getter_name(prop) {
                        return Ok(Some(SealedProtoOwnPropKind::GetterAccessor(kind, g)));
                    }
                }
                if cls_name.is_some_and(Self::is_typed_array_class_name) {
                    return Ok(None);
                }
                let norm = crate::reg_intrinsics::normalize_builtin_method_name(prop);
                if cls_name.is_some_and(is_weak_collection_tag) && norm == "Symbol(Symbol.toStringTag)" {
                    return Ok(Some(SealedProtoOwnPropKind::BuiltinMethod));
                }
                if crate::webapi::webidl_nonnode_proto::webidl_proto_has_own_prop(self, cid, prop)
                    || crate::reg_intrinsics::reg_webapi::webapi_class_method_name(self, cid, prop).is_some()
                {
                    return Ok(Some(SealedProtoOwnPropKind::WebClassMember(cid)));
                }
                Ok(None)
            }
            BuiltInProtoKind::Object => Ok(crate::reg_intrinsics_std::is_object_proto_method(prop)
                .then_some(SealedProtoOwnPropKind::BuiltinMethod)),
            _ => {
                if matches!(kind, BuiltInProtoKind::Map | BuiltInProtoKind::Set) && prop == "size" {
                    return Ok(Some(SealedProtoOwnPropKind::GetterAccessor(kind, "size")));
                }
                if kind == BuiltInProtoKind::Symbol && prop == "description" {
                    return Ok(Some(SealedProtoOwnPropKind::GetterAccessor(kind, "description")));
                }
                if kind == BuiltInProtoKind::RegExp {
                    if let Some(g) = static_regexp_getter_name(prop) {
                        return Ok(Some(SealedProtoOwnPropKind::GetterAccessor(kind, g)));
                    }
                }
                if kind == BuiltInProtoKind::TypedArray {
                    if let Some(g) = static_typed_array_getter_name(prop) {
                        return Ok(Some(SealedProtoOwnPropKind::GetterAccessor(kind, g)));
                    }
                }
                if Self::builtin_proto_method_name(kind, prop)
                    .is_some_and(|(eff_kind, _)| eff_kind == kind)
                {
                    return Ok(Some(SealedProtoOwnPropKind::BuiltinMethod));
                }
                let norm = crate::reg_intrinsics::normalize_builtin_method_name(prop);
                if matches!(norm, "Symbol(Symbol.toStringTag)" | "Symbol(Symbol.unscopables)")
                    && self.get_builtin_proto_method_mut(oid, prop)?.is_some()
                {
                    return Ok(Some(SealedProtoOwnPropKind::BuiltinMethod));
                }
                Ok(None)
            }
        }
    }

    pub(crate) fn user_fn_has_own_prototype(&self, target: JsWord) -> bool {
        let Some(fid) = self.is_user_closure(target) else {
            return false;
        };
        self.closures
            .get(fid as usize)
            .and_then(|c| self.protos.get(c.proto_id as usize))
            .is_some_and(|p| {
                !p.code.is_arrow
                    && p.code.owner_class.is_none()
                    && (!p.code.is_async || p.code.is_generator)
            })
    }

    fn unwrap_bound_fn_chain(&self, target: JsWord) -> (usize, JsWord) {
        let mut cur = target;
        let mut depth = 0usize;
        for _ in 0..8 {
            if let Some(nid) = cur.as_nat_id() {
                if let Some(NativeFn::BoundFn { func, .. }) = self.native_fns.get(nid as usize) {
                    depth += 1;
                    cur = *func;
                    continue;
                }
            }
            break;
        }
        (depth, cur)
    }

    pub(crate) fn own_fn_has_name(&self, target: JsWord) -> bool {
        if self.fn_name_str(target).is_some() {
            return true;
        }
        let (bound_depth, base_w) = self.unwrap_bound_fn_chain(target);
        if let Some(fid) = base_w.as_func_id() {
            return self
                .closures
                .get(fid as usize)
                .and_then(|cl| self.protos.get(cl.proto_id as usize))
                .is_some();
        }
        bound_depth > 0 && self.fn_name_str(base_w).is_some()
    }

    pub(crate) fn own_fn_name_str(&self, target: JsWord) -> Option<String> {
        if let Some(name_s) = self.fn_name_str(target) {
            return Some(name_s);
        }
        let (bound_depth, base_w) = self.unwrap_bound_fn_chain(target);
        if let Some(fid) = base_w.as_func_id() {
            let cl = self.closures.get(fid as usize)?;
            let code = &self.protos.get(cl.proto_id as usize)?.code;
            let base = self.fn_name_str(base_w).unwrap_or_else(|| {
                code.fn_name
                    .map(|s| self.syms.resolve(s).to_string())
                    .unwrap_or_default()
            });
            return Some(format!("{}{base}", "bound ".repeat(bound_depth)));
        }
        if bound_depth > 0 {
            let base = self.fn_name_str(base_w)?;
            return Some(format!("{}{base}", "bound ".repeat(bound_depth)));
        }
        None
    }

    /// Canonical SSOT checking own virtual properties on built-in constructors, functions, and namespaces.
    pub(crate) fn callable_own_prop_exists(&self, target: JsWord, prop: &str) -> bool {
        if prop.starts_with(SENTINEL_CHAR) {
            return false;
        }
        if prop == "length" && self.fn_arity_length(target).is_some() {
            return true;
        }
        if prop == "name" && self.own_fn_has_name(target) {
            return true;
        }
        if prop == "prototype"
            && (self.is_builtin_ctor_with_prototype(target)
                || self.user_fn_has_own_prototype(target))
        {
            return true;
        }
        crate::reg_intrinsics::builtin_mop::builtin_has_own_prop(self, target, prop)
    }

    pub(crate) fn class_own_prop_exists(&mut self, cid: u32, prop: &str) -> bool {
        if prop == "name" {
            return true;
        }
        if prop == "prototype" && !crate::reg_intrinsics::reg_webapi::is_singleton_class(self, cid) {
            return true;
        }
        if crate::webapi::webidl_nonnode_proto::webidl_own_const(self, cid, prop).is_some()
            || crate::reg_intrinsics::builtin_mop::webapi_class_static_own_prop(self, cid, prop)
                .is_some()
        {
            return true;
        }
        let has_m = self
            .syms
            .get(prop)
            .is_some_and(|s| self.lookup_own_class_sym(cid, s, true).is_some());
        let has_g = self
            .syms
            .get(&format!("{PREFIX_GET}{prop}"))
            .is_some_and(|s| self.lookup_own_class_sym(cid, s, true).is_some());
        let has_s = self
            .syms
            .get(&format!("{PREFIX_SET}{prop}"))
            .is_some_and(|s| self.lookup_own_class_sym(cid, s, true).is_some());
        has_m || has_g || has_s
    }

    pub(crate) fn window_own_prop_exists(&self, prop: &str) -> bool {
        self.syms.get(prop).is_some_and(|sym| self.globals.contains_key(&sym))
            || super::reg_intrinsics_val::mop_webidl::is_window_own_host_prop(prop)
    }

    pub(crate) fn indexable_own_prop_ssot(
        &mut self,
        target: JsWord,
        prop: &str,
    ) -> Option<(JsWord, bool, bool)> {
        if let Some(aid) = target.as_arr_id() {
            let arr = self.arrays.get(aid as usize)?;
            if prop == "length" {
                return Some((JsWord::from_int(arr.len() as i32), true, false));
            }
            let idx = prop.parse::<usize>().ok()?;
            if self.is_array_hole(aid, idx) {
                return None;
            }
            let val = arr.get(idx).copied()?;
            return Some((val, true, true));
        }
        if let Some(sid) = target.as_str_id() {
            if self.sym_descs.contains_key(&sid) {
                return None;
            }
            if prop == "length" {
                if sid as usize >= self.strings.len() {
                    return None;
                }
                let (len, _) = self.str_utf16_meta(sid);
                return Some((JsWord::from_int(len as i32), false, false));
            }
            let idx = prop.parse::<usize>().ok()?;
            let (_, is_ascii) = self.str_utf16_meta(sid);
            let ch = self.strings.get(sid as usize).and_then(|s| {
                crate::reg_vm_ic::string_utf16::js_utf16_char_at_hint(s, is_ascii, idx)
            })?;
            return Some((self.alloc_str(ch.to_string()), false, false));
        }
        if let Some(uid) = target.as_u8a_id() {
            let u8a = self.u8arrays.get(uid as usize)?;
            if prop == "length" {
                return Some((JsWord::from_int(u8a.len() as i32), false, false));
            }
            let idx = prop.parse::<usize>().ok()?;
            let byte = *u8a.get(idx)?;
            return Some((JsWord::from_int(i32::from(byte)), true, true));
        }
        None
    }

    pub(crate) fn has_non_obj_own_prop_ssot(
        &mut self,
        this_val: JsWord,
        prop: &str,
    ) -> Result<bool, JsTrap> {
        if this_val.as_arr_id().is_some()
            || this_val.as_str_id().is_some_and(|sid| !self.sym_descs.contains_key(&sid))
            || this_val.as_u8a_id().is_some()
        {
            if self.indexable_own_prop_ssot(this_val, prop).is_some() {
                return Ok(true);
            }
            return Ok(self
                .get_callable_props_oid(this_val)
                .is_some_and(|o| self.obj_has_own_sym(o, prop)));
        }
        if this_val.as_host() == Some(HostBuiltin::Window) {
            return Ok(self.window_own_prop_exists(prop));
        }
        if self.callable_own_prop_exists(this_val, prop) {
            return Ok(true);
        }
        if let Some(oid) = self.get_callable_props_oid(this_val) {
            if self.obj_has_own_sym(oid, prop) {
                return Ok(true);
            }
            if this_val.as_class_id().is_none() {
                return Ok(false);
            }
        }
        if let Some(cid) = this_val.as_class_id() {
            return Ok(self.class_own_prop_exists(cid, prop));
        }
        if let Some(eid) = this_val.as_elem_id() {
            let has_exp = self
                .syms
                .get(prop)
                .is_some_and(|sym| self.get_elem_expando(eid, sym).is_some());
            if has_exp {
                return Ok(true);
            }
            return Ok(self
                .elem_expandos
                .get(&eid)
                .is_some_and(|&oid| self.obj_has_own_sym(oid, prop)));
        }
        Ok(false)
    }

    pub(crate) fn get_obj_own_prop_desc_ssot(
        &mut self,
        oid: u32,
        prop: &str,
    ) -> Result<JsWord, JsTrap> {
        let (frozen, sealed, sealed_proto) = self
            .objects
            .get(oid as usize)
            .map_or((false, false, false), |o| (o.frozen, o.sealed, o.sealed_proto));
        let proto_kind = sealed_proto
            .then(|| self.builtin_proto_kinds.get(&oid).copied())
            .flatten();
        if let Some(BuiltInProtoKind::WebClass(cid)) = proto_kind {
            crate::webapi::webidl_nonnode_proto::ensure_webidl_iface_proto(self, cid, oid)?;
        }
        let config = !frozen && !sealed;
        if let Some(sym) = self.syms.get(prop) {
            let flags = self.get_prop_flags(oid, sym);
            let enum_f = (flags & 2) == 0;
            let conf_f = config && (flags & 4) == 0;
            if let Some((g, s)) = self.get_accessor(oid, sym) {
                return self.build_prop_desc_word(PropDescKind::Accessor(g, s), enum_f, conf_f);
            }
            if !self.is_cached_obj_fallback_slot(oid, proto_kind, prop) {
                if let Some(val) = self
                    .objects
                    .get(oid as usize)
                    .and_then(|o| self.shapes.lookup(o.shape, sym).and_then(|sl| o.slots.get(usize::from(sl)).copied()))
                {
                    let writ_f = !frozen && (flags & 1) == 0;
                    return self.build_prop_desc_word(PropDescKind::Data(val, writ_f), enum_f, conf_f);
                }
            }
            if let Some(pid) = self.user_proto_method_pid(oid, sym) {
                let mw = self.alloc_method_closure(pid)?;
                return self.build_prop_desc_word(PropDescKind::Data(mw, !frozen), false, config);
            }
        }
        let g_pid = self
            .syms
            .get(&format!("{PREFIX_GET}{prop}"))
            .and_then(|s| self.user_proto_method_pid(oid, s));
        let s_pid = self
            .syms
            .get(&format!("{PREFIX_SET}{prop}"))
            .and_then(|s| self.user_proto_method_pid(oid, s));
        if g_pid.is_some() || s_pid.is_some() {
            return self.build_accessor_desc_from_pids_ssot(g_pid, s_pid, config);
        }
        let Some(kind) = self.sealed_proto_own_prop_kind(oid, prop)? else {
            return Ok(JsWord::UNDEFINED);
        };
        match kind {
            SealedProtoOwnPropKind::CachedSlot => Ok(JsWord::UNDEFINED),
            SealedProtoOwnPropKind::GetterAccessor(gkind, method) => {
                let getter = self.alloc_native(NativeFn::ProtoTearOff { kind: gkind, method })?;
                self.build_prop_desc_word(
                    PropDescKind::Accessor(getter, JsWord::UNDEFINED),
                    false,
                    true,
                )
            }
            SealedProtoOwnPropKind::Constructor
            | SealedProtoOwnPropKind::BuiltinMethod
            | SealedProtoOwnPropKind::WebClassMember(_) => {
                let Some(mw) = self.get_builtin_proto_method_mut(oid, prop)? else {
                    return Ok(JsWord::UNDEFINED);
                };
                let is_hi = proto_kind == Some(BuiltInProtoKind::Function)
                    && crate::reg_intrinsics::normalize_builtin_method_name(prop)
                        == "Symbol(Symbol.hasInstance)";
                let writ = if is_hi { false } else { !frozen };
                let conf = if is_hi { false } else { config };
                let is_web_op = !is_hi
                    && prop != "constructor"
                    && matches!(proto_kind, Some(BuiltInProtoKind::WebClass(_)));
                self.build_prop_desc_word(PropDescKind::Data(mw, writ), is_web_op, conf)
            }
        }
    }

    fn get_or_alloc_window_getter(&mut self) -> Result<JsWord, JsTrap> {
        const WIN_WINDOW_GETTER_KEY: &str = "\x01win_get:window";
        const METHOD_GET_WINDOW: &str = "__get_window";
        let cache_sym = self.syms.intern(WIN_WINDOW_GETTER_KEY);
        if let Some(&cached) = self.globals.get(&cache_sym) {
            if let Some(nid) = cached.as_nat_id() {
                if matches!(
                    self.native_fns.get(nid as usize),
                    Some(NativeFn::ProtoTearOff {
                        kind: BuiltInProtoKind::WebClass(_),
                        method: METHOD_GET_WINDOW,
                    })
                ) {
                    return Ok(cached);
                }
            }
        }
        let win_cid = self
            .syms
            .get("Window")
            .and_then(|s| self.globals.get(&s))
            .and_then(|w| w.as_class_id())
            .filter(|&cid| {
                self.classes
                    .get(cid as usize)
                    .is_some_and(|c| self.syms.resolve(c.name) == CLS_WINDOW)
            })
            .or_else(|| {
                self.classes
                    .iter()
                    .position(|c| self.syms.resolve(c.name) == CLS_WINDOW)
                    .map(|i| i as u32)
            });
        let getter = match win_cid {
            Some(cid) => self.alloc_native(NativeFn::ProtoTearOff {
                kind: BuiltInProtoKind::WebClass(cid),
                method: METHOD_GET_WINDOW,
            })?,
            None => {
                let win_w = JsWord::from_host(HostBuiltin::Window);
                if let Some(pos) = self
                    .native_fns
                    .iter()
                    .position(|f| matches!(f, NativeFn::ConstReturn(w) if *w == win_w))
                {
                    return Ok(JsWord::from_nat_id(pos as u32));
                }
                self.alloc_native(NativeFn::ConstReturn(win_w))?
            }
        };
        if win_cid.is_some() {
            self.globals.insert(cache_sym, getter);
        }
        Ok(getter)
    }

    pub(crate) fn get_non_obj_own_prop_desc_ssot(
        &mut self,
        target: JsWord,
        prop: &str,
    ) -> Result<JsWord, JsTrap> {
        if let Some((val, writable, enum_config)) = self.indexable_own_prop_ssot(target, prop) {
            return self.build_prop_desc_word(PropDescKind::Data(val, writable), enum_config, enum_config);
        }
        if target.as_host() == Some(HostBuiltin::Window) {
            if super::reg_intrinsics_val::mop_webidl::is_window_unforgeable_accessor(prop) {
                let getter = self.get_or_alloc_window_getter()?;
                return self.build_prop_desc_word(
                    PropDescKind::Accessor(getter, JsWord::UNDEFINED),
                    true,
                    false,
                );
            }
            if let Some(sym) = self.syms.get(prop) {
                if let Some(&val) = self.globals.get(&sym) {
                    let writ = !self.const_globals.contains(&sym);
                    return self.build_prop_desc_word(PropDescKind::Data(val, writ), false, true);
                }
            }
            if super::reg_intrinsics_val::mop_webidl::is_window_own_host_prop(prop) {
                let sym = self.syms.intern(prop);
                let val = self.get_prop_non_obj(target, sym, None)?;
                let writ = !matches!(prop, "document" | "location" | "top");
                return self.build_prop_desc_word(PropDescKind::Data(val, writ), true, false);
            }
            return Ok(JsWord::UNDEFINED);
        }
        if let Some(eid) = target.as_elem_id() {
            if let Some(exp_oid) = self.elem_expandos.get(&eid).copied() {
                let desc = self.get_obj_own_prop_desc_ssot(exp_oid, prop)?;
                if desc != JsWord::UNDEFINED {
                    return Ok(desc);
                }
            }
            if let Some(sym) = self.syms.get(prop) {
                if let Some(val) = self.get_elem_expando(eid, sym) {
                    return self.build_prop_desc_word(PropDescKind::Data(val, true), true, true);
                }
            }
            return Ok(JsWord::UNDEFINED);
        }
        if let Some(oid) = self.get_callable_props_oid(target) {
            let desc = self.get_obj_own_prop_desc_ssot(oid, prop)?;
            if desc != JsWord::UNDEFINED {
                return Ok(desc);
            }
        }
        if let Some(cid) = target.as_class_id() {
            if prop == "name" {
                let raw = self.classes.get(cid as usize).map(|c| self.syms.resolve(c.name)).unwrap_or("");
                let clean = raw.strip_prefix('\x01').unwrap_or(raw).to_string();
                let nw = self.alloc_str(clean);
                return self.build_prop_desc_word(PropDescKind::Data(nw, false), false, true);
            }
            if prop == "prototype" && !crate::reg_intrinsics::reg_webapi::is_singleton_class(self, cid) {
                if let Some(pw) = self.resolve_proto_prop_mut(target)? {
                    if let Some(poid) = pw.as_obj_id() {
                        if crate::reg_intrinsics::reg_webapi::is_node_class(self, cid) {
                            self.maybe_sync_node_proto_consts();
                        }
                        crate::reg_intrinsics::reg_webapi::populate_iface_proto_consts(self, cid, poid)?;
                    }
                    return self.build_prop_desc_word(PropDescKind::Data(pw, false), false, false);
                }
            }
            if let Some(cw) = crate::webapi::webidl_nonnode_proto::webidl_own_const(self, cid, prop) {
                return self.build_prop_desc_word(PropDescKind::Data(cw, false), true, false);
            }
            if let Some((sw, writ, en, cfg)) =
                crate::reg_intrinsics::builtin_mop::webapi_class_static_own_prop(self, cid, prop)
            {
                return self.build_prop_desc_word(PropDescKind::Data(sw, writ), en, cfg);
            }
            if let Some(pid) = self.syms.get(prop).and_then(|s| self.lookup_own_class_sym(cid, s, true)) {
                let mw = self.alloc_method_closure(pid)?;
                return self.build_prop_desc_word(PropDescKind::Data(mw, true), false, true);
            }
            let g_pid = self
                .syms
                .get(&format!("{PREFIX_GET}{prop}"))
                .and_then(|s| self.lookup_own_class_sym(cid, s, true));
            let s_pid = self
                .syms
                .get(&format!("{PREFIX_SET}{prop}"))
                .and_then(|s| self.lookup_own_class_sym(cid, s, true));
            if g_pid.is_some() || s_pid.is_some() {
                return self.build_accessor_desc_from_pids_ssot(g_pid, s_pid, true);
            }
        }
        if prop == "prototype" && self.user_fn_has_own_prototype(target) {
            if let Some(pw) = self.resolve_proto_prop_mut(target)? {
                return self.build_prop_desc_word(PropDescKind::Data(pw, true), false, false);
            }
        }
        if let Some(desc) =
            crate::reg_intrinsics::builtin_mop::builtin_own_prop_descriptor(self, target, prop)?
        {
            return Ok(desc);
        }
        Ok(JsWord::UNDEFINED)
    }

    pub(crate) fn build_accessor_desc_from_pids_ssot(
        &mut self,
        g_pid: Option<u32>,
        s_pid: Option<u32>,
        configurable: bool,
    ) -> Result<JsWord, JsTrap> {
        let gw = match g_pid {
            Some(pid) => self.alloc_method_closure(pid)?,
            None => JsWord::UNDEFINED,
        };
        let sw = match s_pid {
            Some(pid) => self.alloc_method_closure(pid)?,
            None => JsWord::UNDEFINED,
        };
        self.build_prop_desc_word(PropDescKind::Accessor(gw, sw), false, configurable)
    }

    pub(crate) fn is_internal_regexp_oid(&self, oid: u32) -> bool {
        self.obj_has_own_sym(oid, "source")
            && self.obj_has_own_sym(oid, "flags")
            && self.obj_has_own_sym(oid, "hasIndices")
            && self.obj_has_own_sym(oid, "lastIndex")
    }

    pub(crate) fn is_branded_web_kind(&self, oid: u32, expected_kind: &str) -> bool {
        self.get_obj_prop_by_name(oid, KEY_KIND)
            .and_then(|w| w.as_str_id())
            .is_some_and(|sid| self.strings.get(sid as usize).map(String::as_str) == Some(expected_kind))
    }

    /// Executes brand-checked prototype getter tearoffs for `RegExp.prototype.*`,
    /// `ArrayBuffer.prototype.byteLength`, and `DataView.prototype.{buffer,byteLength,byteOffset}`.
    pub(crate) fn exec_builtin_getter_tearoff(
        &mut self,
        kind: BuiltInProtoKind,
        method: &str,
        this_val: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        match kind {
            BuiltInProtoKind::RegExp => {
                if static_regexp_getter_name(method).is_none() {
                    return Ok(None);
                }
                let target = self.unwrap_proxy_target_word(this_val)?;
                let Some(oid) = target.as_obj_id() else {
                    return self
                        .throw_catchable_type_error(&format!(
                            "Method get RegExp.prototype.{method} called on incompatible receiver"
                        ))
                        .map(Some);
                };
                if self.builtin_proto_kinds.get(&oid) == Some(&BuiltInProtoKind::RegExp) {
                    let v = match method {
                        "source" => self.alloc_str("(?:)".to_string()),
                        "flags" => self.alloc_str(String::new()),
                        _ => JsWord::UNDEFINED,
                    };
                    return Ok(Some(v));
                }
                if method == "flags" {
                    const FLAG_PAIRS: [(&str, char); 8] = [
                        ("hasIndices", 'd'),
                        ("global", 'g'),
                        ("ignoreCase", 'i'),
                        ("multiline", 'm'),
                        ("dotAll", 's'),
                        ("unicode", 'u'),
                        ("unicodeSets", 'v'),
                        ("sticky", 'y'),
                    ];
                    let mut out = String::new();
                    for (prop, ch) in FLAG_PAIRS {
                        let fw = self.get_prop_by_name_val(target, prop, doc.as_deref_mut())?;
                        if self.is_truthy(fw) {
                            out.push(ch);
                        }
                    }
                    return Ok(Some(self.alloc_str(out)));
                }
                let is_re = self.is_internal_regexp_oid(oid);
                if !is_re {
                    return self
                        .throw_catchable_type_error(&format!(
                            "Method get RegExp.prototype.{method} called on incompatible receiver"
                        ))
                        .map(Some);
                }
                Ok(Some(
                    self.get_obj_prop_by_name(oid, method)
                        .unwrap_or(JsWord::UNDEFINED),
                ))
            }
            BuiltInProtoKind::WebClass(cid) => {
                let cls_name = self.classes.get(cid as usize).map(|c| self.syms.resolve(c.name));
                if cls_name == Some(CLS_WINDOW) && method == "__get_window" {
                    let target = self.unwrap_proxy_target_word(this_val)?;
                    if this_val.is_nullish() || target.as_host() == Some(HostBuiltin::Window) {
                        return Ok(Some(JsWord::from_host(HostBuiltin::Window)));
                    }
                    return self
                        .throw_catchable_type_error(
                            "Method get Window.window called on incompatible receiver",
                        )
                        .map(Some);
                }
                let expected = if cls_name == Some(CLS_ARRAY_BUFFER) && method == "byteLength" {
                    "ArrayBuffer"
                } else if cls_name == Some(CLS_DATA_VIEW) && static_dataview_getter_name(method).is_some() {
                    "DataView"
                } else {
                    return Ok(None);
                };
                let target = self.unwrap_proxy_target_word(this_val)?;
                let Some(oid) = target.as_obj_id().filter(|&o| self.is_branded_web_kind(o, expected)) else {
                    return self
                        .throw_catchable_type_error(&format!(
                            "Method get {expected}.prototype.{method} called on incompatible receiver"
                        ))
                        .map(Some);
                };
                let fallback = if method == "buffer" { JsWord::UNDEFINED } else { JsWord::from_int(0) };
                Ok(Some(self.get_obj_prop_by_name(oid, method).unwrap_or(fallback)))
            }
            _ => Ok(None),
        }
    }
}
