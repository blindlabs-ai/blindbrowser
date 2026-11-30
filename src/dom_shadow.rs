//! Flat-arena Shadow DOM, `<slot>` projection, zero-alloc `ComposedTreeIter`,
//! 4-op `MutationObserver` turnstile, Custom Elements v1, and composed `EventTarget`.

use crate::html_dom::{Attr, Document, DomNode, NodeId, NodeKind};
use crate::html_sanitize::{
    is_blocked_attr, is_dangerous_url, is_url_attr, sanitize_inline_style,
};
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
            targets: Vec::new(),
            queue: Vec::new(),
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
        DomNodeRole::Normal | DomNodeRole::DocumentFragment => None,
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
            DomNodeRole::Normal | DomNodeRole::DocumentFragment => node.parent,
        };
        hops = hops.saturating_add(1);
    }
    false
}

/// Core 4-op mutation turnstile: cycle-safe, cap <= 65536, updates slots,
/// upgrades custom elements, and delivers MutationObserver records.
pub fn mutate_dom(doc: &mut Document, op: DomOp) -> Result<DirtyMask, JsTrap> {
    let mask = match op {
        DomOp::Insert {
            parent,
            child,
            before,
        } => apply_insert(doc, parent, child, before)?,
        DomOp::Remove { parent, child } => apply_remove(doc, parent, child)?,
        DomOp::SetAttr {
            target,
            name,
            value,
        } => apply_set_attr(doc, target, &name, value.as_deref())?,
        DomOp::SetText { target, text } => apply_set_text(doc, target, &text)?,
    };
    doc.mark_dirty(mask);
    Ok(mask)
}

fn check_no_cycle(doc: &Document, parent: NodeId, child: NodeId) -> Result<(), JsTrap> {
    let mut cur = Some(parent);
    let mut hops: usize = 0;
    while let Some(nid) = cur {
        if nid == child {
            return Err(JsTrap::TypeError("DOM hierarchy cycle rejected".to_string()));
        }
        hops = hops.saturating_add(1);
        if hops >= 512 {
            return Err(JsTrap::TypeError(
                "DOM ancestor depth limit exceeded".to_string(),
            ));
        }
        let Some(node) = doc.node(nid) else {
            break;
        };
        cur = match node.node_role {
            DomNodeRole::ShadowRoot { host, .. } => Some(host),
            DomNodeRole::Normal | DomNodeRole::DocumentFragment => node.parent,
        };
    }
    Ok(())
}

fn apply_insert(
    doc: &mut Document,
    parent: NodeId,
    child: NodeId,
    before: Option<NodeId>,
) -> Result<DirtyMask, JsTrap> {
    if parent >= doc.nodes.len() || child >= doc.nodes.len() {
        return Err(JsTrap::TypeError("DOM node id out of bounds".to_string()));
    }
    if matches!(
        doc.node(child).map(|n| n.node_role),
        Some(DomNodeRole::ShadowRoot { .. })
    ) {
        return Err(JsTrap::TypeError(
            "cannot insert ShadowRoot as child".to_string(),
        ));
    }
    check_no_cycle(doc, parent, child)?;
    let is_frag = matches!(
        doc.node(child).map(|n| n.node_role),
        Some(DomNodeRole::DocumentFragment)
    );
    let items: Vec<NodeId> = if is_frag {
        doc.nodes
            .get_mut(child)
            .map(|n| std::mem::take(&mut n.children))
            .unwrap_or_default()
    } else {
        vec![child]
    };
    if items.is_empty() {
        return Ok(DirtyMask::NONE);
    }
    if let Some(ref_id) = before {
        let valid_ref = doc
            .node(parent)
            .is_some_and(|p| p.children.contains(&ref_id));
        if !valid_ref {
            return Err(JsTrap::TypeError(
                "insertBefore reference node is not a child".to_string(),
            ));
        }
    }
    for &cid in &items {
        check_no_cycle(doc, parent, cid)?;
        if let Some(prev_parent) = doc.node(cid).and_then(|n| n.parent) {
            if let Some(prev) = doc.nodes.get_mut(prev_parent) {
                prev.children.retain(|&x| x != cid);
            }
            if doc.node(prev_parent).and_then(|n| n.shadow_root).is_some() {
                assign_slots(doc, prev_parent);
            }
        }
        if let Some(node) = doc.nodes.get_mut(cid) {
            node.parent = Some(parent);
            node.assigned_slot = None;
        }
        if let Some(pnode) = doc.nodes.get_mut(parent) {
            if let Some(ref_id) = before {
                if let Some(pos) = pnode.children.iter().position(|&x| x == ref_id) {
                    pnode.children.insert(pos, cid);
                } else {
                    pnode.children.push(cid);
                }
            } else {
                pnode.children.push(cid);
            }
        }
    }
    let mut mask = DirtyMask::TREE.union(DirtyMask::LAYOUT);
    if refresh_slots_around(doc, parent) {
        mask = mask.union(DirtyMask::SLOTS);
    }
    if !doc.mutation_observers.is_empty() {
        let rec = MutationRecord {
            op: MutationOpKind::Insert,
            record_type: "childList".to_string(),
            target: parent,
            added_nodes: items.clone(),
            removed_nodes: Vec::new(),
            attribute_name: None,
            old_value: None,
        };
        let nodes = &doc.nodes;
        doc.mutation_observers.record_mutation(nodes, rec);
    }
    for cid in items {
        upgrade_subtree_custom_elements(doc, cid);
    }
    Ok(mask)
}

fn apply_remove(doc: &mut Document, parent: NodeId, child: NodeId) -> Result<DirtyMask, JsTrap> {
    let present = doc
        .node(parent)
        .is_some_and(|p| p.children.contains(&child));
    if !present {
        return Err(JsTrap::TypeError(
            "removeChild target is not a child of parent".to_string(),
        ));
    }
    let was_connected = is_connected_to_document(doc, child);
    if let Some(pnode) = doc.nodes.get_mut(parent) {
        pnode.children.retain(|&x| x != child);
    }
    if let Some(cnode) = doc.nodes.get_mut(child) {
        cnode.parent = None;
        cnode.assigned_slot = None;
    }
    let mut mask = DirtyMask::TREE.union(DirtyMask::LAYOUT);
    if refresh_slots_around(doc, parent) {
        mask = mask.union(DirtyMask::SLOTS);
    }
    if !doc.mutation_observers.is_empty() {
        let rec = MutationRecord {
            op: MutationOpKind::Remove,
            record_type: "childList".to_string(),
            target: parent,
            added_nodes: Vec::new(),
            removed_nodes: vec![child],
            attribute_name: None,
            old_value: None,
        };
        let nodes = &doc.nodes;
        doc.mutation_observers.record_mutation(nodes, rec);
    }
    if was_connected && doc.custom_elements.is_upgraded(child) {
        if let Some(tag) = doc.element(child).map(|e| e.tag.clone()) {
            doc.custom_elements.push_event(CustomElementEvent {
                node_id: child,
                tag,
                kind: CustomElementEventKind::Disconnected,
            });
        }
    }
    Ok(mask)
}

fn apply_set_attr(
    doc: &mut Document,
    target: NodeId,
    name: &str,
    value: Option<&str>,
) -> Result<DirtyMask, JsTrap> {
    let low = name.trim().to_ascii_lowercase();
    if low.is_empty() || is_blocked_attr(&low) {
        doc.stats.stripped_attrs = doc.stats.stripped_attrs.saturating_add(1);
        return Ok(DirtyMask::NONE);
    }
    if let Some(v) = value {
        if is_url_attr(&low) && is_dangerous_url(v) {
            doc.stats.stripped_urls = doc.stats.stripped_urls.saturating_add(1);
            return Ok(DirtyMask::NONE);
        }
    }
    let old_val = doc.get_attr(target, &low).map(str::to_string);
    let Some(el) = doc.element_mut(target) else {
        return Ok(DirtyMask::NONE);
    };
    let tag = el.tag.clone();
    match value {
        Some(v) => {
            match low.as_str() {
                "id" => el.id = v.trim().to_string(),
                "class" => el.classes = v.split_whitespace().map(str::to_string).collect(),
                "value" => el.value = v.to_string(),
                "style" => el.inline_style = sanitize_inline_style(v),
                _ => {}
            }
            if let Some(existing) = el.attrs.iter_mut().find(|a| a.name == low) {
                existing.value = v.to_string();
            } else {
                el.attrs.push(Attr {
                    name: low.clone(),
                    value: v.to_string(),
                });
            }
        }
        None => {
            match low.as_str() {
                "id" => el.id.clear(),
                "class" => el.classes.clear(),
                "value" => el.value.clear(),
                "style" => el.inline_style.clear(),
                _ => {}
            }
            el.attrs.retain(|a| a.name != low);
        }
    }
    let mut mask = DirtyMask::ATTR.union(DirtyMask::STYLE).union(DirtyMask::LAYOUT);
    if low == "slot" || (low == "name" && tag == "slot") {
        let host = doc
            .node(target)
            .and_then(|n| n.parent)
            .filter(|&p| doc.node(p).and_then(|n| n.shadow_root).is_some())
            .or_else(|| shadow_host_of_node(doc, target));
        if let Some(h) = host {
            assign_slots(doc, h);
            mask = mask.union(DirtyMask::SLOTS);
        }
    }
    if !doc.mutation_observers.is_empty() {
        let rec = MutationRecord {
            op: MutationOpKind::SetAttr,
            record_type: "attributes".to_string(),
            target,
            added_nodes: Vec::new(),
            removed_nodes: Vec::new(),
            attribute_name: Some(low.clone()),
            old_value: old_val.clone(),
        };
        let nodes = &doc.nodes;
        doc.mutation_observers.record_mutation(nodes, rec);
    }
    if doc.custom_elements.is_upgraded(target) {
        let observed = doc
            .custom_elements
            .get(&tag)
            .is_some_and(|d| d.observed_attrs.iter().any(|a| a == &low));
        if observed {
            doc.custom_elements.push_event(CustomElementEvent {
                node_id: target,
                tag,
                kind: CustomElementEventKind::AttributeChanged {
                    name: low,
                    old_value: old_val,
                    new_value: value.map(str::to_string),
                },
            });
        }
    }
    Ok(mask)
}

fn apply_set_text(doc: &mut Document, target: NodeId, text: &str) -> Result<DirtyMask, JsTrap> {
    if target >= doc.nodes.len() {
        return Err(JsTrap::TypeError("DOM target out of bounds".to_string()));
    }
    let char_old = match doc.nodes.get(target).map(|n| &n.kind) {
        Some(NodeKind::Text(old) | NodeKind::Comment(old)) => Some(old.clone()),
        _ => None,
    };
    if let Some(old_str) = char_old {
        if let Some(node) = doc.nodes.get_mut(target) {
            match &mut node.kind {
                NodeKind::Text(slot) | NodeKind::Comment(slot) => *slot = text.to_string(),
                _ => {}
            }
        }
        if !doc.mutation_observers.is_empty() {
            let rec = MutationRecord {
                op: MutationOpKind::SetText,
                record_type: "characterData".to_string(),
                target,
                added_nodes: Vec::new(),
                removed_nodes: Vec::new(),
                attribute_name: None,
                old_value: Some(old_str),
            };
            let nodes = &doc.nodes;
            doc.mutation_observers.record_mutation(nodes, rec);
        }
        return Ok(DirtyMask::TEXT.union(DirtyMask::LAYOUT));
    }
    if doc.nodes.len() >= MAX_DOM_NODES {
        return Err(JsTrap::HeapLimitExceeded);
    }
    let old_text = doc.text_content(target);
    let old_children = doc
        .nodes
        .get_mut(target)
        .map(|n| std::mem::take(&mut n.children))
        .unwrap_or_default();
    for &cid in &old_children {
        if let Some(cn) = doc.nodes.get_mut(cid) {
            cn.parent = None;
            cn.assigned_slot = None;
        }
    }
    let text_id = doc.create_text(text);
    if let Some(tn) = doc.nodes.get_mut(text_id) {
        tn.parent = Some(target);
    }
    if let Some(pnode) = doc.nodes.get_mut(target) {
        pnode.children.push(text_id);
    }
    let mut mask = DirtyMask::TEXT.union(DirtyMask::TREE).union(DirtyMask::LAYOUT);
    if refresh_slots_around(doc, target) {
        mask = mask.union(DirtyMask::SLOTS);
    }
    if !doc.mutation_observers.is_empty() {
        let rec_text = MutationRecord {
            op: MutationOpKind::SetText,
            record_type: "characterData".to_string(),
            target,
            added_nodes: vec![text_id],
            removed_nodes: old_children.clone(),
            attribute_name: None,
            old_value: Some(old_text),
        };
        let nodes = &doc.nodes;
        doc.mutation_observers.record_mutation(nodes, rec_text);
        let rec_child = MutationRecord {
            op: MutationOpKind::SetText,
            record_type: "childList".to_string(),
            target,
            added_nodes: vec![text_id],
            removed_nodes: old_children,
            attribute_name: None,
            old_value: None,
        };
        let nodes = &doc.nodes;
        doc.mutation_observers.record_mutation(nodes, rec_child);
    }
    Ok(mask)
}

fn refresh_slots_around(doc: &mut Document, node_id: NodeId) -> bool {
    if doc.node(node_id).and_then(|n| n.shadow_root).is_some() {
        assign_slots(doc, node_id);
        return true;
    }
    if let Some(host) = shadow_host_of_node(doc, node_id) {
        assign_slots(doc, host);
        return true;
    }
    false
}

pub(crate) fn upgrade_subtree_custom_elements(doc: &mut Document, root: NodeId) {
    let mut stack = vec![root];
    let mut visited: usize = 0;
    while let Some(nid) = stack.pop() {
        if visited >= MAX_DOM_NODES {
            break;
        }
        visited = visited.saturating_add(1);
        upgrade_single_custom_element(doc, nid);
        if let Some(node) = doc.node(nid) {
            for &cid in node.children.iter().rev() {
                stack.push(cid);
            }
        }
    }
}

pub(crate) fn upgrade_single_custom_element(doc: &mut Document, nid: NodeId) {
    let Some(tag) = doc.element(nid).map(|e| e.tag.clone()) else {
        return;
    };
    let Some(def) = doc.custom_elements.get(&tag).cloned() else {
        return;
    };
    let newly_upgraded = doc.custom_elements.mark_upgraded(nid);
    if newly_upgraded {
        if let Some(mode) = def.shadow_mode {
            if doc.node(nid).and_then(|n| n.shadow_root).is_none() {
                if let Ok(sr) = doc.attach_shadow(nid, mode) {
                    if let Some(ref html) = def.shadow_template_html {
                        let _ = doc.set_inner_html(sr, html);
                    }
                    assign_slots(doc, nid);
                }
            }
        }
        doc.custom_elements.push_event(CustomElementEvent {
            node_id: nid,
            tag: tag.clone(),
            kind: CustomElementEventKind::Upgraded,
        });
    }
    if is_connected_to_document(doc, nid) {
        let already_connected = doc.custom_elements.events().iter().any(|e| {
            e.node_id == nid && matches!(e.kind, CustomElementEventKind::Connected)
        });
        if newly_upgraded || !already_connected {
            doc.custom_elements.push_event(CustomElementEvent {
                node_id: nid,
                tag,
                kind: CustomElementEventKind::Connected,
            });
        }
    }
}

pub fn camel_to_data_attr(camel: &str) -> Option<String> {
    if camel.is_empty() {
        return None;
    }
    let mut out = String::from("data-");
    for ch in camel.chars() {
        if ch.is_ascii_uppercase() {
            out.push('-');
            out.push(ch.to_ascii_lowercase());
        } else if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            return None;
        }
    }
    Some(out)
}

pub fn data_attr_to_camel(attr: &str) -> Option<String> {
    let rest = attr.strip_prefix("data-")?;
    let mut out = String::new();
    let mut upper_next = false;
    for ch in rest.chars() {
        if ch == '-' {
            upper_next = true;
        } else if upper_next {
            out.push(ch.to_ascii_uppercase());
            upper_next = false;
        } else {
            out.push(ch);
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_dom::BrowserTab;
    use crate::html5_tree::parse_html5;
    use crate::zero_js_dom::{JsPolicy, JsVal};
    use crate::zero_js_vm::ZeroJsVm;

    #[test]
    fn ytd_card_shadow_slot_composed_iter_counterfactual() {
        let mut doc = parse_html5(
            "<div id=\"feed\"><ytd-card id=\"c1\"><span slot=\"title\">Feynman</span><p>Optics</p></ytd-card></div>",
        );
        let card = doc.get_element_by_id("c1").expect("ytd-card");
        let light_composed: Vec<NodeId> = doc.composed_tree(card).collect();
        let light_children = doc.composed_children(card);
        let light_text = doc.composed_text_content(card);
        assert_eq!(light_text, "FeynmanOptics");

        let sr = doc.attach_shadow(card, ShadowMode::Open).expect("attachShadow");
        doc.set_inner_html(
            sr,
            "<div class=\"shell\"><header><slot name=\"title\">Fallback</slot></header><main><slot></slot></main><aside><slot name=\"badge\">Live</slot></aside></div>",
        )
        .expect("shadow innerHTML");

        let shadow_composed: Vec<NodeId> = doc.composed_tree(card).collect();
        let shadow_children = doc.composed_children(card);
        let shadow_text = doc.composed_text_content(card);

        assert_ne!(shadow_composed, light_composed);
        assert_ne!(shadow_children, light_children);
        assert_eq!(shadow_children.len(), 1);
        assert_eq!(
            doc.element(*shadow_children.first().expect("shell"))
                .map(|e| e.tag.as_str()),
            Some("div")
        );
        assert_eq!(shadow_text, "FeynmanOpticsLive");

        let title_span = doc.query_selector("span").expect("span");
        let slot_id = doc
            .node(title_span)
            .and_then(|n| n.assigned_slot)
            .expect("assigned slot");
        assert_eq!(doc.assigned_nodes(slot_id), vec![title_span]);
    }

    #[test]
    fn mutation_observer_fires_on_all_four_ops_and_document_fragment() {
        let mut doc = parse_html5("<div id=\"app\"><p id=\"seed\">Init</p></div>");
        let app = doc.get_element_by_id("app").expect("app");
        let seed = doc.get_element_by_id("seed").expect("seed");

        let obs = doc.create_mutation_observer();
        doc.observe_mutations(
            obs,
            app,
            MutationObserverInit {
                child_list: true,
                attributes: true,
                character_data: true,
                subtree: true,
                attribute_old_value: true,
                character_data_old_value: true,
                attribute_filter: Vec::new(),
            },
        )
        .expect("observe");

        // 1. Insert via DocumentFragment + insertBefore
        let frag = doc.create_document_fragment();
        let a = doc.create_element("span");
        let b = doc.create_element("em");
        let _ = doc.append_child(frag, a);
        let _ = doc.append_child(frag, b);
        assert_eq!(doc.node(frag).map(|n| n.children.len()), Some(2));
        doc.insert_before(app, frag, Some(seed)).expect("insertBefore frag");
        assert_eq!(doc.node(frag).map(|n| n.children.len()), Some(0));

        // 2. SetAttr via classList + dataset
        assert!(doc.class_list_add(a, "card"));
        assert!(doc.class_list_contains(a, "card"));
        assert!(!doc.class_list_toggle(a, "card", None));
        assert!(doc.dataset_set(a, "videoId", "abc123"));
        assert_eq!(doc.dataset_get(a, "videoId"), Some("abc123"));

        // 3. SetText
        assert!(doc.set_text_content(seed, "Updated"));

        // 4. Remove + replaceChild + cloneNode
        let cloned = doc.clone_node(b, true).expect("cloneNode");
        assert_ne!(cloned, b);
        let replaced = doc.replace_child(app, cloned, b).expect("replaceChild");
        assert_eq!(replaced, b);
        let removed = doc.remove_child(app, cloned).expect("removeChild");
        assert_eq!(removed, cloned);

        let records = doc.take_mutation_records(obs);
        let has_insert = records.iter().any(|r| r.op == MutationOpKind::Insert);
        let has_attr = records.iter().any(|r| {
            r.op == MutationOpKind::SetAttr && r.attribute_name.as_deref() == Some("data-video-id")
        });
        let has_text = records.iter().any(|r| {
            r.op == MutationOpKind::SetText && r.old_value.as_deref() == Some("Init")
        });
        let has_remove = records.iter().any(|r| r.op == MutationOpKind::Remove);
        assert!(has_insert && has_attr && has_text && has_remove);

        // Counterfactual: disconnected observer collects zero records
        doc.disconnect_mutation_observer(obs);
        assert!(doc.set_attr(a, "title", "muted"));
        let after_disconnect = doc.take_mutation_records(obs);
        assert_ne!(records.len(), after_disconnect.len());
        assert!(after_disconnect.is_empty());
    }

    #[test]
    fn custom_elements_define_get_when_defined_and_shadow_upgrade() {
        let mut doc = parse_html5(
            "<section><ytd-card id=\"c1\" theme=\"dark\"><span slot=\"title\">Title</span></ytd-card></section>",
        );
        let card = doc.get_element_by_id("c1").expect("card");
        let before_composed: Vec<NodeId> = doc.composed_tree(card).collect();

        let waiter = doc
            .when_custom_element_defined("ytd-card")
            .expect("whenDefined");
        let ticket = match waiter {
            WhenDefinedStatus::Pending(t) => t,
            WhenDefinedStatus::Resolved(_) => panic!("expected pending waiter"),
        };
        assert!(!doc.custom_elements.is_waiter_resolved(ticket));
        assert!(doc.get_custom_element("ytd-card").is_none());

        let resolved = doc
            .define_custom_element(CustomElementDef {
                name: "ytd-card".to_string(),
                ctor_tag: "YtdCard".to_string(),
                observed_attrs: vec!["theme".to_string()],
                shadow_template_html: Some(
                    "<style>.host{color:#fff}</style><div class=\"ytd\"><slot name=\"title\"></slot></div>"
                        .to_string(),
                ),
                shadow_mode: Some(ShadowMode::Open),
            })
            .expect("define");
        assert_eq!(resolved, vec![ticket]);
        assert!(doc.custom_elements.is_waiter_resolved(ticket));
        assert!(doc.get_custom_element("ytd-card").is_some());
        assert!(doc.custom_elements.is_upgraded(card));
        assert!(doc.shadow_root_of(card).is_some());
        assert_eq!(doc.shadow_styles.len(), 1);
        assert!(doc.styles.is_empty());

        let after_composed: Vec<NodeId> = doc.composed_tree(card).collect();
        assert_ne!(before_composed, after_composed);

        assert!(doc.set_attr(card, "theme", "light"));
        let evs = doc.custom_elements.take_events();
        assert!(evs.iter().any(|e| matches!(e.kind, CustomElementEventKind::Upgraded)));
        assert!(evs.iter().any(|e| matches!(e.kind, CustomElementEventKind::Connected)));
        assert!(evs.iter().any(|e| matches!(
            &e.kind,
            CustomElementEventKind::AttributeChanged { name, new_value, .. }
            if name == "theme" && new_value.as_deref() == Some("light")
        )));
    }

    #[test]
    fn sanitized_inner_html_and_react_event_delegation_capture_bubble_retarget() {
        let mut doc = parse_html5("<div id=\"root\"><ytd-card id=\"card\"></ytd-card></div>");
        let root = doc.get_element_by_id("root").expect("root");
        let card = doc.get_element_by_id("card").expect("card");
        let sr = doc.attach_shadow(card, ShadowMode::Open).expect("shadow");
        doc.set_inner_html(
            sr,
            "<script>pwn()</script><iframe src=\"x\"></iframe><a href=\"javascript:evil()\" onclick=\"bad()\">Link</a><button id=\"like\">Like</button>",
        )
        .expect("sanitized innerHTML");
        assert!(doc.scripts.is_empty());
        assert!(doc.stats.stripped_tags >= 1);
        assert!(doc.stats.stripped_attrs >= 1);
        assert!(doc.stats.stripped_urls >= 1);

        let btn = doc.get_element_by_id("like").expect("like btn");
        let _ = doc.add_event_listener(root, "click", true, false, "root-capture");
        let _ = doc.add_event_listener(btn, "click", false, false, "btn-target");
        let _ = doc.add_event_listener(card, "click", false, false, "card-bubble");
        let _ = doc.add_event_listener(root, "click", false, false, "react-root-bubble");

        let mut ev_full = DomEvent::new("click", btn, true, true, true);
        let res_full = doc.dispatch_event_with(&mut ev_full, |_ev, _tag| {});
        let tags_full: Vec<&str> = res_full.trace.iter().map(|t| t.handler_tag.as_str()).collect();
        assert_eq!(
            tags_full,
            vec!["root-capture", "btn-target", "card-bubble", "react-root-bubble"]
        );
        let root_entry = res_full.trace.last().expect("root bubble");
        assert_eq!(root_entry.retargeted_target, card);
        assert_ne!(root_entry.retargeted_target, btn);

        let mut ev_stop = DomEvent::new("click", btn, true, true, true);
        let res_stop = doc.dispatch_event_with(&mut ev_stop, |ev, tag| {
            if tag == "btn-target" {
                ev.prevent_default();
            }
            if tag == "card-bubble" {
                ev.stop_propagation();
            }
        });
        assert!(res_stop.default_prevented);
        assert!(res_stop.propagation_stopped);
        assert_ne!(res_full.trace.len(), res_stop.trace.len());
        assert_eq!(res_stop.trace.len(), 3);
    }

    #[test]
    fn zerojs_and_browser_tab_shadow_delegation_end_to_end() {
        let mut doc = parse_html5("<div id=\"root\"><ytd-card id=\"card\"><span slot=\"t\">Hi</span></ytd-card></div>");
        let mut vm = ZeroJsVm::new(JsPolicy::default());
        let out = vm
            .eval_script(
                "let c = document.getElementById('card');\
                 let sr = c.attachShadow('open');\
                 sr.setInnerHTML('<div class=\"in\"><slot name=\"t\"></slot></div>');\
                 c.classListAdd('active');\
                 c.setDataset('itemId', 'v42');\
                 let f = document.createDocumentFragment();\
                 let n = document.createElement('p');\
                 n.setText('Tail');\
                 f.appendChild(n);\
                 c.appendChild(f);\
                 c.getDataset('itemId');",
                &mut doc,
            )
            .expect("zerojs shadow");
        assert_eq!(out, JsVal::Str("v42".to_string()));
        assert!(doc.class_list_contains(doc.get_element_by_id("card").expect("card"), "active"));

        let mut tab = BrowserTab::new(1024, 768);
        let html = "<div id=\"root\"><ytd-card id=\"card\"><template shadowrootmode=\"open\"><button id=\"inner\">Go</button></template></ytd-card></div>\
            <script>let hits = 0; document.getElementById('root').addEventListener('click', function() { hits = hits + 1; console.log('react-delegated:' + hits); });</script>";
        let _ = tab
            .load_page("https://blindlabs.ai/app", html, "", JsPolicy::default())
            .expect("load_page");
        let inner_btn = tab.document().get_element_by_id("inner").expect("inner button");
        let receipt = tab.click_node(inner_btn).expect("click inner shadow button");
        assert_eq!(receipt.handlers_fired, 1);
        assert!(receipt.console_logs.iter().any(|l| l == "react-delegated:1"));
    }
}
