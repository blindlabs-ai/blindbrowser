//! Flexbox, gap, and CSS Grid property declaration handlers.

use std::sync::Arc;

use crate::css_cascade::{
    AlignV2, FlexDirV2, GridAxisPlace, GridLine, GridTrack, JustifyV2, StyleV2,
};
use crate::css_props::parse_flex_flow;
use crate::css_selectors::MediaEnv;
use crate::css_values::{
    eval_length_linear, eval_length_px, is_valid_grid_line_tok, parse_grid_line,
    parse_grid_template_areas, parse_grid_template_lines, parse_grid_template_parts,
    parse_grid_track_specs, parse_grid_tracks, parse_grid_tracks_with_lines, split_top_level,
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
    st.flex_basis_calc = eval_length_linear(tok, st.font_size, env).filter(|c| c.1 != 0.0);
    true
}

fn set_flex_vals(
    st: &mut StyleV2,
    grow: f32,
    shrink: f32,
    basis: Option<u32>,
    pct: Option<f32>,
    calc: Option<(f32, f32)>,
) {
    st.flex_grow = grow.round() as u32;
    st.flex_grow_f32 = grow;
    st.flex_shrink = shrink;
    st.flex_basis = basis;
    st.flex_basis_pct = pct;
    st.flex_basis_calc = calc;
}

fn apply_flex_shorthand(st: &mut StyleV2, low: &str, pw: u32, env: &MediaEnv) -> bool {
    let p = split_top_level(low, b' ');
    match p.as_slice() {
        ["none"] => {
            set_flex_vals(st, 0.0, 0.0, None, None, None);
            true
        }
        ["auto"] => {
            set_flex_vals(st, 1.0, 1.0, None, None, None);
            true
        }
        ["initial"] => {
            set_flex_vals(st, 0.0, 1.0, None, None, None);
            true
        }
        [a] => {
            if let Some(g) = parse_nonneg_f32(a) {
                set_flex_vals(st, g, 1.0, Some(0), None, None);
                true
            } else if let Some((basis, pct)) = parse_flex_basis_val(a, pw, st.font_size, env) {
                let calc = eval_length_linear(a, st.font_size, env).filter(|c| c.1 != 0.0);
                set_flex_vals(st, 1.0, 1.0, basis, pct, calc);
                true
            } else {
                false
            }
        }
        [a, b] => {
            let Some(g) = parse_nonneg_f32(a) else { return false };
            if let Some(s) = parse_nonneg_f32(b) {
                set_flex_vals(st, g, s, Some(0), None, None);
                true
            } else if let Some((basis, pct)) = parse_flex_basis_val(b, pw, st.font_size, env) {
                let calc = eval_length_linear(b, st.font_size, env).filter(|c| c.1 != 0.0);
                set_flex_vals(st, g, 1.0, basis, pct, calc);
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
            let calc = eval_length_linear(c, st.font_size, env).filter(|x| x.1 != 0.0);
            set_flex_vals(st, g, s, basis, pct, calc);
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

fn infer_grid_span(place: &GridAxisPlace) -> u32 {
    match (&place.start, &place.end) {
        (GridLine::Span(n), GridLine::Auto) | (_, GridLine::Span(n)) => (*n).max(1),
        (GridLine::SpanNamed(n, _), GridLine::Auto) | (_, GridLine::SpanNamed(n, _)) => (*n).max(1),
        (GridLine::Line(a), GridLine::Line(b)) if *a > 0 && *b > *a => (*b - *a) as u32,
        _ => 1,
    }
}

fn validate_grid_line_tok(raw: &str) -> bool {
    is_valid_grid_line_tok(raw)
}

fn apply_flex_and_gap(st: &mut StyleV2, k: &str, low: &str, ctx: &ApplyCtx<'_>) -> Option<bool> {
    match k {
        "flex-direction" => match low {
            "row" => {
                st.flex_dir = FlexDirV2::Row;
                Some(true)
            }
            "row-reverse" => {
                st.flex_dir = FlexDirV2::RowReverse;
                Some(true)
            }
            "column" => {
                st.flex_dir = FlexDirV2::Column;
                Some(true)
            }
            "column-reverse" => {
                st.flex_dir = FlexDirV2::ColumnReverse;
                Some(true)
            }
            _ => Some(false),
        },
        "flex-wrap" => match low {
            "nowrap" => {
                st.flex_wrap = false;
                st.flex_wrap_reverse = false;
                Some(true)
            }
            "wrap" => {
                st.flex_wrap = true;
                st.flex_wrap_reverse = false;
                Some(true)
            }
            "wrap-reverse" => {
                st.flex_wrap = true;
                st.flex_wrap_reverse = true;
                Some(true)
            }
            _ => Some(false),
        },
        "flex-flow" => {
            let Some((dir, wrap, wrap_rev)) = parse_flex_flow(low) else {
                return Some(false);
            };
            st.flex_dir = dir;
            st.flex_wrap = wrap;
            st.flex_wrap_reverse = wrap_rev;
            Some(true)
        }
        "flex-grow" => {
            let Some(g) = parse_nonneg_f32(low) else {
                return Some(false);
            };
            st.flex_grow = g.round() as u32;
            st.flex_grow_f32 = g;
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
        "order" => {
            if let Ok(ord) = low.parse::<i32>() {
                st.order = ord;
                Some(true)
            } else {
                Some(false)
            }
        }
        "justify-content" => {
            st.justify = match low {
                "flex-start" | "start" | "normal" | "left" => JustifyV2::Start,
                "center" => JustifyV2::Center,
                "flex-end" | "end" | "right" => JustifyV2::End,
                "space-between" => JustifyV2::SpaceBetween,
                "space-around" => JustifyV2::SpaceAround,
                "space-evenly" => JustifyV2::SpaceEvenly,
                _ => return Some(false),
            };
            Some(true)
        }
        "align-items" => {
            st.align = match low {
                "flex-start" | "start" | "self-start" => AlignV2::Start,
                "center" => AlignV2::Center,
                "flex-end" | "end" | "self-end" => AlignV2::End,
                "stretch" | "normal" => AlignV2::Stretch,
                "baseline" => AlignV2::Baseline,
                _ => return Some(false),
            };
            Some(true)
        }
        "align-self" => {
            st.align_self = match low {
                "auto" => None,
                "flex-start" | "start" | "self-start" => Some(AlignV2::Start),
                "center" => Some(AlignV2::Center),
                "flex-end" | "end" | "self-end" => Some(AlignV2::End),
                "stretch" | "normal" => Some(AlignV2::Stretch),
                "baseline" => Some(AlignV2::Baseline),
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
            if matches!(low, "none" | "initial" | "unset") {
                st.grid_auto_fit = false;
                st.grid_cols.clear();
                st.grid_cols_spec.clear();
                st.grid_col_line_names.clear();
                return Some(true);
            }
            let Some(tracks) = validate_grid_tracks(low, ctx.pw, st.font_size, ctx.env) else {
                return Some(false);
            };
            let (parsed_t, line_names) =
                parse_grid_tracks_with_lines(low, ctx.pw, st.font_size, ctx.env);
            st.grid_auto_fit = low.contains("auto-fit");
            st.grid_cols = if parsed_t.len() == tracks.len() { parsed_t } else { tracks };
            st.grid_col_line_names = line_names;
            if let Some(cleaned) = strip_grid_line_brackets(low) {
                st.grid_cols_spec = parse_grid_track_specs(&cleaned, ctx.pw, st.font_size, ctx.env);
            }
            Some(true)
        }
        "grid-template-rows" => {
            if matches!(low, "none" | "initial" | "unset") {
                st.grid_rows.clear();
                st.grid_rows_spec.clear();
                st.grid_row_line_names.clear();
                return Some(true);
            }
            let Some(tracks) = validate_grid_tracks(low, ctx.pw, st.font_size, ctx.env) else {
                return Some(false);
            };
            let (parsed_t, line_names) =
                parse_grid_tracks_with_lines(low, ctx.pw, st.font_size, ctx.env);
            st.grid_rows = if parsed_t.len() == tracks.len() { parsed_t } else { tracks };
            st.grid_row_line_names = line_names;
            if let Some(cleaned) = strip_grid_line_brackets(low) {
                st.grid_rows_spec = parse_grid_track_specs(&cleaned, ctx.pw, st.font_size, ctx.env);
            }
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
            if matches!(low, "none" | "initial" | "unset") {
                st.grid_rows.clear();
                st.grid_cols.clear();
                st.grid_rows_spec.clear();
                st.grid_cols_spec.clear();
                st.grid_row_line_names.clear();
                st.grid_col_line_names.clear();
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
            let (row_names, col_names) =
                parse_grid_template_lines(raw, ctx.pw, st.font_size, ctx.env);
            st.grid_rows = rows;
            st.grid_cols = cols;
            st.grid_rows_spec.clear();
            st.grid_cols_spec.clear();
            st.grid_row_line_names = row_names;
            st.grid_col_line_names = col_names;
            st.grid_areas = areas;
            Some(true)
        }
        "grid-auto-rows" | "grid-auto-columns" => {
            let dst = if k == "grid-auto-rows" {
                &mut st.grid_auto_rows
            } else {
                &mut st.grid_auto_cols
            };
            if matches!(low, "initial" | "unset" | "inherit") {
                dst.clear();
                return Some(true);
            }
            if low == "none" || low.contains("repeat(") || low.contains('[') {
                return Some(false);
            }
            let Some(tracks) = validate_grid_tracks(low, ctx.pw, st.font_size, ctx.env) else {
                return Some(false);
            };
            *dst = tracks;
            Some(true)
        }
        "grid-auto-flow" => {
            let toks = split_top_level(low, b' ');
            if toks.is_empty() || !toks.iter().all(|t| matches!(*t, "row" | "column" | "dense")) {
                return Some(false);
            }
            st.grid_auto_flow_col = toks.contains(&"column");
            st.grid_auto_flow_dense = toks.contains(&"dense");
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
                st.grid_col_span = infer_grid_span(&st.grid_col);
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
            st.grid_col_span = infer_grid_span(&st.grid_col);
            Some(true)
        }
        "grid-column-start" => {
            if !validate_grid_line_tok(raw) {
                return Some(false);
            }
            st.grid_col.start = parse_grid_line(raw);
            st.grid_col_span = infer_grid_span(&st.grid_col);
            Some(true)
        }
        "grid-column-end" => {
            if !validate_grid_line_tok(raw) {
                return Some(false);
            }
            st.grid_col.end = parse_grid_line(raw);
            st.grid_col_span = infer_grid_span(&st.grid_col);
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
