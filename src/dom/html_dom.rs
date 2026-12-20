//! Zero-panic arena DOM data model and query/mutation operations.

use std::collections::HashMap;

pub use super::dom_shadow;

pub use crate::html_dom::dom_shadow::{
    assign_slots, camel_to_data_attr, composed_children, composed_event_path,
    composed_text_content, data_attr_to_camel, is_valid_shadow_host_tag, mutate_dom,
    shadow_host_of_node, shadow_root_ancestor, ComposedTreeIter, CustomElementDef,
    CustomElementEvent, CustomElementEventKind, CustomElementRegistry, DirtyMask, DomEvent,
    DomEventListener, DomEventPhase, DomNodeRole, DomOp, EventDispatchResult, EventTraceEntry,
    MutationObserverHub, MutationObserverInit, MutationOpKind, MutationRecord, ObserverId,
    ShadowMode, WhenDefinedStatus, MAX_DOM_DEPTH, MAX_DOM_NODES,
};
pub use crate::html_parse::parse_html_sanitized;
use crate::html_sanitize::{is_zerojs_script_language, is_zerojs_script_type};
use crate::zero_js_ast::JsTrap;

pub type NodeId = usize;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HtmlNamespace {
    #[default]
    Html,
    Svg,
    MathMl,
}

impl HtmlNamespace {
    /// Returns the canonical WHATWG DOM namespace URI string for this namespace.
    pub const fn uri(self) -> &'static str {
        match self {
            Self::Html => "http://www.w3.org/1999/xhtml",
            Self::Svg => "http://www.w3.org/2000/svg",
            Self::MathMl => "http://www.w3.org/1998/Math/MathML",
        }
    }

    /// Maps an optional DOM namespace URI string onto `HtmlNamespace`.
    pub fn from_uri(uri: Option<&str>) -> Self {
        match uri {
            Some("http://www.w3.org/2000/svg") => Self::Svg,
            Some("http://www.w3.org/1998/Math/MathML") => Self::MathMl,
            _ => Self::Html,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HtmlDoctype {
    pub name: Option<String>,
    pub public_id: Option<String>,
    pub system_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attr {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElementData {
    pub tag: String,
    pub namespace: HtmlNamespace,
    pub id: String,
    pub classes: Vec<String>,
    pub attrs: Vec<Attr>,
    pub value: String,
    pub inline_style: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Document,
    Element(ElementData),
    Text(String),
    Comment(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomNode {
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub kind: NodeKind,
    pub shadow_root: Option<NodeId>,
    pub assigned_slot: Option<NodeId>,
    pub node_role: DomNodeRole,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SanitizeStats {
    pub stripped_tags: usize,
    pub stripped_attrs: usize,
    pub stripped_urls: usize,
    pub script_blocks: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptExecMode {
    Classic,
    Defer,
    Async,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptTag {
    Inline(String),
    External(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectorPred<'a> { Css(&'a str), Tag(&'a str), Class(&'a str) }

pub fn event_prop_to_type(prop: &str) -> Option<&'static str> {
    match prop {
        "onload" => Some("load"), "onerror" => Some("error"),
        "onclick" => Some("click"), "oninput" => Some("input"), _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    pub nodes: Vec<DomNode>,
    pub root: NodeId,
    pub doctype: Option<(usize, HtmlDoctype)>,
    pub quirks_mode: bool,
    pub scripts: Vec<String>,
    pub script_tags: Vec<ScriptTag>,
    pub script_exec_modes: Vec<ScriptExecMode>,
    pub styles: Vec<String>,
    pub styles_in_dom: bool,
    pub stats: SanitizeStats,
    pub shadow_styles: Vec<(NodeId, String)>,
    pub doc_adopted_stylesheets: Vec<String>,
    pub shadow_adopted_stylesheets: HashMap<NodeId, Vec<String>>,
    pub adopted_style_gen: u64,
    pub template_contents: Vec<(NodeId, NodeId)>,
    pub custom_elements: CustomElementRegistry,
    pub mutation_observers: MutationObserverHub,
    pub event_listeners: Vec<DomEventListener>,
    pub dirty_mask: DirtyMask,
    pub dom_epoch: u64,
    pub dirty_gen: u64,
    pub layout_dirty_gen: u64,
    pub paint_dirty_gen: u64,
    pub style_gen: u64,
    pub paint_only_eligible: bool,
    pub paint_dirty_nodes: Vec<NodeId>,
    pub img_natural_sizes: HashMap<NodeId, (u32, u32)>,
    pub allow_dynamic_style: bool,
    pub allow_airlocked_script_src: bool,
    js_created_scripts: Vec<NodeId>,
    queued_script_chunks: Vec<NodeId>,
    dynamic_chunks_queued: usize,
    pending_script_chunks: Vec<(u64, String, NodeId)>,
    pending_attested_inline_scripts: Vec<(u64, String, NodeId)>,
    server_deferred_script_hashes: Vec<[u8; 32]>,
    next_script_chunk_id: u64,
    next_listener_id: u64,
}

impl Document {
    pub fn empty() -> Self {
        Self {
            nodes: vec![DomNode {
                id: 0,
                parent: None,
                children: Vec::new(),
                kind: NodeKind::Document,
                shadow_root: None,
                assigned_slot: None,
                node_role: DomNodeRole::Normal,
            }],
            root: 0,
            doctype: None,
            quirks_mode: false,
            scripts: Vec::new(),
            script_tags: Vec::new(),
            script_exec_modes: Vec::new(),
            styles: Vec::new(),
            styles_in_dom: false,
            stats: SanitizeStats::default(),
            shadow_styles: Vec::new(),
            doc_adopted_stylesheets: Vec::new(),
            shadow_adopted_stylesheets: HashMap::new(),
            adopted_style_gen: 0,
            template_contents: Vec::new(),
            custom_elements: CustomElementRegistry::default(),
            mutation_observers: MutationObserverHub::default(),
            event_listeners: Vec::new(),
            dirty_mask: DirtyMask::NONE,
            dom_epoch: 0,
            dirty_gen: 0,
            layout_dirty_gen: 0,
            paint_dirty_gen: 0,
            style_gen: 0,
            paint_only_eligible: false,
            paint_dirty_nodes: Vec::new(),
            img_natural_sizes: HashMap::new(),
            allow_dynamic_style: false,
            allow_airlocked_script_src: false,
            js_created_scripts: Vec::new(),
            queued_script_chunks: Vec::new(),
            dynamic_chunks_queued: 0,
            pending_script_chunks: Vec::new(),
            pending_attested_inline_scripts: Vec::new(),
            server_deferred_script_hashes: Vec::new(),
            next_script_chunk_id: 1,
            next_listener_id: 1,
        }
    }

    pub fn mark_dirty(&mut self, mask: DirtyMask) {
        if !mask.is_empty() {
            self.dirty_mask = self.dirty_mask.union(mask);
            self.dom_epoch = self.dom_epoch.saturating_add(1);
            self.dirty_gen = self.dirty_gen.saturating_add(1);
            self.layout_dirty_gen = self.layout_dirty_gen.saturating_add(1);
            if mask.contains(DirtyMask::STYLE) {
                self.style_gen = self.style_gen.saturating_add(1);
            }
        }
    }

    /// Stores host-decoded `<img>` natural pixel dimensions, marking layout dirty on change.
    pub fn set_img_natural_size(&mut self, id: NodeId, w: u32, h: u32) -> bool {
        if w == 0 || h == 0 || self.element(id).is_none() {
            return false;
        }
        if self.img_natural_sizes.get(&id).copied() == Some((w, h)) {
            return false;
        }
        self.img_natural_sizes.insert(id, (w, h));
        self.mark_dirty(DirtyMask::LAYOUT);
        true
    }

    /// Returns host-decoded `<img>` natural pixel dimensions if recorded.
    pub fn img_natural_size(&self, id: NodeId) -> Option<(u32, u32)> {
        self.img_natural_sizes.get(&id).copied()
    }

    pub fn node(&self, id: NodeId) -> Option<&DomNode> {
        self.nodes.get(id)
    }

    pub fn element(&self, id: NodeId) -> Option<&ElementData> {
        let NodeKind::Element(el) = &self.nodes.get(id)?.kind else {
            return None;
        };
        Some(el)
    }

    pub fn element_mut(&mut self, id: NodeId) -> Option<&mut ElementData> {
        let NodeKind::Element(el) = &mut self.nodes.get_mut(id)?.kind else {
            return None;
        };
        Some(el)
    }

    fn push_node(&mut self, kind: NodeKind, node_role: DomNodeRole) -> NodeId {
        let id = self.nodes.len();
        self.nodes.push(DomNode {
            id,
            parent: None,
            children: Vec::new(),
            kind,
            shadow_root: None,
            assigned_slot: None,
            node_role,
        });
        id
    }

    pub fn create_element(&mut self, tag: &str) -> NodeId {
        self.create_element_raw(tag, false)
    }

    pub fn create_element_raw(&mut self, tag: &str, preserve_case: bool) -> NodeId {
        self.create_element_ns(tag, HtmlNamespace::Html, preserve_case)
    }

    pub fn create_element_ns(
        &mut self,
        tag: &str,
        namespace: HtmlNamespace,
        preserve_case: bool,
    ) -> NodeId {
        let name = if preserve_case { tag.to_string() } else { tag.to_ascii_lowercase() };
        let is_airlocked_script =
            self.allow_airlocked_script_src && namespace == HtmlNamespace::Html && name == "script";
        let id = self.push_node(
            NodeKind::Element(ElementData {
                tag: name,
                namespace,
                id: String::new(),
                classes: Vec::new(),
                attrs: Vec::new(),
                value: String::new(),
                inline_style: String::new(),
            }),
            DomNodeRole::Normal,
        );
        if is_airlocked_script {
            self.js_created_scripts.push(id);
        }
        id
    }

    pub fn create_text(&mut self, text: &str) -> NodeId {
        self.push_node(NodeKind::Text(text.to_string()), DomNodeRole::Normal)
    }

    pub fn create_comment(&mut self, data: &str) -> NodeId {
        self.push_node(NodeKind::Comment(data.to_string()), DomNodeRole::Normal)
    }

    pub fn is_comment(&self, id: NodeId) -> bool {
        matches!(self.node(id).map(|n| &n.kind), Some(NodeKind::Comment(_)))
    }

    pub fn comment_data(&self, id: NodeId) -> Option<&str> {
        match &self.node(id)?.kind {
            NodeKind::Comment(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn set_comment_data(&mut self, id: NodeId, data: &str) -> bool {
        self.is_comment(id) && self.set_text_content(id, data)
    }

    fn adjacent_sibling(&self, id: NodeId, delta: isize) -> Option<NodeId> {
        let pid = self.node(id)?.parent?;
        let children = &self.node(pid)?.children;
        let pos = children.iter().position(|&c| c == id)?;
        children.get(pos.checked_add_signed(delta)?).copied()
    }

    pub fn previous_sibling(&self, id: NodeId) -> Option<NodeId> {
        self.adjacent_sibling(id, -1)
    }

    pub fn next_sibling(&self, id: NodeId) -> Option<NodeId> {
        self.adjacent_sibling(id, 1)
    }

    fn adjacent_element_sibling(&self, id: NodeId, forward: bool) -> Option<NodeId> {
        let pid = self.node(id)?.parent?;
        let children = &self.node(pid)?.children;
        let pos = children.iter().position(|&c| c == id)?;
        if forward {
            children.get(pos + 1..)?.iter().copied().find(|&c| self.element(c).is_some())
        } else {
            children.get(..pos)?.iter().rev().copied().find(|&c| self.element(c).is_some())
        }
    }

    pub fn previous_element_sibling(&self, id: NodeId) -> Option<NodeId> {
        self.adjacent_element_sibling(id, false)
    }

    pub fn next_element_sibling(&self, id: NodeId) -> Option<NodeId> {
        self.adjacent_element_sibling(id, true)
    }

    pub fn create_document_fragment(&mut self) -> NodeId {
        self.push_node(NodeKind::Document, DomNodeRole::DocumentFragment)
    }

    pub fn create_sub_document(&mut self, is_xml: bool) -> NodeId {
        self.push_node(NodeKind::Document, DomNodeRole::SubDocument { is_xml })
    }

    pub fn is_document_node(&self, id: NodeId) -> bool {
        matches!(
            self.node(id).map(|n| (&n.kind, n.node_role)),
            Some((
                NodeKind::Document,
                DomNodeRole::Normal | DomNodeRole::SubDocument { .. }
            ))
        )
    }

    pub fn is_xml_node(&self, id: NodeId) -> bool {
        let mut cur = Some(id);
        let mut hops: usize = 0;
        while let Some(nid) = cur {
            if hops >= MAX_DOM_DEPTH {
                return false;
            }
            let Some(node) = self.node(nid) else {
                return false;
            };
            if let DomNodeRole::SubDocument { is_xml } = node.node_role {
                return is_xml;
            }
            cur = node.parent;
            hops = hops.saturating_add(1);
        }
        false
    }

    pub fn is_document_fragment(&self, id: NodeId) -> bool {
        matches!(
            self.node(id).map(|n| n.node_role),
            Some(DomNodeRole::DocumentFragment)
        )
    }

    pub fn is_shadow_root(&self, id: NodeId) -> bool {
        matches!(
            self.node(id).map(|n| n.node_role),
            Some(DomNodeRole::ShadowRoot { .. })
        )
    }

    pub fn template_content(&self, template_id: NodeId) -> Option<NodeId> {
        self.template_contents
            .iter()
            .find(|(tid, _)| *tid == template_id)
            .map(|(_, frag)| *frag)
    }

    pub fn ensure_template_content(&mut self, template_id: NodeId) -> Option<NodeId> {
        if !self.element(template_id).is_some_and(|e| e.tag == "template") {
            return None;
        }
        if let Some(frag) = self.template_content(template_id) {
            return Some(frag);
        }
        if self.nodes.len() >= MAX_DOM_NODES {
            return None;
        }
        let frag = self.create_document_fragment();
        self.template_contents.push((template_id, frag));
        Some(frag)
    }

    pub fn is_template_fragment(&self, id: NodeId) -> bool {
        self.template_contents.iter().any(|(_, frag)| *frag == id)
    }

    pub fn template_owner(&self, frag_id: NodeId) -> Option<NodeId> {
        self.template_contents
            .iter()
            .find(|(_, frag)| *frag == frag_id)
            .map(|(tid, _)| *tid)
    }

    pub fn owning_subdoc(&self, id: NodeId) -> Option<NodeId> {
        let mut cur = Some(id);
        let mut hops: usize = 0;
        while let Some(nid) = cur {
            if hops >= MAX_DOM_DEPTH {
                return None;
            }
            let node = self.node(nid)?;
            if matches!(node.node_role, DomNodeRole::SubDocument { .. }) {
                return Some(nid);
            }
            cur = node.parent.or_else(|| self.template_owner(nid));
            hops = hops.saturating_add(1);
        }
        None
    }

    pub fn is_in_inert_template(&self, id: NodeId) -> bool {
        if self.template_contents.is_empty() {
            return false;
        }
        let mut cur = Some(id);
        let mut hops: usize = 0;
        while let Some(nid) = cur {
            if hops >= MAX_DOM_DEPTH {
                return false;
            }
            if self.is_template_fragment(nid) {
                return true;
            }
            cur = self.node(nid).and_then(|n| n.parent);
            hops = hops.saturating_add(1);
        }
        false
    }

    pub fn clone_subtree(&mut self, src_root: NodeId) -> Result<NodeId, JsTrap> {
        self.clone_node(src_root, true)
    }

    pub fn slot_assigned_nodes(&self, slot_id: NodeId) -> Vec<NodeId> {
        self.assigned_nodes(slot_id)
    }

    pub fn ordered_script_indices(&self) -> Vec<usize> {
        let mut immediate = Vec::with_capacity(self.script_tags.len());
        let mut deferred = Vec::new();
        for idx in 0..self.script_tags.len() {
            if self.script_exec_modes.get(idx).copied() == Some(ScriptExecMode::Defer) {
                deferred.push(idx);
            } else {
                immediate.push(idx);
            }
        }
        immediate.extend(deferred);
        immediate
    }

    pub fn attach_shadow(&mut self, host: NodeId, mode: ShadowMode) -> Result<NodeId, JsTrap> {
        if self.nodes.len() >= MAX_DOM_NODES {
            return Err(JsTrap::HeapLimitExceeded);
        }
        let Some(tag) = self.element(host).map(|e| e.tag.clone()) else {
            return Err(JsTrap::TypeError(
                "attachShadow requires an Element host".to_string(),
            ));
        };
        if !is_valid_shadow_host_tag(&tag) {
            return Err(JsTrap::RuntimeError(format!(
                "NotSupportedError: tag cannot host a ShadowRoot: {tag}"
            )));
        }
        if self.node(host).and_then(|n| n.shadow_root).is_some() {
            return Err(JsTrap::RuntimeError(
                "NotSupportedError: element already has an attached ShadowRoot".to_string(),
            ));
        }
        let sr_id = self.nodes.len();
        self.nodes.push(DomNode {
            id: sr_id,
            parent: None,
            children: Vec::new(),
            kind: NodeKind::Document,
            shadow_root: None,
            assigned_slot: None,
            node_role: DomNodeRole::ShadowRoot { host, mode },
        });
        if let Some(hnode) = self.nodes.get_mut(host) {
            hnode.shadow_root = Some(sr_id);
        }
        assign_slots(self, host);
        self.mark_dirty(DirtyMask::SLOTS.union(DirtyMask::LAYOUT));
        Ok(sr_id)
    }

    pub fn shadow_root_of(&self, host: NodeId) -> Option<NodeId> {
        let sr_id = self.node(host)?.shadow_root?;
        match self.node(sr_id)?.node_role {
            DomNodeRole::ShadowRoot {
                mode: ShadowMode::Open,
                ..
            } => Some(sr_id),
            _ => None,
        }
    }

    pub fn raw_shadow_root_of(&self, host: NodeId) -> Option<NodeId> {
        self.node(host)?.shadow_root
    }

    pub fn resolve_shadow_root_id(&self, host_or_root: NodeId) -> Option<NodeId> {
        if self.is_shadow_root(host_or_root) {
            Some(host_or_root)
        } else {
            self.raw_shadow_root_of(host_or_root)
        }
    }

    pub fn set_doc_adopted_stylesheets(&mut self, sheets: Vec<String>) {
        if self.doc_adopted_stylesheets == sheets {
            return;
        }
        self.doc_adopted_stylesheets = sheets;
        self.adopted_style_gen = self.adopted_style_gen.saturating_add(1);
        self.mark_dirty(DirtyMask::STYLE.union(DirtyMask::LAYOUT));
    }

    pub fn doc_adopted_stylesheets(&self) -> &[String] {
        &self.doc_adopted_stylesheets
    }

    pub fn set_shadow_adopted_stylesheets(&mut self, host_or_root: NodeId, sheets: Vec<String>) {
        let Some(sr_id) = self.resolve_shadow_root_id(host_or_root) else {
            return;
        };
        if sheets.is_empty() {
            if self.shadow_adopted_stylesheets.remove(&sr_id).is_none() {
                return;
            }
        } else {
            if self.shadow_adopted_stylesheets.get(&sr_id) == Some(&sheets) {
                return;
            }
            self.shadow_adopted_stylesheets.insert(sr_id, sheets);
        }
        self.adopted_style_gen = self.adopted_style_gen.saturating_add(1);
        self.mark_dirty(DirtyMask::STYLE.union(DirtyMask::LAYOUT));
    }

    pub fn shadow_adopted_stylesheets(&self, host_or_root: NodeId) -> &[String] {
        let Some(sr_id) = self.resolve_shadow_root_id(host_or_root) else {
            return &[];
        };
        self.shadow_adopted_stylesheets
            .get(&sr_id)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub fn composed_tree(&self, root: NodeId) -> ComposedTreeIter<'_> {
        ComposedTreeIter::new(self, root)
    }

    pub fn composed_children(&self, id: NodeId) -> Vec<NodeId> {
        composed_children(self, id)
    }

    pub fn composed_text_content(&self, id: NodeId) -> String {
        composed_text_content(self, id)
    }

    pub fn assigned_nodes(&self, slot_id: NodeId) -> Vec<NodeId> {
        let Some(host) = shadow_host_of_node(self, slot_id) else {
            return Vec::new();
        };
        let assigned: Vec<NodeId> = self
            .node(host)
            .map(|n| {
                n.children
                    .iter()
                    .copied()
                    .filter(|&cid| self.node(cid).and_then(|c| c.assigned_slot) == Some(slot_id))
                    .collect()
            })
            .unwrap_or_default();
        if assigned.is_empty() {
            self.node(slot_id)
                .map(|n| n.children.clone())
                .unwrap_or_default()
        } else {
            assigned
        }
    }

    fn push_unique_script_id(list: &mut Vec<NodeId>, id: NodeId) {
        if !list.contains(&id) {
            list.push(id);
        }
    }

    pub fn mark_js_created_script(&mut self, id: NodeId) {
        if self.allow_airlocked_script_src
            && self.element(id).is_some_and(|e| e.tag == "script")
        {
            Self::push_unique_script_id(&mut self.js_created_scripts, id);
        }
    }

    pub fn is_js_created_script(&self, id: NodeId) -> bool {
        self.js_created_scripts.contains(&id)
    }

    pub fn mark_script_already_started(&mut self, id: NodeId) {
        if self.element(id).is_some_and(|e| e.tag == "script") {
            Self::push_unique_script_id(&mut self.queued_script_chunks, id);
        }
    }

    pub fn record_server_deferred_script_hash(&mut self, digest: [u8; 32]) -> bool {
        const MAX_SERVER_DEFERRED_SCRIPT_HASHES: usize = 256;
        if self.server_deferred_script_hashes.len() >= MAX_SERVER_DEFERRED_SCRIPT_HASHES {
            return false;
        }
        self.server_deferred_script_hashes.push(digest);
        true
    }

    pub fn take_pending_script_chunks_raw(&mut self) -> Vec<(u64, String, NodeId)> {
        std::mem::take(&mut self.pending_script_chunks)
    }

    pub fn take_pending_attested_inline_scripts(&mut self) -> Vec<(u64, String, NodeId)> {
        std::mem::take(&mut self.pending_attested_inline_scripts)
    }

    fn is_style_node_or_parent(&self, id: NodeId) -> bool {
        self.element(id).is_some_and(|e| e.tag == "style")
            || self
                .node(id)
                .and_then(|n| n.parent)
                .is_some_and(|p| self.element(p).is_some_and(|e| e.tag == "style"))
    }

    fn subtree_has_style(&self, root: NodeId) -> bool {
        self.element(root).is_some_and(|e| e.tag == "style")
            || !self.match_subtree(root, SelectorPred::Tag("style"), true).is_empty()
    }

    fn script_attrs_executable(&self, id: NodeId) -> bool {
        if let Some(raw_ty) = self.get_attr(id, "type") {
            if !raw_ty.trim().is_empty() {
                return is_zerojs_script_type(raw_ty);
            }
        }
        if let Some(raw_lang) = self.get_attr(id, "language") {
            return is_zerojs_script_language(raw_lang);
        }
        true
    }

    fn maybe_enqueue_script_for_text_target(&mut self, id: NodeId) {
        if !self.allow_airlocked_script_src || self.js_created_scripts.is_empty() {
            return;
        }
        if self.element(id).is_some_and(|e| e.tag == "script") {
            self.maybe_enqueue_script_chunk(id);
        } else if let Some(parent) = self.node(id).and_then(|n| n.parent) {
            if self.element(parent).is_some_and(|e| e.tag == "script") {
                self.maybe_enqueue_script_chunk(parent);
            }
        }
    }

    fn maybe_enqueue_script_chunk(&mut self, id: NodeId) {
        if !self.allow_airlocked_script_src
            || !self.js_created_scripts.contains(&id)
            || self.queued_script_chunks.contains(&id)
            || self.dynamic_chunks_queued >= crate::constants::vm_sentinels::MAX_DYNAMIC_SCRIPT_CHUNKS
        {
            return;
        }
        if !self.element(id).is_some_and(|e| e.tag == "script") {
            return;
        }
        if self.is_in_inert_template(id) || !dom_shadow::is_connected_to_document(self, id) {
            return;
        }
        if !self.script_attrs_executable(id) {
            return;
        }
        if let Some(raw_src) = self
            .get_attr(id, "src")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        {
            let chunk_id = self.next_script_chunk_id;
            self.next_script_chunk_id = self.next_script_chunk_id.saturating_add(1);
            self.queued_script_chunks.push(id);
            self.dynamic_chunks_queued = self.dynamic_chunks_queued.saturating_add(1);
            self.pending_script_chunks.push((chunk_id, raw_src, id));
            return;
        }
        if self.server_deferred_script_hashes.is_empty() {
            return;
        }
        let body = self.text_content(id);
        if body.is_empty() {
            return;
        }
        let digest = crate::sha256::sha256(body.as_bytes());
        let Some(pos) = self
            .server_deferred_script_hashes
            .iter()
            .position(|x| x == &digest)
        else {
            return;
        };
        // Consume 1-to-1 multiplicity slot so one server script cannot be replayed in a loop.
        self.server_deferred_script_hashes.swap_remove(pos);
        let chunk_id = self.next_script_chunk_id;
        self.next_script_chunk_id = self.next_script_chunk_id.saturating_add(1);
        self.queued_script_chunks.push(id);
        self.dynamic_chunks_queued = self.dynamic_chunks_queued.saturating_add(1);
        self.pending_attested_inline_scripts
            .push((chunk_id, body, id));
    }

    fn enqueue_scripts_in_subtree(&mut self, root: NodeId) {
        if !self.allow_airlocked_script_src || self.js_created_scripts.is_empty() {
            return;
        }
        let mut stack = vec![root];
        let mut candidates = Vec::new();
        let mut visited: usize = 0;
        while let Some(nid) = stack.pop() {
            if visited >= MAX_DOM_NODES {
                break;
            }
            visited = visited.saturating_add(1);
            if self.js_created_scripts.contains(&nid) {
                candidates.push(nid);
            }
            if let Some(node) = self.node(nid) {
                for &cid in node.children.iter().rev() {
                    stack.push(cid);
                }
            }
        }
        for nid in candidates {
            self.maybe_enqueue_script_chunk(nid);
        }
    }

    fn collect_inserted_roots(&self, child: NodeId) -> Vec<NodeId> {
        if self.is_document_fragment(child) {
            self.node(child).map(|n| n.children.clone()).unwrap_or_default()
        } else {
            vec![child]
        }
    }

    fn finish_dom_insert(&mut self, parent: NodeId, inserted_roots: &[NodeId], had_style: bool) {
        if had_style || self.is_style_node_or_parent(parent) {
            self.mark_dirty(DirtyMask::STYLE.union(DirtyMask::LAYOUT));
        }
        if self.allow_airlocked_script_src
            && !self.js_created_scripts.is_empty()
            && self.element(parent).is_some_and(|e| e.tag == "script")
            && !inserted_roots.is_empty()
        {
            self.maybe_enqueue_script_chunk(parent);
        }
        for &rid in inserted_roots {
            self.enqueue_scripts_in_subtree(rid);
        }
    }

    pub fn append_child(&mut self, parent: NodeId, child: NodeId) -> bool {
        if parent == child || parent >= self.nodes.len() || child >= self.nodes.len() {
            return false;
        }
        let had_style = self.is_style_node_or_parent(parent) || self.subtree_has_style(child);
        let roots = self.collect_inserted_roots(child);
        let ok = mutate_dom(
            self,
            DomOp::Insert {
                parent,
                child,
                before: None,
            },
        )
        .is_ok();
        if ok {
            self.finish_dom_insert(parent, &roots, had_style);
        }
        ok
    }

    pub fn insert_before(
        &mut self,
        parent: NodeId,
        new_child: NodeId,
        ref_child: Option<NodeId>,
    ) -> Result<NodeId, JsTrap> {
        let had_style = self.is_style_node_or_parent(parent) || self.subtree_has_style(new_child);
        let roots = self.collect_inserted_roots(new_child);
        let _ = mutate_dom(
            self,
            DomOp::Insert {
                parent,
                child: new_child,
                before: ref_child,
            },
        )?;
        self.finish_dom_insert(parent, &roots, had_style);
        Ok(new_child)
    }

    pub fn remove_child(&mut self, parent: NodeId, child: NodeId) -> Result<NodeId, JsTrap> {
        let had_style = self.is_style_node_or_parent(parent) || self.subtree_has_style(child);
        let _ = mutate_dom(self, DomOp::Remove { parent, child })?;
        if had_style {
            self.mark_dirty(DirtyMask::STYLE.union(DirtyMask::LAYOUT));
        }
        Ok(child)
    }

    pub fn replace_child(
        &mut self,
        parent: NodeId,
        new_child: NodeId,
        old_child: NodeId,
    ) -> Result<NodeId, JsTrap> {
        let had_style = self.is_style_node_or_parent(parent)
            || self.subtree_has_style(new_child)
            || self.subtree_has_style(old_child);
        let roots = self.collect_inserted_roots(new_child);
        let _ = mutate_dom(
            self,
            DomOp::Insert {
                parent,
                child: new_child,
                before: Some(old_child),
            },
        )?;
        let _ = mutate_dom(
            self,
            DomOp::Remove {
                parent,
                child: old_child,
            },
        )?;
        self.finish_dom_insert(parent, &roots, had_style);
        Ok(old_child)
    }

    pub fn clone_node(&mut self, target: NodeId, deep: bool) -> Result<NodeId, JsTrap> {
        self.clone_node_depth(target, deep, 0)
    }

    fn clone_node_depth(
        &mut self,
        target: NodeId,
        deep: bool,
        depth: usize,
    ) -> Result<NodeId, JsTrap> {
        if depth >= MAX_DOM_DEPTH {
            return Err(JsTrap::TypeError("cloneNode depth exceeded".to_string()));
        }
        if self.nodes.len() >= MAX_DOM_NODES {
            return Err(JsTrap::HeapLimitExceeded);
        }
        let Some(orig) = self.node(target).cloned() else {
            return Err(JsTrap::TypeError("cloneNode target out of bounds".to_string()));
        };
        let role = match orig.node_role {
            DomNodeRole::DocumentFragment => DomNodeRole::DocumentFragment,
            DomNodeRole::SubDocument { is_xml } => DomNodeRole::SubDocument { is_xml },
            DomNodeRole::Normal | DomNodeRole::ShadowRoot { .. } => DomNodeRole::Normal,
        };
        let new_id = self.nodes.len();
        let is_script = matches!(&orig.kind, NodeKind::Element(e) if e.tag == "script");
        let is_tpl = matches!(&orig.kind, NodeKind::Element(e) if e.tag == "template");
        self.nodes.push(DomNode {
            id: new_id,
            parent: None,
            children: Vec::new(),
            kind: orig.kind,
            shadow_root: None,
            assigned_slot: None,
            node_role: role,
        });
        if self.allow_airlocked_script_src && is_script {
            self.js_created_scripts.push(new_id);
        }
        if deep {
            for cid in orig.children {
                let c_clone = self.clone_node_depth(cid, true, depth.saturating_add(1))?;
                let _ = self.append_child(new_id, c_clone);
            }
            if let Some(src_frag) = self.template_content(target) {
                let cloned_frag =
                    self.clone_node_depth(src_frag, true, depth.saturating_add(1))?;
                self.template_contents.push((new_id, cloned_frag));
            } else if is_tpl {
                let _ = self.ensure_template_content(new_id);
            }
        } else if is_tpl {
            let _ = self.ensure_template_content(new_id);
        }
        Ok(new_id)
    }

    pub fn get_element_by_id(&self, target_id: &str) -> Option<NodeId> {
        self.get_element_by_id_in(self.root, target_id)
    }

    pub fn get_element_by_id_in(&self, root: NodeId, target_id: &str) -> Option<NodeId> {
        if target_id.is_empty() {
            return None;
        }
        let root_node = self.node(root)?;
        let mut stack: Vec<NodeId> = root_node.children.iter().rev().copied().collect();
        let mut visited: usize = 0;
        while let Some(nid) = stack.pop() {
            if visited >= MAX_DOM_NODES {
                break;
            }
            visited = visited.saturating_add(1);
            if self.element(nid).is_some_and(|el| el.id == target_id)
                && !self.is_in_inert_template(nid)
            {
                return Some(nid);
            }
            if let Some(node) = self.node(nid) {
                if let Some(sr) = node.shadow_root {
                    stack.push(sr);
                }
                stack.extend(node.children.iter().rev().copied());
            }
        }
        None
    }

    pub fn match_subtree(
        &self,
        root: NodeId,
        pred: SelectorPred<'_>,
        first_only: bool,
    ) -> Vec<NodeId> {
        let is_xml = self.is_xml_node(root);
        if let SelectorPred::Css(s) = pred {
            return crate::html_query::query_doc_scoped(self, root, s, first_only, is_xml);
        }
        let Some(root_node) = self.node(root) else {
            return Vec::new();
        };
        let (tag, cls): (&str, Vec<&str>) = match pred {
            SelectorPred::Css(_) => unreachable!(),
            SelectorPred::Tag(t) => (t.trim(), Vec::new()),
            SelectorPred::Class(c) => ("", c.split_whitespace().collect()),
        };
        if tag.is_empty() && cls.is_empty() {
            return Vec::new();
        }
        let (mut out, mut stack, mut visited) = (
            Vec::new(),
            root_node.children.iter().rev().copied().collect::<Vec<_>>(),
            0usize,
        );
        while let Some(nid) = stack.pop() {
            if visited >= MAX_DOM_NODES {
                break;
            }
            visited = visited.saturating_add(1);
            let ok = match pred {
                SelectorPred::Css(_) => false,
                SelectorPred::Tag(_) => self.element(nid).is_some_and(|e| {
                    tag == "*"
                        || if is_xml {
                            e.tag == tag
                        } else {
                            e.tag.eq_ignore_ascii_case(tag)
                        }
                }),
                SelectorPred::Class(_) => self.element(nid).is_some_and(|e| {
                    cls.iter().all(|w| e.classes.iter().any(|c| c == w))
                }),
            };
            if ok {
                out.push(nid);
                if first_only {
                    return out;
                }
            }
            if let Some(node) = self.node(nid) {
                stack.extend(node.children.iter().rev().copied());
            }
        }
        out
    }

    pub fn query_selector(&self, selector: &str) -> Option<NodeId> {
        self.query_selector_in(self.root, selector)
    }

    pub fn query_selector_all(&self, selector: &str) -> Vec<NodeId> {
        self.query_selector_all_in(self.root, selector)
    }

    pub fn query_selector_in(&self, root: NodeId, selector: &str) -> Option<NodeId> {
        self.match_subtree(root, SelectorPred::Css(selector), true)
            .into_iter()
            .next()
    }

    pub fn query_selector_all_in(&self, root: NodeId, selector: &str) -> Vec<NodeId> {
        self.match_subtree(root, SelectorPred::Css(selector), false)
    }

    pub fn get_elements_by_tag_name(&self, tag: &str) -> Vec<NodeId> {
        self.get_elements_by_tag_name_in(self.root, tag)
    }

    pub fn get_elements_by_tag_name_in(&self, root: NodeId, tag: &str) -> Vec<NodeId> {
        self.match_subtree(root, SelectorPred::Tag(tag), false)
    }

    pub fn get_elements_by_class_name(&self, classes: &str) -> Vec<NodeId> {
        self.get_elements_by_class_name_in(self.root, classes)
    }

    pub fn get_elements_by_class_name_in(&self, root: NodeId, classes: &str) -> Vec<NodeId> {
        self.match_subtree(root, SelectorPred::Class(classes), false)
    }

    pub fn set_text_content(&mut self, id: NodeId, text: &str) -> bool {
        if id >= self.nodes.len() {
            return false;
        }
        let ok = mutate_dom(
            self,
            DomOp::SetText {
                target: id,
                text: text.to_string(),
            },
        )
        .is_ok();
        if ok {
            if self.is_style_node_or_parent(id) {
                self.mark_dirty(DirtyMask::STYLE.union(DirtyMask::LAYOUT));
            }
            self.maybe_enqueue_script_for_text_target(id);
        }
        ok
    }
}

#[path = "html_dom_ops.rs"]
mod html_dom_ops;
pub(crate) use html_dom_ops::find_inline_decl_span;
