//! Naturally agentic BrowserTab with ZeroJS execution and CoW speculative forking.

mod esm_loader;
mod event_loop;
mod page_load;
mod paint_layout;
mod url_airlock;
#[cfg(test)]
mod tests;

pub use super::canonical_url::CanonicalHttpUrl;
pub use crate::agent_types::{
    effect_lane, ActionReceipt, AgentAction, AgentNode, AgentRole, AgentSnapshot, BrowserError,
    EffectEpoch, EventLoopTick, MediaChunk, PageLoadReport, PendingFetchReq, PendingScriptChunk,
    ScriptFault,
};
use crate::agent_types::{classify_agent_role, compute_label, hash_tab_state};
use crate::browser::module_loader::ModuleGraphState;
use crate::constants::vm_sentinels::{KEY_ASYNC_FETCH_FLAG, KEY_COOP_LOOP_FLAG};
use crate::css_cascade::StyleV2;
use crate::css_layout::LayoutScene;
use crate::html5_forms::form_submit_url as build_form_submit_url;
use crate::html_dom::{Document, DomEvent, EventDispatchResult, NodeId, NodeKind, ObserverId};
use crate::nanbox::JsWord;
use crate::reg_intrinsics::reg_webapi;
use crate::reg_vm::{FetchHook, RegVm};
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::{JsPolicy, JsVal};
use esm_loader::ModuleRecord;
use paint_layout::CachedStylesheet;
use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
pub use url_airlock::{decode_data_js_url, resolve_document_base_url, resolve_script_url};

#[derive(Clone, Debug)]
pub struct BrowserTab {
    pub(in crate::browser::agent_dom) url: String,
    pub(in crate::browser::agent_dom) epoch: u64,
    pub(in crate::browser::agent_dom) viewport_w: u32,
    pub(in crate::browser::agent_dom) viewport_h: u32,
    pub(in crate::browser::agent_dom) stylesheet: String,
    pub(in crate::browser::agent_dom) doc: Document,
    pub(in crate::browser::agent_dom) vm: RegVm,
    pub(in crate::browser::agent_dom) layout: LayoutScene,
    pub(in crate::browser::agent_dom) cached_css: Option<CachedStylesheet>,
    pub(in crate::browser::agent_dom) layout_styles: Vec<StyleV2>,
    pub(in crate::browser::agent_dom) node_to_paint_cmd: Vec<Vec<usize>>,
    pub(in crate::browser::agent_dom) inline_color_mask: Vec<u8>,
    pub(in crate::browser::agent_dom) last_layout_dirty_gen: u64,
    pub(in crate::browser::agent_dom) last_layout_gen: u64,
    pub(in crate::browser::agent_dom) last_paint_gen: u64,
    pub(in crate::browser::agent_dom) last_dirty_rect: Option<[i32; 4]>,
    pub(in crate::browser::agent_dom) tick_full_relayout: bool,
    pub(in crate::browser::agent_dom) mutation_callbacks: BTreeMap<ObserverId, JsWord>,
    pub(in crate::browser::agent_dom) fixtures: BTreeMap<String, String>,
    pub(in crate::browser::agent_dom) fetch_hook: Option<FetchHook>,
    pub(in crate::browser::agent_dom) script_loader: Option<FetchHook>,
    pub(in crate::browser::agent_dom) max_data_scripts: Option<usize>,
    pub(in crate::browser::agent_dom) async_fetch_enabled: bool,
    pub(in crate::browser::agent_dom) cooperative_event_loop: bool,
    pub(in crate::browser::agent_dom) prefers_dark: bool,
    pub(in crate::browser::agent_dom) host_env: crate::host_env::HostEnv,
    pub(in crate::browser::agent_dom) effect_epoch: EffectEpoch,
    pub(in crate::browser::agent_dom) stage_last_seen: [EffectEpoch; 5],
    pub(in crate::browser::agent_dom) stage_run_counts: [u64; 5],
    pub(in crate::browser::agent_dom) last_synced_dom_gen: u64,
    pub(in crate::browser::agent_dom) last_synced_style_gen: u64,
    pub(in crate::browser::agent_dom) last_synced_adopted_gen: u64,
    pub(in crate::browser::agent_dom) last_synced_layout_gen: u64,
    pub(in crate::browser::agent_dom) last_synced_paint_gen: u64,
    pub(in crate::browser::agent_dom) last_img_scan_dirty_gen: u64,
    pub(in crate::browser::agent_dom) seen_image_urls: HashSet<String>,
    pub(in crate::browser::agent_dom) module_graph: ModuleGraphState,
    pub(in crate::browser::agent_dom) module_records: BTreeMap<String, ModuleRecord>,
    pub(in crate::browser::agent_dom) preseeded_modules: BTreeMap<String, String>,
    pub(in crate::browser::agent_dom) seen_importmap_nodes: HashSet<NodeId>,
    pub(in crate::browser::agent_dom) seen_stylesheet_links: HashSet<NodeId>,
    pub(in crate::browser::agent_dom) bare_module_aliases: Vec<(String, String)>,
    pub(in crate::browser::agent_dom) module_scripts_executed: usize,
    pub(in crate::browser::agent_dom) timer_due_ms: BTreeMap<u64, u64>,
    pub(in crate::browser::agent_dom) last_tick_now_ms: u64,
    pub(in crate::browser::agent_dom) dom_content_loaded_fired: bool,
    pub(in crate::browser::agent_dom) window_load_fired: bool,
    pub(in crate::browser::agent_dom) static_body_onload: Option<String>,
    pub(in crate::browser::agent_dom) pending_script_waiters: BTreeMap<u64, (NodeId, String)>,
    pub(in crate::browser::agent_dom) hydration_faults: Vec<String>,
    pub(in crate::browser::agent_dom) load_page_faults: Vec<ScriptFault>,
    pub(in crate::browser::agent_dom) state_sha256: Cell<[u8; 32]>,
    pub(in crate::browser::agent_dom) state_hash_dirty: Cell<bool>,
}

impl BrowserTab {
    pub fn new(viewport_w: u32, viewport_h: u32) -> Self {
        let mut doc = Document::empty();
        doc.allow_dynamic_style = true;
        doc.allow_airlocked_script_src = true;
        let vm = RegVm::new(JsPolicy::default());
        let mut tab = Self {
            url: "about:blank".to_string(),
            epoch: 0,
            viewport_w,
            viewport_h,
            stylesheet: String::new(),
            doc,
            vm,
            layout: LayoutScene {
                viewport_w,
                viewport_h,
                content_h: viewport_h,
                paint_cmds: Vec::new(),
                hit_regions: Vec::new(),
                clip_bounds: Vec::new(),
            },
            cached_css: None,
            layout_styles: Vec::new(),
            node_to_paint_cmd: Vec::new(),
            inline_color_mask: Vec::new(),
            last_layout_dirty_gen: 0,
            last_layout_gen: 0,
            last_paint_gen: 0,
            last_dirty_rect: None,
            tick_full_relayout: false,
            mutation_callbacks: BTreeMap::new(),
            fixtures: BTreeMap::new(),
            fetch_hook: None,
            script_loader: None,
            max_data_scripts: None,
            async_fetch_enabled: false,
            cooperative_event_loop: false,
            prefers_dark: false,
            host_env: crate::host_env::HostEnv::detect(),
            effect_epoch: [0; 6],
            stage_last_seen: [[0; 6]; 5],
            stage_run_counts: [0; 5],
            last_synced_dom_gen: 0,
            last_synced_style_gen: 0,
            last_synced_adopted_gen: 0,
            last_synced_layout_gen: 0,
            last_synced_paint_gen: 0,
            last_img_scan_dirty_gen: 0,
            seen_image_urls: HashSet::new(),
            module_graph: ModuleGraphState::default(),
            module_records: BTreeMap::new(),
            preseeded_modules: BTreeMap::new(),
            seen_importmap_nodes: HashSet::new(),
            seen_stylesheet_links: HashSet::new(),
            bare_module_aliases: Vec::new(),
            module_scripts_executed: 0,
            timer_due_ms: BTreeMap::new(),
            last_tick_now_ms: 0,
            dom_content_loaded_fired: false,
            window_load_fired: false,
            static_body_onload: None,
            pending_script_waiters: BTreeMap::new(),
            hydration_faults: Vec::new(),
            load_page_faults: Vec::new(),
            state_sha256: Cell::new([0u8; 32]),
            state_hash_dirty: Cell::new(true),
        };
        tab.sync_vm_runtime_flags();
        tab.relayout();
        tab.invalidate_state_hash();
        tab
    }

    pub(super) fn sync_vm_runtime_flags(&mut self) {
        self.vm.viewport_w = self.viewport_w.max(1);
        self.vm.viewport_h = self.viewport_h.max(1);
        self.vm.set_host_env(self.host_env.clone());
        let vp_sym = self.vm.syms.intern(reg_webapi::KEY_MEDIA_VIEWPORT_READY);
        self.vm.globals.insert(vp_sym, JsWord::TRUE);
        let dark_sym = self.vm.syms.intern(reg_webapi::KEY_PREFERS_DARK);
        if self.prefers_dark {
            self.vm.globals.insert(dark_sym, JsWord::TRUE);
        } else {
            self.vm.globals.remove(&dark_sym);
        }
        let async_sym = self.vm.syms.intern(KEY_ASYNC_FETCH_FLAG);
        if self.async_fetch_enabled {
            self.vm.globals.insert(async_sym, JsWord::TRUE);
        } else {
            self.vm.globals.remove(&async_sym);
        }
        let coop_sym = self.vm.syms.intern(KEY_COOP_LOOP_FLAG);
        if self.cooperative_event_loop {
            self.vm.globals.insert(coop_sym, JsWord::TRUE);
        } else {
            self.vm.globals.remove(&coop_sym);
        }
        let loader_sym = self.vm.syms.intern("\x01script_loader");
        if self.script_loader.is_some() {
            self.vm.globals.insert(loader_sym, JsWord::TRUE);
        } else {
            self.vm.globals.remove(&loader_sym);
        }
    }

    pub fn prefers_dark(&self) -> bool {
        self.prefers_dark
    }

    pub fn set_prefers_dark(&mut self, dark: bool) {
        if self.prefers_dark == dark {
            return;
        }
        self.prefers_dark = dark;
        self.cached_css = None;
        self.sync_vm_runtime_flags();
        self.refresh_media_queries_and_layout();
    }

    pub fn host_env(&self) -> &crate::host_env::HostEnv {
        self.vm.host_env()
    }

    pub fn set_host_env(&mut self, env: crate::host_env::HostEnv) {
        self.host_env = env.clone();
        self.vm.set_host_env(env);
    }

    pub fn set_viewport_metrics(&mut self, dpr: f64, scroll_x: f64, scroll_y: f64) {
        self.vm.set_viewport_metrics(dpr, scroll_x, scroll_y);
        self.host_env = self.vm.host_env().clone();
    }

    pub fn effect_epoch(&self) -> EffectEpoch {
        self.effect_epoch
    }

    pub fn stage_run_counts(&self) -> [u64; 5] {
        self.stage_run_counts
    }

    pub fn stage_last_seen(&self) -> &[EffectEpoch; 5] {
        &self.stage_last_seen
    }

    pub fn module_scripts_executed(&self) -> usize {
        self.module_scripts_executed
    }

    pub fn set_async_fetch_enabled(&mut self, enabled: bool) {
        self.async_fetch_enabled = enabled;
        self.sync_vm_runtime_flags();
    }

    pub fn set_cooperative_event_loop(&mut self, enabled: bool) {
        self.cooperative_event_loop = enabled;
        self.sync_vm_runtime_flags();
    }

    pub fn hydration_faults(&self) -> &[String] {
        &self.hydration_faults
    }

    pub fn load_page_faults(&self) -> &[ScriptFault] {
        &self.load_page_faults
    }

    pub(super) fn record_script_fault(&mut self, script_index: usize, src: &str, error: String) {
        self.hydration_faults
            .push(format!("script_fault[{script_index}]:{src}:{error}"));
        self.load_page_faults.push(ScriptFault {
            script_index,
            src: src.to_string(),
            error,
        });
    }

    pub(super) fn eval_page_script_checked(
        &mut self,
        script_index: usize,
        src_label: &str,
        source: &str,
    ) -> Result<(), JsTrap> {
        self.eval_page_script_with_node(script_index, None, src_label, source)
    }

    pub(super) fn eval_page_script_with_node(
        &mut self,
        script_index: usize,
        node_id: Option<NodeId>,
        src_label: &str,
        source: &str,
    ) -> Result<(), JsTrap> {
        let max_bytes = self.vm.policy().max_script_bytes;
        if source.len() > max_bytes {
            let trap = JsTrap::RuntimeError(format!(
                "script_bytes_exceeded:{}>{max_bytes}",
                source.len()
            ));
            let err = format!("{trap:?}");
            self.vm.blocked_traps.push(trap.clone());
            self.record_script_fault(script_index, src_label, err);
            return Err(trap);
        }
        self.vm.set_current_script_node(node_id);
        let res = self.vm.eval_ts_with_doc(source, Some(&mut self.doc));
        self.vm.set_current_script_node(None);
        match res {
            Ok(_) => Ok(()),
            Err(trap) => {
                if self.vm.blocked_traps.last() != Some(&trap) {
                    self.vm.blocked_traps.push(trap.clone());
                }
                self.record_script_fault(script_index, src_label, format!("{trap:?}"));
                Err(trap)
            }
        }
    }

    pub(super) fn finish_dom_mutation(&mut self) {
        self.sync_timer_deadlines(self.last_tick_now_ms);
        self.relayout_if_dirty();
        self.sync_external_dirty_epochs();
        self.invalidate_state_hash();
    }

    pub fn eval_zerojs(&mut self, script: &str) -> Result<JsVal, JsTrap> {
        let res = self
            .vm
            .eval_ts_with_doc(script, Some(&mut self.doc))
            .map(|w| self.vm.word_to_jsval(w));
        self.finish_dom_mutation();
        res
    }

    pub fn fork_cow(&self) -> Self {
        let mut cloned = self.clone();
        cloned.epoch = cloned.epoch.saturating_add(1);
        cloned.invalidate_state_hash();
        cloned
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn document_base_url(&self) -> String {
        resolve_document_base_url(&self.doc, &self.url)
    }

    pub fn epoch(&self) -> u64 {
        self.epoch
    }

    pub fn document(&self) -> &Document {
        &self.doc
    }

    pub fn document_mut(&mut self) -> &mut Document {
        self.state_hash_dirty.set(true);
        &mut self.doc
    }

    pub fn vm_mut(&mut self) -> &mut RegVm {
        self.state_hash_dirty.set(true);
        &mut self.vm
    }

    pub fn layout(&self) -> &LayoutScene {
        &self.layout
    }

    pub fn console_logs(&self) -> &[String] {
        self.vm.console_logs()
    }

    pub fn blocked_traps(&self) -> &[JsTrap] {
        self.vm.blocked_traps()
    }

    pub fn egress_attempts(&self) -> &[String] {
        self.vm.egress_attempts()
    }

    pub fn fuel_used(&self) -> u64 {
        self.vm.fuel_used()
    }

    pub fn heap_objects(&self) -> usize {
        self.vm.heap_len()
    }

    pub fn policy(&self) -> &JsPolicy {
        self.vm.policy()
    }

    pub fn agent_snapshot(&self) -> AgentSnapshot {
        let mut nodes = Vec::new();
        let mut next_id: u32 = 1;
        for dom_node in &self.doc.nodes {
            let NodeKind::Element(el) = &dom_node.kind else {
                continue;
            };
            let Some(bounds) = self.layout.bounds_of(dom_node.id) else {
                continue;
            };
            let Some(role) = classify_agent_role(&self.doc, dom_node.id, el) else {
                continue;
            };
            let label = compute_label(&self.doc, dom_node.id, el);
            nodes.push(AgentNode {
                action_id: next_id,
                node_id: dom_node.id,
                role,
                dom_id: el.id.clone(),
                label,
                value: el.value.clone(),
                bounds,
            });
            next_id = next_id.saturating_add(1);
        }
        AgentSnapshot {
            url: self.url.clone(),
            epoch: self.epoch,
            nodes,
            state_sha256: self.state_sha256(),
        }
    }

    pub fn set_input_value(&mut self, nid: NodeId, val: &str) -> bool {
        if !self.doc.set_value(nid, val) {
            return false;
        }
        self.relayout_if_dirty();
        self.sync_external_dirty_epochs();
        self.invalidate_state_hash();
        true
    }

    /// Writes host-decoded `<img>` load completion and natural dimensions directly to expandos.
    pub fn set_img_load_state(&mut self, nid: NodeId, w: u32, h: u32, complete: bool) {
        if !self
            .doc
            .element(nid)
            .is_some_and(|e| e.tag.eq_ignore_ascii_case("img"))
        {
            return;
        }
        let eid = nid as u32;
        let _ = self
            .vm
            .set_elem_expando_by_name(eid, "complete", JsWord::from_bool(complete));
        let _ = self
            .vm
            .set_elem_expando_by_name(eid, "naturalWidth", JsWord::from_num(f64::from(w)));
        let _ = self
            .vm
            .set_elem_expando_by_name(eid, "naturalHeight", JsWord::from_num(f64::from(h)));
        if complete && w > 0 && h > 0 && self.doc.set_img_natural_size(nid, w, h) {
            self.relayout_if_dirty();
        }
        self.invalidate_state_hash();
    }

    pub fn form_submit_url(&self, trigger_nid: NodeId) -> Option<String> {
        build_form_submit_url(&self.doc, trigger_nid)
    }

    pub fn click_node(&mut self, nid: NodeId) -> Result<ActionReceipt, BrowserError> {
        if self.doc.node(nid).is_none() {
            return Err(BrowserError::UnknownAction(nid as u32));
        }
        Ok(self.dispatch_bubbled(nid, "click"))
    }

    pub fn act(&mut self, action: AgentAction) -> Result<ActionReceipt, BrowserError> {
        let snap = self.agent_snapshot();
        let (target_node, event_name) = match action {
            AgentAction::Click(aid) => {
                let node = snap
                    .nodes
                    .iter()
                    .find(|n| n.action_id == aid)
                    .ok_or(BrowserError::UnknownAction(aid))?;
                (node.node_id, "click")
            }
            AgentAction::Type { target, text } => {
                let node = snap
                    .nodes
                    .iter()
                    .find(|n| n.action_id == target)
                    .ok_or(BrowserError::UnknownAction(target))?;
                if node.role != AgentRole::Input {
                    return Err(BrowserError::TargetNotInput(target));
                }
                let _ = self.doc.set_value(node.node_id, &text);
                (node.node_id, "input")
            }
            AgentAction::ClickXY(x, y) => {
                let hit = self.layout.hit_test(x, y).ok_or(BrowserError::HitMiss { x, y })?;
                (hit, "click")
            }
        };
        Ok(self.dispatch_bubbled(target_node, event_name))
    }

    pub fn dispatch_dom_event(
        &mut self,
        target_node: NodeId,
        event_type: &str,
        bubbles: bool,
        composed: bool,
    ) -> Result<EventDispatchResult, BrowserError> {
        if self.doc.node(target_node).is_none() {
            return Err(BrowserError::UnknownAction(target_node as u32));
        }
        self.epoch = self.epoch.saturating_add(1);
        let mut ev = DomEvent::new(event_type, target_node, bubbles, true, composed);
        let result = self.doc.dispatch_event_with(&mut ev, |_e, _tag| {});
        self.relayout_if_dirty();
        self.sync_external_dirty_epochs();
        self.invalidate_state_hash();
        Ok(result)
    }

    pub(super) fn invalidate_state_hash(&self) {
        self.state_hash_dirty.set(true);
    }

    pub fn state_sha256(&self) -> [u8; 32] {
        if self.state_hash_dirty.get() {
            let digest = hash_tab_state(
                &self.url,
                self.epoch,
                &self.doc,
                self.vm.console_logs(),
                self.vm.blocked_traps(),
            );
            self.state_sha256.set(digest);
            self.state_hash_dirty.set(false);
        }
        self.state_sha256.get()
    }
}
