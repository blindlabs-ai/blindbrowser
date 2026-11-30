//! HTML5 form model extraction and control value synchronization.

use crate::html_dom::{Document, NodeId, NodeKind};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormField {
    pub node_id: NodeId,
    pub tag: String,
    pub name: String,
    pub field_type: String,
    pub value: String,
    pub checked: bool,
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FormModel {
    pub form_id: NodeId,
    pub action: String,
    pub method: String,
    pub fields: Vec<FormField>,
}

pub(crate) fn sync_form_controls(doc: &mut Document) {
    let mut kids_buf: Vec<NodeId> = Vec::new();
    for id in 0..doc.nodes.len() {
        let is_textarea = doc.element(id).is_some_and(|e| e.tag == "textarea");
        if is_textarea && doc.get_value(id).unwrap_or("").is_empty() {
            let txt = doc.text_content(id);
            if !txt.is_empty() {
                let _ = doc.set_value(id, &txt);
            }
            continue;
        }
        let is_select = doc.element(id).is_some_and(|e| e.tag == "select");
        if is_select {
            kids_buf.clear();
            if let Some(n) = doc.node(id) {
                kids_buf.extend_from_slice(&n.children);
            }
            let (mut chosen, mut first_opt): (Option<NodeId>, Option<NodeId>) = (None, None);
            for &cid in &kids_buf {
                let Some(cel) = doc.element(cid).filter(|e| e.tag == "option") else {
                    continue;
                };
                if first_opt.is_none() {
                    first_opt = Some(cid);
                }
                if cel.attrs.iter().any(|a| a.name == "selected") {
                    chosen = Some(cid);
                    break;
                }
            }
            if let Some(opt_id) = chosen.or(first_opt) {
                let val = match doc.element(opt_id) {
                    Some(cel) if !cel.value.is_empty() => cel.value.clone(),
                    _ => doc.text_content(opt_id).trim().to_string(),
                };
                let _ = doc.set_value(id, &val);
            }
        }
    }
}

pub fn extract_forms(doc: &Document) -> Vec<FormModel> {
    let mut out = Vec::new();
    for node in &doc.nodes {
        let NodeKind::Element(el) = &node.kind else {
            continue;
        };
        if el.tag != "form" {
            continue;
        }
        let mut fields = Vec::new();
        collect_form_fields(doc, node.id, &mut fields);
        out.push(FormModel {
            form_id: node.id,
            action: doc.get_attr(node.id, "action").unwrap_or("").to_string(),
            method: doc.get_attr(node.id, "method").unwrap_or("get").to_ascii_lowercase(),
            fields,
        });
    }
    out
}

fn collect_form_fields(doc: &Document, root: NodeId, out: &mut Vec<FormField>) {
    let Some(root_node) = doc.node(root) else {
        return;
    };
    let mut stack: Vec<(&[NodeId], usize)> = Vec::new();
    stack.push((root_node.children.as_slice(), 0));
    while let Some((children, idx)) = stack.last_mut() {
        let Some(&cid) = children.get(*idx) else {
            stack.pop();
            continue;
        };
        *idx = idx.saturating_add(1);
        if let Some(el) = doc.element(cid) {
            if matches!(el.tag.as_str(), "input" | "textarea" | "select") {
                out.push(FormField {
                    node_id: cid,
                    tag: el.tag.clone(),
                    name: doc.get_attr(cid, "name").unwrap_or("").to_string(),
                    field_type: doc.get_attr(cid, "type").unwrap_or("text").to_ascii_lowercase(),
                    value: el.value.clone(),
                    checked: el.attrs.iter().any(|a| a.name == "checked"),
                    disabled: el.attrs.iter().any(|a| a.name == "disabled"),
                });
            }
            if stack.len() <= 48 {
                if let Some(cnode) = doc.node(cid) {
                    if !cnode.children.is_empty() {
                        stack.push((cnode.children.as_slice(), 0));
                    }
                }
            }
        }
    }
}

fn form_urlencode(raw: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(raw.len());
    for &b in raw.as_bytes() {
        if b == b' ' {
            out.push('+');
        } else if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'*') {
            out.push(b as char);
        } else {
            out.push('%');
            let hi = usize::from((b >> 4) & 0x0F);
            let lo = usize::from(b & 0x0F);
            out.push(char::from(HEX.get(hi).copied().unwrap_or(b'0')));
            out.push(char::from(HEX.get(lo).copied().unwrap_or(b'0')));
        }
    }
    out
}

pub fn find_enclosing_form(doc: &Document, nid: NodeId) -> Option<NodeId> {
    let mut cur = Some(nid);
    for _ in 0..48 {
        let id = cur?;
        if doc.element(id).is_some_and(|e| e.tag == "form") {
            return Some(id);
        }
        cur = doc.node(id).and_then(|n| n.parent);
    }
    None
}

pub fn form_submit_url(doc: &Document, trigger_nid: NodeId) -> Option<String> {
    let form_id = find_enclosing_form(doc, trigger_nid)?;
    let form = extract_forms(doc).into_iter().find(|f| f.form_id == form_id)?;
    let mut pairs: Vec<String> = Vec::new();
    for f in &form.fields {
        if f.disabled || f.name.is_empty() {
            continue;
        }
        if matches!(f.field_type.as_str(), "checkbox" | "radio") && !f.checked {
            continue;
        }
        if matches!(f.field_type.as_str(), "submit" | "button" | "reset") && f.node_id != trigger_nid {
            continue;
        }
        pairs.push(format!("{}={}", form_urlencode(&f.name), form_urlencode(&f.value)));
    }
    let query = pairs.join("&");
    if query.is_empty() {
        Some(form.action)
    } else if form.action.contains('?') {
        Some(format!("{}&{}", form.action, query))
    } else {
        Some(format!("{}?{}", form.action, query))
    }
}
