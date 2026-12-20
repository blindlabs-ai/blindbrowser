//! Unified ECMA-262 Meta-Object Protocol (MOP): ProtoTier security guards,
//! own-property & descriptor queries, Custom-Element prototype dispatch,
//! and non-object property lookup.
use crate::constants::vm_sentinels::{PREFIX_CE_REG, PREFIX_GET, PREFIX_SET, SENTINEL_CHAR};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, ProtoTier, SymId};
pub(crate) use super::reg_mop_cap::CapEffect;
use crate::reg_vm::{BuiltInProtoKind, RegVm};
use crate::reg_vm_call::ClassStaticLookup;
use crate::zero_js_ast::JsTrap;

pub(crate) enum PropDescKind {
    Data(JsWord, bool),
    Accessor(JsWord, JsWord),
}

impl RegVm {

    pub(crate) fn check_prop_read_guard(&self, obj: JsWord, name: &str) -> Result<(), JsTrap> {
        if name == "__proto__" {
            self.guard_capability(obj, CapEffect::ReadDunderProto)?;
        }
        Ok(())
    }

    pub(crate) fn is_existing_primordial_builtin_prop(&self, oid: u32, name: &str) -> bool {
        if matches!(name, "__proto__" | "constructor") {
            return false;
        }
        if let Some(&kind) = self.builtin_proto_kinds.get(&oid) {
            if Self::builtin_proto_method_name(kind, name).is_some() {
                return true;
            }
            if kind == crate::reg_vm::BuiltInProtoKind::Function
                && matches!(name, "length" | "name")
            {
                return true;
            }
            if matches!(
                kind,
                crate::reg_vm::BuiltInProtoKind::Array | crate::reg_vm::BuiltInProtoKind::String
            ) && name == "length"
            {
                return true;
            }
        }
        self.syms
            .get(name)
            .and_then(|sym| {
                self.objects
                    .get(oid as usize)
                    .and_then(|o| self.shapes.lookup(o.shape, sym))
            })
            .is_some()
    }

    pub(crate) fn check_proto_write_policy(&self, oid: u32, name: &str, val: Option<JsWord>) -> Result<(), JsTrap> {
        self.guard_capability(
            JsWord::from_obj_id(oid),
            CapEffect::WriteProp { name, val },
        )
    }

    pub(crate) fn can_write_user_proto_target(&self, obj: JsWord) -> bool {
        if obj.as_host() == Some(HostBuiltin::Window) {
            return false;
        }
        if self.user_ctor_key(obj).is_some() {
            return true;
        }
        obj.as_obj_id().is_some_and(|oid| self.is_mutable_user_obj_oid(oid))
    }

    pub(crate) fn check_prop_write_guard(&self, obj: JsWord, name: &str) -> Result<(), JsTrap> {
        self.guard_capability(obj, CapEffect::WriteProp { name, val: None })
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

    pub(crate) fn check_prop_write_guard_val(&self, obj: JsWord, name: &str, val: JsWord) -> Result<(), JsTrap> {
        self.guard_capability(obj, CapEffect::WriteProp { name, val: Some(val) })
    }

    fn resolve_proxy_own_prop(
        &mut self,
        target: JsWord,
        prop: &str,
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<Option<Result<JsWord, JsWord>>, JsTrap> {
        if self.proxy_targets.is_empty() {
            return Ok(None);
        }
        let Some(oid) = target.as_obj_id() else {
            return Ok(None);
        };
        use crate::reg_vm_ic::ProxyTrapLookup;
        match self.resolve_proxy_trap(
            oid,
            "getOwnPropertyDescriptor",
            Some((prop, false)),
            doc.as_deref_mut(),
            depth,
        )? {
            ProxyTrapLookup::NotProxy => Ok(None),
            ProxyTrapLookup::Trap { target: pt, handler, trap } => {
                let kw = self.prop_name_to_key_word(prop);
                let desc = self.call_word(trap, handler, &[pt, kw], doc)?;
                if desc != JsWord::UNDEFINED && desc.as_obj_id().is_none() {
                    return Err(JsTrap::TypeError(
                        "Proxy 'getOwnPropertyDescriptor' trap returned non-object".to_string(),
                    ));
                }
                Ok(Some(Ok(desc)))
            }
            ProxyTrapLookup::Forward(pt) => Ok(Some(Err(pt))),
        }
    }

    pub(crate) fn has_own_prop_name(&mut self, this_val: JsWord, prop: &str) -> Result<bool, JsTrap> {
        self.has_own_prop_name_depth(this_val, prop, None, 0)
    }

    fn has_own_prop_name_depth(
        &mut self,
        this_val: JsWord,
        prop: &str,
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<bool, JsTrap> {
        if prop.starts_with(SENTINEL_CHAR) {
            return Ok(false);
        }
        if let Some(res) = self.resolve_proxy_own_prop(this_val, prop, doc.as_deref_mut(), depth)? {
            return match res {
                Ok(desc) => Ok(desc != JsWord::UNDEFINED),
                Err(pt) => self.has_own_prop_name_depth(pt, prop, doc, depth.saturating_add(1)),
            };
        }
        if let Some(oid) = this_val.as_obj_id() {
            return Ok(self.sealed_proto_own_prop_kind(oid, prop)?.is_some());
        }
        self.has_non_obj_own_prop_ssot(this_val, prop)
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

    pub(crate) fn get_own_prop_desc_word(&mut self, target: JsWord, prop: &str) -> Result<JsWord, JsTrap> {
        self.get_own_prop_desc_word_depth(target, prop, None, 0)
    }

    pub(crate) fn get_own_prop_desc_word_depth(
        &mut self,
        target: JsWord,
        prop: &str,
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<JsWord, JsTrap> {
        if prop.starts_with(SENTINEL_CHAR) {
            return Ok(JsWord::UNDEFINED);
        }
        if let Some(res) = self.resolve_proxy_own_prop(target, prop, doc.as_deref_mut(), depth)? {
            return match res {
                Ok(desc) => Ok(desc),
                Err(pt) => self.get_own_prop_desc_word_depth(pt, prop, doc, depth.saturating_add(1)),
            };
        }
        if let Some(oid) = target.as_obj_id() {
            return self.get_obj_own_prop_desc_ssot(oid, prop);
        }
        self.get_non_obj_own_prop_desc_ssot(target, prop)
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
                Some(c) => {
                    let pw = self.resolve_proto_prop_mut(c)?;
                    if let (Some(cid), Some(poid)) =
                        (c.as_class_id(), pw.and_then(|w| w.as_obj_id()))
                    {
                        crate::webapi::webidl_nonnode_proto::ensure_webidl_iface_proto(
                            self, cid, poid,
                        )?;
                    }
                    pw.and_then(|w| w.as_obj_id())
                }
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

    fn put_forwards_token_attr(
        &self,
        eid: u32,
        prop_name: &str,
        doc: Option<&Document>,
    ) -> Option<&'static str> {
        let d = doc.unwrap_or(&self.detached_dom);
        let el = d.element(eid as usize)?;
        match prop_name {
            "sandbox" if el.tag.eq_ignore_ascii_case("iframe") => Some("sandbox"),
            "classList" => Some("class"),
            "relList"
                if el.tag.eq_ignore_ascii_case("link")
                    || el.tag.eq_ignore_ascii_case("a")
                    || el.tag.eq_ignore_ascii_case("area") =>
            {
                Some("rel")
            }
            _ => None,
        }
    }

    fn access_ce_elem_prop(
        &mut self,
        recv: JsWord,
        eid: u32,
        sym: SymId,
        prop_name: &str,
        set_val: Option<JsWord>,
        include_data: bool,
        mut doc: Option<&mut Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        let is_get = set_val.is_none();
        let asym = self.syms.get(&format!("{}{prop_name}", if is_get { PREFIX_GET } else { PREFIX_SET }));
        let Some((acc, slot_v, class_acc_pid, class_method_pid)) =
            self.resolve_ce_proto_member(eid, sym, asym, include_data, doc.as_deref())?
        else { return Ok(None); };
        if let Some((getter, setter)) = acc {
            if let Some(v) = set_val {
                if setter == JsWord::UNDEFINED {
                    if let Some(eid_u32) = recv.as_elem_id() {
                        let attr_opt =
                            self.put_forwards_token_attr(eid_u32, prop_name, doc.as_deref());
                        if let Some(attr) = attr_opt {
                            let s = self.to_string_word(v, doc.as_deref_mut())?;
                            self.with_doc_mut(doc, |_vm, d| {
                                let _ = d.set_attr(eid_u32 as usize, attr, &s);
                                Ok(())
                            })?;
                            return Ok(Some(JsWord::TRUE));
                        }
                    }
                }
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
                if let Some(aid) = obj.as_arr_id() {
                    if !self.arr_oid_has_proto_kind(oid, BuiltInProtoKind::Array) {
                        if prop_name == "length" {
                            let len = self.arrays.get(aid as usize).map_or(0, Vec::len);
                            return Ok(JsWord::from_int(len as i32));
                        }
                        if self.arr_oid_has_proto_kind(oid, BuiltInProtoKind::Object) {
                            if let Some(obj_proto_oid) = self
                                .resolve_proto_prop_mut(JsWord::from_host(HostBuiltin::Object))?
                                .and_then(|w| w.as_obj_id())
                            {
                                if let Some(mw) =
                                    self.get_builtin_proto_method_mut(obj_proto_oid, prop_name)?
                                {
                                    return Ok(mw);
                                }
                            }
                        }
                        return Ok(JsWord::UNDEFINED);
                    }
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
