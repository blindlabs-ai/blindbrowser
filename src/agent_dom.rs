//! Naturally agentic BrowserTab with ZeroJS execution and CoW speculative forking.

pub use crate::agent_types::{
    ActionReceipt, AgentAction, AgentNode, AgentRole, AgentSnapshot, BrowserError, PageLoadReport,
};
use crate::agent_types::{classify_agent_role, compute_label, hash_tab_state};
use crate::css_grid_table::layout_document_v2;
use crate::css_layout::LayoutScene;
use crate::css_selectors::MediaEnv;
use crate::html5_forms::form_submit_url as build_form_submit_url;
use crate::html5_tree::parse_html5;
use crate::html_dom::{Document, NodeId, NodeKind};
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::{JsPolicy, JsVal};
use crate::zero_js_vm::ZeroJsVm;
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct BrowserTab {
    url: String,
    epoch: u64,
    viewport_w: u32,
    viewport_h: u32,
    stylesheet: String,
    doc: Document,
    vm: ZeroJsVm,
    layout: LayoutScene,
    fixtures: BTreeMap<String, String>,
    state_sha256: [u8; 32],
}

impl BrowserTab {
    pub fn new(viewport_w: u32, viewport_h: u32) -> Self {
        let doc = Document::empty();
        let layout = layout_document_v2(&doc, "", &MediaEnv::new(viewport_w, viewport_h));
        let vm = ZeroJsVm::new(JsPolicy::default());
        let mut tab = Self {
            url: "about:blank".to_string(),
            epoch: 0,
            viewport_w,
            viewport_h,
            stylesheet: String::new(),
            doc,
            vm,
            layout,
            fixtures: BTreeMap::new(),
            state_sha256: [0u8; 32],
        };
        tab.recompute_state_hash();
        tab
    }

    fn relayout(&mut self) {
        let env = MediaEnv::new(self.viewport_w, self.viewport_h);
        self.layout = layout_document_v2(&self.doc, &self.stylesheet, &env);
    }

    pub fn register_fetch_fixture(&mut self, url: &str, body: &str) {
        self.fixtures.insert(url.to_string(), body.to_string());
        self.vm.register_fetch_fixture(url, body);
    }

    pub fn set_viewport(&mut self, viewport_w: u32, viewport_h: u32) {
        self.viewport_w = viewport_w;
        self.viewport_h = viewport_h;
        self.relayout();
        self.recompute_state_hash();
    }

    pub fn load_page(
        &mut self,
        url: &str,
        html: &str,
        css: &str,
        policy: JsPolicy,
    ) -> Result<PageLoadReport, BrowserError> {
        self.url = url.to_string();
        self.epoch = self.epoch.saturating_add(1);
        self.stylesheet = css.to_string();
        self.doc = parse_html5(html);
        self.vm = ZeroJsVm::new(policy);
        for (k, v) in &self.fixtures {
            self.vm.register_fetch_fixture(k, v);
        }

        let scripts = self.doc.scripts.clone();
        let mut scripts_executed: usize = 0;
        for src in &scripts {
            if self.vm.eval_script(src, &mut self.doc).is_ok() {
                scripts_executed = scripts_executed.saturating_add(1);
            }
        }

        self.relayout();
        self.recompute_state_hash();
        let snap = self.agent_snapshot();

        Ok(PageLoadReport {
            url: self.url.clone(),
            epoch: self.epoch,
            sanitize: self.doc.stats,
            scripts_executed,
            fuel_used: self.vm.fuel_used(),
            blocked_traps: self.vm.blocked_traps().to_vec(),
            egress_attempts: self.vm.egress_attempts().to_vec(),
            console_logs: self.vm.console_logs().to_vec(),
            paint_cmd_count: self.layout.paint_cmds.len(),
            agent_node_count: snap.nodes.len(),
            state_sha256: self.state_sha256,
        })
    }

    pub fn eval_zerojs(&mut self, script: &str) -> Result<JsVal, JsTrap> {
        let res = self.vm.eval_script(script, &mut self.doc);
        self.relayout();
        self.recompute_state_hash();
        res
    }

    pub fn fork_cow(&self) -> Self {
        let mut cloned = self.clone();
        cloned.epoch = cloned.epoch.saturating_add(1);
        cloned.recompute_state_hash();
        cloned
    }

    pub fn url(&self) -> &str { &self.url }
    pub fn epoch(&self) -> u64 { self.epoch }
    pub fn document(&self) -> &Document { &self.doc }
    pub fn layout(&self) -> &LayoutScene { &self.layout }
    pub fn console_logs(&self) -> &[String] { self.vm.console_logs() }
    pub fn blocked_traps(&self) -> &[JsTrap] { self.vm.blocked_traps() }
    pub fn egress_attempts(&self) -> &[String] { self.vm.egress_attempts() }
    pub fn fuel_used(&self) -> u64 { self.vm.fuel_used() }
    pub fn heap_objects(&self) -> usize { self.vm.heap_len() }
    pub fn policy(&self) -> &JsPolicy { self.vm.policy() }

    pub fn agent_snapshot(&self) -> AgentSnapshot {
        let mut nodes = Vec::new();
        let mut next_id: u32 = 1;
        for dom_node in &self.doc.nodes {
            let NodeKind::Element(el) = &dom_node.kind else { continue };
            let Some(bounds) = self.layout.bounds_of(dom_node.id) else { continue };
            let Some(role) = classify_agent_role(&self.doc, dom_node.id, el) else { continue };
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
            state_sha256: self.state_sha256,
        }
    }

    pub fn set_input_value(&mut self, nid: NodeId, val: &str) -> bool {
        if !self.doc.set_value(nid, val) {
            return false;
        }
        self.relayout();
        self.recompute_state_hash();
        true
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
                let node = snap.nodes.iter().find(|n| n.action_id == aid).ok_or(BrowserError::UnknownAction(aid))?;
                (node.node_id, "click")
            }
            AgentAction::Type { target, text } => {
                let node = snap.nodes.iter().find(|n| n.action_id == target).ok_or(BrowserError::UnknownAction(target))?;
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

    fn dispatch_bubbled(&mut self, target_node: NodeId, event_name: &str) -> ActionReceipt {
        self.epoch = self.epoch.saturating_add(1);
        let mut handlers_fired: usize = 0;
        let mut cur = Some(target_node);
        let mut hops: usize = 0;
        while let Some(nid) = cur {
            if hops > 32 { break; }
            hops = hops.saturating_add(1);
            match self.vm.dispatch_event(nid, event_name, &mut self.doc) {
                Ok(n) => {
                    handlers_fired = handlers_fired.saturating_add(n);
                    if n > 0 { break; }
                }
                Err(_) => break,
            }
            cur = self.doc.node(nid).and_then(|n| n.parent);
        }
        if event_name == "input" {
            if let Ok(n) = self.vm.dispatch_event(target_node, "change", &mut self.doc) {
                handlers_fired = handlers_fired.saturating_add(n);
            }
        }
        self.relayout();
        self.recompute_state_hash();

        ActionReceipt {
            epoch: self.epoch,
            target_node,
            handlers_fired,
            console_logs: self.vm.console_logs().to_vec(),
            blocked_traps: self.vm.blocked_traps().to_vec(),
            egress_attempts: self.vm.egress_attempts().to_vec(),
            state_sha256: self.state_sha256,
        }
    }

    fn recompute_state_hash(&mut self) {
        self.state_sha256 = hash_tab_state(
            &self.url,
            self.epoch,
            &self.doc,
            self.vm.console_logs(),
            self.vm.blocked_traps(),
        );
    }
}
