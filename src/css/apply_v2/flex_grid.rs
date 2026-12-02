//! Flexbox, gap, and CSS Grid property declaration handlers.

use std::sync::Arc;

use crate::css_cascade::{
    AlignV2, FlexDirV2, GridAxisPlace, GridLine, GridTrack, JustifyV2, StyleV2,
};
use crate::css_selectors::MediaEnv;
use crate::css_values::{
    eval_length_px, parse_grid_line, parse_grid_template_areas, parse_grid_template_parts,
    parse_grid_tracks, split_top_level,
};

use super::types::{parse_nonneg_f32, parse_pct_len, ApplyCtx};

fn parse_flex_basis_val(
    tok: &str,
    pw: u32,
    fs: u32,
    env: &MediaEnv,
) -> Option<(Option<u32>, Option<f32>)> {
    if matches!(tok, "auto" | "content") {
        return Some((None, None));
    }
    eval_length_px(tok, pw, fs, env).map(|px| (Some(px.max(0) as u32), parse_pct_len(tok)))
}

fn apply_flex_basis_tok(st: &mut StyleV2, tok: &str, pw: u32, env: &MediaEnv) -> bool {
    let Some((basis, pct)) = parse_flex_basis_val(tok, pw, st.font_size, env) else {
        return false;
    };
    st.flex_basis = basis;
    st.flex_basis_pct = pct;
    true
}

fn apply_flex_shorthand(st: &mut StyleV2, low: &str, pw: u32, env: &MediaEnv) -> bool {
    let p = split_top_level(low, b' ');
    match p.as_slice() {
        ["none"] => {
            st.flex_grow = 0;
            st.flex_shrink = 0.0;
            st.flex_basis = None;
            st.flex_basis_pct = None;
            true
        }
        ["auto"] => {
            st.flex_grow = 1;
            st.flex_shrink = 1.0;
            st.flex_basis = None;
            st.flex_basis_pct = None;
            true
        }
        ["initial"] => {
            st.flex_grow = 0;
            st.flex_shrink = 1.0;
            st.flex_basis = None;
            st.flex_basis_pct = None;
            true
        }
        [a] => {
            if let Some(g) = parse_nonneg_f32(a) {
                st.flex_grow = g.round() as u32;
                st.flex_shrink = 1.0;
                st.flex_basis = Some(0);
                st.flex_basis_pct = None;
                true
            } else if let Some((basis, pct)) = parse_flex_basis_val(a, pw, st.font_size, env) {
                st.flex_grow = 1;
                st.flex_shrink = 1.0;
                st.flex_basis = basis;
                st.flex_basis_pct = pct;
                true
            } else {
                false
            }
        }
        [a, b] => {
            let Some(g) = parse_nonneg_f32(a) else { return false };
            if let Some(s) = parse_nonneg_f32(b) {
                st.flex_grow = g.round() as u32;
                st.flex_shrink = s;
                st.flex_basis = Some(0);
                st.flex_basis_pct = None;
                true
            } else if let Some((basis, pct)) = parse_flex_basis_val(b, pw, st.font_size, env) {
                st.flex_grow = g.round() as u32;
                st.flex_shrink = 1.0;
                st.flex_basis = basis;
                st.flex_basis_pct = pct;
                true
            } else {
                false
            }
        }
        [a, b, c] => {
            let (Some(g), Some(s)) = (parse_nonneg_f32(a), parse_nonneg_f32(b)) else {
                return false;
            };
            let Some((basis, pct)) = parse_flex_basis_val(c, pw, st.font_size, env) else {
                return false;
            };
            st.flex_grow = g.round() as u32;
            st.flex_shrink = s;
            st.flex_basis = basis;
            st.flex_basis_pct = pct;
            true
        }
        _ => false,
    }
}

fn strip_grid_line_brackets(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(raw.len());
    let mut quote = '\0';
    let mut esc = false;
    let mut b_depth = 0usize;
    for ch in raw.chars() {
        if esc {
            esc = false;
            if b_depth == 0 {
                out.push(ch);
            }
            continue;
        }
        if quote != '\0' {
            if ch == '\\' {
                esc = true;
            } else if ch == quote {
                quote = '\0';
            }
            if b_depth == 0 {
                out.push(ch);
            }
            continue;
        }
        match ch {
            '"' | '\'' if b_depth == 0 => {
                quote = ch;
                out.push(ch);
            }
            '[' => {
                if b_depth == 0 {
                    out.push(' ');
                }
                b_depth = b_depth.saturating_add(1);
            }
            ']' => {
                if b_depth == 0 {
                    return None;
                }
                b_depth = b_depth.saturating_sub(1);
                if b_depth == 0 {
                    out.push(' ');
                }
            }
            _ if b_depth == 0 => out.push(ch),
            _ => {}
        }
    }
    (b_depth == 0 && quote == '\0').then_some(out)
}

fn validate_grid_tracks(low: &str, pw: u32, fs: u32, env: &MediaEnv) -> Option<Vec<GridTrack>> {
    if low == "none" {
        return Some(Vec::new());
    }
    let cleaned = strip_grid_line_brackets(low)?;
    let toks = split_top_level(&cleaned, b' ');
    if toks.is_empty() {
        return None;
    }
    for tok in toks {
        if parse_grid_tracks(tok, pw, fs, env).is_empty() {
            return None;
        }
    }
    let parsed = parse_grid_tracks(&cleaned, pw, fs, env);
    (!parsed.is_empty()).then_some(parsed)
}

fn infer_grid_span(place: GridAxisPlace) -> u32 {
    match (place.start, place.end) {
        (GridLine::Span(n), GridLine::Auto) | (_, GridLine::Span(n)) => n.max(1),
        (GridLine::Line(a), GridLine::Line(b)) if a > 0 && b > a => (b - a) as u32,
        _ => 1,
    }
}

fn validate_grid_line_tok(raw: &str) -> bool {
    let t = raw.trim();
    if t.is_empty() {
        return false;
    }
    if t.eq_ignore_ascii_case("auto") {
        return true;
    }
    let low = t.to_ascii_lowercase();
    if let Some(rest) = low.strip_prefix("span") {
        let mut parts = rest.split_whitespace();
        return parts.next().is_some_and(|p| p.parse::<u32>().is_ok_and(|n| n > 0))
            && parts.next().is_none();
    }
    if let Ok(n) = t.parse::<i32>() {
        return n != 0;
    }
    t.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn apply_flex_and_gap(st: &mut StyleV2, k: &str, low: &str, ctx: &ApplyCtx<'_>) -> Option<bool> {
    match k {
        "flex-direction" => match low {
            "row" | "row-reverse" => {
                st.flex_dir = FlexDirV2::Row;
                Some(true)
            }
            "column" | "column-reverse" => {
                st.flex_dir = FlexDirV2::Column;
                Some(true)
            }
            _ => Some(false),
        },
        "flex-wrap" => match low {
            "nowrap" => {
                st.flex_wrap = false;
                Some(true)
            }
            "wrap" | "wrap-reverse" => {
                st.flex_wrap = true;
                Some(true)
            }
            _ => Some(false),
        },
        "flex-grow" => {
            let Some(g) = parse_nonneg_f32(low) else {
                return Some(false);
            };
            st.flex_grow = g.round() as u32;
            Some(true)
        }
        "flex-shrink" => {
            let Some(s) = parse_nonneg_f32(low) else {
                return Some(false);
            };
            st.flex_shrink = s;
            Some(true)
        }
        "flex-basis" => Some(apply_flex_basis_tok(st, low, ctx.pw, ctx.env)),
        "flex" => Some(apply_flex_shorthand(st, low, ctx.pw, ctx.env)),
        "justify-content" => {
            st.justify = match low {
                "flex-start" | "start" | "normal" | "left" => JustifyV2::Start,
                "center" => JustifyV2::Center,
                "flex-end" | "end" | "right" => JustifyV2::End,
                "space-between" => JustifyV2::SpaceBetween,
                "space-around" | "space-evenly" => JustifyV2::SpaceAround,
                _ => return Some(false),
            };
            Some(true)
        }
        "align-items" => {
            st.align = match low {
                "flex-start" | "start" | "self-start" => AlignV2::Start,
                "center" => AlignV2::Center,
                "flex-end" | "end" | "self-end" => AlignV2::End,
                "stretch" | "normal" | "baseline" => AlignV2::Stretch,
                _ => return Some(false),
            };
            Some(true)
        }
        "gap" => {
            let p = split_top_level(low, b' ');
            if p.is_empty() || p.len() > 2 {
                return Some(false);
            }
            let Some(r) = ctx.px_h_or_100(st, p[0]) else {
                return Some(false);
            };
            let c = if let Some(tok2) = p.get(1) {
                let Some(cw) = ctx.px_w(st, tok2) else {
                    return Some(false);
                };
                cw
            } else {
                r
            };
            st.row_gap = r;
            st.col_gap = c;
            Some(true)
        }
        "row-gap" => {
            let Some(g) = ctx.px_h_or_100(st, low) else {
                return Some(false);
            };
            st.row_gap = g;
            Some(true)
        }
        "column-gap" => {
            let Some(g) = ctx.px_w(st, low) else {
                return Some(false);
            };
            st.col_gap = g;
            Some(true)
        }
        _ => None,
    }
}

fn apply_grid_prop(
    st: &mut StyleV2,
    k: &str,
    low: &str,
    raw: &str,
    ctx: &ApplyCtx<'_>,
) -> Option<bool> {
    match k {
        "grid-template-columns" => {
            let Some(tracks) = validate_grid_tracks(low, ctx.pw, st.font_size, ctx.env) else {
                return Some(false);
            };
            st.grid_cols = tracks;
            Some(true)
        }
        "grid-template-rows" => {
            let Some(tracks) = validate_grid_tracks(low, ctx.pw, st.font_size, ctx.env) else {
                return Some(false);
            };
            st.grid_rows = tracks;
            Some(true)
        }
        "grid-template-areas" => {
            if low == "none" {
                st.grid_areas = None;
                Some(true)
            } else if let Some(areas) = parse_grid_template_areas(raw) {
                st.grid_areas = Some(areas);
                Some(true)
            } else {
                Some(false)
            }
        }
        "grid-template" => {
            if low == "none" {
                st.grid_rows.clear();
                st.grid_cols.clear();
                st.grid_areas = None;
                return Some(true);
            }
            let Some(cleaned) = strip_grid_line_brackets(raw) else {
                return Some(false);
            };
            let (rows, cols, areas) =
                parse_grid_template_parts(&cleaned, ctx.pw, st.font_size, ctx.env);
            if rows.is_empty() && cols.is_empty() && areas.is_none() {
                return Some(false);
            }
            st.grid_rows = rows;
            st.grid_cols = cols;
            st.grid_areas = areas;
            Some(true)
        }
        "grid-auto-flow" => {
            let toks = split_top_level(low, b' ');
            if toks.is_empty() || !toks.iter().all(|t| matches!(*t, "row" | "column" | "dense")) {
                return Some(false);
            }
            st.grid_auto_flow_col = toks.contains(&"column");
            Some(true)
        }
        "grid-area" => {
            let trimmed = raw.trim();
            if low == "auto" {
                st.grid_area = None;
                st.grid_col = GridAxisPlace::default();
                st.grid_row = GridAxisPlace::default();
                st.grid_col_span = 1;
                Some(true)
            } else if trimmed.contains('/')
                || trimmed.starts_with(|c: char| c.is_ascii_digit() || c == '-')
                || low.starts_with("span ")
            {
                let parts = split_top_level(trimmed, b'/');
                if parts.is_empty()
                    || parts.len() > 4
                    || !parts.iter().all(|p| validate_grid_line_tok(p))
                {
                    return Some(false);
                }
                st.grid_area = None;
                st.grid_row.start = parts.first().map_or(GridLine::Auto, |s| parse_grid_line(s));
                st.grid_col.start = parts.get(1).map_or(GridLine::Auto, |s| parse_grid_line(s));
                st.grid_row.end = parts.get(2).map_or(GridLine::Auto, |s| parse_grid_line(s));
                st.grid_col.end = parts.get(3).map_or(GridLine::Auto, |s| parse_grid_line(s));
                st.grid_col_span = infer_grid_span(st.grid_col);
                Some(true)
            } else if !trimmed.is_empty()
                && trimmed.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                st.grid_area = Some(Arc::from(trimmed));
                Some(true)
            } else {
                Some(false)
            }
        }
        "grid-column" => {
            let parts = split_top_level(raw, b'/');
            if parts.is_empty()
                || parts.len() > 2
                || !parts.iter().all(|p| validate_grid_line_tok(p))
            {
                return Some(false);
            }
            st.grid_col = GridAxisPlace {
                start: parts.first().map_or(GridLine::Auto, |s| parse_grid_line(s)),
                end: parts.get(1).map_or(GridLine::Auto, |s| parse_grid_line(s)),
            };
            st.grid_col_span = infer_grid_span(st.grid_col);
            Some(true)
        }
        "grid-column-start" => {
            if !validate_grid_line_tok(raw) {
                return Some(false);
            }
            st.grid_col.start = parse_grid_line(raw);
            st.grid_col_span = infer_grid_span(st.grid_col);
            Some(true)
        }
        "grid-column-end" => {
            if !validate_grid_line_tok(raw) {
                return Some(false);
            }
            st.grid_col.end = parse_grid_line(raw);
            st.grid_col_span = infer_grid_span(st.grid_col);
            Some(true)
        }
        "grid-row" => {
            let parts = split_top_level(raw, b'/');
            if parts.is_empty()
                || parts.len() > 2
                || !parts.iter().all(|p| validate_grid_line_tok(p))
            {
                return Some(false);
            }
            st.grid_row = GridAxisPlace {
                start: parts.first().map_or(GridLine::Auto, |s| parse_grid_line(s)),
                end: parts.get(1).map_or(GridLine::Auto, |s| parse_grid_line(s)),
            };
            Some(true)
        }
        "grid-row-start" => {
            if !validate_grid_line_tok(raw) {
                return Some(false);
            }
            st.grid_row.start = parse_grid_line(raw);
            Some(true)
        }
        "grid-row-end" => {
            if !validate_grid_line_tok(raw) {
                return Some(false);
            }
            st.grid_row.end = parse_grid_line(raw);
            Some(true)
        }
        _ => None,
    }
}

pub(super) fn apply_flex_grid_prop(
    st: &mut StyleV2,
    k: &str,
    low: &str,
    raw: &str,
    ctx: &ApplyCtx<'_>,
) -> Option<bool> {
    apply_flex_and_gap(st, k, low, ctx).or_else(|| apply_grid_prop(st, k, low, raw, ctx))
}
