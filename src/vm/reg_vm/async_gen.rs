use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_bytecode::RegOp;
use crate::zero_js_ast::JsTrap;

use super::types::{
    GenExecMode, GenState, JsCallFrame, NativeFn, PendingFramePush, PromHandler, RegVm,
    SuspendedAsyncFrame,
};

impl RegVm {
    #[inline(never)]
    pub(super) fn capture_suspended_frame_at(
        &mut self,
        idx: usize,
        await_dst: u8,
        ret_prom_id: u32,
    ) -> SuspendedAsyncFrame {
        let (
            proto_id,
            pc,
            open_base,
            reg_base,
            reg_len,
            args_base,
            args_len,
            upval_base,
            upval_len,
        ) = {
            let st = &self.call_frames[idx];
            (
                st.proto_id,
                st.pc,
                st.open_base,
                st.reg_base,
                st.reg_len,
                st.args_base,
                st.args_len,
                st.upval_base,
                st.upval_len,
            )
        };
        if open_base < self.frame_open_upvals.len() {
            self.flush_open_upvals_stack(reg_base, open_base);
        }
        let args = self.value_stack[args_base..args_base.saturating_add(args_len)].to_vec();
        let regs = self.value_stack[reg_base..reg_base.saturating_add(reg_len)].to_vec();
        let upvals =
            self.upval_root_stack[upval_base..upval_base.saturating_add(upval_len)].to_vec();
        let open_upvals = self.frame_open_upvals[open_base..].to_vec();
        let try_stack = std::mem::take(&mut self.call_frames[idx].try_stack);
        SuspendedAsyncFrame {
            proto_id,
            pc,
            await_dst,
            regs,
            args,
            upvals,
            open_upvals,
            try_stack,
            ret_prom_id,
        }
    }

    #[inline(never)]
    pub(super) fn restore_suspended_frame(
        &mut self,
        frame: SuspendedAsyncFrame,
        resume_kind: u8,
        val: JsWord,
        is_async_mode: bool,
    ) -> Result<JsCallFrame, JsTrap> {
        let mut try_stack = frame.try_stack;
        let rem_catches = try_stack.iter().filter(|&&(_, c)| c).count() as u32;
        self.catch_depth = self.catch_depth.saturating_add(rem_catches);
        let mut pc = frame.pc;
        let mut early_reject_val = None;
        let mut write_resumed_val = true;
        if resume_kind == 1 {
            write_resumed_val = false;
            while let Some(&(_, true)) = try_stack.last() {
                try_stack.pop();
                self.catch_depth = self.catch_depth.saturating_sub(1);
            }
            let Some((fin_pc, false)) = try_stack.pop() else {
                self.catch_depth = self
                    .catch_depth
                    .saturating_sub(try_stack.iter().filter(|&&(_, c)| c).count() as u32);
                return Err(JsTrap::RuntimeError(
                    "missing finally handler on generator return".to_string(),
                ));
            };
            pc = fin_pc;
            self.pending_gen_return_val = Some(val);
        } else if resume_kind == 2 {
            write_resumed_val = false;
            self.last_exc = val;
            let trap = JsTrap::RuntimeError(self.format_thrown_word(val));
            let op_u8 = if is_async_mode {
                RegOp::Await as u8
            } else {
                RegOp::Yield as u8
            };
            if let Some(catch_pc) = self.try_catch_pc(op_u8, &trap, &mut try_stack) {
                pc = catch_pc;
            } else if is_async_mode {
                self.last_exc = JsWord::UNDEFINED;
                early_reject_val = Some(val);
            } else {
                self.catch_depth = self.catch_depth.saturating_sub(rem_catches);
                return Err(trap);
            }
        }
        let code = self
            .protos
            .get(frame.proto_id as usize)
            .ok_or_else(|| {
                self.pending_gen_return_val = None;
                self.catch_depth = self
                    .catch_depth
                    .saturating_sub(try_stack.iter().filter(|&&(_, c)| c).count() as u32);
                JsTrap::RuntimeError("bad proto".to_string())
            })?
            .code
            .clone();
        let prev_module_spec_id = self.current_module_spec_id;
        if !self.module_proto_ranges.is_empty() {
            self.current_module_spec_id = self.module_spec_id_for_proto(frame.proto_id);
        }
        self.fuel_used = self.fuel_used.saturating_add(1);
        self.call_depth = self.call_depth.saturating_add(1);
        let prev_vsp = self.vsp;
        let prev_upval_top = self.upval_root_stack.len();
        let prev_open_top = self.frame_open_upvals.len();
        let args_base = prev_vsp;
        let args_len = frame.args.len();
        let reg_base = args_base.saturating_add(args_len);
        let reg_len = frame.regs.len();
        let new_vsp = reg_base.saturating_add(reg_len);
        if self.value_stack.len() < new_vsp {
            self.value_stack.resize(new_vsp, JsWord::UNDEFINED);
        }
        if args_len > 0 {
            self.value_stack[args_base..reg_base].copy_from_slice(&frame.args);
        }
        if reg_len > 0 {
            self.value_stack[reg_base..new_vsp].copy_from_slice(&frame.regs);
        }
        self.vsp = new_vsp;
        let upval_base = prev_upval_top;
        let upval_len = frame.upvals.len();
        if upval_len > 0 {
            self.upval_root_stack.extend_from_slice(&frame.upvals);
        }
        let open_base = prev_open_top;
        if !frame.open_upvals.is_empty() {
            self.frame_open_upvals.extend_from_slice(&frame.open_upvals);
            self.reload_open_upvals_stack(reg_base, open_base);
        }
        if self.probe_enabled && self.vsp > self.probe.max_vsp {
            self.probe.max_vsp = self.vsp;
        }
        if write_resumed_val {
            self.set_r(reg_base, reg_len, usize::from(frame.await_dst), val);
        }
        Ok(JsCallFrame {
            proto_id: frame.proto_id,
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
            try_stack,
            pc,
            ret_prom_id: is_async_mode.then_some(frame.ret_prom_id),
            early_reject_val,
            ret_dst: 0,
            new_call_inst: None,
            gen_oid: None,
        })
    }

    #[cold]
    #[inline(never)]
    pub(super) fn suspend_async_frame_idx(
        &mut self,
        idx: usize,
        await_dst: u8,
        awaited_pid: u32,
    ) -> Result<JsWord, JsTrap> {
        let ret_pid = match self.call_frames[idx].ret_prom_id {
            Some(p) => p,
            None => self.make_pending_promise()?,
        };
        let frame = self.capture_suspended_frame_at(idx, await_dst, ret_pid);
        let fid = if let Some(slot) = self.free_suspended_frames.pop() {
            if let Some(entry) = self.suspended_frames.get_mut(slot as usize) {
                *entry = Some(frame);
            }
            slot
        } else {
            let slot = self.suspended_frames.len() as u32;
            self.suspended_frames.push(Some(frame));
            slot
        };
        let ok_fn = self.alloc_native(NativeFn::ResumeAsync {
            frame_id: fid,
            is_reject: false,
        })?;
        let err_fn = self.alloc_native(NativeFn::ResumeAsync {
            frame_id: fid,
            is_reject: true,
        })?;
        if let Some(p) = self.promises.get_mut(awaited_pid as usize) {
            p.handlers.push(PromHandler {
                on_fulfilled: Some(ok_fn),
                on_rejected: Some(err_fn),
                target_prom: u32::MAX,
            });
        }
        Ok(JsWord::from_prom_id(ret_pid))
    }

    #[cold]
    #[inline(never)]
    pub(super) fn setup_resumed_frame(&mut self) -> Result<JsCallFrame, JsTrap> {
        let Some((fid, is_reject, awaited_val)) = self.pending_resume_frame.take() else {
            return Err(JsTrap::RuntimeError(
                "missing pending resume frame".to_string(),
            ));
        };
        let frame = self
            .suspended_frames
            .get_mut(fid as usize)
            .and_then(Option::take)
            .ok_or_else(|| JsTrap::RuntimeError("missing suspended frame".to_string()))?;
        self.free_suspended_frames.push(fid);
        let resume_kind = if is_reject { 2 } else { 0 };
        self.restore_suspended_frame(frame, resume_kind, awaited_val, true)
    }

    #[inline(never)]
    pub(super) fn ensure_generator_proto(&mut self) -> Result<u32, JsTrap> {
        if let Some(oid) = self.generator_proto {
            return Ok(oid);
        }
        let iter_proto = match self.resolve_iterator_proto_oid(0)? {
            Some(oid) => Some(oid),
            None => self
                .resolve_proto_prop_mut(JsWord::from_host(HostBuiltin::Object))?
                .and_then(|w| w.as_obj_id()),
        };
        let proto_w = self.alloc_obj_with_proto(None, iter_proto, false, false)?;
        let oid = proto_w
            .as_obj_id()
            .ok_or_else(|| JsTrap::RuntimeError("generator proto alloc failed".to_string()))?;
        let next_fn = self.alloc_native(NativeFn::GenStep(0))?;
        let ret_fn = self.alloc_native(NativeFn::GenStep(1))?;
        let throw_fn = self.alloc_native(NativeFn::GenStep(2))?;
        let self_fn = self.alloc_native(NativeFn::ReturnThis)?;
        self.set_obj_prop_name(proto_w, "next", next_fn)?;
        self.set_obj_prop_name(proto_w, "return", ret_fn)?;
        self.set_obj_prop_name(proto_w, "throw", throw_fn)?;
        self.set_obj_prop_name(proto_w, "Symbol(Symbol.iterator)", self_fn)?;
        if let Some(sym_w) = self.get_symbol_static_prop("iterator")? {
            let key = self.format_word(sym_w);
            self.set_obj_prop_name(proto_w, &key, self_fn)?;
        }
        let gen_tag = self.alloc_str("Generator".to_string());
        self.set_obj_prop_name(proto_w, "Symbol(Symbol.toStringTag)", gen_tag)?;
        if let Some(sym_w) = self.get_symbol_static_prop("toStringTag")? {
            let key = self.format_word(sym_w);
            self.set_obj_prop_name(proto_w, &key, gen_tag)?;
        }
        if let Some(o) = self.objects.get_mut(oid as usize) {
            o.sealed_proto = true;
            o.proto_tier = crate::nanbox::ProtoTier::PrimordialCore;
            o.frozen = true;
        }
        self.intrinsic_proto_oids.insert(oid);
        self.generator_proto = Some(oid);
        Ok(oid)
    }

    #[inline(never)]
    pub(crate) fn alloc_generator_obj(
        &mut self,
        proto_id: u32,
        this_val: JsWord,
        args: &[JsWord],
        upvals: &[u32],
    ) -> Result<JsWord, JsTrap> {
        let proto_oid = self.ensure_generator_proto()?;
        let gen_w = self.alloc_obj_with_proto(None, Some(proto_oid), false, false)?;
        if let Some(oid) = gen_w.as_obj_id() {
            self.gen_states.insert(
                oid,
                GenState::Start {
                    proto_id,
                    this_val,
                    args: args.to_vec(),
                    upvals: upvals.to_vec(),
                },
            );
        }
        Ok(gen_w)
    }

    #[inline(never)]
    pub(super) fn suspend_generator_frame_idx(&mut self, idx: usize) -> Result<JsWord, JsTrap> {
        let Some((yield_dst, yielded_val)) = self.pending_yield.take() else {
            return Ok(JsWord::UNDEFINED);
        };
        let frame = self.capture_suspended_frame_at(idx, yield_dst, 0);
        self.pending_yielded_frame = Some(frame);
        Ok(yielded_val)
    }

    #[inline(never)]
    pub(super) fn setup_gen_frame(&mut self) -> Result<JsCallFrame, JsTrap> {
        let Some(mode) = self.pending_resume_gen.take() else {
            return Err(JsTrap::RuntimeError(
                "missing pending generator mode".to_string(),
            ));
        };
        match mode {
            GenExecMode::Start {
                proto_id,
                this_val,
                args,
                upvals,
            } => self.prepare_call_frame(proto_id, this_val, &args, &upvals, 0, None),
            GenExecMode::Resume {
                frame,
                kind,
                val,
            } => self.restore_suspended_frame(frame, kind, val, false),
        }
    }

    #[inline(never)]
    pub(crate) fn make_iter_result(
        &mut self,
        value: JsWord,
        done: bool,
    ) -> Result<JsWord, JsTrap> {
        let res = self.alloc_obj(None)?;
        self.set_obj_prop_name(res, "value", value)?;
        self.set_obj_prop_name(res, "done", JsWord::from_bool(done))?;
        Ok(res)
    }

    #[inline(never)]
    pub(super) fn finish_completed_gen_step(
        &mut self,
        kind: u8,
        arg: JsWord,
    ) -> Result<JsWord, JsTrap> {
        match kind {
            1 => self.make_iter_result(arg, true),
            2 => {
                self.last_exc = arg;
                Err(JsTrap::RuntimeError(self.format_thrown_word(arg)))
            }
            _ => self.make_iter_result(JsWord::UNDEFINED, true),
        }
    }

    #[inline(never)]
    pub(super) fn finish_running_gen_step(
        &mut self,
        oid: u32,
        proto_id: u32,
        this_val: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let res = self.exec_frame(proto_id, this_val, &[], &[], doc);
        match res {
            Ok(val) => {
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
                self.pending_gen_return_val = None;
                self.gen_states.insert(oid, GenState::Completed);
                Err(trap)
            }
        }
    }

    #[inline(never)]
    pub(crate) fn run_generator_step(
        &mut self,
        this_val: JsWord,
        kind: u8,
        arg: JsWord,
        doc: Option<&mut Document>,
        defer: Option<&mut Option<PendingFramePush>>,
    ) -> Result<JsWord, JsTrap> {
        let Some(oid) = this_val.as_obj_id() else {
            return Err(JsTrap::TypeError(
                "Generator method called on non-object".to_string(),
            ));
        };
        let Some(state) = self.gen_states.remove(&oid) else {
            return Err(JsTrap::TypeError(
                "Generator method called on non-generator".to_string(),
            ));
        };
        match state {
            GenState::Executing => {
                self.gen_states.insert(oid, GenState::Executing);
                Err(JsTrap::TypeError(
                    "Generator is already executing".to_string(),
                ))
            }
            GenState::Completed => {
                self.gen_states.insert(oid, GenState::Completed);
                self.finish_completed_gen_step(kind, arg)
            }
            GenState::Start {
                proto_id,
                this_val: gen_this,
                args,
                upvals,
            } => {
                if kind != 0 {
                    self.gen_states.insert(oid, GenState::Completed);
                    return self.finish_completed_gen_step(kind, arg);
                }
                self.gen_states.insert(oid, GenState::Executing);
                let mode = GenExecMode::Start {
                    proto_id,
                    this_val: gen_this,
                    args,
                    upvals,
                };
                if let Some(d) = defer {
                    *d = Some(PendingFramePush {
                        proto_id,
                        this_val: gen_this,
                        args: crate::reg_vm_ops::SmallCallArgs::from_slice(&[]),
                        upvals: Vec::new(),
                        new_call_inst: None,
                        gen_step: Some((oid, mode)),
                    });
                    return Ok(JsWord::UNDEFINED);
                }
                self.pending_resume_gen = Some(mode);
                self.finish_running_gen_step(oid, proto_id, gen_this, doc)
            }
            GenState::Suspended(mut frame) => {
                if kind == 1 {
                    while let Some(&(_, true)) = frame.try_stack.last() {
                        frame.try_stack.pop();
                    }
                    if frame.try_stack.is_empty() {
                        self.gen_states.insert(oid, GenState::Completed);
                        return self.make_iter_result(arg, true);
                    }
                }
                let proto_id = frame.proto_id;
                self.gen_states.insert(oid, GenState::Executing);
                let mode = GenExecMode::Resume {
                    frame,
                    kind,
                    val: arg,
                };
                if let Some(d) = defer {
                    *d = Some(PendingFramePush {
                        proto_id,
                        this_val: JsWord::UNDEFINED,
                        args: crate::reg_vm_ops::SmallCallArgs::from_slice(&[]),
                        upvals: Vec::new(),
                        new_call_inst: None,
                        gen_step: Some((oid, mode)),
                    });
                    return Ok(JsWord::UNDEFINED);
                }
                self.pending_resume_gen = Some(mode);
                self.finish_running_gen_step(oid, proto_id, JsWord::UNDEFINED, doc)
            }
        }
    }

    pub(crate) fn resume_suspended_frame(
        &mut self,
        frame_id: u32,
        is_reject: bool,
        val: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        self.pending_resume_frame = Some((frame_id, is_reject, val));
        let _ = self.exec_frame(0, JsWord::UNDEFINED, &[], &[], doc)?;
        Ok(())
    }
}
