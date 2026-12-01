//! Intrinsic box measurement, grid track resolution, and style tree builder.

pub use crate::css_text::{
    char_advance_v2, text_width_px, wrap_text_lines, wrap_text_lines_pre, wrap_text_lines_styled,
};

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::css_cascade::{
    compute_style_v2_full_indexed, is_closed_details_child, parse_stylesheet_v2, AlignV2,
    CssRuleV2, DisplayV2, FlexDirV2, GridTrack, MediaEnv, PositionV2, RuleIndex, StyleV2,
};
use crate::css_grid_table::css_stack::{
    apply_aspect_ratio, collect_doc_style_nodes_for_env, collect_host_rules,
    collect_scoped_css_for_env, collect_scoped_rules, collect_scoped_style_owners,
    collect_slotted_rules, is_shadow_boundary,
};
use crate::css_grid_table::Ctx;
use crate::css_text::{
    measure_text_single_line_fast, space_width_px, text_width_px_styled, wrap_text_lines_v2,
};
use crate::css_values::eval_length_px;
use crate::html_dom::{composed_children, Document, NodeId, NodeKind};
use crate::svg_parse::parse_viewbox;

pub fn resolve_grid_tracks_into(tracks: &[GridTrack], avail_w: u32, col_gap: u32, widths: &mut Vec<u32>) {
    widths.clear();
    if tracks.is_empty() {
        widths.push(avail_w);
        return;
    }
    let gaps = col_gap.saturating_mul((tracks.len().saturating_sub(1)) as u32);
    let usable = avail_w.saturating_sub(gaps);
    widths.resize(tracks.len(), 0);
    let (mut fixed_sum, mut fr_sum) = (0u32, 0u32);
    for (idx, tr) in tracks.iter().enumerate() {
        match *tr {
            GridTrack::Px(px) => {
                if let Some(s) = widths.get_mut(idx) { *s = px; }
                fixed_sum = fixed_sum.saturating_add(px);
            }
            GridTrack::Pct(p) => {
                let px = usable.saturating_mul(p) / 100;
                if let Some(s) = widths.get_mut(idx) { *s = px; }
                fixed_sum = fixed_sum.saturating_add(px);
            }
            GridTrack::Fr(f) => fr_sum = fr_sum.saturating_add(f.max(1)),
        }
    }
    let rem = usable.saturating_sub(fixed_sum);
    if fr_sum > 0 {
        for (idx, tr) in tracks.iter().enumerate() {
            if let GridTrack::Fr(f) = *tr {
                if let Some(s) = widths.get_mut(idx) {
                    *s = rem.saturating_mul(f.max(1)).checked_div(fr_sum).unwrap_or(0);
                }
            }
        }
    }
}

pub fn resolve_grid_tracks(tracks: &[GridTrack], avail_w: u32, col_gap: u32) -> Vec<u32> {
    let mut widths = Vec::new();
    resolve_grid_tracks_into(tracks, avail_w, col_gap, &mut widths);
    widths
}

pub(crate) fn span_track_width(tracks: &[u32], col: usize, span: usize, col_gap: u32) -> u32 {
    let mut sw = col_gap.saturating_mul((span.saturating_sub(1)) as u32);
    for t in tracks.iter().skip(col).take(span) { sw = sw.saturating_add(*t); }
    sw
}

struct CachedScopeRules {
    sr_rules: Vec<CssRuleV2>,
    host_rules: Vec<CssRuleV2>,
    slotted_rules: Vec<CssRuleV2>,
    sr_index: Option<RuleIndex>,
}

struct StyleWalk<'a> {
    doc: &'a Document,
    env: &'a MediaEnv,
    out: &'a mut [StyleV2],
    slot_parents: BTreeMap<NodeId, (StyleV2, (u32, Option<u32>), Option<u32>)>,
    cand_scratch: Vec<usize>,
    scoped_owners: HashSet<NodeId>,
    scope_cache: HashMap<String, Arc<CachedScopeRules>>,
}

impl StyleWalk<'_> {
    fn get_or_compile_shadow_scope(&mut self, scope_id: NodeId) -> Option<Arc<CachedScopeRules>> {
        if !self.scoped_owners.contains(&scope_id) {
            return None;
        }
        let css = collect_scoped_css_for_env(self.doc, scope_id, self.env);
        if css.trim().is_empty() {
            return None;
        }
        if let Some(cached) = self.scope_cache.get(&css) {
            return Some(Arc::clone(cached));
        }
        let sr_rules = parse_stylesheet_v2(&css, self.env);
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
    let mut eff_w = st.width.unwrap_or(sz.0);
    if let Some(mx) = st.max_width { eff_w = eff_w.min(mx); }
    (
        eff_w.saturating_sub(st.padding[1]).saturating_sub(st.padding[3]),
        st.height.map(|h| h.saturating_sub(st.padding[0]).saturating_sub(st.padding[2])),
    )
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
        env,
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
                w.doc, id, parent_st, sr_rules, &[], slotted, sz, pos_cb_h, w.env, Some(id), sr_index, &mut w.cand_scratch,
            )
        } else {
            compute_non_elem(parent_st)
        };
        let (next_sz, next_pos_cb_h) = if is_elem {
            let ns = next_inner_size(&st, sz);
            let ncb = if st.position != PositionV2::Static || st.has_transform { ns.1 } else { pos_cb_h };
            (ns, ncb)
        } else {
            (sz, pos_cb_h)
        };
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
                w.doc, id, parent_st, rules, host_rules, slotted, sz, pos_cb_h, w.env, scope_root, index, &mut w.cand_scratch,
            )
        } else {
            compute_non_elem(parent_st)
        };
        let (next_sz, next_pos_cb_h) = if is_elem {
            let ns = next_inner_size(&st, sz);
            let ncb = if st.position != PositionV2::Static || st.has_transform { ns.1 } else { pos_cb_h };
            (ns, ncb)
        } else {
            (sz, pos_cb_h)
        };
        if let Some(slot) = w.out.get_mut(id) { *slot = st.clone(); }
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
        return;
    }
    let scoped = if w.scoped_owners.contains(&id) {
        collect_scoped_rules(w.doc, id, w.env)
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
            w.doc, id, parent_st, active_rules, &[], slotted, sz, pos_cb_h, w.env, scope_root, active_index, &mut w.cand_scratch,
        )
    } else {
        compute_non_elem(parent_st)
    };
    let (next_sz, next_pos_cb_h) = if is_elem {
        let ns = next_inner_size(&st, sz);
        let ncb = if st.position != PositionV2::Static || st.has_transform { ns.1 } else { pos_cb_h };
        (ns, ncb)
    } else {
        (sz, pos_cb_h)
    };
    if w.doc.element(id).is_some_and(|e| e.tag == "slot") {
        w.slot_parents.insert(id, (st.clone(), next_sz, next_pos_cb_h));
    }
    if let Some(slot) = w.out.get_mut(id) { *slot = st.clone(); }
    if let Some(node) = w.doc.node(id) {
        for &cid in &node.children {
            fill_styles(w, cid, &st, active_rules, active_index, scope_root, None, (next_sz, next_pos_cb_h, nd));
        }
    }
}

pub(crate) fn measure_v2(ctx: &Ctx<'_>, id: NodeId, aw: u32, d: usize) -> (u32, u32) {
    measure_v2_ex(ctx, id, aw, d, false)
}

enum MeasureMode {
    Grid { tracks: Vec<u32>, cols: usize, col: usize, rh: u32, row_gap: u32, col_gap: u32 },
    Table { rows: Vec<NodeId>, row_idx: usize, cells: Vec<NodeId>, cell_idx: usize, col_w: Vec<u32>, rh: u32 },
    FlexRow { lw: u32, lh: u32, flex_wrap: bool, col_gap: u32, row_gap: u32 },
    BlockCol { is_col_flex: bool, kid_shrink: bool, vis: u32, row_gap: u32, ix: u32, lh: u32, pending_space: bool },
}

struct MeasureFrame {
    id: NodeId,
    aw: u32,
    d: usize,
    bw: u32,
    hp: u32,
    vp: u32,
    iw: u32,
    kids: Vec<NodeId>,
    kid_idx: usize,
    cw: u32,
    ch: u32,
    mode: MeasureMode,
}

fn measure_img(ctx: &Ctx<'_>, id: NodeId, st: &StyleV2, aw: u32) -> (u32, u32) {
    let aw_attr = ctx
        .doc
        .get_attr(id, "width")
        .and_then(|v| eval_length_px(v, aw, st.font_size, ctx.env))
        .map(|n| n.max(0) as u32);
    let ah_attr = ctx
        .doc
        .get_attr(id, "height")
        .and_then(|v| eval_length_px(v, ctx.env.viewport_h, st.font_size, ctx.env))
        .map(|n| n.max(0) as u32);
    let cap_w = st.max_width.map_or(aw, |mx| aw.min(mx));
    let has_w = st.width.is_some() || aw_attr.is_some();
    let fw = st.width.or(aw_attr).unwrap_or_else(|| 300.min(cap_w)).min(cap_w);
    let fh = match (st.height, aw_attr, ah_attr) {
        (Some(eh), _, _) => eh,
        (None, Some(aw0), Some(ah0)) if aw0 > 0 => fw.saturating_mul(ah0) / aw0,
        (None, _, Some(ah0)) => ah0,
        _ if has_w => fw.saturating_mul(9) / 16,
        _ => if cap_w == 0 { 0 } else { 150 },
    };
    let (rw, rh) = apply_aspect_ratio(st, fw, fh, 0, cap_w, cap_w);
    (rw, rh.max(st.min_height.unwrap_or(0)))
}

fn measure_svg_or_canvas(ctx: &Ctx<'_>, id: NodeId, tag: &str, st: &StyleV2, aw: u32) -> (u32, u32) {
    let cap_w = st.max_width.map_or(aw, |mx| aw.min(mx));
    let attr_w = ctx
        .doc
        .get_attr(id, "width")
        .and_then(|v| eval_length_px(v, aw, st.font_size, ctx.env))
        .map(|n| n.max(0) as u32);
    let attr_h = ctx
        .doc
        .get_attr(id, "height")
        .and_then(|v| eval_length_px(v, ctx.env.viewport_h, st.font_size, ctx.env))
        .map(|n| n.max(0) as u32);
    let w_spec = st.width.or(attr_w);
    let h_spec = st.height.or(attr_h);
    if tag == "svg" {
        let vb = ctx.doc.get_attr(id, "viewbox").and_then(parse_viewbox);
        if w_spec.is_none() && h_spec.is_none() && st.aspect_ratio.is_none() && vb.is_none() {
            return (0, 0);
        }
        let (fw, fh) = match (w_spec, h_spec, vb) {
            (Some(w), Some(h), _) => (w.min(cap_w), h),
            (Some(w), None, Some(v)) => {
                let cw = w.min(cap_w);
                let ch = if cw == 0 {
                    0
                } else {
                    ((f64::from(cw) * f64::from(v.height)) / f64::from(v.width)).round().max(1.0) as u32
                };
                (cw, ch)
            }
            (None, Some(h), Some(v)) => {
                let cw = if h == 0 {
                    0
                } else {
                    (((f64::from(h) * f64::from(v.width)) / f64::from(v.height)).round().max(1.0) as u32)
                        .min(cap_w)
                };
                (cw, h)
            }
            (None, None, Some(v)) => {
                let raw_w = v.width.round().max(1.0) as u32;
                let raw_h = v.height.round().max(1.0) as u32;
                let vw = raw_w.min(cap_w);
                let vh = if vw == 0 {
                    0
                } else if vw < raw_w {
                    ((f64::from(vw) * f64::from(v.height)) / f64::from(v.width)).round().max(1.0) as u32
                } else {
                    raw_h
                };
                (vw, vh)
            }
            (Some(w), None, None) => (w.min(cap_w), 150),
            (None, Some(h), None) => (300u32.min(cap_w), h),
            (None, None, None) => (300u32.min(cap_w), if cap_w == 0 { 0 } else { 150 }),
        };
        let (rw, rh) = apply_aspect_ratio(st, fw, fh, 0, cap_w, cap_w);
        return (rw, rh.max(st.min_height.unwrap_or(0)));
    }
    let fw = w_spec.unwrap_or(200).min(cap_w);
    let fh = h_spec.unwrap_or(120);
    apply_aspect_ratio(st, fw, fh, 0, cap_w, cap_w)
}

fn measure_leaf_or_frame(
    ctx: &Ctx<'_>,
    id: NodeId,
    aw: u32,
    d: usize,
    shrink: bool,
) -> Result<(u32, u32), MeasureFrame> {
    if d > 48 { return Ok((0, 0)); }
    let Some(node) = ctx.doc.node(id) else { return Ok((0, 0)); };
    let st = ctx.style(id);
    let el = match &node.kind {
        NodeKind::Document => return Ok((aw, 0)),
        NodeKind::Comment(_) => return Ok((0, 0)),
        NodeKind::Text(t) => {
            if let Some((mw, line_cnt)) = measure_text_single_line_fast(
                t, st.font_size, st.font_bold, aw, st.preserve_newlines, st.nowrap, st.font_mono,
            ) {
                return Ok((mw, (line_cnt as u32).saturating_mul(st.line_height)));
            }
            let lines = wrap_text_lines_v2(
                t, st.font_size, st.font_bold, aw, st.preserve_newlines, st.nowrap, st.font_mono,
            );
            let mw = lines
                .iter()
                .map(|l| text_width_px_styled(l, st.font_size, st.font_bold, st.font_mono))
                .max()
                .unwrap_or(0);
            return Ok((mw.min(aw), (lines.len() as u32).saturating_mul(st.line_height)));
        }
        NodeKind::Element(el) => el,
    };
    if st.display == DisplayV2::None { return Ok((0, 0)); }
    if matches!(el.tag.as_str(), "input" | "textarea" | "select") {
        return Ok((st.width.unwrap_or(220).min(aw), st.height.unwrap_or(30)));
    }
    if el.tag == "img" {
        return Ok(measure_img(ctx, id, st, aw));
    }
    if el.tag == "svg" || el.tag == "canvas" {
        return Ok(measure_svg_or_canvas(ctx, id, &el.tag, st, aw));
    }
    let (hp, vp) = (st.padding[1].saturating_add(st.padding[3]), st.padding[0].saturating_add(st.padding[2]));
    let mut bw = st.width.unwrap_or_else(|| aw.saturating_sub(st.margin[1]).saturating_sub(st.margin[3]));
    if let Some(mx) = st.max_width { bw = bw.min(mx); }
    if let Some(mn) = st.min_width { bw = bw.max(mn).min(aw); }
    let iw = bw.saturating_sub(hp);
    let self_shrink = st.width.is_none()
        && (shrink
            || st.fit_content
            || matches!(
                st.display,
                DisplayV2::Inline | DisplayV2::InlineBlock | DisplayV2::TableCell | DisplayV2::Table
            )
            || st.inline_flex);
    let mode = if st.display == DisplayV2::Grid {
        let tracks = resolve_grid_tracks(&st.grid_cols, iw, st.col_gap);
        let cols = tracks.len().max(1);
        MeasureMode::Grid { tracks, cols, col: 0, rh: 0, row_gap: st.row_gap, col_gap: st.col_gap }
    } else if st.display == DisplayV2::Table {
        let rows = collect_table_rows(ctx.doc, id);
        let cells = rows.first().map(|&r0| collect_row_cells(ctx.doc, r0)).unwrap_or_default();
        MeasureMode::Table { rows, row_idx: 0, cells, cell_idx: 0, col_w: Vec::new(), rh: 24 }
    } else if st.display == DisplayV2::Flex && st.flex_dir == FlexDirV2::Row {
        MeasureMode::FlexRow { lw: 0, lh: 0, flex_wrap: st.flex_wrap, col_gap: st.col_gap, row_gap: st.row_gap }
    } else {
        let is_col_flex = st.display == DisplayV2::Flex && st.flex_dir == FlexDirV2::Column;
        let kid_shrink = self_shrink || (is_col_flex && st.align != AlignV2::Stretch);
        MeasureMode::BlockCol {
            is_col_flex,
            kid_shrink,
            vis: 0,
            row_gap: st.row_gap,
            ix: 0,
            lh: 0,
            pending_space: false,
        }
    };
    let kids = if st.display == DisplayV2::Table {
        Vec::new()
    } else {
        composed_children(ctx.doc, id).into_iter().filter(|&cid| {
            let cst = ctx.style(cid);
            cst.display != DisplayV2::None && !matches!(cst.position, PositionV2::Absolute | PositionV2::Fixed)
        }).collect()
    };
    Err(MeasureFrame { id, aw, d, bw, hp, vp, iw, kids, kid_idx: 0, cw: 0, ch: 0, mode })
}

fn measure_text_ifc(
    t: &str,
    st: &StyleV2,
    iw: u32,
    cw: &mut u32,
    ch: &mut u32,
    ix: &mut u32,
    lh: &mut u32,
    pending_space: &mut bool,
) {
    if t.is_empty() {
        return;
    }
    let sp = space_width_px(st.font_size, st.font_bold, st.font_mono);
    if !st.nowrap {
        let need_sp = if *pending_space && *ix > 0 { sp } else { 0 };
        let rem_w = iw.saturating_sub(*ix).saturating_sub(need_sp);
        if rem_w >= st.font_size.max(8) {
            if let Some((w, 1)) = measure_text_single_line_fast(
                t, st.font_size, st.font_bold, rem_w, false, false, st.font_mono,
            ) {
                *ix = ix.saturating_add(need_sp).saturating_add(w);
                *lh = (*lh).max(st.line_height);
                *cw = (*cw).max(*ix);
                *pending_space = false;
                return;
            }
        }
    }
    let has_lead_ws = t.chars().next().is_some_and(char::is_whitespace);
    let has_trail_ws = t.chars().last().is_some_and(char::is_whitespace);
    if has_lead_ws && *ix > 0 {
        *pending_space = true;
    }
    let mut had_word = false;
    for word in t.split_whitespace() {
        had_word = true;
        let ww = text_width_px_styled(word, st.font_size, st.font_bold, st.font_mono);
        let need_sp = if *pending_space && *ix > 0 { sp } else { 0 };
        if !st.nowrap && *ix > 0 && ix.saturating_add(need_sp).saturating_add(ww) > iw {
            *cw = (*cw).max(*ix);
            *ch = ch.saturating_add(*lh);
            *ix = 0;
            *lh = 0;
            *pending_space = false;
        }
        let sp_add = if *pending_space && *ix > 0 { sp } else { 0 };
        *ix = ix.saturating_add(sp_add).saturating_add(ww);
        *lh = (*lh).max(st.line_height);
        *cw = (*cw).max(*ix);
        *pending_space = true;
    }
    if had_word {
        *pending_space = has_trail_ws;
    }
}

fn apply_child_measurement(ctx: &Ctx<'_>, frame: &mut MeasureFrame, w: u32, h: u32) {
    match &mut frame.mode {
        MeasureMode::Grid { cols, col, rh, .. } => {
            if let Some(&cid) = frame.kids.get(frame.kid_idx) {
                let span = (ctx.style(cid).grid_col_span as usize).max(1).min(*cols);
                *rh = (*rh).max(h);
                *col = col.saturating_add(span);
            }
            frame.kid_idx = frame.kid_idx.saturating_add(1);
        }
        MeasureMode::Table { cell_idx, col_w, rh, .. } => {
            if *cell_idx >= col_w.len() {
                col_w.resize(cell_idx.saturating_add(1), 0);
            }
            if let Some(slot) = col_w.get_mut(*cell_idx) {
                *slot = (*slot).max(w);
            }
            *rh = (*rh).max(h);
            *cell_idx = cell_idx.saturating_add(1);
        }
        MeasureMode::FlexRow { lw, lh, flex_wrap, col_gap, row_gap } => {
            if let Some(&cid) = frame.kids.get(frame.kid_idx) {
                let cst = ctx.style(cid);
                let wm = w.saturating_add(cst.margin[1]).saturating_add(cst.margin[3]);
                let hm = h.saturating_add(cst.margin[0]).saturating_add(cst.margin[2]);
                let add = wm.saturating_add(if *lw > 0 { *col_gap } else { 0 });
                if *flex_wrap && *lw > 0 && lw.saturating_add(add) > frame.iw {
                    frame.cw = frame.cw.max(*lw);
                    frame.ch = frame.ch.saturating_add(*lh).saturating_add(*row_gap);
                    *lw = wm;
                    *lh = hm;
                } else {
                    *lw = lw.saturating_add(add);
                    *lh = (*lh).max(hm);
                }
            }
            frame.kid_idx = frame.kid_idx.saturating_add(1);
        }
        MeasureMode::BlockCol { is_col_flex, vis, row_gap, ix, lh, pending_space, .. } => {
            if let Some(&cid) = frame.kids.get(frame.kid_idx) {
                let cst = ctx.style(cid);
                let mh = h.saturating_add(cst.margin[0]).saturating_add(cst.margin[2]);
                let is_inline_elem = !*is_col_flex
                    && (matches!(cst.display, DisplayV2::Inline | DisplayV2::InlineBlock) || cst.inline_flex)
                    && ctx.doc.element(cid).is_some();
                if is_inline_elem {
                    let wm = w.saturating_add(cst.margin[1]).saturating_add(cst.margin[3]);
                    let sp = if *pending_space && *ix > 0 {
                        space_width_px(cst.font_size, cst.font_bold, cst.font_mono)
                    } else {
                        0
                    };
                    if !cst.nowrap && *ix > 0 && ix.saturating_add(sp).saturating_add(wm) > frame.iw {
                        frame.cw = frame.cw.max(*ix);
                        frame.ch = frame.ch.saturating_add(*lh);
                        *ix = 0;
                        *lh = 0;
                        *pending_space = false;
                    }
                    let sp_add = if *pending_space && *ix > 0 { sp } else { 0 };
                    *ix = ix.saturating_add(sp_add).saturating_add(wm);
                    *lh = (*lh).max(mh);
                    frame.cw = frame.cw.max(*ix);
                    *pending_space = false;
                } else {
                    if *lh > 0 {
                        frame.cw = frame.cw.max(*ix);
                        frame.ch = frame.ch.saturating_add(*lh);
                        *ix = 0;
                        *lh = 0;
                    }
                    *pending_space = false;
                    if *is_col_flex && *vis > 0 { frame.ch = frame.ch.saturating_add(*row_gap); }
                    *vis = vis.saturating_add(1);
                    frame.cw = frame.cw.max(w.saturating_add(cst.margin[1]).saturating_add(cst.margin[3]));
                    frame.ch = frame.ch.saturating_add(mh);
                }
            }
            frame.kid_idx = frame.kid_idx.saturating_add(1);
        }
    }
}

fn next_child_call(ctx: &Ctx<'_>, frame: &mut MeasureFrame) -> Option<(NodeId, u32, usize, bool)> {
    let next_d = frame.d.saturating_add(1);
    match &mut frame.mode {
        MeasureMode::Grid { tracks, cols, col, rh, row_gap, col_gap } => {
            let Some(&cid) = frame.kids.get(frame.kid_idx) else {
                frame.ch = frame.ch.saturating_add(*rh);
                frame.cw = frame.iw;
                return None;
            };
            let span = (ctx.style(cid).grid_col_span as usize).max(1).min(*cols);
            if col.saturating_add(span) > *cols {
                frame.ch = frame.ch.saturating_add(*rh).saturating_add(*row_gap);
                *col = 0;
                *rh = 0;
            }
            let sw = span_track_width(tracks, *col, span, *col_gap);
            Some((cid, sw, next_d, false))
        }
        MeasureMode::Table { rows, row_idx, cells, cell_idx, col_w, rh } => {
            let n_rows = rows.len();
            loop {
                if *row_idx >= n_rows || *cell_idx < cells.len() {
                    break;
                }
                frame.ch = frame.ch.saturating_add(*rh);
                *row_idx = row_idx.saturating_add(1);
                if let Some(&rid) = rows.get(*row_idx) {
                    *cells = collect_row_cells(ctx.doc, rid);
                    *rh = 24;
                    *cell_idx = 0;
                }
            }
            if *row_idx >= rows.len() {
                frame.cw = col_w.iter().copied().sum::<u32>().min(frame.iw);
                return None;
            }
            cells.get(*cell_idx).copied().map(|cid| (cid, frame.iw, next_d, true))
        }
        MeasureMode::FlexRow { lw, lh, .. } => {
            if let Some(&cid) = frame.kids.get(frame.kid_idx) {
                Some((cid, frame.iw, next_d, true))
            } else {
                frame.cw = frame.cw.max(*lw);
                frame.ch = frame.ch.saturating_add(*lh);
                None
            }
        }
        MeasureMode::BlockCol { is_col_flex, kid_shrink, ix, lh, pending_space, .. } => {
            while let Some(&cid) = frame.kids.get(frame.kid_idx) {
                if !*is_col_flex {
                    if let Some(NodeKind::Text(t)) = ctx.doc.node(cid).map(|n| &n.kind) {
                        let cst = ctx.style(cid);
                        if !cst.preserve_newlines {
                            measure_text_ifc(
                                t,
                                cst,
                                frame.iw,
                                &mut frame.cw,
                                &mut frame.ch,
                                ix,
                                lh,
                                pending_space,
                            );
                            frame.kid_idx = frame.kid_idx.saturating_add(1);
                            continue;
                        }
                    }
                }
                return Some((cid, frame.iw, next_d, *kid_shrink));
            }
            if *lh > 0 {
                frame.cw = frame.cw.max(*ix);
                frame.ch = frame.ch.saturating_add(*lh);
                *ix = 0;
                *lh = 0;
            }
            *pending_space = false;
            None
        }
    }
}

fn finish_container_frame(ctx: &Ctx<'_>, frame: MeasureFrame, shrink: bool) -> (u32, u32) {
    let st = ctx.style(frame.id);
    let mut fw = if let Some(ew) = st.width { ew.min(frame.bw) }
        else if shrink
            || st.fit_content
            || matches!(
                st.display,
                DisplayV2::Inline | DisplayV2::InlineBlock | DisplayV2::TableCell | DisplayV2::Table
            )
            || st.inline_flex
        {
            frame.cw.saturating_add(frame.hp).min(frame.bw)
        } else { frame.bw };
    if let Some(mn) = st.min_width { fw = fw.max(mn).min(frame.bw); }
    let ch_vp = frame.ch.saturating_add(frame.vp);
    let fh = st.height.unwrap_or(ch_vp).max(st.min_height.unwrap_or(0));
    apply_aspect_ratio(st, fw, fh, ch_vp, frame.aw, frame.bw)
}

fn text_min_content_w(t: &str, st: &StyleV2) -> u32 {
    if st.preserve_newlines {
        return t
            .split('\n')
            .map(|l| text_width_px_styled(l.trim_end_matches('\r'), st.font_size, st.font_bold, st.font_mono))
            .max()
            .unwrap_or(0);
    }
    if st.nowrap {
        let sp = space_width_px(st.font_size, st.font_bold, st.font_mono);
        let (mut total, mut cnt) = (0u32, 0u32);
        for word in t.split_whitespace() {
            if cnt > 0 {
                total = total.saturating_add(sp);
            }
            total = total.saturating_add(text_width_px_styled(word, st.font_size, st.font_bold, st.font_mono));
            cnt = cnt.saturating_add(1);
        }
        return total;
    }
    t.split_whitespace()
        .map(|w| text_width_px_styled(w, st.font_size, st.font_bold, st.font_mono))
        .max()
        .unwrap_or(0)
}

pub(crate) fn measure_min_content_w(ctx: &mut Ctx<'_>, id: NodeId, depth: usize) -> u32 {
    if depth >= 48 {
        return 0;
    }
    if let Some(&Some(cached)) = ctx.min_content_cache.get(id) {
        return cached;
    }
    let Some(node_kind) = ctx.doc.node(id).map(|n| &n.kind) else {
        return 0;
    };
    let res = match node_kind {
        NodeKind::Document | NodeKind::Comment(_) => 0,
        NodeKind::Text(t) => text_min_content_w(t, ctx.style(id)),
        NodeKind::Element(el) => {
            let st = ctx.style(id);
            let display = st.display;
            let overflow_hidden = st.overflow_hidden;
            let width = st.width;
            let max_width = st.max_width;
            let min_width = st.min_width;
            let flex_dir = st.flex_dir;
            let flex_wrap = st.flex_wrap;
            let nowrap = st.nowrap;
            let col_gap = st.col_gap;
            let hp = st.padding[1].saturating_add(st.padding[3]);
            if display == DisplayV2::None {
                0
            } else if overflow_hidden && width.is_none() {
                min_width.unwrap_or(0)
            } else if matches!(el.tag.as_str(), "input" | "textarea" | "select") {
                let mut w = width.unwrap_or(220);
                if let Some(mx) = max_width { w = w.min(mx); }
                if let Some(mn) = min_width { w = w.max(mn); }
                w
            } else if el.tag == "img" {
                measure_img(ctx, id, st, ctx.env.viewport_w).0
            } else if el.tag == "svg" || el.tag == "canvas" {
                measure_svg_or_canvas(ctx, id, &el.tag, st, ctx.env.viewport_w).0
            } else if let Some(ew) = width {
                let mut w = ew;
                if let Some(mx) = max_width { w = w.min(mx); }
                if let Some(mn) = min_width { w = w.max(mn); }
                w
            } else {
                let next_d = depth.saturating_add(1);
                let cw = if display == DisplayV2::Table {
                    let mut col_w: Vec<u32> = Vec::new();
                    for rid in collect_table_rows(ctx.doc, id) {
                        for (ci, cid) in collect_row_cells(ctx.doc, rid).into_iter().enumerate() {
                            let kw = measure_min_content_w(ctx, cid, next_d);
                            if ci >= col_w.len() {
                                col_w.resize(ci.saturating_add(1), 0);
                            }
                            if let Some(slot) = col_w.get_mut(ci) {
                                *slot = (*slot).max(kw);
                            }
                        }
                    }
                    col_w.into_iter().sum()
                } else {
                    let is_flex_row = display == DisplayV2::Flex && flex_dir == FlexDirV2::Row;
                    let is_nowrap_row = (is_flex_row && !flex_wrap) || nowrap;
                    let mut sum_or_max = 0u32;
                    let mut vis = 0u32;
                    for cid in composed_children(ctx.doc, id) {
                        let (c_disp, c_pos, hm) = {
                            let cst = ctx.style(cid);
                            (cst.display, cst.position, cst.margin[1].saturating_add(cst.margin[3]))
                        };
                        if c_disp == DisplayV2::None
                            || matches!(c_pos, PositionV2::Absolute | PositionV2::Fixed)
                        {
                            continue;
                        }
                        let kw = measure_min_content_w(ctx, cid, next_d).saturating_add(hm);
                        if is_nowrap_row {
                            if vis > 0 && is_flex_row {
                                sum_or_max = sum_or_max.saturating_add(col_gap);
                            }
                            sum_or_max = sum_or_max.saturating_add(kw);
                        } else {
                            sum_or_max = sum_or_max.max(kw);
                        }
                        vis = vis.saturating_add(1);
                    }
                    sum_or_max
                };
                let mut w = cw.saturating_add(hp);
                if let Some(mx) = max_width { w = w.min(mx); }
                if let Some(mn) = min_width { w = w.max(mn); }
                w
            }
        }
    };
    if let Some(slot) = ctx.min_content_cache.get_mut(id) {
        *slot = Some(res);
    }
    res
}

pub(crate) fn run_iterative_measure<Call, Frame, Res: Clone>(
    initial: Call,
    fallback: Res,
    mut step_in: impl FnMut(Call) -> Result<Res, Frame>,
    mut apply_child: impl FnMut(&mut Frame, Res),
    mut next_child: impl FnMut(&mut Frame) -> Option<Call>,
    mut finish: impl FnMut(Frame) -> Res,
) -> Res {
    let mut stack: Vec<Frame> = Vec::new();
    let mut pending: Option<Call> = Some(initial);
    let mut child_res: Option<Res> = None;
    loop {
        if let Some(call) = pending.take() {
            match step_in(call) {
                Ok(res) => child_res = Some(res),
                Err(frame) => stack.push(frame),
            }
            continue;
        }
        let Some(frame) = stack.last_mut() else {
            return child_res.unwrap_or(fallback);
        };
        if let Some(res) = child_res.take() {
            apply_child(frame, res);
        }
        if let Some(call) = next_child(frame) {
            pending = Some(call);
            continue;
        }
        let Some(done) = stack.pop() else {
            return fallback;
        };
        child_res = Some(finish(done));
    }
}

pub(crate) fn measure_v2_ex(ctx: &Ctx<'_>, id: NodeId, aw: u32, d: usize, shrink: bool) -> (u32, u32) {
    run_iterative_measure(
        (id, aw, d, shrink),
        (0, 0),
        |(nid, naw, nd, nshrink)| {
            measure_leaf_or_frame(ctx, nid, naw, nd, nshrink).map_err(|frame| (frame, nshrink))
        },
        |(frame, _), (w, h)| apply_child_measurement(ctx, frame, w, h),
        |(frame, _)| next_child_call(ctx, frame),
        |(done_frame, f_shrink)| finish_container_frame(ctx, done_frame, f_shrink),
    )
}

pub(crate) fn collect_table_rows(doc: &Document, tid: NodeId) -> Vec<NodeId> {
    let mut rows = Vec::new();
    let Some(node) = doc.node(tid) else { return rows };
    for &cid in &node.children {
        let Some(el) = doc.element(cid) else { continue };
        if el.tag == "tr" { rows.push(cid); }
        else if matches!(el.tag.as_str(), "thead" | "tbody" | "tfoot") {
            if let Some(s) = doc.node(cid) {
                for &rid in &s.children { if doc.element(rid).is_some_and(|e| e.tag == "tr") { rows.push(rid); } }
            }
        }
    }
    rows
}

pub(crate) fn collect_row_cells(doc: &Document, rid: NodeId) -> Vec<NodeId> {
    doc.node(rid).map(|n| n.children.iter().copied().filter(|&c| doc.element(c).is_some_and(|e| e.tag == "td" || e.tag == "th")).collect()).unwrap_or_default()
}
