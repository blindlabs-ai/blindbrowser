//! Register VM function/method/constructor invocation and deterministic microtask draining.

use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_intrinsics::{call_method_builtin, new_builtin_ctor};
use crate::reg_vm::{Microtask, RegVm};
use crate::zero_js_ast::JsTrap;

impl RegVm {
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
        if let Some(HostBuiltin::BlindFetch) = callee.as_host() {
            return crate::reg_intrinsics_std::eval_reg_fetch(self, args);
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
                    if let Some(pid) = self.classes.get(cid as usize).and_then(|c| {
                        c.methods.iter().find(|(s, _)| *s == sym).map(|(_, p)| *p)
                    }) {
                        return self.exec_frame(pid, recv, args, &[], doc);
                    }
                }
            }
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
            if let Some(pid) = self.classes.get(cid as usize).and_then(|c| c.ctor_proto) {
                let _ = self.exec_frame(pid, inst, args, &[], doc)?;
            }
            return Ok(inst);
        }
        if let Some(host) = ctor.as_host() {
            return new_builtin_ctor(self, host, args);
        }
        Err(JsTrap::TypeError("not a constructor".to_string()))
    }

    pub(crate) fn drain_microtasks(&mut self, mut doc: Option<&mut Document>) -> Result<(), JsTrap> {
        let mut guard: usize = 0;
        while let Some(Microtask { cb_func, arg, target_prom }) = self.microtasks.pop_front() {
            guard = guard.saturating_add(1);
            if guard > 1_024 {
                return Err(JsTrap::FuelExhausted);
            }
            let out = self.call_word(
                JsWord::from_func_id(cb_func),
                JsWord::UNDEFINED,
                &[arg],
                doc.as_deref_mut(),
            )?;
            let next_handlers = if let Some(p) = self.promises.get_mut(target_prom as usize) {
                p.settled = true;
                p.value = out;
                std::mem::take(&mut p.handlers)
            } else {
                Vec::new()
            };
            for (cb, np) in next_handlers {
                self.microtasks.push_back(Microtask { cb_func: cb, arg: out, target_prom: np });
            }
        }
        Ok(())
    }
}
