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
