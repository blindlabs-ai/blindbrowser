//! Mutation, attribute, serialization, event, and custom-element methods for `Document`.

use super::{
    camel_to_data_attr, composed_event_path, data_attr_to_camel, event_prop_to_type, mutate_dom,
    shadow_root_ancestor, CustomElementDef, DirtyMask, Document, DomEvent, DomEventListener,
    DomEventPhase, DomNode, DomNodeRole, DomOp, EventDispatchResult, EventTraceEntry,
    MutationObserverInit, MutationOpKind, MutationRecord, NodeId, NodeKind, ObserverId,
    WhenDefinedStatus, MAX_DOM_DEPTH, MAX_DOM_NODES,
};
use crate::zero_js_ast::JsTrap;

impl Document {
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
                    self.maybe_enqueue_script_for_text_target(id);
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
                            self.maybe_enqueue_script_for_text_target(id);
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
            .find(|a| a.name.eq_ignore_ascii_case(&low))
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
            el.attrs.iter().any(|a| a.name.eq_ignore_ascii_case(&low))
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
        // WHATWG HTML5 Sec 4.12.1.1: only mutating "src" prepares an already-connected <script>.
        if name.trim().eq_ignore_ascii_case("src") {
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
        let parsed = crate::html5_tree::parse_html5_fragment_inert_scripts(html);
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
        let style_hit = !parsed.styles.is_empty() || self.is_style_node_or_parent(target_id);
        if style_hit && !in_template {
            self.mark_dirty(DirtyMask::STYLE.union(DirtyMask::LAYOUT));
        }
        let existing: Vec<NodeId> = self
            .node(target_id)
            .map(|n| n.children.clone())
            .unwrap_or_default();
        let mut mask = DirtyMask::NONE;
        for cid in existing {
            mask = mask.union(mutate_dom(
                self,
                DomOp::Remove {
                    parent: target_id,
                    child: cid,
                },
            )?);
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
        let node_role = match snode.node_role {
            DomNodeRole::DocumentFragment => DomNodeRole::DocumentFragment,
            DomNodeRole::SubDocument { is_xml } => DomNodeRole::SubDocument { is_xml },
            DomNodeRole::Normal | DomNodeRole::ShadowRoot { .. } => DomNodeRole::Normal,
        };
        let is_tpl = matches!(&snode.kind, NodeKind::Element(e) if e.tag == "template");
        let dst_id = self.nodes.len();
        self.nodes.push(DomNode {
            id: dst_id,
            parent: None,
            children: Vec::new(),
            kind: snode.kind.clone(),
            shadow_root: None,
            assigned_slot: None,
            node_role,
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
        } else if is_tpl {
            let _ = self.ensure_template_content(dst_id);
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
            super::dom_shadow::upgrade_single_custom_element(self, nid);
        }
        self.mark_dirty(DirtyMask::STYLE.union(DirtyMask::LAYOUT));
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

    pub fn set_inline_event_handler(
        &mut self,
        node_id: NodeId,
        prop: &str,
        handler_tag: Option<&str>,
    ) -> bool {
        let Some(ev) = event_prop_to_type(prop) else {
            return false;
        };
        if node_id >= self.nodes.len() {
            return false;
        }
        self.event_listeners.retain(|l| {
            !(l.node_id == node_id
                && l.event_type == ev
                && l.handler_tag.starts_with("prop:"))
        });
        if let Some(tag) = handler_tag {
            let _ = self.add_event_listener(node_id, ev, false, false, &format!("prop:{tag}"));
        }
        true
    }

    pub fn dispatch_event_with<F>(
        &mut self,
        event: &mut DomEvent,
        mut invoke: F,
    ) -> EventDispatchResult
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

pub(crate) fn find_inline_decl_span(
    style: &str,
    canon_prop: &str,
) -> Option<(usize, usize, usize, usize)> {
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
                if let Some(colon_rel) = bytes
                    .get(ts..te)
                    .and_then(|s| s.iter().position(|&c| c == b':'))
                {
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
    if let Some((seg_start, seg_end_with_semi, vs, ve)) = find_inline_decl_span(style, canon_prop)
    {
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
