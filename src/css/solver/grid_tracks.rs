//! W3C CSS Grid track expansion, intrinsic/flexible track sizing, and offset helpers.

use crate::css_cascade::GridTrack;

use super::grid::GridItem;
use super::types::{
    apply_min_max_opt, AvailableSpace, LayoutInput, RequestedAxis, RunMode, Size, SizingMode,
    SolverCtx,
};
use super::compute_layout_depth;

pub(super) const GRID_INF_LIMIT: u32 = u32::MAX / 2;

#[derive(Clone, Copy)]
pub(super) struct TrackSize {
    pub(super) spec: GridTrack,
    pub(super) base: f32,
    pub(super) limit: f32,
    pub(super) size: f32,
    pub(super) collapsed: bool,
}

impl TrackSize {
    pub(super) fn new(spec: GridTrack) -> Self {
        Self { spec, base: 0.0, limit: 0.0, size: 0.0, collapsed: false }
    }
}

pub(super) fn auto_fit_expand_avail(
    known_inner: Option<f32>,
    min_inner: Option<f32>,
    max_inner: Option<f32>,
) -> (AvailableSpace, bool) {
    if let Some(v) = known_inner.or(max_inner) {
        let clamped = apply_min_max_opt(v, min_inner, max_inner).max(0.0);
        (AvailableSpace::Definite(clamped), false)
    } else if let Some(mn) = min_inner {
        (AvailableSpace::Definite(mn.max(0.0)), true)
    } else {
        (AvailableSpace::MaxContent, false)
    }
}

pub(super) fn expand_track_specs(
    specs: &[crate::css_cascade::GridTrackSpec],
    fallback: &[GridTrack],
    avail_inner: AvailableSpace,
    gap: f32,
    min_strategy: bool,
) -> (Vec<GridTrack>, Vec<bool>) {
    use crate::css_cascade::GridTrackSpec;
    if specs.is_empty() {
        let mask = vec![false; fallback.len()];
        return (fallback.to_vec(), mask);
    }
    let mut fixed_non_auto = 0.0f32;
    let mut non_auto_cnt = 0usize;
    for sp in specs {
        if let GridTrackSpec::Track(tr) = sp {
            non_auto_cnt += 1;
            fixed_non_auto += track_min_len(*tr, avail_inner.into_option());
        }
    }
    let mut tracks = Vec::new();
    let mut auto_fit_mask = Vec::new();
    for sp in specs {
        match sp {
            GridTrackSpec::Track(tr) => {
                tracks.push(*tr);
                auto_fit_mask.push(false);
            }
            GridTrackSpec::AutoRepeat { is_fit, pattern } => {
                if pattern.is_empty() {
                    continue;
                }
                let reps = match avail_inner {
                    AvailableSpace::Definite(av) => {
                        let pat_len = pattern.len() as f32;
                        let pat_min: f32 = pattern
                            .iter()
                            .map(|t| track_min_len(*t, Some(av)))
                            .sum::<f32>()
                            + (pat_len - 1.0).max(0.0) * gap;
                        let used = fixed_non_auto + (non_auto_cnt as f32) * gap;
                        let rem = (av - used).max(0.0);
                        let denom = (pat_min + gap).max(1.0);
                        let raw = (rem + gap) / denom;
                        let cnt = if min_strategy { raw.ceil() } else { raw.floor() } as usize;
                        cnt.max(1).min(64)
                    }
                    _ => 1,
                };
                for _ in 0..reps {
                    for &t in pattern {
                        tracks.push(t);
                        auto_fit_mask.push(*is_fit);
                    }
                }
            }
        }
    }
    (tracks, auto_fit_mask)
}

#[inline]
pub(super) fn track_min_len(tr: GridTrack, avail: Option<f32>) -> f32 {
    match tr {
        GridTrack::Px(p) | GridTrack::MinMaxPx(p, _) | GridTrack::MinMaxFr(p, _) => p as f32,
        GridTrack::Pct(p) => avail.map_or(0.0, |a| a * (p as f32) / 100.0),
        _ => 0.0,
    }
}

#[inline]
pub(super) fn is_flex_track(tr: GridTrack) -> Option<f32> {
    match tr {
        GridTrack::Fr(f) | GridTrack::MinMaxFr(_, f) => Some((f as f32) / 100.0),
        _ => None,
    }
}

#[inline]
pub(super) fn is_intrinsic_track(tr: GridTrack, avail_def: bool, for_max: bool) -> bool {
    match tr {
        GridTrack::Auto | GridTrack::MinContent | GridTrack::MaxContent => true,
        GridTrack::Pct(_) => !avail_def,
        GridTrack::MinMaxPx(_, hi) => for_max && hi >= GRID_INF_LIMIT,
        _ => false,
    }
}

pub(super) fn size_grid_tracks(
    ctx: &mut SolverCtx<'_>,
    tracks: &mut [TrackSize],
    items: &[GridItem],
    is_cols: bool,
    avail_space: AvailableSpace,
    shrink_auto: bool,
    axis_min_max: (Option<f32>, Option<f32>),
    parent_inner: Size<Option<f32>>,
    gaps: (f32, f32),
    resolved_cols: Option<&[TrackSize]>,
    depth: usize,
) {
    let (gap, other_gap) = gaps;
    let avail_opt = avail_space.into_option();
    let avail_def = avail_opt.is_some();

    for tr in tracks.iter_mut() {
        if tr.collapsed {
            tr.base = 0.0;
            tr.limit = 0.0;
            tr.size = 0.0;
            continue;
        }
        match tr.spec {
            GridTrack::Px(p) => {
                tr.base = p as f32;
                tr.limit = p as f32;
            }
            GridTrack::Pct(p) => {
                if let Some(av) = avail_opt {
                    let v = av * (p as f32) / 100.0;
                    tr.base = v;
                    tr.limit = v;
                } else {
                    tr.base = 0.0;
                    tr.limit = f32::INFINITY;
                }
            }
            GridTrack::MinMaxPx(lo, hi) => {
                tr.base = lo as f32;
                tr.limit = if hi >= GRID_INF_LIMIT {
                    f32::INFINITY
                } else {
                    (hi as f32).max(lo as f32)
                };
            }
            GridTrack::MinMaxFr(lo, _) => {
                tr.base = lo as f32;
                tr.limit = f32::INFINITY;
            }
            GridTrack::Fr(_) | GridTrack::Auto | GridTrack::MinContent | GridTrack::MaxContent => {
                tr.base = 0.0;
                tr.limit = f32::INFINITY;
            }
        }
    }

    let max_span = items
        .iter()
        .map(|it| if is_cols { it.col_span } else { it.row_span })
        .max()
        .unwrap_or(1);

    let mut item_contribs: Vec<(f32, f32, f32)> = Vec::with_capacity(items.len());
    for it in items {
        let (min_c, max_c, min_floor) = measure_grid_item_contrib(
            ctx,
            it,
            is_cols,
            parent_inner,
            resolved_cols,
            other_gap,
            depth,
        );
        item_contribs.push((min_c, max_c, min_floor));
    }

    for span_len in 1..=max_span {
        for (idx, it) in items.iter().enumerate() {
            let (start, span) = if is_cols {
                (it.col_start, it.col_span)
            } else {
                (it.row_start, it.row_span)
            };
            if span != span_len {
                continue;
            }
            let end = (start + span).min(tracks.len());
            if tracks[start..end]
                .iter()
                .any(|t| !t.collapsed && is_flex_track(t.spec).is_some())
            {
                continue;
            }
            let (min_c, max_c, min_floor) = item_contribs[idx];
            let has_intrinsic_min = tracks[start..end]
                .iter()
                .any(|t| !t.collapsed && is_intrinsic_track(t.spec, avail_def, false));
            let has_intrinsic_max = tracks[start..end]
                .iter()
                .any(|t| !t.collapsed && is_intrinsic_track(t.spec, avail_def, true));

            let gap_span = (end.saturating_sub(start).saturating_sub(1) as f32) * gap;
            if has_intrinsic_min {
                let cur_base: f32 = tracks[start..end].iter().map(|t| t.base).sum();
                let need_min = tracks[start..end]
                    .iter()
                    .any(|t| matches!(t.spec, GridTrack::MinContent | GridTrack::MaxContent));
                let target = if need_min { min_c } else { min_floor };
                let extra = (target - gap_span - cur_base).max(0.0);
                if extra > 0.0 {
                    let targets: Vec<usize> = (start..end)
                        .filter(|&k| {
                            !tracks[k].collapsed
                                && is_intrinsic_track(tracks[k].spec, avail_def, false)
                        })
                        .collect();
                    let each = extra / targets.len().max(1) as f32;
                    for k in targets {
                        tracks[k].base += each;
                    }
                }
            }
            if has_intrinsic_max {
                let target_lim = if tracks[start..end]
                    .iter()
                    .any(|t| t.spec == GridTrack::MinContent)
                    && !tracks[start..end]
                        .iter()
                        .any(|t| matches!(t.spec, GridTrack::Auto | GridTrack::MaxContent))
                {
                    min_c
                } else {
                    max_c
                };
                let cur_lim: f32 = tracks[start..end]
                    .iter()
                    .map(|t| if t.limit.is_finite() { t.limit } else { t.base })
                    .sum();
                let extra = (target_lim - gap_span - cur_lim).max(0.0);
                if extra > 0.0 {
                    let targets: Vec<usize> = (start..end)
                        .filter(|&k| {
                            !tracks[k].collapsed
                                && is_intrinsic_track(tracks[k].spec, avail_def, true)
                        })
                        .collect();
                    let each = extra / targets.len().max(1) as f32;
                    for k in targets {
                        if tracks[k].limit.is_infinite() {
                            tracks[k].limit = tracks[k].base + each;
                        } else {
                            tracks[k].limit += each;
                        }
                    }
                }
            }
            for tr in &mut tracks[start..end] {
                if tr.limit < tr.base {
                    tr.limit = tr.base;
                }
            }
        }
    }

    for tr in tracks.iter_mut() {
        if tr.limit < tr.base {
            tr.limit = tr.base;
        }
        tr.size = tr.base;
    }

    let has_fr = tracks.iter().any(|t| !t.collapsed && is_flex_track(t.spec).is_some());
    let active_gaps = active_gap_sum(tracks, gap);
    if let Some(av) = avail_opt {
        let mut free = av - active_gaps - tracks.iter().map(|t| t.base).sum::<f32>();
        if free > 0.0 {
            let mut growable: Vec<usize> = tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| {
                    !t.collapsed
                        && is_flex_track(t.spec).is_none()
                        && t.limit.is_finite()
                        && t.limit > t.base
                        && !(has_fr && t.spec == GridTrack::Auto)
                })
                .map(|(i, _)| i)
                .collect();
            while free > 0.01 && !growable.is_empty() {
                let share = free / growable.len() as f32;
                let mut next = Vec::new();
                for i in growable {
                    let room = (tracks[i].limit - tracks[i].size).max(0.0);
                    let add = share.min(room);
                    tracks[i].size += add;
                    free -= add;
                    if tracks[i].limit - tracks[i].size > 0.01 {
                        next.push(i);
                    }
                }
                growable = next;
            }
        }
    } else if avail_space == AvailableSpace::MaxContent {
        for tr in tracks.iter_mut() {
            if !tr.collapsed && is_flex_track(tr.spec).is_none() && tr.limit.is_finite() {
                tr.size = tr.limit.max(tr.base);
            }
        }
    }

    for tr in tracks.iter_mut() {
        if tr.limit.is_infinite() {
            tr.limit = tr.base;
        }
    }

    let flex_indices: Vec<usize> = tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.collapsed && is_flex_track(t.spec).is_some())
        .map(|(i, _)| i)
        .collect();
    if !flex_indices.is_empty() {
        let fr_unit = if let Some(av) = avail_opt.filter(|_| !shrink_auto) {
            let used: f32 = tracks
                .iter()
                .filter(|t| !t.collapsed)
                .map(|t| if is_flex_track(t.spec).is_some() { t.base } else { t.size })
                .sum::<f32>()
                + active_gaps;
            if av - used <= 0.0 {
                0.0
            } else {
                find_size_of_fr_slice(tracks, av, gap)
            }
        } else if is_cols && avail_space == AvailableSpace::MinContent {
            0.0
        } else {
            let mut fr = tracks
                .iter()
                .filter(|t| !t.collapsed)
                .filter_map(|t| {
                    is_flex_track(t.spec).map(|f| if f > 1.0 { t.base / f } else { t.base })
                })
                .fold(0.0f32, f32::max);
            for (idx, it) in items.iter().enumerate() {
                let (start, span) = if is_cols {
                    (it.col_start, it.col_span)
                } else {
                    (it.row_start, it.row_span)
                };
                let end = (start + span).min(tracks.len());
                if tracks[start..end]
                    .iter()
                    .any(|t| !t.collapsed && is_flex_track(t.spec).is_some())
                {
                    let span_fr =
                        find_size_of_fr_slice(&tracks[start..end], item_contribs[idx].1, gap);
                    fr = fr.max(span_fr);
                }
            }
            let hyp_grid = active_gaps
                + tracks
                    .iter()
                    .filter(|t| !t.collapsed)
                    .map(|t| {
                        if let Some(f) = is_flex_track(t.spec) {
                            t.base.max(f * fr)
                        } else {
                            t.size
                        }
                    })
                    .sum::<f32>();
            if axis_min_max.0.is_some_and(|mn| hyp_grid < mn) {
                find_size_of_fr_slice(tracks, axis_min_max.0.unwrap_or(0.0), gap)
            } else if axis_min_max.1.is_some_and(|mx| hyp_grid > mx) {
                find_size_of_fr_slice(tracks, axis_min_max.1.unwrap_or(0.0), gap)
            } else {
                fr
            }
        };
        for &fi in &flex_indices {
            let fr = is_flex_track(tracks[fi].spec).unwrap_or(0.0);
            let grown = if fr <= 0.0 { 0.0 } else { fr * fr_unit };
            tracks[fi].size = grown.max(tracks[fi].base);
        }
    }

    if let Some(av) = avail_opt {
        if flex_indices.is_empty() && !shrink_auto {
            let auto_indices: Vec<usize> = tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| !t.collapsed && t.spec == GridTrack::Auto)
                .map(|(i, _)| i)
                .collect();
            if !auto_indices.is_empty() {
                let used: f32 = tracks.iter().map(|t| t.size).sum::<f32>() + active_gaps;
                let free = (av - used).max(0.0);
                if free > 0.01 {
                    let share = free / auto_indices.len() as f32;
                    for idx in auto_indices {
                        tracks[idx].size += share;
                    }
                }
            }
        }
    }
}

pub(super) fn measure_grid_item_contrib(
    ctx: &mut SolverCtx<'_>,
    it: &GridItem,
    is_cols: bool,
    parent_inner: Size<Option<f32>>,
    resolved_cols: Option<&[TrackSize]>,
    col_gap: f32,
    depth: usize,
) -> (f32, f32, f32) {
    let m_h = it.margin.left.unwrap_or(0.0) + it.margin.right.unwrap_or(0.0);
    let m_v = it.margin.top.unwrap_or(0.0) + it.margin.bottom.unwrap_or(0.0);
    let (m_axis, other_avail, other_known) = if is_cols {
        (m_h, AvailableSpace::MaxContent, it.style_known.height)
    } else {
        let cell_w = resolved_cols
            .map(|cols| span_extent(cols, it.col_start, it.col_span, col_gap))
            .unwrap_or(0.0);
        let cw = apply_min_max_opt(
            (cell_w - m_h).max(0.0),
            it.min_sz.width,
            it.max_sz.width,
        )
        .max(it.pb.width);
        let stretch_w = it.auto_w
            && it.style_known.width.is_none()
            && it.margin.left.is_some()
            && it.margin.right.is_some();
        (
            m_v,
            AvailableSpace::Definite(cw),
            it.style_known.width.or(if stretch_w { Some(cw) } else { None }),
        )
    };

    if let Some(explicit) = if is_cols { it.style_known.width } else { it.style_known.height } {
        let clamped = apply_min_max_opt(
            explicit,
            if is_cols { it.min_sz.width } else { it.min_sz.height },
            if is_cols { it.max_sz.width } else { it.max_sz.height },
        );
        return (clamped + m_axis, clamped + m_axis, clamped + m_axis);
    }

    let sizing_mode = if !is_cols && it.has_aspect_ratio && other_known.is_some() {
        SizingMode::InherentSize
    } else {
        SizingMode::ContentSize
    };
    let min_in = LayoutInput {
        run_mode: RunMode::ComputeSize,
        sizing_mode,
        axis: if is_cols { RequestedAxis::Horizontal } else { RequestedAxis::Vertical },
        known_dimensions: Size::from_axes(is_cols, None, other_known),
        parent_size: parent_inner,
        available_space: Size::from_axes(is_cols, AvailableSpace::MinContent, other_avail),
        vertical_margins_are_collapsible: (false, false),
        definite_height: false,
    };
    let max_in = LayoutInput {
        available_space: Size::from_axes(is_cols, AvailableSpace::MaxContent, other_avail),
        ..min_in
    };
    let min_sz = compute_layout_depth(ctx, it.id, min_in, depth + 1).size.main(is_cols);
    let max_sz = compute_layout_depth(ctx, it.id, max_in, depth + 1).size.main(is_cols);

    let (mn_opt, mx_opt) = if is_cols {
        (it.min_sz.width, it.max_sz.width)
    } else {
        (it.min_sz.height, it.max_sz.height)
    };
    let min_c = apply_min_max_opt(min_sz, mn_opt, mx_opt) + m_axis;
    let max_c = apply_min_max_opt(max_sz, mn_opt, mx_opt).max(min_sz) + m_axis;
    let floor_c = mn_opt.map_or(min_c, |m| m + m_axis);
    (min_c, max_c, floor_c)
}

pub(super) fn active_gap_sum(tracks: &[TrackSize], gap: f32) -> f32 {
    let active = tracks.iter().filter(|t| !t.collapsed).count();
    active.saturating_sub(1) as f32 * gap
}

pub(super) fn total_track_extent(tracks: &[TrackSize], gap: f32) -> f32 {
    tracks.iter().map(|t| t.size).sum::<f32>() + active_gap_sum(tracks, gap)
}

pub(super) fn compute_track_offsets(tracks: &[TrackSize], gap: f32) -> Vec<f32> {
    let mut out = Vec::with_capacity(tracks.len());
    let mut cur = 0.0f32;
    let mut seen_active = false;
    for tr in tracks {
        if !tr.collapsed && seen_active {
            cur += gap;
        }
        out.push(cur);
        if !tr.collapsed {
            cur += tr.size;
            seen_active = true;
        }
    }
    out
}

pub(super) fn span_extent(tracks: &[TrackSize], start: usize, span: usize, gap: f32) -> f32 {
    let end = (start + span).min(tracks.len());
    let mut sum = 0.0f32;
    let mut active = 0usize;
    for tr in &tracks[start..end] {
        if !tr.collapsed {
            sum += tr.size;
            active += 1;
        }
    }
    sum + active.saturating_sub(1) as f32 * gap
}

fn find_size_of_fr_slice(tracks: &[TrackSize], space_to_fill: f32, gap: f32) -> f32 {
    if space_to_fill <= 0.0 {
        return 0.0;
    }
    let active_gaps = active_gap_sum(tracks, gap);
    let mut hyp_fr = f32::INFINITY;
    let mut prev_hyp_fr;
    for _ in 0..=tracks.len() {
        let mut used = active_gaps;
        let mut fr_sum = 0.0f32;
        for tr in tracks {
            if tr.collapsed {
                continue;
            }
            if let Some(fr) = is_flex_track(tr.spec) {
                if fr > 0.0 && fr * hyp_fr >= tr.base {
                    fr_sum += fr;
                    continue;
                }
            }
            used += tr.size;
        }
        let leftover = (space_to_fill - used).max(0.0);
        prev_hyp_fr = hyp_fr;
        hyp_fr = leftover / fr_sum.max(1.0);
        let valid = tracks.iter().all(|tr| {
            if tr.collapsed {
                return true;
            }
            if let Some(fr) = is_flex_track(tr.spec) {
                fr <= 0.0 || fr * hyp_fr >= tr.base || fr * prev_hyp_fr < tr.base
            } else {
                true
            }
        });
        if valid {
            break;
        }
    }
    hyp_fr.max(0.0)
}
