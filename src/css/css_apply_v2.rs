//! CSS3 V2 property declaration application helper and CSS.supports SSOT.

use std::sync::Arc;

use crate::css_cascade::{
    AlignV2, DisplayV2, FlexDirV2, GridAxisPlace, GridLine, GridTrack, JustifyV2, PositionV2,
    StyleV2, TextAlign,
};
use crate::css_layout::ColorRgba;
use crate::css_props::{parse_aspect_ratio, parse_color, parse_transform_translate};
use crate::css_selectors::MediaEnv;
use crate::css_values::{
    eval_length_px, eval_length_px_opt, parse_edges_v2, parse_grid_line,
    parse_grid_template_areas, parse_grid_template_parts, parse_grid_tracks, split_top_level,
};

fn extract_gradient_color(tok: &str) -> Option<ColorRgba> {
    let open = tok.find('(')?;
    let prefix = &tok[..open];
    if !matches!(
        prefix,
        "linear-gradient"
            | "radial-gradient"
            | "repeating-linear-gradient"
            | "repeating-radial-gradient"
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

fn find_color_token(low: &str) -> Option<ColorRgba> {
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

fn apply_width_prop(st: &mut StyleV2, low: &str, pw: u32, env: &MediaEnv) -> bool {
    if matches!(low, "fit-content" | "max-content" | "min-content") {
        st.fit_content = true;
        st.width = None;
        st.width_pct = None;
        return true;
    }
    if low == "auto" {
        st.fit_content = false;
        st.width = None;
        st.width_pct = None;
        return true;
    }
    let Some(px) = eval_length_px(low, pw, st.font_size, env) else {
        return false;
    };
    st.fit_content = false;
    st.width = Some(px.max(0) as u32);
    st.width_pct = parse_pct_len(low);
    true
}

fn parse_border_width_tok(tok: &str, pw: u32, fs: u32, env: &MediaEnv) -> Option<u32> {
    match tok {
        "thin" => Some(1),
        "medium" => Some(3),
        "thick" => Some(5),
        _ => eval_length_px(tok, pw, fs, env).map(|n| n.max(0) as u32),
    }
}

fn parse_border_style_vis(tok: &str) -> Option<bool> {
    match tok {
        "none" | "hidden" => Some(false),
        "solid" | "dashed" | "dotted" | "double" | "groove" | "ridge" | "inset" | "outset" => {
            Some(true)
        }
        _ => None,
    }
}

fn clear_border(st: &mut StyleV2) {
    st.border_color = None;
    st.border_width = 0;
}

fn apply_border_shorthand(st: &mut StyleV2, low: &str, pw: u32, env: &MediaEnv) -> bool {
    let toks = split_top_level(low, b' ');
    if toks.is_empty() || toks.len() > 3 {
        return false;
    }
    let (mut width, mut vis, mut color) = (None, None, None);
    for tok in toks {
        if width.is_none() {
            if let Some(w) = parse_border_width_tok(tok, pw, st.font_size, env) {
                width = Some(w);
                continue;
            }
        }
        if vis.is_none() {
            if let Some(v) = parse_border_style_vis(tok) {
                vis = Some(v);
                continue;
            }
        }
        if color.is_none() {
            if let Some(c) = parse_color(tok) {
                color = Some(c);
                continue;
            }
        }
        return false;
    }
    if vis == Some(false) || width == Some(0) {
        clear_border(st);
        return true;
    }
    let bw = width.unwrap_or_else(|| {
        if vis == Some(true) || color.is_some() {
            st.border_width.max(1)
        } else {
            st.border_width
        }
    });
    st.border_width = bw;
    if let Some(c) = color {
        st.border_color = Some(c);
    } else if vis == Some(true) && st.border_color.is_none() {
        st.border_color = Some(st.color);
    }
    true
}

fn apply_border_style_prop(st: &mut StyleV2, low: &str, max_toks: usize) -> bool {
    let toks = split_top_level(low, b' ');
    if toks.is_empty() || toks.len() > max_toks {
        return false;
    }
    let mut any_vis = false;
    for tok in toks {
        match parse_border_style_vis(tok) {
            Some(v) => any_vis |= v,
            None => return false,
        }
    }
    if !any_vis {
        clear_border(st);
    } else {
        st.border_width = st.border_width.max(1);
        if st.border_color.is_none() {
            st.border_color = Some(st.color);
        }
    }
    true
}

fn apply_border_width_prop(
    st: &mut StyleV2,
    low: &str,
    pw: u32,
    env: &MediaEnv,
    max_toks: usize,
) -> bool {
    let toks = split_top_level(low, b' ');
    if toks.is_empty() || toks.len() > max_toks {
        return false;
    }
    let mut max_w = 0u32;
    for tok in toks {
        let Some(w) = parse_border_width_tok(tok, pw, st.font_size, env) else {
            return false;
        };
        max_w = max_w.max(w);
    }
    if max_w == 0 {
        clear_border(st);
    } else {
        st.border_width = max_w;
    }
    true
}

fn apply_border_color_prop(st: &mut StyleV2, low: &str, max_toks: usize) -> bool {
    let toks = split_top_level(low, b' ');
    if toks.is_empty() || toks.len() > max_toks {
        return false;
    }
    let mut first_c = None;
    for tok in toks {
        let Some(c) = parse_color(tok) else {
            return false;
        };
        if first_c.is_none() {
            first_c = Some(c);
        }
    }
    st.border_color = first_c;
    true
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
        t.strip_suffix("px")
            .and_then(|n| n.trim().parse::<f32>().ok())
            .map(|v| v.round() as i32)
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
    let _ = apply_decl_v2_checked(st, k, raw, pw, ph_opt, parent_fs, parent_vis_hidden, env);
}

pub fn css_supports_declaration(prop: &str, val: &str) -> bool {
    let p_trim = prop.trim();
    if p_trim.is_empty() || p_trim.bytes().any(|b| b.is_ascii_whitespace()) {
        return false;
    }
    let mut v_trim = val.trim();
    let tail_start = v_trim.len().saturating_sub(10);
    if v_trim.len() >= 10
        && v_trim.get(tail_start..).is_some_and(|s| s.eq_ignore_ascii_case("!important"))
    {
        v_trim = v_trim.get(..tail_start).unwrap_or("").trim();
    }
    if v_trim.is_empty() {
        return false;
    }
    if p_trim.starts_with("--") {
        return p_trim.len() > 2
            && p_trim
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b >= 0x80);
    }
    let key = p_trim.to_ascii_lowercase();
    let mut st = StyleV2::default();
    let env = MediaEnv::new(1280, 720);
    apply_decl_v2_checked(&mut st, &key, v_trim, 1280, Some(720), 16, false, &env)
}

fn apply_decl_v2_checked(
    st: &mut StyleV2,
    k: &str,
    raw: &str,
    pw: u32,
    ph_opt: Option<u32>,
    parent_fs: u32,
    parent_vis_hidden: bool,
    env: &MediaEnv,
) -> bool {
    let low = raw.trim().to_ascii_lowercase();
    if low.is_empty() {
        return false;
    }
    let ph_fb = ph_opt.unwrap_or(env.viewport_h);
    let px_w = |v: &str| eval_length_px(v, pw, st.font_size, env).map(|n| n.max(0) as u32);
    let px_h = |v: &str| eval_length_px_opt(v, ph_opt, st.font_size, env).map(|n| n.max(0) as u32);
    match k {
        "display" => {
            let disp = match low.as_str() {
                "none" => DisplayV2::None,
                "inline" => DisplayV2::Inline,
                "inline-block" => DisplayV2::InlineBlock,
                "flex" | "inline-flex" => DisplayV2::Flex,
                "grid" | "inline-grid" => DisplayV2::Grid,
                "table" => DisplayV2::Table,
                "table-row" => DisplayV2::TableRow,
                "table-cell" => DisplayV2::TableCell,
                "contents" => DisplayV2::Contents,
                "block" | "flow-root" | "list-item" => DisplayV2::Block,
                _ => return false,
            };
            st.inline_flex = low == "inline-flex";
            st.display = disp;
            true
        }
        "position" => {
            st.position = match low.as_str() {
                "static" => PositionV2::Static,
                "relative" => PositionV2::Relative,
                "absolute" => PositionV2::Absolute,
                "fixed" => PositionV2::Fixed,
                "sticky" => PositionV2::Sticky,
                _ => return false,
            };
            true
        }
        "top" | "bottom" => {
            let parsed = if low == "auto" {
                None
            } else if let Some(v) = eval_length_px_opt(&low, ph_opt, st.font_size, env) {
                Some(v)
            } else if eval_length_px(&low, 100, st.font_size, env).is_some() {
                None
            } else {
                return false;
            };
            if k == "top" {
                st.top = parsed;
            } else {
                st.bottom = parsed;
            }
            true
        }
        "left" | "right" => {
            let parsed = if low == "auto" {
                None
            } else if let Some(v) = eval_length_px(&low, pw, st.font_size, env) {
                Some(v)
            } else {
                return false;
            };
            if k == "left" {
                st.left = parsed;
            } else {
                st.right = parsed;
            }
            true
        }
        "inset" => {
            let p = split_top_level(&low, b' ');
            if p.is_empty() || p.len() > 4 {
                return false;
            }
            if !p.iter().all(|v| *v == "auto" || eval_length_px(v, pw, st.font_size, env).is_some())
            {
                return false;
            }
            let t_tok = p.first();
            let r_tok = p.get(1).or_else(|| p.first());
            let b_tok = p.get(2).or_else(|| p.first());
            let l_tok = p.get(3).or_else(|| p.get(1)).or_else(|| p.first());
            st.top = t_tok.and_then(|v| eval_length_px_opt(v, ph_opt, st.font_size, env));
            st.right = r_tok.and_then(|v| eval_length_px(v, pw, st.font_size, env));
            st.bottom = b_tok.and_then(|v| eval_length_px_opt(v, ph_opt, st.font_size, env));
            st.left = l_tok.and_then(|v| eval_length_px(v, pw, st.font_size, env));
            true
        }
        "z-index" => {
            if low == "auto" {
                st.z_index = 0;
                st.z_index_auto = true;
                true
            } else if let Ok(z) = low.parse::<i32>() {
                st.z_index = z;
                st.z_index_auto = false;
                true
            } else {
                false
            }
        }
        "overflow" => {
            let toks = split_top_level(&low, b' ');
            if toks.is_empty()
                || toks.len() > 2
                || !toks
                    .iter()
                    .all(|t| matches!(*t, "visible" | "hidden" | "clip" | "scroll" | "auto"))
            {
                return false;
            }
            st.overflow_hidden = toks
                .iter()
                .any(|t| matches!(*t, "hidden" | "clip" | "scroll" | "auto"));
            true
        }
        "overflow-x" | "overflow-y" => {
            if !matches!(low.as_str(), "visible" | "hidden" | "clip" | "scroll" | "auto") {
                return false;
            }
            if matches!(low.as_str(), "hidden" | "clip" | "scroll" | "auto") {
                st.overflow_hidden = true;
            }
            true
        }
        "text-overflow" => match low.as_str() {
            "ellipsis" => {
                st.text_ellipsis = true;
                true
            }
            "clip" => {
                st.text_ellipsis = false;
                true
            }
            _ => false,
        },
        "aspect-ratio" => {
            if low == "auto" {
                st.aspect_ratio = None;
                true
            } else if let Some(ar) = parse_aspect_ratio(&low) {
                st.aspect_ratio = Some(ar);
                true
            } else {
                false
            }
        }
        "transform" | "-webkit-transform" => {
            if low == "none" {
                st.transform_tx = 0;
                st.transform_ty = 0;
                st.transform_tx_pct = 0;
                st.transform_ty_pct = 0;
                st.has_transform = false;
                true
            } else {
                let (tx, ty, txp, typ, has) =
                    parse_transform_translate(&low, pw, ph_fb, st.font_size, env);
                if !has {
                    return false;
                }
                st.transform_tx = tx;
                st.transform_ty = ty;
                st.transform_tx_pct = txp;
                st.transform_ty_pct = typ;
                st.has_transform = true;
                true
            }
        }
        "opacity" => {
            let parsed = if let Some(p) = low.strip_suffix('%') {
                p.trim().parse::<f32>().ok().map(|v| v / 100.0)
            } else {
                low.parse::<f32>().ok()
            };
            let Some(v) = parsed.filter(|n| n.is_finite()) else {
                return false;
            };
            st.opacity = if v < 0.0 { 0.0 } else if v > 1.0 { 1.0 } else { v };
            true
        }
        "visibility" => match low.as_str() {
            "visible" => {
                st.visibility_hidden = false;
                true
            }
            "hidden" | "collapse" => {
                st.visibility_hidden = true;
                true
            }
            "inherit" => {
                st.visibility_hidden = parent_vis_hidden;
                true
            }
            _ => false,
        },
        "flex-direction" => match low.as_str() {
            "row" | "row-reverse" => {
                st.flex_dir = FlexDirV2::Row;
                true
            }
            "column" | "column-reverse" => {
                st.flex_dir = FlexDirV2::Column;
                true
            }
            _ => false,
        },
        "flex-wrap" => match low.as_str() {
            "nowrap" => {
                st.flex_wrap = false;
                true
            }
            "wrap" | "wrap-reverse" => {
                st.flex_wrap = true;
                true
            }
            _ => false,
        },
        "flex-grow" => {
            let Some(g) = parse_nonneg_f32(&low) else { return false };
            st.flex_grow = g.round() as u32;
            true
        }
        "flex-shrink" => {
            let Some(s) = parse_nonneg_f32(&low) else { return false };
            st.flex_shrink = s;
            true
        }
        "flex-basis" => apply_flex_basis_tok(st, &low, pw, env),
        "flex" => apply_flex_shorthand(st, &low, pw, env),
        "justify-content" => {
            st.justify = match low.as_str() {
                "flex-start" | "start" | "normal" | "left" => JustifyV2::Start,
                "center" => JustifyV2::Center,
                "flex-end" | "end" | "right" => JustifyV2::End,
                "space-between" => JustifyV2::SpaceBetween,
                "space-around" | "space-evenly" => JustifyV2::SpaceAround,
                _ => return false,
            };
            true
        }
        "align-items" => {
            st.align = match low.as_str() {
                "flex-start" | "start" | "self-start" => AlignV2::Start,
                "center" => AlignV2::Center,
                "flex-end" | "end" | "self-end" => AlignV2::End,
                "stretch" | "normal" | "baseline" => AlignV2::Stretch,
                _ => return false,
            };
            true
        }
        "gap" => {
            let p = split_top_level(&low, b' ');
            if p.is_empty() || p.len() > 2 {
                return false;
            }
            let r_opt = px_h(p[0]).or_else(|| {
                eval_length_px(p[0], 100, st.font_size, env).map(|n| n.max(0) as u32)
            });
            let Some(r) = r_opt else { return false };
            let c = if let Some(tok2) = p.get(1) {
                let Some(cw) = px_w(tok2) else { return false };
                cw
            } else {
                r
            };
            st.row_gap = r;
            st.col_gap = c;
            true
        }
        "row-gap" => {
            let r_opt = px_h(&low).or_else(|| {
                eval_length_px(&low, 100, st.font_size, env).map(|n| n.max(0) as u32)
            });
            let Some(g) = r_opt else { return false };
            st.row_gap = g;
            true
        }
        "column-gap" => {
            let Some(g) = px_w(&low) else { return false };
            st.col_gap = g;
            true
        }
        "grid-template-columns" => {
            let Some(tracks) = validate_grid_tracks(&low, pw, st.font_size, env) else {
                return false;
            };
            st.grid_cols = tracks;
            true
        }
        "grid-template-rows" => {
            let Some(tracks) = validate_grid_tracks(&low, pw, st.font_size, env) else {
                return false;
            };
            st.grid_rows = tracks;
            true
        }
        "grid-template-areas" => {
            if low == "none" {
                st.grid_areas = None;
                true
            } else if let Some(areas) = parse_grid_template_areas(raw) {
                st.grid_areas = Some(areas);
                true
            } else {
                false
            }
        }
        "grid-template" => {
            if low == "none" {
                st.grid_rows.clear();
                st.grid_cols.clear();
                st.grid_areas = None;
                return true;
            }
            let Some(cleaned) = strip_grid_line_brackets(raw) else {
                return false;
            };
            let (rows, cols, areas) = parse_grid_template_parts(&cleaned, pw, st.font_size, env);
            if rows.is_empty() && cols.is_empty() && areas.is_none() {
                return false;
            }
            st.grid_rows = rows;
            st.grid_cols = cols;
            st.grid_areas = areas;
            true
        }
        "grid-auto-flow" => {
            let toks = split_top_level(&low, b' ');
            if toks.is_empty() || !toks.iter().all(|t| matches!(*t, "row" | "column" | "dense")) {
                return false;
            }
            st.grid_auto_flow_col = toks.contains(&"column");
            true
        }
        "grid-area" => {
            let trimmed = raw.trim();
            if low == "auto" {
                st.grid_area = None;
                st.grid_col = GridAxisPlace::default();
                st.grid_row = GridAxisPlace::default();
                st.grid_col_span = 1;
                true
            } else if trimmed.contains('/')
                || trimmed.starts_with(|c: char| c.is_ascii_digit() || c == '-')
                || low.starts_with("span ")
            {
                let parts = split_top_level(trimmed, b'/');
                if parts.is_empty()
                    || parts.len() > 4
                    || !parts.iter().all(|p| validate_grid_line_tok(p))
                {
                    return false;
                }
                st.grid_area = None;
                st.grid_row.start = parts.first().map_or(GridLine::Auto, |s| parse_grid_line(s));
                st.grid_col.start = parts.get(1).map_or(GridLine::Auto, |s| parse_grid_line(s));
                st.grid_row.end = parts.get(2).map_or(GridLine::Auto, |s| parse_grid_line(s));
                st.grid_col.end = parts.get(3).map_or(GridLine::Auto, |s| parse_grid_line(s));
                st.grid_col_span = infer_grid_span(st.grid_col);
                true
            } else if !trimmed.is_empty()
                && trimmed.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                st.grid_area = Some(Arc::from(trimmed));
                true
            } else {
                false
            }
        }
        "grid-column" => {
            let parts = split_top_level(raw, b'/');
            if parts.is_empty()
                || parts.len() > 2
                || !parts.iter().all(|p| validate_grid_line_tok(p))
            {
                return false;
            }
            st.grid_col = GridAxisPlace {
                start: parts.first().map_or(GridLine::Auto, |s| parse_grid_line(s)),
                end: parts.get(1).map_or(GridLine::Auto, |s| parse_grid_line(s)),
            };
            st.grid_col_span = infer_grid_span(st.grid_col);
            true
        }
        "grid-column-start" => {
            if !validate_grid_line_tok(raw) {
                return false;
            }
            st.grid_col.start = parse_grid_line(raw);
            st.grid_col_span = infer_grid_span(st.grid_col);
            true
        }
        "grid-column-end" => {
            if !validate_grid_line_tok(raw) {
                return false;
            }
            st.grid_col.end = parse_grid_line(raw);
            st.grid_col_span = infer_grid_span(st.grid_col);
            true
        }
        "grid-row" => {
            let parts = split_top_level(raw, b'/');
            if parts.is_empty()
                || parts.len() > 2
                || !parts.iter().all(|p| validate_grid_line_tok(p))
            {
                return false;
            }
            st.grid_row = GridAxisPlace {
                start: parts.first().map_or(GridLine::Auto, |s| parse_grid_line(s)),
                end: parts.get(1).map_or(GridLine::Auto, |s| parse_grid_line(s)),
            };
            true
        }
        "grid-row-start" => {
            if !validate_grid_line_tok(raw) {
                return false;
            }
            st.grid_row.start = parse_grid_line(raw);
            true
        }
        "grid-row-end" => {
            if !validate_grid_line_tok(raw) {
                return false;
            }
            st.grid_row.end = parse_grid_line(raw);
            true
        }
        "margin" => {
            let toks = split_top_level(&low, b' ');
            if toks.is_empty() || toks.len() > 4 {
                return false;
            }
            if !toks
                .iter()
                .all(|t| *t == "auto" || eval_length_px(t, pw, st.font_size, env).is_some())
            {
                return false;
            }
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
            true
        }
        "margin-top" => {
            if low == "auto" {
                st.margin[0] = 0;
                true
            } else if let Some(v) = px_h(&low) {
                st.margin[0] = v;
                true
            } else {
                eval_length_px(&low, 100, st.font_size, env).is_some()
            }
        }
        "margin-right" => {
            if low == "auto" {
                st.margin_right_auto = true;
                st.margin_auto_x = st.margin_left_auto && st.margin_right_auto;
                true
            } else if let Some(v) = px_w(&low) {
                st.margin_right_auto = false;
                st.margin_auto_x = false;
                st.margin[1] = v;
                true
            } else {
                false
            }
        }
        "margin-bottom" => {
            if low == "auto" {
                st.margin[2] = 0;
                true
            } else if let Some(v) = px_h(&low) {
                st.margin[2] = v;
                true
            } else {
                eval_length_px(&low, 100, st.font_size, env).is_some()
            }
        }
        "margin-left" => {
            if low == "auto" {
                st.margin_left_auto = true;
                st.margin_auto_x = st.margin_left_auto && st.margin_right_auto;
                true
            } else if let Some(v) = px_w(&low) {
                st.margin_left_auto = false;
                st.margin_auto_x = false;
                st.margin[3] = v;
                true
            } else {
                false
            }
        }
        "padding" => {
            let toks = split_top_level(&low, b' ');
            if toks.is_empty()
                || toks.len() > 4
                || !toks
                    .iter()
                    .all(|t| eval_length_px(t, pw, st.font_size, env).is_some())
            {
                return false;
            }
            st.padding = parse_edges_v2(&low, pw, st.font_size, env);
            true
        }
        "padding-top" => {
            let v_opt = px_h(&low).or_else(|| {
                eval_length_px(&low, 100, st.font_size, env).map(|n| n.max(0) as u32)
            });
            let Some(v) = v_opt else { return false };
            st.padding[0] = v;
            true
        }
        "padding-right" => {
            let Some(v) = px_w(&low) else { return false };
            st.padding[1] = v;
            true
        }
        "padding-bottom" => {
            let v_opt = px_h(&low).or_else(|| {
                eval_length_px(&low, 100, st.font_size, env).map(|n| n.max(0) as u32)
            });
            let Some(v) = v_opt else { return false };
            st.padding[2] = v;
            true
        }
        "padding-left" => {
            let Some(v) = px_w(&low) else { return false };
            st.padding[3] = v;
            true
        }
        "padding-inline" => {
            let Some(v) = px_w(&low) else { return false };
            st.padding[1] = v;
            st.padding[3] = v;
            true
        }
        "padding-block" => {
            let v_opt = px_h(&low).or_else(|| {
                eval_length_px(&low, 100, st.font_size, env).map(|n| n.max(0) as u32)
            });
            let Some(v) = v_opt else { return false };
            st.padding[0] = v;
            st.padding[2] = v;
            true
        }
        "width" => apply_width_prop(st, &low, pw, env),
        "height" => {
            if matches!(low.as_str(), "auto" | "fit-content" | "max-content" | "min-content") {
                st.height = None;
                true
            } else if let Some(h) = px_h(&low) {
                st.height = Some(h);
                true
            } else if eval_length_px(&low, 100, st.font_size, env).is_some() {
                st.height = None;
                true
            } else {
                false
            }
        }
        "max-width" => {
            if low == "none" {
                st.max_width = None;
                st.max_width_pct = None;
                true
            } else if let Some(mx) = px_w(&low) {
                st.max_width = Some(mx);
                st.max_width_pct = parse_pct_len(&low);
                true
            } else {
                false
            }
        }
        "min-width" => {
            if low == "auto" {
                st.min_width = None;
                st.min_width_pct = None;
                true
            } else if let Some(mn) = px_w(&low) {
                st.min_width = Some(mn);
                st.min_width_pct = parse_pct_len(&low);
                true
            } else {
                false
            }
        }
        "min-height" => {
            if matches!(low.as_str(), "auto" | "none") {
                st.min_height = None;
                true
            } else if let Some(h) = px_h(&low) {
                st.min_height = Some(h);
                true
            } else if eval_length_px(&low, 100, st.font_size, env).is_some() {
                st.min_height = None;
                true
            } else {
                false
            }
        }
        "background" | "background-color" => {
            if k == "background" && low == "none" {
                st.background = ColorRgba::TRANSPARENT;
                return true;
            }
            let Some(c) = find_color_token(&low) else { return false };
            if st.bg_clip_text && c.a > 0 {
                st.color = c;
                st.background = ColorRgba::TRANSPARENT;
            } else {
                st.background = c;
            }
            true
        }
        "background-clip" | "-webkit-background-clip" => {
            if low == "text" {
                st.bg_clip_text = true;
                if st.background.a > 0 {
                    st.color = st.background;
                    st.background = ColorRgba::TRANSPARENT;
                }
                true
            } else {
                matches!(low.as_str(), "border-box" | "padding-box" | "content-box")
            }
        }
        "color" | "-webkit-text-fill-color" => {
            let Some(c) = parse_color(&low) else { return false };
            if !(st.bg_clip_text && c.a == 0) {
                st.color = c;
            }
            true
        }
        "border-color" => apply_border_color_prop(st, &low, 4),
        "border-top-color" | "border-right-color" | "border-bottom-color" | "border-left-color" => {
            apply_border_color_prop(st, &low, 1)
        }
        "border-style" => apply_border_style_prop(st, &low, 4),
        "border-top-style" | "border-right-style" | "border-bottom-style" | "border-left-style" => {
            apply_border_style_prop(st, &low, 1)
        }
        "border-width" => apply_border_width_prop(st, &low, pw, env, 4),
        "border-top-width" | "border-right-width" | "border-bottom-width" | "border-left-width" => {
            apply_border_width_prop(st, &low, pw, env, 1)
        }
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            apply_border_shorthand(st, &low, pw, env)
        }
        "border-radius" => {
            let Some(r) = px_w(&low) else { return false };
            st.border_radius = r;
            true
        }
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
            let Some(fs) = fs_opt else { return false };
            st.font_size = fs.max(1);
            st.line_height = match st.line_height_mult {
                Some(m) => (st.font_size.saturating_mul(u32::from(m)).saturating_add(50) / 100)
                    .max(st.font_size),
                None => ((st.font_size as f32 * 1.32).round() as u32)
                    .max(st.font_size.saturating_add(4)),
            };
            true
        }
        "line-height" => {
            if low == "normal" {
                st.line_height_mult = None;
                st.line_height = ((st.font_size as f32 * 1.32).round() as u32)
                    .max(st.font_size.saturating_add(4));
                return true;
            }
            if let Some(mult) = low.parse::<f32>().ok().filter(|v| v.is_finite() && *v >= 0.0) {
                if mult <= 4.0 {
                    st.line_height_mult = Some((mult * 100.0).round().max(100.0) as u16);
                    st.line_height =
                        ((mult * st.font_size as f32).round() as u32).max(st.font_size);
                } else {
                    st.line_height_mult = None;
                    st.line_height = (mult.round() as u32).max(st.font_size);
                }
                true
            } else if let Some(lh) =
                eval_length_px(&low, st.font_size, st.font_size, env).map(|n| n.max(0) as u32)
            {
                st.line_height_mult = None;
                st.line_height = lh.max(st.font_size);
                true
            } else {
                false
            }
        }
        "font-weight" => {
            if matches!(low.as_str(), "normal" | "lighter") {
                st.font_bold = false;
                true
            } else if matches!(low.as_str(), "bold" | "bolder") {
                st.font_bold = true;
                true
            } else if let Some(n) = low.parse::<u32>().ok().filter(|v| (1..=1000).contains(v)) {
                st.font_bold = n >= 600;
                true
            } else {
                false
            }
        }
        "font-family" => {
            if low.contains("mono")
                || low.contains("courier")
                || low.contains("consolas")
                || low.contains("menlo")
                || low.contains("jetbrains")
            {
                st.font_mono = true;
            } else {
                st.font_mono = false;
            }
            true
        }
        "text-align" => {
            st.text_align = match low.as_str() {
                "left" | "start" | "justify" => TextAlign::Left,
                "center" => TextAlign::Center,
                "right" | "end" => TextAlign::Right,
                _ => return false,
            };
            true
        }
        "white-space" => {
            if !matches!(
                low.as_str(),
                "normal" | "pre" | "pre-wrap" | "pre-line" | "nowrap" | "break-spaces"
            ) {
                return false;
            }
            st.preserve_newlines = matches!(low.as_str(), "pre" | "pre-wrap" | "pre-line");
            st.nowrap = low == "nowrap";
            true
        }
        "clip" => {
            if low == "auto" {
                st.sr_clip_hidden = false;
                true
            } else if let Some(inner) = low.strip_prefix("rect(").and_then(|s| s.strip_suffix(')'))
            {
                if is_sr_clip_rect(inner) {
                    st.sr_clip_hidden = true;
                    true
                } else {
                    false
                }
            } else {
                false
            }
        }
        "clip-path" => {
            if low == "none" {
                st.sr_clip_hidden = false;
                true
            } else if low.starts_with("inset(50%") || low.starts_with("inset(100%") {
                st.sr_clip_hidden = true;
                true
            } else {
                false
            }
        }
        _ => false,
    }
}
