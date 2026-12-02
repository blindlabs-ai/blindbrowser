//! Intrinsic box measurement, grid track resolution, and style tree builder.

pub use crate::css_text::{
    char_advance_v2, text_width_px, wrap_text_lines, wrap_text_lines_pre, wrap_text_lines_styled,
};

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use crate::css_cascade::{
    compute_style_v2_full_indexed, is_closed_details_child, parse_stylesheet_v2, AlignV2,
    CssRuleV2, DisplayV2, FlexDirV2, GridAxisPlace, GridLine, GridTrack, MediaEnv, PositionV2,
    RuleIndex, StyleV2,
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

#[derive(Clone, Copy, Debug)]
pub(crate) struct PlacedGridItem {
    pub(crate) cid: NodeId,
    pub(crate) row: usize,
    pub(crate) row_span: usize,
    pub(crate) col: usize,
    pub(crate) col_span: usize,
}

pub(crate) struct GridPlacement {
    pub(crate) cols: usize,
    pub(crate) rows: usize,
    pub(crate) items: Vec<PlacedGridItem>,
}

fn resolve_grid_line(line: GridLine, explicit_tracks: usize) -> Option<usize> {
    match line {
        GridLine::Line(n) if n > 0 => Some((n - 1) as usize),
        GridLine::Line(n) if n < 0 => {
            Some((explicit_tracks as isize + 1 + n as isize).max(0) as usize)
        }
        _ => None,
    }
}

fn resolve_axis_place(place: GridAxisPlace, explicit_tracks: usize) -> (Option<usize>, usize) {
    match (place.start, place.end) {
        (GridLine::Line(_), GridLine::Line(_)) => {
            let s = resolve_grid_line(place.start, explicit_tracks).unwrap_or(0);
            let e = resolve_grid_line(place.end, explicit_tracks).unwrap_or(s.saturating_add(1));
            let (lo, hi) = if s <= e { (s, e) } else { (e, s) };
            (Some(lo), hi.saturating_sub(lo).max(1))
        }
        (GridLine::Line(_), GridLine::Span(sp)) => {
            let s = resolve_grid_line(place.start, explicit_tracks).unwrap_or(0);
            (Some(s), (sp as usize).max(1))
        }
        (GridLine::Line(_), GridLine::Auto) => {
            let s = resolve_grid_line(place.start, explicit_tracks).unwrap_or(0);
            (Some(s), 1)
        }
        (GridLine::Span(sp), GridLine::Line(_)) => {
            let e = resolve_grid_line(place.end, explicit_tracks).unwrap_or(1);
            let span = (sp as usize).max(1);
            (Some(e.saturating_sub(span)), span)
        }
        (GridLine::Auto, GridLine::Line(_)) => {
            let e = resolve_grid_line(place.end, explicit_tracks).unwrap_or(1);
            (Some(e.saturating_sub(1)), 1)
        }
        (GridLine::Span(sp), GridLine::Auto) | (GridLine::Auto, GridLine::Span(sp)) => {
            (None, (sp as usize).max(1))
        }
        _ => (None, 1),
    }
}

#[inline]
fn grid_row_mask(c: usize, cs: usize) -> u64 {
    if c >= 64 || cs == 0 {
        return 0;
    }
    let span = cs.min(64 - c);
    if span == 64 {
        u64::MAX
    } else {
        ((1u64 << span) - 1) << c
    }
}

fn grid_cells_free(occ: &[u64], r: usize, c: usize, rs: usize, cs: usize) -> bool {
    let mask = grid_row_mask(c, cs);
    for rr in r..r.saturating_add(rs) {
        if (occ.get(rr).copied().unwrap_or(0) & mask) != 0 {
            return false;
        }
    }
    true
}

fn grid_cells_mark(occ: &mut [u64], r: usize, c: usize, rs: usize, cs: usize) {
    let mask = grid_row_mask(c, cs);
    let end = r.saturating_add(rs).min(occ.len());
    if let Some(win) = occ.get_mut(r..end) {
        for slot in win.iter_mut() {
            *slot |= mask;
        }
    }
}

pub(crate) fn place_grid_items(ctx: &Ctx<'_>, st: &StyleV2, kids: &[NodeId]) -> GridPlacement {
    const MAX_GRID_COLS: usize = 64;
    let areas = st.grid_areas.as_deref().unwrap_or(&[]);
    let area_cols = areas.iter().map(|a| a.col_end).max().unwrap_or(0);
    let area_rows = areas.iter().map(|a| a.row_end).max().unwrap_or(0);
    let exp_cols = st.grid_cols.len().max(area_cols).max(1).min(MAX_GRID_COLS);
    let exp_rows = st.grid_rows.len().max(area_rows);

    let mut specs: Vec<(NodeId, Option<usize>, usize, Option<usize>, usize)> =
        Vec::with_capacity(kids.len());
    let mut cols = exp_cols;
    for &cid in kids {
        let cst = ctx.style(cid);
        let area_hit = cst
            .grid_area
            .as_deref()
            .and_then(|name| areas.iter().find(|a| a.name == name));
        let (mut r_opt, mut r_span) = if cst.grid_row == GridAxisPlace::default() {
            area_hit.map_or((None, 1), |a| (Some(a.row_start), a.row_end.saturating_sub(a.row_start).max(1)))
        } else {
            resolve_axis_place(cst.grid_row, exp_rows.max(1))
        };
        let (mut c_opt, mut c_span) = if cst.grid_col == GridAxisPlace::default() {
            if let Some(a) = area_hit {
                (Some(a.col_start), a.col_end.saturating_sub(a.col_start).max(1))
            } else if cst.grid_col_span > 1 {
                (None, cst.grid_col_span as usize)
            } else {
                (None, 1)
            }
        } else {
            resolve_axis_place(cst.grid_col, exp_cols)
        };
        if let Some(c) = c_opt {
            let capped_c = c.min(MAX_GRID_COLS.saturating_sub(1));
            c_opt = Some(capped_c);
            c_span = c_span.min(MAX_GRID_COLS.saturating_sub(capped_c)).max(1);
            cols = cols.max(capped_c.saturating_add(c_span)).min(MAX_GRID_COLS);
        }
        if let Some(r) = r_opt {
            r_opt = Some(r.min(4095));
            r_span = r_span.min(64).max(1);
        }
        specs.push((cid, r_opt, r_span, c_opt, c_span));
    }

    let mut placed: Vec<Option<PlacedGridItem>> = vec![None; specs.len()];
    let mut occ: Vec<u64> = Vec::new();

    for (idx, &(cid, r_opt, r_span, c_opt, c_span)) in specs.iter().enumerate() {
        if let (Some(r), Some(c)) = (r_opt, c_opt) {
            let cs = c_span.min(cols.saturating_sub(c)).max(1);
            let need = r.saturating_add(r_span);
            if occ.len() < need {
                occ.resize(need, 0);
            }
            grid_cells_mark(&mut occ, r, c, r_span, cs);
            if let Some(slot) = placed.get_mut(idx) {
                *slot = Some(PlacedGridItem { cid, row: r, row_span: r_span, col: c, col_span: cs });
            }
        }
    }

    for (idx, &(cid, r_opt, r_span, c_opt, c_span)) in specs.iter().enumerate() {
        if placed.get(idx).is_some_and(Option::is_some) {
            continue;
        }
        match (r_opt, c_opt) {
            (Some(r), None) => {
                let cs = c_span.min(cols).max(1);
                let mut c = 0usize;
                while c.saturating_add(cs) <= cols {
                    if grid_cells_free(&occ, r, c, r_span, cs) {
                        break;
                    }
                    c = c.saturating_add(1);
                }
                if c.saturating_add(cs) > cols {
                    c = 0;
                }
                let need = r.saturating_add(r_span);
                if occ.len() < need {
                    occ.resize(need, 0);
                }
                grid_cells_mark(&mut occ, r, c, r_span, cs);
                if let Some(slot) = placed.get_mut(idx) {
                    *slot = Some(PlacedGridItem { cid, row: r, row_span: r_span, col: c, col_span: cs });
                }
            }
            (None, Some(c)) => {
                let cs = c_span.min(cols.saturating_sub(c)).max(1);
                let mut r = 0usize;
                while !grid_cells_free(&occ, r, c, r_span, cs) && r < 4096 {
                    r = r.saturating_add(1);
                }
                let need = r.saturating_add(r_span);
                if occ.len() < need {
                    occ.resize(need, 0);
                }
                grid_cells_mark(&mut occ, r, c, r_span, cs);
                if let Some(slot) = placed.get_mut(idx) {
                    *slot = Some(PlacedGridItem { cid, row: r, row_span: r_span, col: c, col_span: cs });
                }
            }
            _ => {}
        }
    }

    let (mut cur_r, mut cur_c) = (0usize, 0usize);
    let col_major_rows = exp_rows.max(1);
    for (idx, &(cid, r_opt, r_span, c_opt, c_span)) in specs.iter().enumerate() {
        if placed.get(idx).is_some_and(Option::is_some) || r_opt.is_some() || c_opt.is_some() {
            continue;
        }
        let cs = c_span.min(cols).max(1);
        let (r, c) = if st.grid_auto_flow_col {
            loop {
                if cur_r.saturating_add(r_span) <= col_major_rows
                    && grid_cells_free(&occ, cur_r, cur_c, r_span, cs)
                {
                    let res = (cur_r, cur_c);
                    cur_r = cur_r.saturating_add(r_span);
                    if cur_r >= col_major_rows {
                        cur_r = 0;
                        cur_c = cur_c.saturating_add(1);
                    }
                    break res;
                }
                cur_r = cur_r.saturating_add(1);
                if cur_r >= col_major_rows {
                    cur_r = 0;
                    cur_c = cur_c.saturating_add(1);
                }
                if cur_c >= 64 {
                    break (0, 0);
                }
            }
        } else {
            loop {
                if cur_c.saturating_add(cs) > cols {
                    cur_r = cur_r.saturating_add(1);
                    cur_c = 0;
                }
                if grid_cells_free(&occ, cur_r, cur_c, r_span, cs) || cur_r >= 4096 {
                    let res = (cur_r, cur_c);
                    cur_c = cur_c.saturating_add(cs);
                    if cur_c >= cols {
                        cur_r = cur_r.saturating_add(1);
                        cur_c = 0;
                    }
                    break res;
                }
                cur_c = cur_c.saturating_add(1);
            }
        };
        cols = cols.max(c.saturating_add(cs)).min(MAX_GRID_COLS);
        let need = r.saturating_add(r_span);
        if occ.len() < need {
            occ.resize(need, 0);
        }
        grid_cells_mark(&mut occ, r, c, r_span, cs);
        if let Some(slot) = placed.get_mut(idx) {
            *slot = Some(PlacedGridItem { cid, row: r, row_span: r_span, col: c, col_span: cs });
        }
    }

    let items: Vec<PlacedGridItem> = placed.into_iter().flatten().collect();
    let max_item_row = items.iter().map(|i| i.row.saturating_add(i.row_span)).max().unwrap_or(0);
    let rows = exp_rows.max(max_item_row).max(1);
    GridPlacement { cols, rows, items }
}

const GRID_INF_LIMIT: u32 = u32::MAX / 2;

fn can_maximize_grid_track(
    tracks: &[GridTrack],
    limit: &[u32],
    flex: &[u32],
    has_fr: bool,
    i: usize,
) -> bool {
    if flex.get(i).copied().unwrap_or(0) != 0 {
        return false;
    }
    if has_fr && matches!(tracks.get(i), Some(GridTrack::Auto)) {
        return false;
    }
    let lim = limit.get(i).copied().unwrap_or(0);
    !has_fr || lim < GRID_INF_LIMIT
}

fn finalize_grid_tracks_into(
    tracks: &[GridTrack],
    base: &mut Vec<u32>,
    limit: &[u32],
    flex: &[u32],
    usable: u32,
) {
    let cols = tracks.len();
    let used_init: u32 = base.iter().copied().sum();
    let mut free = usable.saturating_sub(used_init);
    let has_fr = flex.iter().any(|&f| f > 0);
    let max_iters = cols.saturating_mul(2).max(1);
    for _ in 0..max_iters {
        if free == 0 {
            break;
        }
        let grow_cnt = (0..cols)
            .filter(|&i| {
                can_maximize_grid_track(tracks, limit, flex, has_fr, i)
                    && base.get(i).copied().unwrap_or(0) < limit.get(i).copied().unwrap_or(0)
            })
            .count() as u32;
        if grow_cnt == 0 {
            break;
        }
        let share = (free / grow_cnt).max(1);
        let mut added_any = false;
        for i in 0..cols {
            if free == 0 {
                break;
            }
            if can_maximize_grid_track(tracks, limit, flex, has_fr, i) {
                let cur = base.get(i).copied().unwrap_or(0);
                let lim = limit.get(i).copied().unwrap_or(0);
                if cur < lim {
                    let add = lim.saturating_sub(cur).min(share).min(free);
                    if let Some(slot) = base.get_mut(i) {
                        *slot = cur.saturating_add(add);
                    }
                    free = free.saturating_sub(add);
                    if add > 0 {
                        added_any = true;
                    }
                }
            }
        }
        if !added_any {
            break;
        }
    }

    let used_non_flex: u32 = base
        .iter()
        .enumerate()
        .filter(|&(i, _)| flex.get(i).copied().unwrap_or(0) == 0)
        .map(|(_, &v)| v)
        .sum();
    let mut flex_rem = usable.saturating_sub(used_non_flex);
    let mut active_fr: u32 = flex.iter().copied().sum();
    if active_fr > 0 {
        let mut frozen = vec![false; cols];
        loop {
            if active_fr == 0 {
                break;
            }
            let mut froze_any = false;
            for i in 0..cols {
                let f = flex.get(i).copied().unwrap_or(0);
                if !frozen.get(i).copied().unwrap_or(true) && f > 0 {
                    let share = flex_rem.saturating_mul(f).checked_div(active_fr).unwrap_or(0);
                    let cur = base.get(i).copied().unwrap_or(0);
                    if share <= cur {
                        if let Some(frz) = frozen.get_mut(i) {
                            *frz = true;
                        }
                        flex_rem = flex_rem.saturating_sub(cur);
                        active_fr = active_fr.saturating_sub(f);
                        froze_any = true;
                    }
                }
            }
            if !froze_any {
                for i in 0..cols {
                    let f = flex.get(i).copied().unwrap_or(0);
                    if !frozen.get(i).copied().unwrap_or(true) && f > 0 {
                        let share = flex_rem.saturating_mul(f).checked_div(active_fr).unwrap_or(0);
                        if let Some(slot) = base.get_mut(i) {
                            *slot = share.max(*slot);
                        }
                    }
                }
                break;
            }
        }
        return;
    }

    let total_base: u32 = base.iter().copied().sum();
    let mut rem_auto = usable.saturating_sub(total_base);
    let auto_cnt = tracks.iter().filter(|t| matches!(t, GridTrack::Auto)).count() as u32;
    if rem_auto > 0 && auto_cnt > 0 {
        let each = rem_auto / auto_cnt;
        let mut extra = rem_auto % auto_cnt;
        for (i, tr) in tracks.iter().enumerate() {
            if matches!(tr, GridTrack::Auto) {
                let add = each.saturating_add(u32::from(extra > 0));
                extra = extra.saturating_sub(1);
                if let Some(slot) = base.get_mut(i) {
                    *slot = slot.saturating_add(add);
                }
                rem_auto = rem_auto.saturating_sub(add);
            }
        }
        let _ = rem_auto;
    }
}

fn init_track_arrays(tracks: &[GridTrack], usable: u32) -> (Vec<u32>, Vec<u32>, Vec<u32>) {
    let mut base = vec![0u32; tracks.len()];
    let mut limit = vec![0u32; tracks.len()];
    let mut flex = vec![0u32; tracks.len()];
    for (idx, tr) in tracks.iter().enumerate() {
        match *tr {
            GridTrack::Px(px) => {
                base[idx] = px;
                limit[idx] = px;
            }
            GridTrack::Pct(p) => {
                let px = usable.saturating_mul(p) / 100;
                base[idx] = px;
                limit[idx] = px;
            }
            GridTrack::Fr(f) => {
                limit[idx] = GRID_INF_LIMIT;
                flex[idx] = f.max(1);
            }
            GridTrack::MinMaxPx(mn, mx) => {
                base[idx] = mn;
                limit[idx] = mx.max(mn);
            }
            GridTrack::MinMaxFr(mn, f) => {
                base[idx] = mn;
                limit[idx] = GRID_INF_LIMIT;
                flex[idx] = f.max(1);
            }
            GridTrack::Auto | GridTrack::MinContent | GridTrack::MaxContent => {}
        }
    }
    (base, limit, flex)
}

pub(crate) fn resolve_grid_tracks_intrinsic_into(
    ctx: &Ctx<'_>,
    st: &StyleV2,
    placement: &GridPlacement,
    avail_w: u32,
    depth: usize,
    widths: &mut Vec<u32>,
) {
    widths.clear();
    let cols = placement.cols.max(1);
    if st.grid_cols.is_empty() && cols == 1 {
        widths.push(avail_w);
        return;
    }
    let eff_tracks: Vec<GridTrack> = (0..cols)
        .map(|c| st.grid_cols.get(c).copied().unwrap_or(GridTrack::Auto))
        .collect();
    let gaps = st.col_gap.saturating_mul((cols.saturating_sub(1)) as u32);
    let usable = avail_w.saturating_sub(gaps);
    let (mut base, mut limit, flex) = init_track_arrays(&eff_tracks, usable);

    let mut has_inf_px = false;
    let mut inf_px_cols = vec![false; cols];
    for (c, tr) in eff_tracks.iter().enumerate() {
        if let GridTrack::MinMaxPx(mn, mx) = *tr {
            if mx >= GRID_INF_LIMIT {
                has_inf_px = true;
                inf_px_cols[c] = true;
                limit[c] = mn;
            }
        }
    }

    let needs_intrinsic = has_inf_px
        || eff_tracks
            .iter()
            .any(|t| matches!(t, GridTrack::Auto | GridTrack::MinContent | GridTrack::MaxContent));
    if needs_intrinsic {
        let next_d = depth.saturating_add(1);
        for item in &placement.items {
            let end_c = item.col.saturating_add(item.col_span).min(cols);
            let touches_intrinsic = (item.col..end_c).any(|c| {
                inf_px_cols.get(c).copied().unwrap_or(false)
                    || matches!(
                        eff_tracks.get(c),
                        Some(GridTrack::Auto | GridTrack::MinContent | GridTrack::MaxContent)
                    )
            });
            if !touches_intrinsic {
                continue;
            }
            let cst = ctx.style(item.cid);
            let hm = cst.margin[1].saturating_add(cst.margin[3]);
            if item.col_span == 1 {
                let c = item.col;
                if inf_px_cols.get(c).copied().unwrap_or(false) {
                    let mx = measure_v2_ex(ctx, item.cid, usable, next_d, true)
                        .0
                        .saturating_add(hm)
                        .max(base.get(c).copied().unwrap_or(0));
                    if let Some(l) = limit.get_mut(c) {
                        *l = (*l).max(mx);
                    }
                    continue;
                }
                match eff_tracks.get(c) {
                    Some(GridTrack::MinContent) => {
                        let mw = measure_min_content_w_ro(ctx, item.cid, next_d).saturating_add(hm);
                        if let Some(b) = base.get_mut(c) { *b = (*b).max(mw); }
                        if let Some(l) = limit.get_mut(c) { *l = (*l).max(mw); }
                    }
                    Some(GridTrack::MaxContent) => {
                        let mw = measure_v2_ex(ctx, item.cid, 1_000_000, next_d, true).0.saturating_add(hm);
                        if let Some(b) = base.get_mut(c) { *b = (*b).max(mw); }
                        if let Some(l) = limit.get_mut(c) { *l = (*l).max(mw); }
                    }
                    Some(GridTrack::Auto) => {
                        let mn = measure_min_content_w_ro(ctx, item.cid, next_d).saturating_add(hm);
                        let mx = measure_v2_ex(ctx, item.cid, usable, next_d, true)
                            .0
                            .saturating_add(hm)
                            .max(mn);
                        if let Some(b) = base.get_mut(c) { *b = (*b).max(mn); }
                        if let Some(l) = limit.get_mut(c) { *l = (*l).max(mx); }
                    }
                    _ => {}
                }
            } else {
                let all_intr = (item.col..end_c).all(|c| {
                    matches!(
                        eff_tracks.get(c),
                        Some(GridTrack::Auto | GridTrack::MinContent | GridTrack::MaxContent)
                    )
                });
                if all_intr && end_c > item.col {
                    let span_gaps = st.col_gap.saturating_mul((end_c - item.col - 1) as u32);
                    let mn = measure_min_content_w_ro(ctx, item.cid, next_d)
                        .saturating_add(hm)
                        .saturating_sub(span_gaps);
                    let cur_base: u32 = (item.col..end_c).map(|c| base.get(c).copied().unwrap_or(0)).sum();
                    if mn > cur_base {
                        let span_cols = (end_c - item.col).max(1) as u32;
                        let add = (mn - cur_base).checked_div(span_cols).unwrap_or(0);
                        for c in item.col..end_c {
                            if let Some(b) = base.get_mut(c) { *b = b.saturating_add(add); }
                            if let Some(l) = limit.get_mut(c) { *l = (*l).max(base.get(c).copied().unwrap_or(0)); }
                        }
                    }
                }
            }
        }
    }

    finalize_grid_tracks_into(&eff_tracks, &mut base, &limit, &flex, usable);
    *widths = base;
}

pub(crate) fn resolve_grid_row_heights_into(
    st: &StyleV2,
    placement: &GridPlacement,
    item_heights: &[u32],
    row_heights: &mut Vec<u32>,
) {
    let rows = placement.rows.max(1);
    row_heights.clear();
    row_heights.resize(rows, 0);
    let vp = st.padding[0].saturating_add(st.padding[2]);
    let avail_h = st.height.map(|h| h.saturating_sub(vp));

    for r in 0..rows {
        if let Some(tr) = st.grid_rows.get(r) {
            let init = match *tr {
                GridTrack::Px(px) => px,
                GridTrack::Pct(p) => avail_h.map_or(0, |h| h.saturating_mul(p) / 100),
                GridTrack::MinMaxPx(mn, _) | GridTrack::MinMaxFr(mn, _) => mn,
                _ => 0,
            };
            if let Some(slot) = row_heights.get_mut(r) {
                *slot = init;
            }
        }
    }

    for (item, &ih) in placement.items.iter().zip(item_heights.iter()) {
        if item.row_span == 1 {
            let tr = st.grid_rows.get(item.row).copied().unwrap_or(GridTrack::Auto);
            if let Some(slot) = row_heights.get_mut(item.row) {
                match tr {
                    GridTrack::Px(_) => {}
                    GridTrack::MinMaxPx(mn, mx) => {
                        *slot = (*slot).max(ih).min(mx.max(mn));
                    }
                    _ => *slot = (*slot).max(ih),
                }
            }
        }
    }

    for (item, &ih) in placement.items.iter().zip(item_heights.iter()) {
        if item.row_span > 1 {
            let cur_h = span_track_width(row_heights, item.row, item.row_span, st.row_gap);
            if ih > cur_h {
                let deficit = ih.saturating_sub(cur_h);
                let end_r = item.row.saturating_add(item.row_span).min(rows);
                let target_r = (item.row..end_r)
                    .rev()
                    .find(|&r| !matches!(st.grid_rows.get(r), Some(GridTrack::Px(_))))
                    .unwrap_or(end_r.saturating_sub(1));
                if let Some(slot) = row_heights.get_mut(target_r) {
                    *slot = slot.saturating_add(deficit);
                }
            }
        }
    }

    if let Some(ah) = avail_h {
        let gaps = st.row_gap.saturating_mul((rows.saturating_sub(1)) as u32);
        let used: u32 = row_heights.iter().copied().sum();
        let rem = ah.saturating_sub(gaps).saturating_sub(used);
        let fr_sum: u32 = (0..rows)
            .filter_map(|r| match st.grid_rows.get(r) {
                Some(GridTrack::Fr(f) | GridTrack::MinMaxFr(_, f)) => Some((*f).max(1)),
                _ => None,
            })
            .sum();
        if rem > 0 && fr_sum > 0 {
            for r in 0..rows {
                if let Some(GridTrack::Fr(f) | GridTrack::MinMaxFr(_, f)) = st.grid_rows.get(r) {
                    let add = rem.saturating_mul((*f).max(1)).checked_div(fr_sum).unwrap_or(0);
                    if let Some(slot) = row_heights.get_mut(r) {
                        *slot = slot.saturating_add(add);
                    }
                }
            }
        }
    }
}

pub fn resolve_grid_tracks_into(tracks: &[GridTrack], avail_w: u32, col_gap: u32, widths: &mut Vec<u32>) {
    widths.clear();
    if tracks.is_empty() {
        widths.push(avail_w);
        return;
    }
    let gaps = col_gap.saturating_mul((tracks.len().saturating_sub(1)) as u32);
    let usable = avail_w.saturating_sub(gaps);
    let (mut base, limit, flex) = init_track_arrays(tracks, usable);
    finalize_grid_tracks_into(tracks, &mut base, &limit, &flex, usable);
    *widths = base;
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
    env: MediaEnv,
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
    let mut eff_w = st.width.unwrap_or(sz.0);
    if let Some(mx) = st.max_width { eff_w = eff_w.min(mx); }
    (
        eff_w.saturating_sub(st.padding[1]).saturating_sub(st.padding[3]),
        st.height.map(|h| h.saturating_sub(st.padding[0]).saturating_sub(st.padding[2])),
    )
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

fn push_flattened_children(
    doc: &Document,
    styles: &[StyleV2],
    id: NodeId,
    depth: usize,
    out: &mut Vec<NodeId>,
) {
    if depth > 32 {
        return;
    }
    for cid in composed_children(doc, id) {
        let is_contents = doc.element(cid).is_some()
            && styles.get(cid).is_some_and(|s| s.display == DisplayV2::Contents);
        if is_contents {
            push_flattened_children(doc, styles, cid, depth.saturating_add(1), out);
        } else {
            out.push(cid);
        }
    }
}

pub(crate) fn collect_flattened_children(
    doc: &Document,
    styles: &[StyleV2],
    id: NodeId,
) -> Vec<NodeId> {
    let mut out = Vec::new();
    push_flattened_children(doc, styles, id, 0, &mut out);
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

pub(crate) fn measure_v2(ctx: &Ctx<'_>, id: NodeId, aw: u32, d: usize) -> (u32, u32) {
    measure_v2_ex(ctx, id, aw, d, false)
}

enum MeasureMode {
    Grid {
        tracks: Vec<u32>,
        placement: GridPlacement,
        item_heights: Vec<u32>,
        col_gap: u32,
    },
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
            kid_shrink: shrink,
            vis: 0,
            row_gap: 0,
            ix: 0,
            lh: 0,
            pending_space: false,
        };
        let kids = collect_flow_kids();
        return Err(MeasureFrame {
            id, aw, d, bw: aw, hp: 0, vp: 0, iw: aw, kids, kid_idx: 0, cw: 0, ch: 0, mode,
        });
    }
    let pct_px = |px_opt: Option<u32>, pct_opt: Option<f32>| -> Option<u32> {
        match pct_opt {
            Some(p) => Some(((f64::from(aw) * f64::from(p)) / 100.0).round().max(0.0) as u32),
            None => px_opt,
        }
    };
    let eff_w = pct_px(st.width, st.width_pct);
    let eff_max_w = pct_px(st.max_width, st.max_width_pct);
    let eff_min_w = pct_px(st.min_width, st.min_width_pct);
    if matches!(el.tag.as_str(), "input" | "textarea" | "select") {
        let mut w = eff_w.unwrap_or(220).min(aw);
        if let Some(mx) = eff_max_w { w = w.min(mx); }
        if let Some(mn) = eff_min_w { w = w.max(mn).min(aw); }
        return Ok((w, st.height.unwrap_or(30)));
    }
    if el.tag == "img" {
        return Ok(measure_img(ctx, id, st, aw));
    }
    if el.tag == "svg" || el.tag == "canvas" {
        return Ok(measure_svg_or_canvas(ctx, id, &el.tag, st, aw));
    }
    let (hp, vp) = (st.padding[1].saturating_add(st.padding[3]), st.padding[0].saturating_add(st.padding[2]));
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
        let rows = collect_table_rows(ctx.doc, id);
        let cells = rows.first().map(|&r0| collect_row_cells(ctx.doc, r0)).unwrap_or_default();
        (MeasureMode::Table { rows, row_idx: 0, cells, cell_idx: 0, col_w: Vec::new(), rh: 24 }, kids)
    } else if st.display == DisplayV2::Flex && st.flex_dir == FlexDirV2::Row {
        (MeasureMode::FlexRow { lw: 0, lh: 0, flex_wrap: st.flex_wrap, col_gap: st.col_gap, row_gap: st.row_gap }, kids)
    } else {
        let is_col_flex = st.display == DisplayV2::Flex && st.flex_dir == FlexDirV2::Column;
        let kid_shrink = self_shrink || (is_col_flex && st.align != AlignV2::Stretch);
        (
            MeasureMode::BlockCol {
                is_col_flex,
                kid_shrink,
                vis: 0,
                row_gap: st.row_gap,
                ix: 0,
                lh: 0,
                pending_space: false,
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
        MeasureMode::Grid { placement, item_heights, .. } => {
            if let Some(item) = placement.items.get(frame.kid_idx) {
                let cst = ctx.style(item.cid);
                let mh = h.saturating_add(cst.margin[0]).saturating_add(cst.margin[2]);
                item_heights.push(mh);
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
    if st.display == DisplayV2::Contents {
        let fw = if shrink { frame.cw.min(frame.bw) } else { frame.bw };
        return (fw, frame.ch);
    }
    let eff_w = if st.width_pct.is_some() { Some(frame.bw) } else { st.width };
    let eff_min_w = st.min_width_pct.map_or(st.min_width, |p| {
        Some(((f64::from(frame.aw) * f64::from(p)) / 100.0).round().max(0.0) as u32)
    });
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
                    width
                        .or(aw_attr)
                        .unwrap_or(300)
                        .min(max_width.unwrap_or(env.viewport_w))
                        .min(env.viewport_w)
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
                let mut w = ew;
                if let Some(mx) = max_width { w = w.min(mx); }
                if let Some(mn) = min_width { w = w.max(mn); }
                w
            } else {
                let next_d = depth.saturating_add(1);
                let cw = if display == DisplayV2::Table {
                    let mut col_w: Vec<u32> = Vec::new();
                    for rid in collect_table_rows(doc, id) {
                        for (ci, cid) in collect_row_cells(doc, rid).into_iter().enumerate() {
                            let kw = measure_min_content_w_impl(
                                doc, styles, env, ro_cache, mut_cache.as_deref_mut(), cid, next_d,
                            );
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
                    measure_flow_children_min_w(
                        doc, styles, env, ro_cache, mut_cache.as_deref_mut(),
                        id, next_d, is_flex_row, is_nowrap_row, col_gap,
                    )
                };
                let mut w = cw.saturating_add(hp);
                if let Some(mx) = max_width { w = w.min(mx); }
                if let Some(mn) = min_width { w = w.max(mn); }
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
