//! Flexbox, CSS Grid, and HTML Table layout solvers for the V2 layout engine.

use crate::css_cascade::{AlignV2, DisplayV2, FlexDirV2, JustifyV2, PositionV2, StyleV2};
use crate::css_grid_table::css_stack::{clip_signed_rect_to_u32, scale_color_opacity, FrameCtx};
use crate::css_grid_table::{layout_node, layout_out_of_flow, Ctx};
use crate::css_layout::{ColorRgba, PaintCmd, RectU32};
use crate::css_measure::{
    collect_flattened_children, collect_row_cells, collect_table_rows, measure_min_content_w,
    measure_v2, measure_v2_ex, place_grid_items, resolve_grid_row_heights_into,
    resolve_grid_tracks_intrinsic_into, span_track_width,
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
    flex_shrink: f32,
    min_w: u32,
    margin_left_auto: bool,
    margin_right_auto: bool,
}

fn pct_px(base: u32, pct: f32) -> u32 {
    ((f64::from(base) * f64::from(pct)) / 100.0).round().max(0.0) as u32
}

fn update_pct_opt(dst: &mut Option<u32>, pct_opt: Option<f32>, cur_pw: u32) -> bool {
    let Some(pct) = pct_opt else { return false };
    let val = pct_px(cur_pw, pct);
    if *dst == Some(val) {
        return false;
    }
    *dst = Some(val);
    true
}

fn rebase_subtree_pct_widths(ctx: &mut Ctx<'_>, item_id: NodeId, item_inner_w: u32) -> bool {
    let mut changed = false;
    let mut stack: Vec<(NodeId, u32, usize)> = Vec::new();
    for cid in composed_children(ctx.doc, item_id).into_iter().rev() {
        stack.push((cid, item_inner_w, 1));
    }
    while let Some((nid, cur_pw, depth)) = stack.pop() {
        if depth > 48 || ctx.doc.element(nid).is_none() {
            continue;
        }
        let next_pw = {
            let Some(st) = ctx.styles.get_mut(nid) else { continue };
            if st.display == DisplayV2::None
                || matches!(st.position, PositionV2::Absolute | PositionV2::Fixed)
            {
                continue;
            }
            if st.display == DisplayV2::Contents {
                cur_pw
            } else {
                changed |= update_pct_opt(&mut st.width, st.width_pct, cur_pw);
                changed |= update_pct_opt(&mut st.max_width, st.max_width_pct, cur_pw);
                changed |= update_pct_opt(&mut st.min_width, st.min_width_pct, cur_pw);
                changed |= update_pct_opt(&mut st.flex_basis, st.flex_basis_pct, cur_pw);
                let eff_w = st.max_width.map_or(st.width.unwrap_or(cur_pw), |mx| {
                    st.width.unwrap_or(cur_pw).min(mx)
                });
                eff_w.saturating_sub(st.padding[1]).saturating_sub(st.padding[3])
            }
        };
        if changed {
            if let Some(slot) = ctx.min_content_cache.get_mut(nid) {
                *slot = None;
            }
        }
        let next_d = depth.saturating_add(1);
        for cid in composed_children(ctx.doc, nid).into_iter().rev() {
            stack.push((cid, next_pw, next_d));
        }
    }
    changed
}

fn sum_unfrozen_shrink(line: &[FlexItem], frozen: &[bool]) -> f64 {
    let mut sum_s = 0.0f64;
    for (it, &is_frz) in line.iter().zip(frozen.iter()) {
        if !is_frz {
            sum_s += f64::from(it.flex_shrink) * f64::from(it.cw);
        }
    }
    sum_s
}

fn freeze_min_violations(
    line: &[FlexItem],
    rem_f: f64,
    inv_sum_s: f64,
    widths: &mut [u32],
    frozen: &mut [bool],
) -> bool {
    let mut any_clamped = false;
    for ((it, w), is_frz) in line.iter().zip(widths.iter_mut()).zip(frozen.iter_mut()) {
        if *is_frz {
            continue;
        }
        let s_i = f64::from(it.flex_shrink) * f64::from(it.cw);
        let target_f = f64::from(it.cw) - rem_f * (s_i * inv_sum_s);
        if target_f < f64::from(it.min_w) {
            *w = it.min_w;
            *is_frz = true;
            any_clamped = true;
        }
    }
    any_clamped
}

fn commit_shrink_step(
    line: &[FlexItem],
    rem_overflow: u32,
    inv_sum_s: f64,
    widths: &mut [u32],
    frozen: &mut [bool],
    cand: &mut [u32],
) -> bool {
    let last_unfrozen = frozen.iter().rposition(|&f| !f);
    let rem_f = f64::from(rem_overflow);
    let (mut s_cum, mut prev_shrunk, mut hit_floor) = (0.0f64, 0u32, false);
    for (idx, it) in line.iter().enumerate() {
        let cur_w = widths.get(idx).copied().unwrap_or(it.cw);
        if let Some(c_slot) = cand.get_mut(idx) {
            *c_slot = cur_w;
        }
        if frozen.get(idx).copied().unwrap_or(true) {
            continue;
        }
        s_cum += f64::from(it.flex_shrink) * f64::from(it.cw);
        let next_shrunk = if Some(idx) == last_unfrozen {
            rem_overflow
        } else {
            ((rem_f * (s_cum * inv_sum_s)).round() as u32).min(rem_overflow)
        };
        let shrink_i = next_shrunk.saturating_sub(prev_shrunk);
        prev_shrunk = next_shrunk;
        let new_w = it.cw.saturating_sub(shrink_i);
        if new_w < it.min_w {
            if let Some(w_slot) = widths.get_mut(idx) { *w_slot = it.min_w; }
            if let Some(f_slot) = frozen.get_mut(idx) { *f_slot = true; }
            hit_floor = true;
        } else if let Some(c_slot) = cand.get_mut(idx) {
            *c_slot = new_w;
        }
    }
    if hit_floor {
        return false;
    }
    widths.copy_from_slice(cand);
    true
}

#[derive(Default)]
struct FlexLineScratch {
    widths: Vec<u32>,
    eff_heights: Vec<u32>,
    frozen: Vec<bool>,
    cand: Vec<u32>,
}

fn resolve_line_widths(
    line: &[FlexItem],
    avail_w: u32,
    col_gap: u32,
    scratch: &mut FlexLineScratch,
) -> u32 {
    let cnt = line.len() as u32;
    let gaps = col_gap.saturating_mul(cnt.saturating_sub(1));
    let used_sum = line.iter().fold(0u32, |acc, it| acc.saturating_add(it.iw_item));
    let used = used_sum.saturating_add(gaps);
    scratch.widths.clear();
    scratch.widths.extend(line.iter().map(|it| it.cw));
    if used <= avail_w {
        let free = avail_w.saturating_sub(used);
        let grow_sum = line.iter().fold(0u32, |acc, it| acc.saturating_add(it.flex_grow));
        if grow_sum > 0 {
            for (w, it) in scratch.widths.iter_mut().zip(line.iter()) {
                let extra = free.saturating_mul(it.flex_grow).checked_div(grow_sum).unwrap_or(0);
                *w = w.saturating_add(extra);
            }
        }
        return free;
    }
    let margins_sum = line.iter().fold(0u32, |acc, it| acc.saturating_add(it.hm));
    let target_cw_sum = avail_w.saturating_sub(gaps).saturating_sub(margins_sum);
    scratch.frozen.clear();
    scratch.frozen.extend(line.iter().map(|it| it.flex_shrink <= 0.0 || it.cw <= it.min_w));
    scratch.cand.clear();
    scratch.cand.extend_from_slice(&scratch.widths);
    for _ in 0..line.len().saturating_add(1) {
        let cur_cw_sum = scratch.widths.iter().copied().fold(0u32, |acc, w| acc.saturating_add(w));
        if cur_cw_sum <= target_cw_sum {
            break;
        }
        let rem_overflow = cur_cw_sum.saturating_sub(target_cw_sum);
        let sum_s = sum_unfrozen_shrink(line, &scratch.frozen);
        if sum_s <= 0.0 {
            break;
        }
        let inv_sum_s = sum_s.recip();
        let rem_f = f64::from(rem_overflow);
        if freeze_min_violations(line, rem_f, inv_sum_s, &mut scratch.widths, &mut scratch.frozen) {
            continue;
        }
        if commit_shrink_step(
            line,
            rem_overflow,
            inv_sum_s,
            &mut scratch.widths,
            &mut scratch.frozen,
            &mut scratch.cand,
        ) {
            break;
        }
    }
    0
}

pub(crate) fn layout_flex(
    ctx: &mut Ctx<'_>,
    pid: NodeId,
    st: &StyleV2,
    inner: RectU32,
    cb: RectU32,
    frame: &FrameCtx,
) -> u32 {
    let kids = collect_flattened_children(ctx.doc, &ctx.styles, pid);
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
            let (
                cw_basis,
                hm,
                ch_mar,
                explicit_w,
                fit_content,
                flex_grow,
                flex_shrink,
                explicit_min_w,
                overflow_hidden,
                max_w,
                margin_left_auto,
                margin_right_auto,
            ) = {
                let cst = ctx.style(cid);
                let [mt, mr, mb, ml] = cst.margin;
                (
                    cst.flex_basis,
                    mr.saturating_add(ml),
                    mt.saturating_add(mb),
                    cst.width,
                    cst.fit_content,
                    cst.flex_grow,
                    cst.flex_shrink,
                    cst.min_width,
                    cst.overflow_hidden,
                    cst.max_width,
                    cst.margin_left_auto,
                    cst.margin_right_auto,
                )
            };
            let width_none = explicit_w.is_none();
            let min_w = if let Some(mn) = explicit_min_w {
                mn
            } else if overflow_hidden {
                0
            } else {
                let mut mw = measure_min_content_w(ctx, cid, child_frame.depth);
                if let Some(ew) = explicit_w {
                    mw = mw.min(ew);
                }
                if let Some(mx) = max_w {
                    mw = mw.min(mx);
                }
                mw
            };
            let (cw, ch) = measure_v2_ex(ctx, cid, inner.w, child_frame.depth, shrink_kids);
            let mut used_cw = cw_basis.unwrap_or(cw);
            if let Some(mx) = max_w { used_cw = used_cw.min(mx); }
            used_cw = used_cw.max(min_w);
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
                flex_shrink,
                min_w,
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
            let item_inner_w = {
                let ist = ctx.style(item.cid);
                fw.saturating_sub(ist.padding[1]).saturating_sub(ist.padding[3])
            };
            let _ = rebase_subtree_pct_widths(ctx, item.cid, item_inner_w);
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
    let mut scratch = FlexLineScratch::default();
    for (start, end) in line_ranges {
        let line = items.get(start..end).unwrap_or(&[]);
        let cnt = line.len() as u32;
        if cnt == 0 { continue; }
        if row_idx > 0 { cy = cy.saturating_add(st.row_gap); }
        let free = resolve_line_widths(line, inner.w, st.col_gap, &mut scratch);
        let (mut grow, mut auto_cnt, mut raw_lh) = (0u32, 0u32, 0u32);
        scratch.eff_heights.clear();
        for (item, &fw) in line.iter().zip(scratch.widths.iter()) {
            grow = grow.saturating_add(item.flex_grow);
            auto_cnt = auto_cnt
                .saturating_add(u32::from(item.margin_left_auto))
                .saturating_add(u32::from(item.margin_right_auto));
            let (item_inner_w, fixed_h, v_margin) = {
                let ist = ctx.style(item.cid);
                (
                    fw.saturating_sub(ist.padding[1]).saturating_sub(ist.padding[3]),
                    ist.height.is_some(),
                    ist.margin[0].saturating_add(ist.margin[2]),
                )
            };
            let rebased = rebase_subtree_pct_widths(ctx, item.cid, item_inner_w);
            let eff_ch = if !fixed_h && (fw != item.cw || rebased) {
                measure_v2_ex(ctx, item.cid, fw, child_frame.depth, true).1
            } else {
                item.ch
            };
            scratch.eff_heights.push(eff_ch);
            raw_lh = raw_lh.max(eff_ch.saturating_add(v_margin));
        }
        let line_h = if single_line { raw_lh.max(inner.h) } else { raw_lh };
        let auto_unit = if grow == 0 && auto_cnt > 0 {
            free.checked_div(auto_cnt).unwrap_or(0)
        } else {
            0
        };
        let (ox, eg) = if grow > 0 || auto_cnt > 0 || free == 0 {
            (0, 0)
        } else {
            match st.justify {
                JustifyV2::Center => (free / 2, 0),
                JustifyV2::End => (free, 0),
                JustifyV2::SpaceBetween if cnt > 1 => (
                    0,
                    free.checked_div(cnt.saturating_sub(1)).unwrap_or(0),
                ),
                JustifyV2::SpaceAround => (
                    free.checked_div(cnt.saturating_mul(2)).unwrap_or(0),
                    free.checked_div(cnt).unwrap_or(0),
                ),
                _ => (0, 0),
            }
        };
        let mut cx = inner.x.saturating_add(ox);
        let mut actual_lh = line_h;
        for ((item, &fw), &eff_ch) in line
            .iter()
            .zip(scratch.widths.iter())
            .zip(scratch.eff_heights.iter())
        {
            let ml_auto = if item.margin_left_auto { auto_unit } else { 0 };
            let mr_auto = if item.margin_right_auto { auto_unit } else { 0 };
            let eff_ch_m = item.ch_m.saturating_sub(item.ch).saturating_add(eff_ch);
            let y_off = match st.align {
                AlignV2::Center => line_h.saturating_sub(eff_ch_m) / 2,
                AlignV2::End => line_h.saturating_sub(eff_ch_m),
                _ => 0,
            };
            let slot = RectU32 {
                x: cx.saturating_add(ml_auto),
                y: cy.saturating_add(y_off),
                w: fw,
                h: eff_ch,
            };
            let used_h = layout_node(ctx, item.cid, slot, cb, Some((fw, eff_ch)), &child_frame);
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
    let kids = collect_flattened_children(ctx.doc, &ctx.styles, pid);
    let mut flow_kids = Vec::with_capacity(kids.len());
    for cid in kids {
        let (display, position) = {
            let cst = ctx.style(cid);
            (cst.display, cst.position)
        };
        if display == DisplayV2::None { continue; }
        if matches!(position, PositionV2::Absolute | PositionV2::Fixed) {
            layout_out_of_flow(ctx, cid, inner, cb, frame);
            continue;
        }
        flow_kids.push(cid);
    }
    let placement = place_grid_items(ctx, st, &flow_kids);
    let mut tracks = Vec::new();
    resolve_grid_tracks_intrinsic_into(ctx, st, &placement, inner.w, frame.depth, &mut tracks);
    let child_frame = frame.next_depth();
    let mut item_sizes = Vec::with_capacity(placement.items.len());
    let mut item_heights = Vec::with_capacity(placement.items.len());
    for item in &placement.items {
        let sw = span_track_width(&tracks, item.col, item.col_span, st.col_gap);
        let (_, ch) = measure_v2(ctx, item.cid, sw, child_frame.depth);
        let cst = ctx.style(item.cid);
        let mh = ch.saturating_add(cst.margin[0]).saturating_add(cst.margin[2]);
        item_sizes.push((sw, ch));
        item_heights.push(mh);
    }
    let mut row_heights = Vec::new();
    resolve_grid_row_heights_into(st, &placement, &item_heights, &mut row_heights);
    let mut col_x = Vec::with_capacity(tracks.len());
    let mut cx = inner.x;
    for &tw in &tracks {
        col_x.push(cx);
        cx = cx.saturating_add(tw).saturating_add(st.col_gap);
    }
    let mut row_y = Vec::with_capacity(row_heights.len());
    let mut cy = inner.y;
    for &rh in &row_heights {
        row_y.push(cy);
        cy = cy.saturating_add(rh).saturating_add(st.row_gap);
    }
    for (idx, item) in placement.items.iter().enumerate() {
        let (sw, ch) = item_sizes.get(idx).copied().unwrap_or((0, 0));
        let x = col_x.get(item.col).copied().unwrap_or(inner.x);
        let y = row_y.get(item.row).copied().unwrap_or(inner.y);
        let span_h = span_track_width(&row_heights, item.row, item.row_span, st.row_gap);
        let slot = RectU32 { x, y, w: sw, h: span_h.max(ch) };
        let _ = layout_node(ctx, item.cid, slot, cb, Some((sw, ch)), &child_frame);
    }
    let row_gaps = st.row_gap.saturating_mul(row_heights.len().saturating_sub(1) as u32);
    row_heights.iter().copied().sum::<u32>().saturating_add(row_gaps)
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
            let mw = measure_v2(ctx, cell, inner.w, child_frame.depth).0;
            if ci >= col_w.len() { col_w.resize(ci.saturating_add(1), 0); }
            if let Some(slot) = col_w.get_mut(ci) { *slot = (*slot).max(mw); }
        }
    }
    let total: u32 = col_w.iter().copied().sum();
    let (tbl_has_w, tbl_border, tbl_vis_hidden) = {
        let tbl_st = ctx.style(tid);
        (tbl_st.width.is_some(), tbl_st.border_color, tbl_st.visibility_hidden)
    };
    if total > inner.w && total > 0 {
        for w in &mut col_w { *w = (*w).saturating_mul(inner.w).checked_div(total).unwrap_or(0); }
    } else if tbl_has_w && total < inner.w {
        if total > 0 {
            for w in &mut col_w { *w = (*w).saturating_mul(inner.w).checked_div(total).unwrap_or(0); }
        } else if !col_w.is_empty() {
            let eq = inner.w.checked_div(col_w.len() as u32).unwrap_or(0);
            for w in &mut col_w { *w = eq; }
        }
    }
    let has_html_border = ctx
        .doc
        .get_attr(tid, "border")
        .is_some_and(|b| !b.trim().is_empty() && b.trim() != "0");
    let mut cy = inner.y;
    for cells in grid {
        let mut rh = 24u32;
        for (ci, &cell) in cells.iter().enumerate() {
            let cw = col_w.get(ci).copied().unwrap_or(0);
            rh = rh.max(measure_v2(ctx, cell, cw, child_frame.depth).1);
        }
        let mut cx = inner.x;
        let mut actual_rh = rh;
        for (ci, &cell) in cells.iter().enumerate() {
            let cw = col_w.get(ci).copied().unwrap_or(0);
            let rect = RectU32 { x: cx, y: cy, w: cw, h: rh };
            let cst = ctx.style(cell);
            let is_dark = u16::from(cst.color.r) + u16::from(cst.color.g) + u16::from(cst.color.b) > 380;
            let border_opt = cst.border_color.or(tbl_border).or_else(|| {
                if has_html_border {
                    Some(if is_dark {
                        ColorRgba { r: 38, g: 50, b: 82, a: 255 }
                    } else {
                        ColorRgba { r: 203, g: 213, b: 225, a: 255 }
                    })
                } else {
                    None
                }
            });
            let cell_opacity = frame.eff_opacity * cst.opacity;
            if !tbl_vis_hidden && !cst.visibility_hidden {
                if let Some(border) = border_opt {
                    if let Some(sr) = clip_signed_rect_to_u32(
                        (cx as i32).saturating_add(frame.tx),
                        (cy as i32).saturating_add(frame.ty),
                        cw,
                        rh,
                    ) {
                        if let Some(scaled_b) = scale_color_opacity(border, cell_opacity) {
                            ctx.push_paint(
                                &border_path,
                                frame.clip,
                                frame.ellipsis,
                                PaintCmd::StrokeRect { rect: sr, color: scaled_b, radius: 0 },
                            );
                        }
                    }
                }
            }
            let used_h = layout_node(ctx, cell, rect, cb, Some((cw, rh)), &child_frame);
            actual_rh = actual_rh.max(used_h);
            cx = cx.saturating_add(cw);
        }
        cy = cy.saturating_add(actual_rh);
    }
    cy.saturating_sub(inner.y)
}
