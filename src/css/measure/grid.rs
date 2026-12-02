//! CSS Grid placement and track sizing resolution.

use super::box_model::{measure_min_content_w_ro, measure_v2_ex};
use super::types::{GridPlacement, PlacedGridItem, GRID_INF_LIMIT};
use crate::css_cascade::{GridAxisPlace, GridLine, GridTrack, StyleV2};
use crate::css_grid_table::Ctx;
use crate::html_dom::NodeId;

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
