use crate::constants::vm_sentinels::{
    KEY_ITER_DONE, KEY_ITER_IDX, KEY_ITER_ITEMS,
    SENTINEL_PROTO,
};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_intrinsics::{call_method_builtin, new_builtin_ctor};
use crate::reg_vm::{
    is_catchable, NativeFn, PendingFramePush, RegVm,
    TimerEntry,
};
use crate::reg_vm_ops::SmallCallArgs;
use crate::zero_js_ast::JsTrap;
use super::parse_date_uri::*;

impl RegVm {
    fn ensure_elem_proto_slot(
        &mut self,
        elem_w: JsWord,
        proto_w: Option<JsWord>,
    ) -> Result<(), JsTrap> {
        if let (Some(eid), Some(pw)) = (elem_w.as_elem_id(), proto_w) {
            let proto_sym = self.syms.intern(SENTINEL_PROTO);
            if self.get_elem_expando(eid, proto_sym).is_none() {
                let oid = self.ensure_elem_expando_oid(eid)?;
                self.write_obj_slot_sym_raw(oid, proto_sym, pw)?;
            }
        }
        Ok(())
    }

    pub(crate) fn construct_custom_element(
        &mut self,
        ctor: JsWord,
        elem_w: JsWord,
        doc: &mut Document,
    ) -> Result<JsWord, JsTrap> {
        let proto_w = self.resolve_proto_prop_mut(ctor)?;
        self.ensure_elem_proto_slot(elem_w, proto_w)?;
        let prev_nt = self.current_new_target;
        let prev_ce_len = self.ce_construct_stack.len();
        self.current_new_target = ctor;
        self.ce_construct_stack.push(elem_w);
        let (target, eff_args) = self.unwrap_bound_ctor(ctor, &[]);
        let res = if let Some(cid) = target.as_class_id() {
            self.construct_class_in_place(cid, elem_w, &eff_args, Some(doc), 0)
        } else if self.is_callable_word(target) {
            self.call_word(target, elem_w, &eff_args, Some(doc))
        } else {
            Ok(elem_w)
        };
        self.ce_construct_stack.truncate(prev_ce_len);
        self.current_new_target = prev_nt;
        self.map_webidl_catch_type_error(res)
    }

    pub(crate) fn new_call(
        &mut self,
        ctor: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        self.new_call_with_target_at_site(ctor, args, ctor, doc, 0)
    }

    pub(crate) fn new_call_at_site_or_defer(
        &mut self,
        ctor: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
        alloc_site: u32,
        defer: &mut Option<PendingFramePush>,
    ) -> Result<JsWord, JsTrap> {
        self.new_call_with_target_at_site_impl(ctor, args, ctor, doc, alloc_site, Some(defer))
    }

    pub(crate) fn new_call_with_target(
        &mut self,
        ctor: JsWord,
        args: &[JsWord],
        new_target: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        self.new_call_with_target_at_site(ctor, args, new_target, doc, 0)
    }

    pub(crate) fn new_call_with_target_at_site(
        &mut self,
        ctor: JsWord,
        args: &[JsWord],
        new_target: JsWord,
        doc: Option<&mut Document>,
        alloc_site: u32,
    ) -> Result<JsWord, JsTrap> {
        self.new_call_with_target_at_site_impl(ctor, args, new_target, doc, alloc_site, None)
    }

    pub(super) fn new_call_with_target_at_site_impl(
        &mut self,
        ctor: JsWord,
        args: &[JsWord],
        new_target: JsWord,
        doc: Option<&mut Document>,
        alloc_site: u32,
        mut defer: Option<&mut Option<PendingFramePush>>,
    ) -> Result<JsWord, JsTrap> {
        let prev_nt = self.current_new_target;
        self.current_new_target = new_target;
        let res = self.new_call_inner_at_site_impl(
            ctor,
            args,
            doc,
            alloc_site,
            defer.as_deref_mut(),
        );
        if let Some(d) = defer {
            if let Some(p) = d.as_mut() {
                if let Some((_, ref mut saved_nt)) = p.new_call_inst {
                    *saved_nt = prev_nt;
                }
                return res;
            }
        }
        self.current_new_target = prev_nt;
        self.map_webidl_catch_type_error(res)
    }

    fn new_call_inner_at_site_impl(
        &mut self,
        ctor: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
        alloc_site: u32,
        defer: Option<&mut Option<PendingFramePush>>,
    ) -> Result<JsWord, JsTrap> {
        let nt_proto_oid = if self.current_new_target != ctor && !self.current_new_target.is_nullish() {
            self.resolve_proto_prop_mut(self.current_new_target)?.and_then(|w| w.as_obj_id())
        } else {
            None
        };
        if let Some(fid) = ctor.as_func_id() {
            let cl = self
                .closures
                .get(fid as usize)
                .cloned()
                .ok_or_else(|| JsTrap::TypeError("bad func".to_string()))?;
            if self
                .protos
                .get(cl.proto_id as usize)
                .is_some_and(|p| p.code.is_generator && !p.code.is_async)
            {
                return Err(JsTrap::TypeError(
                    "Generator function is not a constructor".to_string(),
                ));
            }
            let proto_oid = if let Some(p) = nt_proto_oid {
                Some(p)
            } else if self.is_user_closure(ctor).is_some() {
                self.get_or_create_user_proto(ctor)?.and_then(|w| w.as_obj_id())
            } else {
                None
            };
            let inst = self.alloc_obj_with_proto_at_site(None, proto_oid, false, false, alloc_site)?;
            if let Some(d) = defer {
                let depth = self.call_frames.len();
                self.set_callee_at_depth(depth, ctor);
                *d = Some(PendingFramePush {
                    proto_id: cl.proto_id,
                    this_val: inst,
                    args: SmallCallArgs::from_slice(args),
                    upvals: cl.upvals,
                    new_call_inst: Some((inst, JsWord::UNDEFINED)),
                    gen_step: None,
                });
                return Ok(inst);
            }
            let depth = self.call_frames.len();
            self.set_callee_at_depth(depth, ctor);
            let ret = self.exec_frame_sync_open(cl.proto_id, inst, args, &cl.upvals, doc);
            self.gc.callee_by_depth.truncate(depth);
            let ret = ret?;
            return Ok(if is_obj_override(ret) { ret } else { inst });
        }
        if let Some(cid) = ctor.as_class_id() {
            if self.is_web_element_class(cid) && !self.ce_construct_stack.is_empty() {
                if let Some(elem_w) = self.ce_construct_stack.pop() {
                    let pw = nt_proto_oid.map(JsWord::from_obj_id);
                    self.ensure_elem_proto_slot(elem_w, pw)?;
                    return Ok(elem_w);
                }
            }
            let proto_oid = if let Some(p) = nt_proto_oid {
                Some(p)
            } else if self.is_user_class(ctor).is_some() {
                self.get_or_create_user_proto(ctor)?.and_then(|w| w.as_obj_id())
            } else {
                self.get_user_fn_proto_oid_ro(ctor)
            };
            let inst = self.alloc_obj_with_proto_at_site(Some(cid), proto_oid, false, false, alloc_site)?;
            return self.construct_class_in_place(cid, inst, args, doc, 0);
        }
        if let Some(nid) = ctor.as_nat_id() {
            let nf = self
                .native_fns
                .get(nid as usize)
                .cloned()
                .ok_or_else(|| JsTrap::TypeError("bad native ctor".to_string()))?;
            return match nf {
                NativeFn::DateCtor => self.alloc_date_obj(args),
                NativeFn::FunctionCtor => return Err(JsTrap::DynamicCodeForbidden),
                NativeFn::ErrorCtor(kind) => self.alloc_error_obj(kind, args),
                NativeFn::ImageCtor => self.alloc_image_obj(),
                NativeFn::RegExpCtor => self.eval_regexp_ctor_new(args, doc),
                NativeFn::StringCtor => {
                    let s = self.eval_string_ctor_arg(args, false, doc)?;
                    let sw = self.alloc_str(s);
                    self.alloc_prim_wrapper_for_ctor(ctor, nt_proto_oid, sw, alloc_site)
                }
                NativeFn::NumberCtor => {
                    let n = self.eval_number_ctor_arg(args, true, doc)?;
                    self.alloc_prim_wrapper_for_ctor(ctor, nt_proto_oid, JsWord::from_num(n), alloc_site)
                }
                NativeFn::BooleanCtor => {
                    let b = args.first().is_some_and(|&w| self.is_truthy(w));
                    self.alloc_prim_wrapper_for_ctor(ctor, nt_proto_oid, JsWord::from_bool(b), alloc_site)
                }
                NativeFn::ProxyCtor => self.alloc_proxy_obj(args),
                NativeFn::IteratorCtor => {
                    if self.current_new_target == ctor {
                        return Err(JsTrap::TypeError(
                            "Abstract class Iterator not directly constructable".to_string(),
                        ));
                    }
                    self.alloc_obj_with_proto(None, nt_proto_oid, false, false)
                }
                NativeFn::BoundFn { func, bound_args, .. } => {
                    let mut combined = bound_args;
                    combined.extend_from_slice(args);
                    let next_nt = if self.current_new_target == ctor {
                        func
                    } else {
                        self.current_new_target
                    };
                    self.new_call_with_target_at_site_impl(
                        func, &combined, next_nt, doc, alloc_site, defer,
                    )
                }
                _ => Err(JsTrap::TypeError(format!("not a constructor: {}", self.format_word(ctor)))),
            };
        }
        if let Some(host) = ctor.as_host() {
            return new_builtin_ctor(self, host, args, doc);
        }
        if let Some(oid) = ctor.as_obj_id() {
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&oid) {
                return self.proxy_construct_depth(oid, args, ctor, doc, 0);
            }
            let hook = self
                .get_obj_prop_by_name(oid, "__new__")
                .or_else(|| self.get_obj_prop_by_name(oid, "construct"))
                .or_else(|| self.get_obj_prop_by_name(oid, "__call__"));
            if let Some(f) = hook {
                if f.as_func_id().is_some() || f.as_nat_id().is_some() || f.as_class_id().is_some() {
                    let inst = self.alloc_obj(None)?;
                    let ret = self.call_word(f, inst, args, doc)?;
                    return Ok(if is_obj_override(ret) { ret } else { inst });
                }
            }
            return call_method_builtin(self, ctor, "__new__", args, doc);
        }
        Err(JsTrap::TypeError(format!("not a constructor: {}", self.format_word(ctor))))
    }

    pub(super) fn eval_iter_next(&mut self, this_val: JsWord) -> Result<JsWord, JsTrap> {
        let Some(oid) = this_val.as_obj_id() else {
            return Err(JsTrap::TypeError("Iterator.next called on non-object".to_string()));
        };
        let done_flag = self.get_obj_prop_by_name(oid, KEY_ITER_DONE) == Some(JsWord::TRUE);
        let idx = self.get_obj_prop_by_name(oid, KEY_ITER_IDX).and_then(|w| w.as_int()).unwrap_or(0).max(0) as usize;
        let items_w = self.get_obj_prop_by_name(oid, KEY_ITER_ITEMS).unwrap_or(JsWord::UNDEFINED);
        let item = if done_flag {
            None
        } else {
            items_w.as_arr_id().and_then(|aid| self.arrays.get(aid as usize).and_then(|a| a.get(idx).copied()))
        };
        let res = self.alloc_obj(None)?;
        if let Some(val) = item {
            self.set_obj_prop_name(this_val, KEY_ITER_IDX, JsWord::from_int((idx + 1) as i32))?;
            self.set_obj_prop_name(res, "value", val)?;
            self.set_obj_prop_name(res, "done", JsWord::FALSE)?;
        } else {
            self.set_obj_prop_name(this_val, KEY_ITER_DONE, JsWord::TRUE)?;
            self.set_obj_prop_name(res, "value", JsWord::UNDEFINED)?;
            self.set_obj_prop_name(res, "done", JsWord::TRUE)?;
        }
        Ok(res)
    }

    pub(super) fn eval_bigint_ctor(&mut self, w: JsWord) -> Result<JsWord, JsTrap> {
        if w.is_bigint() {
            return Ok(w);
        }
        if w == JsWord::TRUE {
            return self.alloc_bigint(1);
        }
        if w == JsWord::FALSE {
            return self.alloc_bigint(0);
        }
        if let Some(i) = w.as_int() {
            return self.alloc_bigint(i128::from(i));
        }
        if let Some(n) = w.as_f64() {
            if !n.is_finite() || n.fract() != 0.0 {
                return Err(JsTrap::TypeError("Cannot convert non-integer number to BigInt".to_string()));
            }
            if !(-170_141_183_460_469_231_731_687_303_715_884_105_728.0..170_141_183_460_469_231_731_687_303_715_884_105_728.0).contains(&n) {
                return Err(JsTrap::TypeError("Number out of i128 BigInt range".to_string()));
            }
            return self.alloc_bigint(n as i128);
        }
        if let Some(sid) = w.as_str_id() {
            let s = self.strings.get(sid as usize).cloned().unwrap_or_default();
            let v = crate::reg_vm::parse_bigint(&s)?;
            return self.alloc_bigint(v);
        }
        Err(JsTrap::TypeError("Cannot convert value to BigInt".to_string()))
    }

    pub(super) fn eval_bigint_wrap(
        &mut self,
        is_signed: bool,
        args: &[JsWord],
    ) -> Result<JsWord, JsTrap> {
        let bits_num = args.first().map_or(0.0, |&w| self.to_num(w));
        if !bits_num.is_finite() || bits_num < 0.0 {
            return Err(JsTrap::TypeError("BigInt bit width must be non-negative".to_string()));
        }
        let bits = if bits_num >= 128.0 { 128u32 } else { bits_num.trunc() as u32 };
        let val_w = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
        let Some(bid) = val_w.as_bigint_id() else {
            return Err(JsTrap::TypeError("BigInt.asUintN/asIntN requires a BigInt".to_string()));
        };
        let v = self.bigint_val(bid);
        let out = if bits == 0 {
            0
        } else if !is_signed {
            if bits <= 127 {
                let mask = (1u128 << bits) - 1;
                ((v as u128) & mask) as i128
            } else if v >= 0 {
                v
            } else {
                (v as u128) as i128
            }
        } else if bits <= 127 {
            let shift = 128 - bits;
            v.wrapping_shl(shift).wrapping_shr(shift)
        } else {
            v
        };
        self.alloc_bigint(out)
    }

    pub(crate) fn drain_microtasks(&mut self, mut doc: Option<&mut Document>) -> Result<(), JsTrap> {
        let mut guard: usize = 0;
        let mut wave_cutoff: u64 = u64::MAX;
        loop {
            while let Some(task) = self.microtasks.pop_front() {
                guard = guard.saturating_add(1);
                self.fuel_used = self.fuel_used.saturating_add(1);
                if guard > 4_096 || self.fuel_used >= self.fuel_limit {
                    self.record_cold_drain_trace(task.cb, "microtask_drain");
                    self.microtasks.clear();
                    return Err(JsTrap::FuelExhausted);
                }
                let Some(cb) = task.cb else {
                    if let Some(tp) = task.target_prom {
                        self.settle_promise(tp, task.is_reject, task.arg)?;
                    }
                    continue;
                };
                self.last_exc = JsWord::UNDEFINED;
                if let Some(tp) = task.target_prom {
                    self.pin_prom(tp);
                }
                let call_res = self.call_word(cb, JsWord::UNDEFINED, &[task.arg], doc.as_deref_mut());
                let settle_res = match call_res {
                    Ok(out) => match task.target_prom {
                        Some(tp) => self.settle_promise(tp, false, out),
                        None => Ok(()),
                    },
                    Err(trap) => {
                        if let Some(tp) = task.target_prom.filter(|_| is_catchable(&trap)) {
                            let err_w = self.trap_err_word(&trap);
                            self.settle_promise(tp, true, err_w)
                        } else {
                            Err(trap)
                        }
                    }
                };
                if let Some(tp) = task.target_prom {
                    self.unpin_prom(tp);
                }
                settle_res?;
            }
            crate::reg_intrinsics::reg_webapi::flush_microtask_observers(self, doc.as_deref_mut())?;
            if !self.microtasks.is_empty() {
                guard = guard.saturating_add(1);
                if guard > 4_096 {
                    self.record_cold_drain_trace(None, "microtask_drain");
                    self.microtasks.clear();
                    return Err(JsTrap::FuelExhausted);
                }
                continue;
            }
            let coop_loop = self
                .syms
                .get(crate::reg_intrinsics::reg_webapi::KEY_COOP_LOOP_FLAG)
                .and_then(|s| self.globals.get(&s))
                .is_some_and(|&w| self.is_truthy(w));
            if coop_loop || self.timers.is_empty() {
                break;
            }
            if wave_cutoff == u64::MAX {
                wave_cutoff = self.next_timer_seq.saturating_add(1);
            }
            let Some(timer) = self.pop_ready_timer(wave_cutoff) else {
                break;
            };
            guard = guard.saturating_add(1);
            self.fuel_used = self.fuel_used.saturating_add(1);
            if guard > 4_096 || self.fuel_used >= self.fuel_limit {
                self.record_cold_drain_trace(Some(timer.cb), "timer_drain");
                self.microtasks.clear();
                return Err(JsTrap::FuelExhausted);
            }
            let t_args = self.timer_args.remove(&timer.seq).unwrap_or_default();
            if let Err(trap) = self.call_word(timer.cb, JsWord::UNDEFINED, &t_args, doc.as_deref_mut()) {
                if is_catchable(&trap) {
                    self.blocked_traps.push(trap);
                } else {
                    self.microtasks.clear();
                    return Err(trap);
                }
            }
        }
        Ok(())
    }

    fn pop_ready_timer(&mut self, wave_cutoff: u64) -> Option<TimerEntry> {
        let mut best: Option<(usize, u64, u64)> = None;
        for (i, t) in self.timers.iter().enumerate() {
            if t.seq >= wave_cutoff && t.delay_ms >= 16 {
                continue;
            }
            let key = (t.delay_ms, t.seq);
            if best.is_none_or(|(_, d, s)| key < (d, s)) {
                best = Some((i, t.delay_ms, t.seq));
            }
        }
        let (idx, _, _) = best?;
        (idx < self.timers.len()).then(|| self.timers.remove(idx))
    }
}
