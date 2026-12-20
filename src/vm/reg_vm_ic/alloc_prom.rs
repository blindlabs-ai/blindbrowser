use crate::nanbox::{AllocSiteFeedback, JsWord, ProtoTier, ShapeId, ShapeObj};
use crate::reg_vm::{Microtask, NativeFn, PromHandler, RegClosure, RegPromise, RegVm};
use crate::zero_js_ast::JsTrap;
use super::super::reg_gc::{M_ARR, M_CLS, M_MAP, M_NAT, M_OBJ, M_PROM, M_SET, M_U8A};

impl RegVm {
    pub(crate) fn check_heap(&mut self) -> Result<(), JsTrap> {
        let max_heap = self.policy.max_heap_objects;
        if self.heap_len() >= max_heap {
            if max_heap > 0 {
                let _ = self.collect_garbage();
                if self.heap_len() < max_heap {
                    return Ok(());
                }
            }
            return Err(JsTrap::HeapLimitExceeded);
        }
        Ok(())
    }

    pub(crate) fn alloc_str(&mut self, s: String) -> JsWord {
        if let Some(id) = self.gc.pop_free_str() {
            let idx = id as usize;
            if let Some(slot) = self.strings.get_mut(idx) {
                *slot = s;
                if let Some(meta) = self.str_meta_cache.get_mut(idx) {
                    *meta = (u32::MAX, 0);
                }
                return JsWord::from_str_id(id);
            }
        }
        let id = self.strings.len() as u32;
        self.strings.push(s);
        JsWord::from_str_id(id)
    }

    pub(crate) fn alloc_obj(&mut self, class_id: Option<u32>) -> Result<JsWord, JsTrap> {
        self.alloc_obj_with_proto_at_site(class_id, None, false, false, 0)
    }

    pub(crate) fn alloc_obj_at_site(&mut self, class_id: Option<u32>, alloc_site: u32) -> Result<JsWord, JsTrap> {
        self.alloc_obj_with_proto_at_site(class_id, None, false, false, alloc_site)
    }

    pub(crate) fn alloc_obj_with_proto(
        &mut self,
        class_id: Option<u32>,
        proto: Option<u32>,
        sealed_proto: bool,
        is_user_proto: bool,
    ) -> Result<JsWord, JsTrap> {
        self.alloc_obj_with_proto_at_site(class_id, proto, sealed_proto, is_user_proto, 0)
    }

    pub(crate) fn alloc_obj_with_proto_at_site(
        &mut self,
        class_id: Option<u32>,
        proto: Option<u32>,
        sealed_proto: bool,
        is_user_proto: bool,
        alloc_site: u32,
    ) -> Result<JsWord, JsTrap> {
        self.check_heap()?;
        let pre_cap = if alloc_site != 0 {
            self.alloc_feedback
                .get(alloc_site as usize)
                .map_or(0, |fb| usize::from(fb.pre_cap))
        } else {
            0
        };
        let tier = if sealed_proto { ProtoTier::PrimordialCore } else { ProtoTier::UserCtor };
        let obj = ShapeObj {
            shape: self.shapes.empty_shape(),
            slots: if pre_cap > 0 { Vec::with_capacity(pre_cap) } else { Vec::new() },
            frozen: false,
            sealed: false,
            non_extensible: false,
            class_id,
            proto,
            sealed_proto,
            proto_tier: tier,
            is_user_proto,
            ic_flags: 0,
            alloc_site,
        };
        self.alloc_slot(M_OBJ, |s| &mut s.objects, obj).map(JsWord::from_obj_id)
    }

    pub(crate) fn get_or_create_alloc_site(&mut self, proto_id: u32, pc: usize) -> u32 {
        if let Some(&site) = self.alloc_site_index.get(&(proto_id, pc)) {
            return site;
        }
        if self.alloc_feedback.len() >= 65_536 {
            return 0;
        }
        let site = self.alloc_feedback.len() as u32;
        self.alloc_feedback.push(AllocSiteFeedback::default());
        self.alloc_site_index.insert((proto_id, pc), site);
        site
    }

    pub(crate) fn record_alloc_site_shape(&mut self, alloc_site: u32, next_shape: ShapeId) {
        if alloc_site == 0 {
            return;
        }
        let prop_len = self.shapes.shape_len(next_shape);
        if let Some(fb) = self.alloc_feedback.get_mut(alloc_site as usize) {
            fb.count = fb.count.saturating_add(1);
            if prop_len >= fb.pre_cap {
                fb.pre_cap = prop_len.min(256);
                fb.terminal_shape = next_shape.0;
            }
        }
    }

    #[inline]
    pub(crate) fn record_prop_ic_hit(&mut self, proto_id: u32, site_idx: usize) {
        if let Some(s) = self.protos.get_mut(proto_id as usize).and_then(|p| p.prop_sites.get_mut(site_idx)) {
            s.ic.record_hit();
        }
        if self.probe_enabled {
            self.probe.ic_hits = self.probe.ic_hits.saturating_add(1);
        }
    }

    #[inline]
    pub(crate) fn record_prop_ic_insert(&mut self, proto_id: u32, site_idx: usize, shape_id: u32, slot: u16) {
        if let Some(s) = self.protos.get_mut(proto_id as usize).and_then(|p| p.prop_sites.get_mut(site_idx)) {
            s.ic.insert(shape_id, slot);
        }
        if self.probe_enabled {
            self.probe.ic_misses = self.probe.ic_misses.saturating_add(1);
        }
    }

    fn alloc_slot<T>(
        &mut self,
        gc_kind: usize,
        get_vec: impl FnOnce(&mut Self) -> &mut Vec<T>,
        item: T,
    ) -> Result<u32, JsTrap> {
        self.check_heap()?;
        let free_id = self.gc.pop_free(gc_kind);
        let vec = get_vec(self);
        if let Some(id) = free_id {
            if let Some(slot) = vec.get_mut(id as usize) {
                *slot = item;
                return Ok(id);
            }
        }
        let id = vec.len() as u32;
        vec.push(item);
        Ok(id)
    }

    pub(crate) fn alloc_arr(&mut self, items: Vec<JsWord>) -> Result<JsWord, JsTrap> {
        let id = self.alloc_slot(M_ARR, |s| &mut s.arrays, items)?;
        self.array_holes.remove(&id);
        Ok(JsWord::from_arr_id(id))
    }

    pub(crate) fn alloc_native(&mut self, nf: NativeFn) -> Result<JsWord, JsTrap> {
        self.alloc_slot(M_NAT, |s| &mut s.native_fns, nf).map(JsWord::from_nat_id)
    }

    fn alloc_promise(&mut self, settled: bool, rejected: bool, value: JsWord) -> Result<u32, JsTrap> {
        let item = RegPromise { settled, rejected, value, handlers: Vec::new() };
        self.alloc_slot(M_PROM, |s| &mut s.promises, item)
    }

    pub(crate) fn alloc_map(&mut self) -> Result<u32, JsTrap> {
        self.alloc_slot(M_MAP, |s| &mut s.maps, Vec::new())
    }

    pub(crate) fn alloc_set(&mut self) -> Result<u32, JsTrap> {
        self.alloc_slot(M_SET, |s| &mut s.sets, Vec::new())
    }

    pub(crate) fn alloc_u8a(&mut self, bytes: Vec<u8>) -> Result<JsWord, JsTrap> {
        self.alloc_slot(M_U8A, |s| &mut s.u8arrays, bytes).map(JsWord::from_u8a_id)
    }

    #[inline]
    pub(crate) fn pin_word(&mut self, w: JsWord) {
        self.pinned_words.push(w);
    }

    #[inline]
    pub(crate) fn unpin_word(&mut self, w: JsWord) {
        if let Some(pos) = self.pinned_words.iter().rposition(|&p| p == w) {
            self.pinned_words.swap_remove(pos);
        }
    }

    #[inline]
    pub(crate) fn pin_prom(&mut self, pid: u32) {
        self.pin_word(JsWord::from_prom_id(pid));
    }

    #[inline]
    pub(crate) fn unpin_prom(&mut self, pid: u32) {
        self.unpin_word(JsWord::from_prom_id(pid));
    }

    #[inline]
    pub(crate) fn is_gc_word(w: JsWord) -> bool {
        !w.is_nullish() && !w.is_number() && w != JsWord::TRUE && w != JsWord::FALSE
    }

    #[inline]
    pub(crate) fn pin_gc_word(&mut self, w: JsWord) {
        if Self::is_gc_word(w) {
            self.pinned_words.push(w);
        }
    }

    pub(crate) fn pin_slice(&mut self, words: &[JsWord]) {
        for &w in words {
            self.pin_gc_word(w);
        }
    }

    #[inline]
    pub(crate) fn pin_slot(&mut self, w: JsWord) -> usize {
        let slot = self.pinned_words.len();
        self.pinned_words.push(w);
        slot
    }

    #[inline]
    pub(crate) fn set_pinned_slot(&mut self, slot: usize, w: JsWord) {
        if let Some(p) = self.pinned_words.get_mut(slot) {
            *p = w;
        } else {
            self.pinned_words.push(w);
        }
    }

    #[inline(never)]
    fn pinned_scope_leave(&mut self, mark: usize) {
        self.pinned_words.truncate(mark);
    }

    #[inline(always)]
    pub(crate) fn with_pinned_scope<T, F: FnOnce(&mut Self) -> T>(&mut self, f: F) -> T {
        let mark = self.pinned_words.len();
        let r = f(self);
        self.pinned_scope_leave(mark);
        r
    }

    pub(crate) fn make_pending_promise(&mut self) -> Result<u32, JsTrap> {
        self.alloc_promise(false, false, JsWord::UNDEFINED)
    }

    pub(crate) fn make_resolved_promise(&mut self, val: JsWord) -> Result<JsWord, JsTrap> {
        if val.as_prom_id().is_some()
            || (val.as_obj_id().is_some() && self.syms.get("then").is_some())
        {
            let pid = self.make_pending_promise()?;
            self.pin_prom(pid);
            let res = self.settle_promise(pid, false, val);
            self.unpin_prom(pid);
            res?;
            return Ok(JsWord::from_prom_id(pid));
        }
        Ok(JsWord::from_prom_id(self.alloc_promise(true, false, val)?))
    }

    pub(crate) fn make_rejected_promise(&mut self, val: JsWord) -> Result<JsWord, JsTrap> {
        Ok(JsWord::from_prom_id(self.alloc_promise(true, true, val)?))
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
            } else if val.as_obj_id().is_some() && self.syms.get("then").is_some() {
                self.pin_prom(pid);
                self.pin_word(val);
                let then_res = self.get_prop_by_name_val(val, "then", None);
                match then_res {
                    Ok(then_fn) if self.is_callable_word(then_fn) => {
                        self.pin_word(then_fn);
                        let job_res = self.alloc_native(NativeFn::PromResolveThenable {
                            pid,
                            thenable: val,
                            then_fn,
                        });
                        self.unpin_word(then_fn);
                        self.unpin_word(val);
                        self.unpin_prom(pid);
                        let job = job_res?;
                        self.microtasks.push_back(Microtask {
                            cb: Some(job),
                            arg: JsWord::UNDEFINED,
                            is_reject: false,
                            target_prom: None,
                        });
                        return Ok(());
                    }
                    Ok(_) => {
                        self.unpin_word(val);
                        self.unpin_prom(pid);
                    }
                    Err(trap) if crate::reg_vm::is_catchable(&trap) => {
                        self.unpin_word(val);
                        self.unpin_prom(pid);
                        let err_val = self.trap_err_word(&trap);
                        self.last_exc = JsWord::UNDEFINED;
                        return self.settle_promise_depth(
                            pid,
                            true,
                            err_val,
                            depth.saturating_add(1),
                        );
                    }
                    Err(trap) => {
                        self.unpin_word(val);
                        self.unpin_prom(pid);
                        return Err(trap);
                    }
                }
                if self.promises.get(pid as usize).is_none_or(|p| p.settled) {
                    return Ok(());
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

    pub(super) fn capture_proto_upvals_stack(
        &mut self,
        proto_id: u32,
        reg_base: usize,
        upval_base: usize,
        upval_len: usize,
        open_base: usize,
    ) -> Vec<u32> {
        let descs = self.protos.get(proto_id as usize)
            .map(|p| p.code.upvals.clone())
            .unwrap_or_default();
        let mut ups = Vec::with_capacity(descs.len());
        for d in descs {
            if d.is_local {
                let reg_val = self.value_stack
                    .get(reg_base.saturating_add(usize::from(d.index)))
                    .copied()
                    .unwrap_or(JsWord::UNDEFINED);
                let existing = self.frame_open_upvals
                    .get(open_base..)
                    .unwrap_or(&[])
                    .iter()
                    .find(|&&(r, _)| r == d.index)
                    .map(|&(_, uid)| uid);
                let uid = if let Some(uid) = existing {
                    if let Some(slot) = self.upvals.get_mut(uid as usize) {
                        *slot = reg_val;
                    }
                    uid
                } else {
                    let uid = self.upvals.len() as u32;
                    self.upvals.push(reg_val);
                    self.frame_open_upvals.push((d.index, uid));
                    uid
                };
                ups.push(uid);
            } else if let Some(&uid) = self.upval_root_stack
                .get(upval_base..upval_base.saturating_add(upval_len))
                .and_then(|s| s.get(usize::from(d.index)))
            {
                ups.push(uid);
            } else {
                let uid = self.upvals.len() as u32;
                self.upvals.push(JsWord::UNDEFINED);
                ups.push(uid);
            }
        }
        ups
    }

    pub(super) fn alloc_closure_with_upvals(
        &mut self,
        proto_id: u32,
        upvals: Vec<u32>,
    ) -> Result<JsWord, JsTrap> {
        let item = RegClosure { proto_id, upvals, props_obj: None };
        self.alloc_slot(M_CLS, |s| &mut s.closures, item).map(JsWord::from_func_id)
    }

    pub(crate) fn alloc_closure_stack(
        &mut self,
        proto_id: u32,
        reg_base: usize,
        upval_base: usize,
        upval_len: usize,
        open_base: usize,
    ) -> Result<JsWord, JsTrap> {
        let ups = self.capture_proto_upvals_stack(proto_id, reg_base, upval_base, upval_len, open_base);
        self.alloc_closure_with_upvals(proto_id, ups)
    }
}
