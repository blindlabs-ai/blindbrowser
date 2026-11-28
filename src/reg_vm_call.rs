//! Register VM function/method/constructor invocation and deterministic microtask draining.

use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_intrinsics::{call_method_builtin, new_builtin_ctor};
use crate::reg_json::json_parse;
use crate::reg_vm::{is_catchable, Microtask, NativeFn, RegEventBinding, RegVm, TimerEntry};
use crate::zero_js_ast::{is_forbidden_global, is_forbidden_prop, JsTrap};

impl RegVm {
    pub(crate) fn resolve_parent_class(&self, cid: u32) -> Option<u32> {
        let parent_sym = self.classes.get(cid as usize)?.parent_name?;
        self.globals.get(&parent_sym).and_then(|w| w.as_class_id())
    }

    pub(crate) fn lookup_class_method(&self, start_cid: u32, sym: SymId) -> Option<u32> {
        let mut cur = Some(start_cid);
        for _ in 0..16 {
            let cid = cur?;
            let cls = self.classes.get(cid as usize)?;
            if let Some((_, pid)) = cls.methods.iter().find(|(s, _)| *s == sym) {
                return Some(*pid);
            }
            cur = self.resolve_parent_class(cid);
        }
        None
    }

    pub(crate) fn lookup_class_ctor(&self, start_cid: u32) -> Option<u32> {
        let mut cur = Some(start_cid);
        for _ in 0..16 {
            let cid = cur?;
            let cls = self.classes.get(cid as usize)?;
            if let Some(pid) = cls.ctor_proto {
                return Some(pid);
            }
            cur = self.resolve_parent_class(cid);
        }
        None
    }

    pub(crate) fn call_super_ctor(
        &mut self,
        owner_cid: u32,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        let parent_cid = self
            .resolve_parent_class(owner_cid)
            .ok_or_else(|| JsTrap::TypeError("no parent class for super()".to_string()))?;
        if let Some(pid) = self.lookup_class_ctor(parent_cid) {
            let _ = self.exec_frame(pid, this_val, args, &[], doc)?;
        }
        Ok(())
    }

    pub(crate) fn call_super_method(
        &mut self,
        owner_cid: u32,
        sym: SymId,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let parent_cid = self
            .resolve_parent_class(owner_cid)
            .ok_or_else(|| JsTrap::TypeError("no parent class for super".to_string()))?;
        let pid = self
            .lookup_class_method(parent_cid, sym)
            .ok_or_else(|| JsTrap::TypeError(format!("unknown super method {}", self.syms.resolve(sym))))?;
        self.exec_frame(pid, this_val, args, &[], doc)
    }

    pub(crate) fn call_word(
        &mut self,
        callee: JsWord,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if let Some(fid) = callee.as_func_id() {
            let cl = self
                .closures
                .get(fid as usize)
                .cloned()
                .ok_or_else(|| JsTrap::TypeError("bad func".to_string()))?;
            return self.exec_frame(cl.proto_id, this_val, args, &cl.upvals, doc);
        }
        if let Some(nid) = callee.as_nat_id() {
            let nf = self
                .native_fns
                .get(nid as usize)
                .cloned()
                .ok_or_else(|| JsTrap::TypeError("bad native fn".to_string()))?;
            return match nf {
                NativeFn::PromiseResolve(pid) => {
                    let v = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    self.settle_promise(pid, false, v)?;
                    Ok(JsWord::UNDEFINED)
                }
                NativeFn::PromiseReject(pid) => {
                    let v = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    self.settle_promise(pid, true, v)?;
                    Ok(JsWord::UNDEFINED)
                }
                NativeFn::RespText(sid) => self.make_resolved_promise(JsWord::from_str_id(sid)),
                NativeFn::RespJson(sid) => {
                    let body = self.strings.get(sid as usize).cloned().unwrap_or_default();
                    let parsed = json_parse(self, &body)?;
                    self.make_resolved_promise(parsed)
                }
            };
        }
        if let Some(host) = callee.as_host() {
            return match host {
                HostBuiltin::BlindFetch => crate::reg_intrinsics_std::eval_reg_fetch(self, args),
                HostBuiltin::Fetch => crate::reg_intrinsics_std::eval_reg_fetch_async(self, args),
                HostBuiltin::SetTimeout => {
                    let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let delay_ms = args.get(1).map_or(0u64, |&w| self.to_num(w).max(0.0) as u64);
                    let seq = self.next_timer_seq;
                    self.next_timer_seq = self.next_timer_seq.saturating_add(1);
                    self.timers.push(TimerEntry { delay_ms, seq, cb });
                    Ok(JsWord::from_int(seq as i32))
                }
                HostBuiltin::QueueMicrotask => {
                    let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    self.microtasks.push_back(Microtask {
                        cb: Some(cb),
                        arg: JsWord::UNDEFINED,
                        is_reject: false,
                        target_prom: None,
                    });
                    Ok(JsWord::UNDEFINED)
                }
                _ => Err(JsTrap::TypeError(format!("not callable: {}", self.format_word(callee)))),
            };
        }
        Err(JsTrap::TypeError(format!("not callable: {}", self.format_word(callee))))
    }

    pub(crate) fn call_method_sym(
        &mut self,
        recv: JsWord,
        sym: SymId,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if let Some(oid) = recv.as_obj_id() {
            if let Some(o) = self.objects.get(oid as usize) {
                if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                    let f = o.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED);
                    return self.call_word(f, recv, args, doc);
                }
                if let Some(cid) = o.class_id {
                    if let Some(pid) = self.lookup_class_method(cid, sym) {
                        return self.exec_frame(pid, recv, args, &[], doc);
                    }
                }
            }
        }
        if recv.as_host() == Some(HostBuiltin::Window) {
            let name = self.syms.resolve(sym).to_string();
            if is_forbidden_prop(&name) { return Err(JsTrap::PrototypePollutionBlocked); }
            if is_forbidden_global(&name) { return Err(JsTrap::DynamicCodeForbidden); }
            if name == "addEventListener" {
                let ev = args.first().map(|&w| self.format_word(w)).unwrap_or_default().to_ascii_lowercase();
                if let Some(&h) = args.get(1) {
                    let root = doc.as_deref().map_or(0, |d| d.root);
                    self.listeners.push(RegEventBinding { node_id: root, event: ev, handler: h });
                }
                return Ok(JsWord::TRUE);
            }
            if let Some(&f) = self.globals.get(&sym) {
                return self.call_word(f, recv, args, doc);
            }
            return Err(JsTrap::TypeError(format!("unknown window.{name}")));
        }
        let name = self.syms.resolve(sym).to_string();
        call_method_builtin(self, recv, &name, args, doc)
    }

    pub(crate) fn new_call(
        &mut self,
        ctor: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if let Some(cid) = ctor.as_class_id() {
            let inst = self.alloc_obj(Some(cid))?;
            if let Some(pid) = self.lookup_class_ctor(cid) {
                let _ = self.exec_frame(pid, inst, args, &[], doc)?;
            }
            return Ok(inst);
        }
        if let Some(host) = ctor.as_host() {
            return new_builtin_ctor(self, host, args, doc);
        }
        Err(JsTrap::TypeError("not a constructor".to_string()))
    }

    pub(crate) fn drain_microtasks(&mut self, mut doc: Option<&mut Document>) -> Result<(), JsTrap> {
        let mut guard: usize = 0;
        loop {
            while let Some(task) = self.microtasks.pop_front() {
                guard = guard.saturating_add(1);
                self.fuel_used = self.fuel_used.saturating_add(1);
                if guard > 4_096 || self.fuel_used >= self.policy.max_fuel {
                    return Err(JsTrap::FuelExhausted);
                }
                if let Some(cb) = task.cb {
                    self.last_exc = JsWord::UNDEFINED;
                    match self.call_word(cb, JsWord::UNDEFINED, &[task.arg], doc.as_deref_mut()) {
                        Ok(out) => {
                            if let Some(tp) = task.target_prom {
                                self.settle_promise(tp, false, out)?;
                            }
                        }
                        Err(trap) => {
                            if is_catchable(&trap) {
                                if let Some(tp) = task.target_prom {
                                    let err_w = if self.last_exc != JsWord::UNDEFINED {
                                        self.last_exc
                                    } else {
                                        self.alloc_str(format!("{trap:?}"))
                                    };
                                    self.settle_promise(tp, true, err_w)?;
                                    continue;
                                }
                            }
                            return Err(trap);
                        }
                    }
                } else if let Some(tp) = task.target_prom {
                    self.settle_promise(tp, task.is_reject, task.arg)?;
                }
            }
            if self.timers.is_empty() {
                break;
            }
            let best_idx = self
                .timers
                .iter()
                .enumerate()
                .min_by_key(|(_, t)| (t.delay_ms, t.seq))
                .map(|(i, _)| i)
                .unwrap_or(0);
            let timer = self.timers.remove(best_idx);
            guard = guard.saturating_add(1);
            self.fuel_used = self.fuel_used.saturating_add(1);
            if guard > 4_096 || self.fuel_used >= self.policy.max_fuel {
                return Err(JsTrap::FuelExhausted);
            }
            let _ = self.call_word(timer.cb, JsWord::UNDEFINED, &[], doc.as_deref_mut())?;
        }
        Ok(())
    }
}
