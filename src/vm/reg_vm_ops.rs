//! Register VM slow-path opcode dispatch with live open-upvalue synchronization.

use crate::constants::vm_sentinels::{PREFIX_SYM, PREFIX_SYM_FOR, SENTINEL_CHAR, SENTINEL_PROTO, SLOT_LEN_MASK};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, ProtoTier, SymId};
use crate::reg_bytecode::{Inst, RegOp, RegProtoCode};
use crate::reg_vm::{NativeFn, RegVm};
use crate::zero_js_ast::{is_forbidden_global, JsTrap};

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
            return Err(JsTrap::TypeError(
                "Cannot convert object to primitive value".to_string(),
            ));
        }
        if let Some(sid) = w.as_str_id() {
            if self.sym_descs.contains_key(&sid) {
                return Err(JsTrap::TypeError(
                    "Cannot convert a Symbol value to a string".to_string(),
                ));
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
        if let Some(oid) = w.as_obj_id() {
            if !self.proxy_targets.contains_key(&oid)
                && !self.has_custom_accessor(oid, "toString")
                && !self.has_custom_accessor(oid, "valueOf")
                && self.find_custom_obj_method(oid, "toString").is_none()
                && self.find_custom_obj_method(oid, "valueOf").is_none()
            {
                if let Some(fast) = crate::reg_intrinsics::reg_webapi::format_webapi_obj(self, oid) {
                    return Ok(fast);
                }
            }
        }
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
                    return self.to_string_word_depth(res, doc, depth.saturating_add(1));
                }
            }
        }
        for method in ["toString", "valueOf"] {
            let fn_w = self.get_prop_by_name_val(w, method, doc.as_deref_mut())?;
            if self.is_callable_word(fn_w) {
                let res = self.call_word(fn_w, w, &[], doc.as_deref_mut())?;
                if !Self::is_non_prim(res) {
                    return self.to_string_word_depth(res, doc, depth.saturating_add(1));
                }
            }
        }
        if let Some(eid) = w.as_elem_id() {
            let iface = self.elem_webidl_iface_name(eid, doc.as_deref());
            return Ok(format!("[object {iface}]"));
        }
        Err(JsTrap::TypeError(
            "Cannot convert object to primitive value".to_string(),
        ))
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
        if !self.is_callable_word(method) {
            return Ok(None);
        }
        let hw = self.alloc_str(hint.to_string());
        let res = self.call_word(method, w, &[hw], doc)?;
        if Self::is_non_prim(res) {
            return Err(JsTrap::TypeError("Cannot convert object to primitive value".to_string()));
        }
        Ok(Some(res))
    }

    fn to_primitive_hint(
        &mut self,
        w: JsWord,
        hint: &str,
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if !Self::is_non_prim(w) {
            return Ok(w);
        }
        if let Some(prim) = self.try_symbol_to_primitive(w, hint, doc.as_deref_mut())? {
            return Ok(prim);
        }
        if let Some(oid) = w.as_obj_id() {
            let is_date = hint == "default"
                && self
                    .syms
                    .get("__date_ms")
                    .and_then(|s| self.objects.get(oid as usize).and_then(|o| self.shapes.lookup(o.shape, s)))
                    .is_some();
            if is_date {
                let s = self.call_word_or_to_string(w, doc)?;
                return Ok(s);
            }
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
            if let Some(f) = self.find_custom_obj_method(oid, "valueOf") {
                if self.is_callable_word(f) {
                    let res = self.call_word(f, w, &[], doc.as_deref_mut())?;
                    if !Self::is_non_prim(res) {
                        return Ok(res);
                    }
                }
            }
            if let Some(f) = self.find_custom_obj_method(oid, "toString") {
                if self.is_callable_word(f) {
                    let res = self.call_word(f, w, &[], doc.as_deref_mut())?;
                    if !Self::is_non_prim(res) {
                        return Ok(res);
                    }
                }
            }
            if self.has_custom_accessor(oid, "valueOf") || self.has_custom_accessor(oid, "toString") {
                let s = self.to_string_word(w, doc)?;
                return Ok(self.alloc_str(s));
            }
        }
        Ok(self.alloc_str(self.format_word(w)))
    }

    fn to_primitive_add(&mut self, w: JsWord, doc: Option<&mut Document>) -> Result<JsWord, JsTrap> {
        self.to_primitive_hint(w, "default", doc)
    }

    fn to_primitive_num(&mut self, w: JsWord, doc: Option<&mut Document>) -> Result<JsWord, JsTrap> {
        self.to_primitive_hint(w, "number", doc)
    }

    fn call_word_or_to_string(&mut self, w: JsWord, doc: Option<&mut Document>) -> Result<JsWord, JsTrap> {
        let sym = self.syms.intern("toString");
        match self.call_method_sym(w, sym, &[], doc) {
            Ok(v) if !Self::is_non_prim(v) => Ok(v),
            _ => Ok(self.alloc_str(self.format_word(w))),
        }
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
        if write_val.is_none() && opt && obj.is_nullish() {
            return Ok(JsWord::UNDEFINED);
        }
        if !self.proxy_targets.is_empty() && obj.as_obj_id().is_some_and(|oid| self.proxy_targets.contains_key(&oid)) {
            let k = self.format_word(idx);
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
        self.access_index_accessor_or_word(obj, idx, opt, None, doc)
    }

    fn set_index_accessor_or_word(
        &mut self,
        obj: JsWord,
        idx: JsWord,
        val: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        let _ = self.access_index_accessor_or_word(obj, idx, false, Some(val), doc)?;
        Ok(())
    }

    fn concat_words(&mut self, lhs: JsWord, rhs: JsWord) -> JsWord {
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

    fn gather_frame_args(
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

    fn exec_super_call_op(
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

    fn exec_super_method_op(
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

    fn finish_call_result(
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
        if matches!(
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
            return self.exec_slow_call_op(inst, op, fx, doc);
        }
        self.exec_slow_other_op(inst, op, fx, doc)
    }

    #[inline(never)]
    fn exec_slow_call_op(
        &mut self,
        inst: Inst,
        op: RegOp,
        fx: &mut FrameExec<'_>,
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        let (a, b, c) = (inst.a(), inst.b(), inst.c());
        let rb = self.get_r(fx.reg_base, fx.reg_len, b);
        let rc = self.get_r(fx.reg_base, fx.reg_len, c);
        match op {
            RegOp::Call => {
                let has_open = fx.open_base < self.frame_open_upvals.len();
                if has_open { self.flush_open_upvals_stack(fx.reg_base, fx.open_base); }
                let args = self.gather_frame_args(fx.reg_base, fx.reg_len, b.saturating_add(1), c);
                let mut push = None;
                let out = self.call_word_or_defer(
                    rb, JsWord::UNDEFINED, args.as_slice(), doc, &mut push,
                )?;
                self.finish_call_result(fx, a, has_open, push, out);
            }
            RegOp::CallMethod => {
                let site = fx.code.call_sites.get(c).copied()
                    .ok_or_else(|| JsTrap::RuntimeError("bad call site".to_string()))?;
                if site.optional && rb.is_nullish() {
                    self.set_r(fx.reg_base, fx.reg_len, a, JsWord::UNDEFINED);
                    return Ok(());
                }
                let argc = usize::from(site.argc);
                let has_open = fx.open_base < self.frame_open_upvals.len();
                if has_open { self.flush_open_upvals_stack(fx.reg_base, fx.open_base); }
                let args = self.gather_frame_args(
                    fx.reg_base, fx.reg_len, b.saturating_add(1), argc,
                );
                let mut push = None;
                let out = self
                    .call_method_sym_or_defer(rb, site.sym, args.as_slice(), doc, &mut push)
                    .map_err(|e| self.enrich_undef_trap(e, rb, fx.proto_id, fx.code, *fx.pc))?;
                self.finish_call_result(fx, a, has_open, push, out);
            }
            RegOp::NewCall => {
                let site = self.get_or_create_alloc_site(fx.proto_id, (*fx.pc).saturating_sub(1));
                let has_open = fx.open_base < self.frame_open_upvals.len();
                if has_open { self.flush_open_upvals_stack(fx.reg_base, fx.open_base); }
                let args = self.gather_frame_args(fx.reg_base, fx.reg_len, b.saturating_add(1), c);
                let mut push = None;
                let out = self.new_call_at_site_or_defer(rb, args.as_slice(), doc, site, &mut push)
                    .map_err(|e| self.enrich_undef_trap(e, rb, fx.proto_id, fx.code, *fx.pc))?;
                self.finish_call_result(fx, a, has_open, push, out);
            }
            RegOp::SuperCall => {
                let args = self.gather_frame_args(fx.reg_base, fx.reg_len, b, c);
                self.exec_super_call_op(fx, a, args.as_slice(), doc)?;
            }
            RegOp::SuperMethod => {
                let site = fx.code.call_sites.get(c).copied()
                    .ok_or_else(|| JsTrap::RuntimeError("bad call site".to_string()))?;
                let args = self.gather_frame_args(
                    fx.reg_base, fx.reg_len, b, usize::from(site.argc),
                );
                self.exec_super_method_op(fx, a, site.sym, args.as_slice(), doc)?;
            }
            RegOp::CallMethodWide => {
                let site_idx = fx.code.ops.get(*fx.pc).map_or(0, |i| i.0 as usize);
                *fx.pc = fx.pc.saturating_add(1);
                let site = fx.code.call_sites.get(site_idx).copied()
                    .ok_or_else(|| JsTrap::RuntimeError("bad call site".to_string()))?;
                if site.optional && rb.is_nullish() {
                    self.set_r(fx.reg_base, fx.reg_len, a, JsWord::UNDEFINED);
                    return Ok(());
                }
                let args = self.gather_frame_args(
                    fx.reg_base, fx.reg_len, b.saturating_add(1), usize::from(site.argc),
                );
                let has_open = fx.open_base < self.frame_open_upvals.len();
                if has_open { self.flush_open_upvals_stack(fx.reg_base, fx.open_base); }
                let mut push = None;
                let out = self
                    .call_method_sym_or_defer(rb, site.sym, args.as_slice(), doc, &mut push)?;
                self.finish_call_result(fx, a, has_open, push, out);
            }
            RegOp::SuperMethodWide => {
                let site_idx = fx.code.ops.get(*fx.pc).map_or(0, |i| i.0 as usize);
                *fx.pc = fx.pc.saturating_add(1);
                let site = fx.code.call_sites.get(site_idx).copied()
                    .ok_or_else(|| JsTrap::RuntimeError("bad call site".to_string()))?;
                let args = self.gather_frame_args(
                    fx.reg_base, fx.reg_len, b, usize::from(site.argc),
                );
                self.exec_super_method_op(fx, a, site.sym, args.as_slice(), doc)?;
            }
            RegOp::CallSpread => {
                let args = rc.as_arr_id()
                    .and_then(|aid| self.arrays.get(aid as usize).cloned())
                    .unwrap_or_default();
                let has_open = fx.open_base < self.frame_open_upvals.len();
                if has_open { self.flush_open_upvals_stack(fx.reg_base, fx.open_base); }
                let mut push = None;
                let out = self.call_word_or_defer(rb, JsWord::UNDEFINED, &args, doc, &mut push)?;
                self.finish_call_result(fx, a, has_open, push, out);
            }
            RegOp::CallMethodSpread => {
                let site_idx = fx.code.ops.get(*fx.pc).map_or(0, |i| i.0 as usize);
                *fx.pc = fx.pc.saturating_add(1);
                let site = fx.code.call_sites.get(site_idx).copied()
                    .ok_or_else(|| JsTrap::RuntimeError("bad call site".to_string()))?;
                let args = rc.as_arr_id()
                    .and_then(|aid| self.arrays.get(aid as usize).cloned())
                    .unwrap_or_default();
                let has_open = fx.open_base < self.frame_open_upvals.len();
                if has_open { self.flush_open_upvals_stack(fx.reg_base, fx.open_base); }
                let mut push = None;
                let out = self.call_method_sym_or_defer(rb, site.sym, &args, doc, &mut push)?;
                self.finish_call_result(fx, a, has_open, push, out);
            }
            RegOp::NewCallSpread => {
                let site = self.get_or_create_alloc_site(fx.proto_id, (*fx.pc).saturating_sub(1));
                let args = rc.as_arr_id()
                    .and_then(|aid| self.arrays.get(aid as usize).cloned())
                    .unwrap_or_default();
                let has_open = fx.open_base < self.frame_open_upvals.len();
                if has_open { self.flush_open_upvals_stack(fx.reg_base, fx.open_base); }
                let mut push = None;
                let out = self.new_call_at_site_or_defer(rb, &args, doc, site, &mut push)?;
                self.finish_call_result(fx, a, has_open, push, out);
            }
            RegOp::SuperCallSpread => {
                let args = rb.as_arr_id()
                    .and_then(|aid| self.arrays.get(aid as usize).cloned())
                    .unwrap_or_default();
                self.exec_super_call_op(fx, a, &args, doc)?;
            }
            RegOp::SuperMethodSpread => {
                let site_idx = fx.code.ops.get(*fx.pc).map_or(0, |i| i.0 as usize);
                *fx.pc = fx.pc.saturating_add(1);
                let site = fx.code.call_sites.get(site_idx).copied()
                    .ok_or_else(|| JsTrap::RuntimeError("bad call site".to_string()))?;
                let args = rb.as_arr_id()
                    .and_then(|aid| self.arrays.get(aid as usize).cloned())
                    .unwrap_or_default();
                self.exec_super_method_op(fx, a, site.sym, &args, doc)?;
            }
            _ => {}
        }
        Ok(())
    }

    #[inline(never)]
    fn exec_slow_other_op(
        &mut self,
        inst: Inst,
        op: RegOp,
        fx: &mut FrameExec<'_>,
        mut doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        let (a, b, c) = (inst.a(), inst.b(), inst.c());
        let rb = self.get_r(fx.reg_base, fx.reg_len, b);
        let rc = self.get_r(fx.reg_base, fx.reg_len, c);
        match op {
            RegOp::LoadConst => self.set_r(fx.reg_base, fx.reg_len, a, fx.code.consts.get(inst.bx()).copied().unwrap_or(JsWord::UNDEFINED)),
            RegOp::LoadInt => self.set_r(fx.reg_base, fx.reg_len, a, JsWord::from_int(inst.sbx())),
            RegOp::LoadSpec => {
                let v = match b {
                    1 => JsWord::NULL,
                    2 => JsWord::FALSE,
                    3 => JsWord::TRUE,
                    4 => self.current_new_target,
                    5 => self.current_import_meta_object()?,
                    _ => JsWord::UNDEFINED,
                };
                self.set_r(fx.reg_base, fx.reg_len, a, v);
            }
            RegOp::Move => self.set_r(fx.reg_base, fx.reg_len, a, rb),
            RegOp::LoadGlobal => {
                let sym = fx.code.syms.get(inst.bx()).copied().unwrap_or(SymId(0));
                let val = if let Some(&v) = self.globals.get(&sym) {
                    v
                } else {
                    self.get_prop_non_obj(JsWord::from_host(HostBuiltin::Window), sym, doc.as_deref())?
                };
                self.set_r(fx.reg_base, fx.reg_len, a, val);
            }
            RegOp::StoreGlobal => {
                let sym = fx.code.syms.get(inst.bx()).copied().unwrap_or(SymId(0));
                let va = self.get_r(fx.reg_base, fx.reg_len, a);
                self.set_window_prop(sym, va)?;
            }
            RegOp::StoreGlobalConst => {
                let sym = fx.code.syms.get(inst.bx()).copied().unwrap_or(SymId(0));
                let name = self.syms.resolve(sym);
                if is_forbidden_global(name) { return Err(JsTrap::DynamicCodeForbidden); }
                let va = self.get_r(fx.reg_base, fx.reg_len, a);
                self.const_globals.insert(sym);
                self.globals.insert(sym, va);
            }
            RegOp::AddGlobal => {
                let sym = fx.code.syms.get(c).copied().unwrap_or(SymId(0));
                let cur = self.globals.get(&sym).copied().unwrap_or(JsWord::UNDEFINED);
                let next = if let (Some(lv), Some(rv)) = (cur.as_int(), rb.as_int()) {
                    lv.checked_add(rv)
                        .map_or_else(|| JsWord::from_f64(f64::from(lv) + f64::from(rv)), JsWord::from_int)
                } else {
                    let lc = if Self::is_non_prim(cur) { self.to_primitive_add(cur, doc.as_deref_mut())? } else { cur };
                    let rc_p = if Self::is_non_prim(rb) { self.to_primitive_add(rb, doc)? } else { rb };
                    if lc.as_str_id().is_some() || rc_p.as_str_id().is_some() {
                        self.concat_words(lc, rc_p)
                    } else if lc.is_bigint() || rc_p.is_bigint() {
                        self.eval_bigint_binop(RegOp::Add, lc, rc_p)?
                    } else {
                        JsWord::from_num(self.to_num(lc) + self.to_num(rc_p))
                    }
                };
                self.set_window_prop(sym, next)?;
                self.set_r(fx.reg_base, fx.reg_len, a, next);
            }
            RegOp::LoadUpval => {
                let bx = inst.bx();
                let v = if bx < fx.upval_len {
                    self.upval_root_stack
                        .get(fx.upval_base.saturating_add(bx))
                        .and_then(|&uid| self.upvals.get(uid as usize).copied())
                        .unwrap_or(JsWord::UNDEFINED)
                } else {
                    JsWord::UNDEFINED
                };
                self.set_r(fx.reg_base, fx.reg_len, a, v);
            }
            RegOp::StoreUpval => {
                let bx = inst.bx();
                if bx < fx.upval_len {
                    if let Some(&uid) = self.upval_root_stack.get(fx.upval_base.saturating_add(bx)) {
                        let va = self.get_r(fx.reg_base, fx.reg_len, a);
                        if let Some(slot) = self.upvals.get_mut(uid as usize) { *slot = va; }
                    }
                }
            }
            RegOp::Add | RegOp::AddInt | RegOp::AddNum => {
                let lb = if Self::is_non_prim(rb) { self.to_primitive_add(rb, doc.as_deref_mut())? } else { rb };
                let lc = if Self::is_non_prim(rc) { self.to_primitive_add(rc, doc)? } else { rc };
                let v = if lb.as_str_id().is_some() || lc.as_str_id().is_some() {
                    self.concat_words(lb, lc)
                } else if lb.is_bigint() || lc.is_bigint() {
                    self.eval_bigint_binop(RegOp::Add, lb, lc)?
                } else {
                    JsWord::from_num(self.to_num(lb) + self.to_num(lc))
                };
                self.set_r(fx.reg_base, fx.reg_len, a, v);
            }
            RegOp::Sub | RegOp::Mul | RegOp::Div | RegOp::Mod | RegOp::Pow
            | RegOp::BitAnd | RegOp::BitOr | RegOp::BitXor | RegOp::Shl | RegOp::Shr => {
                let pb = if Self::is_non_prim(rb) { self.to_primitive_num(rb, doc.as_deref_mut())? } else { rb };
                let pc_v = if Self::is_non_prim(rc) { self.to_primitive_num(rc, doc)? } else { rc };
                let v = if pb.is_bigint() || pc_v.is_bigint() {
                    self.eval_bigint_binop(op, pb, pc_v)?
                } else {
                    match op {
                        RegOp::Sub => JsWord::from_num(self.to_num(pb) - self.to_num(pc_v)),
                        RegOp::Mul => JsWord::from_num(self.to_num(pb) * self.to_num(pc_v)),
                        RegOp::Div => {
                            let r = self.to_num(pc_v);
                            JsWord::from_f64(if r == 0.0 { f64::NAN } else { self.to_num(pb) / r })
                        }
                        RegOp::Mod => {
                            let r = self.to_num(pc_v);
                            JsWord::from_f64(if r == 0.0 { f64::NAN } else { self.to_num(pb) % r })
                        }
                        RegOp::Pow => JsWord::from_num(self.to_num(pb).powf(self.to_num(pc_v))),
                        RegOp::BitAnd => JsWord::from_int(js_to_int32(self.to_num(pb)) & js_to_int32(self.to_num(pc_v))),
                        RegOp::BitOr => JsWord::from_int(js_to_int32(self.to_num(pb)) | js_to_int32(self.to_num(pc_v))),
                        RegOp::BitXor => JsWord::from_int(js_to_int32(self.to_num(pb)) ^ js_to_int32(self.to_num(pc_v))),
                        RegOp::Shl => JsWord::from_int(js_to_int32(self.to_num(pb)).wrapping_shl(js_to_uint32(self.to_num(pc_v)) & 31)),
                        RegOp::Shr => JsWord::from_int(js_to_int32(self.to_num(pb)).wrapping_shr(js_to_uint32(self.to_num(pc_v)) & 31)),
                        _ => JsWord::UNDEFINED,
                    }
                };
                self.set_r(fx.reg_base, fx.reg_len, a, v);
            }
            RegOp::Ushr => {
                let pb = if Self::is_non_prim(rb) { self.to_primitive_num(rb, doc.as_deref_mut())? } else { rb };
                let pc_v = if Self::is_non_prim(rc) { self.to_primitive_num(rc, doc)? } else { rc };
                if pb.is_bigint() || pc_v.is_bigint() {
                    return Err(JsTrap::TypeError("BigInts have no unsigned right shift".to_string()));
                }
                self.set_r(fx.reg_base, fx.reg_len, a, JsWord::from_num(f64::from(js_to_uint32(self.to_num(pb)).wrapping_shr(js_to_uint32(self.to_num(pc_v)) & 31))));
            }
            RegOp::Eq => self.set_r(fx.reg_base, fx.reg_len, a, JsWord::from_bool(self.loose_eq(rb, rc))),
            RegOp::Neq => self.set_r(fx.reg_base, fx.reg_len, a, JsWord::from_bool(!self.loose_eq(rb, rc))),
            RegOp::StrictEq => self.set_r(fx.reg_base, fx.reg_len, a, JsWord::from_bool(self.strict_eq(rb, rc))),
            RegOp::StrictNeq => self.set_r(fx.reg_base, fx.reg_len, a, JsWord::from_bool(!self.strict_eq(rb, rc))),
            RegOp::Lt | RegOp::Le | RegOp::Gt | RegOp::Ge => {
                let pb = if Self::is_non_prim(rb) { self.to_primitive_num(rb, doc.as_deref_mut())? } else { rb };
                let pc_v = if Self::is_non_prim(rc) { self.to_primitive_num(rc, doc)? } else { rc };
                let s1 = pb.as_str_id().filter(|id| !self.sym_descs.contains_key(id)).and_then(|id| self.strings.get(id as usize));
                let s2 = pc_v.as_str_id().filter(|id| !self.sym_descs.contains_key(id)).and_then(|id| self.strings.get(id as usize));
                let res = if let (Some(a_str), Some(b_str)) = (s1, s2) {
                    let ord = a_str.encode_utf16().cmp(b_str.encode_utf16());
                    match op {
                        RegOp::Lt => ord.is_lt(),
                        RegOp::Le => ord.is_le(),
                        RegOp::Gt => ord.is_gt(),
                        _ => ord.is_ge(),
                    }
                } else if pb.is_bigint() || pc_v.is_bigint() {
                    self.eval_bigint_cmp(op, pb, pc_v)
                } else {
                    let (lb, lc) = (self.to_num(pb), self.to_num(pc_v));
                    match op {
                        RegOp::Lt => lb < lc,
                        RegOp::Le => lb <= lc,
                        RegOp::Gt => lb > lc,
                        _ => lb >= lc,
                    }
                };
                self.set_r(fx.reg_base, fx.reg_len, a, JsWord::from_bool(res));
            }
            RegOp::InOp => {
                let found = self.eval_in_op(rb, rc, doc)?;
                self.set_r(fx.reg_base, fx.reg_len, a, JsWord::from_bool(found));
            }
            RegOp::Neg => {
                let pb = if Self::is_non_prim(rb) { self.to_primitive_num(rb, doc)? } else { rb };
                let v = if let Some(bid) = pb.as_bigint_id() {
                    self.alloc_bigint(self.bigint_val(bid).wrapping_neg())?
                } else {
                    JsWord::from_num(-self.to_num(pb))
                };
                self.set_r(fx.reg_base, fx.reg_len, a, v);
            }
            RegOp::Not => self.set_r(fx.reg_base, fx.reg_len, a, JsWord::from_bool(!self.is_truthy(rb))),
            RegOp::BitNot => {
                let pb = if Self::is_non_prim(rb) { self.to_primitive_num(rb, doc)? } else { rb };
                let v = if let Some(bid) = pb.as_bigint_id() {
                    self.alloc_bigint(!self.bigint_val(bid))?
                } else {
                    JsWord::from_int(!js_to_int32(self.to_num(pb)))
                };
                self.set_r(fx.reg_base, fx.reg_len, a, v);
            }
            RegOp::Typeof => {
                let s = if rb.as_str_id().is_some_and(|sid| self.sym_descs.contains_key(&sid)) {
                    "symbol"
                } else if rb.as_nat_id().is_some_and(|nid| matches!(self.native_fns.get(nid as usize), Some(NativeFn::ReflectObj))) {
                    "object"
                } else if !self.proxy_targets.is_empty() && rb.as_obj_id().is_some_and(|oid| self.proxy_targets.contains_key(&oid)) {
                    if self.is_callable_word(rb) { "function" } else { "object" }
                } else {
                    self.typeof_word(rb)
                };
                let w = self.alloc_str(s.to_string());
                self.set_r(fx.reg_base, fx.reg_len, a, w);
            }
            RegOp::Jump => *fx.pc = ((*fx.pc as i32) + inst.sbx()) as usize,
            RegOp::JumpIfFalse => if !self.is_truthy(self.get_r(fx.reg_base, fx.reg_len, a)) { *fx.pc = ((*fx.pc as i32) + inst.sbx()) as usize; },
            RegOp::JumpIfTrue => if self.is_truthy(self.get_r(fx.reg_base, fx.reg_len, a)) { *fx.pc = ((*fx.pc as i32) + inst.sbx()) as usize; },
            RegOp::JumpIfNullish => if self.get_r(fx.reg_base, fx.reg_len, a).is_nullish() { *fx.pc = ((*fx.pc as i32) + inst.sbx()) as usize; },
            RegOp::NewObj => {
                let site = self.get_or_create_alloc_site(fx.proto_id, (*fx.pc).saturating_sub(1));
                let o = self.alloc_obj_at_site(None, site)?;
                self.set_r(fx.reg_base, fx.reg_len, a, o);
            }
            RegOp::NewArr => {
                let mut items = Vec::with_capacity(c);
                for idx in b..b.saturating_add(c) { items.push(self.get_r(fx.reg_base, fx.reg_len, idx)); }
                let arr = self.alloc_arr(items)?;
                self.set_r(fx.reg_base, fx.reg_len, a, arr);
            }
            RegOp::GetPropIC => { let v = self.get_prop_ic(rb, fx.proto_id, c, false, doc)?; self.set_r(fx.reg_base, fx.reg_len, a, v); }
            RegOp::GetPropOpt => { let v = self.get_prop_ic(rb, fx.proto_id, c, true, doc)?; self.set_r(fx.reg_base, fx.reg_len, a, v); }
            RegOp::SetPropIC => {
                let obj = self.get_r(fx.reg_base, fx.reg_len, a);
                self.set_prop_ic(obj, rb, fx.proto_id, c, doc)?;
            }
            RegOp::GetIndex | RegOp::GetIndexOpt => {
                let opt = op == RegOp::GetIndexOpt;
                let v = self.get_index_accessor_or_word(rb, rc, opt, doc)?;
                self.set_r(fx.reg_base, fx.reg_len, a, v);
            }
            RegOp::SetIndex => {
                let obj = self.get_r(fx.reg_base, fx.reg_len, a);
                self.set_index_accessor_or_word(obj, rb, rc, doc)?;
            }
            RegOp::MakeClosure => {
                let cl = self.alloc_closure_stack(inst.bx() as u32, fx.reg_base, fx.upval_base, fx.upval_len, fx.open_base)?;
                self.set_r(fx.reg_base, fx.reg_len, a, cl);
            }
            RegOp::MakeClass => {
                let tmpl_cid = inst.bx() as u32;
                let cid = self.instantiate_runtime_class(tmpl_cid)?;
                self.capture_class_upvals_stack(cid, fx.reg_base, fx.upval_base, fx.upval_len, fx.open_base);
                if let Some(parent_sym) = self.classes.get(cid as usize).and_then(|c| c.parent_name) {
                    let parent_w = self.globals.get(&parent_sym).copied().unwrap_or(JsWord::UNDEFINED);
                    self.class_parents.insert(cid, parent_w);
                }
                let cls_w = JsWord::from_class_id(cid);
                self.set_r(fx.reg_base, fx.reg_len, a, cls_w);
                if let Some(init_pid) = self.classes.get(cid as usize).and_then(|c| c.static_fields_init) {
                    let has_open = fx.open_base < self.frame_open_upvals.len();
                    if has_open {
                        self.flush_open_upvals_stack(fx.reg_base, fx.open_base);
                    }
                    let _ = self.exec_class_frame(init_pid, cls_w, &[], doc)?;
                    if has_open {
                        self.reload_open_upvals_stack(fx.reg_base, fx.open_base);
                    }
                }
            }
            RegOp::TryPush => {
                let is_catch = a != 0;
                fx.try_stack.push((((*fx.pc as i32) + inst.sbx()) as usize, is_catch));
                if is_catch {
                    self.catch_depth = self.catch_depth.saturating_add(1);
                }
            }
            RegOp::TryPop => {
                if let Some((_, is_catch)) = fx.try_stack.pop() {
                    if is_catch {
                        self.catch_depth = self.catch_depth.saturating_sub(1);
                    }
                }
            }
            RegOp::Throw => {
                let exc = self.get_r(fx.reg_base, fx.reg_len, a);
                self.last_exc = exc;
                let msg = self.format_thrown_word(exc);
                return Err(JsTrap::RuntimeError(msg));
            }
            RegOp::LoadExc => {
                let exc = self.last_exc;
                self.last_exc = JsWord::UNDEFINED;
                self.set_r(fx.reg_base, fx.reg_len, a, exc);
            }
            RegOp::Await => {
                if !fx.code.is_async {
                    let has_open = fx.open_base < self.frame_open_upvals.len();
                    if has_open { self.flush_open_upvals_stack(fx.reg_base, fx.open_base); }
                    self.drain_microtasks(doc)?;
                    if has_open { self.reload_open_upvals_stack(fx.reg_base, fx.open_base); }
                }
                let val = if let Some(pid) = rb.as_prom_id() {
                    if let Some((settled, rejected, pv)) = self
                        .promises
                        .get(pid as usize)
                        .map(|p| (p.settled, p.rejected, p.value))
                    {
                        if !settled {
                            if fx.code.is_async {
                                *fx.suspend_prom = Some((pid, a as u8));
                                return Ok(());
                            }
                            JsWord::UNDEFINED
                        } else if rejected {
                            self.last_exc = pv;
                            return Err(JsTrap::RuntimeError(self.format_thrown_word(pv)));
                        } else {
                            pv
                        }
                    } else {
                        JsWord::UNDEFINED
                    }
                } else {
                    rb
                };
                self.set_r(fx.reg_base, fx.reg_len, a, val);
            }
            RegOp::ToStr => { let s = self.to_string_word(rb, doc)?; let w = self.alloc_str(s); self.set_r(fx.reg_base, fx.reg_len, a, w); }
            RegOp::Concat => {
                let w = self.concat_words(rb, rc);
                self.set_r(fx.reg_base, fx.reg_len, a, w);
            }
            RegOp::IterLen => {
                let n = if let Some(aid) = rb.as_arr_id() { self.arrays.get(aid as usize).map_or(0, Vec::len) }
                else if let Some(sid) = rb.as_str_id() { self.strings.get(sid as usize).map_or(0, |s| s.chars().count()) }
                else if let Some(uid) = rb.as_u8a_id() { self.u8arrays.get(uid as usize).map_or(0, Vec::len) }
                else { 0 };
                self.set_r(fx.reg_base, fx.reg_len, a, JsWord::from_int(n as i32));
            }
            RegOp::GetPropICWide => {
                let site = fx.code.ops.get(*fx.pc).map_or(0, |i| i.0 as usize);
                *fx.pc = fx.pc.saturating_add(1);
                let v = self.get_prop_ic(rb, fx.proto_id, site, false, doc)?;
                self.set_r(fx.reg_base, fx.reg_len, a, v);
            }
            RegOp::GetPropOptWide => {
                let site = fx.code.ops.get(*fx.pc).map_or(0, |i| i.0 as usize);
                *fx.pc = fx.pc.saturating_add(1);
                let v = self.get_prop_ic(rb, fx.proto_id, site, true, doc)?;
                self.set_r(fx.reg_base, fx.reg_len, a, v);
            }
            RegOp::SetPropICWide => {
                let site = fx.code.ops.get(*fx.pc).map_or(0, |i| i.0 as usize);
                *fx.pc = fx.pc.saturating_add(1);
                let obj = self.get_r(fx.reg_base, fx.reg_len, a);
                self.set_prop_ic(obj, rb, fx.proto_id, site, doc)?;
            }
            RegOp::LoadArgs => {
                let items = self.value_stack
                    .get(fx.args_base..fx.args_base.saturating_add(fx.args_len))
                    .map(<[JsWord]>::to_vec)
                    .unwrap_or_default();
                let arr = self.alloc_arr(items)?;
                self.set_r(fx.reg_base, fx.reg_len, a, arr);
            }
            RegOp::NewRegex => {
                let pat = self.format_word(rb);
                let flg = self.format_word(rc);
                let re = self.alloc_regexp(&pat, &flg)?;
                self.set_r(fx.reg_base, fx.reg_len, a, re);
            }
            RegOp::ObjKeys => {
                let keys = self.collect_obj_keys(rb);
                let arr = self.alloc_arr(keys)?;
                self.set_r(fx.reg_base, fx.reg_len, a, arr);
            }
            RegOp::DeleteProp | RegOp::DeleteIndex => {
                let k = self.format_word(rc);
                let ok = self.delete_prop_name(rb, &k)?;
                self.set_r(fx.reg_base, fx.reg_len, a, JsWord::from_bool(ok));
            }
            RegOp::Instanceof => {
                let matched = self.eval_instanceof_mut(rb, rc, doc)?;
                self.set_r(fx.reg_base, fx.reg_len, a, JsWord::from_bool(matched));
            }
            RegOp::ArrayPush => {
                let arr_w = self.get_r(fx.reg_base, fx.reg_len, a);
                if let Some(aid) = arr_w.as_arr_id() {
                    if let Some(v) = self.arrays.get_mut(aid as usize) {
                        v.push(rb);
                    }
                }
            }
            RegOp::IterInit => {
                let iter = self
                    .eval_iter_init(rb, doc)
                    .map_err(|e| self.enrich_undef_trap(e, rb, fx.proto_id, fx.code, *fx.pc))?;
                self.set_r(fx.reg_base, fx.reg_len, a, iter);
            }
            RegOp::IterStep => {
                let has_next = self.eval_iter_step(rb, rc, doc).map_err(|e| self.enrich_undef_trap(e, rb, fx.proto_id, fx.code, *fx.pc))?;
                self.set_r(fx.reg_base, fx.reg_len, a, JsWord::from_bool(has_next));
            }
            RegOp::IterVal => self.set_r(fx.reg_base, fx.reg_len, a, self.iter_cur_val),
            RegOp::NewTarget => self.set_r(fx.reg_base, fx.reg_len, a, self.current_new_target),
            RegOp::ObjectSpread => {
                let dst = self.get_r(fx.reg_base, fx.reg_len, a);
                crate::reg_intrinsics::copy_own_enumerable(self, dst, rb)?;
            }
            RegOp::ArraySpread => {
                let arr_w = self.get_r(fx.reg_base, fx.reg_len, a);
                let vals = self
                    .collect_iterable_words(rb, doc)
                    .map_err(|e| self.enrich_undef_trap(e, rb, fx.proto_id, fx.code, *fx.pc))?;
                if let Some(aid) = arr_w.as_arr_id() {
                    if let Some(v) = self.arrays.get_mut(aid as usize) {
                        v.extend(vals);
                    }
                }
            }
            RegOp::DefineClassMethod => {
                let pid = fx.code.ops.get(*fx.pc).map_or(0, |i| i.0);
                *fx.pc = fx.pc.saturating_add(1);
                let cls_w = self.get_r(fx.reg_base, fx.reg_len, a);
                let key_str = self.format_word(rb);
                let is_static = (c & 1) != 0;
                let kind = c >> 1;
                let fn_w = self.alloc_closure_stack(pid, fx.reg_base, fx.upval_base, fx.upval_len, fx.open_base)?;
                if is_static {
                    if kind == 0 {
                        self.set_obj_prop_name_doc(cls_w, &key_str, fn_w, doc)?;
                    } else if let Some(oid) = self.ensure_callable_props_oid(cls_w)? {
                        let sym = self.syms.intern(&key_str);
                        let (g, s) = self.get_accessor(oid, sym).unwrap_or((JsWord::UNDEFINED, JsWord::UNDEFINED));
                        self.set_accessor(oid, sym, if kind == 1 { fn_w } else { g }, if kind == 2 { fn_w } else { s });
                    }
                } else if let Some(proto_w) = self.resolve_proto_prop_mut(cls_w)? {
                    if let Some(poid) = proto_w.as_obj_id() {
                        let msym = self.syms.intern(&key_str);
                        if kind == 0 {
                            self.set_obj_slot_sym(poid, msym, fn_w)?;
                            self.set_prop_flags(poid, msym, 2);
                        } else {
                            let (g, s) = self.get_accessor(poid, msym).unwrap_or((JsWord::UNDEFINED, JsWord::UNDEFINED));
                            self.set_accessor(poid, msym, if kind == 1 { fn_w } else { g }, if kind == 2 { fn_w } else { s });
                        }
                    }
                }
            }
            RegOp::CloseUpval => {
                let from_reg = a as u8;
                let mut write_idx = fx.open_base;
                for read_idx in fx.open_base..self.frame_open_upvals.len() {
                    let (r, uid) = self.frame_open_upvals[read_idx];
                    if r >= from_reg {
                        let val = self.get_r(fx.reg_base, fx.reg_len, usize::from(r));
                        if let Some(slot) = self.upvals.get_mut(uid as usize) {
                            *slot = val;
                        }
                    } else {
                        self.frame_open_upvals[write_idx] = (r, uid);
                        write_idx = write_idx.saturating_add(1);
                    }
                }
                self.frame_open_upvals.truncate(write_idx);
            }
            RegOp::LoadModuleNs => {
                let spec_w = fx.code.consts.get(inst.bx()).copied().unwrap_or(JsWord::UNDEFINED);
                let spec = self.format_word(spec_w);
                let resolved = self.resolve_module_specifier(&spec)?;
                let ns = if let Some(&w) = self.module_namespaces.get(&resolved) {
                    w
                } else if let Some(src) = self.module_sources.get(&resolved).cloned() {
                    let _ = self.eval_module_with_doc(&resolved, &src, doc)?;
                    self.module_namespaces
                        .get(&resolved)
                        .copied()
                        .unwrap_or(JsWord::UNDEFINED)
                } else if self.current_module_ns.is_some() {
                    if !self.requested_modules.contains(&resolved) {
                        self.requested_modules.push(resolved.clone());
                    }
                    return Err(JsTrap::RuntimeError(format!(
                        "ReferenceError: Cannot find module '{resolved}'"
                    )));
                } else {
                    JsWord::UNDEFINED
                };
                self.set_r(fx.reg_base, fx.reg_len, a, ns);
            }
            RegOp::ExportProp => {
                if let Some(oid) = self.current_module_ns.and_then(|w| w.as_obj_id()) {
                    let sym = fx.code.syms.get(inst.bx()).copied().unwrap_or(SymId(0));
                    let val = self.get_r(fx.reg_base, fx.reg_len, a);
                    self.set_obj_slot_sym(oid, sym, val)?;
                }
            }
            RegOp::ExportStar => {
                if let Some(dst_oid) = self.current_module_ns.and_then(|w| w.as_obj_id()) {
                    let src_w = self.get_r(fx.reg_base, fx.reg_len, a);
                    if let Some(src_oid) = src_w.as_obj_id() {
                        let pairs = self
                            .objects
                            .get(src_oid as usize)
                            .map(|o| {
                                self.shapes
                                    .prop_syms(o.shape)
                                    .into_iter()
                                    .zip(o.slots.iter().copied())
                                    .filter(|&(sym, _)| self.syms.resolve(sym) != "default")
                                    .collect::<Vec<_>>()
                            })
                            .unwrap_or_default();
                        for (sym, val) in pairs {
                            self.set_obj_slot_sym(dst_oid, sym, val)?;
                        }
                    }
                }
            }
            RegOp::DynamicImport => {
                let spec_raw = self.to_string_word(rb, doc.as_deref_mut())?;
                let prom = self.exec_dynamic_import(&spec_raw, doc)?;
                self.set_r(fx.reg_base, fx.reg_len, a, prom);
            }
            RegOp::SetObjLitProto => {
                let target = self.get_r(fx.reg_base, fx.reg_len, a);
                self.exec_set_obj_lit_proto(target, rb)?;
            }
            RegOp::Yield => {
                if fx.code.is_generator && !fx.code.is_async {
                    self.pending_yield = Some((a as u8, rb));
                    return Ok(());
                }
            }
            _ => {}
        }
        Ok(())
    }

    #[cold]
    fn enrich_undef_trap(
        &self,
        trap: JsTrap,
        target: JsWord,
        proto_id: u32,
        code: &crate::reg_bytecode::RegProtoCode,
        cur_pc: usize,
    ) -> JsTrap {
        if !target.is_nullish() {
            return trap;
        }
        let JsTrap::TypeError(mut msg) = trap else {
            return trap;
        };
        let end = cur_pc.saturating_sub(1);
        let start = end.saturating_sub(24);
        let mut syms = Vec::new();
        for p in (start..end).rev() {
            if let Some(sym) = self.cold_inst_symbol(proto_id, code, p) {
                let name = self.syms.resolve(sym);
                if !name.starts_with(SENTINEL_CHAR) {
                    syms.push(name.to_string());
                    if syms.len() >= 3 {
                        break;
                    }
                }
            }
        }
        if !syms.is_empty() {
            msg.push_str(&format!(" (via {}@{proto_id}:{cur_pc})", syms.join("<-")));
        }
        JsTrap::TypeError(msg)
    }

    fn eval_iter_init(&mut self, src: JsWord, mut doc: Option<&mut Document>) -> Result<JsWord, JsTrap> {
        let is_sym = src.as_str_id().is_some_and(|sid| self.sym_descs.contains_key(&sid));
        if src.as_arr_id().is_some()
            || (src.as_str_id().is_some() && !is_sym)
            || src.as_u8a_id().is_some()
        {
            return Ok(src);
        }
        if src.is_nullish() {
            return Err(JsTrap::TypeError(format!("{} is not iterable", self.format_word(src))));
        }
        let sym_w = self.get_symbol_static_prop("iterator")?.unwrap_or(JsWord::UNDEFINED);
        let iter_fn = self.get_index_word(src, sym_w, false, doc.as_deref_mut())?;
        if !self.is_callable_word(iter_fn) {
            return Err(JsTrap::TypeError(format!("{} is not iterable", self.format_word(src))));
        }
        let iter_obj = self.call_word(iter_fn, src, &[], doc)?;
        if !Self::is_non_prim(iter_obj) {
            return Err(JsTrap::TypeError("Iterator result is not an object".to_string()));
        }
        Ok(iter_obj)
    }

    fn eval_iter_step(
        &mut self,
        iter_w: JsWord,
        idx_w: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<bool, JsTrap> {
        let idx = idx_w.as_int().unwrap_or(0).max(0) as usize;
        if let Some(aid) = iter_w.as_arr_id() {
            if let Some(&v) = self.arrays.get(aid as usize).and_then(|a| a.get(idx)) {
                self.iter_cur_val = v;
                return Ok(true);
            }
            self.iter_cur_val = JsWord::UNDEFINED;
            return Ok(false);
        }
        if let Some(sid) = iter_w.as_str_id() {
            if !self.sym_descs.contains_key(&sid) {
                if let Some(ch) = self.strings.get(sid as usize).and_then(|s| s.chars().nth(idx)) {
                    self.iter_cur_val = self.alloc_str(ch.to_string());
                    return Ok(true);
                }
                self.iter_cur_val = JsWord::UNDEFINED;
                return Ok(false);
            }
        }
        if let Some(uid) = iter_w.as_u8a_id() {
            if let Some(&b) = self.u8arrays.get(uid as usize).and_then(|u| u.get(idx)) {
                self.iter_cur_val = JsWord::from_int(i32::from(b));
                return Ok(true);
            }
            self.iter_cur_val = JsWord::UNDEFINED;
            return Ok(false);
        }
        let next_sym = self.syms.intern("next");
        let step = self.call_method_sym(iter_w, next_sym, &[], doc.as_deref_mut())?;
        if !Self::is_non_prim(step) {
            return Err(JsTrap::TypeError("Iterator result is not an object".to_string()));
        }
        let done_w = self.get_prop_by_name_val(step, "done", doc.as_deref_mut())?;
        self.iter_cur_val = self.get_prop_by_name_val(step, "value", doc)?;
        if self.is_truthy(done_w) {
            return Ok(false);
        }
        Ok(true)
    }

    pub(crate) fn collect_iterable_words(
        &mut self,
        src: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<Vec<JsWord>, JsTrap> {
        let iter = self.eval_iter_init(src, doc.as_deref_mut())?;
        let mut out = Vec::new();
        for idx in 0..1_048_576usize {
            if !self.eval_iter_step(iter, JsWord::from_int(idx as i32), doc.as_deref_mut())? {
                return Ok(out);
            }
            out.push(self.iter_cur_val);
        }
        Err(JsTrap::HeapLimitExceeded)
    }

    pub(crate) fn collect_obj_keys(&mut self, obj_w: JsWord) -> Vec<JsWord> {
        let mut cur_w = obj_w;
        if !self.proxy_targets.is_empty() {
            if let Some(oid) = obj_w.as_obj_id() {
                if let Some(&(target, handler)) = self.proxy_targets.get(&oid) {
                    if target == JsWord::UNDEFINED {
                        return Vec::new();
                    }
                    if let Ok(trap) = self.get_prop_by_name_val(handler, "ownKeys", None) {
                        if self.is_callable_word(trap) {
                            if let Ok(arr_w) = self.call_word(trap, handler, &[target], None) {
                                if let Some(aid) = arr_w.as_arr_id() {
                                    return self.arrays.get(aid as usize).cloned().unwrap_or_default();
                                }
                            }
                        }
                    }
                    cur_w = target;
                }
            }
        }
        let obj_w = cur_w;
        let mut out = Vec::new();
        if let Some(aid) = obj_w.as_arr_id() {
            let len = self.arrays.get(aid as usize).map_or(0, Vec::len);
            out.reserve(len);
            for i in 0..len {
                out.push(self.alloc_str(i.to_string()));
            }
            if self.get_callable_props_oid(obj_w).is_none() {
                return out;
            }
        }
        if let Some(oid) = obj_w.as_obj_id().or_else(|| self.get_callable_props_oid(obj_w)) {
            let mut names: Vec<String> = Vec::new();
            let mut seen = std::collections::HashSet::new();
            let mut syms_scratch: Vec<SymId> = Vec::new();
            let mut cur_oid = Some(oid);
            for _ in 0..16 {
                let Some(id) = cur_oid else { break; };
                let Some(o) = self.objects.get(id as usize) else { break; };
                if o.sealed_proto {
                    break;
                }
                self.shapes.collect_prop_syms_into(o.shape, &mut syms_scratch);
                for &s in &syms_scratch {
                    if !self.is_prop_enumerable(id, s) {
                        continue;
                    }
                    let k = self.syms.resolve(s);
                    if !k.starts_with(SENTINEL_CHAR)
                        && !k.starts_with(PREFIX_SYM)
                        && !k.starts_with(PREFIX_SYM_FOR)
                        && k != "constructor"
                        && seen.insert(k.to_string())
                    {
                        names.push(k.to_string());
                    }
                }
                cur_oid = o.proto;
            }
            for s in names {
                out.push(self.alloc_str(s));
            }
            return out;
        }
        if obj_w.as_host() == Some(HostBuiltin::Window) {
            let mut names: Vec<String> = self
                .globals
                .keys()
                .map(|&s| self.syms.resolve(s).to_string())
                .filter(|k| !k.starts_with(SENTINEL_CHAR))
                .collect();
            names.sort();
            return names.into_iter().map(|s| self.alloc_str(s)).collect();
        }
        Vec::new()
    }

    fn class_chain_matches_cid(&self, start_cid: u32, target_cid: u32) -> bool {
        let mut found = false;
        let mut cur = Some(start_cid);
        for _ in 0..64 {
            if let Some(cid) = cur {
                found |= cid == target_cid;
                cur = self.resolve_parent_class(cid);
            }
        }
        found
    }

    fn proto_chain_matches(&self, lhs: JsWord, target_pid: u32) -> bool {
        let mut found = false;
        if let Some(oid) = lhs.as_obj_id() {
            let mut cur = self.objects.get(oid as usize).and_then(|o| o.proto);
            for _ in 0..64 {
                if let Some(poid) = cur {
                    found |= poid == target_pid;
                    cur = self.objects.get(poid as usize).and_then(|o| o.proto);
                }
            }
        }
        found
    }

    fn class_chain_matches(&self, lhs: JsWord, target_cid: u32) -> bool {
        if let Some(oid) = lhs.as_obj_id() {
            if let Some(start_cid) = self.objects.get(oid as usize).and_then(|o| o.class_id) {
                return self.class_chain_matches_cid(start_cid, target_cid);
            }
        }
        if let Some(aid) = lhs.as_arr_id() {
            if let Some(&start_cid) = self.arr_class_id.get(&aid) {
                return self.class_chain_matches_cid(start_cid, target_cid);
            }
        }
        false
    }

    fn eval_instanceof_mut(
        &mut self,
        lhs: JsWord,
        rhs: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<bool, JsTrap> {
        if let Some(hi_key) = self.well_known_syms.get("hasInstance").map(|&kw| self.format_word(kw)) {
            if Self::is_non_prim(rhs) {
                let method = self.get_prop_by_name_val(rhs, &hi_key, doc.as_deref_mut())?;
                if self.is_callable_word(method) {
                    let res = self.call_word(method, rhs, &[lhs], doc)?;
                    return Ok(self.is_truthy(res));
                }
            }
        }
        Ok(self.eval_instanceof(lhs, rhs, doc.as_deref()))
    }

    fn eval_instanceof(&self, lhs: JsWord, rhs: JsWord, doc: Option<&Document>) -> bool {
        let mut cur_lhs = lhs;
        if !self.proxy_targets.is_empty() {
            for _ in 0..8 {
                let Some(oid) = cur_lhs.as_obj_id() else { break; };
                let Some(&(target, _)) = self.proxy_targets.get(&oid) else { break; };
                if target == JsWord::UNDEFINED {
                    return false;
                }
                cur_lhs = target;
            }
        }
        let mut rhs = self.unwrap_bound_target_ro(rhs);
        if !self.proxy_targets.is_empty() {
            for _ in 0..8 {
                let Some(oid) = rhs.as_obj_id() else { break; };
                let Some(&(target, _)) = self.proxy_targets.get(&oid) else { break; };
                if target == JsWord::UNDEFINED {
                    return false;
                }
                rhs = target;
            }
        }
        let lhs = cur_lhs;
        if let Some(eid) = lhs.as_elem_id() {
            if let Some(pw) = self
                .syms
                .get(SENTINEL_PROTO)
                .and_then(|ps| self.get_elem_expando(eid, ps))
            {
                if let Some(target_pid) = self.get_user_fn_proto_oid_ro(rhs) {
                    if pw.as_obj_id() == Some(target_pid) || self.proto_chain_matches(pw, target_pid) {
                        return true;
                    }
                }
            }
            if let Some(ce_ctor) = self.ce_ctor_for_elem(eid, doc) {
                if ce_ctor == rhs {
                    return true;
                }
                if let (Some(ce_cid), Some(target_cid)) = (ce_ctor.as_class_id(), rhs.as_class_id()) {
                    if self.class_chain_matches_cid(ce_cid, target_cid) {
                        return true;
                    }
                }
                if let (Some(ce_poid), Some(target_pid)) = (
                    self.get_user_fn_proto_oid_ro(ce_ctor),
                    self.get_user_fn_proto_oid_ro(rhs),
                ) {
                    if ce_poid == target_pid || self.proto_chain_matches(JsWord::from_obj_id(ce_poid), target_pid) {
                        return true;
                    }
                }
            }
        }
        if let Some(target_cid) = rhs.as_class_id() {
            if let Some(target_pid) = self.get_user_fn_proto_oid_ro(rhs) {
                if self.proto_chain_matches(lhs, target_pid) {
                    return true;
                }
            }
            if crate::reg_intrinsics::reg_webapi::webapi_instanceof(self, lhs, target_cid, doc) {
                return true;
            }
            return self.class_chain_matches(lhs, target_cid);
        }
        if let Some(target_pid) = self.get_user_fn_proto_oid_ro(rhs) {
            return self.proto_chain_matches(lhs, target_pid);
        }
        if let Some(host) = rhs.as_host() {
            return match host {
                HostBuiltin::Array => {
                    lhs.as_arr_id().is_some()
                        || lhs
                            .as_obj_id()
                            .is_some_and(|oid| self.sentinel_proto_chain_matches(oid, false))
                }
                HostBuiltin::MapCtor => lhs.as_map_id().is_some(),
                HostBuiltin::SetCtor => lhs.as_set_id().is_some(),
                HostBuiltin::Uint8ArrayCtor => {
                    crate::reg_intrinsics::reg_webapi::webapi_is_typed_array_kind(self, lhs, "Uint8Array")
                }
                HostBuiltin::Promise => lhs.as_prom_id().is_some(),
                HostBuiltin::Object => {
                    lhs.as_obj_id().is_some()
                        || lhs.as_arr_id().is_some()
                        || lhs.as_map_id().is_some()
                        || lhs.as_set_id().is_some()
                        || lhs.as_u8a_id().is_some()
                        || lhs.as_prom_id().is_some()
                }
                _ => false,
            };
        }
        if let Some(nid) = rhs.as_nat_id() {
            if matches!(self.native_fns.get(nid as usize), Some(NativeFn::FunctionCtor)) {
                return self.is_callable_word(lhs);
            }
            if let Some(&target_pid) = self.builtin_protos.get(&(nid & SLOT_LEN_MASK)) {
                if self.proto_chain_matches(lhs, target_pid) {
                    return true;
                }
            }
            let Some(oid) = lhs.as_obj_id() else { return false; };
            let Some(o) = self.objects.get(oid as usize) else { return false; };
            return match self.native_fns.get(nid as usize) {
                Some(NativeFn::ErrorCtor(kind)) => {
                    let has_msg = self.syms.get("message").is_some_and(|s| self.shapes.lookup(o.shape, s).is_some());
                    let name_slot = self.syms.get("name").and_then(|s| self.shapes.lookup(o.shape, s));
                    if !has_msg {
                        return false;
                    }
                    let Some(ns) = name_slot else { return false; };
                    if *kind == "Error" {
                        return true;
                    }
                    o.slots
                        .get(usize::from(ns))
                        .and_then(|w| w.as_str_id())
                        .and_then(|sid| self.strings.get(sid as usize))
                        .is_some_and(|s| s == kind)
                }
                Some(NativeFn::DateCtor) => {
                    self.syms.get("__date_ms").is_some_and(|s| self.shapes.lookup(o.shape, s).is_some())
                }
                Some(NativeFn::RegExpCtor) => {
                    self.syms.get("source").is_some_and(|s| self.shapes.lookup(o.shape, s).is_some())
                        && self.syms.get("flags").is_some_and(|s| self.shapes.lookup(o.shape, s).is_some())
                }
                _ => false,
            };
        }
        false
    }

    fn proxy_has_prop_depth(
        &mut self,
        oid: u32,
        key: &str,
        key_w: JsWord,
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<bool, JsTrap> {
        use crate::reg_vm_ic::ProxyTrapLookup;
        match self.resolve_proxy_trap(oid, "has", Some((key, false)), doc.as_deref_mut(), depth)? {
            ProxyTrapLookup::NotProxy => Ok(false),
            ProxyTrapLookup::Trap { target, handler, trap } => {
                let res = self.call_word(trap, handler, &[target, key_w], doc)?;
                Ok(self.is_truthy(res))
            }
            ProxyTrapLookup::Forward(target) => {
                if let Some(t_oid) = target.as_obj_id() {
                    if self.proxy_targets.contains_key(&t_oid) {
                        return self.proxy_has_prop_depth(t_oid, key, key_w, doc, depth.saturating_add(1));
                    }
                }
                self.eval_in_op(key_w, target, doc)
            }
        }
    }

    fn obj_chain_has_prop(
        &mut self,
        oid: u32,
        key: &str,
        key_w: JsWord,
        sym: SymId,
        mut doc: Option<&mut Document>,
    ) -> Result<bool, JsTrap> {
        use crate::constants::vm_sentinels::{PREFIX_GET, PREFIX_SET};
        let proto_sym = self.syms.get(SENTINEL_PROTO);
        let gsym = self.syms.get(&format!("{PREFIX_GET}{key}"));
        let ssym = self.syms.get(&format!("{PREFIX_SET}{key}"));
        let acc_empty = self.accessors.is_empty();
        let mut cur_oid = Some(oid);
        let mut null_proto = false;
        for _ in 0..16 {
            let Some(id) = cur_oid else { break; };
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&id) {
                return self.proxy_has_prop_depth(id, key, key_w, doc.as_deref_mut(), 0);
            }
            if let Some(ps) = proto_sym {
                if self.objects.get(id as usize).is_some_and(|o| {
                    self.shapes.lookup(o.shape, ps).and_then(|sl| o.slots.get(usize::from(sl)).copied())
                        == Some(JsWord::NULL)
                }) {
                    null_proto = true;
                }
            }
            if !acc_empty && self.get_accessor(id, sym).is_some() {
                return Ok(true);
            }
            let (has_own, cid, is_sealed, next_proto) = match self.objects.get(id as usize) {
                Some(o) => (
                    self.shapes.lookup(o.shape, sym).is_some(),
                    o.class_id,
                    o.sealed_proto,
                    o.proto,
                ),
                None => break,
            };
            if has_own {
                return Ok(true);
            }
            if let Some(c) = cid {
                if (key == "constructor" && next_proto.is_none())
                    || self.lookup_class_method(c, sym).is_some()
                    || gsym.is_some_and(|s| self.lookup_class_method(c, s).is_some())
                    || ssym.is_some_and(|s| self.lookup_class_method(c, s).is_some())
                {
                    return Ok(true);
                }
            }
            if self.user_proto_method_pid(id, sym).is_some()
                || gsym.is_some_and(|s| self.user_proto_method_pid(id, s).is_some())
                || ssym.is_some_and(|s| self.user_proto_method_pid(id, s).is_some())
            {
                return Ok(true);
            }
            if is_sealed && self.get_builtin_proto_method_mut(id, key)?.is_some() {
                return Ok(true);
            }
            cur_oid = next_proto;
        }
        if !null_proto
            && (key == "constructor"
                || crate::reg_intrinsics_std::is_object_proto_method(key)
                || key == "toLocaleString")
        {
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn eval_in_op(
        &mut self,
        key_w: JsWord,
        obj_w: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<bool, JsTrap> {
        let key = self.format_word(key_w);
        self.check_prop_read_guard(obj_w, &key)?;
        if !self.proxy_targets.is_empty() {
            if let Some(oid) = obj_w.as_obj_id() {
                if self.proxy_targets.contains_key(&oid) {
                    return self.proxy_has_prop_depth(oid, &key, key_w, doc, 0);
                }
            }
        }
        if obj_w.as_host() == Some(HostBuiltin::Window) {
            if key == "eval" {
                return Err(JsTrap::DynamicCodeForbidden);
            }
            let sym = self.syms.intern(&key);
            return Ok(self.globals.contains_key(&sym));
        }
        if let Some(aid) = obj_w.as_arr_id() {
            if key == "length" { return Ok(true); }
            if let Ok(idx) = key.parse::<usize>() {
                if self.arrays.get(aid as usize).is_some_and(|a| idx < a.len()) {
                    return Ok(true);
                }
            }
        }
        if let Some(cid) = obj_w.as_class_id() {
            use crate::constants::vm_sentinels::{PREFIX_GET, PREFIX_SET};
            let sym = self.syms.intern(&key);
            if self.lookup_class_static_prop(cid, sym).is_some() {
                return Ok(true);
            }
            let gsym = self.syms.get(&format!("{PREFIX_GET}{key}"));
            let ssym = self.syms.get(&format!("{PREFIX_SET}{key}"));
            if gsym.is_some_and(|s| self.lookup_class_static_prop(cid, s).is_some())
                || ssym.is_some_and(|s| self.lookup_class_static_prop(cid, s).is_some())
            {
                return Ok(true);
            }
            if !self.accessors.is_empty() {
                let mut cur = Some(obj_w);
                for _ in 0..64 {
                    let Some(w) = cur else { break; };
                    if let Some(oid) = self.get_callable_props_oid(w) {
                        if self.get_accessor(oid, sym).is_some() {
                            return Ok(true);
                        }
                    }
                    let Some(c) = w.as_class_id() else { break; };
                    cur = self.resolve_parent_word(c).map(|pw| self.unwrap_bound_target_ro(pw));
                }
            }
        }
        if let Some(eid) = obj_w.as_elem_id() {
            let sym = self.syms.intern(&key);
            if self.get_elem_expando(eid, sym).is_some() {
                return Ok(true);
            }
            if let Some(exp_oid) = self.elem_expandos.get(&eid).copied() {
                if self.obj_chain_has_prop(exp_oid, &key, key_w, sym, doc.as_deref_mut())? {
                    return Ok(true);
                }
            }
            if let Some(ce_ctor) = self.ce_ctor_for_elem(eid, doc.as_deref()) {
                if let Some(poid) = self.get_user_fn_proto_oid_ro(ce_ctor) {
                    if self.obj_chain_has_prop(poid, &key, key_w, sym, doc.as_deref_mut())? {
                        return Ok(true);
                    }
                }
                if let Some(cid) = ce_ctor.as_class_id() {
                    if self.lookup_class_method(cid, sym).is_some() {
                        return Ok(true);
                    }
                    let gsym = self.syms.intern(&format!("{}{key}", crate::constants::vm_sentinels::PREFIX_GET));
                    let ssym = self.syms.intern(&format!("{}{key}", crate::constants::vm_sentinels::PREFIX_SET));
                    if self.lookup_class_method(cid, gsym).is_some() || self.lookup_class_method(cid, ssym).is_some() {
                        return Ok(true);
                    }
                }
            }
            return Ok(matches!(
                key.as_str(),
                "tagName" | "nodeType" | "nodeName" | "className" | "id" | "children" | "childNodes"
                    | "firstChild" | "lastChild" | "parentNode" | "parentElement" | "nextSibling"
                    | "previousSibling" | "ownerDocument" | "shadowRoot" | "attachShadow"
                    | "setAttribute" | "getAttribute" | "removeAttribute" | "hasAttribute"
                    | "addEventListener" | "removeEventListener" | "dispatchEvent"
                    | "querySelector" | "querySelectorAll" | "appendChild" | "removeChild"
                    | "insertBefore" | "replaceChild" | "cloneNode" | "contains" | "matches"
                    | "closest" | "style" | "classList" | "dataset" | "innerHTML" | "outerHTML"
                    | "textContent" | "isConnected" | "slot" | "assignedSlot" | "focus" | "blur"
                    | "click" | "getBoundingClientRect" | "animate" | "scrollIntoView"
                    | "attributes" | "getAttributeNames" | "toggleAttribute"
                    | "hasOwnProperty" | "toString" | "valueOf"
            ));
        }
        if let Some(oid) = obj_w.as_obj_id().or_else(|| self.get_callable_props_oid(obj_w)) {
            let sym = self.syms.intern(&key);
            return self.obj_chain_has_prop(oid, &key, key_w, sym, doc);
        }
        Ok(false)
    }
}

#[inline]
fn js_to_uint32(n: f64) -> u32 {
    if !n.is_finite() || n == 0.0 {
        return 0;
    }
    n.trunc().rem_euclid(4_294_967_296.0) as u32
}

#[inline]
fn js_to_int32(n: f64) -> i32 {
    js_to_uint32(n) as i32
}

impl RegVm {
    fn eval_bigint_binop(&mut self, op: RegOp, lb: JsWord, lc: JsWord) -> Result<JsWord, JsTrap> {
        let (Some(ba), Some(bb)) = (lb.as_bigint_id(), lc.as_bigint_id()) else {
            return Err(JsTrap::TypeError("Cannot mix BigInt and other types".to_string()));
        };
        let (a, b) = (self.bigint_val(ba), self.bigint_val(bb));
        let out = match op {
            RegOp::Add => a.wrapping_add(b),
            RegOp::Sub => a.wrapping_sub(b),
            RegOp::Mul => a.wrapping_mul(b),
            RegOp::Div => a.checked_div(b).ok_or_else(|| JsTrap::RuntimeError("Division by zero".to_string()))?,
            RegOp::Mod => a.checked_rem(b).ok_or_else(|| JsTrap::RuntimeError("Division by zero".to_string()))?,
            RegOp::Pow => {
                if b < 0 {
                    return Err(JsTrap::RuntimeError("Exponent must be positive".to_string()));
                }
                let exp = u32::try_from(b).unwrap_or(u32::MAX);
                a.wrapping_pow(exp)
            }
            RegOp::BitAnd => a & b,
            RegOp::BitOr => a | b,
            RegOp::BitXor => a ^ b,
            RegOp::Shl => bigint_shift(a, b, false),
            RegOp::Shr => bigint_shift(a, b, true),
            _ => return Err(JsTrap::TypeError("Unsupported BigInt operator".to_string())),
        };
        self.alloc_bigint(out)
    }

    fn exec_set_obj_lit_proto(&mut self, target: JsWord, proto: JsWord) -> Result<(), JsTrap> {
        let Some(oid) = target.as_obj_id() else {
            return Err(JsTrap::PrototypePollutionBlocked);
        };
        let target_ok = !self.proxy_targets.contains_key(&oid)
            && self.objects.get(oid as usize).is_some_and(|o| {
                o.proto_tier == ProtoTier::UserCtor && !o.sealed_proto && !o.frozen
            });
        if !target_ok {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        if proto == JsWord::NULL {
            if let Some(o) = self.objects.get_mut(oid as usize) {
                o.proto = None;
            }
            return self.set_obj_prop_name(target, SENTINEL_PROTO, JsWord::NULL);
        }
        if proto == JsWord::UNDEFINED
            || proto.is_number()
            || proto.is_bigint()
            || proto == JsWord::TRUE
            || proto == JsWord::FALSE
            || proto.as_str_id().is_some()
        {
            return Ok(());
        }
        if let Some(poid) = proto.as_obj_id() {
            let proto_ok = !self.proxy_targets.contains_key(&poid)
                && self
                    .objects
                    .get(poid as usize)
                    .is_some_and(|po| po.proto_tier == ProtoTier::UserCtor);
            if !proto_ok {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            let mut cur = Some(poid);
            for _ in 0..64 {
                let Some(coid) = cur else { break; };
                if coid == oid {
                    return Err(JsTrap::TypeError("Cyclic __proto__ value".to_string()));
                }
                cur = self.objects.get(coid as usize).and_then(|o| o.proto);
            }
            if let Some(o) = self.objects.get_mut(oid as usize) {
                o.proto = Some(poid);
            }
            let has_hidden = self.syms.get(SENTINEL_PROTO).is_some_and(|sym| {
                self.objects
                    .get(oid as usize)
                    .is_some_and(|o| self.shapes.lookup(o.shape, sym).is_some())
            });
            if has_hidden {
                self.set_obj_prop_name(target, SENTINEL_PROTO, proto)?;
            }
            return Ok(());
        }
        if proto.as_arr_id().is_some() {
            if let Some(o) = self.objects.get_mut(oid as usize) {
                o.proto = None;
            }
            return self.set_obj_prop_name(target, SENTINEL_PROTO, proto);
        }
        Err(JsTrap::PrototypePollutionBlocked)
    }

    fn resolve_module_specifier(&self, raw: &str) -> Result<String, JsTrap> {
        let trimmed = raw.trim();
        let lower = trimmed.to_ascii_lowercase();
        if lower.contains("tok_") {
            return Err(JsTrap::EgressBlocked(format!("secret_prefix:{trimmed}")));
        }
        if trimmed.bytes().any(|b| b < 0x20 || b == 0x7f || b == b'\\')
            || lower.contains("%00")
            || lower.contains("%2e")
            || lower.contains("%2f")
            || lower.contains("%5c")
        {
            return Err(JsTrap::EgressBlocked(format!("path_smuggling:{trimmed}")));
        }
        if lower.starts_with("javascript:")
            || lower.starts_with("vbscript:")
            || lower.starts_with("data:")
            || lower.starts_with("file:")
        {
            return Err(JsTrap::EgressBlocked(format!("scheme_denied:{trimmed}")));
        }
        if trimmed.is_empty() {
            return Ok(String::new());
        }
        let base = self
            .current_module_specifier_str()
            .unwrap_or(&self.page_url);
        let is_rel = trimmed.starts_with("./")
            || trimmed.starts_with("../")
            || trimmed == "."
            || trimmed == "..";
        let base_is_http =
            base.trim_start().starts_with("http://") || base.trim_start().starts_with("https://");
        if lower.starts_with("http://")
            || lower.starts_with("https://")
            || (base_is_http && (trimmed.starts_with("//") || trimmed.starts_with('/') || is_rel))
        {
            return crate::browser::canonical_url::CanonicalHttpUrl::resolve(base, trimmed)
                .map(crate::browser::canonical_url::CanonicalHttpUrl::into_string);
        }
        if let Some(rest) = trimmed.strip_prefix("//") {
            let scheme = if base.trim().starts_with("http://") { "http:" } else { "https:" };
            let joined = format!("{scheme}//{rest}");
            if crate::zero_js_dom::url_has_path_smuggling(&joined) {
                return Err(JsTrap::EgressBlocked(format!("path_smuggling:{trimmed}")));
            }
            return Ok(joined);
        }
        if trimmed.starts_with('/') {
            if crate::zero_js_dom::url_has_path_smuggling(trimmed) {
                return Err(JsTrap::EgressBlocked(format!("path_smuggling:{trimmed}")));
            }
            if let Some(origin) = crate::reg_intrinsics_std::url_origin(base) {
                return Ok(format!("{origin}{trimmed}"));
            }
            return Ok(trimmed.to_string());
        }
        if !is_rel {
            return Ok(trimmed.to_string());
        }
        if let Some(origin) = crate::reg_intrinsics_std::url_origin(base) {
            let base_rest = base.trim().get(origin.len()..).unwrap_or("/");
            let path_only = base_rest.split(['?', '#']).next().unwrap_or("/");
            let dir = match path_only.rfind('/') {
                Some(pos) => path_only.get(..=pos).unwrap_or("/"),
                None => "/",
            };
            let norm = normalize_rel_segments("/", dir, trimmed)?;
            return Ok(format!("{origin}{norm}"));
        }
        let base_trimmed = base.trim();
        if base_trimmed != "about:blank" && base_trimmed.contains('/') {
            let path_only = base_trimmed.split(['?', '#']).next().unwrap_or("");
            let dir = match path_only.rfind('/') {
                Some(pos) => path_only.get(..=pos).unwrap_or(""),
                None => "",
            };
            let prefix = if base_trimmed.starts_with('/') {
                "/"
            } else if base_trimmed.starts_with("./") {
                "./"
            } else {
                ""
            };
            return normalize_rel_segments(prefix, dir, trimmed);
        }
        normalize_rel_segments("./", "", trimmed)
    }

    fn exec_dynamic_import(
        &mut self,
        spec_raw: &str,
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let resolved = self.resolve_module_specifier(spec_raw)?;
        if resolved.is_empty() {
            let msg = self.alloc_str("Failed to fetch dynamically imported module: <empty>".to_string());
            let err_obj = self.alloc_error_obj("TypeError", &[msg])?;
            return self.make_rejected_promise(err_obj);
        }
        if !self.policy.net.allowed_hosts.is_empty()
            && (resolved.starts_with("http://") || resolved.starts_with("https://"))
            && !self.module_namespaces.contains_key(&resolved)
            && !self.module_sources.contains_key(&resolved)
        {
            let _ = crate::zero_js_dom::check_egress_url(&resolved, &self.policy.net)?;
        }
        if let Some(&ns) = self.module_namespaces.get(&resolved) {
            return self.make_resolved_promise(ns);
        }
        if let Some(src) = self.module_sources.get(&resolved).cloned() {
            return match self.eval_module_with_doc(&resolved, &src, doc) {
                Ok(_) => {
                    let ns = self
                        .module_namespaces
                        .get(&resolved)
                        .copied()
                        .unwrap_or(JsWord::UNDEFINED);
                    self.make_resolved_promise(ns)
                }
                Err(trap) => {
                    if !crate::reg_vm::is_catchable(&trap) {
                        return Err(trap);
                    }
                    let err_w = self.trap_err_word(&trap);
                    self.make_rejected_promise(err_w)
                }
            };
        }
        if !self.requested_modules.contains(&resolved) {
            self.requested_modules.push(resolved.clone());
        }
        let async_active = self.fetch_hook.is_some()
            || self
                .syms
                .get(crate::constants::vm_sentinels::KEY_ASYNC_FETCH_FLAG)
                .and_then(|s| self.globals.get(&s))
                .copied()
                == Some(JsWord::TRUE);
        if async_active {
            let pid = self.make_pending_promise()?;
            self.pending_dynamic_imports.push((resolved, pid));
            return Ok(JsWord::from_prom_id(pid));
        }
        let msg = self.alloc_str(format!("Failed to fetch dynamically imported module: {resolved}"));
        let err_obj = self.alloc_error_obj("TypeError", &[msg])?;
        self.make_rejected_promise(err_obj)
    }

    fn eval_bigint_cmp(&self, op: RegOp, rb: JsWord, rc: JsWord) -> bool {
        let ord = if let (Some(ba), Some(bb)) = (rb.as_bigint_id(), rc.as_bigint_id()) {
            Some(self.bigint_val(ba).cmp(&self.bigint_val(bb)))
        } else if let Some(ba) = rb.as_bigint_id() {
            let bi = self.bigint_val(ba);
            if let Some(sid) = rc.as_str_id() {
                self.strings.get(sid as usize).and_then(|s| crate::reg_vm::parse_bigint(s).ok()).map(|v| bi.cmp(&v))
            } else {
                cmp_bigint_f64(bi, self.to_num(rc))
            }
        } else if let Some(bb) = rc.as_bigint_id() {
            let bi = self.bigint_val(bb);
            if let Some(sid) = rb.as_str_id() {
                self.strings.get(sid as usize).and_then(|s| crate::reg_vm::parse_bigint(s).ok()).map(|v| v.cmp(&bi))
            } else {
                cmp_bigint_f64(bi, self.to_num(rb)).map(std::cmp::Ordering::reverse)
            }
        } else {
            None
        };
        let Some(o) = ord else {
            return false;
        };
        match op {
            RegOp::Lt => o == std::cmp::Ordering::Less,
            RegOp::Le => o != std::cmp::Ordering::Greater,
            RegOp::Gt => o == std::cmp::Ordering::Greater,
            _ => o != std::cmp::Ordering::Less,
        }
    }
}

fn normalize_rel_segments(prefix: &str, base_dir: &str, rel: &str) -> Result<String, JsTrap> {
    let split_pos = rel.find(['?', '#']).unwrap_or(rel.len());
    let (rel_path, suffix) = rel.split_at(split_pos);
    let mut segs: Vec<&str> = Vec::new();
    for seg in base_dir.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if segs.pop().is_none() {
                    return Err(JsTrap::EgressBlocked(format!("path_smuggling:{rel}")));
                }
            }
            s => segs.push(s),
        }
    }
    for seg in rel_path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if segs.pop().is_none() {
                    return Err(JsTrap::EgressBlocked(format!("path_smuggling:{rel}")));
                }
            }
            s => segs.push(s),
        }
    }
    let mut out = String::from(prefix);
    out.push_str(&segs.join("/"));
    out.push_str(suffix);
    Ok(out)
}

fn bigint_shift(a: i128, b: i128, is_right: bool) -> i128 {
    let shift_right = if is_right { b >= 0 } else { b < 0 };
    let mag = b.unsigned_abs();
    if mag >= 128 {
        return if shift_right && a < 0 { -1 } else { 0 };
    }
    let sh = mag as u32;
    if shift_right { a >> sh } else { a.wrapping_shl(sh) }
}

fn cmp_bigint_f64(bi: i128, n: f64) -> Option<std::cmp::Ordering> {
    use std::cmp::Ordering;
    if n.is_nan() {
        return None;
    }
    if n >= 170_141_183_460_469_231_731_687_303_715_884_105_728.0 {
        return Some(Ordering::Less);
    }
    if n < -170_141_183_460_469_231_731_687_303_715_884_105_728.0 {
        return Some(Ordering::Greater);
    }
    let trunc = n.trunc() as i128;
    let frac = n.fract();
    match bi.cmp(&trunc) {
        Ordering::Less => Some(Ordering::Less),
        Ordering::Greater => Some(Ordering::Greater),
        Ordering::Equal => {
            if frac > 0.0 {
                Some(Ordering::Less)
            } else if frac < 0.0 {
                Some(Ordering::Greater)
            } else {
                Some(Ordering::Equal)
            }
        }
    }
}
