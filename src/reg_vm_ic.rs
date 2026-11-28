//! Heap allocation, Hidden-Class Inline Cache property access, and closure capture.

use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, ShapeObj, SymId};
use crate::reg_vm::{Microtask, NativeFn, PromHandler, RegClosure, RegPromise, RegVm};
use crate::zero_js_ast::{is_forbidden_global, is_forbidden_prop, JsTrap};

impl RegVm {
    pub(crate) fn check_heap(&self) -> Result<(), JsTrap> {
        if self.heap_len() >= self.policy.max_heap_objects {
            return Err(JsTrap::HeapLimitExceeded);
        }
        Ok(())
    }

    pub(crate) fn alloc_str(&mut self, s: String) -> JsWord {
        let id = self.strings.len() as u32;
        self.strings.push(s);
        JsWord::from_str_id(id)
    }

    pub(crate) fn alloc_obj(&mut self, class_id: Option<u32>) -> Result<JsWord, JsTrap> {
        self.check_heap()?;
        let id = self.objects.len() as u32;
        self.objects.push(ShapeObj {
            shape: self.shapes.empty_shape(),
            slots: Vec::new(),
            frozen: false,
            class_id,
        });
        Ok(JsWord::from_obj_id(id))
    }

    pub(crate) fn alloc_arr(&mut self, items: Vec<JsWord>) -> Result<JsWord, JsTrap> {
        self.check_heap()?;
        let id = self.arrays.len() as u32;
        self.arrays.push(items);
        Ok(JsWord::from_arr_id(id))
    }

    pub(crate) fn alloc_native(&mut self, nf: NativeFn) -> Result<JsWord, JsTrap> {
        self.check_heap()?;
        let id = self.native_fns.len() as u32;
        self.native_fns.push(nf);
        Ok(JsWord::from_nat_id(id))
    }

    pub(crate) fn make_pending_promise(&mut self) -> Result<u32, JsTrap> {
        self.check_heap()?;
        let id = self.promises.len() as u32;
        self.promises.push(RegPromise {
            settled: false,
            rejected: false,
            value: JsWord::UNDEFINED,
            handlers: Vec::new(),
        });
        Ok(id)
    }

    pub(crate) fn make_resolved_promise(&mut self, val: JsWord) -> Result<JsWord, JsTrap> {
        self.check_heap()?;
        let id = self.promises.len() as u32;
        self.promises.push(RegPromise {
            settled: true,
            rejected: false,
            value: val,
            handlers: Vec::new(),
        });
        Ok(JsWord::from_prom_id(id))
    }

    pub(crate) fn make_rejected_promise(&mut self, val: JsWord) -> Result<JsWord, JsTrap> {
        self.check_heap()?;
        let id = self.promises.len() as u32;
        self.promises.push(RegPromise {
            settled: true,
            rejected: true,
            value: val,
            handlers: Vec::new(),
        });
        Ok(JsWord::from_prom_id(id))
    }

    pub(crate) fn settle_promise(&mut self, pid: u32, rejected: bool, val: JsWord) -> Result<(), JsTrap> {
        self.settle_promise_depth(pid, rejected, val, 0)
    }

    fn settle_promise_depth(
        &mut self,
        pid: u32,
        rejected: bool,
        val: JsWord,
        depth: usize,
    ) -> Result<(), JsTrap> {
        if depth > 16 {
            return Err(JsTrap::CallDepthExceeded);
        }
        if self.promises.get(pid as usize).is_none_or(|p| p.settled) {
            return Ok(());
        }
        if !rejected {
            if let Some(inner_pid) = val.as_prom_id() {
                if inner_pid != pid {
                    let inner_state = self
                        .promises
                        .get(inner_pid as usize)
                        .map(|p| (p.settled, p.rejected, p.value));
                    if let Some((settled, inner_rej, inner_val)) = inner_state {
                        if settled {
                            return self.settle_promise_depth(
                                pid,
                                inner_rej,
                                inner_val,
                                depth.saturating_add(1),
                            );
                        }
                        if let Some(ip) = self.promises.get_mut(inner_pid as usize) {
                            ip.handlers.push(PromHandler {
                                on_fulfilled: None,
                                on_rejected: None,
                                target_prom: pid,
                            });
                        }
                        return Ok(());
                    }
                }
            }
        }
        let handlers = if let Some(p) = self.promises.get_mut(pid as usize) {
            p.settled = true;
            p.rejected = rejected;
            p.value = val;
            std::mem::take(&mut p.handlers)
        } else {
            Vec::new()
        };
        for h in handlers {
            let cb = if rejected { h.on_rejected } else { h.on_fulfilled };
            self.microtasks.push_back(Microtask {
                cb,
                arg: val,
                is_reject: rejected,
                target_prom: Some(h.target_prom),
            });
        }
        Ok(())
    }

    pub(crate) fn alloc_closure(
        &mut self,
        proto_id: u32,
        regs: &[JsWord; 256],
        parent_up: &[u32],
        open_upvals: &mut Vec<(u8, u32)>,
    ) -> Result<JsWord, JsTrap> {
        self.check_heap()?;
        let descs = self.protos.get(proto_id as usize)
            .map(|p| p.code.upvals.clone())
            .unwrap_or_default();
        let mut ups = Vec::with_capacity(descs.len());
        for d in descs {
            if d.is_local {
                let uid = if let Some(&(_, existing)) = open_upvals.iter().find(|&&(r, _)| r == d.index) {
                    if let Some(slot) = self.upvals.get_mut(existing as usize) {
                        *slot = regs.get(usize::from(d.index)).copied().unwrap_or(JsWord::UNDEFINED);
                    }
                    existing
                } else {
                    let uid = self.upvals.len() as u32;
                    self.upvals.push(regs.get(usize::from(d.index)).copied().unwrap_or(JsWord::UNDEFINED));
                    open_upvals.push((d.index, uid));
                    uid
                };
                ups.push(uid);
            } else {
                ups.push(parent_up.get(usize::from(d.index)).copied().unwrap_or(0));
            }
        }
        let id = self.closures.len() as u32;
        self.closures.push(RegClosure { proto_id, upvals: ups });
        Ok(JsWord::from_func_id(id))
    }

    pub(crate) fn flush_open_upvals(&mut self, regs: &[JsWord; 256], open_upvals: &[(u8, u32)]) {
        for &(r, uid) in open_upvals {
            if let Some(slot) = self.upvals.get_mut(uid as usize) {
                *slot = regs.get(usize::from(r)).copied().unwrap_or(JsWord::UNDEFINED);
            }
        }
    }

    pub(crate) fn reload_open_upvals(&self, regs: &mut [JsWord; 256], open_upvals: &[(u8, u32)]) {
        for &(r, uid) in open_upvals {
            if let Some(slot) = regs.get_mut(usize::from(r)) {
                *slot = self.upvals.get(uid as usize).copied().unwrap_or(JsWord::UNDEFINED);
            }
        }
    }

    pub(crate) fn get_prop_ic(
        &mut self,
        obj: JsWord,
        proto_id: u32,
        site_idx: usize,
        optional: bool,
        doc: Option<&Document>,
    ) -> Result<JsWord, JsTrap> {
        if optional && obj.is_nullish() { return Ok(JsWord::UNDEFINED); }
        let (sym, ic_shape, ic_slot) = self.protos.get(proto_id as usize)
            .and_then(|p| p.prop_sites.get(site_idx))
            .map(|s| (s.sym, s.ic.shape, s.ic.slot))
            .ok_or_else(|| JsTrap::RuntimeError("bad prop site".to_string()))?;
        if let Some(oid) = obj.as_obj_id() {
            if let Some(o) = self.objects.get(oid as usize) {
                if o.shape.0 == ic_shape && ic_shape != 0 {
                    if let Some(&v) = o.slots.get(usize::from(ic_slot)) {
                        if let Some(s) = self.protos.get_mut(proto_id as usize).and_then(|p| p.prop_sites.get_mut(site_idx)) {
                            s.ic.hits = s.ic.hits.saturating_add(1);
                        }
                        return Ok(v);
                    }
                }
                let shape = o.shape;
                if let Some(slot) = self.shapes.lookup(shape, sym) {
                    if let Some(s) = self.protos.get_mut(proto_id as usize).and_then(|p| p.prop_sites.get_mut(site_idx)) {
                        s.ic.shape = shape.0;
                        s.ic.slot = slot;
                        s.ic.misses = s.ic.misses.saturating_add(1);
                    }
                    return Ok(self.objects.get(oid as usize)
                        .and_then(|ob| ob.slots.get(usize::from(slot)))
                        .copied()
                        .unwrap_or(JsWord::UNDEFINED));
                }
            }
            return Ok(JsWord::UNDEFINED);
        }
        self.get_prop_non_obj(obj, sym, doc)
    }

    pub(crate) fn set_window_prop(&mut self, sym: SymId, val: JsWord) -> Result<(), JsTrap> {
        let name = self.syms.resolve(sym).to_string();
        if is_forbidden_prop(&name) { return Err(JsTrap::PrototypePollutionBlocked); }
        if is_forbidden_global(&name) { return Err(JsTrap::DynamicCodeForbidden); }
        if self.const_globals.contains(&sym) {
            return Err(JsTrap::TypeError(format!("cannot reassign const {name}")));
        }
        self.globals.insert(sym, val);
        Ok(())
    }

    pub(crate) fn set_elem_prop(
        &self,
        eid: usize,
        prop: &str,
        val: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        if is_forbidden_prop(prop) { return Err(JsTrap::PrototypePollutionBlocked); }
        let Some(d) = doc else { return Ok(()); };
        let s = self.format_word(val);
        match prop {
            "textContent" => { let _ = d.set_text_content(eid, &s); Ok(()) }
            "value" => { let _ = d.set_value(eid, &s); Ok(()) }
            "id" => { let _ = d.set_attr(eid, "id", &s); Ok(()) }
            "className" => { let _ = d.set_attr(eid, "class", &s); Ok(()) }
            "src" => { let _ = d.set_attr(eid, "src", &s); Ok(()) }
            _ => Err(JsTrap::TypeError(format!("unsupported element property: {prop}"))),
        }
    }

    pub(crate) fn set_prop_ic(
        &mut self,
        obj: JsWord,
        val: JsWord,
        proto_id: u32,
        site_idx: usize,
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        let (sym, ic_shape, ic_slot) = self.protos.get(proto_id as usize)
            .and_then(|p| p.prop_sites.get(site_idx))
            .map(|s| (s.sym, s.ic.shape, s.ic.slot))
            .ok_or_else(|| JsTrap::RuntimeError("bad prop site".to_string()))?;
        if obj.as_host() == Some(HostBuiltin::Window) {
            return self.set_window_prop(sym, val);
        }
        if let Some(eid) = obj.as_elem_id() {
            let prop = self.syms.resolve(sym).to_string();
            return self.set_elem_prop(eid as usize, &prop, val, doc);
        }
        let Some(oid) = obj.as_obj_id() else {
            return Err(JsTrap::TypeError("cannot set property on non-object".to_string()));
        };
        if let Some(o) = self.objects.get_mut(oid as usize) {
            if o.frozen { return Ok(()); }
            if o.shape.0 == ic_shape && ic_shape != 0 {
                if let Some(slot) = o.slots.get_mut(usize::from(ic_slot)) {
                    *slot = val;
                    if let Some(s) = self.protos.get_mut(proto_id as usize).and_then(|p| p.prop_sites.get_mut(site_idx)) {
                        s.ic.hits = s.ic.hits.saturating_add(1);
                    }
                    return Ok(());
                }
            }
        }
        let shape = self.objects.get(oid as usize).map_or(self.shapes.empty_shape(), |o| o.shape);
        let (next_shape, slot_idx) = self.shapes.transition(shape, sym, &self.syms)?;
        if let Some(o) = self.objects.get_mut(oid as usize) {
            o.shape = next_shape;
            let idx = usize::from(slot_idx);
            if idx == o.slots.len() { o.slots.push(val); }
            else if let Some(s) = o.slots.get_mut(idx) { *s = val; }
        }
        if let Some(s) = self.protos.get_mut(proto_id as usize).and_then(|p| p.prop_sites.get_mut(site_idx)) {
            s.ic.shape = next_shape.0;
            s.ic.slot = slot_idx;
            s.ic.misses = s.ic.misses.saturating_add(1);
        }
        Ok(())
    }

    pub(crate) fn set_obj_prop_name(&mut self, obj: JsWord, name: &str, val: JsWord) -> Result<(), JsTrap> {
        if is_forbidden_prop(name) { return Err(JsTrap::PrototypePollutionBlocked); }
        if obj.as_host() == Some(HostBuiltin::Window) {
            let sym = self.syms.intern(name);
            return self.set_window_prop(sym, val);
        }
        let Some(oid) = obj.as_obj_id() else { return Ok(()); };
        if self.objects.get(oid as usize).is_some_and(|o| o.frozen) {
            return Ok(());
        }
        let sym = self.syms.intern(name);
        let shape = self.objects.get(oid as usize).map_or(self.shapes.empty_shape(), |o| o.shape);
        let (next, slot) = self.shapes.transition(shape, sym, &self.syms)?;
        if let Some(o) = self.objects.get_mut(oid as usize) {
            o.shape = next;
            let idx = usize::from(slot);
            if idx == o.slots.len() { o.slots.push(val); }
            else if let Some(s) = o.slots.get_mut(idx) { *s = val; }
        }
        Ok(())
    }
}
