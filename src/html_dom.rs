//! Zero-panic arena DOM data model and query/mutation operations.

pub use crate::html_parse::parse_html_sanitized;
use crate::html_query::{matches_ancestors, matches_simple_selector};
use crate::html_sanitize::{
    is_blocked_attr, is_dangerous_url, is_url_attr, sanitize_inline_style,
};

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
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DomNode {
    pub id: NodeId,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub kind: NodeKind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SanitizeStats {
    pub stripped_tags: usize,
    pub stripped_attrs: usize,
    pub stripped_urls: usize,
    pub script_blocks: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScriptTag {
    Inline(String),
    External(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Document {
    pub nodes: Vec<DomNode>,
    pub root: NodeId,
    pub scripts: Vec<String>,
    pub script_tags: Vec<ScriptTag>,
    pub styles: Vec<String>,
    pub stats: SanitizeStats,
}

impl Document {
    pub fn empty() -> Self {
        Self {
            nodes: vec![DomNode {
                id: 0,
                parent: None,
                children: Vec::new(),
                kind: NodeKind::Document,
            }],
            root: 0,
            scripts: Vec::new(),
            script_tags: Vec::new(),
            styles: Vec::new(),
            stats: SanitizeStats::default(),
        }
    }

    pub fn node(&self, id: NodeId) -> Option<&DomNode> {
        self.nodes.get(id)
    }

    pub fn element(&self, id: NodeId) -> Option<&ElementData> {
        match &self.nodes.get(id)?.kind {
            NodeKind::Element(el) => Some(el),
            NodeKind::Document | NodeKind::Text(_) => None,
        }
    }

    pub fn element_mut(&mut self, id: NodeId) -> Option<&mut ElementData> {
        match &mut self.nodes.get_mut(id)?.kind {
            NodeKind::Element(el) => Some(el),
            NodeKind::Document | NodeKind::Text(_) => None,
        }
    }

    pub fn create_element(&mut self, tag: &str) -> NodeId {
        let id = self.nodes.len();
        self.nodes.push(DomNode {
            id,
            parent: None,
            children: Vec::new(),
            kind: NodeKind::Element(ElementData {
                tag: tag.to_ascii_lowercase(),
                id: String::new(),
                classes: Vec::new(),
                attrs: Vec::new(),
                value: String::new(),
                inline_style: String::new(),
            }),
        });
        id
    }

    pub fn create_text(&mut self, text: &str) -> NodeId {
        let id = self.nodes.len();
        self.nodes.push(DomNode {
            id,
            parent: None,
            children: Vec::new(),
            kind: NodeKind::Text(text.to_string()),
        });
        id
    }

    pub fn append_child(&mut self, parent: NodeId, child: NodeId) -> bool {
        if parent == child || parent >= self.nodes.len() || child >= self.nodes.len() {
            return false;
        }
        if let Some(prev_parent) = self.nodes.get(child).and_then(|n| n.parent) {
            if let Some(prev) = self.nodes.get_mut(prev_parent) {
                prev.children.retain(|&c| c != child);
            }
        }
        if let Some(node) = self.nodes.get_mut(child) {
            node.parent = Some(parent);
        }
        if let Some(pnode) = self.nodes.get_mut(parent) {
            pnode.children.push(child);
            return true;
        }
        false
    }

    pub fn get_element_by_id(&self, target_id: &str) -> Option<NodeId> {
        if target_id.is_empty() {
            return None;
        }
        self.nodes.iter().find_map(|n| match &n.kind {
            NodeKind::Element(el) if el.id == target_id => Some(n.id),
            _ => None,
        })
    }

    pub fn query_selector(&self, selector: &str) -> Option<NodeId> {
        let parts: Vec<&str> = selector.split_whitespace().collect();
        let last = *parts.last()?;
        for node in &self.nodes {
            if matches_simple_selector(self, node.id, last) && matches_ancestors(self, node.id, &parts) {
                return Some(node.id);
            }
        }
        None
    }

    pub fn query_selector_all(&self, selector: &str) -> Vec<NodeId> {
        let mut out = Vec::new();
        for sub in selector.split(',') {
            let parts: Vec<&str> = sub.split_whitespace().collect();
            let Some(&last) = parts.last() else {
                continue;
            };
            for node in &self.nodes {
                if matches_simple_selector(self, node.id, last)
                    && matches_ancestors(self, node.id, &parts)
                    && !out.contains(&node.id)
                {
                    out.push(node.id);
                }
            }
        }
        out
    }

    pub fn set_text_content(&mut self, id: NodeId, text: &str) -> bool {
        if id >= self.nodes.len() {
            return false;
        }
        let text_id = self.create_text(text);
        if let Some(node) = self.nodes.get_mut(id) {
            node.children.clear();
        }
        self.append_child(id, text_id)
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
        el.attrs.iter().find(|a| a.name == low).map(|a| a.value.as_str())
    }

    pub fn set_attr(&mut self, id: NodeId, name: &str, value: &str) -> bool {
        let low = name.trim().to_ascii_lowercase();
        if low.is_empty() || is_blocked_attr(&low) {
            self.stats.stripped_attrs = self.stats.stripped_attrs.saturating_add(1);
            return false;
        }
        if is_url_attr(&low) && is_dangerous_url(value) {
            self.stats.stripped_urls = self.stats.stripped_urls.saturating_add(1);
            return false;
        }
        let Some(el) = self.element_mut(id) else {
            return false;
        };
        match low.as_str() {
            "id" => el.id = value.trim().to_string(),
            "class" => el.classes = value.split_whitespace().map(str::to_string).collect(),
            "value" => el.value = value.to_string(),
            "style" => el.inline_style = sanitize_inline_style(value),
            _ => {}
        }
        if let Some(existing) = el.attrs.iter_mut().find(|a| a.name == low) {
            existing.value = value.to_string();
        } else {
            el.attrs.push(Attr { name: low, value: value.to_string() });
        }
        true
    }

    pub fn get_value(&self, id: NodeId) -> Option<&str> {
        self.element(id).map(|el| el.value.as_str())
    }

    pub fn set_value(&mut self, id: NodeId, value: &str) -> bool {
        self.set_attr(id, "value", value)
    }
}
