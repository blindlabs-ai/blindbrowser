//! Register VM slow-path opcode dispatch with live open-upvalue synchronization.

mod args_obj;
mod iter_in_inst;
mod proto_bigint_import;
mod slow_dispatch;
mod sparse_holes;

pub(crate) use sparse_holes::SparseHoles;

use proto_bigint_import::{js_to_int32, js_to_uint32};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, ProtoTier, SymId};
use crate::reg_bytecode::{Inst, RegOp, RegProtoCode};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

pub(crate) struct FrameExec<'a> {
    pub proto_id: u32,
    pub code: &'a RegProtoCode,
    pub reg_base: usize,
    pub reg_len: usize,
    pub upval_base: usize,
    pub upval_len: usize,
    pub args_base: usize,
    pub args_len: usize,
    pub open_base: usize,
    pub pc: &'a mut usize,
    pub try_stack: &'a mut Vec<(usize, bool)>,
    pub suspend_prom: &'a mut Option<(u32, u8)>,
    pub push_frame: &'a mut Option<(crate::reg_vm::PendingFramePush, u8)>,
}

pub(crate) enum SmallCallArgs {
    Inline([JsWord; 8], usize),
    Heap(Vec<JsWord>),
}

impl SmallCallArgs {
    #[inline]
    pub(crate) fn as_slice(&self) -> &[JsWord] {
        match self {
            Self::Inline(arr, n) => &arr[..*n],
            Self::Heap(v) => v.as_slice(),
        }
    }

    pub(crate) fn from_slice(args: &[JsWord]) -> Self {
        if args.len() <= 8 {
            let mut arr = [JsWord::UNDEFINED; 8];
            arr[..args.len()].copy_from_slice(args);
            Self::Inline(arr, args.len())
        } else {
            Self::Heap(args.to_vec())
        }
    }
}

impl RegVm {
    #[inline]
    pub(crate) fn is_non_prim(w: JsWord) -> bool {
        !w.is_nullish()
            && !w.is_number()
            && !w.is_bigint()
            && w != JsWord::TRUE
            && w != JsWord::FALSE
            && w.as_str_id().is_none()
    }

    fn has_custom_accessor(&self, oid: u32, name: &str) -> bool {
        if self.accessors.is_empty() {
            return false;
        }
        let Some(sym) = self.syms.get(name) else {
            return false;
        };
        let mut cur = Some(oid);
        let mut hops = 0u8;
        while let Some(id) = cur {
            if hops >= 16 {
                break;
            }
            hops = hops.saturating_add(1);
            let Some(o) = self.objects.get(id as usize) else { break };
            if o.sealed_proto {
                return false;
            }
            if self.accessors.contains_key(&(id, sym.0)) {
                return true;
            }
            cur = o.proto;
        }
        false
    }

    fn find_custom_obj_method(&self, oid: u32, name: &str) -> Option<JsWord> {
        let sym = self.syms.get(name)?;
        let mut cur = Some(oid);
        for _ in 0..16 {
            let id = cur?;
            let o = self.objects.get(id as usize)?;
            if o.sealed_proto {
                return None;
            }
            if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                return o.slots.get(usize::from(slot)).copied();
            }
            cur = o.proto;
        }
        None
    }

    pub(crate) fn to_string_word(
        &mut self,
        w: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<String, JsTrap> {
        self.to_string_word_depth(w, doc, 0)
    }

    fn to_string_word_depth(
        &mut self,
        w: JsWord,
        mut doc: Option<&mut Document>,
        depth: u8,
    ) -> Result<String, JsTrap> {
        if depth >= 8 {
            return self.throw_catchable_type_error("Cannot convert object to primitive value");
        }
        if let Some(sid) = w.as_str_id() {
            if self.sym_descs.contains_key(&sid) {
                return self.throw_catchable_type_error("Cannot convert a Symbol value to a string");
            }
            return Ok(self.strings.get(sid as usize).cloned().unwrap_or_default());
        }
        if !Self::is_non_prim(w) {
            return Ok(self.format_word(w));
        }
        if w.as_host() == Some(HostBuiltin::Location) {
            return Ok(self.page_url.clone());
        }
        if let Some(prim) = self.try_symbol_to_primitive(w, "string", doc.as_deref_mut())? {
            return self.to_string_word_depth(prim, doc, depth.saturating_add(1));
        }
        let prim = self.ordinary_to_primitive(w, true, doc.as_deref_mut())?;
        self.to_string_word_depth(prim, doc, depth.saturating_add(1))
    }

    fn ordinary_to_primitive(
        &mut self,
        w: JsWord,
        string_first: bool,
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if let Some(oid) = w.as_obj_id() {
            if !self.proxy_targets.contains_key(&oid)
                && !self.has_custom_accessor(oid, "toString")
                && !self.has_custom_accessor(oid, "valueOf")
                && self.find_custom_obj_method(oid, "toString").is_none()
                && self.find_custom_obj_method(oid, "valueOf").is_none()
            {
                if let Some(fast) = crate::reg_intrinsics::reg_webapi::format_webapi_obj(self, oid) {
                    return Ok(self.alloc_str(fast));
                }
            }
        }
        if string_first {
            if let Some(eid) = w.as_elem_id() {
                let no_override = self
                    .syms
                    .get("toString")
                    .is_none_or(|s| self.get_elem_expando(eid, s).is_none())
                    && self
                        .syms
                        .get("valueOf")
                        .is_none_or(|s| self.get_elem_expando(eid, s).is_none());
                if no_override {
                    if let Some(res) = crate::webapi::webapi_elem::try_call_elem_webapi_method(
                        self,
                        w,
                        eid,
                        "toString",
                        &[],
                        doc.as_deref_mut(),
                    )? {
                        if !Self::is_non_prim(res) {
                            return Ok(res);
                        }
                    }
                }
            }
        }
        let methods = if string_first {
            ["toString", "valueOf"]
        } else {
            ["valueOf", "toString"]
        };
        for method in methods {
            let fn_w = self.get_prop_by_name_val(w, method, doc.as_deref_mut())?;
            if self.is_callable_word(fn_w) {
                let res = self.call_word(fn_w, w, &[], doc.as_deref_mut())?;
                if !Self::is_non_prim(res) {
                    return Ok(res);
                }
            }
        }
        if let Some(eid) = w.as_elem_id() {
            let iface = self.elem_webidl_iface_name(eid, doc.as_deref());
            return Ok(self.alloc_str(format!("[object {iface}]")));
        }
        self.throw_catchable_type_error("Cannot convert object to primitive value")
    }

    pub(crate) fn try_symbol_to_primitive(
        &mut self,
        w: JsWord,
        hint: &str,
        mut doc: Option<&mut Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        let Some(tp_key) = self.well_known_syms.get("toPrimitive").map(|&kw| self.format_word(kw)) else {
            return Ok(None);
        };
        if !Self::is_non_prim(w) {
            return Ok(None);
        }
        let method = self.get_prop_by_name_val(w, &tp_key, doc.as_deref_mut())?;
        if method.is_nullish() {
            return Ok(None);
        }
        if !self.is_callable_word(method) {
            return self.throw_catchable_type_error("@@toPrimitive is not callable");
        }
        let hw = self.alloc_str(hint.to_string());
        let res = self.call_word(method, w, &[hw], doc)?;
        if Self::is_non_prim(res) {
            return self.throw_catchable_type_error("Cannot convert object to primitive value");
        }
        Ok(Some(res))
    }

    pub(crate) fn to_primitive_hint(
        &mut self,
        w: JsWord,
        hint: &str,
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if !Self::is_non_prim(w) {
            return Ok(w);
        }
        if w.as_host() == Some(HostBuiltin::Location) {
            return Ok(self.alloc_str(self.page_url.clone()));
        }
        if let Some(prim) = self.try_symbol_to_primitive(w, hint, doc.as_deref_mut())? {
            return Ok(prim);
        }
        let is_date = hint == "default"
            && w.as_obj_id().is_some_and(|oid| {
                self.syms
                    .get("__date_ms")
                    .and_then(|s| self.objects.get(oid as usize).and_then(|o| self.shapes.lookup(o.shape, s)))
                    .is_some()
            });
        self.ordinary_to_primitive(w, hint == "string" || is_date, doc)
    }

    pub(crate) fn to_property_key_word(
        &mut self,
        w: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if !Self::is_non_prim(w) {
            return Ok(w);
        }
        let prim = self.to_primitive_hint(w, "string", doc.as_deref_mut())?;
        if prim.as_str_id().is_some_and(|sid| self.sym_descs.contains_key(&sid)) {
            return Ok(prim);
        }
        let s = self.to_string_word(prim, doc)?;
        Ok(self.alloc_str(s))
    }

    pub(super) fn to_primitive_add(&mut self, w: JsWord, doc: Option<&mut Document>) -> Result<JsWord, JsTrap> {
        self.to_primitive_hint(w, "default", doc)
    }

    pub(super) fn to_primitive_num(&mut self, w: JsWord, doc: Option<&mut Document>) -> Result<JsWord, JsTrap> {
        self.to_primitive_hint(w, "number", doc)
    }

    pub(crate) fn format_thrown_word(&self, exc: JsWord) -> String {
        if let Some(oid) = exc.as_obj_id() {
            let name = self.get_obj_prop_by_name(oid, "name").and_then(|w| w.as_str_id()).and_then(|sid| self.strings.get(sid as usize)).cloned();
            let msg = self.get_obj_prop_by_name(oid, "message").map(|w| self.format_word(w));
            match (name, msg) {
                (Some(n), Some(m)) if !n.is_empty() && !m.is_empty() => return format!("{n}: {m}"),
                (Some(n), _) if !n.is_empty() => return n,
                (None, Some(m)) if !m.is_empty() => return format!("Error: {m}"),
                _ => {}
            }
        }
        self.format_word(exc)
    }

    fn is_nonneg_int_index(&self, idx: JsWord) -> bool {
        if let Some(i) = idx.as_int() {
            return i >= 0;
        }
        if let Some(n) = idx.as_f64() {
            return n.is_finite() && n >= 0.0 && n.fract() == 0.0 && n < (u32::MAX as f64);
        }
        idx.as_str_id()
            .and_then(|sid| self.strings.get(sid as usize))
            .is_some_and(|s| s.parse::<usize>().is_ok())
    }

    fn accessor_oid_for_key(&self, obj: JsWord, idx: JsWord) -> Option<u32> {
        if self.accessors.is_empty() || self.is_nonneg_int_index(idx) {
            return None;
        }
        obj.as_obj_id().or_else(|| self.get_callable_props_oid(obj))
    }

    fn access_index_accessor_or_word(
        &mut self,
        obj: JsWord,
        idx: JsWord,
        opt: bool,
        write_val: Option<JsWord>,
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if write_val.is_none() && obj.is_nullish() {
            if opt {
                return Ok(JsWord::UNDEFINED);
            }
            let prop_name = self.format_word(idx);
            return self.throw_nullish_read_type_error(obj, &prop_name);
        }
        let idx = self.to_property_key_word(idx, doc.as_deref_mut())?;
        if !self.proxy_targets.is_empty() && obj.as_obj_id().is_some_and(|oid| self.proxy_targets.contains_key(&oid)) {
            let k = self.format_word(idx);
            if k.starts_with(crate::constants::vm_sentinels::SENTINEL_CHAR) {
                return Ok(JsWord::UNDEFINED);
            }
            let oid = obj.as_obj_id().unwrap_or(0);
            if let Some(val) = write_val {
                let _ = self.proxy_set_prop_depth(oid, &k, val, obj, doc, 0)?;
                return Ok(JsWord::UNDEFINED);
            }
            return self.proxy_get_prop_depth(oid, &k, obj, doc, 0);
        }
        if let Some(oid) = self.accessor_oid_for_key(obj, idx) {
            let k = self.format_word(idx);
            if let Some(val) = write_val {
                self.check_prop_write_guard_val(obj, &k, val)?;
                if k.starts_with(crate::constants::vm_sentinels::SENTINEL_CHAR) {
                    return Ok(JsWord::UNDEFINED);
                }
                let sealed_core = self
                    .objects
                    .get(oid as usize)
                    .is_some_and(|o| o.proto_tier == ProtoTier::PrimordialCore);
                let sym = self.syms.intern(&k);
                if !sealed_core && self.try_set_accessor_prop(obj, oid, sym, val, doc.as_deref_mut())? {
                    return Ok(JsWord::UNDEFINED);
                }
            } else {
                self.check_prop_read_guard(obj, &k)?;
                if k.starts_with(crate::constants::vm_sentinels::SENTINEL_CHAR) {
                    return Ok(JsWord::UNDEFINED);
                }
                let sym = self.syms.intern(&k);
                if let Some(v) = self.try_get_accessor_prop(obj, oid, sym, doc.as_deref_mut())? {
                    return Ok(v);
                }
            }
        }
        if let Some(val) = write_val {
            self.set_index_word(obj, idx, val, doc)?;
            Ok(JsWord::UNDEFINED)
        } else {
            self.get_index_word(obj, idx, opt, doc)
        }
    }

    pub(super) fn get_index_accessor_or_word(
        &mut self,
        obj: JsWord,
        idx: JsWord,
        opt: bool,
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if let (Some(aid), Some(i)) = (obj.as_arr_id(), idx.as_int()) {
            if i >= 0 {
                if let Some(&w) = self.arrays.get(aid as usize).and_then(|a| a.get(i as usize)) {
                    return Ok(w);
                }
            }
        }
        self.access_index_accessor_or_word(obj, idx, opt, None, doc)
    }

    pub(super) fn set_index_accessor_or_word(
        &mut self,
        obj: JsWord,
        idx: JsWord,
        val: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        let _ = self.access_index_accessor_or_word(obj, idx, false, Some(val), doc)?;
        Ok(())
    }

    pub(super) fn concat_words(&mut self, lhs: JsWord, rhs: JsWord) -> JsWord {
        let mut s = self.format_word(lhs);
        if let Some(sid) = rhs.as_str_id() {
            if let Some(extra) = self.strings.get(sid as usize) {
                s.push_str(extra);
            }
        } else {
            s.push_str(&self.format_word(rhs));
        }
        self.alloc_str(s)
    }

    pub(super) fn gather_frame_args(
        &self,
        reg_base: usize,
        reg_len: usize,
        start_reg: usize,
        count: usize,
    ) -> SmallCallArgs {
        if count <= 8 {
            let mut arr = [JsWord::UNDEFINED; 8];
            for (i, slot) in arr[..count].iter_mut().enumerate() {
                *slot = self.get_r(reg_base, reg_len, start_reg.saturating_add(i));
            }
            SmallCallArgs::Inline(arr, count)
        } else {
            let mut v = Vec::with_capacity(count);
            for i in 0..count {
                v.push(self.get_r(reg_base, reg_len, start_reg.saturating_add(i)));
            }
            SmallCallArgs::Heap(v)
        }
    }

    pub(super) fn exec_super_call_op(
        &mut self,
        fx: &mut FrameExec<'_>,
        dst: usize,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        let owner_cid = self
            .proto_owner_class
            .get(&fx.proto_id)
            .copied()
            .or(fx.code.owner_class)
            .ok_or_else(|| JsTrap::TypeError("super() outside class".to_string()))?;
        let this_val = self.get_r(fx.reg_base, fx.reg_len, 0);
        let has_open = fx.open_base < self.frame_open_upvals.len();
        if has_open { self.flush_open_upvals_stack(fx.reg_base, fx.open_base); }
        let super_this = self.call_super_ctor(owner_cid, this_val, args, doc)?;
        if has_open { self.reload_open_upvals_stack(fx.reg_base, fx.open_base); }
        self.set_r(fx.reg_base, fx.reg_len, 0, super_this);
        if super_this != this_val {
            for i in fx.open_base..self.frame_open_upvals.len() {
                let (reg, uid) = self.frame_open_upvals[i];
                if reg == 0 {
                    if let Some(slot) = self.upvals.get_mut(uid as usize) {
                        *slot = super_this;
                    }
                }
            }
        }
        self.set_r(fx.reg_base, fx.reg_len, dst, super_this);
        Ok(())
    }

    pub(super) fn exec_super_method_op(
        &mut self,
        fx: &mut FrameExec<'_>,
        dst: usize,
        sym: SymId,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        let owner_cid = self
            .proto_owner_class
            .get(&fx.proto_id)
            .copied()
            .or(fx.code.owner_class)
            .ok_or_else(|| JsTrap::TypeError("super outside class".to_string()))?;
        let this_val = self.get_r(fx.reg_base, fx.reg_len, 0);
        let has_open = fx.open_base < self.frame_open_upvals.len();
        if has_open { self.flush_open_upvals_stack(fx.reg_base, fx.open_base); }
        let mut push = None;
        let out = self.call_super_method_or_defer(owner_cid, sym, this_val, args, doc, &mut push)?;
        self.finish_call_result(fx, dst, has_open, push, out);
        Ok(())
    }

    pub(super) fn finish_call_result(
        &mut self,
        fx: &mut FrameExec<'_>,
        dst: usize,
        has_open: bool,
        push: Option<crate::reg_vm::PendingFramePush>,
        out: JsWord,
    ) {
        if let Some(p) = push {
            *fx.push_frame = Some((p, dst as u8));
        } else {
            if has_open {
                self.reload_open_upvals_stack(fx.reg_base, fx.open_base);
            }
            self.set_r(fx.reg_base, fx.reg_len, dst, out);
        }
    }

    pub(crate) fn exec_slow_op(
        &mut self,
        inst: Inst,
        fx: &mut FrameExec<'_>,
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        let Some(op) = RegOp::from_u8(inst.op_u8()) else {
            return Err(JsTrap::RuntimeError("bad opcode".to_string()));
        };
        let track_uc = self.use_counter.is_some();
        let res = if matches!(
            op,
            RegOp::Call
                | RegOp::CallMethod
                | RegOp::NewCall
                | RegOp::SuperCall
                | RegOp::SuperMethod
                | RegOp::CallMethodWide
                | RegOp::SuperMethodWide
                | RegOp::CallSpread
                | RegOp::CallMethodSpread
                | RegOp::NewCallSpread
                | RegOp::SuperCallSpread
                | RegOp::SuperMethodSpread
        ) {
            self.exec_slow_call_op(inst, op, fx, doc)
        } else {
            let uc_target = if track_uc
                && matches!(
                    op,
                    RegOp::GetPropIC
                        | RegOp::GetPropOpt
                        | RegOp::GetPropICWide
                        | RegOp::GetPropOptWide
                        | RegOp::SetPropIC
                        | RegOp::SetPropICWide
                ) {
                let reg = if matches!(op, RegOp::SetPropIC | RegOp::SetPropICWide) {
                    inst.a()
                } else {
                    inst.b()
                };
                self.get_r(fx.reg_base, fx.reg_len, reg)
            } else {
                JsWord::UNDEFINED
            };
            let r = self.exec_slow_other_op(inst, op, fx, doc);
            if track_uc && r.is_ok() {
                let out = self.get_r(fx.reg_base, fx.reg_len, inst.a());
                self.usecounter_finish_other_op(op, uc_target, out);
            }
            r
        };
        if track_uc {
            if let Err(ref trap) = res {
                self.record_usecounter_security_trap(trap);
            }
        }
        res
    }
}

