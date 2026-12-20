//! W3C CSS Grid Layout Module Level 1 (Section 8 placement & Section 12 track sizing).

use crate::css_cascade::{
    AlignV2, DisplayV2, GridAreaDef, GridAxisPlace, GridLine, GridTrack, PositionV2, StyleV2,
};
use crate::html_dom::{NodeId, NodeKind};

use super::block::is_ws_text_node;
use super::grid_tracks::{
    auto_fit_expand_avail, compute_track_offsets, expand_track_specs, size_grid_tracks,
    span_extent, total_track_extent, TrackSize,
};
use super::solver_style::SolverStyle;
use super::types::{
    apply_min_max_opt, is_out_of_flow, resolve_border, resolve_margin, resolve_padding,
    AvailableSpace, LayoutInput, LayoutOutput, PendingOof, Point, Rect, RequestedAxis, RunMode,
    Size, SizingMode, SolverCtx,
};
use super::{compute_layout_depth, shift_pending_oof};

pub(super) struct GridItem {
    pub(super) id: NodeId,
    pub(super) col_start: usize,
    pub(super) col_span: usize,
    pub(super) row_start: usize,
    pub(super) row_span: usize,
    pub(super) align_self: AlignV2,
    pub(super) margin: Rect<Option<f32>>,
    pub(super) pb: Size<f32>,
    pub(super) style_known: Size<Option<f32>>,
    pub(super) auto_w: bool,
    pub(super) auto_h: bool,
    pub(super) has_aspect_ratio: bool,
    pub(super) cell_h_def: bool,
    pub(super) min_sz: Size<Option<f32>>,
    pub(super) max_sz: Size<Option<f32>>,
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) w: f32,
    pub(super) h: f32,
    pub(super) baseline_y: Option<f32>,
}

fn collect_matching_lines(
    name: &str,
    line_names: &[(u16, String)],
    areas: Option<&[GridAreaDef]>,
    is_col: bool,
) -> Vec<usize> {
    let mut matches = Vec::new();
    for (line_no, lname) in line_names {
        if lname.eq_ignore_ascii_case(name) {
            matches.push((*line_no as usize).saturating_sub(1));
        }
    }
    if let Some(area_list) = areas {
        if let Some(base) = name.strip_suffix("-start") {
            for a in area_list {
                if a.name.eq_ignore_ascii_case(base) {
                    matches.push(if is_col { a.col_start } else { a.row_start });
                }
            }
        } else if let Some(base) = name.strip_suffix("-end") {
            for a in area_list {
                if a.name.eq_ignore_ascii_case(base) {
                    matches.push(if is_col { a.col_end } else { a.row_end });
                }
            }
        }
    }
    matches.sort_unstable();
    matches.dedup();
    matches
}

fn resolve_named_line(
    name: &str,
    nth: i32,
    line_names: &[(u16, String)],
    areas: Option<&[GridAreaDef]>,
    is_col: bool,
) -> Option<usize> {
    let matches = collect_matching_lines(name, line_names, areas, is_col);
    if matches.is_empty() {
        return None;
    }
    if nth < 0 {
        let back = (nth.unsigned_abs() as usize).saturating_sub(1);
        matches.len().checked_sub(back.saturating_add(1)).map(|i| matches[i])
    } else {
        let idx = (nth.max(1) as usize).saturating_sub(1);
        matches.get(idx).copied()
    }
}

fn resolve_axis_placement(
    place: &GridAxisPlace,
    explicit_count: usize,
    extra_span: usize,
    line_names: &[(u16, String)],
    areas: Option<&[GridAreaDef]>,
    is_col: bool,
) -> (Option<usize>, usize) {
    if let (GridLine::Named(name), GridLine::Auto) = (&place.start, &place.end) {
        let s_area = resolve_named_line(&format!("{name}-start"), 1, line_names, areas, is_col);
        let e_area = resolve_named_line(&format!("{name}-end"), 1, line_names, areas, is_col);
        if let (Some(s), Some(e)) = (s_area, e_area) {
            return (Some(s.min(e)), s.abs_diff(e).max(1));
        }
    }
    let resolve_line = |line: &GridLine| -> Option<usize> {
        match line {
            GridLine::Auto | GridLine::Span(_) | GridLine::SpanNamed(_, _) => None,
            GridLine::Line(n) if *n > 0 => Some((*n as usize).saturating_sub(1)),
            GridLine::Line(n) if *n < 0 => {
                let total = explicit_count.max(1) as i32 + 1 + *n;
                Some(total.max(0) as usize)
            }
            GridLine::Line(_) => Some(0),
            GridLine::Named(name) => resolve_named_line(name, 1, line_names, areas, is_col),
            GridLine::NamedNth(name, n) => resolve_named_line(name, *n, line_names, areas, is_col),
        }
    };
    let span_from_line = |line: &GridLine| -> usize {
        match line {
            GridLine::Span(s) | GridLine::SpanNamed(s, _) => (*s as usize).max(1),
            _ => 1,
        }
    };
    match (resolve_line(&place.start), resolve_line(&place.end)) {
        (Some(s), Some(e)) => {
            let (lo, hi) = if e >= s { (s, e) } else { (e, s) };
            (Some(lo), hi.saturating_sub(lo).max(1))
        }
        (Some(s), None) => {
            let sp = if let GridLine::SpanNamed(k, name) = &place.end {
                let need = (*k as usize).max(1);
                let target = collect_matching_lines(name, line_names, areas, is_col)
                    .into_iter()
                    .filter(|&pos| pos > s)
                    .nth(need.saturating_sub(1));
                target
                    .map(|e| e.saturating_sub(s).max(1))
                    .unwrap_or_else(|| need.max(extra_span))
            } else {
                span_from_line(&place.end).max(extra_span).max(1)
            };
            (Some(s), sp)
        }
        (None, Some(e)) => {
            if let GridLine::SpanNamed(k, name) = &place.start {
                let need = (*k as usize).max(1);
                if let Some(s) = collect_matching_lines(name, line_names, areas, is_col)
                    .into_iter()
                    .rev()
                    .filter(|&pos| pos < e)
                    .nth(need.saturating_sub(1))
                {
                    return (Some(s), e.saturating_sub(s).max(1));
                }
            }
            let sp = span_from_line(&place.start).max(extra_span).max(1);
            let s = e.saturating_sub(sp);
            (Some(s), sp.min(e.max(1)))
        }
        (None, None) => {
            let sp = span_from_line(&place.start)
                .max(span_from_line(&place.end))
                .max(extra_span)
                .max(1);
            (None, sp)
        }
    }
}

fn fits_occupancy(
    occ: &[Vec<bool>],
    r0: usize,
    r_sp: usize,
    c0: usize,
    c_sp: usize,
) -> bool {
    for r in r0..r0 + r_sp {
        if let Some(row) = occ.get(r) {
            for c in c0..c0 + c_sp {
                if row.get(c).copied().unwrap_or(false) {
                    return false;
                }
            }
        }
    }
    true
}

fn mark_occupancy(occ: &mut Vec<Vec<bool>>, r0: usize, r_sp: usize, c0: usize, c_sp: usize) {
    let need_r = r0 + r_sp;
    let need_c = c0 + c_sp;
    if occ.len() < need_r {
        occ.resize(need_r, Vec::new());
    }
    for row in occ.iter_mut() {
        if row.len() < need_c {
            row.resize(need_c, false);
        }
    }
    for row in occ.iter_mut().take(need_r).skip(r0) {
        for cell in row.iter_mut().take(need_c).skip(c0) {
            *cell = true;
        }
    }
}

#[inline]
fn track_spec_at(explicit: &[GridTrack], auto: &[GridTrack], idx: usize) -> GridTrack {
    explicit.get(idx).copied().unwrap_or_else(|| {
        if auto.is_empty() {
            GridTrack::Auto
        } else {
            auto[idx.saturating_sub(explicit.len()) % auto.len()]
        }
    })
}

#[inline]
fn track_slice_is_definite_h(
    tracks: &[TrackSize],
    start: usize,
    span: usize,
    definite_h: bool,
) -> bool {
    let end = (start + span).min(tracks.len());
    tracks[start..end].iter().all(|t| {
        !t.collapsed
            && match t.spec {
                GridTrack::Px(_) | GridTrack::Fr(_) | GridTrack::MinMaxFr(_, _) => true,
                GridTrack::Pct(_) => definite_h,
                GridTrack::MinMaxPx(lo, hi) => lo == hi,
                GridTrack::Auto | GridTrack::MinContent | GridTrack::MaxContent => false,
            }
    })
}

pub(crate) fn compute_grid_layout(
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
    let col_gap = st.col_gap as f32;
    let row_gap = st.row_gap as f32;
    let is_shrink = st.fit_content || input.sizing_mode == SizingMode::ContentSize;

    let s_st = SolverStyle::from_v2(st);
    let (_, g_min_raw, g_max_raw) = s_st.resolve_dims(input.parent_size, pb);
    let g_min = s_st.apply_ar(g_min_raw, pb);
    let g_max = s_st.apply_ar(g_max_raw, pb);
    let min_inner_w = g_min.width.map(|m| (m - pb.width).max(0.0));
    let max_inner_w = g_max.width.map(|m| (m - pb.width).max(0.0));
    let min_inner_h = g_min.height.map(|m| (m - pb.height).max(0.0));
    let max_inner_h = g_max.height.map(|m| (m - pb.height).max(0.0));

    let avail_inner_w = match input.known_dimensions.width {
        Some(w) => AvailableSpace::Definite((w - pb.width).max(0.0)),
        None => input.available_space.width.map_definite(|w| {
            apply_min_max_opt((w - pb.width).max(0.0), min_inner_w, max_inner_w).max(0.0)
        }),
    };
    let avail_inner_h = match input.known_dimensions.height {
        Some(h) if input.definite_height => AvailableSpace::Definite((h - pb.height).max(0.0)),
        _ => AvailableSpace::MaxContent,
    };
    let node_inner = Size {
        width: input.known_dimensions.width.map(|w| (w - pb.width).max(0.0)).or_else(|| {
            if !is_shrink { avail_inner_w.into_option() } else { None }
        }),
        height: input.known_dimensions.height.map(|h| (h - pb.height).max(0.0)),
    };

    let children = ctx.composed_children(id);
    let mut flow_kids = Vec::with_capacity(children.len());
    for &cid in &children {
        let Some(node) = ctx.doc.node(cid) else { continue };
        if matches!(node.kind, NodeKind::Comment(_)) || is_ws_text_node(ctx, cid) {
            continue;
        }
        let cst = ctx.style(cid);
        if cst.display == DisplayV2::None {
            continue;
        }
        if is_out_of_flow(cst) {
            if input.run_mode == RunMode::PerformLayout {
                ctx.pending_oof.push(PendingOof {
                    node_id: cid,
                    static_pos: Point { x: pb_l, y: pb_t },
                    is_fixed: cst.position == PositionV2::Fixed,
                });
            }
            continue;
        }
        flow_kids.push(cid);
    }

    if flow_kids.is_empty() {
        let pre_w = input.known_dimensions.width.or_else(|| {
            if is_shrink {
                None
            } else {
                avail_inner_w.into_option().map(|inner| {
                    apply_min_max_opt(inner, min_inner_w, max_inner_w).max(0.0) + pb.width
                })
            }
        });
        let ar_sz = s_st.apply_ar(Size { width: pre_w, height: input.known_dimensions.height }, pb);
        let w = apply_min_max_opt(
            (ar_sz.width.unwrap_or(pb.width) - pb.width).max(0.0),
            min_inner_w,
            max_inner_w,
        )
        .max(0.0)
            + pb.width;
        let h = apply_min_max_opt(
            (ar_sz.height.unwrap_or(pb.height) - pb.height).max(0.0),
            min_inner_h,
            max_inner_h,
        )
        .max(0.0)
            + pb.height;
        return LayoutOutput {
            size: Size { width: w, height: h },
            content_size: Size { width: w, height: h },
            ..LayoutOutput::default()
        };
    }

    let (col_expand_avail, col_min_rep) =
        auto_fit_expand_avail(node_inner.width, min_inner_w, max_inner_w);
    let (row_expand_avail, row_min_rep) =
        auto_fit_expand_avail(node_inner.height, min_inner_h, max_inner_h);
    let (exp_cols, col_auto_fit) = expand_track_specs(
        &st.grid_cols_spec,
        &st.grid_cols,
        col_expand_avail,
        col_gap,
        col_min_rep,
    );
    let (exp_rows, row_auto_fit) = expand_track_specs(
        &st.grid_rows_spec,
        &st.grid_rows,
        row_expand_avail,
        row_gap,
        row_min_rep,
    );
    let explicit_cols = exp_cols.len();
    let explicit_rows = exp_rows.len();
    let base_cols = explicit_cols.max(1);

    let mut raw_places: Vec<(Option<usize>, usize, Option<usize>, usize)> =
        Vec::with_capacity(flow_kids.len());
    for &cid in &flow_kids {
        let cst = ctx.style(cid);
        let area_match = cst.grid_area.as_deref().and_then(|aname| {
            st.grid_areas
                .as_ref()
                .and_then(|areas| areas.iter().find(|a| a.name == aname))
        });
        if let Some(ar) = area_match {
            raw_places.push((
                Some(ar.col_start),
                ar.col_end.saturating_sub(ar.col_start).max(1),
                Some(ar.row_start),
                ar.row_end.saturating_sub(ar.row_start).max(1),
            ));
        } else {
            let (cs, csp) = resolve_axis_placement(
                &cst.grid_col,
                explicit_cols,
                (cst.grid_col_span as usize).max(1),
                &st.grid_col_line_names,
                st.grid_areas.as_deref(),
                true,
            );
            let (rs, rsp) = resolve_axis_placement(
                &cst.grid_row,
                explicit_rows,
                1,
                &st.grid_row_line_names,
                st.grid_areas.as_deref(),
                false,
            );
            raw_places.push((cs, csp, rs, rsp));
        }
    }

    let mut placed_coords = vec![(0usize, 1usize, 0usize, 1usize); flow_kids.len()];
    let mut occ: Vec<Vec<bool>> = Vec::new();
    let mut locked = vec![false; flow_kids.len()];

    for i in 0..flow_kids.len() {
        if let (Some(cs), csp, Some(rs), rsp) = raw_places[i] {
            mark_occupancy(&mut occ, rs, rsp, cs, csp);
            placed_coords[i] = (cs, csp, rs, rsp);
            locked[i] = true;
        }
    }

    let col_major = st.grid_auto_flow_col;
    let dense = st.grid_auto_flow_dense;
    let mut cur_r = 0usize;
    let mut cur_c = 0usize;

    for i in 0..flow_kids.len() {
        if locked[i] {
            continue;
        }
        let (cs_opt, csp, rs_opt, rsp) = raw_places[i];
        if !col_major {
            if let Some(rs) = rs_opt {
                let mut c = if dense { 0 } else { cur_c };
                if !dense && rs != cur_r {
                    c = 0;
                }
                while !fits_occupancy(&occ, rs, rsp, c, csp) {
                    c += 1;
                }
                mark_occupancy(&mut occ, rs, rsp, c, csp);
                placed_coords[i] = (c, csp, rs, rsp);
                cur_r = rs;
                cur_c = c + csp;
                locked[i] = true;
            }
        } else if let Some(cs) = cs_opt {
            let mut r = if dense { 0 } else { cur_r };
            if !dense && cs != cur_c {
                r = 0;
            }
            while !fits_occupancy(&occ, r, rsp, cs, csp) {
                r += 1;
            }
            mark_occupancy(&mut occ, r, rsp, cs, csp);
            placed_coords[i] = (cs, csp, r, rsp);
            cur_c = cs;
            cur_r = r + rsp;
            locked[i] = true;
        }
    }

    let mut cols_cap = base_cols;
    let mut rows_cap = explicit_rows.max(1);
    for &(cs_opt, csp, rs_opt, rsp) in &raw_places {
        cols_cap = cols_cap.max(cs_opt.unwrap_or(0) + csp);
        rows_cap = rows_cap.max(rs_opt.unwrap_or(0) + rsp);
    }
    for (idx, &(cs, csp, rs, rsp)) in placed_coords.iter().enumerate() {
        if locked[idx] {
            cols_cap = cols_cap.max(cs + csp);
            rows_cap = rows_cap.max(rs + rsp);
        }
    }

    cur_r = 0;
    cur_c = 0;
    for i in 0..flow_kids.len() {
        if locked[i] {
            continue;
        }
        let (cs_opt, csp, rs_opt, rsp) = raw_places[i];
        if !col_major {
            if let Some(cs) = cs_opt {
                let mut r = if dense {
                    0
                } else if cur_c > cs {
                    cur_r + 1
                } else {
                    cur_r
                };
                while !fits_occupancy(&occ, r, rsp, cs, csp) {
                    r += 1;
                }
                mark_occupancy(&mut occ, r, rsp, cs, csp);
                placed_coords[i] = (cs, csp, r, rsp);
                if !dense {
                    cur_r = r;
                    cur_c = cs + csp;
                }
            } else {
                let (mut r, mut c) = if dense { (0, 0) } else { (cur_r, cur_c) };
                loop {
                    if c + csp > cols_cap {
                        r += 1;
                        c = 0;
                    }
                    if fits_occupancy(&occ, r, rsp, c, csp) {
                        break;
                    }
                    c += 1;
                }
                mark_occupancy(&mut occ, r, rsp, c, csp);
                placed_coords[i] = (c, csp, r, rsp);
                if !dense {
                    cur_r = r;
                    cur_c = c + csp;
                }
            }
        } else if let Some(rs) = rs_opt {
            let mut c = if dense {
                0
            } else if cur_r > rs {
                cur_c + 1
            } else {
                cur_c
            };
            while !fits_occupancy(&occ, rs, rsp, c, csp) {
                c += 1;
            }
            mark_occupancy(&mut occ, rs, rsp, c, csp);
            placed_coords[i] = (c, csp, rs, rsp);
            if !dense {
                cur_c = c;
                cur_r = rs + rsp;
            }
        } else {
            let (mut r, mut c) = if dense { (0, 0) } else { (cur_r, cur_c) };
            loop {
                if r + rsp > rows_cap {
                    c += 1;
                    r = 0;
                }
                if fits_occupancy(&occ, r, rsp, c, csp) {
                    break;
                }
                r += 1;
            }
            mark_occupancy(&mut occ, r, rsp, c, csp);
            placed_coords[i] = (c, csp, r, rsp);
            if !dense {
                cur_c = c;
                cur_r = r + rsp;
            }
        }
    }

    let mut total_cols = base_cols;
    let mut total_rows = explicit_rows.max(1);
    for &(cs, csp, rs, rsp) in &placed_coords {
        total_cols = total_cols.max(cs + csp);
        total_rows = total_rows.max(rs + rsp);
    }

    let mut col_tracks: Vec<TrackSize> = Vec::with_capacity(total_cols);
    for c in 0..total_cols {
        col_tracks.push(TrackSize::new(track_spec_at(&exp_cols, &st.grid_auto_cols, c)));
    }
    let mut row_tracks: Vec<TrackSize> = Vec::with_capacity(total_rows);
    for r in 0..total_rows {
        row_tracks.push(TrackSize::new(track_spec_at(&exp_rows, &st.grid_auto_rows, r)));
    }

    for (c, tr) in col_tracks.iter_mut().enumerate() {
        if col_auto_fit.get(c).copied().unwrap_or(false) {
            let used = placed_coords.iter().any(|&(cs, csp, _, _)| c >= cs && c < cs + csp);
            if !used {
                tr.collapsed = true;
            }
        }
    }
    for (r, tr) in row_tracks.iter_mut().enumerate() {
        if row_auto_fit.get(r).copied().unwrap_or(false) {
            let used = placed_coords.iter().any(|&(_, _, rs, rsp)| r >= rs && r < rs + rsp);
            if !used {
                tr.collapsed = true;
            }
        }
    }

    let mut items: Vec<GridItem> = Vec::with_capacity(flow_kids.len());
    for (idx, &cid) in flow_kids.iter().enumerate() {
        let cst = ctx.style(cid);
        let c_pad = resolve_padding(cst, node_inner.width);
        let c_bdr = resolve_border(cst);
        let c_pb = Size {
            width: c_pad.sum_h() + c_bdr.sum_h(),
            height: c_pad.sum_v() + c_bdr.sum_v(),
        };
        let c_margin = resolve_margin(cst, node_inner.width);
        let c_st = SolverStyle::from_v2(cst);
        let auto_w = c_st.size.width.is_auto();
        let auto_h = c_st.size.height.is_auto();
        let (cs, csp, rs, rsp) = placed_coords[idx];
        let col_end = (cs + csp).min(col_tracks.len());
        let pre_px_w = col_tracks[cs..col_end].iter().all(|t| {
            !t.collapsed
                && match t.spec {
                    GridTrack::Px(_) => true,
                    GridTrack::Pct(_) => node_inner.width.is_some(),
                    _ => false,
                }
        });
        let pre_cb_w = if pre_px_w {
            let active = col_tracks[cs..col_end].iter().filter(|t| !t.collapsed).count();
            let sum: f32 = col_tracks[cs..col_end]
                .iter()
                .filter(|t| !t.collapsed)
                .map(|t| match t.spec {
                    GridTrack::Px(p) => p as f32,
                    GridTrack::Pct(p) => node_inner.width.unwrap_or(0.0) * (p as f32) / 100.0,
                    _ => 0.0,
                })
                .sum();
            Some(sum + active.saturating_sub(1) as f32 * col_gap)
        } else {
            None
        };
        let (c_sk_raw, c_min_raw, c_max_raw) =
            c_st.resolve_dims(Size { width: pre_cb_w, height: node_inner.height }, c_pb);
        let c_sk = c_st.apply_ar(c_sk_raw, c_pb);
        let c_min = c_st.apply_ar(c_min_raw, c_pb);
        let c_max = c_st.apply_ar(c_max_raw, c_pb);
        items.push(GridItem {
            id: cid,
            col_start: cs,
            col_span: csp,
            row_start: rs,
            row_span: rsp,
            align_self: cst.align_self.unwrap_or(st.align),
            margin: c_margin,
            pb: c_pb,
            style_known: c_sk,
            auto_w,
            auto_h,
            has_aspect_ratio: cst.aspect_ratio.is_some(),
            cell_h_def: false,
            min_sz: c_min,
            max_sz: c_max,
            x: 0.0,
            y: 0.0,
            w: 0.0,
            h: 0.0,
            baseline_y: None,
        });
    }

    let col_avail = if is_shrink && input.known_dimensions.width.is_none() {
        match input.available_space.width {
            AvailableSpace::Definite(w) => AvailableSpace::Definite(
                apply_min_max_opt((w - pb.width).max(0.0), min_inner_w, max_inner_w).max(0.0),
            ),
            other => max_inner_w.map(AvailableSpace::Definite).unwrap_or(other),
        }
    } else {
        avail_inner_w
    };
    size_grid_tracks(
        ctx,
        &mut col_tracks,
        &items,
        true,
        col_avail,
        is_shrink && input.known_dimensions.width.is_none(),
        (min_inner_w, max_inner_w),
        node_inner,
        (col_gap, row_gap),
        None,
        depth,
    );

    let col_offsets = compute_track_offsets(&col_tracks, col_gap);
    let resolved_grid_w = total_track_extent(&col_tracks, col_gap);

    for it in &mut items {
        let cst = ctx.style(it.id);
        let cell_w = span_extent(&col_tracks, it.col_start, it.col_span, col_gap);
        let c_pad = resolve_padding(cst, Some(cell_w));
        let c_bdr = resolve_border(cst);
        it.pb = Size {
            width: c_pad.sum_h() + c_bdr.sum_h(),
            height: c_pad.sum_v() + c_bdr.sum_v(),
        };
        it.margin = resolve_margin(cst, Some(cell_w));
        let row_end = (it.row_start + it.row_span).min(row_tracks.len());
        let pre_px_h = row_tracks[it.row_start..row_end].iter().all(|t| {
            !t.collapsed
                && match t.spec {
                    GridTrack::Px(_) => true,
                    GridTrack::Pct(_) => input.definite_height,
                    _ => false,
                }
        });
        let pre_cb_h = if pre_px_h {
            let active = row_tracks[it.row_start..row_end].iter().filter(|t| !t.collapsed).count();
            let sum: f32 = row_tracks[it.row_start..row_end]
                .iter()
                .filter(|t| !t.collapsed)
                .map(|t| match t.spec {
                    GridTrack::Px(p) => p as f32,
                    GridTrack::Pct(p) => node_inner.height.unwrap_or(0.0) * (p as f32) / 100.0,
                    _ => 0.0,
                })
                .sum();
            Some(sum + active.saturating_sub(1) as f32 * row_gap)
        } else {
            None
        };
        let c_st = SolverStyle::from_v2(cst);
        let (c_sk_raw, c_min_raw, c_max_raw) =
            c_st.resolve_dims(Size { width: Some(cell_w), height: pre_cb_h }, it.pb);
        it.style_known = c_st.apply_ar(c_sk_raw, it.pb);
        it.min_sz = c_st.apply_ar(c_min_raw, it.pb);
        it.max_sz = c_st.apply_ar(c_max_raw, it.pb);
    }

    size_grid_tracks(
        ctx,
        &mut row_tracks,
        &items,
        false,
        avail_inner_h,
        false,
        (min_inner_h, max_inner_h),
        Size { width: Some(resolved_grid_w), height: node_inner.height },
        (row_gap, col_gap),
        Some(&col_tracks),
        depth,
    );

    let row_offsets = compute_track_offsets(&row_tracks, row_gap);
    let resolved_grid_h = total_track_extent(&row_tracks, row_gap);

    let mut item_def_h = vec![false; items.len()];
    for (idx, it) in items.iter_mut().enumerate() {
        let cst = ctx.style(it.id);
        let cell_w = span_extent(&col_tracks, it.col_start, it.col_span, col_gap);
        let cell_h = span_extent(&row_tracks, it.row_start, it.row_span, row_gap);
        let cell_h_def =
            track_slice_is_definite_h(&row_tracks, it.row_start, it.row_span, input.definite_height);
        let cb_sz = Size {
            width: Some(cell_w),
            height: if cell_h_def { Some(cell_h) } else { None },
        };
        let c_st = SolverStyle::from_v2(cst);
        let (c_sk_raw, c_min_raw, c_max_raw) = c_st.resolve_dims(cb_sz, it.pb);
        let c_sk = c_st.apply_ar(c_sk_raw, it.pb);
        it.style_known = c_sk;
        it.min_sz = c_st.apply_ar(c_min_raw, it.pb);
        it.max_sz = c_st.apply_ar(c_max_raw, it.pb);
        it.cell_h_def = cell_h_def;
        item_def_h[idx] = c_sk.height.is_some()
            || (it.align_self == AlignV2::Stretch
                && cell_h_def
                && it.margin.top.is_some()
                && it.margin.bottom.is_some());
    }

    let final_inner_w = node_inner.width.unwrap_or_else(|| {
        let raw = if is_shrink {
            resolved_grid_w
        } else {
            avail_inner_w.unwrap_or(resolved_grid_w)
        };
        apply_min_max_opt(raw, min_inner_w, max_inner_w).max(0.0)
    });
    let final_inner_h = node_inner.height.unwrap_or_else(|| {
        apply_min_max_opt(resolved_grid_h, min_inner_h, max_inner_h).max(0.0)
    });

    for it in &mut items {
        let cell_x = col_offsets[it.col_start];
        let cell_y = row_offsets[it.row_start];
        let cell_w = span_extent(&col_tracks, it.col_start, it.col_span, col_gap);
        let cell_h = span_extent(&row_tracks, it.row_start, it.row_span, row_gap);

        let ml = it.margin.left.unwrap_or(0.0);
        let mr = it.margin.right.unwrap_or(0.0);
        let mt = it.margin.top.unwrap_or(0.0);
        let mb = it.margin.bottom.unwrap_or(0.0);

        let stretch_w = it.auto_w
            && it.style_known.width.is_none()
            && it.margin.left.is_some()
            && it.margin.right.is_some();
        let mut known_w = if stretch_w {
            Some(apply_min_max_opt((cell_w - ml - mr).max(0.0), it.min_sz.width, it.max_sz.width))
        } else {
            it.style_known.width
        };
        let stretch_h = it.align_self == AlignV2::Stretch
            && it.auto_h
            && it.style_known.height.is_none()
            && it.margin.top.is_some()
            && it.margin.bottom.is_some()
            && !(it.has_aspect_ratio && known_w.is_some());
        let known_h = if stretch_h {
            Some(apply_min_max_opt((cell_h - mt - mb).max(0.0), it.min_sz.height, it.max_sz.height))
        } else {
            it.style_known.height
        };
        if it.has_aspect_ratio && it.auto_w && known_w.is_none() && known_h.is_some() {
            let cst = ctx.style(it.id);
            let c_st = SolverStyle::from_v2(cst);
            if let Some(ar_w) = c_st.apply_ar(Size { width: None, height: known_h }, it.pb).width {
                known_w = Some(
                    apply_min_max_opt(ar_w, it.min_sz.width, it.max_sz.width).max(it.pb.width),
                );
            }
        }

        let m_in = LayoutInput {
            run_mode: RunMode::ComputeSize,
            sizing_mode: if known_w.is_none() {
                SizingMode::ContentSize
            } else {
                SizingMode::InherentSize
            },
            axis: if known_w.is_none() {
                RequestedAxis::Horizontal
            } else {
                RequestedAxis::Both
            },
            known_dimensions: Size { width: known_w, height: known_h },
            parent_size: Size {
                width: Some(cell_w),
                height: if it.cell_h_def { Some(cell_h) } else { None },
            },
            available_space: Size {
                width: AvailableSpace::Definite((cell_w - ml - mr).max(0.0)),
                height: AvailableSpace::Definite((cell_h - mt - mb).max(0.0)),
            },
            vertical_margins_are_collapsible: (false, false),
            definite_height: false,
        };
        let m_out = compute_layout_depth(ctx, it.id, m_in, depth + 1);
        it.w = known_w.unwrap_or_else(|| {
            apply_min_max_opt(m_out.size.width, it.min_sz.width, it.max_sz.width).max(it.pb.width)
        });
        it.h = known_h.unwrap_or(m_out.size.height).max(it.pb.height);
        it.baseline_y = m_out.first_baseline_y;

        let free_x = cell_w - it.w - ml - mr;
        it.x = pb_l
            + cell_x
            + match (it.margin.left, it.margin.right) {
                (None, None) => ml + (free_x / 2.0).max(0.0),
                (None, Some(_)) => free_x.max(0.0),
                _ => ml,
            };

        let free_y = cell_h - it.h - mt - mb;
        it.y = pb_t
            + cell_y
            + match (it.margin.top, it.margin.bottom) {
                (None, None) => (free_y / 2.0).max(0.0),
                (None, Some(_)) => free_y.max(0.0),
                (Some(_), None) => mt,
                (Some(_), Some(_)) => match it.align_self {
                    AlignV2::Start | AlignV2::Stretch | AlignV2::Baseline => mt,
                    AlignV2::Center => mt + free_y / 2.0,
                    AlignV2::End => mt + free_y,
                },
            };
    }

    if input.run_mode == RunMode::PerformLayout {
        for (idx, it) in items.iter().enumerate() {
            let cell_w = span_extent(&col_tracks, it.col_start, it.col_span, col_gap);
            let cell_h = span_extent(&row_tracks, it.row_start, it.row_span, row_gap);
            let c_oof_start = ctx.pending_oof.len();
            let l_in = LayoutInput {
                run_mode: RunMode::PerformLayout,
                sizing_mode: SizingMode::InherentSize,
                axis: RequestedAxis::Both,
                known_dimensions: Size { width: Some(it.w), height: Some(it.h) },
                parent_size: Size {
                    width: Some(cell_w),
                    height: if it.cell_h_def { Some(cell_h) } else { None },
                },
                available_space: Size {
                    width: AvailableSpace::Definite(cell_w),
                    height: AvailableSpace::Definite(cell_h),
                },
                vertical_margins_are_collapsible: (false, false),
                definite_height: item_def_h[idx],
            };
            let _ = compute_layout_depth(ctx, it.id, l_in, depth + 1);
            shift_pending_oof(ctx, c_oof_start, it.x, it.y);
            if let Some(slot) = ctx.layouts.get_mut(it.id) {
                slot.location = Point { x: it.x, y: it.y };
                slot.cb_node = id;
            }
        }
    }

    let final_outer = Size {
        width: input.known_dimensions.width.unwrap_or(final_inner_w + pb.width),
        height: input.known_dimensions.height.unwrap_or(final_inner_h + pb.height),
    };
    LayoutOutput {
        size: final_outer,
        content_size: Size {
            width: resolved_grid_w + pb.width,
            height: resolved_grid_h + pb.height,
        },
        first_baseline_y: items.first().and_then(|it| it.baseline_y.map(|b| it.y + b)),
        ..LayoutOutput::default()
    }
}
