//! Event loop ticks, microtasks, DOM event bubbling, observers, and universal frame settler.

use super::BrowserTab;
use crate::agent_types::{effect_lane, ActionReceipt, EventLoopTick};
use crate::constants::vm_sentinels::{MAX_DOM_DEPTH, MAX_MICROTASK_DRAIN};
use crate::css_layout::RectU32;
use crate::html_dom::{DomNodeRole, MutationObserverInit, NodeId, ObserverId};
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_bytecode::RegOp;
use crate::reg_intrinsics::reg_webapi;
use crate::reg_vm::{is_catchable, NativeFn, RegVm};
use crate::zero_js_ast::JsTrap;
use std::collections::HashMap;
use std::time::Instant;

pub(super) const STAGE_ESM: usize = 0;
pub(super) const STAGE_STYLE: usize = 1;
pub(super) const STAGE_LAYOUT: usize = 2;
pub(super) const STAGE_OBSERVERS: usize = 3;
pub(super) const STAGE_PAINT: usize = 4;

pub(super) const fn stage_read_mask(stage: usize) -> u8 {
    match stage {
        STAGE_ESM => (1u8 << effect_lane::ESM) | (1u8 << effect_lane::NET),
        STAGE_STYLE | STAGE_LAYOUT => (1u8 << effect_lane::DOM) | (1u8 << effect_lane::CSS),
        STAGE_OBSERVERS => 1u8 << effect_lane::LAYOUT,
        STAGE_PAINT => {
            (1u8 << effect_lane::CSS) | (1u8 << effect_lane::LAYOUT) | (1u8 << effect_lane::NET)
        }
        _ => 0,
    }
}

fn stage_row_dirty(seen: &[u64; 6], epoch: &[u64; 6], mask: u8) -> bool {
    let mut dirty = false;
    for lane in 0..6 {
        if (mask & (1u8 << lane)) != 0 && seen[lane] != epoch[lane] {
            dirty = true;
        }
    }
    dirty
}

fn sync_stage_row_seen(seen: &mut [u64; 6], epoch: &[u64; 6], mask: u8) {
    for lane in 0..6 {
        if (mask & (1u8 << lane)) != 0 {
            seen[lane] = epoch[lane];
        }
    }
}

impl BrowserTab {
    pub(super) fn sync_stage_seen(&mut self, stage: usize, mask: u8) {
        sync_stage_row_seen(&mut self.stage_last_seen[stage], &self.effect_epoch, mask);
    }

    pub(super) fn sync_external_dirty_epochs(&mut self) {
        if self.doc.dirty_gen != self.last_synced_dom_gen {
            self.last_synced_dom_gen = self.doc.dirty_gen;
            self.effect_epoch[effect_lane::DOM] =
                self.effect_epoch[effect_lane::DOM].saturating_add(1);
        }
        if self.doc.style_gen != self.last_synced_style_gen
            || self.doc.adopted_style_gen != self.last_synced_adopted_gen
            || reg_webapi::has_dirty_css_styles(&self.vm)
        {
            self.last_synced_style_gen = self.doc.style_gen;
            self.last_synced_adopted_gen = self.doc.adopted_style_gen;
            self.effect_epoch[effect_lane::CSS] =
                self.effect_epoch[effect_lane::CSS].saturating_add(1);
        }
        if self.doc.layout_dirty_gen != self.last_synced_layout_gen {
            self.last_synced_layout_gen = self.doc.layout_dirty_gen;
            self.effect_epoch[effect_lane::DOM] =
                self.effect_epoch[effect_lane::DOM].saturating_add(1);
        }
        if self.doc.paint_dirty_gen != self.last_synced_paint_gen {
            self.last_synced_paint_gen = self.doc.paint_dirty_gen;
            self.effect_epoch[effect_lane::CSS] =
                self.effect_epoch[effect_lane::CSS].saturating_add(1);
        }
        if self.doc.dirty_gen != self.last_img_scan_dirty_gen
            && self.scan_dynamic_image_fetches() > 0
        {
            self.effect_epoch[effect_lane::NET] =
                self.effect_epoch[effect_lane::NET].saturating_add(1);
        }
        if self.drain_vm_requested_modules() {
            self.effect_epoch[effect_lane::ESM] =
                self.effect_epoch[effect_lane::ESM].saturating_add(1);
        }
    }

    fn make_dom_event_word(&mut self, event_name: &str, target: JsWord) -> JsWord {
        match self.vm.alloc_obj(None) {
            Ok(ev) => {
                let ev_str = self.vm.alloc_str(event_name.to_string());
                let _ = self.vm.set_own_slot_name(ev, "type", ev_str);
                let _ = self.vm.set_own_slot_name(ev, "target", target);
                let _ = self.vm.set_own_slot_name(ev, "currentTarget", target);
                ev
            }
            Err(_) => target,
        }
    }

    pub(super) fn drain_microtasks_or_record(
        &mut self,
        fault_prefix: &str,
        tick: &mut EventLoopTick,
    ) {
        if let Err(trap) = self.drain_microtasks_counted(tick) {
            self.hydration_faults.push(format!("{fault_prefix}:{trap:?}"));
            self.vm.microtasks.clear();
            self.vm.blocked_traps.push(trap);
        }
    }

    fn invoke_event_callbacks(
        &mut self,
        cbs: Vec<JsWord>,
        this_word: JsWord,
        ev: JsWord,
        fault_prefix: &str,
        mut tick: Option<&mut EventLoopTick>,
    ) {
        for h in cbs {
            let Some(fn_w) = Self::resolve_listener_fn(&mut self.vm, h) else {
                continue;
            };
            if fn_w.as_func_id().is_none() && fn_w.as_nat_id().is_none() {
                continue;
            }
            if let Some(t) = tick.as_deref_mut() {
                t.tasks_ran = t.tasks_ran.saturating_add(1);
            }
            self.vm.fuel_limit = self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
            if let Err(trap) = self.vm.call_word(fn_w, this_word, &[ev], Some(&mut self.doc)) {
                self.hydration_faults.push(format!("{fault_prefix}:{trap:?}"));
                self.vm.blocked_traps.push(trap);
            }
        }
    }

    pub(super) fn fire_target_event_with_prop(
        &mut self,
        node_id: usize,
        event_name: &str,
        target_word: JsWord,
        prop_name: Option<&str>,
        elem_expando_id: Option<u32>,
        fault_tag: &str,
        mut tick: Option<&mut EventLoopTick>,
    ) {
        let ev_lower = event_name.to_ascii_lowercase();
        let mut cbs: Vec<JsWord> = self
            .vm
            .listeners
            .iter()
            .filter(|b| b.node_id == node_id && b.event == ev_lower)
            .map(|b| b.handler)
            .collect();
        if let Some(pname) = prop_name {
            let sym = self.vm.syms.intern(pname);
            let prop_val = match elem_expando_id {
                Some(eid) => self.vm.get_elem_expando(eid, sym),
                None => self.vm.globals.get(&sym).copied(),
            };
            if let Some(h) = prop_val {
                if !h.is_nullish() && !cbs.contains(&h) {
                    cbs.push(h);
                }
            }
        }
        let had_cbs = !cbs.is_empty();
        if had_cbs {
            let ev = self.make_dom_event_word(event_name, target_word);
            self.invoke_event_callbacks(
                cbs,
                target_word,
                ev,
                &format!("{fault_tag}_trap"),
                tick.as_deref_mut(),
            );
        }
        if let Some(t) = tick {
            if had_cbs {
                self.drain_microtasks_or_record(&format!("{fault_tag}_microtask_trap"), t);
            }
        } else {
            let mut dummy = EventLoopTick::default();
            self.drain_microtasks_or_record(&format!("{fault_tag}_microtask_trap"), &mut dummy);
        }
    }

    fn fire_document_lifecycle_event(
        &mut self,
        event_name: &str,
        target: HostBuiltin,
        prop_global: Option<&str>,
        tick: &mut EventLoopTick,
    ) {
        let node_id = if target == HostBuiltin::Window {
            crate::webapi::webapi_events::WINDOW_EVENT_NODE_ID
        } else {
            self.doc.root
        };
        let target_word = JsWord::from_host(target);
        self.fire_target_event_with_prop(
            node_id,
            event_name,
            target_word,
            prop_global,
            None,
            &format!("lifecycle_{event_name}"),
            Some(tick),
        );
    }

    pub fn register_mutation_observer_handler(
        &mut self,
        target: NodeId,
        init: MutationObserverInit,
        handler_global: &str,
    ) -> Result<ObserverId, JsTrap> {
        let sym = self.vm.syms.intern(handler_global);
        let cb = self.vm.globals.get(&sym).copied().ok_or_else(|| {
            JsTrap::TypeError(format!("unknown MutationObserver handler: {handler_global}"))
        })?;
        let obs = self.doc.create_mutation_observer();
        self.doc.observe_mutations(obs, target, init)?;
        self.mutation_callbacks.insert(obs, cb);
        Ok(obs)
    }

    pub fn deliver_intersection_observers(&mut self) -> usize {
        let has_io = self
            .vm
            .syms
            .get(crate::constants::webapi::KEY_IO_INSTANCES)
            .and_then(|s| self.vm.globals.get(&s))
            .and_then(|w| w.as_arr_id())
            .and_then(|a| self.vm.arrays.get(a as usize))
            .is_some_and(|v| !v.is_empty());
        if !has_io {
            return 0;
        }
        let mut bounds = HashMap::new();
        for &(nid, rect) in &self.layout.clip_bounds {
            bounds.entry(nid).or_insert(rect);
        }
        for r in &self.layout.hit_regions {
            bounds.entry(r.node_id).or_insert(RectU32 {
                x: r.x,
                y: r.y,
                w: r.w,
                h: r.h,
            });
        }
        for node in &self.doc.nodes {
            if let Some((x, y, w, h)) = self.layout.bounds_of(node.id) {
                bounds.entry(node.id).or_insert(RectU32 { x, y, w, h });
            }
        }
        self.vm.fuel_limit = self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
        let delivered = reg_webapi::deliver_intersection_observers(
            &mut self.vm,
            &mut self.doc,
            &bounds,
            (self.viewport_w, self.viewport_h),
        );
        if delivered > 0 {
            let mut dummy = EventLoopTick::default();
            self.drain_microtasks_or_record("intersection_observer_microtask_trap", &mut dummy);
            self.sync_external_dirty_epochs();
        }
        delivered
    }

    fn resolve_listener_fn(vm: &mut RegVm, h: JsWord) -> Option<JsWord> {
        let Some(sid) = h.as_str_id() else {
            return Some(h);
        };
        let sym = vm.syms.intern(&vm.strings.get(sid as usize).cloned().unwrap_or_default());
        vm.globals.get(&sym).copied()
    }

    pub(super) fn sync_timer_deadlines(&mut self, now_ms: u64) {
        self.timer_due_ms
            .retain(|seq, _| self.vm.timers.iter().any(|t| t.seq == *seq));
        for t in &self.vm.timers {
            self.timer_due_ms
                .entry(t.seq)
                .or_insert_with(|| now_ms.saturating_add(t.delay_ms));
        }
    }

    fn drain_microtasks_counted(&mut self, tick: &mut EventLoopTick) -> Result<(), JsTrap> {
        for _ in 0..MAX_MICROTASK_DRAIN {
            if let Some(task) = self.vm.microtasks.pop_front() {
                tick.microtasks_run = tick.microtasks_run.saturating_add(1);
                self.vm.fuel_used = self.vm.fuel_used.saturating_add(1);
                if self.vm.fuel_used >= self.vm.policy.max_fuel {
                    self.vm.microtasks.clear();
                    return Err(JsTrap::FuelExhausted);
                }
                if let Some(cb) = task.cb {
                    self.vm.last_exc = JsWord::UNDEFINED;
                    if let Some(tp) = task.target_prom {
                        self.vm.pin_prom(tp);
                    }
                    let call_res = self.vm.call_word(
                        cb,
                        JsWord::UNDEFINED,
                        &[task.arg],
                        Some(&mut self.doc),
                    );
                    let settle_res = match call_res {
                        Ok(v) => match task.target_prom {
                            Some(tp) => self.vm.settle_promise(tp, false, v),
                            None => Ok(()),
                        },
                        Err(t) if is_catchable(&t) => {
                            if let Some(tp) = task.target_prom {
                                let ew = if self.vm.last_exc != JsWord::UNDEFINED {
                                    self.vm.last_exc
                                } else {
                                    self.vm.alloc_str(format!("{t:?}"))
                                };
                                self.vm.settle_promise(tp, true, ew)
                            } else {
                                Err(t)
                            }
                        }
                        Err(t) => Err(t),
                    };
                    if let Some(tp) = task.target_prom {
                        self.vm.unpin_prom(tp);
                    }
                    settle_res?;
                } else if let Some(tp) = task.target_prom {
                    self.vm.settle_promise(tp, task.is_reject, task.arg)?;
                }
            } else {
                let stats = reg_webapi::flush_microtask_observers_counted(
                    &mut self.vm,
                    Some(&mut self.doc),
                )?;
                tick.mutations_delivered = tick.mutations_delivered.saturating_add(stats.mutations);
                tick.custom_element_reactions =
                    tick.custom_element_reactions.saturating_add(stats.ce_reactions);
                let mut legacy_ran = false;
                if self.doc.mutation_observers.has_pending_records()
                    && !self.mutation_callbacks.is_empty()
                {
                    for (obs_id, recs) in self.doc.mutation_observers.drain_pending_batches() {
                        if let Some(&cb) = self.mutation_callbacks.get(&obs_id) {
                            legacy_ran = true;
                            tick.mutations_delivered =
                                tick.mutations_delivered.saturating_add(recs.len());
                            self.vm.call_word(
                                cb,
                                JsWord::UNDEFINED,
                                &[JsWord::from_int(recs.len() as i32)],
                                Some(&mut self.doc),
                            )?;
                        }
                    }
                }
                if self.vm.microtasks.is_empty()
                    && !legacy_ran
                    && stats.mutations == 0
                    && stats.ce_reactions == 0
                {
                    return Ok(());
                }
            }
        }
        if !self.vm.microtasks.is_empty() || self.doc.mutation_observers.has_pending_records() {
            self.vm.microtasks.clear();
            return Err(JsTrap::FuelExhausted);
        }
        Ok(())
    }

    pub fn tick_event_loop(
        &mut self,
        now_ms: u64,
        viewport_w: f32,
        viewport_h: f32,
        budget_us: u64,
    ) -> EventLoopTick {
        self.last_dirty_rect = None;
        self.tick_full_relayout = false;
        let now = self.last_tick_now_ms.max(now_ms);
        self.last_tick_now_ms = now;
        if viewport_w > 0.0 && viewport_h > 0.0 {
            let vw = viewport_w as u32;
            let vh = viewport_h as u32;
            if vw != self.viewport_w || vh != self.viewport_h {
                self.viewport_w = vw;
                self.viewport_h = vh;
                self.sync_vm_runtime_flags();
                let _ = reg_webapi::update_media_query_lists(&mut self.vm, Some(&mut self.doc));
                self.relayout();
            }
        }
        let dirty_before = self.doc.dirty_gen;
        let start = Instant::now();
        let mut tick = EventLoopTick::default();
        let tick_fuel_cap = self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
        self.vm.fuel_limit = tick_fuel_cap;
        self.drain_microtasks_or_record("tick_microtask_trap", &mut tick);
        if !self.dom_content_loaded_fired {
            self.deliver_pending_script_chunks(start, budget_us, &mut tick);
            self.drain_microtasks_or_record("tick_pre_dcl_microtask_trap", &mut tick);
            if self.pending_script_waiters.is_empty() {
                self.dom_content_loaded_fired = true;
                self.vm.doc_ready_state = "interactive";
                self.fire_document_lifecycle_event(
                    "readystatechange",
                    HostBuiltin::Document,
                    Some("onreadystatechange"),
                    &mut tick,
                );
                self.vm.fuel_limit = tick_fuel_cap;
                match crate::webapi::webapi_events::dispatch_live_dom_event(
                    &mut self.vm,
                    self.doc.root,
                    JsWord::from_host(HostBuiltin::Document),
                    "Event",
                    "DOMContentLoaded",
                    true,
                    false,
                    false,
                    true,
                    None,
                    Some(&mut self.doc),
                ) {
                    Ok((n, _)) if n > 0 => {
                        self.drain_microtasks_or_record(
                            "lifecycle_DOMContentLoaded_microtask_trap",
                            &mut tick,
                        );
                    }
                    Ok(_) => {}
                    Err(trap) => {
                        self.hydration_faults
                            .push(format!("lifecycle_DOMContentLoaded_trap:{trap:?}"));
                        self.vm.blocked_traps.push(trap);
                    }
                }
            }
        }
        self.deliver_pending_script_chunks(start, budget_us, &mut tick);

        for _ in 0..MAX_MICROTASK_DRAIN {
            let over_budget = tick.tasks_ran > 0
                && (self.vm.fuel_used >= tick_fuel_cap
                    || (budget_us > 0 && start.elapsed().as_micros() >= u128::from(budget_us)));
            if over_budget {
                break;
            }
            self.sync_timer_deadlines(now);
            let best = self
                .vm
                .timers
                .iter()
                .enumerate()
                .filter_map(|(idx, t)| {
                    let due = self.timer_due_ms.get(&t.seq).copied().unwrap_or(now);
                    (due <= now).then_some((idx, due, t.seq))
                })
                .min_by_key(|&(_, due, seq)| (due, seq));
            let Some((idx, _, _)) = best else { break };
            let timer = self.vm.timers.remove(idx);
            self.timer_due_ms.remove(&timer.seq);
            let t_args = self.vm.timer_args.remove(&timer.seq).unwrap_or_default();
            tick.tasks_ran = tick.tasks_ran.saturating_add(1);
            if reg_webapi::is_raf_timer(&self.vm, timer.cb) {
                tick.raf_run = tick.raf_run.saturating_add(1);
            }
            self.vm.fuel_limit = tick_fuel_cap;
            let call_res = self.vm.call_word(
                timer.cb,
                JsWord::UNDEFINED,
                &t_args,
                Some(&mut self.doc),
            );
            if let Err(trap) = call_res {
                self.hydration_faults.push(format!("tick_timer_trap:{trap:?}"));
                self.vm.blocked_traps.push(trap);
            }
            self.drain_microtasks_or_record("tick_post_timer_microtask_trap", &mut tick);
            self.deliver_pending_script_chunks(start, budget_us, &mut tick);
        }

        if !self.window_load_fired && self.pending_script_waiters.is_empty() {
            self.window_load_fired = true;
            self.vm.doc_ready_state = "complete";
            self.fire_document_lifecycle_event(
                "readystatechange",
                HostBuiltin::Document,
                Some("onreadystatechange"),
                &mut tick,
            );
            self.fire_document_lifecycle_event(
                "load",
                HostBuiltin::Window,
                Some("onload"),
                &mut tick,
            );
            self.fire_static_body_onload_if_needed(&mut tick);
            self.deliver_pending_script_chunks(start, budget_us, &mut tick);
        }

        if self.dispatch_dynamic_stylesheet_loads() > 0 {
            self.drain_microtasks_or_record("tick_stylesheet_microtask_trap", &mut tick);
        }
        self.relayout_if_dirty();
        match reg_webapi::evaluate_viewport_observers(
            &mut self.vm,
            &mut self.doc,
            &self.layout,
            viewport_w,
            viewport_h,
        ) {
            Ok((int_cnt, res_cnt)) => {
                self.stage_last_seen[STAGE_OBSERVERS][effect_lane::LAYOUT] =
                    self.effect_epoch[effect_lane::LAYOUT];
                tick.intersections_delivered = tick.intersections_delivered.saturating_add(int_cnt);
                tick.resizes_delivered = tick.resizes_delivered.saturating_add(res_cnt);
                if int_cnt > 0 || res_cnt > 0 {
                    self.drain_microtasks_or_record("tick_observer_microtask_trap", &mut tick);
                    self.relayout_if_dirty();
                }
            }
            Err(trap) => {
                self.hydration_faults.push(format!("tick_observer_trap:{trap:?}"));
                self.vm.blocked_traps.push(trap);
            }
        }
        let (esm_dirty, _) = self.drain_and_settle_esm("tick_esm", Some(&mut tick), 16);
        if esm_dirty {
            self.effect_epoch[effect_lane::ESM] =
                self.effect_epoch[effect_lane::ESM].saturating_add(1);
            self.relayout_if_dirty();
        }
        self.sync_external_dirty_epochs();
        for stage in [STAGE_ESM, STAGE_STYLE, STAGE_LAYOUT, STAGE_PAINT] {
            self.sync_stage_seen(stage, stage_read_mask(stage));
        }
        if !self.vm.pending_dynamic_imports.is_empty()
            || !self.vm.microtasks.is_empty()
            || self.doc.mutation_observers.has_pending_records()
            || (self.script_loader.is_some() && !self.module_graph.pending_queue.is_empty())
        {
            if self.effect_epoch[effect_lane::ESM] == 0 {
                self.effect_epoch[effect_lane::ESM] = 1;
            }
            self.stage_last_seen[STAGE_ESM][effect_lane::ESM] =
                self.effect_epoch[effect_lane::ESM].saturating_sub(1);
        }

        self.sync_timer_deadlines(now);
        tick.timers_pending = self.vm.timers.len();
        tick.next_timer_ms = self
            .vm
            .timers
            .iter()
            .filter_map(|t| self.timer_due_ms.get(&t.seq).copied())
            .min()
            .map(|due| due.saturating_sub(now));
        tick.dom_dirty = self.doc.dirty_gen != dirty_before;
        if tick.dom_dirty || tick.tasks_ran > 0 || tick.microtasks_run > 0 {
            self.invalidate_state_hash();
        }
        if !self.tick_full_relayout {
            if let Some([x, y, w, h]) = self.last_dirty_rect {
                tick.dirty_rect_x = x;
                tick.dirty_rect_y = y;
                tick.dirty_rect_w = w;
                tick.dirty_rect_h = h;
            }
        }
        tick
    }

    pub(super) fn step_turn(&mut self) -> Result<(), JsTrap> {
        let mut dummy = EventLoopTick::default();
        self.drain_microtasks_counted(&mut dummy)
    }

    fn collect_composed_path_ids(
        doc: &crate::html_dom::Document,
        target: NodeId,
        out: &mut [NodeId; MAX_DOM_DEPTH],
    ) -> usize {
        let mut cur = Some(target);
        let mut len = 0usize;
        while let Some(nid) = cur {
            if len >= MAX_DOM_DEPTH {
                break;
            }
            let Some(node) = doc.node(nid) else {
                break;
            };
            out[len] = nid;
            len = len.saturating_add(1);
            cur = match node.node_role {
                DomNodeRole::ShadowRoot { host, .. } => Some(host),
                _ => node.parent,
            };
        }
        len
    }

    fn pure_noop_listener_fuel(vm: &RegVm, handler: JsWord) -> Option<u64> {
        if handler.as_obj_id().is_some() || handler.as_str_id().is_some() {
            return None;
        }
        if let Some(fid) = handler.as_func_id() {
            let cl = vm.closures.get(fid as usize)?;
            let proto = vm.protos.get(cl.proto_id as usize)?;
            let code = &proto.code;
            if code.is_async || code.is_generator || code.ops.is_empty() {
                return None;
            }
            let mut fuel = 1u64;
            for &inst in &code.ops {
                fuel = fuel.saturating_add(1);
                match RegOp::from_u8(inst.op_u8()) {
                    Some(RegOp::LoadConst | RegOp::LoadInt | RegOp::Move) => {}
                    Some(RegOp::LoadSpec) if inst.b() <= 3 => {}
                    Some(RegOp::Return) => return Some(fuel),
                    _ => return None,
                }
            }
            return None;
        }
        if let Some(nid) = handler.as_nat_id() {
            return match vm.native_fns.get(nid as usize) {
                Some(NativeFn::Noop | NativeFn::ConstReturn(_) | NativeFn::ReturnThis) => Some(0),
                _ => None,
            };
        }
        None
    }

    fn try_dispatch_pure_noop(&mut self, target_node: NodeId, low: &str) -> Option<usize> {
        if low == "input"
            || self.vm.call_depth >= self.vm.policy.max_call_depth
            || self.vm.rust_reentry_depth >= 40
            || self.vm.pending_resume_frame.is_some()
            || self.vm.pending_resume_gen.is_some()
        {
            return None;
        }
        if !self.vm.listeners.iter().any(|b| b.event == low) {
            return Some(0);
        }
        let mut path_ids = [0usize; MAX_DOM_DEPTH];
        let mut path_len = Self::collect_composed_path_ids(&self.doc, target_node, &mut path_ids);
        if low != "load" && path_len > 0 && path_ids[path_len - 1] == self.doc.root {
            if path_len >= MAX_DOM_DEPTH {
                return None;
            }
            path_ids[path_len] = crate::webapi::webapi_events::WINDOW_EVENT_NODE_ID;
            path_len = path_len.saturating_add(1);
        }
        let path_slice = &path_ids[..path_len];
        let mut fired = 0usize;
        let mut fuel = 0u64;
        for b in &self.vm.listeners {
            if b.event != low || !path_slice.contains(&b.node_id) {
                continue;
            }
            if b.once {
                return None;
            }
            let cost = Self::pure_noop_listener_fuel(&self.vm, b.handler)?;
            fired = fired.saturating_add(1);
            fuel = fuel.saturating_add(cost);
        }
        if fuel > 0 && self.vm.fuel_used.saturating_add(fuel) >= self.vm.fuel_limit {
            return None;
        }
        self.vm.fuel_used = self.vm.fuel_used.saturating_add(fuel);
        Some(fired)
    }

    pub(super) fn dispatch_bubbled(
        &mut self,
        target_node: NodeId,
        event_name: &str,
    ) -> ActionReceipt {
        self.epoch = self.epoch.saturating_add(1);
        let low_owned;
        let low = if event_name.bytes().any(|b| b.is_ascii_uppercase()) {
            low_owned = event_name.to_ascii_lowercase();
            low_owned.as_str()
        } else {
            event_name
        };
        let (mut handlers_fired, mut trapped) = (0usize, false);
        if let Some(noop_fired) = self.try_dispatch_pure_noop(target_node, low) {
            handlers_fired = noop_fired;
            if low == "click" {
                match crate::webapi::webapi_events::run_click_default_activation(
                    &mut self.vm,
                    target_node,
                    true,
                    Some(&mut self.doc),
                ) {
                    Ok(act_fired) => {
                        handlers_fired = handlers_fired.saturating_add(act_fired);
                    }
                    Err(trap) => {
                        self.vm.blocked_traps.push(trap);
                        trapped = true;
                    }
                }
            }
        } else {
            let target_w = JsWord::from_elem_id(target_node as u32);
            let (iface, cancelable) = if low == "click" {
                ("MouseEvent", true)
            } else {
                ("Event", low != "input" && low != "change")
            };
            match crate::webapi::webapi_events::dispatch_live_dom_event(
                &mut self.vm,
                target_node,
                target_w,
                iface,
                low,
                true,
                cancelable,
                true,
                true,
                None,
                Some(&mut self.doc),
            ) {
                Ok((fired, default_prevented)) => {
                    handlers_fired = handlers_fired.saturating_add(fired);
                    if low == "click" && !default_prevented {
                        match crate::webapi::webapi_events::run_click_default_activation(
                            &mut self.vm,
                            target_node,
                            true,
                            Some(&mut self.doc),
                        ) {
                            Ok(act_fired) => {
                                handlers_fired = handlers_fired.saturating_add(act_fired);
                            }
                            Err(trap) => {
                                self.vm.blocked_traps.push(trap);
                                trapped = true;
                            }
                        }
                    } else if low == "input" {
                        match crate::webapi::webapi_events::dispatch_live_dom_event(
                            &mut self.vm,
                            target_node,
                            target_w,
                            "Event",
                            "change",
                            true,
                            false,
                            false,
                            true,
                            None,
                            Some(&mut self.doc),
                        ) {
                            Ok((chg_fired, _)) => {
                                handlers_fired = handlers_fired.saturating_add(chg_fired);
                            }
                            Err(trap) => {
                                self.vm.blocked_traps.push(trap);
                                trapped = true;
                            }
                        }
                    }
                }
                Err(trap) => {
                    self.vm.blocked_traps.push(trap);
                    trapped = true;
                }
            }
        }
        if !trapped {
            if let Err(trap) = self.step_turn() {
                self.vm.microtasks.clear();
                self.vm.blocked_traps.push(trap);
            }
        } else {
            self.vm.microtasks.clear();
        }
        let was_dirty = self.doc.dirty_gen != self.last_layout_dirty_gen
            || self.doc.layout_dirty_gen != self.last_layout_gen
            || self.doc.paint_dirty_gen != self.last_paint_gen
            || reg_webapi::has_dirty_css_styles(&self.vm)
            || !self.vm.requested_modules.is_empty();
        if was_dirty {
            self.relayout_if_dirty();
            self.sync_external_dirty_epochs();
        }
        self.invalidate_state_hash();

        ActionReceipt {
            epoch: self.epoch,
            target_node,
            handlers_fired,
            console_logs: self.vm.console_logs().to_vec(),
            blocked_traps: self.vm.blocked_traps().to_vec(),
            egress_attempts: self.vm.egress_attempts().to_vec(),
            state_sha256: self.state_sha256(),
        }
    }

    pub fn settle_universal_frame(&mut self, max_cycles: u8) -> u8 {
        self.sync_external_dirty_epochs();
        if !self.vm.microtasks.is_empty() || self.doc.mutation_observers.has_pending_records() {
            self.effect_epoch[effect_lane::ESM] =
                self.effect_epoch[effect_lane::ESM].saturating_add(1);
        }
        let mut cycles = 0u8;
        while cycles < max_cycles {
            let mut any_ran = false;
            for stage in 0..5 {
                let read_mask = stage_read_mask(stage);
                if !stage_row_dirty(&self.stage_last_seen[stage], &self.effect_epoch, read_mask) {
                    continue;
                }
                any_ran = true;
                self.stage_run_counts[stage] = self.stage_run_counts[stage].saturating_add(1);
                self.run_universal_stage(stage);
            }
            if !any_ran {
                break;
            }
            cycles = cycles.saturating_add(1);
        }
        if cycles > 0 {
            self.sync_timer_deadlines(self.last_tick_now_ms);
            self.invalidate_state_hash();
        }
        cycles
    }

    fn run_universal_stage(&mut self, stage: usize) {
        match stage {
            STAGE_ESM => self.run_stage_esm(),
            STAGE_STYLE => self.run_stage_style(),
            STAGE_LAYOUT => self.run_stage_layout(),
            STAGE_OBSERVERS => self.run_stage_observers(),
            STAGE_PAINT => self.run_stage_paint(),
            _ => {}
        }
    }

    fn run_stage_esm(&mut self) {
        self.sync_dynamic_import_maps();
        let mut new_dyn = self.drain_vm_requested_modules();
        let fetched = self.pump_module_loader();
        let (_, ran_any) = self.evaluate_ready_module_roots();
        self.sync_bare_module_aliases();
        self.sync_module_records();
        let mut dummy = EventLoopTick::default();
        if !self.vm.microtasks.is_empty() || self.doc.mutation_observers.has_pending_records() {
            self.vm.fuel_limit = self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
            self.drain_microtasks_or_record("settler_esm_microtask_trap", &mut dummy);
        }
        if self.drain_vm_requested_modules() {
            new_dyn = true;
        }
        self.sync_bare_module_aliases();
        self.sync_module_records();
        if !self.vm.microtasks.is_empty() || self.doc.mutation_observers.has_pending_records() {
            self.vm.fuel_limit = self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
            self.drain_microtasks_or_record("settler_esm_post_microtask_trap", &mut dummy);
            if self.drain_vm_requested_modules() {
                new_dyn = true;
            }
        }
        let more_pending = !self.vm.microtasks.is_empty()
            || self.doc.mutation_observers.has_pending_records()
            || (self.script_loader.is_some() && !self.module_graph.pending_queue.is_empty());
        if new_dyn || ran_any > 0 || more_pending {
            self.effect_epoch[effect_lane::ESM] =
                self.effect_epoch[effect_lane::ESM].saturating_add(1);
        }
        if fetched {
            self.effect_epoch[effect_lane::NET] =
                self.effect_epoch[effect_lane::NET].saturating_add(1);
        }
        self.sync_external_dirty_epochs();
        self.sync_stage_seen(STAGE_ESM, stage_read_mask(STAGE_ESM));
        if new_dyn || more_pending {
            self.stage_last_seen[STAGE_ESM][effect_lane::ESM] =
                self.effect_epoch[effect_lane::ESM].saturating_sub(1);
        }
    }

    fn run_stage_style(&mut self) {
        let css_links = self.dispatch_dynamic_stylesheet_loads();
        if css_links > 0 {
            self.effect_epoch[effect_lane::ESM] =
                self.effect_epoch[effect_lane::ESM].saturating_add(1);
        }
        let had_dirty = reg_webapi::has_dirty_css_styles(&self.vm);
        let _ = reg_webapi::sync_dirty_css_styles(&mut self.vm, &mut self.doc);
        let style_changed = had_dirty
            || css_links > 0
            || self.doc.style_gen != self.last_synced_style_gen
            || self.doc.adopted_style_gen != self.last_synced_adopted_gen
            || self.cached_css.as_ref().is_none_or(|c| {
                c.dark_mode != self.prefers_dark
                    || c.viewport_w != self.viewport_w
                    || c.viewport_h != self.viewport_h
                    || c.style_gen != self.doc.style_gen
                    || c.adopted_style_gen != self.doc.adopted_style_gen
            });
        if style_changed {
            self.last_synced_style_gen = self.doc.style_gen;
            self.last_synced_adopted_gen = self.doc.adopted_style_gen;
            self.effect_epoch[effect_lane::CSS] =
                self.effect_epoch[effect_lane::CSS].saturating_add(1);
        }
        self.sync_stage_seen(STAGE_STYLE, stage_read_mask(STAGE_STYLE));
    }

    fn run_stage_layout(&mut self) {
        let need_full = self.doc.layout_dirty_gen != self.last_layout_gen
            || self.doc.dirty_gen != self.last_layout_dirty_gen
            || self.cached_css.as_ref().is_none_or(|c| {
                c.dark_mode != self.prefers_dark
                    || c.viewport_w != self.viewport_w
                    || c.viewport_h != self.viewport_h
                    || c.style_gen != self.doc.style_gen
                    || c.adopted_style_gen != self.doc.adopted_style_gen
            });
        if need_full {
            self.relayout();
        } else if self.doc.paint_dirty_gen != self.last_paint_gen && !self.patch_paint_only() {
            self.relayout();
        }
        self.last_synced_dom_gen = self.doc.dirty_gen;
        self.last_synced_layout_gen = self.doc.layout_dirty_gen;
        self.last_synced_paint_gen = self.doc.paint_dirty_gen;
        self.sync_stage_seen(STAGE_LAYOUT, stage_read_mask(STAGE_LAYOUT));
    }

    fn run_stage_observers(&mut self) {
        let vw = self.viewport_w.max(1) as f32;
        let vh = self.viewport_h.max(1) as f32;
        self.vm.fuel_limit = self.vm.fuel_used.saturating_add(self.vm.policy.max_fuel);
        match reg_webapi::evaluate_viewport_observers(
            &mut self.vm,
            &mut self.doc,
            &self.layout,
            vw,
            vh,
        ) {
            Ok((int_cnt, res_cnt)) => {
                if int_cnt > 0 || res_cnt > 0 {
                    let mut dummy = EventLoopTick::default();
                    self.drain_microtasks_or_record(
                        "settler_observer_microtask_trap",
                        &mut dummy,
                    );
                    if self.drain_vm_requested_modules() {
                        self.effect_epoch[effect_lane::ESM] =
                            self.effect_epoch[effect_lane::ESM].saturating_add(1);
                    }
                    self.sync_external_dirty_epochs();
                }
            }
            Err(trap) => {
                self.hydration_faults.push(format!("settler_observer_trap:{trap:?}"));
                self.vm.blocked_traps.push(trap);
            }
        }
        self.sync_stage_seen(STAGE_OBSERVERS, stage_read_mask(STAGE_OBSERVERS));
    }

    fn run_stage_paint(&mut self) {
        if self.doc.paint_dirty_gen != self.last_paint_gen && !self.patch_paint_only() {
            self.relayout();
        }
        self.last_synced_paint_gen = self.doc.paint_dirty_gen;
        self.sync_stage_seen(STAGE_PAINT, stage_read_mask(STAGE_PAINT));
    }
}
