//! Flat-arena Shadow DOM, `<slot>` projection, zero-alloc `ComposedTreeIter`,
//! 4-op `MutationObserver` turnstile, Custom Elements v1, and composed `EventTarget`.

use crate::html_dom::{Document, DomNode, NodeId, NodeKind};
use crate::zero_js_ast::JsTrap;

pub const MAX_DOM_NODES: usize = 65_536;
pub const MAX_DOM_DEPTH: usize = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShadowMode {
    #[default]
    Open,
    Closed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DomNodeRole {
    #[default]
    Normal,
    ShadowRoot {
        host: NodeId,
        mode: ShadowMode,
    },
    DocumentFragment,
    SubDocument {
        is_xml: bool,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DirtyMask(pub u8);

impl DirtyMask {
    pub const NONE: Self = Self(0);
    pub const TREE: Self = Self(1);
    pub const ATTR: Self = Self(2);
    pub const TEXT: Self = Self(4);
    pub const SLOTS: Self = Self(8);
    pub const LAYOUT: Self = Self(16);
    pub const STYLE: Self = Self(32);

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DomOp {
    Insert {
        parent: NodeId,
        child: NodeId,
        before: Option<NodeId>,
    },
    Remove {
        parent: NodeId,
        child: NodeId,
    },
    SetAttr {
        target: NodeId,
        name: String,
        value: Option<String>,
    },
    SetText {
        target: NodeId,
        text: String,
    },
}

pub type ObserverId = usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MutationOpKind {
    Insert,
    Remove,
    SetAttr,
    SetText,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MutationObserverInit {
    pub child_list: bool,
    pub attributes: bool,
    pub character_data: bool,
    pub subtree: bool,
    pub attribute_old_value: bool,
    pub character_data_old_value: bool,
    pub attribute_filter: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MutationRecord {
    pub op: MutationOpKind,
    pub record_type: String,
    pub target: NodeId,
    pub added_nodes: Vec<NodeId>,
    pub removed_nodes: Vec<NodeId>,
    pub attribute_name: Option<String>,
    pub old_value: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ObserverTarget {
    target: NodeId,
    init: MutationObserverInit,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ObserverSlot {
    active: bool,
    targets: Vec<ObserverTarget>,
    queue: Vec<MutationRecord>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MutationObserverHub {
    observers: Vec<ObserverSlot>,
}

impl MutationObserverHub {
    pub fn is_empty(&self) -> bool {
        self.observers.is_empty()
    }

    pub fn create_observer(&mut self) -> ObserverId {
        let id = self.observers.len();
        self.observers.push(ObserverSlot {
            active: true,
            ..ObserverSlot::default()
        });
        id
    }

    pub fn observe(
        &mut self,
        id: ObserverId,
        target: NodeId,
        init: MutationObserverInit,
    ) -> Result<(), JsTrap> {
        if !init.child_list && !init.attributes && !init.character_data {
            return Err(JsTrap::TypeError(
                "MutationObserver.observe requires childList, attributes, or characterData"
                    .to_string(),
            ));
        }
        let Some(slot) = self.observers.get_mut(id) else {
            return Err(JsTrap::TypeError("invalid MutationObserver id".to_string()));
        };
        slot.active = true;
        if let Some(existing) = slot.targets.iter_mut().find(|t| t.target == target) {
            existing.init = init;
        } else {
            slot.targets.push(ObserverTarget { target, init });
        }
        Ok(())
    }

    pub fn disconnect(&mut self, id: ObserverId) {
        if let Some(slot) = self.observers.get_mut(id) {
            slot.active = false;
            slot.targets.clear();
            slot.queue.clear();
        }
    }

    pub fn take_records(&mut self, id: ObserverId) -> Vec<MutationRecord> {
        self.observers
            .get_mut(id)
            .map(|s| std::mem::take(&mut s.queue))
            .unwrap_or_default()
    }

    pub fn has_pending_records(&self) -> bool { self.observers.iter().any(|s| s.active && !s.queue.is_empty()) }

    pub fn drain_pending_batches(&mut self) -> Vec<(ObserverId, Vec<MutationRecord>)> {
        self.observers.iter_mut().enumerate()
            .filter_map(|(idx, s)| (s.active && !s.queue.is_empty()).then(|| (idx, std::mem::take(&mut s.queue))))
            .collect()
    }

    pub(crate) fn record_mutation(&mut self, nodes: &[DomNode], rec: MutationRecord) {
        if self.observers.is_empty() {
            return;
        }
        for slot in &mut self.observers {
            if !slot.active || slot.targets.is_empty() {
                continue;
            }
            let Some(matched_init) = find_matching_init(nodes, &slot.targets, &rec) else {
                continue;
            };
            let mut delivered = rec.clone();
            if delivered.record_type == "attributes" && !matched_init.attribute_old_value {
                delivered.old_value = None;
            }
            if delivered.record_type == "characterData" && !matched_init.character_data_old_value {
                delivered.old_value = None;
            }
            slot.queue.push(delivered);
        }
    }
}

fn find_matching_init<'a>(
    nodes: &[DomNode],
    targets: &'a [ObserverTarget],
    rec: &MutationRecord,
) -> Option<&'a MutationObserverInit> {
    let mut cur = Some(rec.target);
    let mut hops: usize = 0;
    while let Some(nid) = cur {
        if hops >= MAX_DOM_DEPTH {
            break;
        }
        for t in targets {
            if t.target != nid {
                continue;
            }
            if hops > 0 && !t.init.subtree {
                continue;
            }
            if init_accepts_record(&t.init, rec) {
                return Some(&t.init);
            }
        }
        let Some(node) = nodes.get(nid) else {
            break;
        };
        if matches!(node.node_role, DomNodeRole::ShadowRoot { .. }) {
            break;
        }
        cur = node.parent;
        hops = hops.saturating_add(1);
    }
    None
}

fn init_accepts_record(init: &MutationObserverInit, rec: &MutationRecord) -> bool {
    match rec.record_type.as_str() {
        "childList" => init.child_list,
        "characterData" => init.character_data,
        "attributes" => {
            if !init.attributes {
                return false;
            }
            if init.attribute_filter.is_empty() {
                return true;
            }
            rec.attribute_name
                .as_deref()
                .is_some_and(|n| init.attribute_filter.iter().any(|f| f == n))
        }
        _ => false,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomElementDef {
    pub name: String,
    pub ctor_tag: String,
    pub observed_attrs: Vec<String>,
    pub shadow_template_html: Option<String>,
    pub shadow_mode: Option<ShadowMode>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CustomElementEventKind {
    Upgraded,
    Connected,
    Disconnected,
    AttributeChanged {
        name: String,
        old_value: Option<String>,
        new_value: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CustomElementEvent {
    pub node_id: NodeId,
    pub tag: String,
    pub kind: CustomElementEventKind,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WhenDefinedStatus {
    Resolved(String),
    Pending(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WhenDefinedWaiter {
    name: String,
    resolved: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CustomElementRegistry {
    defs: Vec<CustomElementDef>,
    waiters: Vec<WhenDefinedWaiter>,
    upgraded_nodes: Vec<NodeId>,
    events: Vec<CustomElementEvent>,
}

impl CustomElementRegistry {
    pub fn is_valid_name(name: &str) -> bool {
        let bytes = name.as_bytes();
        let Some(&first) = bytes.first() else {
            return false;
        };
        if !first.is_ascii_lowercase() || !name.contains('-') {
            return false;
        }
        if !bytes.iter().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(*b, b'-' | b'.' | b'_')
        }) {
            return false;
        }
        !matches!(
            name,
            "annotation-xml"
                | "color-profile"
                | "font-face"
                | "font-face-src"
                | "font-face-uri"
                | "font-face-format"
                | "font-face-name"
                | "missing-glyph"
        )
    }

    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }

    pub fn get(&self, name: &str) -> Option<&CustomElementDef> {
        self.defs.iter().find(|d| d.name == name)
    }

    pub fn define(&mut self, mut def: CustomElementDef) -> Result<Vec<usize>, JsTrap> {
        if !Self::is_valid_name(&def.name) {
            return Err(JsTrap::TypeError(format!(
                "invalid custom element name: {}",
                def.name
            )));
        }
        if self.get(&def.name).is_some() {
            return Err(JsTrap::TypeError(format!(
                "custom element already defined: {}",
                def.name
            )));
        }
        for attr in &mut def.observed_attrs {
            *attr = attr.trim().to_ascii_lowercase();
        }
        let target_name = def.name.clone();
        self.defs.push(def);
        let mut resolved_ids = Vec::new();
        for (idx, w) in self.waiters.iter_mut().enumerate() {
            if !w.resolved && w.name == target_name {
                w.resolved = true;
                resolved_ids.push(idx);
            }
        }
        Ok(resolved_ids)
    }

    pub fn when_defined(&mut self, name: &str) -> Result<WhenDefinedStatus, JsTrap> {
        if !Self::is_valid_name(name) {
            return Err(JsTrap::TypeError(format!(
                "invalid custom element name: {name}"
            )));
        }
        if self.get(name).is_some() {
            return Ok(WhenDefinedStatus::Resolved(name.to_string()));
        }
        let ticket = self.waiters.len();
        self.waiters.push(WhenDefinedWaiter {
            name: name.to_string(),
            resolved: false,
        });
        Ok(WhenDefinedStatus::Pending(ticket))
    }

    pub fn is_waiter_resolved(&self, ticket: usize) -> bool {
        self.waiters.get(ticket).is_some_and(|w| w.resolved)
    }

    pub fn is_upgraded(&self, node_id: NodeId) -> bool {
        self.upgraded_nodes.contains(&node_id)
    }

    pub fn mark_upgraded(&mut self, node_id: NodeId) -> bool {
        if self.upgraded_nodes.contains(&node_id) {
            return false;
        }
        self.upgraded_nodes.push(node_id);
        true
    }

    pub fn push_event(&mut self, ev: CustomElementEvent) {
        self.events.push(ev);
    }

    pub fn events(&self) -> &[CustomElementEvent] {
        &self.events
    }

    pub fn take_events(&mut self) -> Vec<CustomElementEvent> {
        std::mem::take(&mut self.events)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DomEventPhase {
    None,
    Capturing,
    AtTarget,
    Bubbling,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomEvent {
    pub event_type: String,
    pub target: NodeId,
    pub current_target: NodeId,
    pub phase: DomEventPhase,
    pub bubbles: bool,
    pub cancelable: bool,
    pub composed: bool,
    pub propagation_stopped: bool,
    pub immediate_propagation_stopped: bool,
    pub default_prevented: bool,
}

impl DomEvent {
    pub fn new(
        event_type: &str,
        target: NodeId,
        bubbles: bool,
        cancelable: bool,
        composed: bool,
    ) -> Self {
        Self {
            event_type: event_type.trim().to_ascii_lowercase(),
            target,
            current_target: target,
            phase: DomEventPhase::None,
            bubbles,
            cancelable,
            composed,
            propagation_stopped: false,
            immediate_propagation_stopped: false,
            default_prevented: false,
        }
    }

    pub fn stop_propagation(&mut self) {
        self.propagation_stopped = true;
    }

    pub fn stop_immediate_propagation(&mut self) {
        self.propagation_stopped = true;
        self.immediate_propagation_stopped = true;
    }

    pub fn prevent_default(&mut self) {
        if self.cancelable {
            self.default_prevented = true;
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomEventListener {
    pub id: u64,
    pub node_id: NodeId,
    pub event_type: String,
    pub capture: bool,
    pub once: bool,
    pub handler_tag: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EventTraceEntry {
    pub node_id: NodeId,
    pub phase: DomEventPhase,
    pub retargeted_target: NodeId,
    pub handler_tag: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EventDispatchResult {
    pub fired: usize,
    pub default_prevented: bool,
    pub propagation_stopped: bool,
    pub trace: Vec<EventTraceEntry>,
}

/// Builds the composed upward path `(node_id, retargeted_target)` starting at `target`.
/// Crossing a `ShadowRoot` retargets `event.target` to the shadow host when `composed` is true.
pub fn composed_event_path(
    doc: &Document,
    target: NodeId,
    composed: bool,
) -> Vec<(NodeId, NodeId)> {
    let mut path = Vec::new();
    let mut cur = Some(target);
    let mut retarget = target;
    let mut hops: usize = 0;
    while let Some(nid) = cur {
        if hops >= MAX_DOM_DEPTH {
            break;
        }
        let Some(node) = doc.node(nid) else {
            break;
        };
        path.push((nid, retarget));
        hops = hops.saturating_add(1);
        if let DomNodeRole::ShadowRoot { host, .. } = node.node_role {
            if !composed {
                break;
            }
            retarget = host;
            cur = Some(host);
        } else {
            cur = node.parent;
        }
    }
    path
}

#[derive(Clone, Copy, Debug)]
enum FrameKind {
    Children {
        container: NodeId,
        idx: usize,
    },
    SlotAssigned {
        host: NodeId,
        slot_id: NodeId,
        idx: usize,
        matched_any: bool,
    },
}

#[derive(Clone, Copy, Debug)]
struct ComposedFrame {
    kind: FrameKind,
    depth: usize,
}

const EMPTY_FRAME: ComposedFrame = ComposedFrame {
    kind: FrameKind::Children {
        container: 0,
        idx: 0,
    },
    depth: 0,
};

/// Single-pass zero-allocation iterator projecting Shadow DOM and `<slot>` light-DOM children.
pub struct ComposedTreeIter<'a> {
    doc: &'a Document,
    frames: [ComposedFrame; MAX_DOM_DEPTH],
    len: usize,
    root: NodeId,
    started: bool,
}

impl<'a> ComposedTreeIter<'a> {
    pub fn new(doc: &'a Document, root: NodeId) -> Self {
        Self {
            doc,
            frames: [EMPTY_FRAME; MAX_DOM_DEPTH],
            len: 0,
            root,
            started: false,
        }
    }

    fn push_frame(&mut self, frame: ComposedFrame) {
        if let Some(slot) = self.frames.get_mut(self.len) {
            *slot = frame;
            self.len = self.len.saturating_add(1);
        }
    }

    fn push_children_of(&mut self, nid: NodeId, child_depth: usize) {
        if child_depth >= MAX_DOM_DEPTH {
            return;
        }
        let Some(node) = self.doc.node(nid) else {
            return;
        };
        if let Some(sr_id) = node.shadow_root {
            self.push_frame(ComposedFrame {
                kind: FrameKind::Children {
                    container: sr_id,
                    idx: 0,
                },
                depth: child_depth,
            });
            return;
        }
        if is_slot_element(self.doc, nid) {
            if let Some(host) = shadow_host_of_node(self.doc, nid) {
                self.push_frame(ComposedFrame {
                    kind: FrameKind::SlotAssigned {
                        host,
                        slot_id: nid,
                        idx: 0,
                        matched_any: false,
                    },
                    depth: child_depth,
                });
                return;
            }
        }
        if !node.children.is_empty() {
            self.push_frame(ComposedFrame {
                kind: FrameKind::Children {
                    container: nid,
                    idx: 0,
                },
                depth: child_depth,
            });
        }
    }

    pub fn next_with_depth(&mut self) -> Option<(NodeId, usize)> {
        if !self.started {
            self.started = true;
            self.doc.node(self.root)?;
            self.push_children_of(self.root, 1);
            return Some((self.root, 0));
        }
        while self.len > 0 {
            let top_idx = self.len.saturating_sub(1);
            let frame = self.frames.get(top_idx).copied()?;
            match frame.kind {
                FrameKind::Children { container, idx } => {
                    let next_child = self
                        .doc
                        .node(container)
                        .and_then(|n| n.children.get(idx).copied());
                    if let Some(cid) = next_child {
                        if let Some(slot) = self.frames.get_mut(top_idx) {
                            slot.kind = FrameKind::Children {
                                container,
                                idx: idx.saturating_add(1),
                            };
                        }
                        if is_slot_element(self.doc, cid) {
                            if let Some(host) = shadow_host_of_node(self.doc, cid) {
                                self.push_frame(ComposedFrame {
                                    kind: FrameKind::SlotAssigned {
                                        host,
                                        slot_id: cid,
                                        idx: 0,
                                        matched_any: false,
                                    },
                                    depth: frame.depth,
                                });
                                continue;
                            }
                        }
                        self.push_children_of(cid, frame.depth.saturating_add(1));
                        return Some((cid, frame.depth));
                    }
                    self.len = top_idx;
                }
                FrameKind::SlotAssigned {
                    host,
                    slot_id,
                    idx,
                    matched_any,
                } => {
                    let light_children = self
                        .doc
                        .node(host)
                        .map(|n| n.children.as_slice())
                        .unwrap_or(&[]);
                    let mut scan = idx;
                    let mut found: Option<NodeId> = None;
                    while let Some(&cid) = light_children.get(scan) {
                        scan = scan.saturating_add(1);
                        if self.doc.node(cid).and_then(|n| n.assigned_slot) == Some(slot_id) {
                            found = Some(cid);
                            break;
                        }
                    }
                    if let Some(cid) = found {
                        if let Some(slot) = self.frames.get_mut(top_idx) {
                            slot.kind = FrameKind::SlotAssigned {
                                host,
                                slot_id,
                                idx: scan,
                                matched_any: true,
                            };
                        }
                        self.push_children_of(cid, frame.depth.saturating_add(1));
                        return Some((cid, frame.depth));
                    }
                    self.len = top_idx;
                    if !matched_any
                        && self
                            .doc
                            .node(slot_id)
                            .is_some_and(|n| !n.children.is_empty())
                    {
                        self.push_frame(ComposedFrame {
                            kind: FrameKind::Children {
                                container: slot_id,
                                idx: 0,
                            },
                            depth: frame.depth,
                        });
                    }
                }
            }
        }
        None
    }
}

impl Iterator for ComposedTreeIter<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<Self::Item> {
        self.next_with_depth().map(|(id, _)| id)
    }
}

pub fn composed_children(doc: &Document, node_id: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut iter = ComposedTreeIter::new(doc, node_id);
    let _ = iter.next_with_depth();
    while let Some((cid, depth)) = iter.next_with_depth() {
        if depth == 1 {
            out.push(cid);
        }
    }
    out
}

pub fn composed_text_content(doc: &Document, root: NodeId) -> String {
    let mut out = String::new();
    let mut iter = ComposedTreeIter::new(doc, root);
    let mut skip_depth: Option<usize> = None;
    while let Some((nid, depth)) = iter.next_with_depth() {
        if let Some(sd) = skip_depth {
            if depth > sd {
                continue;
            }
            skip_depth = None;
        }
        if depth > 0 && doc.element(nid).is_some_and(|e| e.tag == "script") {
            skip_depth = Some(depth);
            continue;
        }
        if let Some(NodeKind::Text(t)) = doc.node(nid).map(|n| &n.kind) {
            out.push_str(t);
        }
    }
    out
}

pub fn is_slot_element(doc: &Document, id: NodeId) -> bool {
    doc.element(id).is_some_and(|e| e.tag == "slot")
}

pub fn shadow_root_ancestor(doc: &Document, id: NodeId) -> Option<NodeId> {
    let mut cur = Some(id);
    let mut hops: usize = 0;
    while let Some(nid) = cur {
        if hops >= MAX_DOM_DEPTH {
            return None;
        }
        let node = doc.node(nid)?;
        if matches!(node.node_role, DomNodeRole::ShadowRoot { .. }) {
            return Some(nid);
        }
        cur = node.parent;
        hops = hops.saturating_add(1);
    }
    None
}

pub fn shadow_host_of_node(doc: &Document, id: NodeId) -> Option<NodeId> {
    let sr_id = shadow_root_ancestor(doc, id)?;
    match doc.node(sr_id)?.node_role {
        DomNodeRole::ShadowRoot { host, .. } => Some(host),
        DomNodeRole::Normal
        | DomNodeRole::DocumentFragment
        | DomNodeRole::SubDocument { .. } => None,
    }
}

pub fn is_valid_shadow_host_tag(tag: &str) -> bool {
    if CustomElementRegistry::is_valid_name(tag) {
        return true;
    }
    matches!(
        tag,
        "article"
            | "aside"
            | "blockquote"
            | "body"
            | "div"
            | "footer"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "header"
            | "main"
            | "nav"
            | "p"
            | "section"
            | "span"
    )
}

pub fn assign_slots(doc: &mut Document, host: NodeId) {
    let Some(sr_id) = doc.node(host).and_then(|n| n.shadow_root) else {
        return;
    };
    let mut slots: Vec<(String, NodeId)> = Vec::new();
    collect_shadow_slots(doc, sr_id, 0, &mut slots);
    let light_children: Vec<NodeId> = doc
        .node(host)
        .map(|n| n.children.clone())
        .unwrap_or_default();
    for cid in light_children {
        let wanted = doc
            .element(cid)
            .and_then(|_| doc.get_attr(cid, "slot"))
            .unwrap_or("")
            .to_string();
        let matched = slots
            .iter()
            .find(|(sname, _)| sname == &wanted)
            .map(|(_, sid)| *sid);
        if let Some(node) = doc.nodes.get_mut(cid) {
            node.assigned_slot = matched;
        }
    }
}

fn collect_shadow_slots(
    doc: &Document,
    nid: NodeId,
    depth: usize,
    out: &mut Vec<(String, NodeId)>,
) {
    if depth >= MAX_DOM_DEPTH {
        return;
    }
    let Some(node) = doc.node(nid) else {
        return;
    };
    if is_slot_element(doc, nid) {
        let name = doc.get_attr(nid, "name").unwrap_or("").to_string();
        out.push((name, nid));
    }
    for &cid in &node.children {
        collect_shadow_slots(doc, cid, depth.saturating_add(1), out);
    }
}

pub fn is_connected_to_document(doc: &Document, id: NodeId) -> bool {
    let mut cur = Some(id);
    let mut hops: usize = 0;
    while let Some(nid) = cur {
        if hops >= MAX_DOM_DEPTH {
            return false;
        }
        if nid == doc.root {
            return true;
        }
        let Some(node) = doc.node(nid) else {
            return false;
        };
        cur = match node.node_role {
            DomNodeRole::ShadowRoot { host, .. } => Some(host),
            DomNodeRole::SubDocument { .. } => None,
            DomNodeRole::Normal | DomNodeRole::DocumentFragment => node.parent,
        };
        hops = hops.saturating_add(1);
    }
    false
}

#[path = "dom_shadow_ops.rs"]
mod dom_shadow_ops;
pub use dom_shadow_ops::{camel_to_data_attr, data_attr_to_camel, mutate_dom};
pub(crate) use dom_shadow_ops::{
    upgrade_single_custom_element, upgrade_subtree_custom_elements,
};

#[cfg(test)]
#[path = "dom_shadow_tests.rs"]
mod tests;
