//! Iterative box measurement, intrinsic text/replaced sizing, and table helpers.

use super::grid::{
    place_grid_items, resolve_grid_row_heights_into, resolve_grid_tracks_intrinsic_into,
    span_track_width,
};
use super::shadow::{collect_composed_children, collect_flattened_children};
use super::types::{MeasureFrame, MeasureMode};
use crate::css_cascade::{
    AlignV2, BoxSizingV2, ClearV2, DisplayV2, FlexDirV2, FloatV2, MediaEnv, PositionV2, StyleV2,
};
use crate::css_grid_table::css_stack::apply_aspect_ratio;
use crate::css_grid_table::Ctx;
use crate::css_text::{
    measure_text_single_line_fast, space_width_px, text_width_px_styled, wrap_text_lines_v2,
};
use crate::css_values::eval_length_px;
use crate::css::float_shelf::{
    establishes_bfc, inline_ends_with_collapsible_ws, step_text_ifc, FloatRect, FloatShelf,
    IfcState,
};
use crate::html_dom::{Document, NodeId, NodeKind};
use crate::svg_parse::parse_viewbox;

pub(crate) fn measure_v2(ctx: &Ctx<'_>, id: NodeId, aw: u32, d: usize) -> (u32, u32) {
    measure_v2_ex(ctx, id, aw, d, false)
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
    let has_h = st.height.is_some() || ah_attr.is_some();
    let fh = match (st.height, aw_attr, ah_attr) {
        (Some(eh), _, _) => eh,
        (None, Some(aw0), Some(ah0)) if aw0 > 0 => {
            let raw_fw = st.width.or(aw_attr).unwrap_or(300).min(cap_w);
            raw_fw.saturating_mul(ah0) / aw0
        }
        (None, _, Some(ah0)) => ah0,
        _ if has_w => st.width.or(aw_attr).unwrap_or(300).min(cap_w).saturating_mul(9) / 16,
        _ => if cap_w == 0 { 0 } else { 150 },
    };
    let fw = st
        .width
        .or(aw_attr)
        .unwrap_or_else(|| {
            if has_h && st.aspect_ratio.is_none() {
                fh.saturating_mul(2).min(300).min(cap_w)
            } else {
                300.min(cap_w)
            }
        })
        .min(cap_w);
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
    let collect_flow_kids = || -> Vec<NodeId> {
        collect_flattened_children(ctx.doc, &ctx.styles, id)
            .into_iter()
            .filter(|&cid| {
                let cst = ctx.style(cid);
                cst.display != DisplayV2::None
                    && !matches!(cst.position, PositionV2::Absolute | PositionV2::Fixed)
            })
            .collect()
    };
    if st.display == DisplayV2::Contents {
        let mode = MeasureMode::BlockCol {
            is_col_flex: false,
            is_bfc: false,
            kid_shrink: shrink,
            vis: 0,
            row_gap: 0,
            ix: 0,
            lh: 0,
            pending_space: false,
            shelf: FloatShelf::new(),
        };
        let kids = collect_flow_kids();
        return Err(MeasureFrame {
            id, aw, d, bw: aw, hp: 0, vp: 0, iw: aw, kids, kid_idx: 0, cw: 0, ch: 0, mode,
        });
    }
    let pct_px = |px_opt: Option<u32>, pct_opt: Option<f32>| -> Option<u32> {
        match pct_opt {
            Some(p) if !shrink => {
                Some(((f64::from(aw) * f64::from(p)) / 100.0).round().max(0.0) as u32)
            }
            Some(_) => None,
            None => px_opt,
        }
    };
    let eff_raw_w = pct_px(st.width, st.width_pct);
    let eff_raw_max_w = pct_px(st.max_width, st.max_width_pct);
    let eff_raw_min_w = pct_px(st.min_width, st.min_width_pct);
    if matches!(el.tag.as_str(), "input" | "textarea" | "select") {
        let mut w = eff_raw_w.unwrap_or(220).min(aw);
        if let Some(mx) = eff_raw_max_w { w = w.min(mx); }
        if let Some(mn) = eff_raw_min_w { w = w.max(mn).min(aw); }
        return Ok((w, st.height.unwrap_or(30)));
    }
    if el.tag == "img" {
        return Ok(measure_img(ctx, id, st, aw));
    }
    if el.tag == "svg" || el.tag == "canvas" {
        return Ok(measure_svg_or_canvas(ctx, id, &el.tag, st, aw));
    }
    let (hp, vp) = (st.padding[1].saturating_add(st.padding[3]), st.padding[0].saturating_add(st.padding[2]));
    let is_cb = st.box_sizing == BoxSizingV2::ContentBox;
    let add_hp = |w: u32| if is_cb { w.saturating_add(hp) } else { w };
    let eff_w = eff_raw_w.map(add_hp);
    let eff_max_w = eff_raw_max_w.map(add_hp);
    let eff_min_w = eff_raw_min_w.map(add_hp);
    let mut bw = eff_w
        .unwrap_or_else(|| aw.saturating_sub(st.margin[1]).saturating_sub(st.margin[3]));
    if let Some(mx) = eff_max_w { bw = bw.min(mx); }
    if let Some(mn) = eff_min_w { bw = bw.max(mn).min(aw); }
    let iw = bw.saturating_sub(hp);
    let self_shrink = eff_w.is_none()
        && (shrink
            || st.fit_content
            || matches!(
                st.display,
                DisplayV2::Inline | DisplayV2::InlineBlock | DisplayV2::TableCell | DisplayV2::Table
            )
            || st.inline_flex);
    let kids: Vec<NodeId> = if st.display == DisplayV2::Table {
        Vec::new()
    } else {
        collect_flow_kids()
    };
    let (mode, kids) = if st.display == DisplayV2::Grid {
        let placement = place_grid_items(ctx, st, &kids);
        let mut tracks = Vec::new();
        resolve_grid_tracks_intrinsic_into(ctx, st, &placement, iw, d, &mut tracks);
        let item_heights = Vec::with_capacity(placement.items.len());
        (
            MeasureMode::Grid { tracks, placement, item_heights, col_gap: st.col_gap },
            Vec::new(),
        )
    } else if st.display == DisplayV2::Table {
        let rows = collect_table_rows(ctx.doc, &ctx.styles, id);
        let rh0 = rows
            .first()
            .and_then(|&r0| ctx.styles.get(r0).and_then(|s| s.height))
            .unwrap_or(0);
        let cells = rows
            .first()
            .map(|&r0| collect_row_cells(ctx.doc, &ctx.styles, r0))
            .unwrap_or_default();
        let mode = MeasureMode::Table {
            rows,
            row_idx: 0,
            cells,
            cell_idx: 0,
            col_idx: 0,
            col_w: Vec::new(),
            spans: Vec::new(),
            rh: rh0,
        };
        (mode, kids)
    } else if st.display == DisplayV2::Flex && st.flex_dir == FlexDirV2::Row {
        (MeasureMode::FlexRow { lw: 0, lh: 0, flex_wrap: st.flex_wrap, col_gap: st.col_gap, row_gap: st.row_gap }, kids)
    } else {
        let is_col_flex = st.display == DisplayV2::Flex && st.flex_dir == FlexDirV2::Column;
        let kid_shrink = self_shrink || (is_col_flex && st.align != AlignV2::Stretch);
        (
            MeasureMode::BlockCol {
                is_col_flex,
                is_bfc: establishes_bfc(st, &el.tag),
                kid_shrink,
                vis: 0,
                row_gap: st.row_gap,
                ix: 0,
                lh: 0,
                pending_space: false,
                shelf: FloatShelf::new(),
            },
            kids,
        )
    };
    Err(MeasureFrame { id, aw, d, bw, hp, vp, iw, kids, kid_idx: 0, cw: 0, ch: 0, mode })
}

fn measure_text_ifc(
    t: &str,
    st: &StyleV2,
    iw: u32,
    shelf: &FloatShelf,
    cw: &mut u32,
    ch: &mut u32,
    ix: &mut u32,
    lh: &mut u32,
    pending_space: &mut bool,
) {
    let mut state = IfcState {
        cy: *ch,
        ix: *ix,
        lh: *lh,
        max_x: *cw,
        pending_space: *pending_space,
    };
    step_text_ifc(t, st, 0, iw, 0, shelf, &mut state, false, |_, _, _, _| {});
    *ch = state.cy;
    *ix = state.ix;
    *lh = state.lh;
    *cw = (*cw).max(state.max_x);
    *pending_space = state.pending_space;
}

fn apply_child_measurement(ctx: &Ctx<'_>, frame: &mut MeasureFrame, w: u32, h: u32) {
    match &mut frame.mode {
        MeasureMode::Grid { placement, item_heights, .. } => {
            if let Some(item) = placement.items.get(frame.kid_idx) {
                let cst = ctx.style(item.cid);
                let mh = h.saturating_add(cst.margin[0]).saturating_add(cst.margin[2]);
                item_heights.push(mh);
            }
            frame.kid_idx = frame.kid_idx.saturating_add(1);
        }
        MeasureMode::Table { cells, cell_idx, col_idx, col_w, spans, rh, .. } => {
            let cs = cells.get(*cell_idx).map_or(1, |&cid| cell_colspan(ctx.doc, cid));
            let end = col_idx.saturating_add(cs);
            if end > col_w.len() {
                col_w.resize(end, 0);
            }
            if cs == 1 {
                if let Some(slot) = col_w.get_mut(*col_idx) {
                    *slot = (*slot).max(w);
                }
            } else {
                spans.push((*col_idx, cs, w));
            }
            *rh = (*rh).max(h);
            *col_idx = end;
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
        MeasureMode::BlockCol { is_col_flex, vis, row_gap, ix, lh, pending_space, shelf, .. } => {
            if let Some(&cid) = frame.kids.get(frame.kid_idx) {
                let cst = ctx.style(cid);
                let mh = h.saturating_add(cst.margin[0]).saturating_add(cst.margin[2]);
                let wm = w.saturating_add(cst.margin[1]).saturating_add(cst.margin[3]);
                if !*is_col_flex && cst.float_mode != FloatV2::None {
                    if *lh > 0 {
                        frame.cw = frame.cw.max(*ix);
                        frame.ch = frame.ch.saturating_add(*lh);
                        *ix = 0;
                        *lh = 0;
                    }
                    *pending_space = false;
                    let start_y = frame.ch.max(shelf.clear_y(cst.clear_mode));
                    let (fx, fy) = shelf.place_float(cst.float_mode, start_y, 0, frame.iw, wm);
                    shelf.push(FloatRect {
                        side: cst.float_mode,
                        x: fx,
                        y: fy,
                        w: wm,
                        bottom: fy.saturating_add(mh),
                    });
                    frame.cw = frame.cw.max(fx.saturating_add(wm));
                    frame.kid_idx = frame.kid_idx.saturating_add(1);
                    return;
                }
                let is_inline_elem = !*is_col_flex
                    && (matches!(cst.display, DisplayV2::Inline | DisplayV2::InlineBlock) || cst.inline_flex)
                    && ctx.doc.element(cid).is_some();
                if is_inline_elem {
                    let (mut band_l, band_r) = shelf.band_at(frame.ch, 0, frame.iw);
                    if *ix < band_l {
                        *ix = band_l;
                    }
                    let sp = if *pending_space && *ix > band_l {
                        space_width_px(cst.font_size, cst.font_bold, cst.font_mono)
                    } else {
                        0
                    };
                    if !cst.nowrap
                        && *ix > band_l
                        && ix.saturating_add(sp).saturating_add(wm) > band_r
                    {
                        frame.cw = frame.cw.max(*ix);
                        frame.ch = frame.ch.saturating_add(*lh);
                        let (nl, nr) = shelf.band_at(frame.ch, 0, frame.iw);
                        band_l = nl;
                        let _ = nr;
                        *ix = band_l;
                        *lh = 0;
                        *pending_space = false;
                    }
                    let sp_add = if *pending_space && *ix > band_l { sp } else { 0 };
                    *ix = ix.saturating_add(sp_add).saturating_add(wm);
                    *lh = (*lh).max(mh);
                    frame.cw = frame.cw.max(*ix);
                    *pending_space = inline_ends_with_collapsible_ws(ctx.doc, &ctx.styles, cid);
                } else {
                    if *lh > 0 {
                        frame.cw = frame.cw.max(*ix);
                        frame.ch = frame.ch.saturating_add(*lh);
                        *ix = 0;
                        *lh = 0;
                    }
                    *pending_space = false;
                    let eff_clear = if cst.clear_mode != ClearV2::None {
                        cst.clear_mode
                    } else {
                        cst.clear_before
                    };
                    if !*is_col_flex && eff_clear != ClearV2::None {
                        frame.ch = frame.ch.max(shelf.clear_y(eff_clear));
                    }
                    if *is_col_flex && *vis > 0 { frame.ch = frame.ch.saturating_add(*row_gap); }
                    *vis = vis.saturating_add(1);
                    frame.cw = frame.cw.max(wm);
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
        MeasureMode::Grid { tracks, placement, item_heights, col_gap } => {
            if let Some(item) = placement.items.get(frame.kid_idx) {
                let sw = span_track_width(tracks, item.col, item.col_span, *col_gap);
                return Some((item.cid, sw, next_d, false));
            }
            let st = ctx.style(frame.id);
            let mut row_heights = Vec::new();
            resolve_grid_row_heights_into(st, placement, item_heights, &mut row_heights);
            let row_gaps = st.row_gap.saturating_mul(row_heights.len().saturating_sub(1) as u32);
            frame.ch = row_heights.iter().copied().sum::<u32>().saturating_add(row_gaps);
            frame.cw = tracks
                .iter()
                .copied()
                .sum::<u32>()
                .saturating_add((*col_gap).saturating_mul(tracks.len().saturating_sub(1) as u32))
                .min(frame.iw);
            None
        }
        MeasureMode::Table { rows, row_idx, cells, cell_idx, col_idx, col_w, spans, rh } => {
            let n_rows = rows.len();
            loop {
                if *row_idx >= n_rows || *cell_idx < cells.len() {
                    break;
                }
                frame.ch = frame.ch.saturating_add(*rh);
                *row_idx = row_idx.saturating_add(1);
                if let Some(&rid) = rows.get(*row_idx) {
                    *cells = collect_row_cells(ctx.doc, &ctx.styles, rid);
                    *rh = ctx.styles.get(rid).and_then(|s| s.height).unwrap_or(0);
                    *cell_idx = 0;
                    *col_idx = 0;
                }
            }
            if *row_idx >= rows.len() {
                let tbl_st = ctx.style(frame.id);
                apply_table_colspan_widths(col_w, spans, tbl_st.col_gap, None);
                let c_gaps = if col_w.is_empty() {
                    0
                } else {
                    tbl_st.col_gap.saturating_mul(col_w.len().saturating_add(1) as u32)
                };
                let r_gaps = if rows.is_empty() {
                    0
                } else {
                    tbl_st.row_gap.saturating_mul(rows.len().saturating_add(1) as u32)
                };
                frame.ch = frame.ch.saturating_add(r_gaps);
                frame.cw = col_w.iter().copied().sum::<u32>().saturating_add(c_gaps).min(frame.iw);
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
        MeasureMode::BlockCol {
            is_col_flex,
            is_bfc,
            kid_shrink,
            ix,
            lh,
            pending_space,
            shelf,
            ..
        } => {
            while let Some(&cid) = frame.kids.get(frame.kid_idx) {
                if !*is_col_flex {
                    if let Some(NodeKind::Text(t)) = ctx.doc.node(cid).map(|n| &n.kind) {
                        let cst = ctx.style(cid);
                        measure_text_ifc(
                            t,
                            cst,
                            frame.iw,
                            shelf,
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
                let cst = ctx.style(cid);
                if !*is_col_flex && cst.float_mode != FloatV2::None {
                    return Some((cid, frame.iw, next_d, true));
                }
                return Some((cid, frame.iw, next_d, *kid_shrink));
            }
            if *lh > 0 {
                frame.cw = frame.cw.max(*ix);
                frame.ch = frame.ch.saturating_add(*lh);
                *ix = 0;
                *lh = 0;
            }
            if *is_bfc {
                frame.ch = frame.ch.max(shelf.max_bottom());
            }
            *pending_space = false;
            None
        }
    }
}

fn finish_container_frame(ctx: &Ctx<'_>, frame: MeasureFrame, shrink: bool) -> (u32, u32) {
    let st = ctx.style(frame.id);
    if st.display == DisplayV2::Contents {
        let fw = if shrink { frame.cw.min(frame.bw) } else { frame.bw };
        return (fw, frame.ch);
    }
    let is_cb = st.box_sizing == BoxSizingV2::ContentBox;
    let eff_w = if st.width_pct.is_some() {
        if shrink { None } else { Some(frame.bw) }
    } else {
        st.width.map(|w| if is_cb { w.saturating_add(frame.hp) } else { w })
    };
    let eff_min_w = if st.min_width_pct.is_some() {
        if shrink {
            None
        } else {
            st.min_width_pct.map(|p| {
                let raw = ((f64::from(frame.aw) * f64::from(p)) / 100.0).round().max(0.0) as u32;
                if is_cb { raw.saturating_add(frame.hp) } else { raw }
            })
        }
    } else {
        st.min_width.map(|w| if is_cb { w.saturating_add(frame.hp) } else { w })
    };
    let mut fw = if let Some(ew) = eff_w { ew.min(frame.bw) }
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
    if let Some(mn) = eff_min_w { fw = fw.max(mn).min(frame.bw); }
    let ch_vp = frame.ch.saturating_add(frame.vp);
    let spec_h = st.height.map(|h| if is_cb { h.saturating_add(frame.vp) } else { h });
    let min_h = st.min_height.map_or(0, |h| if is_cb { h.saturating_add(frame.vp) } else { h });
    let fh = spec_h.unwrap_or(ch_vp).max(min_h);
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
    measure_min_content_w_impl(ctx.doc, &ctx.styles, ctx.env, &[], Some(&mut ctx.min_content_cache), id, depth)
}

pub(crate) fn measure_min_content_w_ro(ctx: &Ctx<'_>, id: NodeId, depth: usize) -> u32 {
    measure_min_content_w_impl(ctx.doc, &ctx.styles, ctx.env, &ctx.min_content_cache, None, id, depth)
}

fn style_at(styles: &[StyleV2], nid: NodeId) -> &StyleV2 {
    static DEFAULT_STYLE: std::sync::OnceLock<StyleV2> = std::sync::OnceLock::new();
    styles
        .get(nid)
        .or_else(|| styles.first())
        .unwrap_or_else(|| DEFAULT_STYLE.get_or_init(StyleV2::default))
}

fn measure_flow_children_min_w(
    doc: &Document,
    styles: &[StyleV2],
    env: &MediaEnv,
    ro_cache: &[Option<u32>],
    mut mut_cache: Option<&mut Vec<Option<u32>>>,
    id: NodeId,
    next_d: usize,
    is_flex_row: bool,
    is_nowrap_row: bool,
    col_gap: u32,
) -> u32 {
    let mut sum_or_max = 0u32;
    let mut vis = 0u32;
    for cid in collect_flattened_children(doc, styles, id) {
        let (c_disp, c_pos, hm) = {
            let cst = style_at(styles, cid);
            (cst.display, cst.position, cst.margin[1].saturating_add(cst.margin[3]))
        };
        if c_disp == DisplayV2::None
            || matches!(c_pos, PositionV2::Absolute | PositionV2::Fixed)
        {
            continue;
        }
        let kw = measure_min_content_w_impl(
            doc, styles, env, ro_cache, mut_cache.as_deref_mut(), cid, next_d,
        )
        .saturating_add(hm);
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
}

fn measure_min_content_w_impl(
    doc: &Document,
    styles: &[StyleV2],
    env: &MediaEnv,
    ro_cache: &[Option<u32>],
    mut mut_cache: Option<&mut Vec<Option<u32>>>,
    id: NodeId,
    depth: usize,
) -> u32 {
    if depth >= 48 {
        return 0;
    }
    if let Some(ref c) = mut_cache {
        if let Some(&Some(cached)) = c.get(id) {
            return cached;
        }
    } else if let Some(&Some(cached)) = ro_cache.get(id) {
        return cached;
    }
    let Some(node_kind) = doc.node(id).map(|n| &n.kind) else {
        return 0;
    };
    let res = match node_kind {
        NodeKind::Document | NodeKind::Comment(_) => 0,
        NodeKind::Text(t) => text_min_content_w(t, style_at(styles, id)),
        NodeKind::Element(el) => {
            let st = style_at(styles, id);
            let display = st.display;
            let overflow_hidden = st.overflow_hidden;
            let width_pct = st.width_pct.is_some();
            let width = if width_pct { None } else { st.width };
            let max_width = if st.max_width_pct.is_some() { None } else { st.max_width };
            let min_width = if st.min_width_pct.is_some() { None } else { st.min_width };
            let flex_dir = st.flex_dir;
            let flex_wrap = st.flex_wrap;
            let nowrap = st.nowrap;
            let col_gap = st.col_gap;
            let hp = st.padding[1].saturating_add(st.padding[3]);
            if display == DisplayV2::None {
                0
            } else if display == DisplayV2::Contents {
                measure_flow_children_min_w(
                    doc, styles, env, ro_cache, mut_cache.as_deref_mut(),
                    id, depth.saturating_add(1), false, false, 0,
                )
            } else if overflow_hidden && width.is_none() {
                min_width.unwrap_or(0)
            } else if matches!(el.tag.as_str(), "input" | "textarea" | "select") {
                let mut w = if width_pct { min_width.unwrap_or(0) } else { width.unwrap_or(220) };
                if let Some(mx) = max_width { w = w.min(mx); }
                if let Some(mn) = min_width { w = w.max(mn); }
                w
            } else if el.tag == "img" {
                if width_pct {
                    min_width.unwrap_or(0)
                } else {
                    let aw_attr = doc
                        .get_attr(id, "width")
                        .and_then(|v| eval_length_px(v, env.viewport_w, st.font_size, env))
                        .map(|n| n.max(0) as u32);
                    let ah_attr = doc
                        .get_attr(id, "height")
                        .and_then(|v| eval_length_px(v, env.viewport_h, st.font_size, env))
                        .map(|n| n.max(0) as u32);
                    let cap_w = max_width.unwrap_or(env.viewport_w).min(env.viewport_w);
                    width
                        .or(aw_attr)
                        .unwrap_or_else(|| {
                            if let Some(eh) = st.height.or(ah_attr) {
                                if st.aspect_ratio.is_none() {
                                    return eh.saturating_mul(2).min(300);
                                }
                            }
                            300
                        })
                        .min(cap_w)
                }
            } else if el.tag == "svg" || el.tag == "canvas" {
                if width_pct {
                    min_width.unwrap_or(0)
                } else {
                    let aw_attr = doc
                        .get_attr(id, "width")
                        .and_then(|v| eval_length_px(v, env.viewport_w, st.font_size, env))
                        .map(|n| n.max(0) as u32);
                    width.or(aw_attr).unwrap_or(0).min(max_width.unwrap_or(env.viewport_w))
                }
            } else if let Some(ew) = width {
                let extra = if st.box_sizing == BoxSizingV2::ContentBox { hp } else { 0 };
                let mut w = ew.saturating_add(extra);
                if let Some(mx) = max_width { w = w.min(mx.saturating_add(extra)); }
                if let Some(mn) = min_width { w = w.max(mn.saturating_add(extra)); }
                w
            } else {
                let next_d = depth.saturating_add(1);
                let cw = if display == DisplayV2::Table {
                    let mut col_w: Vec<u32> = Vec::new();
                    let mut spans: Vec<(usize, usize, u32)> = Vec::new();
                    for rid in collect_table_rows(doc, styles, id) {
                        let cells = collect_row_cells(doc, styles, rid);
                        let mut ci = 0usize;
                        for cid in cells {
                            let cs = cell_colspan(doc, cid);
                            let end = ci.saturating_add(cs);
                            if end > col_w.len() {
                                col_w.resize(end, 0);
                            }
                            let kw = measure_min_content_w_impl(
                                doc, styles, env, ro_cache, mut_cache.as_deref_mut(), cid, next_d,
                            );
                            if cs == 1 {
                                if let Some(slot) = col_w.get_mut(ci) {
                                    *slot = (*slot).max(kw);
                                }
                            } else {
                                spans.push((ci, cs, kw));
                            }
                            ci = end;
                        }
                    }
                    apply_table_colspan_widths(&mut col_w, &spans, col_gap, None);
                    col_w.into_iter().sum()
                } else {
                    let is_flex_row = display == DisplayV2::Flex && flex_dir == FlexDirV2::Row;
                    let is_nowrap_row = (is_flex_row && !flex_wrap) || nowrap;
                    measure_flow_children_min_w(
                        doc, styles, env, ro_cache, mut_cache.as_deref_mut(),
                        id, next_d, is_flex_row, is_nowrap_row, col_gap,
                    )
                };
                let extra = if st.box_sizing == BoxSizingV2::ContentBox { hp } else { 0 };
                let mut w = cw.saturating_add(hp);
                if let Some(mx) = max_width { w = w.min(mx.saturating_add(extra)); }
                if let Some(mn) = min_width { w = w.max(mn.saturating_add(extra)); }
                w
            }
        }
    };
    if let Some(c) = mut_cache {
        if let Some(slot) = c.get_mut(id) {
            *slot = Some(res);
        }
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

pub(crate) fn collect_table_rows(doc: &Document, styles: &[StyleV2], tid: NodeId) -> Vec<NodeId> {
    let mut rows = Vec::new();
    for cid in collect_composed_children(doc, styles, tid) {
        let Some(el) = doc.element(cid) else { continue };
        if el.tag == "tr" {
            rows.push(cid);
        } else if matches!(el.tag.as_str(), "thead" | "tbody" | "tfoot") {
            for rid in collect_composed_children(doc, styles, cid) {
                if doc.element(rid).is_some_and(|e| e.tag == "tr") {
                    rows.push(rid);
                }
            }
        }
    }
    rows
}

pub(crate) fn collect_row_cells(doc: &Document, styles: &[StyleV2], rid: NodeId) -> Vec<NodeId> {
    collect_composed_children(doc, styles, rid)
        .into_iter()
        .filter(|&c| doc.element(c).is_some_and(|e| e.tag == "td" || e.tag == "th"))
        .collect()
}

pub(crate) fn cell_colspan(doc: &Document, cell: NodeId) -> usize {
    doc.get_attr(cell, "colspan")
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|&n| n >= 1)
        .unwrap_or(1)
        .min(64)
}

pub(crate) fn distribute_weighted_slack(
    widths: &mut [u32],
    weights: &[u32],
    fixed: &[bool],
    extra: u32,
) {
    if extra == 0 || widths.is_empty() {
        return;
    }
    let mut flex: Vec<usize> = (0..widths.len())
        .filter(|&k| !fixed.get(k).copied().unwrap_or(false))
        .collect();
    if flex.is_empty() {
        flex.extend(0..widths.len());
    }
    let cnt = flex.len() as u32;
    let w_sum: u32 = flex.iter().filter_map(|&k| weights.get(k).copied()).sum();
    let mut rem = extra;
    for (pos, &k) in flex.iter().enumerate() {
        let add = if pos.saturating_add(1) == flex.len() {
            rem
        } else if w_sum > 0 {
            let wt = weights.get(k).copied().unwrap_or(0);
            extra.saturating_mul(wt).checked_div(w_sum).unwrap_or(0)
        } else {
            extra.checked_div(cnt).unwrap_or(0)
        };
        if let Some(slot) = widths.get_mut(k) {
            *slot = slot.saturating_add(add);
        }
        rem = rem.saturating_sub(add);
    }
}

pub(crate) fn apply_table_colspan_widths(
    col_w: &mut Vec<u32>,
    spans: &[(usize, usize, u32)],
    col_gap: u32,
    fixed: Option<&[bool]>,
) {
    let empty_fixed: &[bool] = &[];
    let fx_slice = fixed.unwrap_or(empty_fixed);
    for &(ci, cs, sw) in spans {
        let end = ci.saturating_add(cs);
        if end > col_w.len() {
            col_w.resize(end, 0);
        }
        let gaps = col_gap.saturating_mul(cs.saturating_sub(1) as u32);
        let cur_sum: u32 = col_w[ci..end].iter().copied().sum::<u32>().saturating_add(gaps);
        if sw <= cur_sum {
            continue;
        }
        let weights: Vec<u32> = col_w[ci..end].to_vec();
        let slice_fx = if fx_slice.len() >= end { &fx_slice[ci..end] } else { empty_fixed };
        let extra = sw.saturating_sub(cur_sum);
        distribute_weighted_slack(&mut col_w[ci..end], &weights, slice_fx, extra);
    }
}
