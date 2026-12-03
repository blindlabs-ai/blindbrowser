//! Unified ECMA-262 Meta-Object Protocol (MOP): ProtoTier security guards,
//! own-property & descriptor queries, Custom-Element prototype dispatch,
//! and non-object property lookup.
use crate::constants::vm_sentinels::{PREFIX_CE_REG, PREFIX_GET, PREFIX_SET, SENTINEL_CHAR};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, ProtoTier, SymId};
use crate::reg_vm::{NativeFn, RegVm};
use crate::reg_vm_call::ClassStaticLookup;
use crate::zero_js_ast::JsTrap;

pub(crate) enum PropDescKind {
    Data(JsWord, bool),
    Accessor(JsWord, JsWord),
}

impl RegVm {
    pub(crate) fn check_prop_read_guard(&self, obj: JsWord, name: &str) -> Result<(), JsTrap> {
        if name == "__proto__" && !self.is_allowed_dunder_proto_read(obj) {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        Ok(())
    }

    pub(crate) fn check_proto_write_policy(&self, oid: u32, name: &str, val: Option<JsWord>) -> Result<(), JsTrap> {
        let Some(o) = self.objects.get(oid as usize) else { return Ok(()); };
        match o.proto_tier {
            ProtoTier::UserCtor => Ok(()),
            ProtoTier::PrimordialCore => Err(JsTrap::PrototypePollutionBlocked),
            ProtoTier::WebIdlIface => {
                if name == "__proto__" {
                    return Err(JsTrap::PrototypePollutionBlocked);
                }
                if name == "constructor" {
                    let ok_ctor = val.is_some_and(|v| self.user_ctor_key(v).is_some() || v.as_class_id().is_some());
                    if !ok_ctor {
                        return Err(JsTrap::PrototypePollutionBlocked);
                    }
                }
                if let Some(v) = val {
                    let derived = v
                        .as_obj_id()
                        .is_some_and(|vid| self.objects.get(vid as usize).is_some_and(|vo| vo.proto == Some(oid)));
                    if !self.is_callable_word(v) && !derived {
                        return Err(JsTrap::PrototypePollutionBlocked);
                    }
                }
                Ok(())
            }
        }
    }

    fn can_write_user_proto_target(&self, obj: JsWord) -> bool {
        if obj.as_host() == Some(HostBuiltin::Window) {
            return false;
        }
        if self.user_ctor_key(obj).is_some() {
            return true;
        }
        let Some(oid) = obj.as_obj_id() else {
            return false;
        };
        if self.proxy_targets.contains_key(&oid) || self.is_intrinsic_proto(oid as usize) {
            return false;
        }
        self.objects.get(oid as usize).is_some_and(|o| {
            o.proto_tier == ProtoTier::UserCtor
                && !o.sealed_proto
                && !o.frozen
                && o.class_id
                    .is_none_or(|cid| self.is_user_class(JsWord::from_class_id(cid)).is_some())
        })
    }

    pub(crate) fn check_prop_write_guard(&self, obj: JsWord, name: &str) -> Result<(), JsTrap> {
        if name == "__proto__" && !self.can_write_user_proto_target(obj) {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        self.check_write_guard_common(obj, name, None)
    }

    fn is_null_proto_user_obj_inner(&self, oid: u32, require_mutable: bool) -> bool {
        if self.proxy_targets.contains_key(&oid) || self.is_intrinsic_proto(oid as usize) {
            return false;
        }
        let Some(proto_sym) = self.syms.get(crate::constants::vm_sentinels::SENTINEL_PROTO) else {
            return false;
        };
        self.objects.get(oid as usize).is_some_and(|o| {
            o.proto.is_none()
                && o.proto_tier == ProtoTier::UserCtor
                && !o.sealed_proto
                && (!require_mutable || !o.frozen)
                && o.class_id.is_none()
                && self.get_obj_slot_sym(oid, proto_sym) == Some(JsWord::NULL)
        })
    }

    pub(crate) fn is_null_proto_user_obj(&self, oid: u32) -> bool {
        self.is_null_proto_user_obj_inner(oid, true)
    }

    pub(crate) fn is_null_proto_user_obj_read(&self, oid: u32) -> bool {
        self.is_null_proto_user_obj_inner(oid, false)
    }

    pub(crate) fn fn_arity_length(&self, obj: JsWord) -> Option<usize> {
        let mut cur = obj;
        let mut sub = 0usize;
        for _ in 0..8 {
            if let Some(fid) = cur.as_func_id() {
                let cl = self.closures.get(fid as usize)?;
                let len = self
                    .protos
                    .get(cl.proto_id as usize)
                    .map_or(0, |p| usize::from(p.code.param_count));
                return Some(len.saturating_sub(sub));
            }
            if let Some(cid) = cur.as_class_id() {
                if crate::reg_intrinsics::reg_webapi::is_singleton_class(self, cid) {
                    return None;
                }
                let cls = self.classes.get(cid as usize)?;
                let len = cls
                    .ctor_proto
                    .and_then(|pid| self.protos.get(pid as usize))
                    .map_or(0, |p| usize::from(p.code.param_count));
                return Some(len.saturating_sub(sub));
            }
            if let Some(nid) = cur.as_nat_id() {
                let nat = self.native_fns.get(nid as usize)?;
                if let NativeFn::BoundFn { func, bound_args, .. } = nat {
                    sub = sub.saturating_add(bound_args.len());
                    cur = *func;
                    continue;
                }
                let len: usize = match nat {
                    NativeFn::DateCtor => 7,
                    NativeFn::RegExpCtor | NativeFn::ParseInt | NativeFn::ProxyCtor => 2,
                    NativeFn::FunctionCtor
                    | NativeFn::ErrorCtor(_)
                    | NativeFn::StringCtor
                    | NativeFn::NumberCtor
                    | NativeFn::BooleanCtor
                    | NativeFn::BigIntCtor
                    | NativeFn::SymbolCtor
                    | NativeFn::SymbolFor
                    | NativeFn::SymbolKeyFor
                    | NativeFn::IsNaN
                    | NativeFn::IsFinite
                    | NativeFn::ParseFloat
                    | NativeFn::EncodeUriComponent
                    | NativeFn::DecodeUriComponent
                    | NativeFn::EncodeUri
                    | NativeFn::DecodeUri
                    | NativeFn::Escape
                    | NativeFn::Unescape
                    | NativeFn::PromiseResolve(_)
                    | NativeFn::PromiseReject(_)
                    | NativeFn::RegExpTest(_)
                    | NativeFn::RegExpExec(_)
                    | NativeFn::PromCombStep { .. } => 1,
                    NativeFn::ReflectObj => return None,
                    _ => 0,
                };
                return Some(len.saturating_sub(sub));
            }
            if let Some(h) = cur.as_host() {
                let len: usize = match h {
                    HostBuiltin::Object
                    | HostBuiltin::Array
                    | HostBuiltin::Promise
                    | HostBuiltin::Fetch
                    | HostBuiltin::BlindFetch
                    | HostBuiltin::SetTimeout
                    | HostBuiltin::QueueMicrotask => 1,
                    HostBuiltin::Uint8ArrayCtor => 3,
                    HostBuiltin::MapCtor | HostBuiltin::SetCtor => 0,
                    _ => return None,
                };
                return Some(len.saturating_sub(sub));
            }
            return None;
        }
        None
    }

    pub(crate) fn check_prop_write_guard_val(&self, obj: JsWord, name: &str, val: JsWord) -> Result<(), JsTrap> {
        if name == "__proto__" {
            if obj.as_obj_id().is_some_and(|oid| self.is_null_proto_user_obj(oid))
                || self.can_write_user_proto(obj, val)
            {
                return Ok(());
            } else {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
        }
        self.check_write_guard_common(obj, name, Some(val))
    }

    fn check_write_guard_common(&self, obj: JsWord, name: &str, val: Option<JsWord>) -> Result<(), JsTrap> {
        if let Some(oid) = obj.as_obj_id() {
            self.check_proto_write_policy(oid, name, val)?;
        }
        if name == "prototype" && self.user_ctor_key(obj).is_none() && obj.as_obj_id().is_none() {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        if name == "constructor"
            && self.user_ctor_key(obj).is_none()
            && obj.as_obj_id().is_none()
            && !(obj.as_elem_id().is_some()
                && val.is_some_and(|v| self.user_ctor_key(v).is_some() || v.as_class_id().is_some()))
        {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        Ok(())
    }

    fn indexable_own_prop(&mut self, target: JsWord, prop: &str) -> Option<(JsWord, bool, bool)> {
        if let Some(aid) = target.as_arr_id() {
            let arr = self.arrays.get(aid as usize)?;
            if prop == "length" {
                return Some((JsWord::from_int(arr.len() as i32), true, false));
            }
            let val = prop.parse::<usize>().ok().and_then(|i| arr.get(i).copied())?;
            return Some((val, true, true));
        }
        if let Some(sid) = target.as_str_id() {
            let s = self.strings.get(sid as usize)?;
            if prop == "length" {
                return Some((JsWord::from_int(s.chars().count() as i32), false, false));
            }
            let ch = prop.parse::<usize>().ok().and_then(|i| s.chars().nth(i))?;
            return Some((self.alloc_str(ch.to_string()), false, false));
        }
        None
    }

    pub(crate) fn has_own_prop_name(&self, this_val: JsWord, prop: &str) -> Result<bool, JsTrap> {
        if prop.starts_with(SENTINEL_CHAR) {
            return Ok(false);
        }
        if let Some(oid) = this_val.as_obj_id() {
            if self.obj_has_own_sym(oid, prop) { return Ok(true); }
            if self.syms.get(prop).is_some_and(|s| self.user_proto_method_pid(oid, s).is_some()) {
                return Ok(true);
            }
            let has_get = self.syms.get(&format!("{PREFIX_GET}{prop}")).is_some_and(|s| self.user_proto_method_pid(oid, s).is_some());
            let has_set = self.syms.get(&format!("{PREFIX_SET}{prop}")).is_some_and(|s| self.user_proto_method_pid(oid, s).is_some());
            return Ok(has_get || has_set);
        }
        if let Some(aid) = this_val.as_arr_id() {
            let has = prop == "length"
                || prop.parse::<usize>().is_ok_and(|i| self.arrays.get(aid as usize).is_some_and(|a| i < a.len()));
            return Ok(has || self.get_callable_props_oid(this_val).is_some_and(|o| self.obj_has_own_sym(o, prop)));
        }
        if let Some(sid) = this_val.as_str_id() {
            return Ok(prop == "length"
                || prop.parse::<usize>().is_ok_and(|i| self.strings.get(sid as usize).is_some_and(|s| i < s.chars().count())));
        }
        if let Some(uid) = this_val.as_u8a_id() {
            let has = prop == "length"
                || prop.parse::<usize>().is_ok_and(|i| self.u8arrays.get(uid as usize).is_some_and(|u| i < u.len()));
            return Ok(has || self.get_callable_props_oid(this_val).is_some_and(|o| self.obj_has_own_sym(o, prop)));
        }
        if this_val.as_host() == Some(HostBuiltin::Window) {
            return Ok(self.syms.get(prop).is_some_and(|sym| self.globals.contains_key(&sym)));
        }
        if prop == "length" && self.fn_arity_length(this_val).is_some() {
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
            let has_m = self.syms.get(prop).is_some_and(|s| self.lookup_own_class_sym(cid, s, true).is_some());
            let has_g = self.syms.get(&format!("{PREFIX_GET}{prop}")).is_some_and(|s| self.lookup_own_class_sym(cid, s, true).is_some());
            let has_s = self.syms.get(&format!("{PREFIX_SET}{prop}")).is_some_and(|s| self.lookup_own_class_sym(cid, s, true).is_some());
            return Ok(has_m || has_g || has_s);
        }
        if let Some(eid) = this_val.as_elem_id() {
            return Ok(self.syms.get(prop).is_some_and(|sym| self.get_elem_expando(eid, sym).is_some()));
        }
        Ok(false)
    }

    pub(crate) fn build_prop_desc_word(
        &mut self,
        kind: PropDescKind,
        enumerable: bool,
        configurable: bool,
    ) -> Result<JsWord, JsTrap> {
        let desc = self.alloc_obj(None)?;
        let (k0, v0, k1, v1) = match kind {
            PropDescKind::Data(val, writable) => ("value", val, "writable", JsWord::from_bool(writable)),
            PropDescKind::Accessor(get_w, set_w) => ("get", get_w, "set", set_w),
        };
        self.set_obj_prop_name(desc, k0, v0)?;
        self.set_obj_prop_name(desc, k1, v1)?;
        self.set_obj_prop_name(desc, "enumerable", JsWord::from_bool(enumerable))?;
        self.set_obj_prop_name(desc, "configurable", JsWord::from_bool(configurable))?;
        Ok(desc)
    }

    fn build_accessor_desc_from_pids(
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

    pub(crate) fn get_own_prop_desc_word(&mut self, target: JsWord, prop: &str) -> Result<JsWord, JsTrap> {
        if prop.starts_with(SENTINEL_CHAR) {
            return Ok(JsWord::UNDEFINED);
        }
        if let Some((val, writable, enum_config)) = self.indexable_own_prop(target, prop) {
            return self.build_prop_desc_word(PropDescKind::Data(val, writable), enum_config, enum_config);
        }
        let target_oid = target
            .as_obj_id()
            .or_else(|| self.get_callable_props_oid(target))
            .or_else(|| target.as_elem_id().and_then(|eid| self.elem_expandos.get(&eid).copied()));
        if let Some(oid) = target_oid {
            let (frozen, sealed, sealed_proto) = self
                .objects
                .get(oid as usize)
                .map_or((false, false, false), |o| (o.frozen, o.sealed, o.sealed_proto));
            let config = !frozen && !sealed;
            if let Some(sym) = self.syms.get(prop) {
                let flags = self.get_prop_flags(oid, sym);
                let enum_f = (flags & 2) == 0;
                let conf_f = config && (flags & 4) == 0;
                if let Some((g, s)) = self.get_accessor(oid, sym) {
                    return self.build_prop_desc_word(PropDescKind::Accessor(g, s), enum_f, conf_f);
                }
                if let Some(val) = self
                    .objects
                    .get(oid as usize)
                    .and_then(|o| self.shapes.lookup(o.shape, sym).and_then(|sl| o.slots.get(usize::from(sl)).copied()))
                {
                    let writ_f = !frozen && (flags & 1) == 0;
                    return self.build_prop_desc_word(PropDescKind::Data(val, writ_f), enum_f, conf_f);
                }
                if let Some(pid) = self.user_proto_method_pid(oid, sym) {
                    let mw = self.alloc_method_closure(pid)?;
                    return self.build_prop_desc_word(PropDescKind::Data(mw, !frozen), false, config);
                }
            }
            let g_pid = self.syms.get(&format!("{PREFIX_GET}{prop}")).and_then(|s| self.user_proto_method_pid(oid, s));
            let s_pid = self.syms.get(&format!("{PREFIX_SET}{prop}")).and_then(|s| self.user_proto_method_pid(oid, s));
            if g_pid.is_some() || s_pid.is_some() {
                return self.build_accessor_desc_from_pids(g_pid, s_pid, config);
            }
            if sealed_proto {
                if let Some(mw) = self.get_builtin_proto_method_mut(oid, prop)? {
                    let is_sym_desc = prop == "description"
                        && self.builtin_proto_kinds.get(&oid)
                            == Some(&crate::reg_vm::BuiltInProtoKind::Symbol);
                    if is_sym_desc {
                        return self.build_prop_desc_word(
                            PropDescKind::Accessor(mw, JsWord::UNDEFINED),
                            false,
                            config,
                        );
                    }
                    return self.build_prop_desc_word(PropDescKind::Data(mw, !frozen), false, config);
                }
            }
        }
        if let Some(cid) = target.as_class_id() {
            if let Some(pid) = self.syms.get(prop).and_then(|s| self.lookup_own_class_sym(cid, s, true)) {
                let mw = self.alloc_method_closure(pid)?;
                return self.build_prop_desc_word(PropDescKind::Data(mw, true), false, true);
            }
            let g_pid = self.syms.get(&format!("{PREFIX_GET}{prop}")).and_then(|s| self.lookup_own_class_sym(cid, s, true));
            let s_pid = self.syms.get(&format!("{PREFIX_SET}{prop}")).and_then(|s| self.lookup_own_class_sym(cid, s, true));
            if g_pid.is_some() || s_pid.is_some() {
                return self.build_accessor_desc_from_pids(g_pid, s_pid, true);
            }
        }
        if prop == "length" {
            if let Some(len) = self.fn_arity_length(target) {
                return self.build_prop_desc_word(
                    PropDescKind::Data(JsWord::from_int(len as i32), false),
                    false,
                    true,
                );
            }
        }
        Ok(JsWord::UNDEFINED)
    }

    pub(crate) fn ce_ctor_for_elem(&self, eid: u32, doc: Option<&Document>) -> Option<JsWord> {
        let tag = doc?.element(eid as usize)?.tag.to_ascii_lowercase();
        self.syms.get(&format!("{PREFIX_CE_REG}{tag}")).and_then(|s| self.globals.get(&s)).copied()
    }

    fn lookup_user_class_method(&self, start_cid: u32, sym: SymId) -> Option<u32> {
        let mut cur = Some(start_cid);
        for _ in 0..8 {
            let cid = cur?;
            self.is_user_class(JsWord::from_class_id(cid))?;
            if let Some(pid) = self.lookup_own_class_sym(cid, sym, false) {
                return Some(pid);
            }
            cur = self.resolve_parent_class(cid);
        }
        None
    }

    pub(crate) fn elem_webidl_iface_name(&self, eid: u32, doc: Option<&Document>) -> &'static str {
        crate::reg_intrinsics::reg_webapi::webapi_elem_iface_name(self, eid, doc)
    }

    fn elem_webidl_ctor(&self, eid: u32, doc: Option<&Document>) -> Option<JsWord> {
        let global_name = self.elem_webidl_iface_name(eid, doc);
        self.syms.get(global_name).and_then(|s| self.globals.get(&s)).copied()
    }

    fn resolve_elem_constructor(
        &mut self,
        eid: u32,
        doc: Option<&mut Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        if let Some(proto_w) = self
            .syms
            .get(crate::constants::vm_sentinels::SENTINEL_PROTO)
            .and_then(|ps| self.get_elem_expando(eid, ps))
        {
            if proto_w.as_obj_id().is_some() {
                return self.get_prop_by_name_val(proto_w, "constructor", doc).map(Some);
            }
        }
        Ok(self
            .ce_ctor_for_elem(eid, doc.as_deref())
            .or_else(|| self.elem_webidl_ctor(eid, doc.as_deref())))
    }

    fn is_same_webclass_tearoff(&self, sym: SymId, w: JsWord) -> bool {
        let sym_name = self.syms.resolve(sym);
        w.as_nat_id().is_some_and(|nid| {
            matches!(
                self.native_fns.get(nid as usize),
                Some(crate::reg_vm::NativeFn::ProtoTearOff {
                    kind: crate::reg_vm::BuiltInProtoKind::WebClass(_),
                    method,
                }) if *method == sym_name
            )
        })
    }

    fn resolve_proto_chain_member(
        &mut self,
        start_oid: Option<u32>,
        ctor: Option<JsWord>,
        sym: SymId,
        acc_sym: Option<SymId>,
        include_data: bool,
    ) -> Option<(Option<(JsWord, JsWord)>, Option<JsWord>, Option<u32>, Option<u32>)> {
        let ctor_sym = self.syms.get("constructor");
        let mut cur = start_oid;
        for _ in 0..32 {
            let oid = cur?;
            let o = self.objects.get(oid as usize)?;
            if o.proto_tier == ProtoTier::PrimordialCore { break; }
            if !self.accessors.is_empty() {
                if let Some(acc) = self.get_accessor(oid, sym) {
                    return Some((Some(acc), None, None, None));
                }
            }
            if include_data {
                if let Some(v) = self.shapes.lookup(o.shape, sym).and_then(|sl| o.slots.get(usize::from(sl)).copied()) {
                    if !(o.proto_tier == ProtoTier::WebIdlIface && self.is_same_webclass_tearoff(sym, v)) {
                        return Some((None, Some(v), None, None));
                    }
                }
            }
            let hop_cid = self.user_proto_class_id(oid).or_else(|| {
                ctor_sym
                    .and_then(|cs| self.shapes.lookup(o.shape, cs))
                    .and_then(|sl| o.slots.get(usize::from(sl)).copied())
                    .and_then(|cw| self.is_user_class(cw))
            });
            if let Some(cid) = hop_cid {
                if let Some(pid) = acc_sym.and_then(|s| self.lookup_own_class_sym(cid, s, false)) {
                    return Some((None, None, Some(pid), None));
                }
                if include_data {
                    if let Some(pid) = self.lookup_own_class_sym(cid, sym, false) {
                        return Some((None, None, None, Some(pid)));
                    }
                }
            }
            cur = o.proto;
        }
        if let Some(cid) = ctor.and_then(|c| self.is_user_class(c)) {
            if let Some(pid) = acc_sym.and_then(|s| self.lookup_user_class_method(cid, s)) {
                return Some((None, None, Some(pid), None));
            }
            if include_data {
                if let Some(pid) = self.lookup_user_class_method(cid, sym) {
                    return Some((None, None, None, Some(pid)));
                }
            }
        }
        None
    }

    fn resolve_ce_proto_member(
        &mut self,
        eid: u32,
        sym: SymId,
        acc_sym: Option<SymId>,
        include_data: bool,
        doc: Option<&Document>,
    ) -> Result<Option<(Option<(JsWord, JsWord)>, Option<JsWord>, Option<u32>, Option<u32>)>, JsTrap> {
        let override_proto = self
            .syms
            .get(crate::constants::vm_sentinels::SENTINEL_PROTO)
            .and_then(|ps| self.get_elem_expando(eid, ps))
            .and_then(|w| w.as_obj_id());
        let ce_ctor = if override_proto.is_some() { None } else { self.ce_ctor_for_elem(eid, doc) };
        if override_proto.is_none() && ce_ctor.is_none() && self.builtin_protos.is_empty() {
            return Ok(None);
        }
        let ctor = if override_proto.is_some() {
            None
        } else {
            ce_ctor.or_else(|| self.elem_webidl_ctor(eid, doc))
        };
        let start_oid = match override_proto {
            Some(oid) => Some(oid),
            None => match ctor {
                Some(c) => self.resolve_proto_prop_mut(c)?.and_then(|w| w.as_obj_id()),
                None => return Ok(None),
            },
        };
        Ok(self.resolve_proto_chain_member(start_oid, ctor, sym, acc_sym, include_data))
    }

    pub(crate) fn try_get_document_proto_method(
        &mut self,
        sym: SymId,
    ) -> Result<Option<JsWord>, JsTrap> {
        if self.builtin_protos.is_empty() {
            return Ok(None);
        }
        let Some(doc_ctor) = self.syms.get("Document").and_then(|s| self.globals.get(&s)).copied() else {
            return Ok(None);
        };
        let start_oid = self.resolve_proto_prop_mut(doc_ctor)?.and_then(|w| w.as_obj_id());
        let Some((acc, slot_v, _, _)) = self.resolve_proto_chain_member(start_oid, Some(doc_ctor), sym, None, true) else {
            return Ok(None);
        };
        if let Some((getter, _)) = acc {
            return self.invoke_ce_accessor(getter, JsWord::from_host(HostBuiltin::Document), &[], "getter", None).map(Some);
        }
        Ok(slot_v)
    }

    fn invoke_ce_accessor(
        &mut self,
        fn_word: JsWord,
        recv: JsWord,
        args: &[JsWord],
        label: &str,
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if fn_word == JsWord::UNDEFINED {
            return Ok(JsWord::UNDEFINED);
        }
        if !self.is_callable_word(fn_word) {
            return Err(JsTrap::TypeError(format!("{label} is not callable")));
        }
        self.call_word(fn_word, recv, args, doc)
    }

    fn access_ce_elem_prop(
        &mut self,
        recv: JsWord,
        eid: u32,
        sym: SymId,
        prop_name: &str,
        set_val: Option<JsWord>,
        include_data: bool,
        doc: Option<&mut Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        let is_get = set_val.is_none();
        let asym = self.syms.get(&format!("{}{prop_name}", if is_get { PREFIX_GET } else { PREFIX_SET }));
        let Some((acc, slot_v, class_acc_pid, class_method_pid)) =
            self.resolve_ce_proto_member(eid, sym, asym, include_data, doc.as_deref())?
        else { return Ok(None); };
        if let Some((getter, setter)) = acc {
            if let Some(v) = set_val {
                let _ = self.invoke_ce_accessor(setter, recv, &[v], "setter", doc)?;
                return Ok(Some(JsWord::TRUE));
            }
            return self.invoke_ce_accessor(getter, recv, &[], "getter", doc).map(Some);
        }
        if let Some(v) = set_val {
            if let Some(pid) = class_acc_pid {
                let _ = self.exec_class_frame(pid, recv, &[v], doc)?;
                return Ok(Some(JsWord::TRUE));
            }
            return Ok(None);
        }
        if let Some(v) = slot_v { return Ok(Some(v)); }
        if let Some(pid) = class_acc_pid { return self.exec_class_frame(pid, recv, &[], doc).map(Some); }
        if let Some(pid) = class_method_pid { return self.alloc_method_closure(pid).map(Some); }
        Ok(None)
    }

    pub(crate) fn try_get_ce_elem_prop(
        &mut self,
        recv: JsWord,
        eid: u32,
        sym: SymId,
        prop_name: &str,
        doc: Option<&mut Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        self.access_ce_elem_prop(recv, eid, sym, prop_name, None, true, doc)
    }

    pub(crate) fn try_get_ce_elem_accessor(
        &mut self,
        recv: JsWord,
        eid: u32,
        sym: SymId,
        prop_name: &str,
        doc: Option<&mut Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        self.access_ce_elem_prop(recv, eid, sym, prop_name, None, false, doc)
    }

    pub(crate) fn try_set_ce_elem_prop(
        &mut self,
        recv: JsWord,
        eid: u32,
        sym: SymId,
        prop_name: &str,
        val: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<bool, JsTrap> {
        Ok(self.access_ce_elem_prop(recv, eid, sym, prop_name, Some(val), false, doc)?.is_some())
    }

    pub(crate) fn get_non_obj_prop_unified(
        &mut self,
        obj: JsWord,
        sym: SymId,
        prop_name: &str,
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let out = self.get_non_obj_prop_inner(obj, sym, prop_name, doc)?;
        if out == JsWord::UNDEFINED && self.use_counter.is_some() {
            self.record_usecounter_non_obj_undefined(obj, prop_name, sym);
        }
        Ok(out)
    }

    fn get_non_obj_prop_inner(
        &mut self,
        obj: JsWord,
        sym: SymId,
        prop_name: &str,
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if let Some(eid) = obj.as_elem_id() {
            if !self.accessors.is_empty() {
                if let Some(exp_oid) = self.elem_expandos.get(&eid).copied() {
                    if let Some(v) = self.try_get_accessor_prop(obj, exp_oid, sym, doc.as_deref_mut())? {
                        return Ok(v);
                    }
                }
            }
            if let Some(v) = self.get_elem_expando(eid, sym) { return Ok(v); }
            let check_ce_acc = !self.accessors.is_empty()
                || self.elem_expandos.contains_key(&eid)
                || doc.as_deref().and_then(|d| d.element(eid as usize)).is_some_and(|e| e.tag.contains('-'));
            if check_ce_acc {
                if let Some(v) = self.try_get_ce_elem_accessor(obj, eid, sym, prop_name, doc.as_deref_mut())? {
                    return Ok(v);
                }
            }
            let res = self.get_prop_non_obj(obj, sym, doc.as_deref())?;
            if res != JsWord::UNDEFINED { return Ok(res); }
            if let Some(v) =
                self.try_get_ce_elem_prop(obj, eid, sym, prop_name, doc.as_deref_mut())?
            {
                return Ok(v);
            }
            if prop_name == "constructor" {
                if let Some(ctor) = self.resolve_elem_constructor(eid, doc.as_deref_mut())? {
                    return Ok(ctor);
                }
            }
            if let Some(tear) =
                self.get_proto_tearoff_for_non_obj(obj, prop_name, doc.as_deref())?
            {
                return Ok(tear);
            }
            return Ok(JsWord::UNDEFINED);
        }
        if prop_name != "prototype" {
            if let Some(cid) = obj.as_class_id() {
                match self.lookup_class_static_prop(cid, sym) {
                    Some(ClassStaticLookup::Prop(val)) => return Ok(val),
                    Some(ClassStaticLookup::Method(pid)) => return self.alloc_method_closure(pid),
                    None => {
                        if let Some(gsym) = self.syms.get(&format!("{PREFIX_GET}{prop_name}")) {
                            if let Some(ClassStaticLookup::Method(pid)) = self.lookup_class_static_prop(cid, gsym) {
                                return self.exec_class_frame(pid, obj, &[], doc);
                            }
                        }
                    }
                }
            }
            if let Some(oid) = self.get_callable_props_oid(obj) {
                if let Some(v) = self.lookup_callable_props_chain(
                    obj,
                    oid,
                    sym,
                    prop_name,
                    doc.as_deref_mut(),
                )? {
                    return Ok(v);
                }
            }
        }
        if let Some(nid) = obj.as_nat_id() {
            if let Some(sw) = self.get_builtin_nat_static_prop(nid, prop_name)? { return Ok(sw); }
        }
        if let Some(sid) = obj.as_str_id() {
            if prop_name == "description" {
                if let Some(desc_opt) = self.sym_descs.get(&sid).cloned() {
                    return Ok(match desc_opt { Some(d) => self.alloc_str(d), None => JsWord::UNDEFINED });
                }
            }
        }
        self.get_prop_non_obj(obj, sym, doc.as_deref())
    }
}
