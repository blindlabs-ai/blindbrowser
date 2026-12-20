//! CSS 2.1 Section 17.2.1 Table Layout (anonymous row/cell wrapping, colspan/rowspan, border-box).

use crate::css_cascade::{BoxSizingV2, DisplayV2, PositionV2, StyleV2};
use crate::css_measure::{cell_box_colspan, collect_table_structure, TableCellBox};
use crate::html_dom::NodeId;

use super::block::compute_block_layout;
use super::types::{
    apply_min_max_opt, resolve_border, resolve_padding, resolve_style_dims, AvailableSpace,
    LayoutInput, LayoutOutput, PendingOof, Point, Rect, RequestedAxis, RunMode, Size, SizingMode,
    SolverCtx,
};
use super::{compute_layout_depth, shift_pending_oof};

struct CellPlacement {
    cell: TableCellBox,
    col: usize,
    colspan: usize,
    rowspan: usize,
}

fn cell_rowspan(ctx: &SolverCtx<'_>, cell: &TableCellBox) -> usize {
    match cell {
        TableCellBox::Element(cid) => ctx
            .doc
            .get_attr(*cid, "rowspan")
            .and_then(|s| s.trim().parse::<usize>().ok())
            .filter(|&n| n >= 1)
            .unwrap_or(1)
            .min(64),
        TableCellBox::Anon(_) => 1,
    }
}

fn measure_anon_nodes(
    ctx: &mut SolverCtx<'_>,
    nodes: &[NodeId],
    avail_w: AvailableSpace,
    depth: usize,
) -> Size<f32> {
    let mut w = 0.0f32;
    let mut h = 0.0f32;
    for &nid in nodes {
        let out = compute_layout_depth(
            ctx,
            nid,
            LayoutInput::measure(
                Size { width: None, height: None },
                Size { width: avail_w.into_option(), height: None },
                Size { width: avail_w, height: AvailableSpace::MaxContent },
            ),
            depth + 1,
        );
        w = w.max(out.size.width);
        h += out.size.height;
    }
    Size { width: w, height: h }
}

fn layout_anon_nodes(
    ctx: &mut SolverCtx<'_>,
    parent_cb: NodeId,
    nodes: &[NodeId],
    origin: Point<f32>,
    cell_w: f32,
    depth: usize,
) {
    let mut cy = origin.y;
    for &nid in nodes {
        let cst = ctx.style(nid);
        if matches!(cst.position, PositionV2::Absolute | PositionV2::Fixed) {
            ctx.pending_oof.push(PendingOof {
                node_id: nid,
                static_pos: Point { x: origin.x, y: cy },
                is_fixed: cst.position == PositionV2::Fixed,
            });
            continue;
        }
        let m_out = compute_layout_depth(
            ctx,
            nid,
            LayoutInput::measure(
                Size { width: None, height: None },
                Size { width: Some(cell_w), height: None },
                Size {
                    width: AvailableSpace::Definite(cell_w),
                    height: AvailableSpace::MaxContent,
                },
            ),
            depth + 1,
        );
        let c_oof_start = ctx.pending_oof.len();
        let _ = compute_layout_depth(
            ctx,
            nid,
            LayoutInput::layout(
                Size { width: Some(m_out.size.width), height: Some(m_out.size.height) },
                Size { width: Some(cell_w), height: None },
                Size {
                    width: AvailableSpace::Definite(cell_w),
                    height: AvailableSpace::MaxContent,
                },
            ),
            depth + 1,
        );
        shift_pending_oof(ctx, c_oof_start, origin.x, cy);
        if let Some(slot) = ctx.layouts.get_mut(nid) {
            slot.location = Point { x: origin.x, y: cy };
            slot.cb_node = parent_cb;
        }
        cy += m_out.size.height;
    }
}

/// CSS 2.1 Section 17.2.1: true when a non-table container has at least one
/// in-flow table-internal child that requires anonymous table box synthesis.
pub(crate) fn has_table_internal_child(ctx: &mut SolverCtx<'_>, id: NodeId) -> bool {
    if !matches!(ctx.children_cache.get(id), Some(Some(_))) {
        let _ = ctx.composed_children(id);
    }
    let Some(Some(kids)) = ctx.children_cache.get(id) else {
        return false;
    };
    kids.iter().copied().any(|cid| {
        if ctx.doc.element(cid).is_none() {
            return false;
        }
        let Some(cst) = ctx.styles.get(cid) else {
            return false;
        };
        if matches!(cst.position, PositionV2::Absolute | PositionV2::Fixed) {
            return false;
        }
        matches!(
            cst.display,
            DisplayV2::TableHeaderGroup
                | DisplayV2::TableRowGroup
                | DisplayV2::TableFooterGroup
                | DisplayV2::TableRow
                | DisplayV2::TableCell
        )
    })
}

pub(crate) fn compute_table_layout(
    ctx: &mut SolverCtx<'_>,
    id: NodeId,
    st: &StyleV2,
    input: LayoutInput,
    padding: Rect<f32>,
    border: Rect<f32>,
    depth: usize,
) -> LayoutOutput {
    let pb = Size {
        width: padding.sum_h() + border.sum_h(),
        height: padding.sum_v() + border.sum_v(),
    };
    let pb_l = border.left + padding.left;
    let pb_t = border.top + padding.top;
    let tbl = collect_table_structure(ctx.doc, ctx.styles, id);

    if input.run_mode == RunMode::PerformLayout {
        for &oof in &tbl.out_of_flow {
            let cst = ctx.style(oof);
            ctx.pending_oof.push(PendingOof {
                node_id: oof,
                static_pos: Point { x: pb_l, y: pb_t },
                is_fixed: cst.position == PositionV2::Fixed,
            });
        }
    }

    if tbl.rows.is_empty() && tbl.captions.is_empty() {
        let w = input.known_dimensions.width.unwrap_or(pb.width);
        let h = input.known_dimensions.height.unwrap_or(pb.height);
        return LayoutOutput {
            size: Size { width: w, height: h },
            content_size: Size { width: w, height: h },
            ..LayoutOutput::default()
        };
    }

    let col_gap = st.col_gap as f32;
    let row_gap = st.row_gap as f32;
    let avail_inner_w = match input.known_dimensions.width {
        Some(w) => AvailableSpace::Definite((w - pb.width).max(0.0)),
        None => input.available_space.width.map_definite(|w| (w - pb.width).max(0.0)),
    };

    let mut row_placements: Vec<Vec<CellPlacement>> = Vec::with_capacity(tbl.rows.len());
    let mut occupied: Vec<Vec<bool>> = vec![Vec::new(); tbl.rows.len()];
    let mut num_cols = 0usize;

    for (r_idx, row) in tbl.rows.iter().enumerate() {
        let mut col_cur = 0usize;
        let mut row_cells = Vec::with_capacity(row.cells.len());
        for cell in &row.cells {
            while occupied[r_idx].get(col_cur).copied().unwrap_or(false) {
                col_cur += 1;
            }
            let cspan = cell_box_colspan(ctx.doc, cell);
            let rspan = cell_rowspan(ctx, cell).min(tbl.rows.len().saturating_sub(r_idx)).max(1);
            for rr in r_idx..r_idx + rspan {
                if occupied[rr].len() < col_cur + cspan {
                    occupied[rr].resize(col_cur + cspan, false);
                }
                for cc in col_cur..col_cur + cspan {
                    occupied[rr][cc] = true;
                }
            }
            num_cols = num_cols.max(col_cur + cspan);
            row_cells.push(CellPlacement {
                cell: cell.clone(),
                col: col_cur,
                colspan: cspan,
                rowspan: rspan,
            });
            col_cur += cspan;
        }
        row_placements.push(row_cells);
    }

    let mut col_min = vec![0.0f32; num_cols];
    let mut col_max = vec![0.0f32; num_cols];
    let mut col_fixed = vec![false; num_cols];

    for row in &row_placements {
        for cp in row {
            if cp.colspan != 1 {
                continue;
            }
            let (mn, mx, is_fixed) = measure_cell_widths(ctx, &cp.cell, avail_inner_w.into_option(), depth);
            col_min[cp.col] = col_min[cp.col].max(mn);
            col_max[cp.col] = col_max[cp.col].max(mx);
            if is_fixed {
                col_fixed[cp.col] = true;
            }
        }
    }

    for row in &row_placements {
        for cp in row {
            if cp.colspan <= 1 {
                continue;
            }
            let (mn, mx, _) = measure_cell_widths(ctx, &cp.cell, avail_inner_w.into_option(), depth);
            let gaps = (cp.colspan.saturating_sub(1) as f32) * col_gap;
            distribute_span(&mut col_min[cp.col..cp.col + cp.colspan], &col_fixed[cp.col..cp.col + cp.colspan], (mn - gaps).max(0.0));
            distribute_span(&mut col_max[cp.col..cp.col + cp.colspan], &col_fixed[cp.col..cp.col + cp.colspan], (mx - gaps).max(0.0));
        }
    }

    for c in 0..num_cols {
        if col_max[c] < col_min[c] {
            col_max[c] = col_min[c];
        }
    }

    let total_col_gaps = num_cols.saturating_sub(1) as f32 * col_gap;
    let sum_min: f32 = col_min.iter().sum();
    let sum_max: f32 = col_max.iter().sum();

    let mut col_w = col_max.clone();
    let target_inner_w = input.known_dimensions.width.map(|w| (w - pb.width).max(0.0));
    if let Some(tw) = target_inner_w {
        let avail_for_cols = (tw - total_col_gaps).max(0.0);
        if sum_max < avail_for_cols {
            let extra = avail_for_cols - sum_max;
            let weights: Vec<f32> = col_max.iter().map(|&v| v.max(1.0)).collect();
            distribute_weighted(&mut col_w, &weights, &col_fixed, extra);
        } else if sum_min >= avail_for_cols {
            col_w = col_min.clone();
        } else {
            let slack = (avail_for_cols - sum_min).max(0.0);
            let range = (sum_max - sum_min).max(1.0);
            for c in 0..num_cols {
                col_w[c] = col_min[c] + slack * ((col_max[c] - col_min[c]) / range);
            }
        }
    } else if let AvailableSpace::Definite(aw) = avail_inner_w {
        let avail_for_cols = (aw - total_col_gaps).max(0.0);
        if sum_max > avail_for_cols {
            if sum_min >= avail_for_cols {
                col_w = col_min.clone();
            } else {
                let slack = (avail_for_cols - sum_min).max(0.0);
                let range = (sum_max - sum_min).max(1.0);
                for c in 0..num_cols {
                    col_w[c] = col_min[c] + slack * ((col_max[c] - col_min[c]) / range);
                }
            }
        }
    } else if avail_inner_w == AvailableSpace::MinContent {
        col_w = col_min.clone();
    }

    let mut col_x = vec![0.0f32; num_cols];
    let mut cx = 0.0f32;
    for c in 0..num_cols {
        col_x[c] = cx;
        cx += col_w[c] + col_gap;
    }
    let grid_w = if num_cols == 0 {
        0.0
    } else {
        col_w.iter().sum::<f32>() + total_col_gaps
    };

    let mut cur_y = pb_t;
    let table_inner_w = target_inner_w.unwrap_or(grid_w);

    for &cap_id in &tbl.captions {
        let m_in = LayoutInput::measure(
            Size { width: Some(table_inner_w), height: None },
            Size { width: Some(table_inner_w), height: None },
            Size {
                width: AvailableSpace::Definite(table_inner_w),
                height: AvailableSpace::MaxContent,
            },
        );
        let m_out = compute_layout_depth(ctx, cap_id, m_in, depth + 1);
        if input.run_mode == RunMode::PerformLayout {
            let c_oof_start = ctx.pending_oof.len();
            let l_in = LayoutInput::layout(
                Size { width: Some(m_out.size.width), height: Some(m_out.size.height) },
                Size { width: Some(table_inner_w), height: None },
                Size {
                    width: AvailableSpace::Definite(table_inner_w),
                    height: AvailableSpace::MaxContent,
                },
            );
            let _ = compute_layout_depth(ctx, cap_id, l_in, depth + 1);
            shift_pending_oof(ctx, c_oof_start, pb_l, cur_y);
            if let Some(slot) = ctx.layouts.get_mut(cap_id) {
                slot.location = Point { x: pb_l, y: cur_y };
                slot.cb_node = id;
            }
        }
        cur_y += m_out.size.height;
    }

    let mut row_heights = vec![0.0f32; tbl.rows.len()];
    for (r_idx, row) in row_placements.iter().enumerate() {
        let mut rh = tbl.rows[r_idx]
            .row_node
            .and_then(|rid| ctx.style(rid).height.map(|h| h as f32))
            .unwrap_or(0.0);
        for cp in row {
            let cw: f32 = col_w[cp.col..cp.col + cp.colspan].iter().sum::<f32>()
                + (cp.colspan.saturating_sub(1) as f32) * col_gap;
            let ch = match &cp.cell {
                TableCellBox::Element(cid) => {
                    let m_in = LayoutInput::measure(
                        Size { width: Some(cw), height: None },
                        Size { width: Some(cw), height: None },
                        Size {
                            width: AvailableSpace::Definite(cw),
                            height: AvailableSpace::MaxContent,
                        },
                    );
                    compute_layout_depth(ctx, *cid, m_in, depth + 1).size.height
                }
                TableCellBox::Anon(nodes) => {
                    measure_anon_nodes(ctx, nodes, AvailableSpace::Definite(cw), depth).height
                }
            };
            if cp.rowspan == 1 {
                rh = rh.max(ch);
            }
        }
        row_heights[r_idx] = rh;
    }

    for (r_idx, row) in row_placements.iter().enumerate() {
        for cp in row {
            if cp.rowspan <= 1 {
                continue;
            }
            let cw: f32 = col_w[cp.col..cp.col + cp.colspan].iter().sum::<f32>()
                + (cp.colspan.saturating_sub(1) as f32) * col_gap;
            let ch = match &cp.cell {
                TableCellBox::Element(cid) => {
                    let m_in = LayoutInput::measure(
                        Size { width: Some(cw), height: None },
                        Size { width: Some(cw), height: None },
                        Size {
                            width: AvailableSpace::Definite(cw),
                            height: AvailableSpace::MaxContent,
                        },
                    );
                    compute_layout_depth(ctx, *cid, m_in, depth + 1).size.height
                }
                TableCellBox::Anon(nodes) => {
                    measure_anon_nodes(ctx, nodes, AvailableSpace::Definite(cw), depth).height
                }
            };
            let span_gaps = (cp.rowspan.saturating_sub(1) as f32) * row_gap;
            let cur_sum: f32 = row_heights[r_idx..r_idx + cp.rowspan].iter().sum();
            let extra = (ch - span_gaps - cur_sum).max(0.0);
            if extra > 0.0 {
                let each = extra / cp.rowspan as f32;
                for r in &mut row_heights[r_idx..r_idx + cp.rowspan] {
                    *r += each;
                }
            }
        }
    }

    if input.run_mode == RunMode::PerformLayout {
        for (r_idx, row) in row_placements.iter().enumerate() {
            let rh = row_heights[r_idx];
            let row_node = tbl.rows[r_idx].row_node;
            let (cell_cb, cell_origin_x, cell_origin_y) = if let Some(rid) = row_node {
                if let Some(slot) = ctx.layouts.get_mut(rid) {
                    slot.location = Point { x: pb_l, y: cur_y };
                    slot.size = Size { width: table_inner_w, height: rh };
                    slot.content_size = slot.size;
                    slot.cb_node = id;
                    slot.placed = true;
                }
                (rid, 0.0, 0.0)
            } else {
                (id, pb_l, cur_y)
            };

            for cp in row {
                let cw: f32 = col_w[cp.col..cp.col + cp.colspan].iter().sum::<f32>()
                    + (cp.colspan.saturating_sub(1) as f32) * col_gap;
                let span_rh: f32 = row_heights[r_idx..r_idx + cp.rowspan].iter().sum::<f32>()
                    + (cp.rowspan.saturating_sub(1) as f32) * row_gap;
                let cell_x = cell_origin_x + col_x[cp.col];
                let cell_y = cell_origin_y;
                match &cp.cell {
                    TableCellBox::Element(cid) => {
                        let cst = ctx.style(*cid).clone();
                        let c_pad = resolve_padding(&cst, Some(cw));
                        let c_bdr = resolve_border(&cst);
                        let c_oof_start = ctx.pending_oof.len();
                        let l_in = LayoutInput {
                            run_mode: RunMode::PerformLayout,
                            sizing_mode: SizingMode::InherentSize,
                            axis: RequestedAxis::Both,
                            known_dimensions: Size { width: Some(cw), height: Some(span_rh) },
                            parent_size: Size { width: Some(cw), height: Some(span_rh) },
                            available_space: Size {
                                width: AvailableSpace::Definite(cw),
                                height: AvailableSpace::Definite(span_rh),
                            },
                            vertical_margins_are_collapsible: (false, false),
                            definite_height: false,
                        };
                        let _ = compute_layout_depth(ctx, *cid, l_in, depth + 1);
                        let _ = (c_pad, c_bdr);
                        shift_pending_oof(ctx, c_oof_start, cell_x, cell_y);
                        if let Some(slot) = ctx.layouts.get_mut(*cid) {
                            slot.location = Point { x: cell_x, y: cell_y };
                            slot.cb_node = cell_cb;
                        }
                    }
                    TableCellBox::Anon(nodes) => {
                        layout_anon_nodes(
                            ctx,
                            cell_cb,
                            nodes,
                            Point { x: cell_x, y: cell_y },
                            cw,
                            depth,
                        );
                    }
                }
            }
            cur_y += rh + if r_idx + 1 < row_placements.len() { row_gap } else { 0.0 };
        }
    } else {
        for (r_idx, &rh) in row_heights.iter().enumerate() {
            cur_y += rh + if r_idx + 1 < row_heights.len() { row_gap } else { 0.0 };
        }
    }

    let _ = compute_block_layout;
    let total_h = (cur_y - pb_t).max(0.0) + pb.height;
    let final_w = input.known_dimensions.width.unwrap_or(grid_w + pb.width);
    let final_h = input.known_dimensions.height.unwrap_or(total_h);
    LayoutOutput {
        size: Size { width: final_w, height: final_h },
        content_size: Size { width: grid_w + pb.width, height: total_h },
        ..LayoutOutput::default()
    }
}

fn measure_cell_widths(
    ctx: &mut SolverCtx<'_>,
    cell: &TableCellBox,
    table_avail_w: Option<f32>,
    depth: usize,
) -> (f32, f32, bool) {
    match cell {
        TableCellBox::Element(cid) => {
            let cst = ctx.style(*cid).clone();
            let c_pad = resolve_padding(&cst, table_avail_w);
            let c_bdr = resolve_border(&cst);
            let c_pb = Size {
                width: c_pad.sum_h() + c_bdr.sum_h(),
                height: c_pad.sum_v() + c_bdr.sum_v(),
            };
            let (c_sk, c_min, c_max) =
                resolve_style_dims(&cst, Size { width: table_avail_w, height: None }, c_pb);
            let min_out = compute_layout_depth(
                ctx,
                *cid,
                LayoutInput::measure(
                    Size { width: None, height: None },
                    Size { width: table_avail_w, height: None },
                    Size { width: AvailableSpace::MinContent, height: AvailableSpace::MaxContent },
                ),
                depth + 1,
            );
            let max_out = compute_layout_depth(
                ctx,
                *cid,
                LayoutInput::measure(
                    Size { width: None, height: None },
                    Size { width: table_avail_w, height: None },
                    Size { width: AvailableSpace::MaxContent, height: AvailableSpace::MaxContent },
                ),
                depth + 1,
            );
            let _ = BoxSizingV2::BorderBox;
            let mn = apply_min_max_opt(min_out.size.width, c_min.width, c_max.width).max(c_pb.width);
            let (mx, is_fixed) = if let Some(ew) = c_sk.width {
                let w = apply_min_max_opt(ew, c_min.width, c_max.width).max(mn);
                (w, true)
            } else {
                let w = apply_min_max_opt(max_out.size.width, c_min.width, c_max.width).max(mn);
                (w, false)
            };
            (mn, mx, is_fixed)
        }
        TableCellBox::Anon(nodes) => {
            let mn = measure_anon_nodes(ctx, nodes, AvailableSpace::MinContent, depth).width;
            let mx = measure_anon_nodes(ctx, nodes, AvailableSpace::MaxContent, depth).width;
            (mn, mx.max(mn), false)
        }
    }
}

fn distribute_span(cols: &mut [f32], fixed: &[bool], target: f32) {
    let cur: f32 = cols.iter().sum();
    let extra = (target - cur).max(0.0);
    if extra <= 0.0 || cols.is_empty() {
        return;
    }
    let mut flex: Vec<usize> = (0..cols.len()).filter(|&i| !fixed.get(i).copied().unwrap_or(false)).collect();
    if flex.is_empty() {
        flex.extend(0..cols.len());
    }
    let each = extra / flex.len() as f32;
    for i in flex {
        cols[i] += each;
    }
}

fn distribute_weighted(cols: &mut [f32], weights: &[f32], fixed: &[bool], extra: f32) {
    if extra <= 0.0 || cols.is_empty() {
        return;
    }
    let mut flex: Vec<usize> = (0..cols.len()).filter(|&i| !fixed.get(i).copied().unwrap_or(false)).collect();
    if flex.is_empty() {
        flex.extend(0..cols.len());
    }
    let w_sum: f32 = flex.iter().map(|&i| weights.get(i).copied().unwrap_or(0.0)).sum();
    for &i in &flex {
        let share = if w_sum > 0.0 {
            extra * (weights[i] / w_sum)
        } else {
            extra / flex.len() as f32
        };
        cols[i] += share;
    }
}
