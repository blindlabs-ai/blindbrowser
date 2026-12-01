//! DOM Level 3 capture/target/bubble event dispatch and DevTools DOM/style/CoW inspector.

use crate::constants::vm_sentinels::MAX_DOM_DEPTH;
use crate::css_cascade::StyleV2;
use crate::css_layout::{LayoutScene, RectU32};
use crate::html_dom::{Document, NodeId, NodeKind};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventPhase { Capture, Target, Bubble }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventStep {
    pub node_id: NodeId,
    pub phase: EventPhase,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomEventDispatch {
    pub event_type: String,
    pub target: NodeId,
    pub visited: Vec<EventStep>,
    pub propagation_stopped: bool,
    pub default_prevented: bool,
}

impl DomEventDispatch {
    pub fn stop_propagation(&mut self) { self.propagation_stopped = true; }
    pub fn prevent_default(&mut self) { self.default_prevented = true; }
}

pub fn build_event_path_into(
    doc: &Document,
    target: NodeId,
    ancestors: &mut Vec<NodeId>,
    path: &mut Vec<EventStep>,
) {
    ancestors.clear();
    path.clear();
    let mut cur = doc.node(target).and_then(|n| n.parent);
    let mut hops: usize = 0;
    while let Some(pid) = cur {
        if hops > MAX_DOM_DEPTH { break; }
        hops = hops.saturating_add(1);
        ancestors.push(pid);
        cur = doc.node(pid).and_then(|n| n.parent);
    }
    for &aid in ancestors.iter().rev() {
        path.push(EventStep { node_id: aid, phase: EventPhase::Capture });
    }
    path.push(EventStep { node_id: target, phase: EventPhase::Target });
    for &aid in ancestors.iter() {
        path.push(EventStep { node_id: aid, phase: EventPhase::Bubble });
    }
}

pub fn build_event_path(doc: &Document, target: NodeId) -> Vec<EventStep> {
    let mut ancestors = Vec::new();
    let mut path = Vec::new();
    build_event_path_into(doc, target, &mut ancestors, &mut path);
    path
}

pub fn dispatch_dom_event<F>(
    doc: &Document,
    target: NodeId,
    event_type: &str,
    mut f: F,
) -> DomEventDispatch
where
    F: FnMut(EventStep, &mut DomEventDispatch),
{
    let mut state = DomEventDispatch {
        event_type: event_type.to_string(),
        target,
        visited: Vec::new(),
        propagation_stopped: false,
        default_prevented: false,
    };
    for step in build_event_path(doc, target) {
        state.visited.push(step);
        f(step, &mut state);
        if state.propagation_stopped { break; }
    }
    state
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Bookmark {
    pub title: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetworkLogEntry {
    pub tab_id: u32,
    pub method: String,
    pub url: String,
    pub status: u16,
    pub blocked: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StyleBoxMetrics {
    pub node_id: NodeId,
    pub tag: String,
    pub rect: RectU32,
    pub margin: [u32; 4],
    pub padding: [u32; 4],
    pub z_index: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CowDiffEntry {
    pub node_id: NodeId,
    pub kind: String,
    pub detail: String,
}

pub struct DevToolsInspector;

impl DevToolsInspector {
    pub fn elements_tree(doc: &Document) -> Vec<String> {
        let mut lines = Vec::new();
        dump_tree(doc, doc.root, 0, &mut lines);
        lines
    }

    pub fn computed_style_box(
        doc: &Document,
        scene: &LayoutScene,
        styles: &[StyleV2],
        id: NodeId,
    ) -> Option<StyleBoxMetrics> {
        let (el, st) = (doc.element(id)?, styles.get(id)?);
        let (x, y, w, h) = scene.bounds_of(id).unwrap_or((0, 0, 0, 0));
        Some(StyleBoxMetrics {
            node_id: id,
            tag: el.tag.clone(),
            rect: RectU32 { x, y, w, h },
            margin: st.margin,
            padding: st.padding,
            z_index: st.z_index,
        })
    }

    pub fn agent_cow_diff(base: &Document, fork: &Document) -> Vec<CowDiffEntry> {
        let mut diffs = Vec::new();
        for id in 0..base.nodes.len().max(fork.nodes.len()) {
            match (base.node(id), fork.node(id)) {
                (None, Some(f)) => diffs.push(CowDiffEntry {
                    node_id: id, kind: "added".to_string(), detail: format!("{:?}", f.kind),
                }),
                (Some(b), None) => diffs.push(CowDiffEntry {
                    node_id: id, kind: "removed".to_string(), detail: format!("{:?}", b.kind),
                }),
                (Some(b), Some(f)) if b.kind != f.kind => diffs.push(CowDiffEntry {
                    node_id: id, kind: "modified".to_string(), detail: format!("{:?}", f.kind),
                }),
                _ => {}
            }
        }
        diffs
    }
}

fn dump_tree(doc: &Document, id: NodeId, depth: usize, out: &mut Vec<String>) {
    if depth > 48 { return; }
    let Some(node) = doc.node(id) else { return };
    let pad = "  ".repeat(depth);
    match &node.kind {
        NodeKind::Document => out.push("#document".to_string()),
        NodeKind::Comment(c) => out.push(format!("{pad}<!--{c}-->")),
        NodeKind::Text(t) => if !t.trim().is_empty() { out.push(format!("{pad}\"{}\"", t.trim())); },
        NodeKind::Element(el) => {
            let suffix = if el.id.is_empty() { String::new() } else { format!(" #{}", el.id) };
            out.push(format!("{pad}<{}{suffix}>", el.tag));
        }
    }
    for &cid in &node.children {
        dump_tree(doc, cid, depth.saturating_add(1), out);
    }
}
