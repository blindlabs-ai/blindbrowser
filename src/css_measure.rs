//! Intrinsic box measurement, word/pre wrapping, grid track resolution, and style tree builder.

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
    wrap_text_lines_pre(text, font_size, max_w, false)
}

pub fn wrap_text_lines_pre(text: &str, font_size: u32, max_w: u32, preserve_nl: bool) -> Vec<String> {
    let adv = char_advance_v2(font_size);
    let cap = (max_w.max(adv) / adv).max(1) as usize;
    if preserve_nl {
        let mut lines = Vec::new();
        for raw_line in text.split('\n') {
            let line = raw_line.trim_end_matches('\r');
            if line.is_empty() {
                if !lines.is_empty() { lines.push(String::new()); }
                continue;
            }
            let mut cur = String::new();
            for ch in line.chars() {
                if cur.chars().count() >= cap { lines.push(core::mem::take(&mut cur)); }
                cur.push(ch);
            }
            lines.push(cur);
        }
        while lines.last().is_some_and(|l| l.is_empty()) { lines.pop(); }
        return lines;
    }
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

pub fn compute_box_styles(doc: &Document, stylesheet: &str, env: &MediaEnv) -> Vec<StyleV2> {
    let mut all = String::new();
    for s in &doc.styles { all.push_str(s); all.push('\n'); }
    all.push_str(stylesheet);
    let rules = parse_stylesheet_v2(&all, env);
    let mut styles = vec![StyleV2::default(); doc.nodes.len()];
    fill_styles(doc, doc.root, &rules, env, (env.viewport_w, env.viewport_h), &mut styles, 0);
    styles
}

fn fill_styles(doc: &Document, id: NodeId, rules: &[CssRuleV2], env: &MediaEnv, sz: (u32, u32), out: &mut [StyleV2], d: usize) {
    if d > 48 { return; }
    let parent_st = doc.node(id).and_then(|n| n.parent).and_then(|p| out.get(p)).cloned().unwrap_or_default();
    let st = if doc.element(id).is_some() { compute_style_v2(doc, id, &parent_st, rules, sz.0, sz.1, env) } else { parent_st };
    let mut eff_w = st.width.unwrap_or(sz.0);
    if let Some(mx) = st.max_width { eff_w = eff_w.min(mx); }
    let next_sz = (
        eff_w.saturating_sub(st.padding[1]).saturating_sub(st.padding[3]),
        st.height.unwrap_or(sz.1).saturating_sub(st.padding[0]).saturating_sub(st.padding[2]),
    );
    if let Some(slot) = out.get_mut(id) { *slot = st; }
    if let Some(node) = doc.node(id) {
        for &cid in &node.children { fill_styles(doc, cid, rules, env, next_sz, out, d.saturating_add(1)); }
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
            let lines = wrap_text_lines_pre(t, st.font_size, aw, st.preserve_newlines);
            let adv = char_advance_v2(st.font_size);
            let mw = lines.iter().map(|l| (l.chars().count() as u32).saturating_mul(adv)).max().unwrap_or(0);
            (mw.min(aw), (lines.len() as u32).saturating_mul(st.line_height))
        }
        NodeKind::Element(el) => {
            if st.display == DisplayV2::None { return (0, 0); }
            if matches!(el.tag.as_str(), "input" | "textarea" | "select") {
                return (st.width.unwrap_or(220).min(aw), st.height.unwrap_or(30));
            }
            if el.tag == "svg" || el.tag == "canvas" {
                let aw_attr = st.width.or_else(|| ctx.doc.get_attr(id, "width").and_then(|v| v.parse::<u32>().ok()));
                let ah_attr = st.height.or_else(|| ctx.doc.get_attr(id, "height").and_then(|v| v.parse::<u32>().ok()));
                if el.tag == "svg" && aw_attr.is_none() && ah_attr.is_none() && ctx.doc.get_attr(id, "viewbox").is_none() {
                    return (0, 0);
                }
                return (aw_attr.unwrap_or(200).min(aw), ah_attr.unwrap_or(120));
            }
            let (hp, vp) = (st.padding[1].saturating_add(st.padding[3]), st.padding[0].saturating_add(st.padding[2]));
            let mut bw = st.width.unwrap_or_else(|| aw.saturating_sub(st.margin[1]).saturating_sub(st.margin[3]));
            if let Some(mx) = st.max_width { bw = bw.min(mx); }
            if let Some(mn) = st.min_width { bw = bw.max(mn).min(aw); }
            let iw = bw.saturating_sub(hp);
            let (mut cw, mut ch) = (0u32, 0u32);
            if st.display == DisplayV2::Grid {
                let tracks = resolve_grid_tracks(&st.grid_cols, iw, st.col_gap);
                let cols = tracks.len().max(1);
                let (mut col, mut rh) = (0usize, 0u32);
                for &cid in &node.children {
                    let cst = ctx.style(cid);
                    if cst.display == DisplayV2::None { continue; }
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
                for &cid in &node.children {
                    let cst = ctx.style(cid);
                    if cst.display == DisplayV2::None || matches!(cst.position, PositionV2::Absolute | PositionV2::Fixed) { continue; }
                    let (w, h) = measure_v2_ex(ctx, cid, iw, d.saturating_add(1), true);
                    let add = w.saturating_add(if lw > 0 { st.col_gap } else { 0 });
                    if st.flex_wrap && lw > 0 && lw.saturating_add(add) > iw {
                        cw = cw.max(lw); ch = ch.saturating_add(lh).saturating_add(st.row_gap);
                        lw = w; lh = h;
                    } else {
                        lw = lw.saturating_add(add); lh = lh.max(h);
                    }
                }
                cw = cw.max(lw); ch = ch.saturating_add(lh);
            } else {
                let is_col_flex = st.display == DisplayV2::Flex && st.flex_dir == FlexDirV2::Column;
                let mut vis = 0u32;
                for &cid in &node.children {
                    let cst = ctx.style(cid);
                    if cst.display == DisplayV2::None || matches!(cst.position, PositionV2::Absolute | PositionV2::Fixed) { continue; }
                    let (w, h) = measure_v2_ex(ctx, cid, iw, d.saturating_add(1), shrink);
                    if is_col_flex && vis > 0 { ch = ch.saturating_add(st.row_gap); }
                    vis = vis.saturating_add(1);
                    cw = cw.max(w);
                    ch = ch.saturating_add(h).saturating_add(cst.margin[0]).saturating_add(cst.margin[2]);
                }
            }
            let fw = if let Some(ew) = st.width { ew.min(bw) }
                else if shrink || matches!(st.display, DisplayV2::Inline | DisplayV2::InlineBlock) || st.inline_flex {
                    cw.saturating_add(hp).min(bw)
                } else { bw };
            let fh = st.height.unwrap_or_else(|| ch.saturating_add(vp)).max(st.min_height.unwrap_or(0));
            (fw, fh)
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
