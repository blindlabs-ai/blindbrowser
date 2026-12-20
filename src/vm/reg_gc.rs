//! Non-moving bounded iterative mark-sweep garbage collector for RegVm arenas.

use super::reg_vm::{GenExecMode, GenState, NativeFn, RegVm, SuspendedAsyncFrame, COLL_TOMB};
use crate::constants::vm_sentinels::{
    KEY_WEAK_MAP_ID, KEY_WEAK_REF_TARGET, KEY_WEAK_SET_ID, SLOT_LEN_MASK,
};
use crate::nanbox::{JsWord, SymId};
use std::collections::HashMap;

pub(crate) const M_OBJ: usize = 0;
pub(crate) const M_ARR: usize = 1;
pub(crate) const M_CLS: usize = 2;
pub(crate) const M_MAP: usize = 3;
pub(crate) const M_SET: usize = 4;
pub(crate) const M_U8A: usize = 5;
pub(crate) const M_PROM: usize = 6;
pub(crate) const M_BIG: usize = 7;
pub(crate) const M_NAT: usize = 8;
const M_STR: usize = 9;
const M_UPV: usize = 10;
const M_COMB: usize = 11;

#[derive(Clone, Copy, Debug)]
enum GcRef { Word(JsWord), Obj(u32), Prom(u32), Upval(u32), Str(u32), Comb(u32) }

#[derive(Clone, Debug, Default)]
pub(crate) struct GcHeapState {
    free: [Vec<u32>; 9],
    free_strings: Vec<u32>,
    marks: [Vec<u8>; 12],
    weak_maps: Vec<u8>,
    weak_sets: Vec<u8>,
    weak_refs: Vec<u32>,
    worklist: Vec<GcRef>,
    track_newly_marked: bool,
    newly_marked: Vec<(u8, u32)>,
    newly_marked_wms: Vec<u32>,
    next_threshold: usize,
    gc_cooldown: u32,
    low_yield_streak: u8,
    last_low_yield_heap: usize,
    last_gc_after: usize,
    weak_syms: [Option<SymId>; 3],
    shape_weak_cache: Vec<Option<[Option<u16>; 3]>>,
    pub(crate) callee_by_depth: Vec<JsWord>,
}

impl GcHeapState {
    #[inline]
    pub(crate) fn reclaimed_total(&self) -> usize { self.free.iter().map(Vec::len).sum() }

    #[inline]
    pub(crate) fn pop_free(&mut self, kind: usize) -> Option<u32> {
        self.free.get_mut(kind).and_then(Vec::pop)
    }

    #[inline]
    pub(crate) fn pop_free_bigint(&mut self) -> Option<u32> { self.pop_free(M_BIG) }

    #[inline]
    pub(crate) fn pop_free_str(&mut self) -> Option<u32> { self.free_strings.pop() }

    pub(crate) fn effective_threshold(&self, max_heap: usize) -> usize {
        if max_heap == 0 { return 0; }
        let cap = max_heap.saturating_sub((max_heap / 16).max(64).min(4096)).max(1);
        let base = (max_heap.saturating_mul(3) / 4).max(1).min(cap);
        if self.next_threshold == 0 { base } else { self.next_threshold.min(cap) }
    }

    #[inline]
    fn allow_emergency_gc(&self, heap_len: usize, max_heap: usize) -> bool {
        if heap_len < max_heap.saturating_sub(32) {
            return false;
        }
        let headroom = max_heap.saturating_sub(self.last_low_yield_heap);
        if headroom == 0 {
            return false;
        }
        let min_growth = (headroom / 2).min(256).max(1).min(headroom);
        self.low_yield_streak == 0
            || heap_len >= self.last_low_yield_heap.saturating_add(min_growth)
    }

    fn update_threshold(&mut self, before: usize, after: usize, max_heap: usize) {
        if max_heap == 0 {
            self.next_threshold = 0;
            self.gc_cooldown = 0;
            self.low_yield_streak = 0;
            self.last_low_yield_heap = 0;
            return;
        }
        let cap = max_heap.saturating_sub((max_heap / 16).max(64).min(4096)).max(1);
        let base = (max_heap.saturating_mul(3) / 4).max(1).min(cap);
        let zone = max_heap.saturating_sub(cap);
        let reclaimed = before.saturating_sub(after);
        let low_yield_floor = (max_heap / 64).min((zone / 8).max(64)).max(64);
        let good_yield_floor = (max_heap / 32).min((zone / 2).max(128)).max(128);
        if after < cap {
            let headroom = max_heap.saturating_sub(after);
            self.next_threshold = after
                .saturating_add(headroom.saturating_mul(3) / 4)
                .max(base)
                .min(cap);
            self.gc_cooldown = 0;
            self.low_yield_streak = 0;
            self.last_low_yield_heap = 0;
        } else {
            self.next_threshold = cap;
            if reclaimed < low_yield_floor {
                let cd = (4096usize << self.low_yield_streak.min(3)).min(32_768);
                self.gc_cooldown = u32::try_from(cd).unwrap_or(32_768);
                self.low_yield_streak = self.low_yield_streak.saturating_add(1);
                self.last_low_yield_heap = after;
            } else {
                if reclaimed >= good_yield_floor {
                    self.low_yield_streak = 0;
                    self.last_low_yield_heap = 0;
                }
                let cd = (max_heap.saturating_sub(after) / 2).min(1024).max(256);
                self.gc_cooldown = u32::try_from(cd).unwrap_or(1024);
            }
        }
    }

    #[inline]
    fn push_word_to(wl: &mut Vec<GcRef>, w: JsWord) {
        if !w.is_nullish() && !w.is_number() && w != JsWord::TRUE && w != JsWord::FALSE { wl.push(GcRef::Word(w)); }
    }

    #[inline]
    fn push_words_to(wl: &mut Vec<GcRef>, words: &[JsWord]) { for &w in words { Self::push_word_to(wl, w); } }

    fn word_kind_id(w: JsWord) -> Option<(usize, u32)> {
        if let Some(id) = w.as_obj_id() { return Some((M_OBJ, id)); }
        if let Some(id) = w.as_arr_id() { return Some((M_ARR, id)); }
        if let Some(id) = w.as_func_id() { return Some((M_CLS, id)); }
        if let Some(id) = w.as_nat_id() { return Some((M_NAT, id)); }
        if let Some(id) = w.as_map_id() { return Some((M_MAP, id)); }
        if let Some(id) = w.as_set_id() { return Some((M_SET, id)); }
        if let Some(id) = w.as_u8a_id() { return Some((M_U8A, id)); }
        if let Some(id) = w.as_prom_id() { return Some((M_PROM, id)); }
        if let Some(id) = w.as_bigint_id() { return Some((M_BIG, id)); }
        w.as_str_id().map(|id| (M_STR, id))
    }

    fn prepare_marks(&mut self, vm: &RegVm) {
        self.worklist.clear();
        self.weak_refs.clear();
        self.track_newly_marked = false;
        self.newly_marked.clear();
        self.newly_marked_wms.clear();
        let new_weak_syms = [
            vm.syms.get(KEY_WEAK_MAP_ID),
            vm.syms.get(KEY_WEAK_SET_ID),
            vm.syms.get(KEY_WEAK_REF_TARGET),
        ];
        if new_weak_syms != self.weak_syms {
            self.shape_weak_cache.clear();
            self.weak_syms = new_weak_syms;
        }
        if self.weak_syms != [None, None, None] {
            self.shape_weak_cache.resize(vm.shapes.len(), None);
        }
        let lens = [
            vm.objects.len(), vm.arrays.len(), vm.closures.len(), vm.maps.len(), vm.sets.len(), vm.u8arrays.len(),
            vm.promises.len(), vm.bigints.len(), vm.native_fns.len(), vm.strings.len(), vm.upvals.len(), vm.prom_combinators.len(),
        ];
        for (m, n) in self.marks.iter_mut().zip(lens) { m.clear(); m.resize(n, 0); }
        self.weak_maps.clear(); self.weak_maps.resize(vm.maps.len(), 0);
        self.weak_sets.clear(); self.weak_sets.resize(vm.sets.len(), 0);
    }

    #[inline]
    fn mark_bit(&mut self, kind: usize, idx: u32) -> bool {
        let Some(s) = self.marks[kind].get_mut(idx as usize) else { return false; };
        if *s != 0 { return false; }
        *s = 1;
        if self.track_newly_marked {
            self.newly_marked.push((kind as u8, idx));
        }
        true
    }

    #[inline]
    fn is_marked(&self, kind: usize, idx: u32) -> bool { self.marks[kind].get(idx as usize).copied().unwrap_or(0) != 0 }

    #[inline]
    fn is_word_live(&self, w: JsWord) -> bool { Self::word_kind_id(w).map_or(true, |(k, id)| self.is_marked(k, id)) }
}

impl RegVm {
    #[inline]
    pub(crate) fn op_can_alloc(op_u8: u8) -> bool {
        crate::reg_bytecode::RegOp::meta_u8(op_u8)
            .is_some_and(|meta| (meta.flags & crate::reg_bytecode::OP_CAN_ALLOC) != 0)
    }

    #[inline(never)]
    pub(crate) fn maybe_collect_garbage_in_frame(&mut self) {
        let max_heap = self.policy.max_heap_objects;
        if max_heap == 0 { return; }
        let heap_len = self.heap_len();
        let emergency = self.gc.allow_emergency_gc(heap_len, max_heap);
        if !emergency && self.gc.gc_cooldown > 0 {
            self.gc.gc_cooldown -= 1;
            return;
        }
        if !emergency && heap_len <= self.gc.last_gc_after.saturating_add(64) {
            return;
        }
        if heap_len < self.gc.effective_threshold(max_heap) { return; }
        let _ = self.collect_garbage();
    }

    pub(crate) fn maybe_collect_garbage_quiescent(&mut self) {
        let max_heap = self.policy.max_heap_objects;
        let heap_len = self.heap_len();
        let emergency = self.gc.allow_emergency_gc(heap_len, max_heap);
        if max_heap != 0
            && self.call_depth == 0
            && (self.gc.gc_cooldown == 0 || emergency)
            && (emergency || heap_len > self.gc.last_gc_after.saturating_add(64))
            && heap_len >= self.gc.effective_threshold(max_heap).max((max_heap / 2).max(1))
        {
            let _ = self.collect_garbage();
        }
    }

    pub fn collect_garbage(&mut self) -> usize {
        let before = self.heap_len();
        let mut gc = std::mem::take(&mut self.gc);
        gc.prepare_marks(self);
        self.seed_gc_roots(&mut gc);
        self.drain_gc_worklist(&mut gc);
        let has_weak_maps = gc.weak_maps.iter().any(|&w| w != 0);
        if !self.accessors.is_empty()
            || !self.proxy_targets.is_empty()
            || !self.fn_props.is_empty()
            || !self.gen_states.is_empty()
            || has_weak_maps
        {
            let max_dep = self
                .accessors
                .len()
                .saturating_add(self.proxy_targets.len())
                .saturating_add(self.fn_props.len())
                .saturating_add(self.maps.len())
                .saturating_add(self.gen_states.len())
                .saturating_add(1);
            let _ = self.resolve_dependent_edges(&mut gc, max_dep);
        }
        if gc.weak_maps.iter().any(|&w| w != 0)
            || gc.weak_sets.iter().any(|&w| w != 0)
            || !gc.weak_refs.is_empty()
        {
            self.prune_weak_collections(&gc);
        }
        self.sweep_gc_arenas(&mut gc);
        self.sweep_gc_tables(&gc);
        self.gc = gc;
        let after = self.heap_len();
        self.gc.last_gc_after = after;
        self.gc.update_threshold(before, after, self.policy.max_heap_objects);
        let reclaimed = before.saturating_sub(after);
        if self.probe_enabled {
            self.probe.gc_runs = self.probe.gc_runs.saturating_add(1);
            self.probe.gc_reclaimed = self.probe.gc_reclaimed.saturating_add(reclaimed as u64);
        }
        reclaimed
    }

    fn seed_gc_roots(&self, gc: &mut GcHeapState) {
        for i in 0..self.builtin_closure_count.min(self.closures.len()) {
            if gc.mark_bit(M_CLS, i as u32) { self.trace_closure_slot(i as u32, gc); }
        }
        for i in 0..self.builtin_nat_count.min(self.native_fns.len()) {
            if gc.mark_bit(M_NAT, i as u32) { self.trace_native_slot(i as u32, gc); }
        }
        for p in &self.protos { GcHeapState::push_words_to(&mut gc.worklist, &p.code.consts); }
        for &oid in self.builtin_protos.values().chain(self.elem_expandos.values()) { gc.worklist.push(GcRef::Obj(oid)); }
        for (&k, &oid) in &self.fn_props { if matches!(k >> 28, 0x4 | 0x8..=0xB) { gc.worklist.push(GcRef::Obj(oid)); } }
        for &w in self.globals.values().chain(self.user_protos.values()).chain(self.well_known_syms.values())
            .chain(self.sym_global_reg.values()).chain(self.class_parents.values())
            .chain(self.module_namespaces.values()).chain(self.current_module_ns.as_ref())
            .chain(self.listeners.iter().map(|b| &b.handler)).chain(self.timers.iter().map(|t| &t.cb))
            .chain([&self.last_exc, &self.current_new_target, &self.iter_cur_val, &self.last_eval_result])
            .chain(self.last_super_override.as_ref())
            .chain(self.cached_args_tag_str.as_ref())
            .chain(self.cached_throw_type_error.as_ref())
            .chain(self.cached_arr_values_fn.as_ref()) {
            GcHeapState::push_word_to(&mut gc.worklist, w);
        }
        GcHeapState::push_words_to(&mut gc.worklist, &self.ce_construct_stack);
        for ups in self.class_proto_upvals.values() { for &uid in ups { gc.worklist.push(GcRef::Upval(uid)); } }
        for args in self.timer_args.values() { GcHeapState::push_words_to(&mut gc.worklist, args); }
        for m in &self.microtasks {
            if let Some(cb) = m.cb { GcHeapState::push_word_to(&mut gc.worklist, cb); }
            GcHeapState::push_word_to(&mut gc.worklist, m.arg);
            if let Some(pid) = m.target_prom { gc.worklist.push(GcRef::Prom(pid)); }
        }
        for (cid, c) in self.prom_combinators.iter().enumerate() { if !c.settled_out { gc.worklist.push(GcRef::Comb(cid as u32)); } }
        for &(_, pid) in &self.pending_dynamic_imports {
            gc.worklist.push(GcRef::Prom(pid));
        }
        GcHeapState::push_words_to(&mut gc.worklist, &self.pinned_words);
        if let Some((_, _, w)) = self.pending_resume_frame {
            GcHeapState::push_word_to(&mut gc.worklist, w);
        }
        if let Some(oid) = self.generator_proto {
            gc.worklist.push(GcRef::Obj(oid));
        }
        if let Some((_, w)) = self.pending_yield {
            GcHeapState::push_word_to(&mut gc.worklist, w);
        }
        if let Some(sf) = &self.pending_yielded_frame {
            Self::trace_suspended_frame(sf, gc, false);
        }
        if let Some(w) = self.pending_gen_return_val {
            GcHeapState::push_word_to(&mut gc.worklist, w);
        }
        if let Some(mode) = &self.pending_resume_gen {
            match mode {
                GenExecMode::Start { this_val, args, upvals, .. } => {
                    GcHeapState::push_word_to(&mut gc.worklist, *this_val);
                    GcHeapState::push_words_to(&mut gc.worklist, args);
                    for &uid in upvals {
                        gc.worklist.push(GcRef::Upval(uid));
                    }
                }
                GenExecMode::Resume { frame, val, .. } => {
                    Self::trace_suspended_frame(frame, gc, false);
                    GcHeapState::push_word_to(&mut gc.worklist, *val);
                }
            }
        }
        for sf in self.suspended_frames.iter().flatten() {
            Self::trace_suspended_frame(sf, gc, true);
        }
        GcHeapState::push_words_to(&mut gc.worklist, &gc.callee_by_depth);
        for frame in &self.call_frames {
            if let Some(pid) = frame.ret_prom_id {
                gc.worklist.push(GcRef::Prom(pid));
            }
            if let Some(w) = frame.early_reject_val {
                GcHeapState::push_word_to(&mut gc.worklist, w);
            }
            if let Some((inst, prev_nt)) = frame.new_call_inst {
                GcHeapState::push_word_to(&mut gc.worklist, inst);
                GcHeapState::push_word_to(&mut gc.worklist, prev_nt);
            }
            if let Some(oid) = frame.gen_oid {
                gc.worklist.push(GcRef::Obj(oid));
            }
        }
        let live_vsp = self.vsp.min(self.value_stack.len());
        GcHeapState::push_words_to(&mut gc.worklist, &self.value_stack[..live_vsp]);
        for &uid in self.upval_root_stack.iter().chain(self.frame_open_upvals.iter().map(|(_, u)| u)) {
            gc.worklist.push(GcRef::Upval(uid));
        }
        if !self.import_meta_objs.is_empty() {
            if let Some(&w) = self.import_meta_objs.get(&self.current_import_meta_url()) {
                GcHeapState::push_word_to(&mut gc.worklist, w);
            }
            for k in self.module_namespaces.keys() {
                if let Some(&w) = self.import_meta_objs.get(k) {
                    GcHeapState::push_word_to(&mut gc.worklist, w);
                }
            }
        }
    }

    fn trace_suspended_frame(sf: &SuspendedAsyncFrame, gc: &mut GcHeapState, trace_prom: bool) {
        GcHeapState::push_words_to(&mut gc.worklist, &sf.regs);
        GcHeapState::push_words_to(&mut gc.worklist, &sf.args);
        for &uid in sf.upvals.iter().chain(sf.open_upvals.iter().map(|(_, u)| u)) {
            gc.worklist.push(GcRef::Upval(uid));
        }
        if trace_prom {
            gc.worklist.push(GcRef::Prom(sf.ret_prom_id));
        }
    }

    fn fn_prop_dep_key(k: u32) -> Option<(u8, u32)> {
        let kind = match k >> 28 {
            0x0..=0x3 => return Some((M_NAT as u8, k & SLOT_LEN_MASK)),
            0x4 | 0x8..=0xB => return None,
            0x5 => M_ARR,
            0xC => M_PROM,
            0xD => M_SET,
            0xE => M_MAP,
            0xF => M_U8A,
            _ => return None,
        };
        Some((kind as u8, k & 0x0FFF_FFFF))
    }

    fn push_dep_ref(
        gc: &mut GcHeapState,
        dep_map: &mut HashMap<(u8, u32), Vec<GcRef>>,
        key_kind: u8,
        key_id: u32,
        target: GcRef,
    ) {
        if gc.is_marked(key_kind as usize, key_id) {
            gc.worklist.push(target);
        } else {
            dep_map.entry((key_kind, key_id)).or_default().push(target);
        }
    }

    fn push_dep_edge(
        gc: &mut GcHeapState,
        dep_map: &mut HashMap<(u8, u32), Vec<GcRef>>,
        key_kind: u8,
        key_id: u32,
        target: JsWord,
    ) {
        if gc.is_word_live(target) {
            return;
        }
        Self::push_dep_ref(gc, dep_map, key_kind, key_id, GcRef::Word(target));
    }

    fn push_weak_map_edges(
        &self,
        mid: usize,
        gc: &mut GcHeapState,
        dep_map: &mut HashMap<(u8, u32), Vec<GcRef>>,
    ) {
        let Some(entries) = self.maps.get(mid) else { return; };
        for &(k, v) in entries {
            if k == COLL_TOMB || gc.is_word_live(v) {
                continue;
            }
            if let Some((kk, kid)) = GcHeapState::word_kind_id(k) {
                Self::push_dep_edge(gc, dep_map, kk as u8, kid, v);
            } else {
                GcHeapState::push_word_to(&mut gc.worklist, v);
            }
        }
    }

    fn resolve_dependent_edges(&self, gc: &mut GcHeapState, max_dep: usize) -> usize {
        let mut dep_map: HashMap<(u8, u32), Vec<GcRef>> = HashMap::new();
        for (&(oid, _), &(g, s)) in &self.accessors {
            Self::push_dep_edge(gc, &mut dep_map, M_OBJ as u8, oid, g);
            Self::push_dep_edge(gc, &mut dep_map, M_OBJ as u8, oid, s);
        }
        for (&oid, &(t, h)) in &self.proxy_targets {
            Self::push_dep_edge(gc, &mut dep_map, M_OBJ as u8, oid, t);
            Self::push_dep_edge(gc, &mut dep_map, M_OBJ as u8, oid, h);
        }
        for (&k, &oid) in &self.fn_props {
            if let Some((kk, kid)) = Self::fn_prop_dep_key(k) {
                Self::push_dep_edge(gc, &mut dep_map, kk, kid, JsWord::from_obj_id(oid));
            }
        }
        for (&oid, &w) in &self.fn_props_back {
            Self::push_dep_edge(gc, &mut dep_map, M_OBJ as u8, oid, w);
        }
        for (&oid, state) in &self.gen_states {
            match state {
                GenState::Start { this_val, args, upvals, .. } => {
                    Self::push_dep_edge(gc, &mut dep_map, M_OBJ as u8, oid, *this_val);
                    for &w in args {
                        Self::push_dep_edge(gc, &mut dep_map, M_OBJ as u8, oid, w);
                    }
                    for &uid in upvals {
                        if !gc.is_marked(M_UPV, uid) {
                            Self::push_dep_ref(
                                gc,
                                &mut dep_map,
                                M_OBJ as u8,
                                oid,
                                GcRef::Upval(uid),
                            );
                        }
                    }
                }
                GenState::Suspended(sf) => {
                    for &w in sf.regs.iter().chain(sf.args.iter()) {
                        Self::push_dep_edge(gc, &mut dep_map, M_OBJ as u8, oid, w);
                    }
                    for &uid in sf.upvals.iter().chain(sf.open_upvals.iter().map(|(_, u)| u)) {
                        if !gc.is_marked(M_UPV, uid) {
                            Self::push_dep_ref(
                                gc,
                                &mut dep_map,
                                M_OBJ as u8,
                                oid,
                                GcRef::Upval(uid),
                            );
                        }
                    }
                }
                GenState::Executing | GenState::Completed => {}
            }
        }
        for mid in 0..gc.weak_maps.len() {
            if gc.weak_maps[mid] != 0 {
                self.push_weak_map_edges(mid, gc, &mut dep_map);
            }
        }
        gc.track_newly_marked = true;
        let mut iters = 0usize;
        for _ in 0..max_dep {
            if gc.worklist.is_empty() {
                break;
            }
            iters = iters.saturating_add(1);
            self.drain_gc_worklist(gc);
            let new_wms = std::mem::take(&mut gc.newly_marked_wms);
            for mid in new_wms {
                self.push_weak_map_edges(mid as usize, gc, &mut dep_map);
            }
            let newly = std::mem::take(&mut gc.newly_marked);
            if !dep_map.is_empty() {
                for key in newly {
                    if let Some(targets) = dep_map.remove(&key) {
                        for r in targets {
                            match r {
                                GcRef::Word(w) => {
                                    if !gc.is_word_live(w) {
                                        GcHeapState::push_word_to(&mut gc.worklist, w);
                                    }
                                }
                                other => gc.worklist.push(other),
                            }
                        }
                    }
                }
            }
        }
        gc.track_newly_marked = false;
        iters
    }

    fn is_fn_prop_key_live(k: u32, gc: &GcHeapState) -> bool {
        let kind = match k >> 28 {
            0x0..=0x3 => return gc.is_marked(M_NAT, k & SLOT_LEN_MASK),
            0x4 | 0x8..=0xB => return true,
            0x5 => M_ARR, 0xC => M_PROM, 0xD => M_SET, 0xE => M_MAP, 0xF => M_U8A,
            _ => return false,
        };
        gc.is_marked(kind, k & 0x0FFF_FFFF)
    }

    fn drain_gc_worklist(&self, gc: &mut GcHeapState) {
        let max_work = gc.marks.iter().map(Vec::len).sum::<usize>().saturating_mul(8).saturating_add(4096);
        for _ in 0..max_work {
            let Some(item) = gc.worklist.pop() else { break; };
            match item {
                GcRef::Word(w) => self.trace_word(w, gc),
                GcRef::Obj(oid) => self.trace_obj(oid, gc),
                GcRef::Prom(pid) => self.trace_prom(pid, gc),
                GcRef::Upval(uid) => if gc.mark_bit(M_UPV, uid) {
                    if let Some(&w) = self.upvals.get(uid as usize) { GcHeapState::push_word_to(&mut gc.worklist, w); }
                },
                GcRef::Str(sid) => { let _ = gc.mark_bit(M_STR, sid); }
                GcRef::Comb(cid) => if gc.mark_bit(M_COMB, cid) {
                    if let Some(c) = self.prom_combinators.get(cid as usize) {
                        gc.worklist.push(GcRef::Prom(c.target_pid));
                        GcHeapState::push_words_to(&mut gc.worklist, &c.results);
                    }
                },
            }
        }
    }

    fn trace_word(&self, w: JsWord, gc: &mut GcHeapState) {
        let Some((kind, id)) = GcHeapState::word_kind_id(w) else { return; };
        match kind {
            M_OBJ => self.trace_obj(id, gc),
            M_PROM => self.trace_prom(id, gc),
            M_ARR => if gc.mark_bit(M_ARR, id) {
                if let Some(v) = self.arrays.get(id as usize) { GcHeapState::push_words_to(&mut gc.worklist, v); }
            },
            M_CLS => if gc.mark_bit(M_CLS, id) { self.trace_closure_slot(id, gc); },
            M_NAT => if gc.mark_bit(M_NAT, id) { self.trace_native_slot(id, gc); },
            M_MAP => self.trace_coll(M_MAP, id, gc.weak_maps.get(id as usize).copied().unwrap_or(0) != 0, gc),
            M_SET => self.trace_coll(M_SET, id, gc.weak_sets.get(id as usize).copied().unwrap_or(0) != 0, gc),
            _ => { let _ = gc.mark_bit(kind, id); }
        }
    }

    fn trace_coll(&self, kind: usize, id: u32, is_weak: bool, gc: &mut GcHeapState) {
        if !gc.mark_bit(kind, id) || is_weak { return; }
        if kind == M_MAP {
            for &(k, v) in self.maps.get(id as usize).map_or(&[][..], Vec::as_slice) {
                if k != COLL_TOMB { GcHeapState::push_words_to(&mut gc.worklist, &[k, v]); }
            }
        } else {
            for &v in self.sets.get(id as usize).map_or(&[][..], Vec::as_slice) {
                if v != COLL_TOMB { GcHeapState::push_word_to(&mut gc.worklist, v); }
            }
        }
    }

    fn trace_obj(&self, oid: u32, gc: &mut GcHeapState) {
        if !gc.mark_bit(M_OBJ, oid) { return; }
        let Some(obj) = self.objects.get(oid as usize) else { return; };
        if !obj.slots.is_empty() {
            let [wm, ws, wr] = if gc.weak_syms == [None, None, None] {
                [None, None, None]
            } else {
                let sid = obj.shape.0 as usize;
                if let Some(Some(cached)) = gc.shape_weak_cache.get(sid).copied() {
                    cached.map(|o| o.map(usize::from))
                } else {
                    let found = gc
                        .weak_syms
                        .map(|sym| sym.and_then(|s| self.shapes.lookup(obj.shape, s)));
                    if let Some(entry) = gc.shape_weak_cache.get_mut(sid) {
                        *entry = Some(found);
                    }
                    found.map(|o| o.map(usize::from))
                }
            };
            if wm.is_none() && ws.is_none() && wr.is_none() {
                GcHeapState::push_words_to(&mut gc.worklist, &obj.slots);
            } else {
                if wr.is_some() { gc.weak_refs.push(oid); }
                for (idx, &slot) in obj.slots.iter().enumerate() {
                    if wm == Some(idx) {
                        if let Some(mid) = slot.as_map_id() {
                            if let Some(f) = gc.weak_maps.get_mut(mid as usize) {
                                if *f == 0 {
                                    *f = 1;
                                    if gc.track_newly_marked { gc.newly_marked_wms.push(mid); }
                                }
                            }
                            let _ = gc.mark_bit(M_MAP, mid);
                        }
                    } else if ws == Some(idx) {
                        if let Some(sid) = slot.as_set_id() {
                            if let Some(f) = gc.weak_sets.get_mut(sid as usize) { *f = 1; }
                            let _ = gc.mark_bit(M_SET, sid);
                        }
                    } else if wr != Some(idx) { GcHeapState::push_word_to(&mut gc.worklist, slot); }
                }
            }
        }
        if let Some(proto) = obj.proto { gc.worklist.push(GcRef::Obj(proto)); }
    }

    fn trace_closure_slot(&self, fid: u32, gc: &mut GcHeapState) {
        if let Some(cl) = self.closures.get(fid as usize) {
            for &uid in &cl.upvals { gc.worklist.push(GcRef::Upval(uid)); }
            if let Some(poid) = cl.props_obj { gc.worklist.push(GcRef::Obj(poid)); }
        }
    }

    fn trace_native_slot(&self, nid: u32, gc: &mut GcHeapState) {
        let Some(nf) = self.native_fns.get(nid as usize) else { return; };
        match nf {
            NativeFn::PromiseResolve(p) | NativeFn::PromiseReject(p) => gc.worklist.push(GcRef::Prom(*p)),
            NativeFn::PromResolveThenable { pid, thenable, then_fn } => {
                gc.worklist.push(GcRef::Prom(*pid));
                GcHeapState::push_words_to(&mut gc.worklist, &[*thenable, *then_fn]);
            }
            NativeFn::RespText(s) | NativeFn::RespJson(s) => gc.worklist.push(GcRef::Str(*s)),
            NativeFn::ProxyRevoke(o)
            | NativeFn::RegExpTest(o)
            | NativeFn::RegExpExec(o)
            | NativeFn::PromCapExecutor(o) => gc.worklist.push(GcRef::Obj(*o)),
            NativeFn::PromCapReaction {
                user_cb,
                resolve,
                reject,
                ..
            } => {
                if let Some(cb) = user_cb {
                    GcHeapState::push_word_to(&mut gc.worklist, *cb);
                }
                GcHeapState::push_words_to(&mut gc.worklist, &[*resolve, *reject]);
            }
            NativeFn::PromCombStep { comb_id, .. } => gc.worklist.push(GcRef::Comb(*comb_id)),
            NativeFn::PromFinallyThunk {
                ctor, on_finally, ..
            } => GcHeapState::push_words_to(&mut gc.worklist, &[*ctor, *on_finally]),
            NativeFn::ConstReturn(w) | NativeFn::PromThrow(w) => {
                GcHeapState::push_word_to(&mut gc.worklist, *w);
            }
            NativeFn::BoundFn { func, this_val, bound_args } => {
                GcHeapState::push_words_to(&mut gc.worklist, &[*func, *this_val]);
                GcHeapState::push_words_to(&mut gc.worklist, bound_args);
            }
            NativeFn::AbortRemoveListener { target, handler, .. } => {
                GcHeapState::push_word_to(&mut gc.worklist, *target);
                GcHeapState::push_word_to(&mut gc.worklist, *handler);
            }
            _ => {}
        }
    }

    fn trace_prom(&self, pid: u32, gc: &mut GcHeapState) {
        if !gc.mark_bit(M_PROM, pid) { return; }
        let Some(p) = self.promises.get(pid as usize) else { return; };
        GcHeapState::push_word_to(&mut gc.worklist, p.value);
        for h in &p.handlers {
            if let Some(f) = h.on_fulfilled { GcHeapState::push_word_to(&mut gc.worklist, f); }
            if let Some(r) = h.on_rejected { GcHeapState::push_word_to(&mut gc.worklist, r); }
            if (h.target_prom as usize) < self.promises.len() { gc.worklist.push(GcRef::Prom(h.target_prom)); }
        }
    }

    fn prune_weak_collections(&mut self, gc: &GcHeapState) {
        for (mid, &is_wm) in gc.weak_maps.iter().enumerate() {
            if is_wm == 0 || !gc.is_marked(M_MAP, mid as u32) { continue; }
            let Some(entries) = self.maps.get_mut(mid) else { continue; };
            let mut pruned = false;
            for s in entries.iter_mut() {
                if s.0 != COLL_TOMB && !gc.is_word_live(s.0) { *s = (COLL_TOMB, JsWord::UNDEFINED); pruned = true; }
            }
            if pruned { self.map_ht.remove(&(mid as u32)); }
        }
        for (sid, &is_ws) in gc.weak_sets.iter().enumerate() {
            if is_ws == 0 || !gc.is_marked(M_SET, sid as u32) { continue; }
            let Some(items) = self.sets.get_mut(sid) else { continue; };
            let mut pruned = false;
            for s in items.iter_mut() { if *s != COLL_TOMB && !gc.is_word_live(*s) { *s = COLL_TOMB; pruned = true; } }
            if pruned { self.set_ht.remove(&(sid as u32)); }
        }
        let Some(wr_sym) = gc.weak_syms[2] else { return; };
        for &oid in &gc.weak_refs {
            let Some(obj) = self.objects.get_mut(oid as usize) else { continue; };
            let Some(idx) = self.shapes.lookup(obj.shape, wr_sym).map(usize::from) else { continue; };
            if let Some(slot) = obj.slots.get_mut(idx) { if !gc.is_word_live(*slot) { *slot = JsWord::UNDEFINED; } }
        }
    }

    fn clear_vec<T>(v: &mut Vec<T>) { if !v.is_empty() { *v = Vec::new(); } }

    fn sweep_arena<T>(vec: &mut Vec<T>, marks: &[u8], mut free: Option<&mut Vec<u32>>, min_keep: usize, mut clear_fn: impl FnMut(&mut T)) {
        let live_tail = marks.iter().enumerate().rev().find(|&(i, &m)| m != 0 || i < min_keep).map_or(min_keep, |(i, _)| i + 1).max(min_keep);
        vec.truncate(live_tail);
        if let Some(f) = free.as_deref_mut() { f.clear(); }
        for (i, slot) in vec.iter_mut().enumerate().skip(min_keep) {
            if marks.get(i).copied().unwrap_or(0) == 0 {
                clear_fn(slot);
                if let Some(f) = free.as_deref_mut() { f.push(i as u32); }
            }
        }
    }

    fn sweep_gc_arenas(&mut self, gc: &mut GcHeapState) {
        Self::sweep_arena(&mut self.objects, &gc.marks[M_OBJ], Some(&mut gc.free[M_OBJ]), 0, |o| { Self::clear_vec(&mut o.slots); o.proto = None; o.class_id = None; });
        Self::sweep_arena(&mut self.arrays, &gc.marks[M_ARR], Some(&mut gc.free[M_ARR]), 0, Self::clear_vec);
        Self::sweep_arena(&mut self.closures, &gc.marks[M_CLS], Some(&mut gc.free[M_CLS]), self.builtin_closure_count, |cl| { Self::clear_vec(&mut cl.upvals); cl.props_obj = None; });
        Self::sweep_arena(&mut self.maps, &gc.marks[M_MAP], Some(&mut gc.free[M_MAP]), 0, Self::clear_vec);
        Self::sweep_arena(&mut self.sets, &gc.marks[M_SET], Some(&mut gc.free[M_SET]), 0, Self::clear_vec);
        Self::sweep_arena(&mut self.u8arrays, &gc.marks[M_U8A], Some(&mut gc.free[M_U8A]), 0, Self::clear_vec);
        Self::sweep_arena(&mut self.promises, &gc.marks[M_PROM], Some(&mut gc.free[M_PROM]), 0, |p| { p.value = JsWord::UNDEFINED; Self::clear_vec(&mut p.handlers); });
        Self::sweep_arena(&mut self.bigints, &gc.marks[M_BIG], Some(&mut gc.free[M_BIG]), 0, |b| { *b = 0; });
        Self::sweep_arena(&mut self.native_fns, &gc.marks[M_NAT], Some(&mut gc.free[M_NAT]), self.builtin_nat_count, |n| { *n = NativeFn::Noop; });
        Self::sweep_arena(&mut self.strings, &gc.marks[M_STR], Some(&mut gc.free_strings), 0, |s| { if !s.is_empty() { *s = String::new(); } });
        self.str_meta_cache.truncate(self.strings.len());
        Self::sweep_arena(&mut self.upvals, &gc.marks[M_UPV], None, 0, |u| { *u = JsWord::UNDEFINED; });
    }

    fn sweep_gc_tables(&mut self, gc: &GcHeapState) {
        self.fn_props.retain(|&k, _| Self::is_fn_prop_key_live(k, gc));
        self.fn_props_back.retain(|&oid, _| gc.is_marked(M_OBJ, oid));
        let prev_acc = self.accessors.len();
        self.accessors.retain(|&(oid, _), _| gc.is_marked(M_OBJ, oid));
        if self.accessors.len() != prev_acc {
            self.rebuild_accessor_fast_sets();
        }
        let prev_pf = self.prop_flags.len();
        self.prop_flags.retain(|&(oid, _), _| gc.is_marked(M_OBJ, oid));
        if self.prop_flags.len() != prev_pf {
            self.rebuild_non_writable_fast_sets();
        }
        self.proxy_targets.retain(|&oid, _| gc.is_marked(M_OBJ, oid));
        self.user_proto_owner.retain(|&oid, _| gc.is_marked(M_OBJ, oid));
        self.arr_class_id.retain(|&aid, _| gc.is_marked(M_ARR, aid));
        self.container_class_id.retain(|&k, _| Self::is_fn_prop_key_live(k, gc));
        self.array_holes.retain(|&aid, h| !h.is_empty() && gc.is_marked(M_ARR, aid));
        self.map_ht.retain(|&mid, _| gc.is_marked(M_MAP, mid));
        self.set_ht.retain(|&sid, _| gc.is_marked(M_SET, sid));
        self.sym_descs.retain(|&sid, _| gc.is_marked(M_STR, sid));
        self.sym_by_tag.retain(|_, &mut w| w.as_str_id().is_some_and(|sid| gc.is_marked(M_STR, sid)));
        self.import_meta_objs.retain(|_, &mut w| w.as_obj_id().is_some_and(|oid| gc.is_marked(M_OBJ, oid)));
        self.gen_states.retain(|&oid, _| gc.is_marked(M_OBJ, oid));
    }
}
