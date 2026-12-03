use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_bytecode::RegOp;
use crate::reg_vm_ops::FrameExec;
use crate::zero_js_ast::JsTrap;

use super::types::{
    is_catchable, FrameStep, GenState, JsCallFrame, PendingFramePush, RegVm,
    MAX_RUST_REENTRY_DEPTH,
};

impl RegVm {
    #[inline(never)]
    pub(super) fn prepare_call_frame(
        &mut self,
        proto_id: u32,
        this_val: JsWord,
        args: &[JsWord],
        upvals: &[u32],
        ret_dst: u8,
        new_call_inst: Option<(JsWord, JsWord)>,
    ) -> Result<JsCallFrame, JsTrap> {
        if self
            .protos
            .get(proto_id as usize)
            .is_some_and(|p| p.code.ops.is_empty())
        {
            let pbase = self.protos.len() as u32;
            crate::reg_compiler::ensure_proto_compiled(self, proto_id)?;
            if !self.module_proto_ranges.is_empty() {
                if let Some(spec_id) = self.module_spec_id_for_proto(proto_id) {
                    let pend = self.protos.len() as u32;
                    if pend > pbase {
                        self.module_proto_ranges.push((pbase, pend, spec_id));
                    }
                }
            }
        }
        let code = self
            .protos
            .get(proto_id as usize)
            .ok_or_else(|| JsTrap::RuntimeError("bad proto".to_string()))?
            .code
            .clone();
        let prev_module_spec_id = self.current_module_spec_id;
        if !self.module_proto_ranges.is_empty() {
            self.current_module_spec_id = self.module_spec_id_for_proto(proto_id);
        }
        self.fuel_used = self.fuel_used.saturating_add(1);
        self.call_depth = self.call_depth.saturating_add(1);
        let bound_this = if !code.is_strict && this_val.is_nullish() {
            JsWord::from_host(HostBuiltin::Window)
        } else {
            this_val
        };
        let reg_len = usize::from(code.reg_count)
            .saturating_add(2)
            .max(if code.ops.len() <= 8 { 16 } else { 1 })
            .min(256);
        let prev_vsp = self.vsp;
        let prev_upval_top = self.upval_root_stack.len();
        let prev_open_top = self.frame_open_upvals.len();
        let args_base = prev_vsp;
        let args_len = args.len();
        let reg_base = args_base.saturating_add(args_len);
        let new_vsp = reg_base.saturating_add(reg_len);
        let old_len = self.value_stack.len();
        if old_len < new_vsp {
            self.value_stack.resize(new_vsp, JsWord::UNDEFINED);
            if reg_base < old_len {
                self.value_stack[reg_base..old_len].fill(JsWord::UNDEFINED);
            }
        } else {
            self.value_stack[reg_base..new_vsp].fill(JsWord::UNDEFINED);
        }
        if args_len > 0 {
            self.value_stack[args_base..reg_base].copy_from_slice(args);
        }
        self.value_stack[reg_base] = bound_this;
        let copy_params = usize::from(code.param_count).min(reg_len.saturating_sub(1));
        for (i, &arg) in args.iter().take(copy_params).enumerate() {
            self.value_stack[reg_base.saturating_add(1).saturating_add(i)] = arg;
        }
        self.vsp = new_vsp;
        let upval_base = prev_upval_top;
        let upval_len = upvals.len();
        if upval_len > 0 {
            self.upval_root_stack.extend_from_slice(upvals);
        }
        let open_base = prev_open_top;
        if self.probe_enabled && self.vsp > self.probe.max_vsp {
            self.probe.max_vsp = self.vsp;
        }
        Ok(JsCallFrame {
            proto_id,
            code,
            prev_module_spec_id,
            prev_vsp,
            prev_upval_top,
            prev_open_top,
            args_base,
            args_len,
            reg_base,
            reg_len,
            upval_base,
            upval_len,
            open_base,
            try_stack: Vec::new(),
            pc: 0,
            ret_prom_id: None,
            early_reject_val: None,
            ret_dst,
            new_call_inst,
            gen_oid: None,
        })
    }

    #[cold]
    #[inline(never)]
    pub(super) fn finish_async_early_reject(
        &mut self,
        ret_prom_id: Option<u32>,
        err_w: JsWord,
    ) -> Result<JsWord, JsTrap> {
        if let Some(rpid) = ret_prom_id {
            self.settle_promise(rpid, true, err_w)
                .map(|()| JsWord::from_prom_id(rpid))
        } else {
            self.make_rejected_promise(err_w)
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn finish_async_return(
        &mut self,
        ret_prom_id: Option<u32>,
        val: JsWord,
        fuel: &mut u64,
        max_fuel: u64,
    ) -> Result<JsWord, JsTrap> {
        self.fuel_used = max_fuel.saturating_sub(*fuel);
        let res = if let Some(rpid) = ret_prom_id {
            self.settle_promise(rpid, false, val)
                .map(|()| JsWord::from_prom_id(rpid))
        } else {
            self.make_resolved_promise(val)
        };
        *fuel = max_fuel.saturating_sub(self.fuel_used);
        res
    }

    #[cold]
    #[inline(never)]
    pub(super) fn handle_frame_trap_idx(
        &mut self,
        idx: usize,
        op_u8: u8,
        trap: JsTrap,
        fuel: &mut u64,
        max_fuel: u64,
    ) -> Result<Option<JsWord>, JsTrap> {
        let (is_async, reg_base, open_base, ret_prom_id) = {
            let st = &self.call_frames[idx];
            (st.code.is_async, st.reg_base, st.open_base, st.ret_prom_id)
        };
        let eff_trap = if matches!(trap, JsTrap::DynamicCodeForbidden)
            && (self.catch_depth > 0 || is_async)
        {
            self.blocked_traps.push(trap);
            let msg_w = self.alloc_str(
                "Dynamic code evaluation is blocked by Content Security Policy".to_string(),
            );
            let err_obj = self.alloc_error_obj("EvalError", &[msg_w]).unwrap_or(msg_w);
            self.last_exc = err_obj;
            JsTrap::RuntimeError(
                "EvalError: Dynamic code evaluation is blocked by Content Security Policy"
                    .to_string(),
            )
        } else {
            trap
        };
        let mut try_stack = std::mem::take(&mut self.call_frames[idx].try_stack);
        let catch_res = self.try_catch_pc(op_u8, &eff_trap, &mut try_stack);
        self.call_frames[idx].try_stack = try_stack;
        if let Some(catch_pc) = catch_res {
            self.call_frames[idx].pc = catch_pc;
            return Ok(None);
        }
        if is_async && is_catchable(&eff_trap) {
            if open_base < self.frame_open_upvals.len() {
                self.flush_open_upvals_stack(reg_base, open_base);
            }
            let err_w = self.trap_err_word(&eff_trap);
            self.last_exc = JsWord::UNDEFINED;
            self.fuel_used = max_fuel.saturating_sub(*fuel);
            let rej = if let Some(rpid) = ret_prom_id {
                self.settle_promise(rpid, true, err_w)
                    .map(|()| JsWord::from_prom_id(rpid))
            } else {
                self.make_rejected_promise(err_w)
            };
            *fuel = max_fuel.saturating_sub(self.fuel_used);
            return rej.map(Some);
        }
        Err(eff_trap)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn concat_two_strings(&mut self, ls: u32, rs: u32) -> JsWord {
        let s1 = self.strings.get(ls as usize).map_or("", String::as_str);
        let s2 = self.strings.get(rs as usize).map_or("", String::as_str);
        let mut out = String::with_capacity(s1.len() + s2.len());
        out.push_str(s1);
        out.push_str(s2);
        self.alloc_str(out)
    }

    #[inline(never)]
    pub(super) fn enter_exec_frame(
        &mut self,
        proto_id: u32,
        this_val: JsWord,
        args: &[JsWord],
        upvals: &[u32],
    ) -> Result<Option<usize>, JsTrap> {
        if self.call_depth >= self.policy.max_call_depth {
            self.pending_resume_frame = None;
            self.pending_resume_gen = None;
            return Err(JsTrap::CallDepthExceeded);
        }
        let max_fuel = self.fuel_limit;
        if self.fuel_used >= max_fuel {
            self.pending_resume_frame = None;
            self.pending_resume_gen = None;
            return Err(JsTrap::FuelExhausted);
        }
        if self.pending_resume_frame.is_none()
            && self.pending_resume_gen.is_none()
            && self
                .protos
                .get(proto_id as usize)
                .is_some_and(|p| p.code.is_generator && !p.code.is_async)
        {
            return Ok(None);
        }
        let frame = if self.pending_resume_frame.is_some() {
            self.setup_resumed_frame()?
        } else if self.pending_resume_gen.is_some() {
            self.setup_gen_frame()?
        } else {
            self.prepare_call_frame(proto_id, this_val, args, upvals, 0, None)?
        };
        let base_depth = self.call_frames.len();
        self.call_frames.push(frame);
        Ok(Some(base_depth))
    }

    #[inline(never)]
    pub(super) fn pop_call_frame(&mut self) -> JsCallFrame {
        let st = self.call_frames.pop().expect("call_frames non-empty");
        let rem_catches = st
            .try_stack
            .iter()
            .filter(|&&(_, is_catch)| is_catch)
            .count() as u32;
        self.catch_depth = self.catch_depth.saturating_sub(rem_catches);
        self.call_depth = self.call_depth.saturating_sub(1);
        self.vsp = st.prev_vsp;
        self.upval_root_stack.truncate(st.prev_upval_top);
        self.frame_open_upvals.truncate(st.prev_open_top);
        self.current_module_spec_id = st.prev_module_spec_id;
        if let Some((_, prev_nt)) = st.new_call_inst {
            self.current_new_target = prev_nt;
        }
        st
    }

    #[inline(never)]
    pub(super) fn drain_frames_to_base(&mut self, base_depth: usize) {
        while self.call_frames.len() > base_depth {
            let st = self.pop_call_frame();
            if let Some(oid) = st.gen_oid {
                self.gen_states.insert(oid, GenState::Completed);
            }
        }
    }

    #[inline(never)]
    pub(super) fn finish_popped_return(
        &mut self,
        base_depth: usize,
        res: Result<JsWord, JsTrap>,
    ) -> FrameStep {
        let popped = self.pop_call_frame();
        let has_caller = self.call_frames.len() > base_depth;
        let out_res = if let Some(oid) = popped.gen_oid {
            match res {
                Ok(val) => {
                    if has_caller {
                        let (rb, rl) = {
                            let c = &self.call_frames[self.call_frames.len() - 1];
                            (c.reg_base, c.reg_len)
                        };
                        self.set_r(rb, rl, usize::from(popped.ret_dst), val);
                    }
                    if let Some(frame) = self.pending_yielded_frame.take() {
                        self.gen_states.insert(oid, GenState::Suspended(frame));
                        self.make_iter_result(val, false)
                    } else {
                        self.gen_states.insert(oid, GenState::Completed);
                        self.make_iter_result(val, true)
                    }
                }
                Err(trap) => {
                    self.pending_yield = None;
                    self.pending_yielded_frame = None;
                    self.pending_resume_gen = None;
                    self.gen_states.insert(oid, GenState::Completed);
                    Err(trap)
                }
            }
        } else {
            res.map(|val| {
                if let Some((inst, _)) = popped.new_call_inst {
                    if crate::reg_vm_call::is_obj_override(val) {
                        val
                    } else {
                        inst
                    }
                } else {
                    val
                }
            })
        };
        if has_caller {
            match out_res {
                Ok(v) => {
                    let caller_idx = self.call_frames.len() - 1;
                    let (reg_base, reg_len, open_base) = {
                        let c = &self.call_frames[caller_idx];
                        (c.reg_base, c.reg_len, c.open_base)
                    };
                    if open_base < self.frame_open_upvals.len() {
                        self.reload_open_upvals_stack(reg_base, open_base);
                    }
                    self.set_r(reg_base, reg_len, usize::from(popped.ret_dst), v);
                    FrameStep::Continue
                }
                Err(e) => {
                    self.drain_frames_to_base(base_depth);
                    FrameStep::Done(Err(e))
                }
            }
        } else {
            FrameStep::Done(out_res)
        }
    }

    #[cold]
    #[inline(never)]
    pub(super) fn unwind_call_frames(
        &mut self,
        base_depth: usize,
        op_u8: u8,
        mut trap: JsTrap,
        fuel: &mut u64,
        max_fuel: u64,
    ) -> FrameStep {
        while self.call_frames.len() > base_depth {
            let top_idx = self.call_frames.len() - 1;
            match self.handle_frame_trap_idx(top_idx, op_u8, trap, fuel, max_fuel) {
                Ok(None) => {
                    let (reg_base, open_base) = {
                        let st = &self.call_frames[top_idx];
                        (st.reg_base, st.open_base)
                    };
                    if open_base < self.frame_open_upvals.len() {
                        self.reload_open_upvals_stack(reg_base, open_base);
                    }
                    return FrameStep::Continue;
                }
                Ok(Some(w)) => {
                    return self.finish_popped_return(base_depth, Ok(w));
                }
                Err(next_trap) => {
                    let (reg_base, open_base) = {
                        let st = &self.call_frames[top_idx];
                        (st.reg_base, st.open_base)
                    };
                    if open_base < self.frame_open_upvals.len() {
                        self.flush_open_upvals_stack(reg_base, open_base);
                    }
                    let popped = self.pop_call_frame();
                    if let Some(oid) = popped.gen_oid {
                        self.pending_yield = None;
                        self.pending_yielded_frame = None;
                        self.pending_resume_gen = None;
                        self.gen_states.insert(oid, GenState::Completed);
                    }
                    if self.call_frames.len() > base_depth && is_catchable(&next_trap) {
                        trap = next_trap;
                        continue;
                    }
                    self.drain_frames_to_base(base_depth);
                    return FrameStep::Done(Err(next_trap));
                }
            }
        }
        FrameStep::Done(Err(trap))
    }

    #[inline(never)]
    pub(super) fn push_pending_call_frame(
        &mut self,
        base_depth: usize,
        op_u8: u8,
        pending: PendingFramePush,
        dst_reg: u8,
        fuel: &mut u64,
        max_fuel: u64,
    ) -> FrameStep {
        if self.call_depth >= self.policy.max_call_depth {
            if let Some((_, prev_nt)) = pending.new_call_inst {
                self.current_new_target = prev_nt;
            }
            if let Some((oid, _)) = pending.gen_step {
                self.gen_states.insert(oid, GenState::Completed);
            }
            return self.unwind_call_frames(
                base_depth,
                op_u8,
                JsTrap::CallDepthExceeded,
                fuel,
                max_fuel,
            );
        }
        self.fuel_used = max_fuel.saturating_sub(*fuel);
        if self.fuel_used >= max_fuel {
            if let Some((_, prev_nt)) = pending.new_call_inst {
                self.current_new_target = prev_nt;
            }
            if let Some((oid, _)) = pending.gen_step {
                self.gen_states.insert(oid, GenState::Completed);
            }
            let top_idx = self.call_frames.len() - 1;
            let pid = self.call_frames[top_idx].proto_id;
            let code = self.call_frames[top_idx].code.clone();
            let trap_pc = self.call_frames[top_idx].pc.saturating_sub(1);
            self.record_cold_fuel_trace(pid, &code, trap_pc, trap_pc, op_u8);
            self.drain_frames_to_base(base_depth);
            return FrameStep::Done(Err(JsTrap::FuelExhausted));
        }
        let frame_res = if let Some((oid, mode)) = pending.gen_step {
            self.pending_resume_gen = Some(mode);
            let res = self.setup_gen_frame().map(|mut f| {
                f.ret_dst = dst_reg;
                f.gen_oid = Some(oid);
                f
            });
            if res.is_err() {
                self.gen_states.insert(oid, GenState::Completed);
            }
            res
        } else {
            self.prepare_call_frame(
                pending.proto_id,
                pending.this_val,
                pending.args.as_slice(),
                &pending.upvals,
                dst_reg,
                pending.new_call_inst,
            )
        };
        match frame_res {
            Ok(frame) => {
                self.call_frames.push(frame);
                *fuel = max_fuel.saturating_sub(self.fuel_used);
                FrameStep::Continue
            }
            Err(trap) => {
                if let Some((_, prev_nt)) = pending.new_call_inst {
                    self.current_new_target = prev_nt;
                }
                self.unwind_call_frames(base_depth, op_u8, trap, fuel, max_fuel)
            }
        }
    }

    #[inline(never)]
    pub(super) fn step_top_call_frame(
        &mut self,
        base_depth: usize,
        mut doc: Option<&mut Document>,
        fuel: &mut u64,
        max_fuel: u64,
    ) -> FrameStep {
        let top_idx = self.call_frames.len() - 1;
        if let Some(err_w) = self.call_frames[top_idx].early_reject_val {
            let rpid = self.call_frames[top_idx].ret_prom_id;
            let res = self.finish_async_early_reject(rpid, err_w);
            return self.finish_popped_return(base_depth, res);
        }
        let (
            proto_id,
            code,
            reg_base,
            reg_len,
            upval_base,
            upval_len,
            args_base,
            args_len,
            open_base,
            mut pc,
            ret_prom_id,
        ) = {
            let st = &self.call_frames[top_idx];
            (
                st.proto_id,
                st.code.clone(),
                st.reg_base,
                st.reg_len,
                st.upval_base,
                st.upval_len,
                st.args_base,
                st.args_len,
                st.open_base,
                st.pc,
                st.ret_prom_id,
            )
        };
        let mut op_tick: u32 = 0;
        loop {
            let Some(&inst) = code.ops.get(pc) else {
                self.call_frames[top_idx].pc = pc;
                let res = if code.is_async {
                    self.finish_async_return(ret_prom_id, JsWord::UNDEFINED, fuel, max_fuel)
                } else {
                    Ok(JsWord::UNDEFINED)
                };
                return self.finish_popped_return(base_depth, res);
            };
            let prev_pc = pc;
            pc = pc.saturating_add(1);
            let op_u8 = inst.op_u8();
            let a = inst.a();
            if self.probe_enabled {
                self.probe.ops_executed = self.probe.ops_executed.saturating_add(1);
            }
            if op_u8 == RegOp::ForLoopRange as u8 {
                if *fuel == 0 {
                    self.fuel_used = max_fuel;
                    self.record_cold_fuel_trace(proto_id, &code, prev_pc, prev_pc, op_u8);
                    self.drain_frames_to_base(base_depth);
                    return FrameStep::Done(Err(JsTrap::FuelExhausted));
                }
                *fuel = fuel.saturating_sub(1);
                let lim = self.get_r(reg_base, reg_len, inst.b());
                let cur = self.get_r(reg_base, reg_len, a);
                if let (Some(iv), Some(lv)) = (cur.as_int(), lim.as_int()) {
                    let next = iv.wrapping_add(1);
                    self.set_r(reg_base, reg_len, a, JsWord::from_int(next));
                    if next < lv {
                        pc = pc.saturating_sub(inst.c().saturating_add(1));
                    }
                    continue;
                }
                let next_f = cur.to_num_lossy() + 1.0;
                self.set_r(reg_base, reg_len, a, JsWord::from_f64(next_f));
                if next_f < lim.to_num_lossy() {
                    pc = pc.saturating_sub(inst.c().saturating_add(1));
                }
                continue;
            }
            op_tick = op_tick.wrapping_add(1);
            if (op_tick & 31) == 0 {
                if *fuel == 0 {
                    self.fuel_used = max_fuel;
                    self.record_cold_fuel_trace(proto_id, &code, prev_pc, prev_pc, op_u8);
                    self.drain_frames_to_base(base_depth);
                    return FrameStep::Done(Err(JsTrap::FuelExhausted));
                }
                *fuel = fuel.saturating_sub(1);
            }
            if op_u8 == RegOp::AddInt as u8 || op_u8 == RegOp::AddNum as u8 {
                let l = self.get_r(reg_base, reg_len, inst.b());
                let r = self.get_r(reg_base, reg_len, inst.c());
                if let (Some(li), Some(ri)) = (l.as_int(), r.as_int()) {
                    let v = li.checked_add(ri).map_or_else(
                        || JsWord::from_f64(f64::from(li) + f64::from(ri)),
                        JsWord::from_int,
                    );
                    self.set_r(reg_base, reg_len, a, v);
                    continue;
                }
                if l.is_number() && r.is_number() {
                    let sum = l.to_num_lossy() + r.to_num_lossy();
                    self.set_r(reg_base, reg_len, a, JsWord::from_f64(sum));
                    continue;
                }
                if let (Some(ls), Some(rs)) = (l.as_str_id(), r.as_str_id()) {
                    if !self.sym_descs.contains_key(&ls) && !self.sym_descs.contains_key(&rs) {
                        let w = self.concat_two_strings(ls, rs);
                        self.set_r(reg_base, reg_len, a, w);
                        continue;
                    }
                }
            }
            if op_u8 == RegOp::Return as u8 {
                if open_base < self.frame_open_upvals.len() {
                    self.flush_open_upvals_stack(reg_base, open_base);
                }
                let val = self.get_r(reg_base, reg_len, a);
                self.call_frames[top_idx].pc = pc;
                let res = if code.is_async {
                    self.finish_async_return(ret_prom_id, val, fuel, max_fuel)
                } else {
                    Ok(val)
                };
                return self.finish_popped_return(base_depth, res);
            }
            match op_u8 {
                0 => {
                    let v = code
                        .consts
                        .get(inst.bx())
                        .copied()
                        .unwrap_or(JsWord::UNDEFINED);
                    self.set_r(reg_base, reg_len, a, v);
                    continue;
                }
                1 => {
                    self.set_r(reg_base, reg_len, a, JsWord::from_int(inst.sbx()));
                    continue;
                }
                2 => {
                    let v = match inst.b() {
                        1 => JsWord::NULL,
                        2 => JsWord::FALSE,
                        3 => JsWord::TRUE,
                        4 => self.current_new_target,
                        5 => match self.current_import_meta_object() {
                            Ok(obj) => obj,
                            Err(t) => {
                                self.call_frames[top_idx].pc = pc;
                                return self
                                    .unwind_call_frames(base_depth, op_u8, t, fuel, max_fuel);
                            }
                        },
                        _ => JsWord::UNDEFINED,
                    };
                    self.set_r(reg_base, reg_len, a, v);
                    continue;
                }
                3 => {
                    let rb = self.get_r(reg_base, reg_len, inst.b());
                    self.set_r(reg_base, reg_len, a, rb);
                    continue;
                }
                4 => {
                    let sym = code.syms.get(inst.bx()).copied().unwrap_or(SymId(0));
                    if let Some(&val) = self.globals.get(&sym) {
                        self.set_r(reg_base, reg_len, a, val);
                        continue;
                    }
                }
                6 => {
                    let bx = inst.bx();
                    let v = if bx < upval_len {
                        self.upval_root_stack
                            .get(upval_base.saturating_add(bx))
                            .and_then(|&uid| self.upvals.get(uid as usize).copied())
                            .unwrap_or(JsWord::UNDEFINED)
                    } else {
                        JsWord::UNDEFINED
                    };
                    self.set_r(reg_base, reg_len, a, v);
                    continue;
                }
                7 => {
                    let bx = inst.bx();
                    if bx < upval_len {
                        if let Some(&uid) =
                            self.upval_root_stack.get(upval_base.saturating_add(bx))
                        {
                            let va = self.get_r(reg_base, reg_len, a);
                            if let Some(slot) = self.upvals.get_mut(uid as usize) {
                                *slot = va;
                            }
                        }
                    }
                    continue;
                }
                24 | 25 => {
                    let l = self.get_r(reg_base, reg_len, inst.b());
                    let r = self.get_r(reg_base, reg_len, inst.c());
                    let eq = self.strict_eq(l, r);
                    let res_b = if op_u8 == 24 { eq } else { !eq };
                    self.set_r(reg_base, reg_len, a, JsWord::from_bool(res_b));
                    continue;
                }
                31 => {
                    let rb = self.get_r(reg_base, reg_len, inst.b());
                    let not_b = JsWord::from_bool(!self.is_truthy(rb));
                    self.set_r(reg_base, reg_len, a, not_b);
                    continue;
                }
                34 | 35 | 36 | 37 => {
                    let take = match op_u8 {
                        34 => true,
                        35 => !self.is_truthy(self.get_r(reg_base, reg_len, a)),
                        36 => self.is_truthy(self.get_r(reg_base, reg_len, a)),
                        _ => self.get_r(reg_base, reg_len, a).is_nullish(),
                    };
                    if take {
                        pc = ((pc as i32) + inst.sbx()) as usize;
                        if pc < prev_pc {
                            if *fuel == 0 {
                                self.fuel_used = max_fuel;
                                self.record_cold_fuel_trace(proto_id, &code, pc, prev_pc, op_u8);
                                self.drain_frames_to_base(base_depth);
                                return FrameStep::Done(Err(JsTrap::FuelExhausted));
                            }
                            *fuel = fuel.saturating_sub(1);
                        }
                    }
                    continue;
                }
                41 | 43 | 66 | 68 => {
                    if self.try_exec_get_prop_ic(
                        proto_id, &code, reg_base, reg_len, &mut pc, inst, op_u8,
                    ) {
                        continue;
                    }
                }
                42 | 67 => {
                    if self.try_exec_set_prop_ic(
                        proto_id, &code, reg_base, reg_len, &mut pc, inst, op_u8,
                    ) {
                        continue;
                    }
                }
                _ => {}
            }
            self.fuel_used = max_fuel.saturating_sub(*fuel);
            if self.probe_enabled {
                self.probe.slow_ops_executed = self.probe.slow_ops_executed.saturating_add(1);
            }
            if Self::op_can_alloc(op_u8)
                && self.heap_len() >= self.gc.effective_threshold(self.policy.max_heap_objects)
            {
                self.maybe_collect_garbage_in_frame();
            }
            self.call_frames[top_idx].pc = pc;
            let mut try_stack = std::mem::take(&mut self.call_frames[top_idx].try_stack);
            let mut suspend_prom: Option<(u32, u8)> = None;
            let mut push_frame: Option<(PendingFramePush, u8)> = None;
            let mut fx = FrameExec {
                proto_id,
                code: &code,
                reg_base,
                reg_len,
                upval_base,
                upval_len,
                args_base,
                args_len,
                open_base,
                pc: &mut pc,
                try_stack: &mut try_stack,
                suspend_prom: &mut suspend_prom,
                push_frame: &mut push_frame,
            };
            let uc_lookup = if self.use_counter.is_some() {
                self.peek_usecounter_obj_lookup(op_u8, reg_base, reg_len, inst)
            } else {
                None
            };
            let step = self.exec_slow_op(inst, &mut fx, doc.as_deref_mut());
            self.call_frames[top_idx].pc = pc;
            self.call_frames[top_idx].try_stack = try_stack;
            *fuel = max_fuel.saturating_sub(self.fuel_used);
            if let Some((awaited_pid, await_dst)) = suspend_prom {
                self.fuel_used = max_fuel.saturating_sub(*fuel);
                let res = self.suspend_async_frame_idx(top_idx, await_dst, awaited_pid);
                return self.finish_popped_return(base_depth, res);
            }
            if self.pending_yield.is_some() {
                self.fuel_used = max_fuel.saturating_sub(*fuel);
                let res = self.suspend_generator_frame_idx(top_idx);
                return self.finish_popped_return(base_depth, res);
            }
            if let Err(trap) = step {
                return self.unwind_call_frames(base_depth, op_u8, trap, fuel, max_fuel);
            }
            if let Some((uc_recv, uc_key)) = uc_lookup {
                self.record_usecounter_obj_lookup_miss(
                    (proto_id, prev_pc, op_u8, inst),
                    uc_recv,
                    uc_key,
                    (reg_base, reg_len),
                );
            }
            if let Some((pending, dst_reg)) = push_frame {
                return self.push_pending_call_frame(
                    base_depth, op_u8, pending, dst_reg, fuel, max_fuel,
                );
            }
            if Self::op_can_alloc(op_u8) {
                self.maybe_collect_garbage_in_frame();
            }
            if !self.node_proto_consts_synced && matches!(op_u8, 41 | 43 | 45 | 66 | 68) {
                self.maybe_sync_node_proto_consts();
            }
            if pc < prev_pc {
                if *fuel == 0 {
                    self.fuel_used = max_fuel;
                    self.record_cold_fuel_trace(proto_id, &code, pc, prev_pc, op_u8);
                    self.drain_frames_to_base(base_depth);
                    return FrameStep::Done(Err(JsTrap::FuelExhausted));
                }
                *fuel = fuel.saturating_sub(1);
            }
        }
    }

    pub(crate) fn exec_frame(
        &mut self,
        proto_id: u32,
        this_val: JsWord,
        args: &[JsWord],
        upvals: &[u32],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if self.rust_reentry_depth >= MAX_RUST_REENTRY_DEPTH {
            self.pending_resume_frame = None;
            self.pending_resume_gen = None;
            return Err(JsTrap::CallDepthExceeded);
        }
        self.rust_reentry_depth += 1;
        let res = self.exec_frame_inner(proto_id, this_val, args, upvals, doc);
        self.rust_reentry_depth -= 1;
        res
    }

    #[inline(never)]
    fn exec_frame_inner(
        &mut self,
        proto_id: u32,
        this_val: JsWord,
        args: &[JsWord],
        upvals: &[u32],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let Some(base_depth) = self.enter_exec_frame(proto_id, this_val, args, upvals)? else {
            return self.alloc_generator_obj(proto_id, this_val, args, upvals);
        };
        let max_fuel = self.fuel_limit;
        let mut fuel = max_fuel.saturating_sub(self.fuel_used);
        let res = loop {
            match self.step_top_call_frame(base_depth, doc.as_deref_mut(), &mut fuel, max_fuel) {
                FrameStep::Continue => {}
                FrameStep::Done(r) => break r,
            }
        };
        self.fuel_used = max_fuel.saturating_sub(fuel);
        res
    }

    pub(crate) fn trap_err_word(&mut self, trap: &JsTrap) -> JsWord {
        if self.last_exc != JsWord::UNDEFINED {
            self.last_exc
        } else {
            self.alloc_str(format!("{trap:?}"))
        }
    }

    pub(super) fn try_catch_pc(
        &mut self,
        op_u8: u8,
        trap: &JsTrap,
        try_stack: &mut Vec<(usize, bool)>,
    ) -> Option<usize> {
        if !is_catchable(trap) {
            return None;
        }
        let (catch_pc, is_catch) = try_stack.pop()?;
        if is_catch {
            self.catch_depth = self.catch_depth.saturating_sub(1);
            if self.use_counter.is_some() {
                self.record_usecounter_caught_trap(trap);
            }
        }
        if op_u8 != RegOp::Throw as u8
            && !(matches!(trap, JsTrap::RuntimeError(_)) && self.last_exc != JsWord::UNDEFINED)
        {
            self.last_exc = self.alloc_str(format!("{trap:?}"));
        }
        Some(catch_pc)
    }
}
