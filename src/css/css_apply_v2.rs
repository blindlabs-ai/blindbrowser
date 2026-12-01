//! CSS3 V2 property declaration application helper (keeps css_cascade.rs <= 245L).

use std::sync::Arc;

use crate::css_cascade::{
    AlignV2, DisplayV2, FlexDirV2, GridAxisPlace, GridLine, JustifyV2, PositionV2, StyleV2,
    TextAlign,
};
use crate::css_props::{parse_aspect_ratio, parse_color, parse_transform_translate};
use crate::css_selectors::MediaEnv;
use crate::css_values::{
    eval_length_px, eval_length_px_opt, parse_edges_v2, parse_grid_line,
    parse_grid_template_areas, parse_grid_template_parts, parse_grid_tracks, split_top_level,
};

fn extract_gradient_color(tok: &str) -> Option<crate::css_layout::ColorRgba> {
    let open = tok.find('(')?;
    let prefix = &tok[..open];
    if !matches!(
        prefix,
        "linear-gradient" | "radial-gradient" | "repeating-linear-gradient" | "repeating-radial-gradient"
    ) || !tok.ends_with(')')
    {
        return None;
    }
    let inner = tok.get(open.saturating_add(1)..tok.len().saturating_sub(1))?;
    let mut fallback = None;
    for stop in split_top_level(inner, b',') {
        for part in split_top_level(stop, b' ') {
            if let Some(c) = parse_color(part) {
                if c.a == 255 {
                    return Some(c);
                }
                if c.a > 0 && fallback.is_none() {
                    fallback = Some(c);
                }
            }
        }
    }
    fallback
}

fn find_color_token(low: &str) -> Option<crate::css_layout::ColorRgba> {
    if let Some(c) = parse_color(low) {
        return Some(c);
    }
    let layers = split_top_level(low, b',');
    for layer in layers.iter().rev() {
        for tok in split_top_level(layer, b' ') {
            if let Some(c) = parse_color(tok) {
                if c.a > 0 {
                    return Some(c);
                }
            }
        }
    }
    for layer in layers.iter().rev() {
        for tok in split_top_level(layer, b' ') {
            if let Some(c) = extract_gradient_color(tok) {
                return Some(c);
            }
        }
    }
    None
}

fn parse_nonneg_f32(raw: &str) -> Option<f32> {
    raw.parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0)
}

fn parse_pct_len(raw: &str) -> Option<f32> {
    raw.strip_suffix('%')
        .and_then(|n| n.trim().parse::<f32>().ok())
        .filter(|v| v.is_finite() && *v >= 0.0)
}

fn apply_flex_basis_tok(st: &mut StyleV2, tok: &str, pw: u32, env: &MediaEnv) {
    if matches!(tok, "auto" | "content") {
        st.flex_basis = None;
        st.flex_basis_pct = None;
        return;
    }
    if let Some(px) = eval_length_px(tok, pw, st.font_size, env) {
        st.flex_basis = Some(px.max(0) as u32);
        st.flex_basis_pct = parse_pct_len(tok);
    }
}

fn apply_flex_shorthand(st: &mut StyleV2, low: &str, pw: u32, env: &MediaEnv) {
    let p = split_top_level(low, b' ');
    match p.as_slice() {
        ["none"] => {
            st.flex_grow = 0;
            st.flex_shrink = 0.0;
            st.flex_basis = None;
            st.flex_basis_pct = None;
        }
        ["auto"] => {
            st.flex_grow = 1;
            st.flex_shrink = 1.0;
            st.flex_basis = None;
            st.flex_basis_pct = None;
        }
        ["initial"] => {
            st.flex_grow = 0;
            st.flex_shrink = 1.0;
            st.flex_basis = None;
            st.flex_basis_pct = None;
        }
        [a] => {
            if let Some(g) = parse_nonneg_f32(a) {
                st.flex_grow = g.round() as u32;
                st.flex_shrink = 1.0;
                st.flex_basis = Some(0);
                st.flex_basis_pct = None;
            } else if let Some(px) = eval_length_px(a, pw, st.font_size, env) {
                st.flex_grow = 1;
                st.flex_shrink = 1.0;
                st.flex_basis = Some(px.max(0) as u32);
                st.flex_basis_pct = parse_pct_len(a);
            }
        }
        [a, b] => {
            let Some(g) = parse_nonneg_f32(a) else { return };
            st.flex_grow = g.round() as u32;
            if let Some(s) = parse_nonneg_f32(b) {
                st.flex_shrink = s;
                st.flex_basis = Some(0);
                st.flex_basis_pct = None;
            } else {
                st.flex_shrink = 1.0;
                apply_flex_basis_tok(st, b, pw, env);
            }
        }
        [a, b, c, ..] => {
            if let (Some(g), Some(s)) = (parse_nonneg_f32(a), parse_nonneg_f32(b)) {
                st.flex_grow = g.round() as u32;
                st.flex_shrink = s;
                apply_flex_basis_tok(st, c, pw, env);
            }
        }
        [] => {}
    }
}

fn apply_width_prop(st: &mut StyleV2, low: &str, pw: u32, env: &MediaEnv) {
    if matches!(low, "fit-content" | "max-content" | "min-content") {
        st.fit_content = true;
        st.width = None;
        st.width_pct = None;
        return;
    }
    st.fit_content = false;
    if low == "auto" {
        st.width = None;
        st.width_pct = None;
        return;
    }
    st.width = eval_length_px(low, pw, st.font_size, env).map(|n| n.max(0) as u32);
    st.width_pct = parse_pct_len(low);
}

fn is_sr_clip_rect(inner: &str) -> bool {
    let sep = if inner.contains(',') { b',' } else { b' ' };
    let parts = split_top_level(inner, sep);
    if parts.len() < 4 {
        return false;
    }
    let parse_px0 = |tok: &str| -> Option<i32> {
        let t = tok.trim();
        if t == "0" {
            return Some(0);
        }
        t.strip_suffix("px").and_then(|n| n.trim().parse::<f32>().ok()).map(|v| v.round() as i32)
    };
    let (Some(t), Some(r), Some(b), Some(l)) = (
        parse_px0(parts[0]),
        parse_px0(parts[1]),
        parse_px0(parts[2]),
        parse_px0(parts[3]),
    ) else {
        return false;
    };
    (t == b && l == r) || (t <= 1 && r <= 1 && b <= 1 && l <= 1)
}

fn infer_grid_span(place: GridAxisPlace) -> u32 {
    match (place.start, place.end) {
        (GridLine::Span(n), GridLine::Auto) | (_, GridLine::Span(n)) => n.max(1),
        (GridLine::Line(a), GridLine::Line(b)) if a > 0 && b > a => (b - a) as u32,
        _ => 1,
    }
}

pub(crate) fn apply_decl_v2(
    st: &mut StyleV2,
    k: &str,
    raw: &str,
    pw: u32,
    ph_opt: Option<u32>,
    parent_fs: u32,
    parent_vis_hidden: bool,
    env: &MediaEnv,
) {
    let low = raw.trim().to_ascii_lowercase();
    let ph_fb = ph_opt.unwrap_or(env.viewport_h);
    let px_w = |v: &str| eval_length_px(v, pw, st.font_size, env).map(|n| n.max(0) as u32);
    let px_h = |v: &str| eval_length_px_opt(v, ph_opt, st.font_size, env).map(|n| n.max(0) as u32);
    match k {
        "display" => {
            st.inline_flex = low == "inline-flex";
            st.display = match low.as_str() {
                "none" => DisplayV2::None,
                "inline" => DisplayV2::Inline,
                "inline-block" => DisplayV2::InlineBlock,
                "flex" | "inline-flex" => DisplayV2::Flex,
                "grid" | "inline-grid" => DisplayV2::Grid,
                "table" => DisplayV2::Table,
                "table-row" => DisplayV2::TableRow,
                "table-cell" => DisplayV2::TableCell,
                _ => DisplayV2::Block,
            };
        }
        "position" => st.position = match low.as_str() {
            "relative" => PositionV2::Relative,
            "absolute" => PositionV2::Absolute,
            "fixed" => PositionV2::Fixed,
            "sticky" => PositionV2::Sticky,
            _ => PositionV2::Static,
        },
        "top" => st.top = eval_length_px_opt(&low, ph_opt, st.font_size, env),
        "left" => st.left = eval_length_px(&low, pw, st.font_size, env),
        "right" => st.right = eval_length_px(&low, pw, st.font_size, env),
        "bottom" => st.bottom = eval_length_px_opt(&low, ph_opt, st.font_size, env),
        "inset" => {
            let p = split_top_level(&low, b' ');
            if !p.is_empty() {
                let t_tok = p.first();
                let r_tok = p.get(1).or_else(|| p.first());
                let b_tok = p.get(2).or_else(|| p.first());
                let l_tok = p.get(3).or_else(|| p.get(1)).or_else(|| p.first());
                st.top = t_tok.and_then(|v| eval_length_px_opt(v, ph_opt, st.font_size, env));
                st.right = r_tok.and_then(|v| eval_length_px(v, pw, st.font_size, env));
                st.bottom = b_tok.and_then(|v| eval_length_px_opt(v, ph_opt, st.font_size, env));
                st.left = l_tok.and_then(|v| eval_length_px(v, pw, st.font_size, env));
            }
        }
        "z-index" => {
            if low == "auto" {
                st.z_index = 0;
                st.z_index_auto = true;
            } else if let Ok(z) = low.parse::<i32>() {
                st.z_index = z;
                st.z_index_auto = false;
            }
        }
        "overflow" => {
            let toks = split_top_level(&low, b' ');
            st.overflow_hidden = toks
                .iter()
                .any(|t| matches!(*t, "hidden" | "clip" | "scroll" | "auto"));
        }
        "overflow-x" | "overflow-y" => {
            if matches!(low.as_str(), "hidden" | "clip" | "scroll" | "auto") {
                st.overflow_hidden = true;
            }
        }
        "text-overflow" => st.text_ellipsis = low == "ellipsis",
        "aspect-ratio" => {
            st.aspect_ratio = if low == "auto" { None } else { parse_aspect_ratio(&low) };
        }
        "transform" | "-webkit-transform" => {
            if low == "none" {
                st.transform_tx = 0;
                st.transform_ty = 0;
                st.transform_tx_pct = 0;
                st.transform_ty_pct = 0;
                st.has_transform = false;
            } else {
                let (tx, ty, txp, typ, has) =
                    parse_transform_translate(&low, pw, ph_fb, st.font_size, env);
                st.transform_tx = tx;
                st.transform_ty = ty;
                st.transform_tx_pct = txp;
                st.transform_ty_pct = typ;
                st.has_transform = has;
            }
        }
        "opacity" => {
            let parsed = if let Some(p) = low.strip_suffix('%') {
                p.trim().parse::<f32>().ok().map(|v| v / 100.0)
            } else {
                low.parse::<f32>().ok()
            };
            if let Some(v) = parsed {
                if v.is_finite() {
                    st.opacity = if v < 0.0 { 0.0 } else if v > 1.0 { 1.0 } else { v };
                }
            }
        }
        "visibility" => {
            match low.as_str() {
                "visible" => st.visibility_hidden = false,
                "hidden" | "collapse" => st.visibility_hidden = true,
                "inherit" => st.visibility_hidden = parent_vis_hidden,
                _ => {}
            }
        }
        "flex-direction" => st.flex_dir = if low == "column" { FlexDirV2::Column } else { FlexDirV2::Row },
        "flex-wrap" => st.flex_wrap = low.starts_with("wrap"),
        "flex-grow" => if let Some(g) = parse_nonneg_f32(&low) { st.flex_grow = g.round() as u32; },
        "flex-shrink" => if let Some(s) = parse_nonneg_f32(&low) { st.flex_shrink = s; },
        "flex-basis" => apply_flex_basis_tok(st, &low, pw, env),
        "flex" => apply_flex_shorthand(st, &low, pw, env),
        "justify-content" => st.justify = match low.as_str() {
            "center" => JustifyV2::Center,
            "flex-end" | "end" => JustifyV2::End,
            "space-between" => JustifyV2::SpaceBetween,
            "space-around" => JustifyV2::SpaceAround,
            _ => JustifyV2::Start,
        },
        "align-items" => st.align = match low.as_str() {
            "flex-start" | "start" => AlignV2::Start,
            "center" => AlignV2::Center,
            "flex-end" | "end" => AlignV2::End,
            _ => AlignV2::Stretch,
        },
        "gap" => {
            let p = split_top_level(&low, b' ');
            if let Some(r) = p.first().and_then(|t| px_h(t)) {
                st.row_gap = r;
                st.col_gap = p.get(1).and_then(|t| px_w(t)).unwrap_or(r);
            }
        }
        "row-gap" => if let Some(g) = px_h(&low) { st.row_gap = g; },
        "column-gap" => if let Some(g) = px_w(&low) { st.col_gap = g; },
        "grid-template-columns" => st.grid_cols = parse_grid_tracks(&low, pw, st.font_size, env),
        "grid-template-rows" => st.grid_rows = parse_grid_tracks(&low, pw, st.font_size, env),
        "grid-template-areas" => {
            st.grid_areas = if low == "none" { None } else { parse_grid_template_areas(raw) };
        }
        "grid-template" => {
            let (rows, cols, areas) = parse_grid_template_parts(raw, pw, st.font_size, env);
            st.grid_rows = rows;
            st.grid_cols = cols;
            st.grid_areas = areas;
        }
        "grid-auto-flow" => {
            st.grid_auto_flow_col = split_top_level(&low, b' ').contains(&"column");
        }
        "grid-area" => {
            let trimmed = raw.trim();
            if low == "auto" {
                st.grid_area = None;
                st.grid_col = GridAxisPlace::default();
                st.grid_row = GridAxisPlace::default();
                st.grid_col_span = 1;
            } else if trimmed.contains('/')
                || trimmed.starts_with(|c: char| c.is_ascii_digit() || c == '-')
                || low.starts_with("span ")
            {
                let parts = split_top_level(trimmed, b'/');
                st.grid_area = None;
                st.grid_row.start = parts.first().map_or(GridLine::Auto, |s| parse_grid_line(s));
                st.grid_col.start = parts.get(1).map_or(GridLine::Auto, |s| parse_grid_line(s));
                st.grid_row.end = parts.get(2).map_or(GridLine::Auto, |s| parse_grid_line(s));
                st.grid_col.end = parts.get(3).map_or(GridLine::Auto, |s| parse_grid_line(s));
                st.grid_col_span = infer_grid_span(st.grid_col);
            } else if !trimmed.is_empty() && !trimmed.contains(char::is_whitespace) {
                st.grid_area = Some(Arc::from(trimmed));
            }
        }
        "grid-column" => {
            let parts = split_top_level(raw, b'/');
            st.grid_col = GridAxisPlace {
                start: parts.first().map_or(GridLine::Auto, |s| parse_grid_line(s)),
                end: parts.get(1).map_or(GridLine::Auto, |s| parse_grid_line(s)),
            };
            st.grid_col_span = infer_grid_span(st.grid_col);
        }
        "grid-column-start" => {
            st.grid_col.start = parse_grid_line(raw);
            st.grid_col_span = infer_grid_span(st.grid_col);
        }
        "grid-column-end" => {
            st.grid_col.end = parse_grid_line(raw);
            st.grid_col_span = infer_grid_span(st.grid_col);
        }
        "grid-row" => {
            let parts = split_top_level(raw, b'/');
            st.grid_row = GridAxisPlace {
                start: parts.first().map_or(GridLine::Auto, |s| parse_grid_line(s)),
                end: parts.get(1).map_or(GridLine::Auto, |s| parse_grid_line(s)),
            };
        }
        "grid-row-start" => st.grid_row.start = parse_grid_line(raw),
        "grid-row-end" => st.grid_row.end = parse_grid_line(raw),
        "margin" => {
            let toks = split_top_level(&low, b' ');
            let (l_auto, r_auto) = match toks.len() {
                1 => (toks[0] == "auto", toks[0] == "auto"),
                2 | 3 => (toks[1] == "auto", toks[1] == "auto"),
                4 => (toks[3] == "auto", toks[1] == "auto"),
                _ => (false, false),
            };
            st.margin_left_auto = l_auto;
            st.margin_right_auto = r_auto;
            st.margin_auto_x = l_auto && r_auto;
            st.margin = parse_edges_v2(&low, pw, st.font_size, env);
        }
        "margin-top" => if let Some(v) = px_h(&low) { st.margin[0] = v; },
        "margin-right" => {
            if low == "auto" {
                st.margin_right_auto = true;
                st.margin_auto_x = st.margin_left_auto && st.margin_right_auto;
            } else if let Some(v) = px_w(&low) {
                st.margin_right_auto = false;
                st.margin_auto_x = false;
                st.margin[1] = v;
            }
        }
        "margin-bottom" => if let Some(v) = px_h(&low) { st.margin[2] = v; },
        "margin-left" => {
            if low == "auto" {
                st.margin_left_auto = true;
                st.margin_auto_x = st.margin_left_auto && st.margin_right_auto;
            } else if let Some(v) = px_w(&low) {
                st.margin_left_auto = false;
                st.margin_auto_x = false;
                st.margin[3] = v;
            }
        }
        "padding" => st.padding = parse_edges_v2(&low, pw, st.font_size, env),
        "padding-top" => if let Some(v) = px_h(&low) { st.padding[0] = v; },
        "padding-right" => if let Some(v) = px_w(&low) { st.padding[1] = v; },
        "padding-bottom" => if let Some(v) = px_h(&low) { st.padding[2] = v; },
        "padding-left" => if let Some(v) = px_w(&low) { st.padding[3] = v; },
        "padding-inline" => if let Some(v) = px_w(&low) { st.padding[1] = v; st.padding[3] = v; },
        "padding-block" => if let Some(v) = px_h(&low) { st.padding[0] = v; st.padding[2] = v; },
        "width" => apply_width_prop(st, &low, pw, env),
        "height" => {
            if matches!(low.as_str(), "auto" | "fit-content" | "max-content" | "min-content") {
                st.height = None;
            } else if let Some(h) = px_h(&low) {
                st.height = Some(h);
            } else if eval_length_px(&low, 100, st.font_size, env).is_some() {
                st.height = None;
            }
        }
        "max-width" => {
            st.max_width = if low == "none" { None } else { px_w(&low) };
            st.max_width_pct = if low == "none" { None } else { parse_pct_len(&low) };
        }
        "min-width" => {
            st.min_width = if low == "auto" { None } else { px_w(&low) };
            st.min_width_pct = if low == "auto" { None } else { parse_pct_len(&low) };
        }
        "min-height" => {
            if matches!(low.as_str(), "auto" | "none") {
                st.min_height = None;
            } else if let Some(h) = px_h(&low) {
                st.min_height = Some(h);
            } else if eval_length_px(&low, 100, st.font_size, env).is_some() {
                st.min_height = None;
            }
        }
        "background" | "background-color" => if let Some(c) = find_color_token(&low) {
            if st.bg_clip_text && c.a > 0 { st.color = c; st.background = crate::css_layout::ColorRgba::TRANSPARENT; }
            else { st.background = c; }
        },
        "background-clip" | "-webkit-background-clip" => if low == "text" {
            st.bg_clip_text = true;
            if st.background.a > 0 { st.color = st.background; st.background = crate::css_layout::ColorRgba::TRANSPARENT; }
        },
        "color" | "-webkit-text-fill-color" => if let Some(c) = parse_color(&low) {
            if !(st.bg_clip_text && c.a == 0) { st.color = c; }
        },
        "border-color" => st.border_color = parse_color(&low),
        "border" => {
            if low == "none" || low == "0" { st.border_color = None; }
            else if let Some(c) = find_color_token(&low) { st.border_color = Some(c); }
        }
        "border-top" | "border-right" | "border-bottom" | "border-left" => {
            if let Some(c) = find_color_token(&low) { st.border_color = Some(c); }
        }
        "border-radius" => if let Some(r) = px_w(&low) { st.border_radius = r; },
        "font-size" => {
            let fs_opt = match low.as_str() {
                "inherit" => Some(parent_fs),
                "smaller" => Some(parent_fs.saturating_mul(5) / 6),
                "larger" => Some(parent_fs.saturating_mul(6) / 5),
                "xx-small" => Some(9),
                "x-small" => Some(10),
                "small" => Some(13),
                "medium" => Some(16),
                "large" => Some(18),
                "x-large" => Some(24),
                "xx-large" => Some(32),
                _ => eval_length_px(&low, parent_fs, parent_fs, env).map(|n| n.max(0) as u32),
            };
            if let Some(fs) = fs_opt {
                st.font_size = fs.max(8);
                st.line_height = match st.line_height_mult {
                    Some(m) => (st.font_size.saturating_mul(u32::from(m)).saturating_add(50) / 100).max(st.font_size),
                    None => ((st.font_size as f32 * 1.32).round() as u32).max(st.font_size.saturating_add(4)),
                };
            }
        }
        "line-height" => {
            if let Ok(mult) = low.parse::<f32>() {
                if mult <= 4.0 {
                    st.line_height_mult = Some((mult * 100.0).round().max(100.0) as u16);
                    st.line_height = ((mult * st.font_size as f32).round() as u32).max(st.font_size);
                } else {
                    st.line_height_mult = None;
                    st.line_height = (mult.round() as u32).max(st.font_size);
                }
            } else if let Some(lh) = eval_length_px(&low, st.font_size, st.font_size, env).map(|n| n.max(0) as u32) {
                st.line_height_mult = None;
                st.line_height = lh.max(st.font_size);
            }
        }
        "font-weight" => st.font_bold = low == "bold" || low.parse::<u32>().is_ok_and(|n| n >= 600),
        "font-family" => {
            if low.contains("mono")
                || low.contains("courier")
                || low.contains("consolas")
                || low.contains("menlo")
                || low.contains("jetbrains")
            {
                st.font_mono = true;
            } else if !low.is_empty() {
                st.font_mono = false;
            }
        }
        "text-align" => st.text_align = match low.as_str() {
            "center" => TextAlign::Center, "right" => TextAlign::Right, _ => TextAlign::Left,
        },
        "white-space" => {
            st.preserve_newlines = matches!(low.as_str(), "pre" | "pre-wrap" | "pre-line");
            st.nowrap = low == "nowrap";
        }
        "clip" => {
            if low == "auto" {
                st.sr_clip_hidden = false;
            } else if let Some(inner) = low.strip_prefix("rect(").and_then(|s| s.strip_suffix(')')) {
                if is_sr_clip_rect(inner) {
                    st.sr_clip_hidden = true;
                }
            }
        }
        "clip-path" => {
            if low == "none" {
                st.sr_clip_hidden = false;
            } else if low.starts_with("inset(50%") || low.starts_with("inset(100%") {
                st.sr_clip_hidden = true;
            }
        }
        _ => {}
    }
}
