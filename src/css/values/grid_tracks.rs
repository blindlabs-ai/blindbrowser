//! CSS Grid track, template area, and line placement parsers.

use std::sync::Arc;

use crate::css_cascade::{GridAreaDef, GridLine, GridTrack};
use crate::css_selectors::MediaEnv;

use super::length::eval_length_px;
use super::stylesheet::split_top_level;

fn parse_minmax_bound_px(raw: &str, pw: u32, fs: u32, env: &MediaEnv) -> Option<u32> {
    let t = raw.trim();
    if t == "0" {
        return Some(0);
    }
    eval_length_px(t, pw, fs, env).map(|px| px.max(0) as u32)
}

fn parse_single_track(raw: &str, pw: u32, fs: u32, env: &MediaEnv) -> Option<GridTrack> {
    let t = raw.trim();
    if t.starts_with('[') && t.ends_with(']') {
        return None;
    }
    if let Some(inner) = t.strip_prefix("minmax(").and_then(|s| s.strip_suffix(')')) {
        let parts = split_top_level(inner, b',');
        let min_raw = parts.first().map_or("", |s| s.trim());
        let max_raw = parts.get(1).map_or(min_raw, |s| s.trim());
        let min_px = if matches!(min_raw, "auto" | "min-content") {
            Some(0)
        } else {
            parse_minmax_bound_px(min_raw, pw, fs, env)
        };
        if let Some(f) = max_raw
            .strip_suffix("fr")
            .and_then(|n| n.trim().parse::<f32>().ok())
        {
            let fr_val = ((f * 100.0).round() as u32).max(1);
            return Some(GridTrack::MinMaxFr(min_px.unwrap_or(0), fr_val));
        }
        if let Some(max_px) = parse_minmax_bound_px(max_raw, pw, fs, env) {
            let lo = min_px.unwrap_or(0);
            return Some(GridTrack::MinMaxPx(lo, max_px.max(lo)));
        }
        if matches!(max_raw, "auto" | "max-content") {
            return Some(match min_px {
                Some(lo) if lo > 0 => GridTrack::MinMaxPx(lo, u32::MAX / 2),
                _ => GridTrack::Auto,
            });
        }
        return parse_single_track(max_raw, pw, fs, env)
            .or_else(|| parse_single_track(min_raw, pw, fs, env));
    }
    if let Some(inner) = t
        .strip_prefix("fit-content(")
        .and_then(|s| s.strip_suffix(')'))
    {
        if let Some(px) = parse_minmax_bound_px(inner, pw, fs, env) {
            return Some(GridTrack::MinMaxPx(0, px));
        }
        return parse_single_track(inner, pw, fs, env);
    }
    match t {
        "auto" => return Some(GridTrack::Auto),
        "min-content" => return Some(GridTrack::MinContent),
        "max-content" => return Some(GridTrack::MaxContent),
        _ => {}
    }
    if let Some(f) = t
        .strip_suffix("fr")
        .and_then(|n| n.trim().parse::<f32>().ok())
    {
        return Some(GridTrack::Fr(((f * 100.0).round() as u32).max(1)));
    }
    if let Some(p) = t
        .strip_suffix('%')
        .and_then(|n| n.trim().parse::<f32>().ok())
    {
        return Some(GridTrack::Pct(p.round().max(0.0) as u32));
    }
    eval_length_px(t, pw, fs, env).map(|px| GridTrack::Px(px.max(0) as u32))
}

pub(crate) fn parse_grid_tracks(raw: &str, pw: u32, fs: u32, env: &MediaEnv) -> Vec<GridTrack> {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("none") {
        return Vec::new();
    }
    let mut out = Vec::new();
    for tok in split_top_level(trimmed, b' ') {
        if let Some(inner) = tok.strip_prefix("repeat(").and_then(|s| s.strip_suffix(')')) {
            let parts = split_top_level(inner, b',');
            if parts.len() >= 2 {
                let cnt = parts[0]
                    .trim()
                    .parse::<usize>()
                    .unwrap_or_else(|_| {
                        let auto_c = pw / 220;
                        if auto_c < 1 {
                            1
                        } else if auto_c > 4 {
                            4
                        } else {
                            auto_c as usize
                        }
                    })
                    .min(32);
                let sub = parse_grid_tracks(parts[1], pw, fs, env);
                for _ in 0..cnt {
                    out.extend_from_slice(&sub);
                }
                continue;
            }
        }
        if let Some(tr) = parse_single_track(tok, pw, fs, env) {
            out.push(tr);
        }
    }
    out
}

fn unquote_grid_row_tok(tok: &str) -> Option<&str> {
    let t = tok.trim();
    if t.len() >= 2
        && ((t.starts_with('\'') && t.ends_with('\'')) || (t.starts_with('"') && t.ends_with('"')))
    {
        t.get(1..t.len().saturating_sub(1))
    } else {
        None
    }
}

pub(crate) fn parse_grid_template_areas(raw: &str) -> Option<Arc<[GridAreaDef]>> {
    let mut rows: Vec<&str> = Vec::new();
    for tok in split_top_level(raw.trim(), b' ') {
        if let Some(inner) = unquote_grid_row_tok(tok) {
            rows.push(inner);
        }
    }
    build_grid_areas_from_rows(&rows)
}

fn build_grid_areas_from_rows(rows: &[&str]) -> Option<Arc<[GridAreaDef]>> {
    let mut areas: Vec<GridAreaDef> = Vec::new();
    for (r, row_str) in rows.iter().enumerate() {
        for (c, cell) in row_str.split_whitespace().enumerate() {
            if cell.chars().all(|ch| ch == '.') {
                continue;
            }
            if let Some(def) = areas.iter_mut().find(|a| a.name == cell) {
                def.row_start = def.row_start.min(r);
                def.row_end = def.row_end.max(r.saturating_add(1));
                def.col_start = def.col_start.min(c);
                def.col_end = def.col_end.max(c.saturating_add(1));
            } else {
                areas.push(GridAreaDef {
                    name: cell.to_string(),
                    row_start: r,
                    row_end: r.saturating_add(1),
                    col_start: c,
                    col_end: c.saturating_add(1),
                });
            }
        }
    }
    if areas.is_empty() {
        None
    } else {
        Some(Arc::from(areas))
    }
}

pub(crate) fn parse_grid_template_parts(
    raw: &str,
    pw: u32,
    fs: u32,
    env: &MediaEnv,
) -> (Vec<GridTrack>, Vec<GridTrack>, Option<Arc<[GridAreaDef]>>) {
    let trimmed = raw.trim();
    if trimmed.eq_ignore_ascii_case("none") {
        return (Vec::new(), Vec::new(), None);
    }
    let slash_parts = split_top_level(trimmed, b'/');
    let cols = slash_parts
        .get(1)
        .map(|s| parse_grid_tracks(&s.to_ascii_lowercase(), pw, fs, env))
        .unwrap_or_default();
    let left = slash_parts.first().copied().unwrap_or("");
    let toks = split_top_level(left, b' ');
    let has_quoted = toks.iter().any(|t| unquote_grid_row_tok(t).is_some());
    if !has_quoted {
        let rows = parse_grid_tracks(&left.to_ascii_lowercase(), pw, fs, env);
        return (rows, cols, None);
    }
    let mut row_strs: Vec<&str> = Vec::new();
    let mut rows: Vec<GridTrack> = Vec::new();
    let mut saw_row_track = false;
    for tok in toks {
        if let Some(inner) = unquote_grid_row_tok(tok) {
            if rows.len() < row_strs.len() {
                rows.push(GridTrack::Auto);
            }
            row_strs.push(inner);
        } else {
            let low_tok = tok.to_ascii_lowercase();
            if let Some(tr) = parse_single_track(&low_tok, pw, fs, env) {
                saw_row_track = true;
                rows.push(tr);
            }
        }
    }
    if saw_row_track && rows.len() < row_strs.len() {
        rows.resize(row_strs.len(), GridTrack::Auto);
    } else if !saw_row_track {
        rows.clear();
    }
    (rows, cols, build_grid_areas_from_rows(&row_strs))
}

pub(crate) fn parse_grid_line(raw: &str) -> GridLine {
    let t = raw.trim();
    if t.is_empty() || t.eq_ignore_ascii_case("auto") {
        return GridLine::Auto;
    }
    let low = t.to_ascii_lowercase();
    if let Some(rest) = low.strip_prefix("span") {
        for part in rest.split_whitespace() {
            if let Ok(n) = part.parse::<u32>() {
                return GridLine::Span(n.max(1));
            }
        }
        return GridLine::Span(1);
    }
    if let Ok(n) = t.parse::<i32>() {
        if n != 0 {
            return GridLine::Line(n);
        }
    }
    GridLine::Auto
}
