//! Intrinsic box measurement, grid track resolution, and style tree builder.

pub use crate::css_text::{
    char_advance_v2, text_width_px, wrap_text_lines, wrap_text_lines_pre, wrap_text_lines_styled,
};

use crate::css_cascade::{
    compute_style_v2_in_scope, compute_style_v2_scoped_with_host, parse_stylesheet_v2, AlignV2,
    CssRuleV2, DisplayV2, FlexDirV2, GridTrack, MediaEnv, PositionV2, StyleV2,
};
use crate::css_grid_table::css_stack::{
    apply_aspect_ratio, collect_doc_style_nodes, collect_host_rules, collect_scoped_rules,
    is_shadow_boundary,
};
use crate::css_grid_table::Ctx;
use crate::html_dom::{composed_children, Document, NodeId, NodeKind};

pub fn resolve_grid_tracks(tracks: &[GridTrack], avail_w: u32, col_gap: u32) -> Vec<u32> {
    if tracks.is_empty() { return vec![avail_w]; }
    let gaps = col_gap.saturating_mul((tracks.len().saturating_sub(1)) as u32);
    let usable = avail_w.saturating_sub(gaps);
    let (mut widths, mut fixed_sum, mut fr_sum) = (vec![0u32; tracks.len()], 0u32, 0u32);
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
                if let Some(s) = widths.get_mut(idx) { *s = rem.saturating_mul(f.max(1)) / fr_sum; }
            }
        }
    }
    widths
}

pub(crate) fn span_track_width(tracks: &[u32], col: usize, span: usize, col_gap: u32) -> u32 {
    let mut sw = col_gap.saturating_mul((span.saturating_sub(1)) as u32);
    for t in tracks.iter().skip(col).take(span) { sw = sw.saturating_add(*t); }
    sw
}

struct StyleWalk<'a> {
    doc: &'a Document,
    env: &'a MediaEnv,
    out: &'a mut [StyleV2],
}

fn inherit_non_element(parent_st: &StyleV2) -> StyleV2 {
    StyleV2 {
        color: parent_st.color,
        font_size: parent_st.font_size,
        line_height: parent_st.line_height,
        line_height_mult: parent_st.line_height_mult,
        font_bold: parent_st.font_bold,
        text_align: parent_st.text_align,
        preserve_newlines: parent_st.preserve_newlines,
        nowrap: parent_st.nowrap,
        overflow_hidden: parent_st.overflow_hidden,
        text_ellipsis: parent_st.text_ellipsis,
        custom_vars: parent_st.custom_vars.clone(),
        ..StyleV2::default()
    }
}

fn next_inner_size(st: &StyleV2, sz: (u32, u32)) -> (u32, u32) {
    let mut eff_w = st.width.unwrap_or(sz.0);
    if let Some(mx) = st.max_width { eff_w = eff_w.min(mx); }
    (
        eff_w.saturating_sub(st.padding[1]).saturating_sub(st.padding[3]),
        st.height.unwrap_or(sz.1).saturating_sub(st.padding[0]).saturating_sub(st.padding[2]),
    )
}

pub fn compute_box_styles(doc: &Document, stylesheet: &str, env: &MediaEnv) -> Vec<StyleV2> {
    let mut all = String::new();
    for s in &doc.styles { all.push_str(s); all.push('\n'); }
    let extra = collect_doc_style_nodes(doc);
    if !extra.is_empty() { all.push_str(&extra); all.push('\n'); }
    all.push_str(stylesheet);
    let rules = parse_stylesheet_v2(&all, env);
    let mut styles = vec![StyleV2::default(); doc.nodes.len()];
    let root_parent = StyleV2::default();
    let mut walk = StyleWalk { doc, env, out: &mut styles };
    fill_styles(
        &mut walk,
        doc.root,
        &root_parent,
        &rules,
        None,
        ((env.viewport_w, env.viewport_h), 0),
    );
    styles
}

fn fill_styles(
    w: &mut StyleWalk<'_>,
    id: NodeId,
    parent_st: &StyleV2,
    rules: &[CssRuleV2],
    scope_root: Option<NodeId>,
    sz_d: ((u32, u32), usize),
) {
    let (sz, d) = sz_d;
    if d > 48 { return; }
    let nd = d.saturating_add(1);
    if is_shadow_boundary(w.doc, id) {
        let sr_rules = collect_scoped_rules(w.doc, id, w.env);
        let st = if w.doc.element(id).is_some() {
            compute_style_v2_in_scope(w.doc, id, parent_st, &sr_rules, sz, w.env, Some(id))
        } else {
            inherit_non_element(parent_st)
        };
        let next_sz = next_inner_size(&st, sz);
        if let Some(slot) = w.out.get_mut(id) { *slot = st.clone(); }
        if let Some(node) = w.doc.node(id) {
            for &cid in &node.children {
                fill_styles(w, cid, &st, &sr_rules, Some(id), (next_sz, nd));
            }
        }
        return;
    }
    if let Some(sr_id) = w.doc.node(id).and_then(|node| {
        node.shadow_root
            .or_else(|| node.children.iter().copied().find(|&c| is_shadow_boundary(w.doc, c)))
    }) {
        let sr_rules = collect_scoped_rules(w.doc, sr_id, w.env);
        let host_rules = collect_host_rules(&sr_rules);
        let st = if w.doc.element(id).is_some() {
            compute_style_v2_scoped_with_host(
                w.doc, id, parent_st, (rules, &host_rules), sz, w.env, scope_root,
            )
        } else {
            inherit_non_element(parent_st)
        };
        let next_sz = next_inner_size(&st, sz);
        if let Some(slot) = w.out.get_mut(id) { *slot = st.clone(); }
        if let Some(node) = w.doc.node(id) {
            for &cid in &node.children {
                if cid != sr_id {
                    fill_styles(w, cid, &st, rules, scope_root, (next_sz, nd));
                }
            }
        }
        let sr_st = inherit_non_element(&st);
        if let Some(slot) = w.out.get_mut(sr_id) { *slot = sr_st.clone(); }
        if let Some(sr_node) = w.doc.node(sr_id) {
            for &cid in &sr_node.children {
                fill_styles(w, cid, &sr_st, &sr_rules, Some(sr_id), (next_sz, nd));
            }
        }
        return;
    }
    let scoped = collect_scoped_rules(w.doc, id, w.env);
    let merged: Vec<CssRuleV2>;
    let active_rules: &[CssRuleV2] = if scoped.is_empty() {
        rules
    } else {
        let mut combined = rules.to_vec();
        combined.extend(scoped);
        merged = combined;
        &merged
    };
    let st = if w.doc.element(id).is_some() {
        compute_style_v2_in_scope(w.doc, id, parent_st, active_rules, sz, w.env, scope_root)
    } else {
        inherit_non_element(parent_st)
    };
    let next_sz = next_inner_size(&st, sz);
    if let Some(slot) = w.out.get_mut(id) { *slot = st.clone(); }
    if let Some(node) = w.doc.node(id) {
        for &cid in &node.children {
            fill_styles(w, cid, &st, active_rules, scope_root, (next_sz, nd));
        }
    }
}

pub(crate) fn measure_v2(ctx: &Ctx<'_>, id: NodeId, aw: u32, d: usize) -> (u32, u32) {
    measure_v2_ex(ctx, id, aw, d, false)
}

pub(crate) fn measure_v2_ex(ctx: &Ctx<'_>, id: NodeId, aw: u32, d: usize, shrink: bool) -> (u32, u32) {
    if d > 48 { return (0, 0); }
    let Some(node) = ctx.doc.node(id) else { return (0, 0) };
    let st = ctx.style(id);
    match &node.kind {
        NodeKind::Document => (aw, 0),
        NodeKind::Text(t) => {
            let lines = wrap_text_lines_styled(t, st.font_size, st.font_bold, aw, st.preserve_newlines, st.nowrap);
            let mw = lines.iter().map(|l| text_width_px(l, st.font_size, st.font_bold)).max().unwrap_or(0);
            (mw.min(aw), (lines.len() as u32).saturating_mul(st.line_height))
        }
        NodeKind::Element(el) => {
            if st.display == DisplayV2::None { return (0, 0); }
            if matches!(el.tag.as_str(), "input" | "textarea" | "select") {
                return (st.width.unwrap_or(220).min(aw), st.height.unwrap_or(30));
            }
            if el.tag == "img" {
                let aw_attr = ctx.doc.get_attr(id, "width").and_then(|v| v.trim_end_matches("px").parse::<u32>().ok());
                let ah_attr = ctx.doc.get_attr(id, "height").and_then(|v| v.trim_end_matches("px").parse::<u32>().ok());
                let cap_w = st.max_width.map_or(aw, |mx| aw.min(mx));
                let fw = st.width.or(aw_attr).unwrap_or(cap_w).min(cap_w);
                let fh = if let Some(eh) = st.height {
                    eh
                } else if let (Some(aw0), Some(ah0)) = (aw_attr, ah_attr) {
                    if aw0 > 0 { fw.saturating_mul(ah0) / aw0 } else { ah0 }
                } else if let Some(ah0) = ah_attr {
                    ah0
                } else {
                    fw.saturating_mul(9) / 16
                };
                let (rw, rh) = apply_aspect_ratio(st, fw, fh, 0, cap_w, cap_w);
                return (rw, rh.max(st.min_height.unwrap_or(0)));
            }
            if el.tag == "svg" || el.tag == "canvas" {
                let aw_attr = st.width.or_else(|| ctx.doc.get_attr(id, "width").and_then(|v| v.trim_end_matches("px").parse::<u32>().ok()));
                let ah_attr = st.height.or_else(|| ctx.doc.get_attr(id, "height").and_then(|v| v.trim_end_matches("px").parse::<u32>().ok()));
                if el.tag == "svg"
                    && aw_attr.is_none()
                    && ah_attr.is_none()
                    && st.aspect_ratio.is_none()
                    && ctx.doc.get_attr(id, "viewbox").is_none()
                {
                    return (0, 0);
                }
                let fw = aw_attr.unwrap_or(200).min(aw);
                let fh = ah_attr.unwrap_or(120);
                return apply_aspect_ratio(st, fw, fh, 0, aw, aw);
            }
            let (hp, vp) = (st.padding[1].saturating_add(st.padding[3]), st.padding[0].saturating_add(st.padding[2]));
            let mut bw = st.width.unwrap_or_else(|| aw.saturating_sub(st.margin[1]).saturating_sub(st.margin[3]));
            if let Some(mx) = st.max_width { bw = bw.min(mx); }
            if let Some(mn) = st.min_width { bw = bw.max(mn).min(aw); }
            let iw = bw.saturating_sub(hp);
            let kids = composed_children(ctx.doc, id);
            let (mut cw, mut ch) = (0u32, 0u32);
            if st.display == DisplayV2::Grid {
                let tracks = resolve_grid_tracks(&st.grid_cols, iw, st.col_gap);
                let cols = tracks.len().max(1);
                let (mut col, mut rh) = (0usize, 0u32);
                for &cid in &kids {
                    let cst = ctx.style(cid);
                    if cst.display == DisplayV2::None
                        || matches!(cst.position, PositionV2::Absolute | PositionV2::Fixed)
                    {
                        continue;
                    }
                    let span = (cst.grid_col_span as usize).max(1).min(cols);
                    if col.saturating_add(span) > cols {
                        ch = ch.saturating_add(rh).saturating_add(st.row_gap);
                        col = 0; rh = 0;
                    }
                    let sw = span_track_width(&tracks, col, span, st.col_gap);
                    let (_, ih) = measure_v2_ex(ctx, cid, sw, d.saturating_add(1), false);
                    rh = rh.max(ih);
                    col = col.saturating_add(span);
                }
                ch = ch.saturating_add(rh);
                cw = iw;
            } else if st.display == DisplayV2::Table {
                for r in collect_table_rows(ctx.doc, id) {
                    let cells = collect_row_cells(ctx.doc, r);
                    let cell_w = iw.checked_div(cells.len().max(1) as u32).unwrap_or(iw).max(40);
                    let mut rh = 24u32;
                    for cell in cells { rh = rh.max(measure_v2_ex(ctx, cell, cell_w, d.saturating_add(1), false).1); }
                    ch = ch.saturating_add(rh);
                }
                cw = iw;
            } else if st.display == DisplayV2::Flex && st.flex_dir == FlexDirV2::Row {
                let (mut lw, mut lh) = (0u32, 0u32);
                for &cid in &kids {
                    let cst = ctx.style(cid);
                    if cst.display == DisplayV2::None || matches!(cst.position, PositionV2::Absolute | PositionV2::Fixed) { continue; }
                    let (w, h) = measure_v2_ex(ctx, cid, iw, d.saturating_add(1), true);
                    let wm = w.saturating_add(cst.margin[1]).saturating_add(cst.margin[3]);
                    let hm = h.saturating_add(cst.margin[0]).saturating_add(cst.margin[2]);
                    let add = wm.saturating_add(if lw > 0 { st.col_gap } else { 0 });
                    if st.flex_wrap && lw > 0 && lw.saturating_add(add) > iw {
                        cw = cw.max(lw); ch = ch.saturating_add(lh).saturating_add(st.row_gap);
                        lw = wm; lh = hm;
                    } else {
                        lw = lw.saturating_add(add); lh = lh.max(hm);
                    }
                }
                cw = cw.max(lw); ch = ch.saturating_add(lh);
            } else {
                let is_col_flex = st.display == DisplayV2::Flex && st.flex_dir == FlexDirV2::Column;
                let kid_shrink = shrink || (is_col_flex && st.align != AlignV2::Stretch);
                let mut vis = 0u32;
                for &cid in &kids {
                    let cst = ctx.style(cid);
                    if cst.display == DisplayV2::None || matches!(cst.position, PositionV2::Absolute | PositionV2::Fixed) { continue; }
                    let (w, h) = measure_v2_ex(ctx, cid, iw, d.saturating_add(1), kid_shrink);
                    if is_col_flex && vis > 0 { ch = ch.saturating_add(st.row_gap); }
                    vis = vis.saturating_add(1);
                    cw = cw.max(w.saturating_add(cst.margin[1]).saturating_add(cst.margin[3]));
                    ch = ch.saturating_add(h).saturating_add(cst.margin[0]).saturating_add(cst.margin[2]);
                }
            }
            let mut fw = if let Some(ew) = st.width { ew.min(bw) }
                else if shrink || st.fit_content || matches!(st.display, DisplayV2::Inline | DisplayV2::InlineBlock) || st.inline_flex {
                    cw.saturating_add(hp).min(bw)
                } else { bw };
            if let Some(mn) = st.min_width { fw = fw.max(mn).min(bw); }
            let ch_vp = ch.saturating_add(vp);
            let fh = st.height.unwrap_or(ch_vp).max(st.min_height.unwrap_or(0));
            apply_aspect_ratio(st, fw, fh, ch_vp, aw, bw)
        }
    }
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
