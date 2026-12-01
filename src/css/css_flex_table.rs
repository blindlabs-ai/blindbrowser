//! Flexbox, CSS Grid, and HTML Table layout solvers for the V2 layout engine.

use crate::css_cascade::{AlignV2, DisplayV2, FlexDirV2, JustifyV2, PositionV2, StyleV2};
use crate::css_grid_table::css_stack::FrameCtx;
use crate::css_grid_table::{layout_node, layout_out_of_flow, Ctx};
use crate::css_layout::{ColorRgba, PaintCmd, RectU32};
use crate::css_measure::{
    collect_row_cells, collect_table_rows, measure_v2, measure_v2_ex, resolve_grid_tracks,
    span_track_width,
};
use crate::html_dom::{composed_children, NodeId};

#[derive(Clone, Copy)]
struct FlexItem {
    cid: NodeId,
    cw: u32,
    ch: u32,
    hm: u32,
    ch_m: u32,
    iw_item: u32,
    width_none: bool,
    fit_content: bool,
    flex_grow: u32,
    margin_left_auto: bool,
    margin_right_auto: bool,
}

pub(crate) fn layout_flex(
    ctx: &mut Ctx<'_>,
    pid: NodeId,
    st: &StyleV2,
    inner: RectU32,
    cb: RectU32,
    frame: &FrameCtx,
) -> u32 {
    let kids = composed_children(ctx.doc, pid);
    let is_row = st.flex_dir == FlexDirV2::Row;
    let shrink_kids = is_row || st.align != AlignV2::Stretch;
    let child_frame = frame.next_depth();
    let mut items: Vec<FlexItem> = Vec::new();
    let mut out_of_flow = Vec::new();
    for cid in kids {
        let cst = ctx.style(cid);
        if cst.display == DisplayV2::None {
            continue;
        }
        if matches!(cst.position, PositionV2::Absolute | PositionV2::Fixed) {
            out_of_flow.push(cid);
        } else {
            let cw_basis = cst.flex_basis;
            let [mt, mr, mb, ml] = cst.margin;
            let hm = mr.saturating_add(ml);
            let ch_mar = mt.saturating_add(mb);
            let width_none = cst.width.is_none();
            let fit_content = cst.fit_content;
            let flex_grow = cst.flex_grow;
            let margin_left_auto = cst.margin_left_auto;
            let margin_right_auto = cst.margin_right_auto;
            let (cw, ch) = measure_v2_ex(ctx, cid, inner.w, child_frame.depth, shrink_kids);
            let used_cw = cw_basis.unwrap_or(cw);
            items.push(FlexItem {
                cid,
                cw: used_cw,
                ch,
                hm,
                ch_m: ch.saturating_add(ch_mar),
                iw_item: used_cw.saturating_add(hm),
                width_none,
                fit_content,
                flex_grow,
                margin_left_auto,
                margin_right_auto,
            });
        }
    }
    if !is_row {
        let mut cy = inner.y;
        let mut laid = 0usize;
        for item in &items {
            let fw = if st.align == AlignV2::Stretch && item.width_none && !item.fit_content {
                inner.w.saturating_sub(item.hm)
            } else {
                item.cw.min(inner.w)
            };
            let x_off = match st.align {
                AlignV2::Center => inner.w.saturating_sub(fw.saturating_add(item.hm)) / 2,
                AlignV2::End => inner.w.saturating_sub(fw.saturating_add(item.hm)),
                _ => 0,
            };
            if laid > 0 { cy = cy.saturating_add(st.row_gap); }
            let slot = RectU32 { x: inner.x.saturating_add(x_off), y: cy, w: fw, h: item.ch };
            let used_h = layout_node(ctx, item.cid, slot, cb, Some((fw, item.ch)), &child_frame);
            cy = cy.saturating_add(used_h);
            laid = laid.saturating_add(1);
        }
        for cid in out_of_flow {
            layout_out_of_flow(ctx, cid, inner, cb, frame);
        }
        return cy.saturating_sub(inner.y);
    }
    let mut line_ranges: Vec<(usize, usize)> = Vec::new();
    let mut line_start = 0usize;
    let mut lw = 0u32;
    for (idx, item) in items.iter().enumerate() {
        let add = item.iw_item.saturating_add(if lw > 0 { st.col_gap } else { 0 });
        if st.flex_wrap && lw > 0 && lw.saturating_add(add) > inner.w {
            line_ranges.push((line_start, idx));
            line_start = idx;
            lw = 0;
        }
        let gap = if lw > 0 { st.col_gap } else { 0 };
        lw = lw.saturating_add(item.iw_item).saturating_add(gap);
    }
    if line_start < items.len() {
        line_ranges.push((line_start, items.len()));
    }
    let single_line = line_ranges.len() <= 1;
    let mut cy = inner.y;
    let mut row_idx = 0usize;
    for (start, end) in line_ranges {
        let line = items.get(start..end).unwrap_or(&[]);
        let cnt = line.len() as u32;
        if cnt == 0 { continue; }
        if row_idx > 0 { cy = cy.saturating_add(st.row_gap); }
        let (mut used_sum, mut grow, mut auto_cnt, mut raw_lh) = (0u32, 0u32, 0u32, 0u32);
        for item in line {
            used_sum = used_sum.saturating_add(item.iw_item);
            grow = grow.saturating_add(item.flex_grow);
            auto_cnt = auto_cnt
                .saturating_add(u32::from(item.margin_left_auto))
                .saturating_add(u32::from(item.margin_right_auto));
            raw_lh = raw_lh.max(item.ch_m);
        }
        let used = used_sum.saturating_add(st.col_gap.saturating_mul(cnt.saturating_sub(1)));
        let free = inner.w.saturating_sub(used);
        let line_h = if single_line { raw_lh.max(inner.h) } else { raw_lh };
        let auto_unit = if grow == 0 && auto_cnt > 0 { free.checked_div(auto_cnt).unwrap_or(0) } else { 0 };
        let (ox, eg) = if grow > 0 || auto_cnt > 0 {
            (0, 0)
        } else {
            match st.justify {
                JustifyV2::Center => (free / 2, 0),
                JustifyV2::End => (free, 0),
                JustifyV2::SpaceBetween if cnt > 1 => (0, free.checked_div(cnt.saturating_sub(1)).unwrap_or(0)),
                JustifyV2::SpaceAround => (
                    free.checked_div(cnt.saturating_mul(2)).unwrap_or(0),
                    free.checked_div(cnt).unwrap_or(0),
                ),
                _ => (0, 0),
            }
        };
        let mut cx = inner.x.saturating_add(ox);
        let mut actual_lh = line_h;
        for item in line {
            let fw = if grow > 0 {
                item.cw.saturating_add(free.saturating_mul(item.flex_grow).checked_div(grow).unwrap_or(0))
            } else {
                item.cw
            };
            let ml_auto = if item.margin_left_auto { auto_unit } else { 0 };
            let mr_auto = if item.margin_right_auto { auto_unit } else { 0 };
            let y_off = match st.align {
                AlignV2::Center => line_h.saturating_sub(item.ch_m) / 2,
                AlignV2::End => line_h.saturating_sub(item.ch_m),
                _ => 0,
            };
            let slot = RectU32 { x: cx.saturating_add(ml_auto), y: cy.saturating_add(y_off), w: fw, h: item.ch };
            let used_h = layout_node(ctx, item.cid, slot, cb, Some((fw, item.ch)), &child_frame);
            actual_lh = actual_lh.max(used_h);
            cx = cx.saturating_add(ml_auto).saturating_add(fw).saturating_add(item.hm)
                .saturating_add(mr_auto).saturating_add(st.col_gap).saturating_add(eg);
        }
        cy = cy.saturating_add(actual_lh);
        row_idx = row_idx.saturating_add(1);
    }
    for cid in out_of_flow {
        layout_out_of_flow(ctx, cid, inner, cb, frame);
    }
    cy.saturating_sub(inner.y)
}

pub(crate) fn layout_grid(
    ctx: &mut Ctx<'_>,
    pid: NodeId,
    st: &StyleV2,
    inner: RectU32,
    cb: RectU32,
    frame: &FrameCtx,
) -> u32 {
    let kids = composed_children(ctx.doc, pid);
    let tracks = resolve_grid_tracks(&st.grid_cols, inner.w, st.col_gap);
    let cols = tracks.len().max(1);
    let child_frame = frame.next_depth();
    let (mut col, mut cy, mut rh) = (0usize, inner.y, 0u32);
    for cid in kids {
        let (display, position, grid_col_span) = {
            let cst = ctx.style(cid);
            (cst.display, cst.position, cst.grid_col_span)
        };
        if display == DisplayV2::None { continue; }
        if matches!(position, PositionV2::Absolute | PositionV2::Fixed) {
            layout_out_of_flow(ctx, cid, inner, cb, frame);
            continue;
        }
        let span = (grid_col_span as usize).max(1).min(cols);
        if col.saturating_add(span) > cols {
            cy = cy.saturating_add(rh).saturating_add(st.row_gap);
            col = 0;
            rh = 0;
        }
        let mut x = inner.x;
        for t in tracks.iter().take(col) { x = x.saturating_add(*t).saturating_add(st.col_gap); }
        let sw = span_track_width(&tracks, col, span, st.col_gap);
        let (_, ch) = measure_v2(ctx, cid, sw, child_frame.depth);
        let slot = RectU32 { x, y: cy, w: sw, h: ch };
        let used_h = layout_node(ctx, cid, slot, cb, Some((sw, ch)), &child_frame);
        rh = rh.max(used_h);
        col = col.saturating_add(span);
    }
    cy.saturating_add(rh).saturating_sub(inner.y)
}

pub(crate) fn layout_table(
    ctx: &mut Ctx<'_>,
    tid: NodeId,
    inner: RectU32,
    cb: RectU32,
    frame: &FrameCtx,
) -> u32 {
    let grid: Vec<Vec<NodeId>> = collect_table_rows(ctx.doc, tid)
        .into_iter()
        .map(|r| collect_row_cells(ctx.doc, r))
        .collect();
    let child_frame = frame.next_depth();
    let mut border_path = frame.stack.clone();
    border_path.push((0, 0));
    let mut col_w: Vec<u32> = Vec::new();
    for cells in &grid {
        for (ci, &cell) in cells.iter().enumerate() {
            let mw = measure_v2(ctx, cell, inner.w, child_frame.depth).0.max(40);
            if ci >= col_w.len() { col_w.resize(ci.saturating_add(1), 40); }
            if let Some(slot) = col_w.get_mut(ci) { *slot = (*slot).max(mw); }
        }
    }
    let total: u32 = col_w.iter().copied().sum();
    if total > inner.w && total > 0 {
        for w in &mut col_w { *w = (*w).saturating_mul(inner.w).checked_div(total).unwrap_or(0); }
    }
    let tbl_border = ctx.style(tid).border_color;
    let mut cy = inner.y;
    for cells in grid {
        let mut rh = 24u32;
        for (ci, &cell) in cells.iter().enumerate() {
            let cw = col_w.get(ci).copied().unwrap_or(60);
            rh = rh.max(measure_v2(ctx, cell, cw, child_frame.depth).1);
        }
        let mut cx = inner.x;
        let mut actual_rh = rh;
        for (ci, &cell) in cells.iter().enumerate() {
            let cw = col_w.get(ci).copied().unwrap_or(60);
            let rect = RectU32 { x: cx, y: cy, w: cw, h: rh };
            let cst = ctx.style(cell);
            let is_dark = u16::from(cst.color.r) + u16::from(cst.color.g) + u16::from(cst.color.b) > 380;
            let border = cst.border_color.or(tbl_border).unwrap_or(if is_dark {
                ColorRgba { r: 38, g: 50, b: 82, a: 255 }
            } else {
                ColorRgba { r: 203, g: 213, b: 225, a: 255 }
            });
            ctx.push_paint(
                &border_path,
                frame.clip,
                frame.ellipsis,
                PaintCmd::StrokeRect { rect, color: border, radius: 0 },
            );
            let used_h = layout_node(ctx, cell, rect, cb, Some((cw, rh)), &child_frame);
            actual_rh = actual_rh.max(used_h);
            cx = cx.saturating_add(cw);
        }
        cy = cy.saturating_add(actual_rh);
    }
    cy.saturating_sub(inner.y)
}
