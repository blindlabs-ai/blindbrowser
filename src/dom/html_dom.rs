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
use crate::html_query::{matches_ancestors, matches_simple_selector, split_selector_groups};
use crate::html_sanitize::{is_zerojs_script_language, is_zerojs_script_type};
use crate::zero_js_ast::JsTrap;

pub type NodeId = usize;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attr {
    pub name: String,
    pub value: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ElementData {
    pub tag: String,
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
    pub scripts: Vec<String>,
    pub script_tags: Vec<ScriptTag>,
    pub script_exec_modes: Vec<ScriptExecMode>,
    pub styles: Vec<String>,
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
    pub allow_dynamic_style: bool,
    pub allow_airlocked_script_src: bool,
    js_created_scripts: Vec<NodeId>,
    queued_script_chunks: Vec<NodeId>,
    pending_script_chunks: Vec<(u64, String, NodeId)>,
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
            scripts: Vec::new(),
            script_tags: Vec::new(),
            script_exec_modes: Vec::new(),
            styles: Vec::new(),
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
            allow_dynamic_style: false,
            allow_airlocked_script_src: false,
            js_created_scripts: Vec::new(),
            queued_script_chunks: Vec::new(),
            pending_script_chunks: Vec::new(),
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
        let low = tag.to_ascii_lowercase();
        let is_airlocked_script = self.allow_airlocked_script_src && low == "script";
        let id = self.push_node(
            NodeKind::Element(ElementData {
                tag: low,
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

    pub fn create_document_fragment(&mut self) -> NodeId {
        self.push_node(NodeKind::Document, DomNodeRole::DocumentFragment)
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
            return Err(JsTrap::TypeError(format!(
                "tag cannot host a ShadowRoot: {tag}"
            )));
        }
        if self.node(host).and_then(|n| n.shadow_root).is_some() {
            return Err(JsTrap::TypeError(
                "element already has an attached ShadowRoot".to_string(),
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

    pub fn mark_js_created_script(&mut self, id: NodeId) {
        if self.allow_airlocked_script_src
            && self.element(id).is_some_and(|e| e.tag == "script")
            && !self.js_created_scripts.contains(&id)
        {
            self.js_created_scripts.push(id);
        }
    }

    pub fn is_js_created_script(&self, id: NodeId) -> bool {
        self.js_created_scripts.contains(&id)
    }

    pub fn take_pending_script_chunks_raw(&mut self) -> Vec<(u64, String, NodeId)> {
        std::mem::take(&mut self.pending_script_chunks)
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

    fn maybe_enqueue_script_chunk(&mut self, id: NodeId) {
        const MAX_DYNAMIC_SCRIPT_CHUNKS: usize = 64;
        if !self.allow_airlocked_script_src
            || !self.js_created_scripts.contains(&id)
            || self.queued_script_chunks.contains(&id)
            || self.queued_script_chunks.len() >= MAX_DYNAMIC_SCRIPT_CHUNKS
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
        let Some(raw_src) = self
            .get_attr(id, "src")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
        else {
            return;
        };
        let chunk_id = self.next_script_chunk_id;
        self.next_script_chunk_id = self.next_script_chunk_id.saturating_add(1);
        self.queued_script_chunks.push(id);
        self.pending_script_chunks.push((chunk_id, raw_src, id));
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
            DomNodeRole::Normal | DomNodeRole::ShadowRoot { .. } => DomNodeRole::Normal,
        };
        let new_id = self.nodes.len();
        let is_script = matches!(&orig.kind, NodeKind::Element(e) if e.tag == "script");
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
                let cloned_frag = self.clone_node_depth(src_frag, true, depth.saturating_add(1))?;
                self.template_contents.push((new_id, cloned_frag));
            }
        }
        Ok(new_id)
    }

    pub fn get_element_by_id(&self, target_id: &str) -> Option<NodeId> {
        if target_id.is_empty() {
            return None;
        }
        self.nodes.iter().find_map(|n| match &n.kind {
            NodeKind::Element(el) if el.id == target_id && !self.is_in_inert_template(n.id) => {
                Some(n.id)
            }
            _ => None,
        })
    }

    pub fn match_subtree(&self, root: NodeId, pred: SelectorPred<'_>, first_only: bool) -> Vec<NodeId> {
        let Some(root_node) = self.node(root) else { return Vec::new(); };
        let (css, tag, cls) = match pred {
            SelectorPred::Css(s) => (split_selector_groups(s), "", Vec::new()),
            SelectorPred::Tag(t) => (Vec::new(), t.trim(), Vec::new()),
            SelectorPred::Class(c) => (Vec::new(), "", c.split_whitespace().collect()),
        };
        if css.is_empty() && tag.is_empty() && cls.is_empty() { return Vec::new(); }
        let (mut out, mut stack, mut visited) = (Vec::new(), root_node.children.iter().rev().copied().collect::<Vec<_>>(), 0usize);
        while let Some(nid) = stack.pop() {
            if visited >= MAX_DOM_NODES { break; }
            visited = visited.saturating_add(1);
            let ok = match pred {
                SelectorPred::Css(_) => css.iter().any(|p| p.last().is_some_and(|&l| matches_simple_selector(self, nid, l) && matches_ancestors(self, nid, p))),
                SelectorPred::Tag(_) => self.element(nid).is_some_and(|e| tag == "*" || e.tag.eq_ignore_ascii_case(tag)),
                SelectorPred::Class(_) => self.element(nid).is_some_and(|e| cls.iter().all(|w| e.classes.iter().any(|c| c == w))),
            };
            if ok { out.push(nid); if first_only { return out; } }
            if let Some(node) = self.node(nid) { stack.extend(node.children.iter().rev().copied()); }
        }
        out
    }

    pub fn query_selector(&self, selector: &str) -> Option<NodeId> { self.query_selector_in(self.root, selector) }
    pub fn query_selector_all(&self, selector: &str) -> Vec<NodeId> { self.query_selector_all_in(self.root, selector) }
    pub fn query_selector_in(&self, root: NodeId, selector: &str) -> Option<NodeId> { self.match_subtree(root, SelectorPred::Css(selector), true).into_iter().next() }
    pub fn query_selector_all_in(&self, root: NodeId, selector: &str) -> Vec<NodeId> { self.match_subtree(root, SelectorPred::Css(selector), false) }
    pub fn get_elements_by_tag_name(&self, tag: &str) -> Vec<NodeId> { self.get_elements_by_tag_name_in(self.root, tag) }
    pub fn get_elements_by_tag_name_in(&self, root: NodeId, tag: &str) -> Vec<NodeId> { self.match_subtree(root, SelectorPred::Tag(tag), false) }
    pub fn get_elements_by_class_name(&self, classes: &str) -> Vec<NodeId> { self.get_elements_by_class_name_in(self.root, classes) }
    pub fn get_elements_by_class_name_in(&self, root: NodeId, classes: &str) -> Vec<NodeId> { self.match_subtree(root, SelectorPred::Class(classes), false) }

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
        if ok && self.is_style_node_or_parent(id) {
            self.mark_dirty(DirtyMask::STYLE.union(DirtyMask::LAYOUT));
        }
        ok
    }

    pub fn set_text_content_fast(&mut self, id: NodeId, text: &str) -> bool {
        if id >= self.nodes.len() {
            return false;
        }
        let is_style = self.is_style_node_or_parent(id);
        match &self.nodes[id].kind {
            NodeKind::Text(old) => {
                if old == text {
                    return false;
                }
                if self.paint_only_eligible
                    && !is_style
                    && !old.contains('\n')
                    && !text.contains('\n')
                    && old.chars().count() == text.chars().count()
                {
                    let old_obs = (!self.mutation_observers.is_empty()).then(|| old.clone());
                    if let NodeKind::Text(slot) = &mut self.nodes[id].kind {
                        slot.clear();
                        slot.push_str(text);
                    }
                    if let Some(old_val) = old_obs {
                        let rec = MutationRecord {
                            op: MutationOpKind::SetText,
                            record_type: "characterData".to_string(),
                            target: id,
                            added_nodes: Vec::new(),
                            removed_nodes: Vec::new(),
                            attribute_name: None,
                            old_value: Some(old_val),
                        };
                        let nodes = &self.nodes;
                        self.mutation_observers.record_mutation(nodes, rec);
                    }
                    self.record_paint_dirty(id, DirtyMask::TEXT);
                    return true;
                }
            }
            NodeKind::Comment(old) => {
                if old == text {
                    return false;
                }
            }
            NodeKind::Element(_) => {
                let kids = &self.nodes[id].children;
                if kids.is_empty() && text.is_empty() {
                    return false;
                }
                if kids.len() == 1 {
                    let cid = kids[0];
                    if let Some(NodeKind::Text(old)) = self.nodes.get(cid).map(|n| &n.kind) {
                        if old == text {
                            return false;
                        }
                        if self.paint_only_eligible
                            && !is_style
                            && !old.contains('\n')
                            && !text.contains('\n')
                            && old.chars().count() == text.chars().count()
                        {
                            let old_obs =
                                (!self.mutation_observers.is_empty()).then(|| old.clone());
                            if let Some(NodeKind::Text(slot)) =
                                self.nodes.get_mut(cid).map(|n| &mut n.kind)
                            {
                                slot.clear();
                                slot.push_str(text);
                            }
                            if let Some(old_val) = old_obs {
                                self.record_elem_text_mutation(id, cid, old_val);
                            }
                            self.record_paint_dirty(id, DirtyMask::TEXT);
                            return true;
                        }
                    }
                }
            }
            NodeKind::Document => {}
        }
        self.set_text_content(id, text)
    }

    pub fn set_inline_color_fast(&mut self, id: NodeId, prop: &str, val: &str) -> bool {
        let canon = if prop.eq_ignore_ascii_case("color") {
            "color"
        } else if prop.eq_ignore_ascii_case("background-color")
            || prop.eq_ignore_ascii_case("backgroundcolor")
        {
            "background-color"
        } else {
            return false;
        };
        let has_obs = !self.mutation_observers.is_empty();
        let Some(el) = self.element_mut(id) else {
            return false;
        };
        let old_style = has_obs.then(|| el.inline_style.clone());
        if !update_inline_decl_in_place(&mut el.inline_style, canon, val) {
            return false;
        }
        if let Some(old_val) = old_style {
            let rec = MutationRecord {
                op: MutationOpKind::SetAttr,
                record_type: "attributes".to_string(),
                target: id,
                added_nodes: Vec::new(),
                removed_nodes: Vec::new(),
                attribute_name: Some("style".to_string()),
                old_value: Some(old_val),
            };
            let nodes = &self.nodes;
            self.mutation_observers.record_mutation(nodes, rec);
        }
        if self.paint_only_eligible {
            self.record_paint_dirty(id, DirtyMask::STYLE);
        } else {
            self.dirty_mask = self.dirty_mask.union(DirtyMask::STYLE);
            self.dom_epoch = self.dom_epoch.saturating_add(1);
            self.dirty_gen = self.dirty_gen.saturating_add(1);
            self.layout_dirty_gen = self.layout_dirty_gen.saturating_add(1);
        }
        true
    }

    fn record_paint_dirty(&mut self, id: NodeId, mask: DirtyMask) {
        self.dirty_mask = self.dirty_mask.union(mask);
        self.dom_epoch = self.dom_epoch.saturating_add(1);
        self.dirty_gen = self.dirty_gen.saturating_add(1);
        self.paint_dirty_gen = self.paint_dirty_gen.saturating_add(1);
        self.paint_dirty_nodes.push(id);
    }

    fn record_elem_text_mutation(&mut self, target: NodeId, text_id: NodeId, old_val: String) {
        let rec_text = MutationRecord {
            op: MutationOpKind::SetText,
            record_type: "characterData".to_string(),
            target,
            added_nodes: vec![text_id],
            removed_nodes: vec![text_id],
            attribute_name: None,
            old_value: Some(old_val),
        };
        let rec_child = MutationRecord {
            op: MutationOpKind::SetText,
            record_type: "childList".to_string(),
            target,
            added_nodes: vec![text_id],
            removed_nodes: vec![text_id],
            attribute_name: None,
            old_value: None,
        };
        let nodes = &self.nodes;
        self.mutation_observers.record_mutation(nodes, rec_text);
        self.mutation_observers.record_mutation(nodes, rec_child);
    }

    pub fn get_attr(&self, id: NodeId, name: &str) -> Option<&str> {
        let low = name.to_ascii_lowercase();
        let el = self.element(id)?;
        if low == "id" && !el.id.is_empty() {
            return Some(el.id.as_str());
        }
        if low == "value" {
            return Some(el.value.as_str());
        }
        if low == "style" && !el.inline_style.is_empty() {
            return Some(el.inline_style.as_str());
        }
        el.attrs
            .iter()
            .find(|a| a.name == low)
            .map(|a| a.value.as_str())
    }

    fn element_contains_token(&self, id: NodeId, raw: &str, is_class: bool) -> bool {
        let trimmed = raw.trim();
        let Some(el) = self.element(id) else {
            return false;
        };
        if is_class {
            !trimmed.is_empty() && el.classes.iter().any(|c| c == trimmed)
        } else {
            let low = trimmed.to_ascii_lowercase();
            el.attrs.iter().any(|a| a.name == low)
        }
    }

    pub fn has_attr(&self, id: NodeId, name: &str) -> bool {
        self.element_contains_token(id, name, false)
    }

    pub fn set_attr(&mut self, id: NodeId, name: &str, value: &str) -> bool {
        let changed = mutate_dom(
            self,
            DomOp::SetAttr {
                target: id,
                name: name.to_string(),
                value: Some(value.to_string()),
            },
        )
        .is_ok_and(|m| !m.is_empty());
        if changed && self.element(id).is_some_and(|e| e.tag == "style") {
            self.mark_dirty(DirtyMask::STYLE.union(DirtyMask::LAYOUT));
        }
        if name.trim().eq_ignore_ascii_case("src")
            || name.trim().eq_ignore_ascii_case("type")
            || name.trim().eq_ignore_ascii_case("language")
        {
            self.maybe_enqueue_script_chunk(id);
        }
        changed
    }

    pub fn remove_attr(&mut self, id: NodeId, name: &str) -> bool {
        let changed = mutate_dom(
            self,
            DomOp::SetAttr {
                target: id,
                name: name.to_string(),
                value: None,
            },
        )
        .is_ok_and(|m| !m.is_empty());
        if changed && self.element(id).is_some_and(|e| e.tag == "style") {
            self.mark_dirty(DirtyMask::STYLE.union(DirtyMask::LAYOUT));
        }
        changed
    }

    pub fn get_value(&self, id: NodeId) -> Option<&str> {
        self.element(id).map(|el| el.value.as_str())
    }

    pub fn set_value(&mut self, id: NodeId, value: &str) -> bool {
        self.set_attr(id, "value", value)
    }

    pub fn class_list_contains(&self, id: NodeId, token: &str) -> bool {
        self.element_contains_token(id, token, true)
    }

    pub fn class_list_add(&mut self, id: NodeId, token: &str) -> bool {
        let tok = token.trim();
        if tok.is_empty() || tok.bytes().any(|b| b.is_ascii_whitespace()) {
            return false;
        }
        let Some(mut list) = self.element(id).map(|el| el.classes.clone()) else {
            return false;
        };
        if !list.iter().any(|c| c == tok) {
            list.push(tok.to_string());
        }
        self.set_attr(id, "class", &list.join(" "))
    }

    pub fn class_list_remove(&mut self, id: NodeId, token: &str) -> bool {
        let tok = token.trim();
        if tok.is_empty() {
            return false;
        }
        let Some(mut list) = self.element(id).map(|el| el.classes.clone()) else {
            return false;
        };
        list.retain(|c| c != tok);
        self.set_attr(id, "class", &list.join(" "))
    }

    pub fn class_list_toggle(&mut self, id: NodeId, token: &str, force: Option<bool>) -> bool {
        let present = self.class_list_contains(id, token);
        let want = force.unwrap_or(!present);
        if want {
            let _ = self.class_list_add(id, token);
            self.class_list_contains(id, token)
        } else {
            let _ = self.class_list_remove(id, token);
            false
        }
    }

    pub fn dataset_get(&self, id: NodeId, camel_key: &str) -> Option<&str> {
        let attr_name = camel_to_data_attr(camel_key)?;
        self.get_attr(id, &attr_name)
    }

    pub fn dataset_set(&mut self, id: NodeId, camel_key: &str, value: &str) -> bool {
        let Some(attr_name) = camel_to_data_attr(camel_key) else {
            return false;
        };
        self.set_attr(id, &attr_name, value)
    }

    pub fn dataset_delete(&mut self, id: NodeId, camel_key: &str) -> bool {
        let Some(attr_name) = camel_to_data_attr(camel_key) else {
            return false;
        };
        self.remove_attr(id, &attr_name)
    }

    pub fn dataset_entries(&self, id: NodeId) -> Vec<(String, String)> {
        let Some(el) = self.element(id) else {
            return Vec::new();
        };
        el.attrs
            .iter()
            .filter_map(|a| Some((data_attr_to_camel(&a.name)?, a.value.clone())))
            .collect()
    }

    pub fn set_inner_html(&mut self, id: NodeId, html: &str) -> Result<DirtyMask, JsTrap> {
        if id >= self.nodes.len() {
            return Err(JsTrap::TypeError("innerHTML target out of bounds".to_string()));
        }
        let target_id = if self.element(id).is_some_and(|e| e.tag == "template") {
            self.ensure_template_content(id).unwrap_or(id)
        } else {
            id
        };
        let in_template = self.is_in_inert_template(target_id);
        let parsed = crate::html5_tree::parse_html5_fragment(html);
        self.stats.stripped_tags = self
            .stats
            .stripped_tags
            .saturating_add(parsed.stats.stripped_tags);
        self.stats.stripped_attrs = self
            .stats
            .stripped_attrs
            .saturating_add(parsed.stats.stripped_attrs);
        self.stats.stripped_urls = self
            .stats
            .stripped_urls
            .saturating_add(parsed.stats.stripped_urls);
        if let Some(sr_id) = shadow_root_ancestor(self, target_id) {
            for css in &parsed.styles {
                self.shadow_styles.push((sr_id, css.clone()));
            }
        } else if !in_template {
            self.styles.extend(parsed.styles.iter().cloned());
        }
        if (!parsed.styles.is_empty() || self.is_style_node_or_parent(target_id)) && !in_template {
            self.mark_dirty(DirtyMask::STYLE.union(DirtyMask::LAYOUT));
        }
        let existing: Vec<NodeId> = self
            .node(target_id)
            .map(|n| n.children.clone())
            .unwrap_or_default();
        let mut mask = DirtyMask::NONE;
        for cid in existing {
            mask = mask.union(mutate_dom(self, DomOp::Remove { parent: target_id, child: cid })?);
        }
        let frag = self.create_document_fragment();
        if in_template {
            for css in &parsed.styles {
                let st_el = self.create_element("style");
                if let Some(el) = self.element_mut(st_el) {
                    el.value = css.clone();
                }
                let _ = self.append_child(frag, st_el);
            }
        }
        let root_children = parsed
            .node(parsed.root)
            .map(|n| n.children.clone())
            .unwrap_or_default();
        for cid in root_children {
            let transplanted = self.transplant_from(&parsed, cid, 0)?;
            let _ = self.append_child(frag, transplanted);
        }
        mask = mask.union(mutate_dom(
            self,
            DomOp::Insert {
                parent: target_id,
                child: frag,
                before: None,
            },
        )?);
        Ok(mask)
    }

    fn transplant_from(
        &mut self,
        src: &Document,
        src_id: NodeId,
        depth: usize,
    ) -> Result<NodeId, JsTrap> {
        if depth >= MAX_DOM_DEPTH {
            return Err(JsTrap::TypeError("innerHTML nesting limit exceeded".to_string()));
        }
        if self.nodes.len() >= MAX_DOM_NODES {
            return Err(JsTrap::HeapLimitExceeded);
        }
        let Some(snode) = src.node(src_id) else {
            return Err(JsTrap::TypeError("invalid fragment node".to_string()));
        };
        let dst_id = self.nodes.len();
        self.nodes.push(DomNode {
            id: dst_id,
            parent: None,
            children: Vec::new(),
            kind: snode.kind.clone(),
            shadow_root: None,
            assigned_slot: None,
            node_role: DomNodeRole::Normal,
        });
        for &cid in &snode.children {
            let child_dst = self.transplant_from(src, cid, depth.saturating_add(1))?;
            if let Some(cn) = self.nodes.get_mut(child_dst) {
                cn.parent = Some(dst_id);
            }
            if let Some(dn) = self.nodes.get_mut(dst_id) {
                dn.children.push(child_dst);
            }
        }
        if let Some(src_frag) = src.template_content(src_id) {
            let dst_frag = self.transplant_from(src, src_frag, depth.saturating_add(1))?;
            self.template_contents.push((dst_id, dst_frag));
        }
        Ok(dst_id)
    }

    pub fn get_inner_html(&self, id: NodeId) -> String {
        let target_id = self.template_content(id).unwrap_or(id);
        let mut out = String::new();
        if let Some(node) = self.node(target_id) {
            for &cid in &node.children {
                self.serialize_node_html(cid, 0, &mut out);
            }
        }
        out
    }

    fn serialize_node_html(&self, id: NodeId, depth: usize, out: &mut String) {
        if depth >= MAX_DOM_DEPTH {
            return;
        }
        let Some(node) = self.node(id) else {
            return;
        };
        match &node.kind {
            NodeKind::Text(t) => out.push_str(t),
            NodeKind::Comment(c) => {
                out.push_str("<!--");
                out.push_str(c);
                out.push_str("-->");
            }
            NodeKind::Document => {
                for &cid in &node.children {
                    self.serialize_node_html(cid, depth.saturating_add(1), out);
                }
            }
            NodeKind::Element(el) => {
                out.push('<');
                out.push_str(&el.tag);
                for attr in &el.attrs {
                    out.push(' ');
                    out.push_str(&attr.name);
                    out.push_str("=\"");
                    out.push_str(&attr.value);
                    out.push('"');
                }
                out.push('>');
                if el.tag == "style" && node.children.is_empty() && !el.value.is_empty() {
                    out.push_str(&el.value);
                } else if el.tag == "template" {
                    if let Some(frag) = self.template_content(id) {
                        self.serialize_node_html(frag, depth.saturating_add(1), out);
                    }
                } else {
                    for &cid in &node.children {
                        self.serialize_node_html(cid, depth.saturating_add(1), out);
                    }
                }
                out.push_str("</");
                out.push_str(&el.tag);
                out.push('>');
            }
        }
    }

    pub fn define_custom_element(&mut self, def: CustomElementDef) -> Result<Vec<usize>, JsTrap> {
        let target_tag = def.name.clone();
        let resolved = self.custom_elements.define(def)?;
        let matching: Vec<NodeId> = self
            .nodes
            .iter()
            .filter_map(|n| match &n.kind {
                NodeKind::Element(el) if el.tag == target_tag => Some(n.id),
                _ => None,
            })
            .collect();
        for nid in matching {
            dom_shadow::upgrade_single_custom_element(self, nid);
        }
        Ok(resolved)
    }

    pub fn get_custom_element(&self, name: &str) -> Option<&CustomElementDef> {
        self.custom_elements.get(name)
    }

    pub fn when_custom_element_defined(
        &mut self,
        name: &str,
    ) -> Result<WhenDefinedStatus, JsTrap> {
        self.custom_elements.when_defined(name)
    }

    pub fn create_mutation_observer(&mut self) -> ObserverId {
        self.mutation_observers.create_observer()
    }

    pub fn observe_mutations(
        &mut self,
        obs: ObserverId,
        target: NodeId,
        init: MutationObserverInit,
    ) -> Result<(), JsTrap> {
        if target >= self.nodes.len() {
            return Err(JsTrap::TypeError(
                "MutationObserver target out of bounds".to_string(),
            ));
        }
        self.mutation_observers.observe(obs, target, init)
    }

    pub fn disconnect_mutation_observer(&mut self, obs: ObserverId) {
        self.mutation_observers.disconnect(obs);
    }

    pub fn take_mutation_records(&mut self, obs: ObserverId) -> Vec<MutationRecord> {
        self.mutation_observers.take_records(obs)
    }

    pub fn add_event_listener(
        &mut self,
        node_id: NodeId,
        event_type: &str,
        capture: bool,
        once: bool,
        handler_tag: &str,
    ) -> u64 {
        let id = self.next_listener_id;
        self.next_listener_id = self.next_listener_id.saturating_add(1);
        self.event_listeners.push(DomEventListener {
            id,
            node_id,
            event_type: event_type.trim().to_ascii_lowercase(),
            capture,
            once,
            handler_tag: handler_tag.to_string(),
        });
        id
    }

    pub fn remove_event_listener(&mut self, listener_id: u64) -> bool {
        let before = self.event_listeners.len();
        self.event_listeners.retain(|l| l.id != listener_id);
        self.event_listeners.len() != before
    }

    pub fn set_inline_event_handler(&mut self, node_id: NodeId, prop: &str, handler_tag: Option<&str>) -> bool {
        let Some(ev) = event_prop_to_type(prop) else { return false; };
        if node_id >= self.nodes.len() { return false; }
        self.event_listeners.retain(|l| !(l.node_id == node_id && l.event_type == ev && l.handler_tag.starts_with("prop:")));
        if let Some(tag) = handler_tag { let _ = self.add_event_listener(node_id, ev, false, false, &format!("prop:{tag}")); }
        true
    }

    pub fn dispatch_event_with<F>(&mut self, event: &mut DomEvent, mut invoke: F) -> EventDispatchResult
    where
        F: FnMut(&mut DomEvent, &str),
    {
        let path = composed_event_path(self, event.target, event.composed);
        let mut result = EventDispatchResult::default();
        let mut once_to_remove: Vec<u64> = Vec::new();
        let mut steps: Vec<(NodeId, NodeId, DomEventPhase)> = Vec::new();
        for &(nid, retarget) in path.iter().skip(1).rev() {
            steps.push((nid, retarget, DomEventPhase::Capturing));
        }
        if let Some(&(nid, retarget)) = path.first() {
            steps.push((nid, retarget, DomEventPhase::AtTarget));
        }
        if event.bubbles {
            for &(nid, retarget) in path.iter().skip(1) {
                steps.push((nid, retarget, DomEventPhase::Bubbling));
            }
        }
        for (nid, retarget, phase) in steps {
            if event.propagation_stopped {
                break;
            }
            event.current_target = nid;
            event.target = retarget;
            event.phase = phase;
            let matched: Vec<DomEventListener> = self
                .event_listeners
                .iter()
                .filter(|l| {
                    l.node_id == nid
                        && l.event_type == event.event_type
                        && match phase {
                            DomEventPhase::Capturing => l.capture,
                            DomEventPhase::AtTarget => true,
                            DomEventPhase::Bubbling => !l.capture,
                            DomEventPhase::None => false,
                        }
                })
                .cloned()
                .collect();
            for listener in matched {
                if event.immediate_propagation_stopped {
                    break;
                }
                if listener.once {
                    once_to_remove.push(listener.id);
                }
                invoke(event, &listener.handler_tag);
                result.fired = result.fired.saturating_add(1);
                result.trace.push(EventTraceEntry {
                    node_id: nid,
                    phase,
                    retargeted_target: retarget,
                    handler_tag: listener.handler_tag,
                });
            }
        }
        if !once_to_remove.is_empty() {
            self.event_listeners
                .retain(|l| !once_to_remove.contains(&l.id));
        }
        result.default_prevented = event.default_prevented;
        result.propagation_stopped = event.propagation_stopped;
        result
    }
}

pub(crate) fn find_inline_decl_span(style: &str, canon_prop: &str) -> Option<(usize, usize, usize, usize)> {
    let bytes = style.as_bytes();
    let len = bytes.len();
    let mut i: usize = 0;
    let mut seg_start: usize = 0;
    let mut paren: usize = 0;
    let mut quote: u8 = 0;
    let mut last_match: Option<(usize, usize, usize, usize)> = None;
    while i <= len {
        let at_end = i == len;
        let b = if at_end { b';' } else { bytes[i] };
        if !at_end {
            if quote != 0 {
                if b == quote && bytes.get(i.saturating_sub(1)) != Some(&b'\\') {
                    quote = 0;
                }
                i = i.saturating_add(1);
                continue;
            }
            if b == b'"' || b == b'\'' {
                quote = b;
                i = i.saturating_add(1);
                continue;
            }
            if b == b'(' {
                paren = paren.saturating_add(1);
                i = i.saturating_add(1);
                continue;
            }
            if b == b')' {
                paren = paren.saturating_sub(1);
                i = i.saturating_add(1);
                continue;
            }
        }
        if (at_end || (b == b';' && paren == 0)) && i >= seg_start {
            let seg_end_no_semi = i;
            let seg_end_with_semi = if at_end { len } else { i.saturating_add(1) };
            let mut ts = seg_start;
            while ts < seg_end_no_semi && bytes[ts].is_ascii_whitespace() {
                ts = ts.saturating_add(1);
            }
            let mut te = seg_end_no_semi;
            while te > ts && bytes[te.saturating_sub(1)].is_ascii_whitespace() {
                te = te.saturating_sub(1);
            }
            if ts < te {
                if let Some(colon_rel) = bytes.get(ts..te).and_then(|s| s.iter().position(|&c| c == b':')) {
                    let colon = ts.saturating_add(colon_rel);
                    let mut ks = ts;
                    while ks < colon && bytes[ks].is_ascii_whitespace() {
                        ks = ks.saturating_add(1);
                    }
                    let mut ke = colon;
                    while ke > ks && bytes[ke.saturating_sub(1)].is_ascii_whitespace() {
                        ke = ke.saturating_sub(1);
                    }
                    if let Some(k) = style.get(ks..ke) {
                        if k.eq_ignore_ascii_case(canon_prop) {
                            let mut vs = colon.saturating_add(1);
                            while vs < te && bytes[vs].is_ascii_whitespace() {
                                vs = vs.saturating_add(1);
                            }
                            last_match = Some((seg_start, seg_end_with_semi, vs, te));
                        }
                    }
                }
            }
            seg_start = seg_end_with_semi;
        }
        i = i.saturating_add(1);
    }
    last_match
}

fn update_inline_decl_in_place(style: &mut String, canon_prop: &str, val: &str) -> bool {
    let val_t = val.trim();
    if let Some((seg_start, seg_end_with_semi, vs, ve)) = find_inline_decl_span(style, canon_prop) {
        if let Some(existing) = style.get(vs..ve) {
            if !val_t.is_empty() && existing == val_t {
                return false;
            }
        }
        if val_t.is_empty() {
            style.replace_range(seg_start..seg_end_with_semi, "");
            let trimmed = style.trim();
            if trimmed.len() != style.len() {
                let owned = trimmed.to_string();
                *style = owned;
            }
            return true;
        }
        style.replace_range(vs..ve, val_t);
        return true;
    }
    if val_t.is_empty() {
        return false;
    }
    let trimmed_len = style.trim_end().len();
    if trimmed_len == 0 {
        style.clear();
    } else {
        style.truncate(trimmed_len);
        if !style.ends_with(';') {
            style.push(';');
        }
        style.push(' ');
    }
    style.push_str(canon_prop);
    style.push_str(": ");
    style.push_str(val_t);
    true
}
