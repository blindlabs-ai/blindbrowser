//! Shadow DOM composed tree traversal and scoped stylesheet cascade walk.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use super::types::{CachedScopeRules, StyleWalk};
use crate::css_cascade::{
    compute_style_v2_full_indexed, is_closed_details_child, parse_stylesheet_v2, BoxSizingV2,
    CssRuleV2, DisplayV2, MediaEnv, PositionV2, RuleIndex, StyleV2,
};
use crate::css_grid_table::css_stack::{
    collect_doc_style_nodes_for_env, collect_host_rules, collect_scoped_css_for_env,
    collect_scoped_rules, collect_scoped_style_owners, collect_slotted_rules, is_shadow_boundary,
};
use crate::html_dom::{composed_children, Document, NodeId};

impl StyleWalk<'_> {
    fn get_or_compile_shadow_scope(&mut self, scope_id: NodeId) -> Option<Arc<CachedScopeRules>> {
        if !self.scoped_owners.contains(&scope_id) {
            return None;
        }
        let css = collect_scoped_css_for_env(self.doc, scope_id, &self.env);
        if css.trim().is_empty() {
            return None;
        }
        if let Some(cached) = self.scope_cache.get(&css) {
            return Some(Arc::clone(cached));
        }
        let sr_rules = parse_stylesheet_v2(&css, &self.env);
        if sr_rules.is_empty() {
            return None;
        }
        let host_rules = collect_host_rules(&sr_rules);
        let slotted_rules = collect_slotted_rules(&sr_rules);
        let sr_index = if sr_rules.len() >= 8 {
            Some(RuleIndex::build(&sr_rules))
        } else {
            None
        };
        let entry = Arc::new(CachedScopeRules {
            sr_rules,
            host_rules,
            slotted_rules,
            sr_index,
        });
        self.scope_cache.insert(css, Arc::clone(&entry));
        Some(entry)
    }
}

fn inherit_non_element(parent_st: &StyleV2) -> StyleV2 {
    StyleV2 {
        color: parent_st.color,
        font_size: parent_st.font_size,
        line_height: parent_st.line_height,
        line_height_mult: parent_st.line_height_mult,
        font_bold: parent_st.font_bold,
        font_mono: parent_st.font_mono,
        text_align: parent_st.text_align,
        preserve_newlines: parent_st.preserve_newlines,
        nowrap: parent_st.nowrap,
        overflow_hidden: parent_st.overflow_hidden,
        text_ellipsis: parent_st.text_ellipsis,
        visibility_hidden: parent_st.visibility_hidden,
        custom_vars: Arc::clone(&parent_st.custom_vars),
        ..StyleV2::default()
    }
}

fn next_inner_size(st: &StyleV2, sz: (u32, Option<u32>)) -> (u32, Option<u32>) {
    if st.display == DisplayV2::Contents {
        return sz;
    }
    let is_cb = st.box_sizing == BoxSizingV2::ContentBox;
    let hp = st.padding[1]
        .saturating_add(st.padding[3])
        .saturating_add(st.border_widths[1])
        .saturating_add(st.border_widths[3]);
    let vp = st.padding[0]
        .saturating_add(st.padding[2])
        .saturating_add(st.border_widths[0])
        .saturating_add(st.border_widths[2]);
    let avail_after_m = crate::css_layout::sub_signed_margins(sz.0, st.margin[1], st.margin[3]);
    let mut eff_w = if is_cb {
        st.width.unwrap_or_else(|| avail_after_m.saturating_sub(hp))
    } else {
        st.width.unwrap_or(avail_after_m).saturating_sub(hp)
    };
    if let Some(mx) = st.max_width {
        let mx_in = if is_cb { mx } else { mx.saturating_sub(hp) };
        eff_w = eff_w.min(mx_in);
    }
    let eff_h = st.height.map(|h| if is_cb { h } else { h.saturating_sub(vp) });
    (eff_w, eff_h)
}

fn next_cb_size(
    is_elem: bool,
    st: &StyleV2,
    sz: (u32, Option<u32>),
    pos_cb_h: Option<u32>,
) -> ((u32, Option<u32>), Option<u32>) {
    if !is_elem {
        return (sz, pos_cb_h);
    }
    let ns = next_inner_size(st, sz);
    let ncb = if st.display != DisplayV2::Contents
        && (st.position != PositionV2::Static || st.has_transform)
    {
        ns.1
    } else {
        pos_cb_h
    };
    (ns, ncb)
}

fn push_composed_or_contents(
    doc: &Document,
    styles: &[StyleV2],
    cid: NodeId,
    depth: usize,
    out: &mut Vec<NodeId>,
) {
    let is_contents = doc.element(cid).is_some()
        && styles.get(cid).is_some_and(|s| s.display == DisplayV2::Contents);
    if is_contents {
        push_composed_children(doc, styles, cid, depth.saturating_add(1), out);
    } else {
        out.push(cid);
    }
}

fn push_declarative_shadow_slot(
    doc: &Document,
    styles: &[StyleV2],
    host_id: NodeId,
    slot_id: NodeId,
    depth: usize,
    out: &mut Vec<NodeId>,
) {
    let slot_name = doc.get_attr(slot_id, "name").unwrap_or("");
    let mut matched = false;
    if let Some(host) = doc.node(host_id) {
        for &lcid in &host.children {
            if is_shadow_boundary(doc, lcid) {
                continue;
            }
            let target = doc
                .element(lcid)
                .and_then(|_| doc.get_attr(lcid, "slot"))
                .unwrap_or("");
            if target == slot_name {
                matched = true;
                push_composed_or_contents(doc, styles, lcid, depth, out);
            }
        }
    }
    if !matched {
        if let Some(snode) = doc.node(slot_id) {
            for &fcid in &snode.children {
                push_composed_or_contents(doc, styles, fcid, depth, out);
            }
        }
    }
}

fn walk_declarative_shadow(
    doc: &Document,
    styles: &[StyleV2],
    host_id: NodeId,
    container_id: NodeId,
    depth: usize,
    out: &mut Vec<NodeId>,
) {
    if depth > 32 {
        return;
    }
    let Some(cnode) = doc.node(container_id) else { return };
    for &cid in &cnode.children {
        if doc.element(cid).is_some_and(|e| e.tag == "slot") {
            if styles.get(cid).is_some_and(|s| s.display == DisplayV2::None) {
                continue;
            }
            push_declarative_shadow_slot(doc, styles, host_id, cid, depth, out);
        } else {
            push_composed_or_contents(doc, styles, cid, depth, out);
        }
    }
}

fn push_composed_children(
    doc: &Document,
    styles: &[StyleV2],
    id: NodeId,
    depth: usize,
    out: &mut Vec<NodeId>,
) {
    if depth > 32 {
        return;
    }
    if let Some(node) = doc.node(id) {
        if node.shadow_root.is_none() {
            let decl_sr = node.children.iter().copied().find(|&c| is_shadow_boundary(doc, c));
            if let Some(sr_id) = decl_sr {
                walk_declarative_shadow(doc, styles, id, sr_id, depth, out);
                return;
            }
        }
    }
    for cid in composed_children(doc, id) {
        if doc
            .node(cid)
            .and_then(|n| n.assigned_slot)
            .is_some_and(|sid| styles.get(sid).is_some_and(|s| s.display == DisplayV2::None))
        {
            continue;
        }
        push_composed_or_contents(doc, styles, cid, depth, out);
    }
}

pub fn collect_composed_children(
    doc: &Document,
    styles: &[StyleV2],
    id: NodeId,
) -> Vec<NodeId> {
    let mut out = Vec::new();
    push_composed_children(doc, styles, id, 0, &mut out);
    // CSS Grid Level 1 Sec. 4 & Flexbox Level 1 Sec. 4: ignore whitespace-only Text items.
    if styles
        .get(id)
        .is_some_and(|s| matches!(s.display, DisplayV2::Grid | DisplayV2::Flex))
    {
        out.retain(|&cid| !super::table::is_whitespace_text(doc, styles, cid));
    }
    out
}

pub(crate) fn parse_doc_rules_and_index(
    doc: &Document,
    stylesheet: &str,
    env: &MediaEnv,
) -> (Vec<CssRuleV2>, RuleIndex) {
    let mut all = String::new();
    for s in &doc.styles { all.push_str(s); all.push('\n'); }
    let extra = collect_doc_style_nodes_for_env(doc, env);
    if !extra.is_empty() { all.push_str(&extra); all.push('\n'); }
    all.push_str(stylesheet);
    for s in doc.doc_adopted_stylesheets() {
        if !all.is_empty() && !all.ends_with('\n') {
            all.push('\n');
        }
        all.push_str(s);
    }
    let rules = parse_stylesheet_v2(&all, env);
    let index = RuleIndex::build(&rules);
    (rules, index)
}

pub fn compute_box_styles(doc: &Document, stylesheet: &str, env: &MediaEnv) -> Vec<StyleV2> {
    let (rules, index) = parse_doc_rules_and_index(doc, stylesheet, env);
    compute_box_styles_with_rules(doc, &rules, Some(&index), env)
}

pub fn compute_box_styles_with_rules(
    doc: &Document,
    rules: &[CssRuleV2],
    index: Option<&RuleIndex>,
    env: &MediaEnv,
) -> Vec<StyleV2> {
    let mut styles = vec![StyleV2::default(); doc.nodes.len()];
    let root_parent = StyleV2::default();
    let scoped_owners = collect_scoped_style_owners(doc);
    let mut walk = StyleWalk {
        doc,
        env: env.clone(),
        out: &mut styles,
        slot_parents: BTreeMap::new(),
        cand_scratch: Vec::new(),
        scoped_owners,
        scope_cache: HashMap::new(),
    };
    fill_styles(
        &mut walk,
        doc.root,
        &root_parent,
        rules,
        index,
        None,
        None,
        ((env.viewport_w, Some(env.viewport_h)), Some(env.viewport_h), 0),
    );
    styles
}

fn fill_styles(
    w: &mut StyleWalk<'_>,
    id: NodeId,
    parent_st: &StyleV2,
    rules: &[CssRuleV2],
    index: Option<&RuleIndex>,
    scope_root: Option<NodeId>,
    slotted: Option<(&[CssRuleV2], NodeId)>,
    sz_cb_d: ((u32, Option<u32>), Option<u32>, usize),
) {
    let (sz, pos_cb_h, d) = sz_cb_d;
    if d > 48 { return; }
    let nd = d.saturating_add(1);
    let is_elem = w.doc.element(id).is_some();
    let compute_non_elem = |st_parent: &StyleV2| -> StyleV2 {
        let mut s = inherit_non_element(st_parent);
        if is_closed_details_child(w.doc, id, "") {
            s.display = DisplayV2::None;
        }
        s
    };
    if is_shadow_boundary(w.doc, id) {
        let cached = w.get_or_compile_shadow_scope(id);
        let (sr_rules, sr_index): (&[CssRuleV2], Option<&RuleIndex>) = match &cached {
            Some(c) => (&c.sr_rules, c.sr_index.as_ref()),
            None => (&[], None),
        };
        let st = if is_elem {
            compute_style_v2_full_indexed(
                w.doc, id, parent_st, sr_rules, &[], slotted, sz, pos_cb_h, &w.env, Some(id),
                sr_index, &mut w.cand_scratch,
            )
        } else {
            compute_non_elem(parent_st)
        };
        let (next_sz, next_pos_cb_h) = next_cb_size(is_elem, &st, sz, pos_cb_h);
        if let Some(slot) = w.out.get_mut(id) { *slot = st.clone(); }
        if let Some(node) = w.doc.node(id) {
            for &cid in &node.children {
                fill_styles(w, cid, &st, sr_rules, sr_index, Some(id), None, (next_sz, next_pos_cb_h, nd));
            }
        }
        return;
    }
    if let Some(sr_id) = w.doc.node(id).and_then(|node| {
        node.shadow_root
            .or_else(|| node.children.iter().copied().find(|&c| is_shadow_boundary(w.doc, c)))
    }) {
        let cached = w.get_or_compile_shadow_scope(sr_id);
        let (sr_rules, host_rules, slotted_rules, sr_index): (
            &[CssRuleV2],
            &[CssRuleV2],
            &[CssRuleV2],
            Option<&RuleIndex>,
        ) = match &cached {
            Some(c) => (&c.sr_rules, &c.host_rules, &c.slotted_rules, c.sr_index.as_ref()),
            None => (&[], &[], &[], None),
        };
        let st = if is_elem {
            compute_style_v2_full_indexed(
                w.doc, id, parent_st, rules, host_rules, slotted, sz, pos_cb_h, &w.env,
                scope_root, index, &mut w.cand_scratch,
            )
        } else {
            compute_non_elem(parent_st)
        };
        let (next_sz, next_pos_cb_h) = next_cb_size(is_elem, &st, sz, pos_cb_h);
        if let Some(slot) = w.out.get_mut(id) { *slot = st.clone(); }
        let is_html = w.doc.element(id).is_some_and(|e| e.tag == "html");
        let prev_root_px = w.env.root_font_px;
        if is_html {
            w.env.root_font_px = st.font_size.max(1);
        }
        let sr_st = inherit_non_element(&st);
        if let Some(slot) = w.out.get_mut(sr_id) { *slot = sr_st.clone(); }
        if let Some(sr_node) = w.doc.node(sr_id) {
            for &cid in &sr_node.children {
                fill_styles(w, cid, &sr_st, sr_rules, sr_index, Some(sr_id), None, (next_sz, next_pos_cb_h, nd));
            }
        }
        if let Some(node) = w.doc.node(id) {
            for &cid in &node.children {
                if cid == sr_id { continue; }
                let (c_parent_st, c_sz, c_pcb_h, c_slotted) = match w.doc.node(cid).and_then(|n| n.assigned_slot) {
                    Some(slot_id) => {
                        let (s_st, s_sz, s_pcb) = w
                            .slot_parents
                            .get(&slot_id)
                            .map(|(a, b, c)| (a.clone(), *b, *c))
                            .unwrap_or_else(|| (st.clone(), next_sz, next_pos_cb_h));
                        let sl = if slotted_rules.is_empty() {
                            None
                        } else {
                            Some((slotted_rules, sr_id))
                        };
                        (Some(s_st), s_sz, s_pcb, sl)
                    }
                    None => (None, next_sz, next_pos_cb_h, None),
                };
                let p_ref = c_parent_st.as_ref().unwrap_or(&st);
                fill_styles(w, cid, p_ref, rules, index, scope_root, c_slotted, (c_sz, c_pcb_h, nd));
            }
        }
        if is_html {
            w.env.root_font_px = prev_root_px;
        }
        return;
    }
    let scoped = if w.scoped_owners.contains(&id) {
        collect_scoped_rules(w.doc, id, &w.env)
    } else {
        Vec::new()
    };
    let merged: Vec<CssRuleV2>;
    let (active_rules, active_index): (&[CssRuleV2], Option<&RuleIndex>) = if scoped.is_empty() {
        (rules, index)
    } else {
        let mut combined = rules.to_vec();
        combined.extend(scoped);
        merged = combined;
        (&merged, None)
    };
    let st = if is_elem {
        compute_style_v2_full_indexed(
            w.doc, id, parent_st, active_rules, &[], slotted, sz, pos_cb_h, &w.env,
            scope_root, active_index, &mut w.cand_scratch,
        )
    } else {
        compute_non_elem(parent_st)
    };
    let (next_sz, next_pos_cb_h) = next_cb_size(is_elem, &st, sz, pos_cb_h);
    if w.doc.element(id).is_some_and(|e| e.tag == "slot") {
        w.slot_parents.insert(id, (st.clone(), next_sz, next_pos_cb_h));
    }
    if let Some(slot) = w.out.get_mut(id) { *slot = st.clone(); }
    let is_html = w.doc.element(id).is_some_and(|e| e.tag == "html");
    let prev_root_px = w.env.root_font_px;
    if is_html {
        w.env.root_font_px = st.font_size.max(1);
    }
    if let Some(node) = w.doc.node(id) {
        for &cid in &node.children {
            fill_styles(w, cid, &st, active_rules, active_index, scope_root, None, (next_sz, next_pos_cb_h, nd));
        }
    }
    if is_html {
        w.env.root_font_px = prev_root_px;
    }
}
