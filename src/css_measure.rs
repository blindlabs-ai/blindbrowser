//! Intrinsic box measurement, word wrapping, grid track resolution, and style tree builder.

use crate::css_cascade::{
    compute_style_v2, parse_stylesheet_v2, CssRuleV2, DisplayV2, FlexDirV2, GridTrack, MediaEnv,
    PositionV2, StyleV2,
};
use crate::css_grid_table::Ctx;
use crate::html_dom::{Document, NodeId, NodeKind};

pub fn char_advance_v2(font_size: u32) -> u32 {
    font_size.saturating_mul(6).checked_div(10).unwrap_or(8).max(6)
}

pub fn wrap_text_lines(text: &str, font_size: u32, max_w: u32) -> Vec<String> {
    let adv = char_advance_v2(font_size);
    let cap = (max_w.max(adv) / adv).max(1) as usize;
    let (mut lines, mut cur) = (Vec::new(), String::new());
    for word in text.split_whitespace() {
        let wlen = word.chars().count();
        if cur.is_empty() {
            if wlen <= cap {
                cur.push_str(word);
            } else {
                for ch in word.chars() {
                    if cur.chars().count() >= cap { lines.push(core::mem::take(&mut cur)); }
                    cur.push(ch);
                }
            }
        } else if cur.chars().count().saturating_add(1).saturating_add(wlen) <= cap {
            cur.push(' ');
            cur.push_str(word);
        } else {
            lines.push(core::mem::take(&mut cur));
            cur.push_str(word);
        }
    }
    if !cur.is_empty() { lines.push(cur); }
    lines
}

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
                if let Some(s) = widths.get_mut(idx) {
                    *s = rem.saturating_mul(f.max(1)) / fr_sum;
                }
            }
        }
    }
    widths
}

pub fn compute_box_styles(doc: &Document, stylesheet: &str, env: &MediaEnv) -> Vec<StyleV2> {
    let mut all = String::new();
    for s in &doc.styles {
        all.push_str(s);
        all.push('\n');
    }
    all.push_str(stylesheet);
    let rules = parse_stylesheet_v2(&all, env);
    let mut styles = vec![StyleV2::default(); doc.nodes.len()];
    fill_styles(doc, doc.root, &rules, env, (env.viewport_w, env.viewport_h), &mut styles, 0);
    styles
}

fn fill_styles(
    doc: &Document,
    id: NodeId,
    rules: &[CssRuleV2],
    env: &MediaEnv,
    sz: (u32, u32),
    out: &mut [StyleV2],
    d: usize,
) {
    if d > 48 { return; }
    let parent_st = doc
        .node(id)
        .and_then(|n| n.parent)
        .and_then(|p| out.get(p))
        .cloned()
        .unwrap_or_default();
    let st = if doc.element(id).is_some() {
        compute_style_v2(doc, id, &parent_st, rules, sz.0, sz.1, env)
    } else {
        parent_st
    };
    let next_sz = (
        st.width.unwrap_or(sz.0).saturating_sub(st.padding[1]).saturating_sub(st.padding[3]),
        st.height.unwrap_or(sz.1).saturating_sub(st.padding[0]).saturating_sub(st.padding[2]),
    );
    if let Some(slot) = out.get_mut(id) { *slot = st; }
    if let Some(node) = doc.node(id) {
        for &cid in &node.children {
            fill_styles(doc, cid, rules, env, next_sz, out, d.saturating_add(1));
        }
    }
}

pub(crate) fn measure_v2(ctx: &Ctx<'_>, id: NodeId, aw: u32, d: usize) -> (u32, u32) {
    if d > 48 { return (0, 0); }
    let Some(node) = ctx.doc.node(id) else { return (0, 0) };
    let st = ctx.style(id);
    match &node.kind {
        NodeKind::Document => (aw, 0),
        NodeKind::Text(t) => {
            let lines = wrap_text_lines(t, st.font_size, aw);
            let adv = char_advance_v2(st.font_size);
            let mw = lines.iter().map(|l| (l.chars().count() as u32).saturating_mul(adv)).max().unwrap_or(0);
            (mw.min(aw), (lines.len() as u32).saturating_mul(st.line_height))
        }
        NodeKind::Element(el) => {
            if st.display == DisplayV2::None { return (0, 0); }
            if matches!(el.tag.as_str(), "input" | "textarea" | "select") {
                return (st.width.unwrap_or(220), st.height.unwrap_or(30));
            }
            if el.tag == "svg" || el.tag == "canvas" {
                let sw = st.width.or_else(|| ctx.doc.get_attr(id, "width").and_then(|v| v.parse::<u32>().ok())).unwrap_or(200);
                let sh = st.height.or_else(|| ctx.doc.get_attr(id, "height").and_then(|v| v.parse::<u32>().ok())).unwrap_or(120);
                return (sw, sh);
            }
            let (hp, vp) = (st.padding[1].saturating_add(st.padding[3]), st.padding[0].saturating_add(st.padding[2]));
            let bw = st.width.unwrap_or_else(|| aw.saturating_sub(st.margin[1]).saturating_sub(st.margin[3]));
            let iw = bw.saturating_sub(hp);
            let (mut cw, mut ch) = (0u32, 0u32);
            if st.display == DisplayV2::Grid {
                let cols = resolve_grid_tracks(&st.grid_cols, iw, st.col_gap).len().max(1);
                let (mut col, mut rh) = (0usize, 0u32);
                for &cid in &node.children {
                    let cst = ctx.style(cid);
                    if cst.display == DisplayV2::None { continue; }
                    let (_, ih) = measure_v2(ctx, cid, iw / (cols as u32), d.saturating_add(1));
                    let span = (cst.grid_col_span as usize).max(1).min(cols);
                    if col.saturating_add(span) > cols {
                        ch = ch.saturating_add(rh).saturating_add(st.row_gap);
                        col = 0;
                        rh = 0;
                    }
                    rh = rh.max(ih);
                    col = col.saturating_add(span);
                }
                ch = ch.saturating_add(rh);
                cw = iw;
            } else if st.display == DisplayV2::Table {
                for r in collect_table_rows(ctx.doc, id) {
                    let mut rh = 24u32;
                    for cell in collect_row_cells(ctx.doc, r) {
                        rh = rh.max(measure_v2(ctx, cell, iw, d.saturating_add(1)).1);
                    }
                    ch = ch.saturating_add(rh);
                }
                cw = iw;
            } else {
                for &cid in &node.children {
                    let cst = ctx.style(cid);
                    if cst.display == DisplayV2::None
                        || matches!(cst.position, PositionV2::Absolute | PositionV2::Fixed)
                    {
                        continue;
                    }
                    let (w, h) = measure_v2(ctx, cid, iw, d.saturating_add(1));
                    if st.display == DisplayV2::Flex && st.flex_dir == FlexDirV2::Row {
                        cw = cw.saturating_add(w).saturating_add(st.col_gap);
                        ch = ch.max(h);
                    } else {
                        cw = cw.max(w);
                        ch = ch.saturating_add(h).saturating_add(cst.margin[0]).saturating_add(cst.margin[2]);
                    }
                }
            }
            let fw = if let Some(ew) = st.width {
                ew
            } else if matches!(st.display, DisplayV2::Inline | DisplayV2::InlineBlock) {
                cw.saturating_add(hp).min(aw)
            } else {
                bw
            };
            (fw, st.height.unwrap_or_else(|| ch.saturating_add(vp)))
        }
    }
}

pub(crate) fn collect_table_rows(doc: &Document, tid: NodeId) -> Vec<NodeId> {
    let mut rows = Vec::new();
    let Some(node) = doc.node(tid) else { return rows };
    for &cid in &node.children {
        let Some(el) = doc.element(cid) else { continue };
        if el.tag == "tr" {
            rows.push(cid);
        } else if matches!(el.tag.as_str(), "thead" | "tbody" | "tfoot") {
            if let Some(s) = doc.node(cid) {
                for &rid in &s.children {
                    if doc.element(rid).is_some_and(|e| e.tag == "tr") { rows.push(rid); }
                }
            }
        }
    }
    rows
}

pub(crate) fn collect_row_cells(doc: &Document, rid: NodeId) -> Vec<NodeId> {
    doc.node(rid)
        .map(|n| {
            n.children
                .iter()
                .copied()
                .filter(|&c| doc.element(c).is_some_and(|e| e.tag == "td" || e.tag == "th"))
                .collect()
        })
        .unwrap_or_default()
}
