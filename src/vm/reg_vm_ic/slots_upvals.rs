use crate::constants::vm_sentinels::PREFIX_GET;
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, ProtoTier, SymId};
use crate::reg_vm::{BuiltInProtoKind, NativeFn, RegVm};
use crate::zero_js_ast::JsTrap;

impl RegVm {
    pub(crate) fn get_obj_slot_sym(&self, oid: u32, sym: SymId) -> Option<JsWord> {
        let o = self.objects.get(oid as usize)?;
        let slot = self.shapes.lookup(o.shape, sym)?;
        o.slots.get(usize::from(slot)).copied()
    }

    pub(crate) fn get_elem_expando(&self, eid: u32, sym: SymId) -> Option<JsWord> {
        let oid = self.elem_expandos.get(&eid).copied()?;
        self.get_obj_slot_sym(oid, sym)
    }

    pub(crate) fn ensure_elem_expando_oid(&mut self, eid: u32) -> Result<u32, JsTrap> {
        if let Some(&oid) = self.elem_expandos.get(&eid) {
            return Ok(oid);
        }
        let oid = self
            .alloc_obj(None)?
            .as_obj_id()
            .ok_or_else(|| JsTrap::RuntimeError("elem expando alloc".to_string()))?;
        self.elem_expandos.insert(eid, oid);
        Ok(oid)
    }

    pub(crate) fn write_obj_slot_sym_raw(&mut self, oid: u32, sym: SymId, val: JsWord) -> Result<(), JsTrap> {
        if let Some(o) = self.objects.get_mut(oid as usize) {
            if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                if let Some(s) = o.slots.get_mut(usize::from(slot)) {
                    *s = val;
                    return Ok(());
                }
            }
        }
        let (shape, alloc_site) = self.objects.get(oid as usize).map_or((self.shapes.empty_shape(), 0), |o| (o.shape, o.alloc_site));
        let (next, slot) = self.shapes.transition(shape, sym, &self.syms)?;
        if let Some(o) = self.objects.get_mut(oid as usize) {
            o.shape = next;
            let idx = usize::from(slot);
            if idx == o.slots.len() { o.slots.push(val); }
            else if let Some(s) = o.slots.get_mut(idx) { *s = val; }
        }
        self.record_alloc_site_shape(alloc_site, next);
        Ok(())
    }

    pub(crate) fn set_obj_slot_sym(&mut self, oid: u32, sym: SymId, val: JsWord) -> Result<(), JsTrap> {
        let prop_name = self.syms.resolve(sym).to_string();
        self.check_prop_write_guard(JsWord::from_obj_id(oid), &prop_name)?;
        if let Some(o) = self.objects.get(oid as usize) {
            if o.proto_tier == ProtoTier::PrimordialCore {
                if self.allows_intrinsic_raw_write(oid, &prop_name, val) {
                    return self.write_obj_slot_sym_raw(oid, sym, val);
                }
                if self.cur_strict_mode {
                    return Err(JsTrap::TypeError(format!(
                        "Cannot assign to read only property '{prop_name}' of object"
                    )));
                }
                return Ok(());
            }
            if o.frozen { return Ok(()); }
            if !self.is_prop_writable(oid, sym) { return Ok(()); }
            if (o.sealed || o.non_extensible) && self.shapes.lookup(o.shape, sym).is_none() {
                return Ok(());
            }
        }
        self.write_obj_slot_sym_raw(oid, sym, val)
    }

    pub(crate) fn flush_open_upvals_stack(&mut self, reg_base: usize, open_base: usize) {
        for &(r, uid) in self.frame_open_upvals.get(open_base..).unwrap_or(&[]) {
            if let Some(val) = self.value_stack.get(reg_base.saturating_add(usize::from(r))).copied() {
                if let Some(slot) = self.upvals.get_mut(uid as usize) {
                    *slot = val;
                }
            }
        }
    }

    pub(crate) fn reload_open_upvals_stack(&mut self, reg_base: usize, open_base: usize) {
        for &(r, uid) in self.frame_open_upvals.get(open_base..).unwrap_or(&[]) {
            if let Some(&val) = self.upvals.get(uid as usize) {
                if let Some(slot) = self.value_stack.get_mut(reg_base.saturating_add(usize::from(r))) {
                    *slot = val;
                }
            }
        }
    }

    pub(super) fn get_obj_class_method_prop(
        &mut self,
        oid: u32,
        sym: SymId,
        prop_name: &str,
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if let Some(v) = crate::webapi::webapi_cssom::try_get_dom_string_map_prop(
            self,
            oid,
            prop_name,
            doc.as_deref(),
        ) {
            return Ok(v);
        }
        if let Some(pid) = self.objects.get(oid as usize)
            .and_then(|o| o.class_id)
            .and_then(|cid| self.lookup_class_method(cid, sym))
            .or_else(|| self.user_proto_method_pid(oid, sym))
        {
            return self.alloc_method_closure(pid);
        }
        if self.accessor_syms.contains(&sym.0) {
            if let Some(gsym) = self.syms.get(&format!("{PREFIX_GET}{prop_name}")) {
                if let Some(pid) = self.objects.get(oid as usize)
                    .and_then(|o| o.class_id)
                    .and_then(|cid| self.lookup_class_method(cid, gsym))
                    .or_else(|| self.user_proto_method_pid(oid, gsym))
                {
                    return self.exec_class_frame(pid, JsWord::from_obj_id(oid), &[], doc);
                }
            }
        }
        if self.objects.get(oid as usize).is_some_and(|o| o.sealed_proto) {
            if let Some(mw) = self.get_builtin_proto_method_mut(oid, prop_name)? {
                if prop_name == "description"
                    && self.builtin_proto_kinds.get(&oid) == Some(&BuiltInProtoKind::Symbol)
                {
                    return self.call_word(mw, JsWord::from_obj_id(oid), &[], doc);
                }
                return Ok(mw);
            }
        }
        let mut found_class_pid: Option<u32> = None;
        let mut cur_proto = self.objects.get(oid as usize).and_then(|o| o.proto);
        for _ in 0..16 {
            let Some(poid) = cur_proto else { break; };
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&poid) {
                return self.proxy_get_prop_depth(poid, prop_name, JsWord::from_obj_id(oid), doc, 0);
            }
            let Some(po) = self.objects.get(poid as usize) else { break; };
            if let Some(slot) = self.shapes.lookup(po.shape, sym) {
                return Ok(po.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED));
            }
            if let Some(v) = self.backing_arr_prop(poid, prop_name) {
                return Ok(v);
            }
            if let Some(pid) = po.class_id.and_then(|cid| self.lookup_class_method(cid, sym))
                .or_else(|| self.user_proto_method_pid(poid, sym))
            {
                found_class_pid = Some(pid);
                break;
            }
            if self.accessor_syms.contains(&sym.0) {
                if let Some(gsym) = self.syms.get(&format!("{PREFIX_GET}{prop_name}")) {
                    if let Some(pid) = po.class_id.and_then(|cid| self.lookup_class_method(cid, gsym))
                        .or_else(|| self.user_proto_method_pid(poid, gsym))
                    {
                        return self.exec_class_frame(pid, JsWord::from_obj_id(oid), &[], doc);
                    }
                }
            }
            let (is_sealed, next_proto) = (po.sealed_proto, po.proto);
            if is_sealed {
                if let Some(mw) = self.get_builtin_proto_method_mut(poid, prop_name)? {
                    if prop_name == "description"
                        && self.builtin_proto_kinds.get(&poid) == Some(&BuiltInProtoKind::Symbol)
                    {
                        return self.call_word(mw, JsWord::from_obj_id(oid), &[], doc);
                    }
                    return Ok(mw);
                }
            }
            cur_proto = next_proto;
        }
        if let Some(pid) = found_class_pid {
            return self.alloc_method_closure(pid);
        }
        let fb = self.fallback_obj_proto_prop(oid, prop_name)?;
        if fb != JsWord::UNDEFINED {
            return Ok(fb);
        }
        if let Some(v) = crate::webapi::webapi_elem::get_named_node_map_live_prop(
            self,
            oid,
            prop_name,
            doc.as_deref(),
        )? {
            return Ok(v);
        }
        Ok(JsWord::UNDEFINED)
    }

    pub(crate) fn is_callable_word(&self, mut w: JsWord) -> bool {
        for _ in 0..8 {
            if w.as_func_id().is_some() || w.as_class_id().is_some() {
                return true;
            }
            if let Some(nid) = w.as_nat_id() {
                return !matches!(self.native_fns.get(nid as usize), Some(NativeFn::ReflectObj));
            }
            if let Some(h) = w.as_host() {
                return matches!(
                    h,
                    HostBuiltin::Fetch
                        | HostBuiltin::BlindFetch
                        | HostBuiltin::SetTimeout
                        | HostBuiltin::QueueMicrotask
                        | HostBuiltin::Object
                        | HostBuiltin::Array
                        | HostBuiltin::Promise
                        | HostBuiltin::MapCtor
                        | HostBuiltin::SetCtor
                        | HostBuiltin::Uint8ArrayCtor
                );
            }
            if let Some(oid) = w.as_obj_id() {
                if let Some(&(target, _)) = self.proxy_targets.get(&oid) {
                    if target == JsWord::UNDEFINED {
                        return false;
                    }
                    w = target;
                    continue;
                }
            }
            return false;
        }
        false
    }

    pub(crate) fn get_builtin_nat_static_prop(&mut self, nid: u32, name: &str) -> Result<Option<JsWord>, JsTrap> {
        let nat = self.native_fns.get(nid as usize).cloned();
        match nat {
            Some(NativeFn::SymbolCtor) => self.get_symbol_static_prop(name),
            Some(NativeFn::RegExpCtor)
                if crate::reg_intrinsics::normalize_builtin_method_name(name)
                    == "Symbol(Symbol.species)" =>
            {
                Ok(Some(JsWord::from_nat_id(nid)))
            }
            Some(NativeFn::ReflectObj) => {
                if crate::reg_intrinsics::normalize_builtin_method_name(name)
                    == "Symbol(Symbol.toStringTag)"
                {
                    return Ok(Some(self.alloc_str("Reflect".to_string())));
                }
                let Some(&m) = crate::constants::webapi::REFLECT_METHODS
                    .iter()
                    .find(|&&m| m == name)
                else {
                    return Ok(None);
                };
                Ok(Some(self.alloc_native(NativeFn::ReflectMethod(m))?))
            }
            Some(NativeFn::ProxyCtor) if name == "revocable" => {
                Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::Object,
                    method: "__proxy_revocable",
                })?))
            }
            Some(NativeFn::DateCtor) => {
                let m = match name {
                    "now" => "__static_now",
                    "parse" => "__static_parse",
                    "UTC" => "__static_utc",
                    _ => return Ok(None),
                };
                Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::Date,
                    method: m,
                })?))
            }
            Some(NativeFn::NumberCtor) => match name {
                "NaN" => Ok(Some(JsWord::from_f64(f64::NAN))),
                "POSITIVE_INFINITY" => Ok(Some(JsWord::from_f64(f64::INFINITY))),
                "NEGATIVE_INFINITY" => Ok(Some(JsWord::from_f64(f64::NEG_INFINITY))),
                "MAX_SAFE_INTEGER" => Ok(Some(JsWord::from_num(9_007_199_254_740_991.0))),
                "MIN_SAFE_INTEGER" => Ok(Some(JsWord::from_num(-9_007_199_254_740_991.0))),
                "MAX_VALUE" => Ok(Some(JsWord::from_num(f64::MAX))),
                "MIN_VALUE" => Ok(Some(JsWord::from_num(f64::MIN_POSITIVE))),
                "EPSILON" => Ok(Some(JsWord::from_num(f64::EPSILON))),
                "isNaN" => Ok(Some(self.alloc_native(NativeFn::ProtoTearOff { kind: BuiltInProtoKind::Number, method: "__static_isNaN" })?)),
                "isFinite" => Ok(Some(self.alloc_native(NativeFn::ProtoTearOff { kind: BuiltInProtoKind::Number, method: "__static_isFinite" })?)),
                "isInteger" => Ok(Some(self.alloc_native(NativeFn::ProtoTearOff { kind: BuiltInProtoKind::Number, method: "__static_isInteger" })?)),
                "isSafeInteger" => Ok(Some(self.alloc_native(NativeFn::ProtoTearOff { kind: BuiltInProtoKind::Number, method: "__static_isSafeInteger" })?)),
                "parseInt" => Ok(Some(self.alloc_native(NativeFn::ParseInt)?)),
                "parseFloat" => Ok(Some(self.alloc_native(NativeFn::ParseFloat)?)),
                _ => Ok(None),
            },
            Some(NativeFn::StringCtor) => match name {
                "fromCharCode" => Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::String,
                    method: "__static_fromCharCode",
                })?)),
                "fromCodePoint" => Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::String,
                    method: "__static_fromCodePoint",
                })?)),
                "raw" => Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::String,
                    method: "__static_raw",
                })?)),
                _ => Ok(None),
            },
            Some(NativeFn::BigIntCtor) => match name {
                "asUintN" => Ok(Some(self.alloc_native(NativeFn::ProtoTearOff { kind: BuiltInProtoKind::BigInt, method: "__static_asUintN" })?)),
                "asIntN" => Ok(Some(self.alloc_native(NativeFn::ProtoTearOff { kind: BuiltInProtoKind::BigInt, method: "__static_asIntN" })?)),
                _ => Ok(None),
            },
            Some(NativeFn::IteratorCtor) if name == "from" => Ok(Some(self.alloc_native(
                NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::Iterator,
                    method: "__static_from",
                },
            )?)),
            _ => Ok(None),
        }
    }
}
