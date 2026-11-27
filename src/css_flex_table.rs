//! Flexbox, CSS Grid, and HTML Table layout solvers for the V2 layout engine.

use crate::css_cascade::{AlignV2, DisplayV2, FlexDirV2, JustifyV2, StyleV2};
use crate::css_grid_table::{layout_node, Ctx};
use crate::css_layout::{ColorRgba, PaintCmd, RectU32};
use crate::css_measure::{collect_row_cells, collect_table_rows, measure_v2, resolve_grid_tracks};
use crate::html_dom::NodeId;

pub(crate) fn layout_flex(
    ctx: &mut Ctx<'_>,
    pid: NodeId,
    st: &StyleV2,
    inner: RectU32,
    cb: RectU32,
    zd: (i32, usize),
) {
    let kids = ctx.doc.node(pid).map(|n| n.children.clone()).unwrap_or_default();
    let mut items = Vec::new();
    for cid in kids {
        let cst = ctx.style(cid).clone();
        if cst.display != DisplayV2::None {
            let (cw, ch) = measure_v2(ctx, cid, inner.w, zd.1.saturating_add(1));
            items.push((cid, cst.flex_basis.unwrap_or(cw), ch, cst));
        }
    }
    if st.flex_dir == FlexDirV2::Column {
        let mut cy = inner.y;
        for (cid, cw, ch, cst) in items {
            let fw = if st.align == AlignV2::Stretch && cst.width.is_none() { inner.w } else { cw };
            let slot = RectU32 { x: inner.x, y: cy, w: fw, h: ch };
            let _ = layout_node(ctx, cid, slot, cb, Some((fw, ch)), (zd.0, zd.1.saturating_add(1)));
            cy = cy.saturating_add(ch).saturating_add(st.row_gap);
        }
        return;
    }
    let (mut lines, mut lw) = (vec![Vec::new()], 0u32);
    for item in items {
        let add = item.1.saturating_add(if lw > 0 { st.col_gap } else { 0 });
        if st.flex_wrap && lw > 0 && lw.saturating_add(add) > inner.w {
            lines.push(Vec::new());
            lw = 0;
        }
        lw = lw.saturating_add(item.1).saturating_add(st.col_gap);
        if let Some(last) = lines.last_mut() {
            last.push(item);
        }
    }
    let mut cy = inner.y;
    for line in lines {
        let cnt = line.len() as u32;
        if cnt == 0 { continue; }
        let used = line
            .iter()
            .map(|x| x.1)
            .sum::<u32>()
            .saturating_add(st.col_gap.saturating_mul(cnt.saturating_sub(1)));
        let free = inner.w.saturating_sub(used);
        let grow: u32 = line.iter().map(|x| x.3.flex_grow).sum();
        let (ox, eg) = if grow > 0 {
            (0, 0)
        } else {
            match st.justify {
                JustifyV2::Center => (free / 2, 0),
                JustifyV2::End => (free, 0),
                JustifyV2::SpaceBetween if cnt > 1 => (0, free / cnt.saturating_sub(1)),
                JustifyV2::SpaceAround => (free / cnt.saturating_mul(2), free / cnt),
                _ => (0, 0),
            }
        };
        let (mut cx, mut lh) = (inner.x.saturating_add(ox), 0u32);
        for (cid, cw, ch, cst) in line {
            let fw = if grow > 0 {
                cw.saturating_add(free.saturating_mul(cst.flex_grow) / grow)
            } else {
                cw
            };
            let slot = RectU32 { x: cx, y: cy, w: fw, h: ch };
            let _ = layout_node(ctx, cid, slot, cb, Some((fw, ch)), (zd.0, zd.1.saturating_add(1)));
            cx = cx.saturating_add(fw).saturating_add(st.col_gap).saturating_add(eg);
            lh = lh.max(ch);
        }
        cy = cy.saturating_add(lh).saturating_add(st.row_gap);
    }
}

pub(crate) fn layout_grid(
    ctx: &mut Ctx<'_>,
    pid: NodeId,
    st: &StyleV2,
    inner: RectU32,
    cb: RectU32,
    zd: (i32, usize),
) {
    let kids = ctx.doc.node(pid).map(|n| n.children.clone()).unwrap_or_default();
    let tracks = resolve_grid_tracks(&st.grid_cols, inner.w, st.col_gap);
    let cols = tracks.len().max(1);
    let (mut col, mut cy, mut rh) = (0usize, inner.y, 0u32);
    for cid in kids {
        let cst = ctx.style(cid).clone();
        if cst.display == DisplayV2::None { continue; }
        let span = (cst.grid_col_span as usize).max(1).min(cols);
        if col.saturating_add(span) > cols {
            cy = cy.saturating_add(rh).saturating_add(st.row_gap);
            col = 0;
            rh = 0;
        }
        let mut x = inner.x;
        for t in tracks.iter().take(col) {
            x = x.saturating_add(*t).saturating_add(st.col_gap);
        }
        let mut sw = st.col_gap.saturating_mul((span.saturating_sub(1)) as u32);
        for t in tracks.iter().skip(col).take(span) {
            sw = sw.saturating_add(*t);
        }
        let (_, ch) = measure_v2(ctx, cid, sw, zd.1.saturating_add(1));
        let slot = RectU32 { x, y: cy, w: sw, h: ch };
        let _ = layout_node(ctx, cid, slot, cb, Some((sw, ch)), (zd.0, zd.1.saturating_add(1)));
        rh = rh.max(ch);
        col = col.saturating_add(span);
    }
}

pub(crate) fn layout_table(
    ctx: &mut Ctx<'_>,
    tid: NodeId,
    inner: RectU32,
    cb: RectU32,
    zd: (i32, usize),
) {
    let grid: Vec<Vec<NodeId>> = collect_table_rows(ctx.doc, tid)
        .into_iter()
        .map(|r| collect_row_cells(ctx.doc, r))
        .collect();
    let mut col_w: Vec<u32> = Vec::new();
    for cells in &grid {
        for (ci, &cell) in cells.iter().enumerate() {
            let mw = measure_v2(ctx, cell, inner.w, zd.1.saturating_add(1)).0.max(40);
            if ci >= col_w.len() { col_w.resize(ci.saturating_add(1), 40); }
            if let Some(slot) = col_w.get_mut(ci) { *slot = (*slot).max(mw); }
        }
    }
    let total: u32 = col_w.iter().copied().sum();
    if total > inner.w && total > 0 {
        for w in &mut col_w { *w = (*w).saturating_mul(inner.w) / total; }
    }
    let mut cy = inner.y;
    for cells in grid {
        let mut rh = 24u32;
        for (ci, &cell) in cells.iter().enumerate() {
            let cw = col_w.get(ci).copied().unwrap_or(60);
            rh = rh.max(measure_v2(ctx, cell, cw, zd.1.saturating_add(1)).1);
        }
        let mut cx = inner.x;
        for (ci, &cell) in cells.iter().enumerate() {
            let cw = col_w.get(ci).copied().unwrap_or(60);
            let rect = RectU32 { x: cx, y: cy, w: cw, h: rh };
            let border = ColorRgba { r: 203, g: 213, b: 225, a: 255 };
            ctx.push_paint(zd.0, PaintCmd::StrokeRect { rect, color: border, radius: 0 });
            let _ = layout_node(ctx, cell, rect, cb, Some((cw, rh)), (zd.0, zd.1.saturating_add(1)));
            cx = cx.saturating_add(cw);
        }
        cy = cy.saturating_add(rh);
    }
}
