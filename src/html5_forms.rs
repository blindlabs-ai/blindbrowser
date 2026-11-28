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
    for id in 0..doc.nodes.len() {
        let Some(tag) = doc.element(id).map(|e| e.tag.clone()) else {
            continue;
        };
        if tag == "textarea" && doc.get_value(id).unwrap_or("").is_empty() {
            let txt = doc.text_content(id);
            if !txt.is_empty() {
                let _ = doc.set_value(id, &txt);
            }
        } else if tag == "select" {
            let kids = doc.node(id).map(|n| n.children.clone()).unwrap_or_default();
            let (mut chosen, mut first_opt) = (None, None);
            for cid in kids {
                let Some(cel) = doc.element(cid).filter(|e| e.tag == "option") else {
                    continue;
                };
                let val = if !cel.value.is_empty() {
                    cel.value.clone()
                } else {
                    doc.text_content(cid).trim().to_string()
                };
                if first_opt.is_none() {
                    first_opt = Some(val.clone());
                }
                if cel.attrs.iter().any(|a| a.name == "selected") {
                    chosen = Some(val);
                    break;
                }
            }
            if let Some(v) = chosen.or(first_opt) {
                let _ = doc.set_value(id, &v);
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
        collect_form_fields(doc, node.id, &mut fields, 0);
        out.push(FormModel {
            form_id: node.id,
            action: doc.get_attr(node.id, "action").unwrap_or("").to_string(),
            method: doc.get_attr(node.id, "method").unwrap_or("get").to_ascii_lowercase(),
            fields,
        });
    }
    out
}

fn collect_form_fields(doc: &Document, id: NodeId, out: &mut Vec<FormField>, depth: usize) {
    if depth > 48 {
        return;
    }
    let Some(node) = doc.node(id) else {
        return;
    };
    for &cid in &node.children {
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
            collect_form_fields(doc, cid, out, depth.saturating_add(1));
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
