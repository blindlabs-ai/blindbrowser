//! 4-op `MutationObserver` turnstile, Custom Elements v1 upgrade, and dataset naming.

use super::{
    assign_slots, is_connected_to_document, shadow_host_of_node, CustomElementEvent,
    CustomElementEventKind, DirtyMask, DomNodeRole, DomOp, MutationOpKind, MutationRecord,
    MAX_DOM_NODES,
};
use crate::html_dom::{Document, NodeId, NodeKind};
use crate::html_sanitize::{
    is_blocked_attr, is_dangerous_url, is_url_attr, sanitize_inline_style,
};
use crate::zero_js_ast::JsTrap;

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
            DomNodeRole::SubDocument { .. } => None,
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
        upgrade_subtree_custom_elements_impl(doc, cid, true);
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
            if let Some(existing) = el
                .attrs
                .iter_mut()
                .find(|a| a.name.eq_ignore_ascii_case(&low))
            {
                existing.value = v.to_string();
            } else {
                el.attrs.push(crate::html_dom::Attr {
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
            el.attrs.retain(|a| !a.name.eq_ignore_ascii_case(&low));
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
    upgrade_subtree_custom_elements_impl(doc, root, false);
}

fn upgrade_subtree_custom_elements_impl(
    doc: &mut Document,
    root: NodeId,
    emit_connected_if_upgraded: bool,
) {
    let mut stack = vec![root];
    let mut visited: usize = 0;
    while let Some(nid) = stack.pop() {
        if visited >= MAX_DOM_NODES {
            break;
        }
        visited = visited.saturating_add(1);
        upgrade_single_custom_element_impl(doc, nid, emit_connected_if_upgraded);
        if let Some(node) = doc.node(nid) {
            for &cid in node.children.iter().rev() {
                stack.push(cid);
            }
        }
    }
}

pub(crate) fn upgrade_single_custom_element(doc: &mut Document, nid: NodeId) {
    upgrade_single_custom_element_impl(doc, nid, false);
}

fn upgrade_single_custom_element_impl(
    doc: &mut Document,
    nid: NodeId,
    emit_connected_if_upgraded: bool,
) {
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
        if newly_upgraded || (emit_connected_if_upgraded && !already_connected) {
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
