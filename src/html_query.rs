//! Selector matching and inline style mutation helpers for HTML DOM.

use crate::html_dom::{Document, NodeId, NodeKind};
use crate::html_sanitize::sanitize_inline_style;

impl Document {
    pub fn text_content(&self, id: NodeId) -> String {
        let mut out = String::new();
        self.collect_text(id, &mut out, 0);
        out
    }

    fn collect_text(&self, id: NodeId, out: &mut String, depth: usize) {
        if depth > 64 {
            return;
        }
        let Some(node) = self.nodes.get(id) else {
            return;
        };
        match &node.kind {
            NodeKind::Text(t) => out.push_str(t),
            NodeKind::Document | NodeKind::Element(_) => {
                for &child in &node.children {
                    self.collect_text(child, out, depth.saturating_add(1));
                }
            }
        }
    }

    pub fn set_inline_style(&mut self, id: NodeId, key: &str, value: &str) -> bool {
        let Some(el) = self.element_mut(id) else {
            return false;
        };
        let Some(updated) = merge_inline_style(&el.inline_style, key, value) else {
            return false;
        };
        el.inline_style = updated;
        true
    }
}

pub(crate) fn matches_simple_selector(doc: &Document, id: NodeId, sel: &str) -> bool {
    let Some(el) = doc.element(id) else {
        return false;
    };
    if let Some(want_id) = sel.strip_prefix('#') {
        return el.id == want_id;
    }
    if let Some(want_cls) = sel.strip_prefix('.') {
        return el.classes.iter().any(|c| c == want_cls);
    }
    if let Some((tag, want_id)) = sel.split_once('#') {
        return el.tag == tag.to_ascii_lowercase() && el.id == want_id;
    }
    if let Some((tag, want_cls)) = sel.split_once('.') {
        return el.tag == tag.to_ascii_lowercase() && el.classes.iter().any(|c| c == want_cls);
    }
    el.tag == sel.to_ascii_lowercase()
}

pub(crate) fn matches_ancestors(doc: &Document, id: NodeId, parts: &[&str]) -> bool {
    if parts.len() <= 1 {
        return true;
    }
    let mut cur = doc.node(id).and_then(|n| n.parent);
    let mut idx = parts.len().saturating_sub(2);
    loop {
        let Some(target) = parts.get(idx).copied() else {
            return true;
        };
        let mut found = None;
        while let Some(pid) = cur {
            if matches_simple_selector(doc, pid, target) {
                found = Some(pid);
                break;
            }
            cur = doc.node(pid).and_then(|n| n.parent);
        }
        let Some(matched) = found else {
            return false;
        };
        if idx == 0 {
            return true;
        }
        idx = idx.saturating_sub(1);
        cur = doc.node(matched).and_then(|n| n.parent);
    }
}

pub(crate) fn merge_inline_style(existing: &str, key: &str, value: &str) -> Option<String> {
    let clean_k = key.trim().to_ascii_lowercase();
    let clean_v = sanitize_inline_style(value);
    if clean_k.is_empty() || clean_v.is_empty() {
        return None;
    }
    let mut pairs: Vec<(String, String)> = existing
        .split(';')
        .filter_map(|decl| {
            let (k, v) = decl.split_once(':')?;
            let kt = k.trim().to_ascii_lowercase();
            let vt = v.trim().to_string();
            (!kt.is_empty() && !vt.is_empty()).then_some((kt, vt))
        })
        .collect();
    if let Some(entry) = pairs.iter_mut().find(|(k, _)| *k == clean_k) {
        entry.1 = clean_v;
    } else {
        pairs.push((clean_k, clean_v));
    }
    Some(
        pairs
            .into_iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<String>>()
            .join("; "),
    )
}
