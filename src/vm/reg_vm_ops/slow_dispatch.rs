use crate::constants::vm_sentinels::SENTINEL_CHAR;
use crate::html_dom::Document;
use crate::nanbox::{JsWord, SymId};
use crate::reg_bytecode::{Inst, RegOp};
use crate::reg_vm::{NativeFn, RegVm};
use crate::zero_js_ast::{is_forbidden_global, JsTrap};
use super::{js_to_int32, js_to_uint32, FrameExec};

impl RegVm {
    #[inline(never)]
    pub(super) fn exec_slow_call_op(
        &mut self,
        inst: Inst,
        op: RegOp,
        fx: &mut FrameExec<'_>,
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        let track_uc = self.use_counter.is_some();
        let uc_recv = if track_uc {
            self.usecounter_begin_host_call();
            self.get_r(fx.reg_base, fx.reg_len, inst.b())
        } else {
            JsWord::UNDEFINED
        };
        let res = self.exec_slow_call_op_inner(inst, op, fx, doc);
        if track_uc && res.is_ok() {
            let out = self.get_r(fx.reg_base, fx.reg_len, inst.a());
            self.usecounter_finish_call_op(op, uc_recv, fx.push_frame.is_some(), out);
        }
        res
    }

    fn exec_slow_call_op_inner(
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
                let args = self.read_spread_args(rc, doc.as_deref_mut())?;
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
                let args = self.read_spread_args(rc, doc.as_deref_mut())?;
                let has_open = fx.open_base < self.frame_open_upvals.len();
                if has_open { self.flush_open_upvals_stack(fx.reg_base, fx.open_base); }
                let mut push = None;
                let out = self.call_method_sym_or_defer(rb, site.sym, &args, doc, &mut push)?;
                self.finish_call_result(fx, a, has_open, push, out);
            }
            RegOp::NewCallSpread => {
                let site = self.get_or_create_alloc_site(fx.proto_id, (*fx.pc).saturating_sub(1));
                let args = self.read_spread_args(rc, doc.as_deref_mut())?;
                let has_open = fx.open_base < self.frame_open_upvals.len();
                if has_open { self.flush_open_upvals_stack(fx.reg_base, fx.open_base); }
                let mut push = None;
                let out = self.new_call_at_site_or_defer(rb, &args, doc, site, &mut push)?;
                self.finish_call_result(fx, a, has_open, push, out);
            }
            RegOp::SuperCallSpread => {
                let args = self.read_spread_args(rb, doc.as_deref_mut())?;
                self.exec_super_call_op(fx, a, &args, doc)?;
            }
            RegOp::SuperMethodSpread => {
                let site_idx = fx.code.ops.get(*fx.pc).map_or(0, |i| i.0 as usize);
                *fx.pc = fx.pc.saturating_add(1);
                let site = fx.code.call_sites.get(site_idx).copied()
                    .ok_or_else(|| JsTrap::RuntimeError("bad call site".to_string()))?;
                let args = self.read_spread_args(rb, doc.as_deref_mut())?;
                self.exec_super_method_op(fx, a, site.sym, &args, doc)?;
            }
            _ => {}
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn exec_slow_other_op(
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
                let val = self.load_global_binding(sym, doc)?;
                self.set_r(fx.reg_base, fx.reg_len, a, val);
            }
            RegOp::StoreGlobal => {
                let sym = fx.code.syms.get(inst.bx()).copied().unwrap_or(SymId(0));
                let va = self.get_r(fx.reg_base, fx.reg_len, a);
                self.store_global_binding(sym, va)?;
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
                let cur = self.load_global_binding(sym, doc.as_deref_mut())?;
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
                        RegOp::Div => JsWord::from_num(self.to_num(pb) / self.to_num(pc_v)),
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
            RegOp::Eq => { let v = self.loose_eq_eval(rb, rc, doc)?; self.set_r(fx.reg_base, fx.reg_len, a, JsWord::from_bool(v)); }
            RegOp::Neq => { let v = self.loose_eq_eval(rb, rc, doc)?; self.set_r(fx.reg_base, fx.reg_len, a, JsWord::from_bool(!v)); }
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
                if pb.as_str_id().is_some_and(|sid| self.sym_descs.contains_key(&sid)) {
                    return Err(JsTrap::TypeError(
                        "Cannot convert a Symbol value to a number".to_string(),
                    ));
                }
                if c == 1 {
                    if pb.is_bigint() {
                        return Err(JsTrap::TypeError(
                            "Cannot convert a BigInt value to a number".to_string(),
                        ));
                    }
                    self.set_r(fx.reg_base, fx.reg_len, a, JsWord::from_num(self.to_num(pb)));
                } else {
                    let v = if let Some(bid) = pb.as_bigint_id() {
                        self.alloc_bigint(self.bigint_val(bid).wrapping_neg())?
                    } else {
                        JsWord::from_num(-self.to_num(pb))
                    };
                    self.set_r(fx.reg_base, fx.reg_len, a, v);
                }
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
                let prev_strict = self.cur_strict_mode;
                self.cur_strict_mode = fx.code.is_strict;
                let res = self.set_index_accessor_or_word(obj, rb, rc, doc);
                self.cur_strict_mode = prev_strict;
                res?;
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
            }
            RegOp::InitClassStatic => {
                let cls_w = self.get_r(fx.reg_base, fx.reg_len, a);
                if let Some(cid) = cls_w.as_class_id() {
                    if let Some(init_pid) =
                        self.classes.get(cid as usize).and_then(|c| c.static_fields_init)
                    {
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
                let out = if inst.c() != 0 {
                    if inst.b() != 0 {
                        let k = if self.pending_gen_return_val.take().is_some() { 2 } else { 1 };
                        JsWord::from_int(k)
                    } else if let Some(ret_val) = self.pending_gen_return_val {
                        ret_val
                    } else {
                        let exc = self.last_exc;
                        self.last_exc = JsWord::UNDEFINED;
                        exc
                    }
                } else {
                    let exc = self.last_exc;
                    self.last_exc = JsWord::UNDEFINED;
                    exc
                };
                self.set_r(fx.reg_base, fx.reg_len, a, out);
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
                let w = self.alloc_arguments_obj(fx.proto_id, fx.code.is_strict, fx.args_base, fx.args_len)?;
                self.set_r(fx.reg_base, fx.reg_len, a, w);
            }
            RegOp::NewRegex => {
                let pat = self.format_word(rb);
                let flg = self.format_word(rc);
                let re = self.alloc_regexp(&pat, &flg)?;
                self.set_r(fx.reg_base, fx.reg_len, a, re);
            }
            RegOp::ObjKeys => {
                let keys = self.collect_obj_keys(rb, doc.as_deref());
                let arr = self.alloc_arr(keys)?;
                self.set_r(fx.reg_base, fx.reg_len, a, arr);
            }
            RegOp::DeleteProp | RegOp::DeleteIndex => {
                let k = self.format_word(rc);
                let ok = self.delete_prop_name_doc(rb, &k, doc)?;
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
            RegOp::ArrayHole => self.exec_array_hole(fx.reg_base, fx.reg_len, a),
            RegOp::SetClassParent => {
                let cls_w = self.get_r(fx.reg_base, fx.reg_len, a);
                self.exec_set_class_parent(cls_w, rb);
            }
            RegOp::IterClose => {
                let iter_w = self.get_r(fx.reg_base, fx.reg_len, a);
                self.exec_iter_close(iter_w, rb, fx.reg_base, fx.open_base, doc)?;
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

}
