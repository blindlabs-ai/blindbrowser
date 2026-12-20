//! Public CSS Grid track width resolution helper.

use super::types::GRID_INF_LIMIT;
use crate::css_cascade::GridTrack;

fn can_maximize_grid_track(
    tracks: &[GridTrack],
    limit: &[u32],
    flex: &[u32],
    has_fr: bool,
    i: usize,
) -> bool {
    if flex.get(i).copied().unwrap_or(0) > 0
        || tracks.get(i).is_some_and(|t| matches!(t, GridTrack::Fr(_) | GridTrack::MinMaxFr(_, _)))
    {
        return false;
    }
    let lim = limit.get(i).copied().unwrap_or(0);
    if tracks.get(i).is_some_and(|t| matches!(t, GridTrack::MinMaxPx(_, _))) {
        return lim < GRID_INF_LIMIT;
    }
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
                flex[idx] = f;
            }
            GridTrack::MinMaxPx(mn, mx) => {
                base[idx] = mn;
                limit[idx] = mx.max(mn);
            }
            GridTrack::MinMaxFr(mn, f) => {
                base[idx] = mn;
                limit[idx] = GRID_INF_LIMIT;
                flex[idx] = f;
            }
            GridTrack::Auto | GridTrack::MinContent | GridTrack::MaxContent => {}
        }
    }
    (base, limit, flex)
}

pub fn resolve_grid_tracks_into(
    tracks: &[GridTrack],
    avail_w: u32,
    col_gap: u32,
    widths: &mut Vec<u32>,
) {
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
