//! Heap allocation, Hidden-Class Inline Cache property access, and closure capture.

use crate::constants::vm_sentinels::{
    CLS_ELEMENT, CLS_WEBSOCKET, MAX_PROXY_DEPTH, PREFIX_GET, PREFIX_SET, PROM_ID_TAG_LIMIT,
    REGEX_MAX_DEPTH, REGEX_MAX_OPS, REGEX_MAX_STEPS, REGEX_MAX_UNROLL, SENTINEL_CHAR,
    SENTINEL_PROTO, SLOT_HIGH_BIT, SLOT_LEN_MASK, SLOT_TAG_ARR, SLOT_TAG_MAP, SLOT_TAG_MASK,
    SLOT_TAG_SET, SLOT_TAG_U8A, U31_MAX,
};
use crate::constants::webapi::FN_METHODS;
use crate::html_dom::Document;
use crate::nanbox::{AllocSiteFeedback, HostBuiltin, JsWord, ProtoTier, ShapeId, ShapeObj, SymId};
use crate::reg_bytecode::ClassSpec;
use crate::reg_vm::{BuiltInProtoKind, Microtask, NativeFn, PromHandler, RegClosure, RegPromise, RegVm};
use crate::zero_js_ast::{is_forbidden_global, JsTrap};
use super::reg_gc::{M_ARR, M_CLS, M_MAP, M_NAT, M_OBJ, M_PROM, M_SET, M_U8A};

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
        self.alloc_slot(M_ARR, |s| &mut s.arrays, items).map(JsWord::from_arr_id)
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

    pub(crate) fn make_pending_promise(&mut self) -> Result<u32, JsTrap> {
        self.alloc_promise(false, false, JsWord::UNDEFINED)
    }

    pub(crate) fn make_resolved_promise(&mut self, val: JsWord) -> Result<JsWord, JsTrap> {
        if val.as_prom_id().is_some() {
            let pid = self.make_pending_promise()?;
            self.settle_promise(pid, false, val)?;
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

    fn capture_proto_upvals_stack(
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

    fn alloc_closure_with_upvals(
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

    fn clone_class_proto(&mut self, pid: u32, new_cid: u32) -> Result<u32, JsTrap> {
        let mut proto = self
            .protos
            .get(pid as usize)
            .cloned()
            .ok_or_else(|| JsTrap::RuntimeError("bad class proto".to_string()))?;
        for site in &mut proto.prop_sites {
            site.ic = crate::nanbox::PropIc::default();
        }
        let new_pid = self.protos.len() as u32;
        self.protos.push(proto);
        self.proto_owner_class.insert(new_pid, new_cid);
        if !self.module_proto_ranges.is_empty() {
            if let Some(spec_id) = self.module_spec_id_for_proto(pid) {
                self.cloned_proto_specs.insert(new_pid, spec_id);
            }
        }
        Ok(new_pid)
    }

    pub(crate) fn instantiate_runtime_class(&mut self, tmpl_cid: u32) -> Result<u32, JsTrap> {
        if self.instantiated_classes.insert(tmpl_cid) {
            return Ok(tmpl_cid);
        }
        self.check_heap()?;
        if self.classes.len().saturating_sub(self.builtin_class_count) >= self.policy.max_heap_objects {
            return Err(JsTrap::HeapLimitExceeded);
        }
        let spec = self
            .classes
            .get(tmpl_cid as usize)
            .cloned()
            .ok_or_else(|| JsTrap::RuntimeError("bad class template".to_string()))?;
        let new_cid = self.classes.len() as u32;
        let ctor_proto = match spec.ctor_proto {
            Some(pid) => Some(self.clone_class_proto(pid, new_cid)?),
            None => None,
        };
        let static_fields_init = match spec.static_fields_init {
            Some(pid) => Some(self.clone_class_proto(pid, new_cid)?),
            None => None,
        };
        let mut methods = Vec::with_capacity(spec.methods.len());
        for (sym, pid) in spec.methods {
            methods.push((sym, self.clone_class_proto(pid, new_cid)?));
        }
        let mut static_methods = Vec::with_capacity(spec.static_methods.len());
        for (sym, pid) in spec.static_methods {
            static_methods.push((sym, self.clone_class_proto(pid, new_cid)?));
        }
        self.classes.push(ClassSpec {
            name: spec.name,
            parent_name: spec.parent_name,
            ctor_proto,
            methods,
            static_methods,
            static_fields_init,
        });
        Ok(new_cid)
    }

    pub(crate) fn capture_class_upvals_stack(
        &mut self,
        cid: u32,
        reg_base: usize,
        upval_base: usize,
        upval_len: usize,
        open_base: usize,
    ) {
        let Some(cls) = self.classes.get(cid as usize) else { return; };
        let extra = cls.static_methods.len().saturating_add(2);
        let mut pids = Vec::with_capacity(cls.methods.len().saturating_add(extra));
        if let Some(ctor_pid) = cls.ctor_proto {
            pids.push(ctor_pid);
        }
        if let Some(init_pid) = cls.static_fields_init {
            pids.push(init_pid);
        }
        for &(_, m_pid) in &cls.methods {
            pids.push(m_pid);
        }
        for &(_, m_pid) in &cls.static_methods {
            pids.push(m_pid);
        }
        for pid in pids {
            if self.protos.get(pid as usize).is_some_and(|p| !p.code.upvals.is_empty()) {
                let ups = self.capture_proto_upvals_stack(pid, reg_base, upval_base, upval_len, open_base);
                self.class_proto_upvals.insert(pid, ups);
            }
        }
    }

    pub(crate) fn alloc_method_closure(&mut self, proto_id: u32) -> Result<JsWord, JsTrap> {
        let upvals = self.class_proto_upvals.get(&proto_id).cloned().unwrap_or_default();
        self.alloc_closure_with_upvals(proto_id, upvals)
    }

    fn fn_prop_key(w: JsWord) -> Option<u32> {
        if let Some(nid) = w.as_nat_id() { return Some(nid & SLOT_LEN_MASK); }
        if let Some(h) = w.as_host().filter(|&h| h != HostBuiltin::Window) { return Some(0x4000_0000 | (h as u32)); }
        if let Some(cid) = w.as_class_id() { return Some(SLOT_HIGH_BIT | (cid & SLOT_LEN_MASK)); }
        if let Some(aid) = w.as_arr_id() { return (aid < PROM_ID_TAG_LIMIT).then_some(SLOT_TAG_ARR | aid); }
        if let Some(pid) = w.as_prom_id() { return (pid < PROM_ID_TAG_LIMIT).then_some(SLOT_TAG_MASK | pid); }
        if let Some(sid) = w.as_set_id() { return (sid < PROM_ID_TAG_LIMIT).then_some(SLOT_TAG_SET | sid); }
        if let Some(mid) = w.as_map_id() { return (mid < PROM_ID_TAG_LIMIT).then_some(SLOT_TAG_MAP | mid); }
        w.as_u8a_id().and_then(|uid| (uid < PROM_ID_TAG_LIMIT).then_some(SLOT_TAG_U8A | uid))
    }

    pub(crate) fn get_callable_props_oid(&self, w: JsWord) -> Option<u32> {
        w.as_func_id()
            .and_then(|fid| self.closures.get(fid as usize)?.props_obj)
            .or_else(|| Self::fn_prop_key(w).and_then(|k| self.fn_props.get(&k).copied()))
    }

    fn container_proto_oid(&mut self, w: JsWord) -> Result<Option<u32>, JsTrap> {
        let ctor = if w.as_arr_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::Array))
        } else if w.as_map_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::MapCtor))
        } else if w.as_set_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::SetCtor))
        } else if w.as_u8a_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::Uint8ArrayCtor))
        } else if w.as_prom_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::Promise))
        } else if self.is_callable_word(w)
            && !w.as_class_id().is_some_and(|cid| self.resolve_parent_word(cid).is_some())
        {
            self.find_nat_ctor_word("Function", |f| matches!(f, NativeFn::FunctionCtor))
        } else {
            None
        };
        let Some(c) = ctor else { return Ok(None); };
        Ok(self.resolve_proto_prop_mut(c)?.and_then(|p| p.as_obj_id()))
    }

    pub(crate) fn backing_arr_prop(&self, oid: u32, name: &str) -> Option<JsWord> {
        let aid = self.fn_props_back.get(&oid).and_then(|w| w.as_arr_id())?;
        let arr = self.arrays.get(aid as usize)?;
        if name == "length" {
            return Some(JsWord::from_int(arr.len() as i32));
        }
        name.parse::<usize>().ok().and_then(|i| arr.get(i).copied())
    }

    pub(crate) fn get_obj_prop_on_chain(&self, oid: u32, name: &str) -> Option<JsWord> {
        let sym = self.syms.get(name);
        let mut cur = Some(oid);
        for _ in 0..32 {
            let id = cur?;
            if let Some(s) = sym {
                if let Some(v) = self.get_obj_slot_sym(id, s) {
                    return Some(v);
                }
            }
            if let Some(v) = self.backing_arr_prop(id, name) {
                return Some(v);
            }
            cur = self.objects.get(id as usize).and_then(|o| o.proto);
        }
        None
    }

    pub(crate) fn ensure_callable_props_oid(&mut self, w: JsWord) -> Result<Option<u32>, JsTrap> {
        if let Some(oid) = self.get_callable_props_oid(w) { return Ok(Some(oid)); }
        let fid = w.as_func_id().filter(|&f| (f as usize) < self.closures.len());
        let key = Self::fn_prop_key(w);
        if fid.is_none() && key.is_none() { return Ok(None); }
        let proto = self.container_proto_oid(w)?;
        let oid = self.alloc_obj_with_proto(None, proto, false, false)?.as_obj_id();
        if let Some(id) = oid {
            if let Some(f) = fid {
                if let Some(cl) = self.closures.get_mut(f as usize) { cl.props_obj = Some(id); }
            } else if let Some(k) = key {
                self.fn_props.insert(k, id);
                self.fn_props_back.insert(id, w);
            }
        }
        Ok(oid)
    }

    pub(crate) fn obj_has_own_sym(&self, oid: u32, prop: &str) -> bool {
        self.syms.get(prop).is_some_and(|sym| {
            self.objects
                .get(oid as usize)
                .is_some_and(|o| self.shapes.lookup(o.shape, sym).is_some())
        })
    }

    pub(crate) fn is_extensible_word(&self, target: JsWord) -> bool {
        if let Some(oid) = target.as_obj_id().or_else(|| self.get_callable_props_oid(target)) {
            return self
                .objects
                .get(oid as usize)
                .is_some_and(|o| !o.frozen && !o.sealed && !o.non_extensible && !o.sealed_proto);
        }
        target.as_arr_id().is_some()
            || target.as_func_id().is_some()
            || target.as_class_id().is_some()
            || target.as_map_id().is_some()
            || target.as_set_id().is_some()
            || target.as_u8a_id().is_some()
            || target.as_prom_id().is_some()
            || target.as_elem_id().is_some()
    }

    pub(crate) fn is_user_closure(&self, w: JsWord) -> Option<u32> {
        w.as_func_id().filter(|&f| (f as usize) >= self.builtin_closure_count)
    }

    pub(crate) fn is_user_class(&self, w: JsWord) -> Option<u32> {
        w.as_class_id().filter(|&c| {
            (c as usize) >= self.builtin_class_count
                && !self
                    .classes
                    .get(c as usize)
                    .is_some_and(|cs| self.syms.resolve(cs.name).starts_with(SENTINEL_CHAR))
        })
    }

    pub(crate) fn user_ctor_key(&self, w: JsWord) -> Option<u32> {
        if let Some(fid) = self.is_user_closure(w) {
            return Some(fid & U31_MAX);
        }
        self.is_user_class(w).map(|cid| SLOT_HIGH_BIT | (cid & U31_MAX))
    }

    pub(crate) fn sentinel_proto_chain_matches(&self, start_oid: u32, check_null: bool) -> bool {
        let Some(proto_sym) = self.syms.get(SENTINEL_PROTO) else { return false; };
        let mut cur = Some(start_oid);
        let mut found = false;
        let mut stopped = false;
        for _ in 0..64 {
            if let Some(id) = cur {
                if let Some(o) = self.objects.get(id as usize) {
                    if let Some(pw) = self
                        .shapes
                        .lookup(o.shape, proto_sym)
                        .and_then(|sl| o.slots.get(usize::from(sl)).copied())
                    {
                        if check_null {
                            found |= pw == JsWord::NULL;
                        } else if !stopped {
                            if pw == JsWord::NULL {
                                stopped = true;
                            } else {
                                found |= pw.as_arr_id().is_some();
                            }
                        }
                    }
                    cur = o.proto;
                } else {
                    cur = None;
                }
            }
        }
        found
    }

    pub(crate) fn fallback_obj_proto_prop(&mut self, oid: u32, prop_name: &str) -> Result<JsWord, JsTrap> {
        if prop_name == "constructor" {
            if self.builtin_proto_kinds.get(&oid) == Some(&BuiltInProtoKind::Function) {
                if let Some(fw) = self.find_nat_ctor_word("Function", |f| matches!(f, NativeFn::FunctionCtor)) {
                    return Ok(fw);
                }
            }
            if let Some(o) = self.objects.get(oid as usize) {
                if o.proto.is_none() {
                    if let Some(cid) = o.class_id {
                        return Ok(JsWord::from_class_id(cid));
                    }
                }
            }
        }
        if !self.sentinel_proto_chain_matches(oid, true) {
            if let Some(obj_proto_oid) = self
                .resolve_proto_prop_mut(JsWord::from_host(HostBuiltin::Object))?
                .and_then(|w| w.as_obj_id())
            {
                if let Some(mw) = self.get_builtin_proto_method_mut(obj_proto_oid, prop_name)? {
                    return Ok(mw);
                }
            }
        }
        Ok(JsWord::UNDEFINED)
    }

    pub(crate) fn is_allowed_dunder_proto_read(&self, obj: JsWord) -> bool {
        if obj.is_nullish() || obj.as_host() == Some(HostBuiltin::Window) {
            return false;
        }
        if let Some(oid) = obj.as_obj_id() {
            if self.proxy_targets.contains_key(&oid) {
                return false;
            }
            if self.objects.get(oid as usize).is_some_and(|o| o.class_id.is_some()) {
                return false;
            }
        }
        true
    }

    pub(crate) fn resolve_dunder_proto_read(
        &mut self,
        obj: JsWord,
        doc: Option<&Document>,
    ) -> Result<JsWord, JsTrap> {
        if let Some(oid) = obj.as_obj_id().or_else(|| self.get_callable_props_oid(obj)) {
            if let Some(sym) = self.syms.get(SENTINEL_PROTO) {
                if let Some(pw) = self.objects.get(oid as usize).and_then(|o| {
                    self.shapes.lookup(o.shape, sym).and_then(|sl| o.slots.get(usize::from(sl)).copied())
                }) {
                    return Ok(pw);
                }
            }
            if obj.as_obj_id().is_none() {
                if let Some(pw) = crate::reg_intrinsics::reg_webapi::webapi_proto_for_non_obj(
                    self, obj, doc,
                )? {
                    return Ok(pw);
                }
            }
            if let Some(poid) = self.objects.get(oid as usize).and_then(|o| o.proto) {
                return Ok(JsWord::from_obj_id(poid));
            }
            if obj.as_obj_id().is_some() {
                if self.builtin_proto_kinds.get(&oid) == Some(&BuiltInProtoKind::Object) {
                    return Ok(JsWord::NULL);
                }
                if let Some(cid) = self.objects.get(oid as usize).and_then(|o| o.class_id) {
                    let ctor = JsWord::from_class_id(cid);
                    if self.is_user_class(ctor).is_some() {
                        if let Some(p) = self.get_or_create_user_proto(ctor)? {
                            return Ok(p);
                        }
                    }
                }
                return Ok(self
                    .resolve_proto_prop_mut(JsWord::from_host(HostBuiltin::Object))?
                    .unwrap_or(JsWord::NULL));
            }
        }
        if let Some(eid) = obj.as_elem_id() {
            if let Some(sym) = self.syms.get(SENTINEL_PROTO) {
                if let Some(pw) = self.get_elem_expando(eid, sym) {
                    return Ok(pw);
                }
            }
        }
        if let Some(pw) = crate::reg_intrinsics::reg_webapi::webapi_proto_for_non_obj(self, obj, doc)? {
            return Ok(pw);
        }
        if self.is_callable_word(obj) {
            if let Some(fw) = self.find_nat_ctor_word("Function", |f| matches!(f, NativeFn::FunctionCtor)) {
                return Ok(self.resolve_proto_prop_mut(fw)?.unwrap_or(JsWord::NULL));
            }
        }
        let ctor = if obj.as_arr_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::Array))
        } else if obj.as_map_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::MapCtor))
        } else if obj.as_set_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::SetCtor))
        } else if obj.as_u8a_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::Uint8ArrayCtor))
        } else if obj.as_prom_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::Promise))
        } else if obj.as_str_id().is_some() {
            self.syms.get("String").and_then(|s| self.globals.get(&s).copied())
        } else if obj.is_number() {
            self.syms.get("Number").and_then(|s| self.globals.get(&s).copied())
        } else if obj == JsWord::TRUE || obj == JsWord::FALSE {
            self.syms.get("Boolean").and_then(|s| self.globals.get(&s).copied())
        } else if obj.is_bigint() {
            self.syms.get("BigInt").and_then(|s| self.globals.get(&s).copied())
        } else {
            None
        };
        if let Some(c) = ctor {
            return Ok(self.resolve_proto_prop_mut(c)?.unwrap_or(JsWord::NULL));
        }
        Ok(JsWord::NULL)
    }

    pub(crate) fn is_allowed_super_ctor_proto(&self, val: JsWord) -> bool {
        if self.user_ctor_key(val).is_some() {
            return true;
        }
        val.as_class_id().is_some_and(|cid| {
            self.is_user_class(val).is_none()
                && self
                    .classes
                    .get(cid as usize)
                    .is_some_and(|c| self.syms.resolve(c.name) != CLS_WEBSOCKET)
        })
    }

    pub(crate) fn lookup_window_proto_prop(&mut self, sym: SymId, mut doc: Option<&mut Document>) -> Result<Option<JsWord>, JsTrap> {
        let Some(cid) = self
            .syms
            .get("Window")
            .and_then(|s| self.globals.get(&s))
            .and_then(|w| w.as_class_id())
        else {
            return Ok(None);
        };
        let key = SLOT_HIGH_BIT | (cid & SLOT_LEN_MASK);
        let mut cur = self.builtin_protos.get(&key).copied();
        let recv = JsWord::from_host(HostBuiltin::Window);
        for _ in 0..8 {
            let Some(poid) = cur else {
                break;
            };
            if !self.accessors.is_empty() {
                if let Some(v) = self.try_get_accessor_prop(recv, poid, sym, doc.as_deref_mut())? {
                    return Ok(Some(v));
                }
            }
            let Some(po) = self.objects.get(poid as usize) else {
                break;
            };
            if let Some(slot) = self.shapes.lookup(po.shape, sym) {
                return Ok(Some(po.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED)));
            }
            cur = po.proto;
        }
        Ok(None)
    }

    pub(crate) fn is_allowed_user_proto_target(&self, val: JsWord) -> bool {
        let mut cur = val.as_obj_id();
        for _ in 0..8 {
            let Some(oid) = cur else {
                return false;
            };
            let Some(o) = self.objects.get(oid as usize) else {
                return false;
            };
            if o.is_user_proto || o.proto_tier == ProtoTier::WebIdlIface {
                return true;
            }
            cur = o.proto;
        }
        false
    }

    pub(crate) fn is_allowed_user_proto_obj(&self, val: JsWord) -> bool {
        if val == JsWord::NULL {
            return true;
        }
        if val.as_host() == Some(HostBuiltin::Window) {
            return false;
        }
        val.as_obj_id().is_some_and(|oid| {
            !self.proxy_targets.contains_key(&oid) && self.objects.get(oid as usize).is_some()
        })
    }

    pub(crate) fn can_write_user_proto(&self, obj: JsWord, val: JsWord) -> bool {
        if obj.as_host() == Some(HostBuiltin::Window) {
            return false;
        }
        if self.user_ctor_key(obj).is_some() && self.is_allowed_super_ctor_proto(val) {
            return true;
        }
        if obj.as_elem_id().is_some() && self.is_allowed_user_proto_target(val) {
            return true;
        }
        let is_web_wrapper = obj.as_obj_id().is_some_and(|oid| {
            self.objects
                .get(oid as usize)
                .and_then(|o| o.class_id)
                .is_some_and(|cid| self.is_user_class(JsWord::from_class_id(cid)).is_none())
        });
        if is_web_wrapper {
            return self.is_allowed_user_proto_target(val);
        }
        let is_mutable_user_obj = obj.as_obj_id().is_some_and(|oid| {
            !self.proxy_targets.contains_key(&oid)
                && !self.is_intrinsic_proto(oid as usize)
                && self.objects.get(oid as usize).is_some_and(|o| {
                    o.proto_tier == ProtoTier::UserCtor && !o.sealed_proto && !o.frozen
                })
        });
        is_mutable_user_obj
            && (self.is_allowed_user_proto_obj(val) || self.is_allowed_user_proto_target(val))
    }

    pub(crate) fn try_write_user_ctor_super_proto(&mut self, obj: JsWord, val: JsWord) -> Result<bool, JsTrap> {
        if !self.can_write_user_proto(obj, val) {
            return Ok(false);
        }
        if let Some(eid) = obj.as_elem_id() {
            let sym = self.syms.intern(SENTINEL_PROTO);
            let oid = self.ensure_elem_expando_oid(eid)?;
            self.write_obj_slot_sym_raw(oid, sym, val)?;
            return Ok(true);
        }
        let Some(target_oid) = (if let Some(oid) = obj.as_obj_id() {
            Some(oid)
        } else {
            self.ensure_callable_props_oid(obj)?
        }) else {
            return Ok(false);
        };
        let proto_oid = if val == JsWord::NULL {
            None
        } else if let Some(poid) = val.as_obj_id() {
            Some(poid)
        } else {
            self.ensure_callable_props_oid(val)?
        };
        let mut cur = proto_oid;
        for _ in 0..64 {
            let Some(coid) = cur else { break; };
            if coid == target_oid {
                return Err(JsTrap::TypeError("Cyclic __proto__ value".to_string()));
            }
            cur = self.objects.get(coid as usize).and_then(|o| o.proto);
        }
        if let Some(o) = self.objects.get_mut(target_oid as usize) {
            o.proto = proto_oid;
        }
        self.set_obj_prop_name(JsWord::from_obj_id(target_oid), SENTINEL_PROTO, val)?;
        Ok(true)
    }

    fn builtin_proto_info(&self, obj: JsWord) -> Option<(u32, BuiltInProtoKind)> {
        if let Some(h) = obj.as_host() {
            let kind = match h {
                HostBuiltin::Object => BuiltInProtoKind::Object,
                HostBuiltin::Array => BuiltInProtoKind::Array,
                HostBuiltin::Promise => BuiltInProtoKind::Promise,
                HostBuiltin::MapCtor => BuiltInProtoKind::Map,
                HostBuiltin::SetCtor => BuiltInProtoKind::Set,
                HostBuiltin::Uint8ArrayCtor => BuiltInProtoKind::Uint8Array,
                HostBuiltin::Document => BuiltInProtoKind::Document,
                _ => return None,
            };
            return Some((0x4000_0000 | (h as u32), kind));
        }
        if let Some(nid) = obj.as_nat_id() {
            let kind = match self.native_fns.get(nid as usize)? {
                NativeFn::DateCtor => BuiltInProtoKind::Date,
                NativeFn::FunctionCtor => BuiltInProtoKind::Function,
                NativeFn::ErrorCtor(_) => BuiltInProtoKind::Error,
                NativeFn::ImageCtor => BuiltInProtoKind::Object,
                NativeFn::RegExpCtor => BuiltInProtoKind::RegExp,
                NativeFn::StringCtor => BuiltInProtoKind::String,
                NativeFn::NumberCtor => BuiltInProtoKind::Number,
                NativeFn::BooleanCtor => BuiltInProtoKind::Boolean,
                NativeFn::BigIntCtor => BuiltInProtoKind::BigInt,
                NativeFn::SymbolCtor => BuiltInProtoKind::Symbol,
                _ => return None,
            };
            return Some((nid & SLOT_LEN_MASK, kind));
        }
        if let Some(cid) = obj.as_class_id() {
            if self.is_user_class(obj).is_none() {
                return Some((SLOT_HIGH_BIT | (cid & SLOT_LEN_MASK), BuiltInProtoKind::WebClass(cid)));
            }
        }
        if let Some(fid) = obj.as_func_id() {
            if (fid as usize) < self.builtin_closure_count {
                return Some((SLOT_TAG_MASK | (fid & SLOT_LEN_MASK), BuiltInProtoKind::Function));
            }
        }
        None
    }

    fn decode_builtin_ctor_key(key: u32) -> Option<JsWord> {
        let tag = key & SLOT_TAG_MASK;
        let idx = key & SLOT_LEN_MASK;
        match tag {
            0x0000_0000 => Some(JsWord::from_nat_id(idx)),
            0x4000_0000 => HostBuiltin::from_u32(idx & 0xFF).map(JsWord::from_host),
            SLOT_HIGH_BIT => Some(JsWord::from_class_id(idx)),
            SLOT_TAG_MASK => Some(JsWord::from_func_id(idx)),
            _ => None,
        }
    }

    pub(crate) fn get_user_fn_proto_oid_ro(&self, obj: JsWord) -> Option<u32> {
        let key = self.user_ctor_key(obj)?;
        self.user_protos.get(&key).and_then(|w| w.as_obj_id())
    }

    pub(crate) fn get_or_create_user_proto(&mut self, obj: JsWord) -> Result<Option<JsWord>, JsTrap> {
        self.get_or_create_user_proto_depth(obj, 0)
    }

    fn get_or_create_user_proto_depth(&mut self, obj: JsWord, depth: usize) -> Result<Option<JsWord>, JsTrap> {
        let Some(key) = self.user_ctor_key(obj) else {
            return Ok(None);
        };
        if let Some(&w) = self.user_protos.get(&key) {
            return Ok(Some(w));
        }
        let parent_proto = if depth >= 64 {
            None
        } else if let Some(pw) = self.is_user_class(obj).and_then(|cid| self.resolve_parent_word(cid)) {
            if pw == JsWord::NULL {
                None
            } else {
                let target_pw = self.unwrap_bound_target_ro(pw);
                match self.resolve_proto_prop_mut_depth(target_pw, depth.saturating_add(1))?.and_then(|w| w.as_obj_id()) {
                    Some(oid) => Some(oid),
                    None => self
                        .resolve_proto_prop_mut_depth(JsWord::from_host(HostBuiltin::Object), depth.saturating_add(1))?
                        .and_then(|w| w.as_obj_id()),
                }
            }
        } else {
            self.resolve_proto_prop_mut_depth(JsWord::from_host(HostBuiltin::Object), depth.saturating_add(1))?
                .and_then(|w| w.as_obj_id())
        };
        let proto_w = self.alloc_obj_with_proto(None, parent_proto, false, true)?;
        if let Some(poid) = proto_w.as_obj_id() {
            let ctor_sym = self.syms.intern("constructor");
            self.set_obj_slot_sym(poid, ctor_sym, obj)?;
            self.set_prop_flags(poid, ctor_sym, 2);
            self.user_proto_owner.insert(poid, key);
        }
        self.user_protos.insert(key, proto_w);
        Ok(Some(proto_w))
    }

    pub(crate) fn resolve_proto_prop_mut(&mut self, obj: JsWord) -> Result<Option<JsWord>, JsTrap> {
        self.resolve_proto_prop_mut_depth(obj, 0)
    }

    fn resolve_proto_prop_mut_depth(&mut self, obj: JsWord, depth: usize) -> Result<Option<JsWord>, JsTrap> {
        if self.user_ctor_key(obj).is_some() {
            return self.get_or_create_user_proto_depth(obj, depth);
        }
        let Some((key, kind)) = self.builtin_proto_info(obj) else {
            return Ok(None);
        };
        if let Some(&oid) = self.builtin_protos.get(&key) {
            return Ok(Some(JsWord::from_obj_id(oid)));
        }
        let parent_proto = if kind == BuiltInProtoKind::Object || depth >= 64 {
            None
        } else if let BuiltInProtoKind::WebClass(cid) = kind {
            if let Some(pw) = self.resolve_parent_word(cid) {
                let target_pw = self.unwrap_bound_target_ro(pw);
                match self.resolve_proto_prop_mut_depth(target_pw, depth.saturating_add(1))?.and_then(|w| w.as_obj_id()) {
                    Some(oid) => Some(oid),
                    None => self.resolve_proto_prop_mut_depth(JsWord::from_host(HostBuiltin::Object), depth.saturating_add(1))?
                        .and_then(|w| w.as_obj_id()),
                }
            } else {
                self.resolve_proto_prop_mut_depth(JsWord::from_host(HostBuiltin::Object), depth.saturating_add(1))?
                    .and_then(|w| w.as_obj_id())
            }
        } else if kind == BuiltInProtoKind::Document {
            if let Some(nw) = self.syms.get("Node").and_then(|s| self.globals.get(&s).copied()) {
                match self.resolve_proto_prop_mut_depth(nw, depth.saturating_add(1))?.and_then(|w| w.as_obj_id()) {
                    Some(oid) => Some(oid),
                    None => self.resolve_proto_prop_mut_depth(JsWord::from_host(HostBuiltin::Object), depth.saturating_add(1))?
                        .and_then(|w| w.as_obj_id()),
                }
            } else {
                self.resolve_proto_prop_mut_depth(JsWord::from_host(HostBuiltin::Object), depth.saturating_add(1))?
                    .and_then(|w| w.as_obj_id())
            }
        } else {
            self.resolve_proto_prop_mut_depth(JsWord::from_host(HostBuiltin::Object), depth.saturating_add(1))?
                .and_then(|w| w.as_obj_id())
        };
        let proto_tier = match kind {
            BuiltInProtoKind::Document => ProtoTier::WebIdlIface,
            BuiltInProtoKind::WebClass(cid) => {
                let is_locked_ws = self
                    .classes
                    .get(cid as usize)
                    .is_some_and(|c| self.syms.resolve(c.name) == CLS_WEBSOCKET);
                if is_locked_ws {
                    ProtoTier::PrimordialCore
                } else {
                    ProtoTier::WebIdlIface
                }
            }
            _ => ProtoTier::PrimordialCore,
        };
        let proto_w = self.alloc_obj_with_proto(None, parent_proto, true, false)?;
        let Some(oid) = proto_w.as_obj_id() else {
            return Ok(None);
        };
        if let Some(o) = self.objects.get_mut(oid as usize) {
            o.proto_tier = proto_tier;
            o.frozen = proto_tier == ProtoTier::PrimordialCore;
        }
        self.builtin_protos.insert(key, oid);
        self.builtin_proto_kinds.insert(oid, kind);
        if proto_tier == ProtoTier::PrimordialCore {
            self.intrinsic_proto_oids.insert(oid);
        }
        Ok(Some(proto_w))
    }

    pub(crate) fn write_user_ctor_prototype(&mut self, obj: JsWord, val: JsWord) -> Result<bool, JsTrap> {
        let Some(key) = self.user_ctor_key(obj) else {
            return Ok(false);
        };
        if let Some(oid) = self.get_callable_props_oid(obj) {
            if let Some(sym) = self.syms.get("prototype") {
                if !self.is_prop_writable(oid, sym) {
                    return Ok(true);
                }
            }
        }
        if let Some(poid) = val.as_obj_id() {
            if let Some(o) = self.objects.get_mut(poid as usize) {
                if !o.sealed_proto {
                    o.is_user_proto = true;
                }
            }
            self.user_proto_owner.insert(poid, key);
        }
        self.user_protos.insert(key, val);
        Ok(true)
    }

    fn builtin_proto_method_name(kind: BuiltInProtoKind, name: &str) -> Option<(BuiltInProtoKind, &'static str)> {
        let name = crate::reg_intrinsics::normalize_builtin_method_name(name);
        const OBJECT_METHODS: &[&str] = &[
            "hasOwnProperty", "toString", "valueOf", "isPrototypeOf", "propertyIsEnumerable",
        ];
        const ARRAY_METHODS: &[&str] = &[
            "slice", "splice", "join", "filter", "map", "reduce", "reduceRight", "forEach",
            "indexOf", "lastIndexOf", "includes", "push", "pop", "shift", "unshift", "concat",
            "reverse", "sort", "find", "findIndex", "findLast", "findLastIndex",
            "toSorted", "toReversed", "toSpliced", "with",
            "some", "every", "flat", "flatMap", "at",
            "keys", "values", "entries", "fill", "copyWithin", "toString", "Symbol(Symbol.iterator)",
        ];
        const STRING_METHODS: &[&str] = &[
            "slice", "substring", "substr", "split", "trim", "trimStart", "trimEnd",
            "trimLeft", "trimRight", "toLowerCase", "toUpperCase", "indexOf", "lastIndexOf",
            "includes", "replace", "replaceAll", "match", "matchAll", "search", "charAt",
            "charCodeAt", "codePointAt", "startsWith", "endsWith", "padStart", "padEnd",
            "repeat", "concat", "localeCompare", "normalize", "at", "Symbol(Symbol.iterator)",
        ];
        const FUNCTION_METHODS: &[&str] = FN_METHODS;
        const REGEXP_METHODS: &[&str] = &["test", "exec", "toString"];
        const PROMISE_METHODS: &[&str] = &["then", "catch", "finally"];
        const MAP_METHODS: &[&str] = &[
            "get", "set", "has", "delete", "clear", "forEach", "keys", "values", "entries",
            "Symbol(Symbol.iterator)",
        ];
        const SET_METHODS: &[&str] = &[
            "add", "has", "delete", "clear", "forEach", "keys", "values", "entries",
            "union", "intersection", "difference", "symmetricDifference",
            "isSubsetOf", "isSupersetOf", "isDisjointFrom",
            "Symbol(Symbol.iterator)",
        ];
        const SYMBOL_METHODS: &[&str] = &["toString", "valueOf", "description"];
        const U8A_METHODS: &[&str] = &[
            "slice", "subarray", "set", "fill", "forEach", "map", "filter", "reduce",
            "indexOf", "includes", "join", "Symbol(Symbol.iterator)",
        ];
        const DATE_METHODS: &[&str] = &[
            "getTime", "setTime", "getTimezoneOffset", "toISOString", "toUTCString",
            "toGMTString", "toDateString", "toTimeString", "toJSON", "toString", "valueOf",
            "getFullYear", "getMonth", "getDate", "getDay", "getHours", "getMinutes",
            "getSeconds", "getMilliseconds", "getUTCFullYear", "getUTCMonth", "getUTCDate",
            "getUTCDay", "getUTCHours", "getUTCMinutes", "getUTCSeconds", "getUTCMilliseconds",
            "setMilliseconds", "setSeconds", "setMinutes", "setHours", "setDate", "setMonth",
            "setFullYear", "setYear", "setUTCMilliseconds", "setUTCSeconds", "setUTCMinutes",
            "setUTCHours", "setUTCDate", "setUTCMonth", "setUTCFullYear",
        ];
        const NUMBER_METHODS: &[&str] = &["toFixed", "toPrecision", "toExponential", "toString", "valueOf"];
        const BOOLEAN_METHODS: &[&str] = &["toString", "valueOf"];
        const BIGINT_METHODS: &[&str] = &["toString", "valueOf", "toLocaleString"];
        const ERROR_METHODS: &[&str] = &["toString"];
        const DOC_METHODS: &[&str] = &[
            "querySelector", "querySelectorAll", "getElementById",
            "getElementsByTagName", "getElementsByClassName",
            "createElement", "createTextNode",
        ];
        let table: &[&str] = match kind {
            BuiltInProtoKind::Object | BuiltInProtoKind::WebClass(_) => OBJECT_METHODS,
            BuiltInProtoKind::Array => ARRAY_METHODS,
            BuiltInProtoKind::String => STRING_METHODS,
            BuiltInProtoKind::Function => FUNCTION_METHODS,
            BuiltInProtoKind::RegExp => REGEXP_METHODS,
            BuiltInProtoKind::Promise => PROMISE_METHODS,
            BuiltInProtoKind::Map => MAP_METHODS,
            BuiltInProtoKind::Set => SET_METHODS,
            BuiltInProtoKind::Symbol => SYMBOL_METHODS,
            BuiltInProtoKind::Uint8Array => U8A_METHODS,
            BuiltInProtoKind::Date => DATE_METHODS,
            BuiltInProtoKind::Number => NUMBER_METHODS,
            BuiltInProtoKind::Boolean => BOOLEAN_METHODS,
            BuiltInProtoKind::BigInt => BIGINT_METHODS,
            BuiltInProtoKind::Error => ERROR_METHODS,
            BuiltInProtoKind::Document => DOC_METHODS,
        };
        if let Some(&m) = table.iter().find(|&&m| m == name) {
            return Some((kind, m));
        }
        if kind != BuiltInProtoKind::Object {
            if let Some(&m) = OBJECT_METHODS.iter().find(|&&m| m == name) {
                return Some((BuiltInProtoKind::Object, m));
            }
        }
        None
    }

    pub(crate) fn get_builtin_proto_method_mut(
        &mut self,
        oid: u32,
        name: &str,
    ) -> Result<Option<JsWord>, JsTrap> {
        let Some(&kind) = self.builtin_proto_kinds.get(&oid) else {
            return Ok(None);
        };
        if name == "constructor" {
            let ctor = self
                .builtin_protos
                .iter()
                .find_map(|(&k, &poid)| (poid == oid).then_some(k))
                .and_then(Self::decode_builtin_ctor_key);
            return Ok(ctor);
        }
        if let Some(sym) = self.syms.get(name) {
            if let Some(o) = self.objects.get(oid as usize) {
                if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                    return Ok(o.slots.get(usize::from(slot)).copied());
                }
            }
        }
        if let BuiltInProtoKind::WebClass(cid) = kind {
            let sym = self.syms.intern(name);
            if let Some(pid) = self.lookup_class_method(cid, sym) {
                let fw = self.alloc_method_closure(pid)?;
                self.set_sealed_proto_slot(oid, sym, fw)?;
                return Ok(Some(fw));
            }
            let web_method =
                crate::reg_intrinsics::reg_webapi::webapi_class_method_name(self, cid, name)
                    .or_else(|| {
                        let is_elem = self
                            .classes
                            .get(cid as usize)
                            .is_some_and(|c| self.syms.resolve(c.name) == CLS_ELEMENT);
                        is_elem
                            .then(|| crate::webapi::webapi_elem::elem_ns_method_name(name))
                            .flatten()
                    });
            if let Some(static_name) = web_method {
                let fn_w = self.alloc_native(NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::WebClass(cid),
                    method: static_name,
                })?;
                let cache_sym = self.syms.intern(static_name);
                self.set_sealed_proto_slot(oid, cache_sym, fn_w)?;
                return Ok(Some(fn_w));
            }
        }
        let Some((eff_kind, static_name)) = Self::builtin_proto_method_name(kind, name) else {
            return Ok(None);
        };
        if static_name != name {
            if let Some(sym) = self.syms.get(static_name) {
                if let Some(o) = self.objects.get(oid as usize) {
                    if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                        return Ok(o.slots.get(usize::from(slot)).copied());
                    }
                }
            }
        }
        let fn_w = self.alloc_native(NativeFn::ProtoTearOff {
            kind: eff_kind,
            method: static_name,
        })?;
        if !(eff_kind == BuiltInProtoKind::Symbol && static_name == "description") {
            let sym = self.syms.intern(static_name);
            self.set_sealed_proto_slot(oid, sym, fn_w)?;
        }
        Ok(Some(fn_w))
    }

    pub(crate) fn get_obj_slot_sym(&self, oid: u32, sym: SymId) -> Option<JsWord> {
        let o = self.objects.get(oid as usize)?;
        let slot = self.shapes.lookup(o.shape, sym)?;
        o.slots.get(usize::from(slot)).copied()
    }

    pub(crate) fn get_elem_expando(&self, eid: u32, sym: SymId) -> Option<JsWord> {
        let oid = self.elem_expandos.get(&eid).copied()?;
        self.get_obj_slot_sym(oid, sym)
    }

    pub(crate) fn ensure_elem_expando_oid(&mut self, eid: u32) -> Result<u32, JsTrap> {
        if let Some(&oid) = self.elem_expandos.get(&eid) {
            return Ok(oid);
        }
        let oid = self
            .alloc_obj(None)?
            .as_obj_id()
            .ok_or_else(|| JsTrap::RuntimeError("elem expando alloc".to_string()))?;
        self.elem_expandos.insert(eid, oid);
        Ok(oid)
    }

    pub(crate) fn write_obj_slot_sym_raw(&mut self, oid: u32, sym: SymId, val: JsWord) -> Result<(), JsTrap> {
        if let Some(o) = self.objects.get_mut(oid as usize) {
            if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                if let Some(s) = o.slots.get_mut(usize::from(slot)) {
                    *s = val;
                    return Ok(());
                }
            }
        }
        let (shape, alloc_site) = self.objects.get(oid as usize).map_or((self.shapes.empty_shape(), 0), |o| (o.shape, o.alloc_site));
        let (next, slot) = self.shapes.transition(shape, sym, &self.syms)?;
        if let Some(o) = self.objects.get_mut(oid as usize) {
            o.shape = next;
            let idx = usize::from(slot);
            if idx == o.slots.len() { o.slots.push(val); }
            else if let Some(s) = o.slots.get_mut(idx) { *s = val; }
        }
        self.record_alloc_site_shape(alloc_site, next);
        Ok(())
    }

    pub(crate) fn set_obj_slot_sym(&mut self, oid: u32, sym: SymId, val: JsWord) -> Result<(), JsTrap> {
        let prop_name = self.syms.resolve(sym).to_string();
        self.check_prop_write_guard(JsWord::from_obj_id(oid), &prop_name)?;
        if let Some(o) = self.objects.get(oid as usize) {
            if o.frozen { return Ok(()); }
            if !self.is_prop_writable(oid, sym) { return Ok(()); }
            if (o.sealed || o.non_extensible) && self.shapes.lookup(o.shape, sym).is_none() {
                return Ok(());
            }
        }
        self.write_obj_slot_sym_raw(oid, sym, val)
    }

    pub(crate) fn flush_open_upvals_stack(&mut self, reg_base: usize, open_base: usize) {
        for &(r, uid) in self.frame_open_upvals.get(open_base..).unwrap_or(&[]) {
            if let Some(val) = self.value_stack.get(reg_base.saturating_add(usize::from(r))).copied() {
                if let Some(slot) = self.upvals.get_mut(uid as usize) {
                    *slot = val;
                }
            }
        }
    }

    pub(crate) fn reload_open_upvals_stack(&mut self, reg_base: usize, open_base: usize) {
        for &(r, uid) in self.frame_open_upvals.get(open_base..).unwrap_or(&[]) {
            if let Some(&val) = self.upvals.get(uid as usize) {
                if let Some(slot) = self.value_stack.get_mut(reg_base.saturating_add(usize::from(r))) {
                    *slot = val;
                }
            }
        }
    }

    fn get_obj_class_method_prop(
        &mut self,
        oid: u32,
        sym: SymId,
        prop_name: &str,
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if let Some(pid) = self.objects.get(oid as usize)
            .and_then(|o| o.class_id)
            .and_then(|cid| self.lookup_class_method(cid, sym))
            .or_else(|| self.user_proto_method_pid(oid, sym))
        {
            return self.alloc_method_closure(pid);
        }
        if self.accessor_syms.contains(&sym.0) {
            if let Some(gsym) = self.syms.get(&format!("{PREFIX_GET}{prop_name}")) {
                if let Some(pid) = self.objects.get(oid as usize)
                    .and_then(|o| o.class_id)
                    .and_then(|cid| self.lookup_class_method(cid, gsym))
                    .or_else(|| self.user_proto_method_pid(oid, gsym))
                {
                    return self.exec_class_frame(pid, JsWord::from_obj_id(oid), &[], doc);
                }
            }
        }
        if self.objects.get(oid as usize).is_some_and(|o| o.sealed_proto) {
            if let Some(mw) = self.get_builtin_proto_method_mut(oid, prop_name)? {
                if prop_name == "description"
                    && self.builtin_proto_kinds.get(&oid) == Some(&BuiltInProtoKind::Symbol)
                {
                    return self.call_word(mw, JsWord::from_obj_id(oid), &[], doc);
                }
                return Ok(mw);
            }
        }
        let mut found_class_pid: Option<u32> = None;
        let mut cur_proto = self.objects.get(oid as usize).and_then(|o| o.proto);
        for _ in 0..16 {
            let Some(poid) = cur_proto else { break; };
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&poid) {
                return self.proxy_get_prop_depth(poid, prop_name, JsWord::from_obj_id(oid), doc, 0);
            }
            let Some(po) = self.objects.get(poid as usize) else { break; };
            if let Some(slot) = self.shapes.lookup(po.shape, sym) {
                return Ok(po.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED));
            }
            if let Some(v) = self.backing_arr_prop(poid, prop_name) {
                return Ok(v);
            }
            if let Some(pid) = po.class_id.and_then(|cid| self.lookup_class_method(cid, sym))
                .or_else(|| self.user_proto_method_pid(poid, sym))
            {
                found_class_pid = Some(pid);
                break;
            }
            if self.accessor_syms.contains(&sym.0) {
                if let Some(gsym) = self.syms.get(&format!("{PREFIX_GET}{prop_name}")) {
                    if let Some(pid) = po.class_id.and_then(|cid| self.lookup_class_method(cid, gsym))
                        .or_else(|| self.user_proto_method_pid(poid, gsym))
                    {
                        return self.exec_class_frame(pid, JsWord::from_obj_id(oid), &[], doc);
                    }
                }
            }
            let (is_sealed, next_proto) = (po.sealed_proto, po.proto);
            if is_sealed {
                if let Some(mw) = self.get_builtin_proto_method_mut(poid, prop_name)? {
                    if prop_name == "description"
                        && self.builtin_proto_kinds.get(&poid) == Some(&BuiltInProtoKind::Symbol)
                    {
                        return self.call_word(mw, JsWord::from_obj_id(oid), &[], doc);
                    }
                    return Ok(mw);
                }
            }
            cur_proto = next_proto;
        }
        if let Some(pid) = found_class_pid {
            return self.alloc_method_closure(pid);
        }
        self.fallback_obj_proto_prop(oid, prop_name)
    }

    pub(crate) fn is_callable_word(&self, mut w: JsWord) -> bool {
        for _ in 0..8 {
            if w.as_func_id().is_some() || w.as_class_id().is_some() {
                return true;
            }
            if let Some(nid) = w.as_nat_id() {
                return !matches!(self.native_fns.get(nid as usize), Some(NativeFn::ReflectObj));
            }
            if let Some(h) = w.as_host() {
                return matches!(
                    h,
                    HostBuiltin::Fetch
                        | HostBuiltin::BlindFetch
                        | HostBuiltin::SetTimeout
                        | HostBuiltin::QueueMicrotask
                        | HostBuiltin::Object
                        | HostBuiltin::Array
                        | HostBuiltin::Promise
                        | HostBuiltin::MapCtor
                        | HostBuiltin::SetCtor
                        | HostBuiltin::Uint8ArrayCtor
                );
            }
            if let Some(oid) = w.as_obj_id() {
                if let Some(&(target, _)) = self.proxy_targets.get(&oid) {
                    if target == JsWord::UNDEFINED {
                        return false;
                    }
                    w = target;
                    continue;
                }
            }
            return false;
        }
        false
    }

    pub(crate) fn get_builtin_nat_static_prop(&mut self, nid: u32, name: &str) -> Result<Option<JsWord>, JsTrap> {
        let nat = self.native_fns.get(nid as usize).cloned();
        match nat {
            Some(NativeFn::SymbolCtor) => self.get_symbol_static_prop(name),
            Some(NativeFn::ReflectObj) => {
                let Some(&m) = crate::constants::webapi::REFLECT_METHODS
                    .iter()
                    .find(|&&m| m == name)
                else {
                    return Ok(None);
                };
                Ok(Some(self.alloc_native(NativeFn::ReflectMethod(m))?))
            }
            Some(NativeFn::ProxyCtor) if name == "revocable" => {
                Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::Object,
                    method: "__proxy_revocable",
                })?))
            }
            Some(NativeFn::DateCtor) => {
                let m = match name {
                    "now" => "__static_now",
                    "parse" => "__static_parse",
                    "UTC" => "__static_utc",
                    _ => return Ok(None),
                };
                Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::Date,
                    method: m,
                })?))
            }
            Some(NativeFn::NumberCtor) => match name {
                "NaN" => Ok(Some(JsWord::from_f64(f64::NAN))),
                "POSITIVE_INFINITY" => Ok(Some(JsWord::from_f64(f64::INFINITY))),
                "NEGATIVE_INFINITY" => Ok(Some(JsWord::from_f64(f64::NEG_INFINITY))),
                "MAX_SAFE_INTEGER" => Ok(Some(JsWord::from_num(9_007_199_254_740_991.0))),
                "MIN_SAFE_INTEGER" => Ok(Some(JsWord::from_num(-9_007_199_254_740_991.0))),
                "MAX_VALUE" => Ok(Some(JsWord::from_num(f64::MAX))),
                "MIN_VALUE" => Ok(Some(JsWord::from_num(f64::MIN_POSITIVE))),
                "EPSILON" => Ok(Some(JsWord::from_num(f64::EPSILON))),
                "isNaN" => Ok(Some(self.alloc_native(NativeFn::ProtoTearOff { kind: BuiltInProtoKind::Number, method: "__static_isNaN" })?)),
                "isFinite" => Ok(Some(self.alloc_native(NativeFn::ProtoTearOff { kind: BuiltInProtoKind::Number, method: "__static_isFinite" })?)),
                "isInteger" => Ok(Some(self.alloc_native(NativeFn::ProtoTearOff { kind: BuiltInProtoKind::Number, method: "__static_isInteger" })?)),
                "isSafeInteger" => Ok(Some(self.alloc_native(NativeFn::ProtoTearOff { kind: BuiltInProtoKind::Number, method: "__static_isSafeInteger" })?)),
                "parseInt" => Ok(Some(self.alloc_native(NativeFn::ParseInt)?)),
                "parseFloat" => Ok(Some(self.alloc_native(NativeFn::ParseFloat)?)),
                _ => Ok(None),
            },
            Some(NativeFn::StringCtor) => match name {
                "fromCharCode" => Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::String,
                    method: "__static_fromCharCode",
                })?)),
                "fromCodePoint" => Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::String,
                    method: "__static_fromCodePoint",
                })?)),
                "raw" => Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::String,
                    method: "__static_raw",
                })?)),
                _ => Ok(None),
            },
            Some(NativeFn::BigIntCtor) => match name {
                "asUintN" => Ok(Some(self.alloc_native(NativeFn::ProtoTearOff { kind: BuiltInProtoKind::BigInt, method: "__static_asUintN" })?)),
                "asIntN" => Ok(Some(self.alloc_native(NativeFn::ProtoTearOff { kind: BuiltInProtoKind::BigInt, method: "__static_asIntN" })?)),
                _ => Ok(None),
            },
            _ => Ok(None),
        }
    }

    pub(crate) fn get_prop_by_name_val(
        &mut self,
        obj: JsWord,
        prop_name: &str,
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        self.get_prop_by_name_depth(obj, prop_name, doc, 0)
    }

    fn lookup_accessor_chain(&self, oid: u32, sym: SymId) -> Option<(JsWord, JsWord)> {
        let mut cur = Some(oid);
        for _ in 0..32 {
            let id = cur?;
            if let Some(&acc) = self.accessors.get(&(id, sym.0)) {
                return Some(acc);
            }
            let o = self.objects.get(id as usize)?;
            if self.shapes.lookup(o.shape, sym).is_some() {
                return None;
            }
            cur = o.proto;
        }
        None
    }

    fn invoke_accessor_chain(
        &mut self,
        receiver: JsWord,
        oid: u32,
        sym: SymId,
        set_val: Option<JsWord>,
        doc: Option<&mut Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        let Some((getter, setter)) = self.lookup_accessor_chain(oid, sym) else {
            return Ok(None);
        };
        let (fn_w, kind_name) = if set_val.is_some() { (setter, "setter") } else { (getter, "getter") };
        if fn_w == JsWord::UNDEFINED {
            return Ok(Some(if set_val.is_some() { JsWord::TRUE } else { JsWord::UNDEFINED }));
        }
        if !self.is_callable_word(fn_w) {
            return Err(JsTrap::TypeError(format!("{kind_name} is not callable")));
        }
        if let Some(v) = set_val {
            let _ = self.call_word(fn_w, receiver, &[v], doc)?;
            Ok(Some(JsWord::TRUE))
        } else {
            self.call_word(fn_w, receiver, &[], doc).map(Some)
        }
    }

    pub(crate) fn try_get_accessor_prop(
        &mut self,
        receiver: JsWord,
        oid: u32,
        sym: SymId,
        doc: Option<&mut Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        self.invoke_accessor_chain(receiver, oid, sym, None, doc)
    }

    pub(crate) fn try_set_accessor_prop(
        &mut self,
        receiver: JsWord,
        oid: u32,
        sym: SymId,
        val: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<bool, JsTrap> {
        Ok(self.invoke_accessor_chain(receiver, oid, sym, Some(val), doc)?.is_some())
    }

    fn get_prop_by_name_depth(
        &mut self,
        obj: JsWord,
        prop_name: &str,
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<JsWord, JsTrap> {
        self.check_prop_read_guard(obj, prop_name)?;
        if prop_name == "__proto__" {
            return self.resolve_dunder_proto_read(obj, doc.as_deref());
        }
        if prop_name == "prototype" {
            if let Some(proto_w) = self.resolve_proto_prop_mut(obj)? {
                return Ok(proto_w);
            }
        }
        if let Some(oid) = obj.as_obj_id() {
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&oid) {
                return self.proxy_get_prop_depth(oid, prop_name, obj, doc, depth);
            }
            let sym = self.syms.intern(prop_name);
            if self.accessor_syms.contains(&sym.0) {
                if let Some(v) = self.try_get_accessor_prop(obj, oid, sym, doc.as_deref_mut())? {
                    return Ok(v);
                }
            }
            if let Some(o) = self.objects.get(oid as usize) {
                if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                    return Ok(o.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED));
                }
            }
            return self.get_obj_class_method_prop(oid, sym, prop_name, doc);
        }
        let sym = self.syms.intern(prop_name);
        self.get_non_obj_prop_unified(obj, sym, prop_name, doc)
    }

    pub(crate) fn resolve_proxy_trap(
        &mut self,
        oid: u32,
        trap_name: &str,
        guard_prop: Option<(&str, bool)>,
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<ProxyTrapLookup, JsTrap> {
        if depth >= MAX_PROXY_DEPTH {
            return Err(JsTrap::CallDepthExceeded);
        }
        let proxy_w = JsWord::from_obj_id(oid);
        if let Some((prop, is_write)) = guard_prop {
            if is_write {
                self.check_prop_write_guard(proxy_w, prop)?;
            } else {
                self.check_prop_read_guard(proxy_w, prop)?;
            }
        }
        let Some(&(target, handler)) = self.proxy_targets.get(&oid) else {
            return Ok(ProxyTrapLookup::NotProxy);
        };
        if target == JsWord::UNDEFINED {
            return Err(JsTrap::TypeError(format!(
                "Cannot perform '{trap_name}' on a proxy that has been revoked"
            )));
        }
        if let Some((prop, is_write)) = guard_prop {
            if is_write {
                self.check_prop_write_guard(target, prop)?;
            } else {
                self.check_prop_read_guard(target, prop)?;
            }
        }
        let trap = self.get_prop_by_name_depth(handler, trap_name, doc.as_deref_mut(), depth.saturating_add(1))?;
        if !trap.is_nullish() {
            if !self.is_callable_word(trap) {
                return Err(JsTrap::TypeError(format!("Proxy '{trap_name}' trap is not callable")));
            }
            return Ok(ProxyTrapLookup::Trap { target, handler, trap });
        }
        Ok(ProxyTrapLookup::Forward(target))
    }

    pub(crate) fn proxy_get_prop_depth(
        &mut self,
        oid: u32,
        prop_name: &str,
        receiver: JsWord,
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<JsWord, JsTrap> {
        match self.resolve_proxy_trap(oid, "get", Some((prop_name, false)), doc.as_deref_mut(), depth)? {
            ProxyTrapLookup::NotProxy => {
                let sym = self.syms.intern(prop_name);
                self.get_obj_class_method_prop(oid, sym, prop_name, doc)
            }
            ProxyTrapLookup::Trap { target, handler, trap } => {
                let kw = self.alloc_str(prop_name.to_string());
                self.call_word(trap, handler, &[target, kw, receiver], doc)
            }
            ProxyTrapLookup::Forward(target) => {
                self.get_prop_by_name_depth(target, prop_name, doc, depth.saturating_add(1))
            }
        }
    }

    pub(crate) fn proxy_set_prop_depth(
        &mut self,
        oid: u32,
        prop_name: &str,
        val: JsWord,
        receiver: JsWord,
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<bool, JsTrap> {
        match self.resolve_proxy_trap(oid, "set", Some((prop_name, true)), doc.as_deref_mut(), depth)? {
            ProxyTrapLookup::NotProxy => Ok(false),
            ProxyTrapLookup::Trap { target, handler, trap } => {
                let kw = self.alloc_str(prop_name.to_string());
                let res = self.call_word(trap, handler, &[target, kw, val, receiver], doc)?;
                Ok(self.is_truthy(res))
            }
            ProxyTrapLookup::Forward(target) => {
                if let Some(t_oid) = target.as_obj_id() {
                    if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&t_oid) {
                        return self.proxy_set_prop_depth(t_oid, prop_name, val, receiver, doc, depth.saturating_add(1));
                    }
                }
                self.set_obj_prop_name_doc(target, prop_name, val, doc)?;
                Ok(true)
            }
        }
    }

    pub(crate) fn proxy_delete_prop_depth(
        &mut self,
        oid: u32,
        prop_name: &str,
        depth: usize,
    ) -> Result<bool, JsTrap> {
        match self.resolve_proxy_trap(oid, "deleteProperty", Some((prop_name, true)), None, depth)? {
            ProxyTrapLookup::NotProxy => Ok(true),
            ProxyTrapLookup::Trap { target, handler, trap } => {
                let kw = self.alloc_str(prop_name.to_string());
                let res = self.call_word(trap, handler, &[target, kw], None)?;
                Ok(self.is_truthy(res))
            }
            ProxyTrapLookup::Forward(target) => self.delete_prop_name(target, prop_name),
        }
    }

    pub(crate) fn get_prop_ic(
        &mut self,
        obj: JsWord,
        proto_id: u32,
        site_idx: usize,
        optional: bool,
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if optional && obj.is_nullish() { return Ok(JsWord::UNDEFINED); }
        let (sym, ic) = self.protos.get(proto_id as usize)
            .and_then(|p| p.prop_sites.get(site_idx))
            .map(|s| (s.sym, s.ic))
            .ok_or_else(|| JsTrap::RuntimeError("bad prop site".to_string()))?;
        if let Some(eid) = obj.as_elem_id() {
            if !self.accessor_syms.contains(&sym.0) && self.get_elem_expando(eid, sym).is_none() {
                match self.syms.resolve(sym) {
                    "style" => return crate::webapi::webapi_cssom::make_or_get_css_style(self, eid, doc.as_deref()),
                    "textContent" | "innerText" => {
                        if let Some(d) = doc.as_deref() {
                            let id = eid as usize;
                            let s = d.comment_data(id).map_or_else(|| d.text_content(id), str::to_string);
                            return Ok(self.alloc_str(s));
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(oid) = obj.as_obj_id() {
            let prop_ref = self.syms.resolve(sym);
            if prop_ref == "cssText"
                && !self.accessor_oids.contains(&oid)
                && !self.proxy_targets.contains_key(&oid)
                && crate::webapi::webapi_cssom::is_css_style_obj(self, oid)
            {
                return Ok(crate::webapi::webapi_cssom::read_css_style_text(self, oid));
            }
            let is_special = matches!(prop_ref, "__proto__" | "constructor" | "prototype" | "cssText");
            if !is_special && !self.proxy_targets.contains_key(&oid) && !self.accessor_oids.contains(&oid) {
                if let Some(o) = self.objects.get(oid as usize) {
                    if let Some(ic_slot) = ic.lookup(o.shape.0) {
                        if let Some(&v) = o.slots.get(usize::from(ic_slot)) {
                            self.record_prop_ic_hit(proto_id, site_idx);
                            return Ok(v);
                        }
                    }
                    let shape = o.shape;
                    if let Some(slot) = self.shapes.lookup(shape, sym) {
                        let v = o.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED);
                        self.record_prop_ic_insert(proto_id, site_idx, shape.0, slot);
                        return Ok(v);
                    }
                }
            }
        }
        let prop_name = self.syms.resolve(sym).to_string();
        self.check_prop_read_guard(obj, &prop_name)?;
        if prop_name == "__proto__" {
            return self.resolve_dunder_proto_read(obj, doc.as_deref());
        }
        if prop_name == "prototype" {
            if let Some(proto_w) = self.resolve_proto_prop_mut(obj)? {
                return Ok(proto_w);
            }
        }
        if let Some(oid) = obj.as_obj_id() {
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&oid) {
                return self.proxy_get_prop_depth(oid, &prop_name, obj, doc, 0);
            }
            if self.accessor_syms.contains(&sym.0) {
                if let Some(v) = self.try_get_accessor_prop(obj, oid, sym, doc.as_deref_mut())? {
                    return Ok(v);
                }
            }
            let bypass_ic = self.accessor_oids.contains(&oid)
                || matches!(prop_name.as_str(), "__proto__" | "constructor" | "prototype" | "cssText");
            if let Some(o) = self.objects.get(oid as usize) {
                if !bypass_ic {
                    if let Some(ic_slot) = ic.lookup(o.shape.0) {
                        if let Some(&v) = o.slots.get(usize::from(ic_slot)) {
                            self.record_prop_ic_hit(proto_id, site_idx);
                            return Ok(v);
                        }
                    }
                }
                let shape = o.shape;
                if let Some(slot) = self.shapes.lookup(shape, sym) {
                    if !bypass_ic {
                        self.record_prop_ic_insert(proto_id, site_idx, shape.0, slot);
                    }
                    return Ok(self.objects.get(oid as usize)
                        .and_then(|ob| ob.slots.get(usize::from(slot)))
                        .copied()
                        .unwrap_or(JsWord::UNDEFINED));
                }
            }
            return self.get_obj_class_method_prop(oid, sym, &prop_name, doc);
        }
        self.get_non_obj_prop_unified(obj, sym, &prop_name, doc)
    }

    fn set_window_prop_inner(&mut self, sym: SymId, val: JsWord, check_const: bool) -> Result<(), JsTrap> {
        let name = self.syms.resolve(sym).to_string();
        self.check_prop_write_guard(JsWord::from_host(HostBuiltin::Window), &name)?;
        if is_forbidden_global(&name) { return Err(JsTrap::DynamicCodeForbidden); }
        if check_const && self.const_globals.contains(&sym) {
            return Err(JsTrap::TypeError(format!("cannot reassign const {name}")));
        }
        self.globals.insert(sym, val);
        Ok(())
    }

    pub(crate) fn set_window_prop(&mut self, sym: SymId, val: JsWord) -> Result<(), JsTrap> {
        self.set_window_prop_inner(sym, val, true)
    }

    pub(crate) fn set_window_explicit_prop(&mut self, sym: SymId, val: JsWord) -> Result<(), JsTrap> {
        self.set_window_prop_inner(sym, val, false)
    }

    fn set_elem_text_content_word(
        &mut self,
        eid: usize,
        val: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        let Some(d) = doc else {
            return Ok(());
        };
        if let Some(sid) = val.as_str_id() {
            let s = self.strings.get(sid as usize).map_or("", String::as_str);
            let _ = d.set_text_content_fast(eid, s);
        } else {
            let s = self.format_word(val);
            let _ = d.set_text_content_fast(eid, &s);
        }
        Ok(())
    }

    pub(crate) fn set_elem_prop(
        &mut self,
        eid: usize,
        prop: &str,
        val: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        #[derive(Clone, Copy)]
        enum ElemPropKind {
            TextContent,
            InnerHtml,
            Value,
            Attr(&'static str),
            NonNegNumExpando,
            IntAttrExpando(&'static str),
            BoolAttr(&'static str),
        }
        const DOM_PROP_TABLE: &[(&str, ElemPropKind)] = &[
            ("textContent", ElemPropKind::TextContent),
            ("innerHTML", ElemPropKind::InnerHtml),
            ("value", ElemPropKind::Value),
            ("id", ElemPropKind::Attr("id")),
            ("className", ElemPropKind::Attr("class")),
            ("src", ElemPropKind::Attr("src")),
            ("href", ElemPropKind::Attr("href")),
            ("type", ElemPropKind::Attr("type")),
            ("async", ElemPropKind::Attr("async")),
            ("defer", ElemPropKind::Attr("defer")),
            ("nonce", ElemPropKind::Attr("nonce")),
            ("crossOrigin", ElemPropKind::Attr("crossorigin")),
            ("rel", ElemPropKind::Attr("rel")),
            ("charset", ElemPropKind::Attr("charset")),
            ("title", ElemPropKind::Attr("title")),
            ("role", ElemPropKind::Attr("role")),
            ("name", ElemPropKind::Attr("name")),
            ("placeholder", ElemPropKind::Attr("placeholder")),
            ("alt", ElemPropKind::Attr("alt")),
            ("width", ElemPropKind::Attr("width")),
            ("height", ElemPropKind::Attr("height")),
            ("srcdoc", ElemPropKind::Attr("srcdoc")),
            ("sandbox", ElemPropKind::Attr("sandbox")),
            ("allow", ElemPropKind::Attr("allow")),
            ("frameBorder", ElemPropKind::Attr("frameborder")),
            ("scrolling", ElemPropKind::Attr("scrolling")),
            ("loading", ElemPropKind::Attr("loading")),
            ("referrerPolicy", ElemPropKind::Attr("referrerpolicy")),
            ("scrollLeft", ElemPropKind::NonNegNumExpando),
            ("scrollTop", ElemPropKind::NonNegNumExpando),
            ("tabIndex", ElemPropKind::IntAttrExpando("tabindex")),
            ("hidden", ElemPropKind::BoolAttr("hidden")),
            ("disabled", ElemPropKind::BoolAttr("disabled")),
            ("checked", ElemPropKind::BoolAttr("checked")),
            ("selected", ElemPropKind::BoolAttr("selected")),
        ];
        self.check_prop_write_guard_val(JsWord::from_elem_id(eid as u32), prop, val)?;
        if prop == "adoptedStyleSheets" {
            if let Some(d) = doc.as_deref_mut() {
                if d.is_shadow_root(eid) {
                    let sheets = crate::reg_intrinsics::reg_webapi::extract_adopted_sheet_texts(self, val)?;
                    d.set_shadow_adopted_stylesheets(eid, sheets);
                    let sym = self.syms.intern(prop);
                    let oid = self.ensure_elem_expando_oid(eid as u32)?;
                    return self.set_obj_slot_sym(oid, sym, val);
                }
            }
        }
        if matches!(prop, "data" | "nodeValue") {
            if let Some(d) = doc.as_deref_mut() {
                if d.is_comment(eid) {
                    let s = if val == JsWord::NULL { String::new() } else { self.format_word(val) };
                    let _ = d.set_comment_data(eid, &s);
                    return Ok(());
                }
                if matches!(d.node(eid).map(|n| &n.kind), Some(crate::html_dom::NodeKind::Text(_))) {
                    if val == JsWord::NULL {
                        let _ = d.set_text_content_fast(eid, "");
                    } else if let Some(sid) = val.as_str_id() {
                        let s = self.strings.get(sid as usize).map_or("", String::as_str);
                        let _ = d.set_text_content_fast(eid, s);
                    } else {
                        let s = self.format_word(val);
                        let _ = d.set_text_content_fast(eid, &s);
                    }
                    return Ok(());
                }
                if prop == "nodeValue" {
                    return Ok(());
                }
            }
        }
        if let Some(ev) = crate::html_dom::event_prop_to_type(prop) {
            self.listeners.retain(|b| !(b.node_id == eid && b.event == ev && !b.capture));
            let tag = if val.is_nullish() { None }
                else if val.as_func_id().is_some() || val.as_nat_id().is_some() {
                    self.listeners.push(crate::reg_vm::RegEventBinding {
                        node_id: eid,
                        event: ev.to_string(),
                        handler: val,
                        capture: false,
                        once: false,
                    });
                    Some("fn".to_string())
                } else { Some(self.format_word(val)) };
            if let Some(d) = doc {
                let _ = d.set_inline_event_handler(eid, prop, tag.as_deref());
            }
            return Ok(());
        }
        let sym = self.syms.intern(prop);
        let eid_u32 = eid as u32;
        let recv = JsWord::from_elem_id(eid_u32);
        if !self.accessors.is_empty() {
            if let Some(exp_oid) = self.elem_expandos.get(&eid_u32).copied() {
                if self.try_set_accessor_prop(recv, exp_oid, sym, val, doc.as_deref_mut())? {
                    return Ok(());
                }
            }
        }
        let check_ce_acc = !self.accessors.is_empty()
            || self.elem_expandos.contains_key(&eid_u32)
            || doc.as_deref().and_then(|d| d.element(eid)).is_some_and(|e| e.tag.contains('-'));
        if check_ce_acc && self.try_set_ce_elem_prop(recv, eid_u32, sym, prop, val, doc.as_deref_mut())? {
            return Ok(());
        }
        if let Some(&(_, kind)) = DOM_PROP_TABLE.iter().find(|&&(k, _)| k == prop) {
            match kind {
                ElemPropKind::TextContent => {
                    self.set_elem_text_content_word(eid, val, doc)?;
                }
                ElemPropKind::InnerHtml => {
                    let s = self.format_word(val);
                    if let Some(d) = doc { let _ = d.set_inner_html(eid, &s)?; }
                }
                ElemPropKind::Value => {
                    let s = self.format_word(val);
                    if let Some(d) = doc { let _ = d.set_value(eid, &s); }
                }
                ElemPropKind::Attr(attr) => {
                    let s = self.format_word(val);
                    if let Some(d) = doc.as_deref_mut() {
                        let _ = d.set_attr(eid, attr, &s);
                    }
                    if attr.eq_ignore_ascii_case("src") {
                        crate::webapi::webapi_media::on_media_src_assigned(self, eid, &s, doc)?;
                    }
                }
                ElemPropKind::NonNegNumExpando => {
                    let n = self.to_num(val);
                    let norm = if n.is_nan() { 0.0 } else { n.max(0.0) };
                    let oid = self.ensure_elem_expando_oid(eid_u32)?;
                    self.set_obj_slot_sym(oid, sym, JsWord::from_num(norm))?;
                }
                ElemPropKind::IntAttrExpando(attr) => {
                    let n = self.to_num(val);
                    let iv = if n.is_finite() { n.trunc() } else { 0.0 };
                    let oid = self.ensure_elem_expando_oid(eid_u32)?;
                    self.set_obj_slot_sym(oid, sym, JsWord::from_num(iv))?;
                    if let Some(d) = doc.as_deref_mut() {
                        let _ = d.set_attr(eid, attr, &format!("{}", iv as i64));
                    }
                }
                ElemPropKind::BoolAttr(attr) => {
                    let b = self.is_truthy(val);
                    if let Some(d) = doc.as_deref_mut() {
                        if b { let _ = d.set_attr(eid, attr, ""); }
                        else { let _ = d.remove_attr(eid, attr); }
                    }
                }
            }
            return Ok(());
        }
        let oid = self.ensure_elem_expando_oid(eid_u32)?;
        self.set_obj_slot_sym(oid, sym, val)
    }

    fn set_arr_length(&mut self, aid: u32, val: JsWord) -> Result<(), JsTrap> {
        let raw = self.to_num(val);
        if !raw.is_finite() || raw < 0.0 || raw.fract() != 0.0 || raw > (u32::MAX as f64) {
            return Err(JsTrap::TypeError("Invalid array length".to_string()));
        }
        let n = raw as usize;
        let cap = self.policy.max_heap_objects.saturating_mul(16).min(1_048_576);
        let Some(arr) = self.arrays.get_mut(aid as usize) else {
            return Ok(());
        };
        if n < arr.len() {
            arr.truncate(n);
        } else if n > arr.len() {
            if n > cap {
                return Err(JsTrap::HeapLimitExceeded);
            }
            arr.resize(n, JsWord::UNDEFINED);
        }
        Ok(())
    }

    fn handle_container_prop_write(&mut self, obj: JsWord, name: &str, val: JsWord) -> Result<bool, JsTrap> {
        if let Some(aid) = obj.as_arr_id() {
            if name == "length" {
                self.set_arr_length(aid, val)?;
                return Ok(true);
            }
        }
        if (obj.as_u8a_id().is_some() && name == "length")
            || ((obj.as_set_id().is_some() || obj.as_map_id().is_some()) && name == "size")
        {
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn set_prop_ic(
        &mut self,
        obj: JsWord,
        val: JsWord,
        proto_id: u32,
        site_idx: usize,
        mut doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        let (sym, ic) = self.protos.get(proto_id as usize)
            .and_then(|p| p.prop_sites.get(site_idx))
            .map(|s| (s.sym, s.ic))
            .ok_or_else(|| JsTrap::RuntimeError("bad prop site".to_string()))?;
        if let Some(eid) = obj.as_elem_id() {
            let prop_ref = self.syms.resolve(sym);
            if prop_ref == "__proto__" {
                if self.try_write_user_ctor_super_proto(obj, val)? {
                    return Ok(());
                }
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            if prop_ref == "prototype" {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            if prop_ref == "textContent" {
                return self.set_elem_text_content_word(eid as usize, val, doc);
            }
            let prop = prop_ref.to_string();
            return self.set_elem_prop(eid as usize, &prop, val, doc);
        }
        if let Some(oid) = obj.as_obj_id() {
            let prop_ref = self.syms.resolve(sym);
            if !matches!(prop_ref, "__proto__" | "prototype" | "constructor")
                && !self.proxy_targets.contains_key(&oid)
                && !self.accessor_oids.contains(&oid)
                && !self.non_writable_oids.contains(&oid)
            {
                if let Some(o) = self.objects.get(oid as usize) {
                    if o.proto_tier == ProtoTier::UserCtor {
                        if o.class_id.is_some() && o.class_id == self.css_style_class_id {
                            let _ = crate::webapi::webapi_cssom::try_set_css_style_prop(self, oid, sym, val, doc)?;
                            return Ok(());
                        }
                        if o.frozen {
                            return Ok(());
                        }
                        let (shape, proto, class_id, sealed, non_extensible, alloc_site) = (
                            o.shape, o.proto, o.class_id, o.sealed, o.non_extensible, o.alloc_site,
                        );
                        let no_class_setter = (class_id.is_none() && proto.is_none())
                            || !self.accessor_syms.contains(&sym.0);
                        if no_class_setter && prop_ref != "cssText" {
                            if let Some(ic_slot) = ic.lookup(shape.0) {
                                if let Some(slot) = self.objects.get_mut(oid as usize).and_then(|ob| ob.slots.get_mut(usize::from(ic_slot))) {
                                    *slot = val;
                                    self.record_prop_ic_hit(proto_id, site_idx);
                                    return Ok(());
                                }
                            }
                        }
                        if let Some(slot_idx) = self.shapes.lookup(shape, sym) {
                            if no_class_setter {
                                if let Some(slot) = self.objects.get_mut(oid as usize).and_then(|ob| ob.slots.get_mut(usize::from(slot_idx))) {
                                    *slot = val;
                                }
                                self.record_prop_ic_insert(proto_id, site_idx, shape.0, slot_idx);
                                return Ok(());
                            }
                        } else if !sealed
                            && !non_extensible
                            && !self.accessor_syms.contains(&sym.0)
                            && !self.non_writable_syms.contains(&sym.0)
                            && (proto.is_none() || self.proxy_targets.is_empty() || self.find_proto_proxy(oid).is_none())
                        {
                            let (next_shape, slot_idx) = self.shapes.transition(shape, sym, &self.syms)?;
                            if let Some(ob) = self.objects.get_mut(oid as usize) {
                                ob.shape = next_shape;
                                let idx = usize::from(slot_idx);
                                if idx == ob.slots.len() { ob.slots.push(val); }
                                else if let Some(s) = ob.slots.get_mut(idx) { *s = val; }
                            }
                            self.record_prop_ic_insert(proto_id, site_idx, next_shape.0, slot_idx);
                            self.record_alloc_site_shape(alloc_site, next_shape);
                            return Ok(());
                        }
                    }
                }
            }
        }
        let prop = self.syms.resolve(sym).to_string();
        self.check_prop_write_guard_val(obj, &prop, val)?;
        if prop == "__proto__" && self.try_write_user_ctor_super_proto(obj, val)? {
            return Ok(());
        }
        if prop == "prototype" && self.write_user_ctor_prototype(obj, val)? {
            return Ok(());
        }
        if obj.as_host() == Some(HostBuiltin::Window) {
            return self.set_window_explicit_prop(sym, val);
        }
        let Some(oid) = obj.as_obj_id() else {
            if self.handle_container_prop_write(obj, &prop, val)? { return Ok(()); }
            if crate::reg_intrinsics::set_non_obj_prop(self, obj, sym, val, doc.as_deref_mut())? { return Ok(()); }
            if let Some(cid) = obj.as_class_id() {
                let ssym = self.syms.intern(&format!("{PREFIX_SET}{prop}"));
                if let Some(crate::reg_vm_call::ClassStaticLookup::Method(pid)) = self.lookup_class_static_prop(cid, ssym) {
                    let _ = self.exec_class_frame(pid, obj, &[val], doc)?;
                    return Ok(());
                }
            }
            if self.accessor_syms.contains(&sym.0) {
                if let Some(oid) = self.get_callable_props_oid(obj) {
                    if self.try_set_accessor_prop(obj, oid, sym, val, doc.as_deref_mut())? {
                        return Ok(());
                    }
                }
            }
            if let Some(oid) = self.ensure_callable_props_oid(obj)? {
                return self.set_obj_slot_sym(oid, sym, val);
            }
            return Err(JsTrap::TypeError("cannot set property on non-object".to_string()));
        };
        if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&oid) {
            let _ = self.proxy_set_prop_depth(oid, &prop, val, obj, doc, 0)?;
            return Ok(());
        }
        self.check_proto_write_policy(oid, &prop, Some(val))?;
        if self.accessor_syms.contains(&sym.0) {
            if self.try_set_accessor_prop(obj, oid, sym, val, doc.as_deref_mut())? {
                return Ok(());
            }
        }
        if self.accessor_syms.contains(&sym.0)
            && self.try_call_class_setter(obj, oid, &prop, val, doc.as_deref_mut())?
        {
            return Ok(());
        }
        if !self.proxy_targets.is_empty()
            && self.objects.get(oid as usize).is_some_and(|o| self.shapes.lookup(o.shape, sym).is_none())
        {
            if let Some(poid) = self.find_proto_proxy(oid) {
                let _ = self.proxy_set_prop_depth(poid, &prop, val, obj, doc, 0)?;
                return Ok(());
            }
        }
        let readonly = !self.is_prop_writable(oid, sym);
        if let Some(o) = self.objects.get_mut(oid as usize) {
            if o.frozen || readonly { return Ok(()); }
            if !self.accessor_oids.contains(&oid)
                && !self.non_writable_oids.contains(&oid)
                && (o.class_id.is_none() && o.proto.is_none() || !self.accessor_syms.contains(&sym.0))
                && (o.class_id.is_none() || o.class_id != self.css_style_class_id)
                && !matches!(prop.as_str(), "__proto__" | "prototype" | "constructor" | "cssText")
            {
                if let Some(ic_slot) = ic.lookup(o.shape.0) {
                    if let Some(slot) = o.slots.get_mut(usize::from(ic_slot)) {
                        *slot = val;
                        self.record_prop_ic_hit(proto_id, site_idx);
                        return Ok(());
                    }
                }
            }
            if (o.sealed || o.non_extensible) && self.shapes.lookup(o.shape, sym).is_none() {
                return Ok(());
            }
        }
        let (shape, alloc_site) = self.objects.get(oid as usize).map_or((self.shapes.empty_shape(), 0), |o| (o.shape, o.alloc_site));
        let (next_shape, slot_idx) = self.shapes.transition(shape, sym, &self.syms)?;
        if let Some(o) = self.objects.get_mut(oid as usize) {
            o.shape = next_shape;
            let idx = usize::from(slot_idx);
            if idx == o.slots.len() { o.slots.push(val); }
            else if let Some(s) = o.slots.get_mut(idx) { *s = val; }
        }
        if !matches!(prop.as_str(), "__proto__" | "prototype" | "constructor" | "cssText")
            && !crate::webapi::webapi_cssom::is_css_style_obj(self, oid)
        {
            self.record_prop_ic_insert(proto_id, site_idx, next_shape.0, slot_idx);
        }
        self.record_alloc_site_shape(alloc_site, next_shape);
        Ok(())
    }

    pub(crate) fn set_obj_prop_name(&mut self, obj: JsWord, name: &str, val: JsWord) -> Result<(), JsTrap> {
        self.set_obj_prop_name_doc(obj, name, val, None)
    }

    pub(crate) fn set_obj_prop_name_doc(
        &mut self,
        obj: JsWord,
        name: &str,
        val: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        self.check_prop_write_guard_val(obj, name, val)?;
        if name == "__proto__" && self.try_write_user_ctor_super_proto(obj, val)? {
            return Ok(());
        }
        if name == "prototype" && self.write_user_ctor_prototype(obj, val)? {
            return Ok(());
        }
        if obj.as_host() == Some(HostBuiltin::Window) {
            let sym = self.syms.intern(name);
            return self.set_window_explicit_prop(sym, val);
        }
        if let Some(eid) = obj.as_elem_id() {
            return self.set_elem_prop(eid as usize, name, val, doc);
        }
        if self.handle_container_prop_write(obj, name, val)? {
            return Ok(());
        }
        if let Some(oid) = obj.as_obj_id() {
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&oid) {
                let _ = self.proxy_set_prop_depth(oid, name, val, obj, doc, 0)?;
                return Ok(());
            }
        }
        let Some(oid) = (if let Some(id) = obj.as_obj_id() { Some(id) } else { self.ensure_callable_props_oid(obj)? }) else {
            return Ok(());
        };
        self.check_proto_write_policy(oid, name, Some(val))?;
        let sym = self.syms.intern(name);
        if self.accessor_syms.contains(&sym.0) {
            if self.try_set_accessor_prop(obj, oid, sym, val, doc.as_deref_mut())? {
                return Ok(());
            }
        }
        if crate::webapi::webapi_cssom::try_set_css_style_prop(self, oid, sym, val, doc.as_deref_mut())? {
            return Ok(());
        }
        if self.try_call_class_setter(obj, oid, name, val, doc.as_deref_mut())? {
            return Ok(());
        }
        if !self.proxy_targets.is_empty()
            && self.objects.get(oid as usize).is_some_and(|o| self.shapes.lookup(o.shape, sym).is_none())
        {
            if let Some(poid) = self.find_proto_proxy(oid) {
                let _ = self.proxy_set_prop_depth(poid, name, val, obj, doc, 0)?;
                return Ok(());
            }
        }
        self.set_obj_slot_sym(oid, sym, val)
    }

    fn find_proto_proxy(&self, oid: u32) -> Option<u32> {
        let mut cur = self.objects.get(oid as usize).and_then(|o| o.proto);
        for _ in 0..16 {
            let poid = cur?;
            if self.proxy_targets.contains_key(&poid) {
                return Some(poid);
            }
            cur = self.objects.get(poid as usize).and_then(|o| o.proto);
        }
        None
    }

    fn try_call_class_setter(
        &mut self,
        obj: JsWord,
        oid: u32,
        name: &str,
        val: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<bool, JsTrap> {
        let mut buf = [0u8; 128];
        let pfx = PREFIX_SET.as_bytes();
        let nbytes = name.as_bytes();
        let ssym = if pfx.len() + nbytes.len() <= buf.len() {
            buf[..pfx.len()].copy_from_slice(pfx);
            buf[pfx.len()..pfx.len() + nbytes.len()].copy_from_slice(nbytes);
            let key = std::str::from_utf8(&buf[..pfx.len() + nbytes.len()]).unwrap_or("");
            let Some(id) = self.syms.get(key) else {
                return Ok(false);
            };
            id
        } else {
            let Some(id) = self.syms.get(&format!("{PREFIX_SET}{name}")) else {
                return Ok(false);
            };
            id
        };
        let setter_pid = self.objects.get(oid as usize)
            .and_then(|o| o.class_id)
            .and_then(|cid| self.lookup_class_method(cid, ssym))
            .or_else(|| self.user_proto_method_pid(oid, ssym))
            .or_else(|| {
                let mut cur = self.objects.get(oid as usize).and_then(|o| o.proto);
                for _ in 0..16 {
                    let poid = cur?;
                    let po = self.objects.get(poid as usize)?;
                    if let Some(pid) = po.class_id.and_then(|cid| self.lookup_class_method(cid, ssym))
                        .or_else(|| self.user_proto_method_pid(poid, ssym))
                    {
                        return Some(pid);
                    }
                    cur = po.proto;
                }
                None
            });
        if let Some(pid) = setter_pid {
            let _ = self.exec_class_frame(pid, obj, &[val], doc)?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn delete_prop_name(&mut self, obj: JsWord, name: &str) -> Result<bool, JsTrap> {
        self.check_prop_write_guard(obj, name)?;
        if let Some(oid) = obj.as_obj_id() {
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&oid) {
                return self.proxy_delete_prop_depth(oid, name, 0);
            }
        }
        if obj.as_host() == Some(HostBuiltin::Window) {
            if is_forbidden_global(name) {
                return Err(JsTrap::DynamicCodeForbidden);
            }
            if let Some(sym) = self.syms.get(name) {
                if self.const_globals.contains(&sym) {
                    return Ok(false);
                }
                self.globals.remove(&sym);
            }
            return Ok(true);
        }
        if let Some(aid) = obj.as_arr_id() {
            if name == "length" {
                return Ok(false);
            }
            if let Ok(idx) = name.parse::<usize>() {
                if let Some(arr) = self.arrays.get_mut(aid as usize) {
                    if let Some(slot) = arr.get_mut(idx) {
                        *slot = JsWord::UNDEFINED;
                    }
                }
                return Ok(true);
            }
        }
        let target_oid = obj
            .as_obj_id()
            .or_else(|| self.get_callable_props_oid(obj))
            .or_else(|| obj.as_elem_id().and_then(|eid| self.elem_expandos.get(&eid).copied()));
        if let Some(oid) = target_oid {
            let Some(sym) = self.syms.get(name) else {
                return Ok(true);
            };
            let Some(o) = self.objects.get(oid as usize) else {
                return Ok(true);
            };
            let tier = o.proto_tier;
            let locked_delete = o.frozen || o.sealed;
            let cur_shape = o.shape;
            if tier == ProtoTier::PrimordialCore {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            if tier == ProtoTier::WebIdlIface && self.get_builtin_proto_method_mut(oid, name)?.is_some() {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            if locked_delete {
                return Ok(false);
            }
            if !self.accessors.is_empty() {
                self.clear_accessor(oid, sym);
            }
            if self.shapes.lookup(cur_shape, sym).is_none() {
                return Ok(true);
            }
            let Some(o) = self.objects.get(oid as usize) else {
                return Ok(true);
            };
            let kept: Vec<(SymId, JsWord)> = self
                .shapes
                .prop_syms(o.shape)
                .iter()
                .enumerate()
                .filter(|(_, &k)| k != sym)
                .map(|(idx, &k)| (k, o.slots.get(idx).copied().unwrap_or(JsWord::UNDEFINED)))
                .collect();
            let mut new_shape = self.shapes.empty_shape();
            let mut new_slots = Vec::with_capacity(kept.len());
            for (k, v) in kept {
                let (next_shape, slot_idx) = self.shapes.transition(new_shape, k, &self.syms)?;
                new_shape = next_shape;
                let idx = usize::from(slot_idx);
                if idx == new_slots.len() {
                    new_slots.push(v);
                } else if let Some(slot) = new_slots.get_mut(idx) {
                    *slot = v;
                }
            }
            if let Some(o_mut) = self.objects.get_mut(oid as usize) {
                o_mut.shape = new_shape;
                o_mut.slots = new_slots;
            }
            return Ok(true);
        }
        if let Some(aid) = obj.as_arr_id() {
            if let Ok(idx) = name.parse::<usize>() {
                if let Some(arr) = self.arrays.get_mut(aid as usize) {
                    if let Some(slot) = arr.get_mut(idx) {
                        *slot = JsWord::UNDEFINED;
                    }
                }
            }
            return Ok(true);
        }
        Ok(true)
    }

    pub(crate) fn init_regexp_obj(
        &mut self,
        obj: JsWord,
        pattern: &str,
        flags: &str,
    ) -> Result<JsWord, JsTrap> {
        let oid = obj.as_obj_id().unwrap_or(0);
        let src_w = self.alloc_str(pattern.to_string());
        let flg_w = self.alloc_str(flags.to_string());
        let test_w = self.alloc_native(NativeFn::RegExpTest(oid))?;
        let exec_w = self.alloc_native(NativeFn::RegExpExec(oid))?;
        self.set_obj_prop_name(obj, "source", src_w)?;
        self.set_obj_prop_name(obj, "flags", flg_w)?;
        self.set_obj_prop_name(obj, "global", JsWord::from_bool(flags.contains('g')))?;
        self.set_obj_prop_name(obj, "ignoreCase", JsWord::from_bool(flags.contains('i')))?;
        self.set_obj_prop_name(obj, "multiline", JsWord::from_bool(flags.contains('m')))?;
        self.set_obj_prop_name(obj, "dotAll", JsWord::from_bool(flags.contains('s')))?;
        self.set_obj_prop_name(obj, "sticky", JsWord::from_bool(flags.contains('y')))?;
        self.set_obj_prop_name(obj, "unicode", JsWord::from_bool(flags.contains('u')))?;
        self.set_obj_prop_name(obj, "hasIndices", JsWord::from_bool(flags.contains('d')))?;
        self.set_obj_prop_name(obj, "lastIndex", JsWord::from_int(0))?;
        self.set_obj_prop_name(obj, "test", test_w)?;
        self.set_obj_prop_name(obj, "exec", exec_w)?;
        Ok(obj)
    }

    pub(crate) fn alloc_ctor_instance(&mut self, ctor_name: &str) -> Result<JsWord, JsTrap> {
        let ctor = self.syms.get(ctor_name).and_then(|s| self.globals.get(&s).copied());
        let proto_oid = match ctor {
            Some(c) => self.resolve_proto_prop_mut(c)?.and_then(|w| w.as_obj_id()),
            None => None,
        };
        self.alloc_obj_with_proto(None, proto_oid, false, false)
    }

    pub(crate) fn alloc_regexp(&mut self, pattern: &str, flags: &str) -> Result<JsWord, JsTrap> {
        let obj = self.alloc_ctor_instance("RegExp")?;
        self.init_regexp_obj(obj, pattern, flags)
    }
}

pub(crate) enum ProxyTrapLookup {
    NotProxy,
    Trap { target: JsWord, handler: JsWord, trap: JsWord },
    Forward(JsWord),
}

#[derive(Clone, Debug)]
enum ReClassItem {
    Single(char),
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
}

#[derive(Clone, Debug)]
enum ReOp {
    Char(char),
    Any,
    Class { negated: bool, items: Vec<ReClassItem> },
    AnchorStart,
    AnchorEnd,
    WordBound(bool),
    Split(usize, usize),
    Jump(usize),
    SaveStart(usize),
    SaveEnd(usize),
    Mark(usize),
    CheckProgress(usize),
    Lookahead { positive: bool, ops: Vec<ReOp>, num_marks: usize },
    Match,
}

#[derive(Clone, Copy)]
struct ReFlags {
    ignore_case: bool,
    multiline: bool,
    dot_all: bool,
}

struct ReCompiler {
    chars: Vec<char>,
    pos: usize,
    num_groups: usize,
    num_marks: usize,
    depth: usize,
    group_names: Vec<(String, usize)>,
}

impl ReCompiler {
    fn new(pattern: &str) -> Self {
        Self {
            chars: pattern.chars().collect(),
            pos: 0,
            num_groups: 0,
            num_marks: 0,
            depth: 0,
            group_names: Vec::new(),
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.chars.get(self.pos).copied()?;
        self.pos = self.pos.saturating_add(1);
        Some(ch)
    }

    fn compile(&mut self) -> Option<(Vec<ReOp>, usize, usize)> {
        let mut ops = self.parse_alt()?;
        if ops.len() >= REGEX_MAX_OPS {
            return None;
        }
        ops.push(ReOp::Match);
        Some((ops, self.num_groups, self.num_marks))
    }

    fn parse_alt(&mut self) -> Option<Vec<ReOp>> {
        if self.depth > REGEX_MAX_DEPTH {
            return None;
        }
        self.depth = self.depth.saturating_add(1);
        let mut branches = Vec::new();
        branches.push(self.parse_seq()?);
        while self.peek() == Some('|') {
            self.bump();
            branches.push(self.parse_seq()?);
        }
        self.depth = self.depth.saturating_sub(1);
        if branches.len() == 1 {
            return branches.pop();
        }
        let mut out = Vec::new();
        let mut iter = branches.into_iter().rev();
        if let Some(last) = iter.next() {
            out = last;
        }
        for branch in iter {
            let mut combined = Vec::with_capacity(branch.len().saturating_add(out.len()).saturating_add(2));
            let b_start = 1usize;
            let o_start = branch.len().saturating_add(2);
            combined.push(ReOp::Split(b_start, o_start));
            append_shifted(&mut combined, &branch, b_start);
            let end_pc = o_start.saturating_add(out.len());
            combined.push(ReOp::Jump(end_pc));
            append_shifted(&mut combined, &out, o_start);
            if combined.len() > REGEX_MAX_OPS {
                return None;
            }
            out = combined;
        }
        Some(out)
    }

    fn parse_seq(&mut self) -> Option<Vec<ReOp>> {
        let mut out = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ')' || ch == '|' {
                break;
            }
            let atom = self.parse_atom()?;
            let quantified = self.apply_quantifier(atom)?;
            let base = out.len();
            append_shifted(&mut out, &quantified, base);
            if out.len() > REGEX_MAX_OPS {
                return None;
            }
        }
        Some(out)
    }

    fn parse_atom(&mut self) -> Option<Vec<ReOp>> {
        let ch = self.bump()?;
        match ch {
            '^' => Some(vec![ReOp::AnchorStart]),
            '$' => Some(vec![ReOp::AnchorEnd]),
            '.' => Some(vec![ReOp::Any]),
            '[' => self.parse_class(),
            '\\' => self.parse_escape(),
            '(' => self.parse_group(),
            _ => Some(vec![ReOp::Char(ch)]),
        }
    }

    fn parse_group(&mut self) -> Option<Vec<ReOp>> {
        if self.peek() == Some('?') {
            self.bump();
            match self.bump() {
                Some(':') => {
                    let inner = self.parse_alt()?;
                    if self.peek() == Some(')') { self.bump(); }
                    return Some(inner);
                }
                Some('=') | Some('!') => {
                    let prev = self.chars.get(self.pos.saturating_sub(1)).copied();
                    let positive = prev == Some('=');
                    let saved_marks = self.num_marks;
                    self.num_marks = 0;
                    let mut inner = self.parse_alt()?;
                    let sub_marks = self.num_marks;
                    self.num_marks = saved_marks;
                    if self.peek() == Some(')') { self.bump(); }
                    inner.push(ReOp::Match);
                    return Some(vec![ReOp::Lookahead { positive, ops: inner, num_marks: sub_marks }]);
                }
                Some('<') => {
                    if matches!(self.peek(), Some('=') | Some('!')) {
                        let _ = self.bump();
                        let inner = self.parse_alt()?;
                        if self.peek() == Some(')') { self.bump(); }
                        return Some(inner);
                    }
                    let mut name = String::new();
                    while let Some(c) = self.peek() {
                        if c == '>' {
                            self.bump();
                            break;
                        }
                        if c == ')' {
                            break;
                        }
                        name.push(c);
                        self.bump();
                    }
                    let gidx = self.num_groups;
                    self.num_groups = self.num_groups.saturating_add(1);
                    if !name.is_empty() {
                        self.group_names.push((name, gidx));
                    }
                    let inner = self.parse_alt()?;
                    if self.peek() == Some(')') { self.bump(); }
                    let mut out = Vec::with_capacity(inner.len().saturating_add(2));
                    out.push(ReOp::SaveStart(gidx));
                    append_shifted(&mut out, &inner, 1);
                    out.push(ReOp::SaveEnd(gidx));
                    return Some(out);
                }
                _ => {
                    let inner = self.parse_alt()?;
                    if self.peek() == Some(')') { self.bump(); }
                    return Some(inner);
                }
            }
        }
        let gidx = self.num_groups;
        self.num_groups = self.num_groups.saturating_add(1);
        let inner = self.parse_alt()?;
        if self.peek() == Some(')') {
            self.bump();
        }
        let mut out = Vec::with_capacity(inner.len().saturating_add(2));
        out.push(ReOp::SaveStart(gidx));
        append_shifted(&mut out, &inner, 1);
        out.push(ReOp::SaveEnd(gidx));
        Some(out)
    }

    fn parse_escape(&mut self) -> Option<Vec<ReOp>> {
        let ch = self.bump()?;
        match ch {
            'd' => Some(vec![ReOp::Class { negated: false, items: vec![ReClassItem::Digit(false)] }]),
            'D' => Some(vec![ReOp::Class { negated: false, items: vec![ReClassItem::Digit(true)] }]),
            'w' => Some(vec![ReOp::Class { negated: false, items: vec![ReClassItem::Word(false)] }]),
            'W' => Some(vec![ReOp::Class { negated: false, items: vec![ReClassItem::Word(true)] }]),
            's' => Some(vec![ReOp::Class { negated: false, items: vec![ReClassItem::Space(false)] }]),
            'S' => Some(vec![ReOp::Class { negated: false, items: vec![ReClassItem::Space(true)] }]),
            'b' => Some(vec![ReOp::WordBound(true)]),
            'B' => Some(vec![ReOp::WordBound(false)]),
            'n' => Some(vec![ReOp::Char('\n')]),
            'r' => Some(vec![ReOp::Char('\r')]),
            't' => Some(vec![ReOp::Char('\t')]),
            'f' => Some(vec![ReOp::Char('\x0C')]),
            'v' => Some(vec![ReOp::Char('\x0B')]),
            '0' => Some(vec![ReOp::Char('\0')]),
            'x' => Some(vec![ReOp::Char(self.read_hex(2).unwrap_or('x'))]),
            'u' => Some(vec![ReOp::Char(self.read_hex(4).unwrap_or('u'))]),
            other => Some(vec![ReOp::Char(other)]),
        }
    }

    fn read_hex(&mut self, count: usize) -> Option<char> {
        let save = self.pos;
        let mut val: u32 = 0;
        for _ in 0..count {
            let d = self.bump()?.to_digit(16)?;
            val = val.saturating_mul(16).saturating_add(d);
        }
        char::from_u32(val).or_else(|| {
            self.pos = save;
            None
        })
    }

    fn parse_class_atom(&mut self) -> Option<ReClassItem> {
        let ch = self.bump()?;
        if ch != '\\' {
            return Some(ReClassItem::Single(ch));
        }
        let esc = self.bump()?;
        match esc {
            'd' => Some(ReClassItem::Digit(false)),
            'D' => Some(ReClassItem::Digit(true)),
            'w' => Some(ReClassItem::Word(false)),
            'W' => Some(ReClassItem::Word(true)),
            's' => Some(ReClassItem::Space(false)),
            'S' => Some(ReClassItem::Space(true)),
            'n' => Some(ReClassItem::Single('\n')),
            'r' => Some(ReClassItem::Single('\r')),
            't' => Some(ReClassItem::Single('\t')),
            'f' => Some(ReClassItem::Single('\x0C')),
            'v' => Some(ReClassItem::Single('\x0B')),
            '0' => Some(ReClassItem::Single('\0')),
            'x' => Some(ReClassItem::Single(self.read_hex(2).unwrap_or('x'))),
            'u' => Some(ReClassItem::Single(self.read_hex(4).unwrap_or('u'))),
            other => Some(ReClassItem::Single(other)),
        }
    }

    fn parse_class(&mut self) -> Option<Vec<ReOp>> {
        let negated = if self.peek() == Some('^') {
            self.bump();
            true
        } else {
            false
        };
        let mut items = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ']' && !items.is_empty() {
                self.bump();
                break;
            }
            if ch == ']' {
                self.bump();
                break;
            }
            let first = self.parse_class_atom()?;
            if self.peek() == Some('-') && self.chars.get(self.pos.saturating_add(1)) != Some(&']') {
                if let ReClassItem::Single(lo) = first {
                    self.bump();
                    if let Some(ReClassItem::Single(hi)) = self.parse_class_atom() {
                        items.push(ReClassItem::Range(lo, hi));
                        continue;
                    }
                    items.push(ReClassItem::Single(lo));
                    items.push(ReClassItem::Single('-'));
                    continue;
                }
            }
            items.push(first);
        }
        Some(vec![ReOp::Class { negated, items }])
    }

    fn parse_brace_quant(&mut self) -> Option<(usize, Option<usize>)> {
        let save = self.pos;
        if self.bump() != Some('{') {
            self.pos = save;
            return None;
        }
        let mut min_val: usize = 0;
        let mut has_min = false;
        while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) {
            has_min = true;
            min_val = min_val.saturating_mul(10).saturating_add(d as usize);
            self.bump();
        }
        if !has_min {
            self.pos = save;
            return None;
        }
        if self.peek() == Some('}') {
            self.bump();
            return Some((min_val, Some(min_val)));
        }
        if self.peek() != Some(',') {
            self.pos = save;
            return None;
        }
        self.bump();
        if self.peek() == Some('}') {
            self.bump();
            return Some((min_val, None));
        }
        let mut max_val: usize = 0;
        let mut has_max = false;
        while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) {
            has_max = true;
            max_val = max_val.saturating_mul(10).saturating_add(d as usize);
            self.bump();
        }
        if has_max && self.peek() == Some('}') {
            self.bump();
            return Some((min_val, Some(max_val)));
        }
        self.pos = save;
        None
    }

    fn apply_quantifier(&mut self, atom: Vec<ReOp>) -> Option<Vec<ReOp>> {
        let (min, max) = match self.peek() {
            Some('*') => { self.bump(); (0usize, None) }
            Some('+') => { self.bump(); (1usize, None) }
            Some('?') => { self.bump(); (0usize, Some(1)) }
            Some('{') => match self.parse_brace_quant() {
                Some(q) => q,
                None => return Some(atom),
            },
            _ => return Some(atom),
        };
        let lazy = if self.peek() == Some('?') {
            self.bump();
            true
        } else {
            false
        };
        if atom.is_empty() {
            return Some(atom);
        }
        let min_capped = min.min(REGEX_MAX_UNROLL);
        let mut out = Vec::new();
        for _ in 0..min_capped {
            let base = out.len();
            append_shifted(&mut out, &atom, base);
            if out.len() > REGEX_MAX_OPS {
                return None;
            }
        }
        match max {
            Some(mx) => {
                let extra = mx.saturating_sub(min_capped).min(REGEX_MAX_UNROLL);
                let step = atom.len().saturating_add(1);
                let after_extra = out.len().saturating_add(extra.saturating_mul(step));
                for _ in 0..extra {
                    let body_pc = out.len().saturating_add(1);
                    if lazy {
                        out.push(ReOp::Split(after_extra, body_pc));
                    } else {
                        out.push(ReOp::Split(body_pc, after_extra));
                    }
                    append_shifted(&mut out, &atom, body_pc);
                    if out.len() > REGEX_MAX_OPS {
                        return None;
                    }
                }
            }
            None => {
                let mark_id = self.num_marks;
                self.num_marks = self.num_marks.saturating_add(1);
                let split_pc = out.len();
                let body_pc = split_pc.saturating_add(1);
                let after_body = body_pc.saturating_add(1).saturating_add(atom.len());
                let exit_pc = after_body.saturating_add(2);
                if lazy {
                    out.push(ReOp::Split(exit_pc, body_pc));
                } else {
                    out.push(ReOp::Split(body_pc, exit_pc));
                }
                out.push(ReOp::Mark(mark_id));
                append_shifted(&mut out, &atom, body_pc.saturating_add(1));
                out.push(ReOp::CheckProgress(mark_id));
                out.push(ReOp::Jump(split_pc));
            }
        }
        Some(out)
    }
}

fn append_shifted(dst: &mut Vec<ReOp>, src: &[ReOp], offset: usize) {
    for op in src {
        let shifted = match op {
            ReOp::Split(a, b) => ReOp::Split(a.saturating_add(offset), b.saturating_add(offset)),
            ReOp::Jump(a) => ReOp::Jump(a.saturating_add(offset)),
            other => other.clone(),
        };
        dst.push(shifted);
    }
}

fn is_word_ch(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn ch_eq(a: char, b: char, icase: bool) -> bool {
    if !icase {
        a == b
    } else if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(&b)
    } else {
        a.to_lowercase().eq(b.to_lowercase())
    }
}

fn match_class_item(c: char, item: &ReClassItem, icase: bool) -> bool {
    match *item {
        ReClassItem::Single(t) => ch_eq(c, t, icase),
        ReClassItem::Range(lo, hi) => {
            if !icase {
                c >= lo && c <= hi
            } else {
                let cl = c.to_ascii_lowercase();
                let ll = lo.to_ascii_lowercase();
                let hl = hi.to_ascii_lowercase();
                (c >= lo && c <= hi) || (cl >= ll && cl <= hl)
            }
        }
        ReClassItem::Digit(neg) => c.is_ascii_digit() ^ neg,
        ReClassItem::Word(neg) => is_word_ch(c) ^ neg,
        ReClassItem::Space(neg) => c.is_whitespace() ^ neg,
    }
}

struct ReFrame<'a> {
    ops: &'a [ReOp],
    positive: bool,
    stack_base: usize,
    pc: usize,
    pos: usize,
    num_marks: usize,
}

struct ReSaved {
    pc: usize,
    pos: usize,
}

struct ReScratch<'a> {
    cur_starts: Vec<Option<usize>>,
    cur_ends: Vec<Option<usize>>,
    cur_marks: Vec<usize>,
    starts_pool: Vec<Option<usize>>,
    ends_pool: Vec<Option<usize>>,
    marks_pool: Vec<usize>,
    stack: Vec<ReSaved>,
    frames: Vec<ReFrame<'a>>,
}

impl<'a> ReScratch<'a> {
    fn new(num_groups: usize, max_marks: usize) -> Self {
        Self {
            cur_starts: vec![None; num_groups],
            cur_ends: vec![None; num_groups],
            cur_marks: vec![usize::MAX; max_marks],
            starts_pool: Vec::with_capacity(64 * num_groups),
            ends_pool: Vec::with_capacity(64 * num_groups),
            marks_pool: Vec::with_capacity(64 * max_marks),
            stack: Vec::with_capacity(64),
            frames: Vec::with_capacity(16),
        }
    }

    fn reset(&mut self, num_marks: usize) {
        self.cur_starts.fill(None);
        self.cur_ends.fill(None);
        let active_m = num_marks.min(self.cur_marks.len());
        self.cur_marks[..active_m].fill(usize::MAX);
        self.starts_pool.clear();
        self.ends_pool.clear();
        self.marks_pool.clear();
        self.stack.clear();
        self.frames.clear();
    }

    fn push_state(&mut self, pc: usize, pos: usize, num_marks: usize) {
        self.starts_pool.extend_from_slice(&self.cur_starts);
        self.ends_pool.extend_from_slice(&self.cur_ends);
        let active_m = num_marks.min(self.cur_marks.len());
        self.marks_pool.extend_from_slice(&self.cur_marks[..active_m]);
        self.stack.push(ReSaved { pc, pos });
    }

    fn pop_state(&mut self, num_marks: usize) -> Option<ReSaved> {
        let saved = self.stack.pop()?;
        let g = self.cur_starts.len();
        let active_m = num_marks.min(self.cur_marks.len());
        let s_off = self.starts_pool.len().saturating_sub(g);
        if let Some(sl) = self.starts_pool.get(s_off..) {
            self.cur_starts.copy_from_slice(sl);
        }
        self.starts_pool.truncate(s_off);
        let e_off = self.ends_pool.len().saturating_sub(g);
        if let Some(sl) = self.ends_pool.get(e_off..) {
            self.cur_ends.copy_from_slice(sl);
        }
        self.ends_pool.truncate(e_off);
        let m_off = self.marks_pool.len().saturating_sub(active_m);
        if let Some(sl) = self.marks_pool.get(m_off..) {
            self.cur_marks[..active_m].copy_from_slice(sl);
        }
        self.marks_pool.truncate(m_off);
        Some(saved)
    }

    fn discard_to(&mut self, stack_base: usize, num_marks: usize) {
        let extra = self.stack.len().saturating_sub(stack_base);
        if extra == 0 {
            return;
        }
        let g = self.cur_starts.len();
        let active_m = num_marks.min(self.cur_marks.len());
        self.stack.truncate(stack_base);
        self.starts_pool
            .truncate(self.starts_pool.len().saturating_sub(extra.saturating_mul(g)));
        self.ends_pool
            .truncate(self.ends_pool.len().saturating_sub(extra.saturating_mul(g)));
        self.marks_pool.truncate(
            self.marks_pool
                .len()
                .saturating_sub(extra.saturating_mul(active_m)),
        );
    }
}

fn max_re_marks(root_ops: &[ReOp], root_marks: usize) -> usize {
    let mut best = root_marks;
    let mut work: Vec<&[ReOp]> = vec![root_ops];
    while let Some(ops) = work.pop() {
        for op in ops {
            if let ReOp::Lookahead { ops: sub_ops, num_marks, .. } = op {
                best = best.max(*num_marks);
                work.push(sub_ops);
            }
        }
    }
    best
}

type ReFindMatch = (usize, usize, Vec<Option<String>>);

fn run_re_at<'a>(
    ops: &'a [ReOp],
    chars: &[char],
    start_pos: usize,
    num_marks: usize,
    flags: ReFlags,
    steps: &mut usize,
    scratch: &mut ReScratch<'a>,
) -> Option<usize> {
    scratch.reset(num_marks);
    scratch.frames.push(ReFrame {
        ops,
        positive: true,
        stack_base: 0,
        pc: 0,
        pos: start_pos,
        num_marks,
    });
    while !scratch.frames.is_empty() {
        let frame_depth = scratch.frames.len();
        let Some(top) = scratch.frames.last_mut() else {
            break;
        };
        if *steps >= REGEX_MAX_STEPS {
            return None;
        }
        *steps = steps.saturating_add(1);
        let mut branch_failed = false;
        let mut frame_matched = false;
        let Some(op) = top.ops.get(top.pc) else {
            if handle_re_fail(scratch, true) {
                continue;
            }
            return None;
        };
        match op {
            ReOp::Match => {
                frame_matched = true;
            }
            ReOp::Char(target) => {
                if chars
                    .get(top.pos)
                    .is_some_and(|&c| ch_eq(c, *target, flags.ignore_case))
                {
                    top.pos = top.pos.saturating_add(1);
                    top.pc = top.pc.saturating_add(1);
                } else {
                    branch_failed = true;
                }
            }
            ReOp::Any => {
                let ok = chars
                    .get(top.pos)
                    .is_some_and(|&c| flags.dot_all || (c != '\n' && c != '\r'));
                if ok {
                    top.pos = top.pos.saturating_add(1);
                    top.pc = top.pc.saturating_add(1);
                } else {
                    branch_failed = true;
                }
            }
            ReOp::Class { negated, items } => {
                if let Some(&c) = chars.get(top.pos) {
                    let hit = items.iter().any(|it| match_class_item(c, it, flags.ignore_case));
                    if hit ^ *negated {
                        top.pos = top.pos.saturating_add(1);
                        top.pc = top.pc.saturating_add(1);
                    } else {
                        branch_failed = true;
                    }
                } else {
                    branch_failed = true;
                }
            }
            ReOp::AnchorStart => {
                let ok = top.pos == 0
                    || (flags.multiline
                        && chars.get(top.pos.saturating_sub(1)) == Some(&'\n'));
                if ok {
                    top.pc = top.pc.saturating_add(1);
                } else {
                    branch_failed = true;
                }
            }
            ReOp::AnchorEnd => {
                let ok = top.pos == chars.len()
                    || (flags.multiline && chars.get(top.pos) == Some(&'\n'));
                if ok {
                    top.pc = top.pc.saturating_add(1);
                } else {
                    branch_failed = true;
                }
            }
            ReOp::WordBound(want_bound) => {
                let prev_w = top.pos > 0
                    && chars.get(top.pos.saturating_sub(1)).is_some_and(|&c| is_word_ch(c));
                let next_w = chars.get(top.pos).is_some_and(|&c| is_word_ch(c));
                if (prev_w != next_w) == *want_bound {
                    top.pc = top.pc.saturating_add(1);
                } else {
                    branch_failed = true;
                }
            }
            ReOp::Split(a, b) => {
                let b_pc = *b;
                let a_pc = *a;
                let cur_pos = top.pos;
                let cur_marks = top.num_marks;
                top.pc = a_pc;
                scratch.push_state(b_pc, cur_pos, cur_marks);
            }
            ReOp::Jump(target) => {
                top.pc = *target;
            }
            ReOp::SaveStart(g) => {
                let cur_pos = top.pos;
                top.pc = top.pc.saturating_add(1);
                if let Some(slot) = scratch.cur_starts.get_mut(*g) {
                    *slot = Some(cur_pos);
                }
            }
            ReOp::SaveEnd(g) => {
                let cur_pos = top.pos;
                top.pc = top.pc.saturating_add(1);
                if let Some(slot) = scratch.cur_ends.get_mut(*g) {
                    *slot = Some(cur_pos);
                }
            }
            ReOp::Mark(m) => {
                let cur_pos = top.pos;
                top.pc = top.pc.saturating_add(1);
                if let Some(slot) = scratch.cur_marks.get_mut(*m) {
                    *slot = cur_pos;
                }
            }
            ReOp::CheckProgress(m) => {
                let prev = scratch.cur_marks.get(*m).copied().unwrap_or(usize::MAX);
                if top.pos == prev {
                    branch_failed = true;
                } else {
                    top.pc = top.pc.saturating_add(1);
                }
            }
            ReOp::Lookahead { positive, ops: sub_ops, num_marks: sub_marks } => {
                if frame_depth >= 16 {
                    return None;
                }
                let parent_pc = top.pc;
                let parent_pos = top.pos;
                let parent_marks = top.num_marks;
                scratch.push_state(parent_pc, parent_pos, parent_marks);
                let stack_base = scratch.stack.len();
                scratch.cur_starts.fill(None);
                scratch.cur_ends.fill(None);
                let active_sub = (*sub_marks).min(scratch.cur_marks.len());
                scratch.cur_marks[..active_sub].fill(usize::MAX);
                scratch.frames.push(ReFrame {
                    ops: sub_ops,
                    positive: *positive,
                    stack_base,
                    pc: 0,
                    pos: parent_pos,
                    num_marks: *sub_marks,
                });
            }
        }
        if frame_matched {
            if scratch.frames.len() == 1 {
                return scratch.frames.last().map(|f| f.pos);
            }
            let child = scratch.frames.pop()?;
            scratch.discard_to(child.stack_base, child.num_marks);
            let parent_marks = scratch.frames.last().map_or(0, |f| f.num_marks);
            let _ = scratch.pop_state(parent_marks);
            if child.positive {
                if let Some(parent) = scratch.frames.last_mut() {
                    parent.pc = parent.pc.saturating_add(1);
                }
            } else {
                branch_failed = true;
            }
        }
        if branch_failed && !handle_re_fail(scratch, true) {
            return None;
        }
    }
    None
}

fn handle_re_fail(
    scratch: &mut ReScratch<'_>,
    mut branch_failed: bool,
) -> bool {
    while branch_failed {
        let Some(top) = scratch.frames.last() else {
            return false;
        };
        let stack_base = top.stack_base;
        let top_marks = top.num_marks;
        if scratch.stack.len() > stack_base {
            if let Some(saved) = scratch.pop_state(top_marks) {
                if let Some(top_mut) = scratch.frames.last_mut() {
                    top_mut.pc = saved.pc;
                    top_mut.pos = saved.pos;
                }
                return true;
            }
        }
        if scratch.frames.len() == 1 {
            return false;
        }
        let Some(child) = scratch.frames.pop() else {
            return false;
        };
        let parent_marks = scratch.frames.last().map_or(0, |f| f.num_marks);
        let _ = scratch.pop_state(parent_marks);
        if !child.positive {
            if let Some(parent) = scratch.frames.last_mut() {
                parent.pc = parent.pc.saturating_add(1);
            }
            branch_failed = false;
        }
    }
    true
}

pub(crate) type ReDetailedMatch = (usize, usize, Vec<Option<String>>, Vec<(String, usize)>);

pub(crate) fn regex_find_detailed(
    pattern: &str,
    flags_str: &str,
    text: &str,
    start_char: usize,
) -> Option<ReDetailedMatch> {
    let mut comp = ReCompiler::new(pattern);
    let (ops, num_groups, num_marks) = comp.compile()?;
    let group_names = comp.group_names;
    let flags = ReFlags {
        ignore_case: flags_str.contains('i'),
        multiline: flags_str.contains('m'),
        dot_all: flags_str.contains('s'),
    };
    let chars: Vec<char> = text.chars().collect();
    if start_char > chars.len() {
        return None;
    }
    let max_marks = max_re_marks(&ops, num_marks);
    let mut scratch = ReScratch::new(num_groups, max_marks);
    let mut steps: usize = 0;
    let mut found_span: Option<(usize, usize)> = None;
    let max_start = if flags_str.contains('y') { start_char } else { chars.len() };
    for pos in start_char..=max_start {
        if steps >= REGEX_MAX_STEPS {
            return None;
        }
        if let Some(end_pos) = run_re_at(&ops, &chars, pos, num_marks, flags, &mut steps, &mut scratch) {
            found_span = Some((pos, end_pos));
            break;
        }
    }
    let (pos, end_pos) = found_span?;
    let mut groups = Vec::with_capacity(num_groups);
    for g in 0..num_groups {
        let cap = match (
            scratch.cur_starts.get(g).copied().flatten(),
            scratch.cur_ends.get(g).copied().flatten(),
        ) {
            (Some(s), Some(e)) if s <= e && e <= chars.len() => {
                chars.get(s..e).map(|sl| sl.iter().collect())
            }
            _ => None,
        };
        groups.push(cap);
    }
    Some((pos, end_pos, groups, group_names))
}

pub(crate) fn regex_find(
    pattern: &str,
    flags_str: &str,
    text: &str,
    start_char: usize,
) -> Option<ReFindMatch> {
    let (pos, end_pos, groups, _) = regex_find_detailed(pattern, flags_str, text, start_char)?;
    Some((pos, end_pos, groups))
}
