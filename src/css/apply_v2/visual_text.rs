//! Background, border, color, font, and text property declaration handlers.

use std::sync::Arc;

use crate::css_cascade::{
    BgImageV2, BgSizeV2, StyleV2, SvgCssPaint, TextAlign, BORDER_ALL_EXPLICIT, DATA_SVG_PREFIX,
    SVG_EXP_FILL, SVG_EXP_FILL_OP, SVG_EXP_STROKE, SVG_EXP_STROKE_OP, SVG_EXP_STROKE_W,
};
use crate::css_layout::ColorRgba;
use crate::css_props::parse_color_with_context;
use crate::css_selectors::MediaEnv;
use crate::css_values::{eval_length_px, expand_edges_4, split_top_level};

use super::types::ApplyCtx;

fn extract_url_inner(raw: &str) -> Option<&str> {
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    let mut quote = 0u8;
    while i.saturating_add(4) <= bytes.len() {
        let b = bytes[i];
        if quote != 0 {
            if b == b'\\' {
                i = i.saturating_add(2);
                continue;
            }
            if b == quote {
                quote = 0;
            }
            i = i.saturating_add(1);
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = b;
            i = i.saturating_add(1);
            continue;
        }
        if raw.get(i..i + 4).is_some_and(|s| s.eq_ignore_ascii_case("url(")) {
            let start = i + 4;
            let mut j = start;
            let mut inner_q = 0u8;
            while j < bytes.len() {
                let c = bytes[j];
                if inner_q != 0 {
                    if c == b'\\' {
                        j = j.saturating_add(2);
                        continue;
                    }
                    if c == inner_q {
                        inner_q = 0;
                    }
                } else if c == b'"' || c == b'\'' {
                    inner_q = c;
                } else if c == b')' {
                    let inner = raw.get(start..j)?.trim();
                    let unquoted = if (inner.starts_with('"') && inner.ends_with('"')
                        || inner.starts_with('\'') && inner.ends_with('\''))
                        && inner.len() >= 2
                    {
                        inner[1..inner.len() - 1].trim()
                    } else {
                        inner
                    };
                    return (!unquoted.is_empty()).then_some(unquoted);
                }
                j = j.saturating_add(1);
            }
            return None;
        }
        i = i.saturating_add(1);
    }
    None
}

fn starts_with_ci(s: &str, prefix: &str) -> bool {
    s.get(..prefix.len()).is_some_and(|head| head.eq_ignore_ascii_case(prefix))
}

enum GradientMatch {
    Solid(ColorRgba),
    TransparentFade,
}

fn parse_bg_image_value(low: &str, raw: &str, dark: bool, cur: ColorRgba) -> Option<BgImageV2> {
    if matches!(low, "none" | "initial" | "unset" | "revert") {
        return Some(BgImageV2::None);
    }
    let mut saw_transparent_fade = false;
    for (layer_low, layer_raw) in split_top_level(low, b',').into_iter().zip(split_top_level(raw, b',')) {
        if let Some(url) = extract_url_inner(layer_raw) {
            if starts_with_ci(url, DATA_SVG_PREFIX) {
                return Some(BgImageV2::SvgData(Arc::from(url)));
            }
            return Some(BgImageV2::None);
        }
        for tok in split_top_level(layer_low, b' ') {
            match classify_gradient(tok, dark, cur) {
                Some(GradientMatch::Solid(c)) => return Some(BgImageV2::GradientColor(c)),
                Some(GradientMatch::TransparentFade) => saw_transparent_fade = true,
                None => {}
            }
        }
    }
    saw_transparent_fade.then_some(BgImageV2::None)
}

fn parse_bg_pos_axis(tok: &str, horiz: bool) -> Option<u8> {
    match tok {
        "left" if horiz => Some(0),
        "right" if horiz => Some(2),
        "top" if !horiz => Some(0),
        "bottom" if !horiz => Some(2),
        "center" => Some(1),
        _ => {
            let pct = tok.strip_suffix('%').and_then(|n| n.parse::<f32>().ok())?;
            if !pct.is_finite() {
                return None;
            }
            Some(if pct < 25.0 { 0 } else if pct <= 75.0 { 1 } else { 2 })
        }
    }
}

fn parse_bg_position(low: &str) -> Option<(u8, u8)> {
    let toks = split_top_level(low, b' ');
    match toks.as_slice() {
        [t] => match *t {
            "left" => Some((0, 1)),
            "right" => Some((2, 1)),
            "top" => Some((1, 0)),
            "bottom" => Some((1, 2)),
            "center" => Some((1, 1)),
            _ => parse_bg_pos_axis(t, true).map(|ax| (ax, 1)),
        },
        [a, b] => {
            if let (Some(ax), Some(ay)) = (parse_bg_pos_axis(a, true), parse_bg_pos_axis(b, false)) {
                Some((ax, ay))
            } else if let (Some(ay), Some(ax)) =
                (parse_bg_pos_axis(a, false), parse_bg_pos_axis(b, true))
            {
                Some((ax, ay))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn classify_gradient(tok: &str, dark_mode: bool, cur: ColorRgba) -> Option<GradientMatch> {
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
    let mut first_opaque = None;
    let mut first_semi = None;
    let mut has_transparent = false;
    for stop in split_top_level(inner, b',') {
        for part in split_top_level(stop, b' ') {
            if let Some(c) = parse_color_with_context(part, dark_mode, cur) {
                if c.a == 0 {
                    has_transparent = true;
                } else if c.a == 255 && first_opaque.is_none() {
                    first_opaque = Some(c);
                } else if c.a > 0 && first_semi.is_none() {
                    first_semi = Some(c);
                }
            }
        }
    }
    if has_transparent {
        return Some(GradientMatch::TransparentFade);
    }
    first_opaque.or(first_semi).map(GradientMatch::Solid)
}

fn find_color_token(low: &str, dark_mode: bool, cur: ColorRgba) -> Option<ColorRgba> {
    if let Some(c) = parse_color_with_context(low, dark_mode, cur) {
        return Some(c);
    }
    let layers = split_top_level(low, b',');
    for layer in layers.iter().rev() {
        for tok in split_top_level(layer, b' ') {
            if let Some(c) = parse_color_with_context(tok, dark_mode, cur) {
                if c.a > 0 {
                    return Some(c);
                }
            }
        }
    }
    for layer in layers.iter().rev() {
        for tok in split_top_level(layer, b' ') {
            if let Some(GradientMatch::Solid(c)) = classify_gradient(tok, dark_mode, cur) {
                return Some(c);
            }
        }
    }
    None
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
    st.border_widths = [0; 4];
}

fn sync_border_width_max(st: &mut StyleV2) {
    st.border_width = st.border_widths.iter().copied().max().unwrap_or(0);
    if st.border_width == 0 {
        st.border_color = None;
    }
}

fn apply_border_shorthand(
    st: &mut StyleV2,
    low: &str,
    pw: u32,
    env: &MediaEnv,
    dark_mode: bool,
    side_idx: Option<usize>,
) -> bool {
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
            if let Some(c) = parse_color_with_context(tok, dark_mode, st.color) {
                color = Some(c);
                continue;
            }
        }
        return false;
    }
    if vis == Some(false) || width == Some(0) {
        if let Some(idx) = side_idx {
            if st.border_widths == [0; 4] {
                clear_border(st);
            } else {
                st.border_widths[idx] = 0;
                sync_border_width_max(st);
            }
            if width == Some(0) {
                st.border_widths_explicit |= 1 << idx;
            } else {
                st.border_widths_explicit &= !(1 << idx);
            }
        } else {
            clear_border(st);
            st.border_widths_explicit = if width == Some(0) { BORDER_ALL_EXPLICIT } else { 0 };
        }
        return true;
    }
    let cur_w = side_idx.map_or(st.border_width, |idx| st.border_widths[idx]);
    let bw = width.unwrap_or_else(|| {
        if vis == Some(true) || color.is_some() {
            cur_w.max(1)
        } else {
            cur_w
        }
    });
    if let Some(idx) = side_idx {
        st.border_widths[idx] = bw;
        if width.is_some() {
            st.border_widths_explicit |= 1 << idx;
        } else if vis == Some(true) {
            st.border_widths_explicit &= !(1 << idx);
        }
        sync_border_width_max(st);
    } else {
        st.border_widths = [bw; 4];
        st.border_width = bw;
        if width.is_some() {
            st.border_widths_explicit = BORDER_ALL_EXPLICIT;
        } else if vis == Some(true) {
            st.border_widths_explicit = 0;
        }
    }
    if let Some(c) = color {
        st.border_color = Some(c);
    } else if vis == Some(true) && st.border_color.is_none() {
        st.border_color = Some(st.color);
    }
    true
}

fn apply_border_style_prop(
    st: &mut StyleV2,
    low: &str,
    max_toks: usize,
    side_idx: Option<usize>,
) -> bool {
    let toks = split_top_level(low, b' ');
    if toks.is_empty() || toks.len() > max_toks {
        return false;
    }
    let mut vis_sides = Vec::with_capacity(toks.len());
    for tok in toks {
        match parse_border_style_vis(tok) {
            Some(v) => vis_sides.push(v),
            None => return false,
        }
    }
    if let Some(idx) = side_idx {
        if vis_sides[0] {
            if (st.border_widths_explicit & (1 << idx)) == 0 {
                st.border_widths[idx] = st.border_widths[idx].max(1);
                sync_border_width_max(st);
            }
            if st.border_color.is_none() {
                st.border_color = Some(st.color);
            }
        } else if st.border_widths == [0; 4] {
            clear_border(st);
        } else {
            st.border_widths[idx] = 0;
            sync_border_width_max(st);
        }
        return true;
    }
    if !vis_sides.iter().any(|&v| v) {
        clear_border(st);
    } else {
        let vis_4 = expand_edges_4(&vis_sides, false);
        for (i, &v) in vis_4.iter().enumerate() {
            if !v {
                st.border_widths[i] = 0;
            } else if st.border_widths[i] == 0 && (st.border_widths_explicit & (1 << i)) == 0 {
                st.border_widths[i] = st.border_width.max(1);
            }
        }
        sync_border_width_max(st);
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
    side_idx: Option<usize>,
) -> bool {
    let toks = split_top_level(low, b' ');
    if toks.is_empty() || toks.len() > max_toks {
        return false;
    }
    let mut widths = Vec::with_capacity(toks.len());
    for tok in toks {
        let Some(w) = parse_border_width_tok(tok, pw, st.font_size, env) else {
            return false;
        };
        widths.push(w);
    }
    if let Some(idx) = side_idx {
        if widths[0] == 0 && st.border_widths == [0; 4] {
            clear_border(st);
        } else {
            st.border_widths[idx] = widths[0];
            sync_border_width_max(st);
        }
        st.border_widths_explicit |= 1 << idx;
        return true;
    }
    st.border_widths = expand_edges_4(&widths, 0);
    st.border_widths_explicit = BORDER_ALL_EXPLICIT;
    sync_border_width_max(st);
    true
}

fn apply_border_color_prop(
    st: &mut StyleV2,
    low: &str,
    max_toks: usize,
    dark_mode: bool,
) -> bool {
    let toks = split_top_level(low, b' ');
    if toks.is_empty() || toks.len() > max_toks {
        return false;
    }
    let cur = st.color;
    let Some(first_c) = toks.iter().try_fold(None, |acc, tok| {
        let c = parse_color_with_context(tok, dark_mode, cur)?;
        Some(acc.or(Some(c)))
    }) else {
        return false;
    };
    st.border_color = first_c;
    true
}

fn apply_bg_color_or_clip(st: &mut StyleV2, c: ColorRgba) {
    if st.bg_clip_text && c.a > 0 {
        st.color = c;
        st.background = ColorRgba::TRANSPARENT;
    } else {
        st.background = c;
    }
}

fn apply_paint_border(
    st: &mut StyleV2,
    k: &str,
    low: &str,
    raw: &str,
    ctx: &ApplyCtx<'_>,
) -> Option<bool> {
    let dark = st.color_scheme.unwrap_or(ctx.env.dark_mode);
    match k {
        "color-scheme" => {
            let cs = match low {
                "dark" | "only dark" => Some(true),
                "light" | "only light" => Some(false),
                "normal" | "light dark" | "dark light" | "initial" => None,
                "inherit" | "unset" => ctx.parent_color_scheme,
                _ => return Some(false),
            };
            st.color_scheme = cs;
            Some(true)
        }
        "background" => {
            if matches!(low, "none" | "initial" | "unset" | "revert") {
                st.background = ColorRgba::TRANSPARENT;
                st.bg_image = BgImageV2::None;
                return Some(true);
            }
            if let Some(img) = parse_bg_image_value(low, raw, dark, st.color) {
                match img {
                    BgImageV2::GradientColor(c) => {
                        st.bg_image = BgImageV2::None;
                        apply_bg_color_or_clip(
                            st,
                            find_color_token(low, dark, st.color).unwrap_or(c),
                        );
                    }
                    other => {
                        st.bg_image = other;
                        st.background =
                            find_color_token(low, dark, st.color).unwrap_or(ColorRgba::TRANSPARENT);
                    }
                }
                return Some(true);
            }
            let Some(c) = find_color_token(low, dark, st.color) else {
                return Some(false);
            };
            st.bg_image = BgImageV2::None;
            apply_bg_color_or_clip(st, c);
            Some(true)
        }
        "background-color" => {
            if matches!(low, "initial" | "unset" | "revert") {
                st.background = ColorRgba::TRANSPARENT;
                return Some(true);
            }
            let Some(c) = find_color_token(low, dark, st.color) else {
                return Some(false);
            };
            apply_bg_color_or_clip(st, c);
            Some(true)
        }
        "background-image" => {
            let Some(img) = parse_bg_image_value(low, raw, dark, st.color) else {
                return Some(false);
            };
            if let BgImageV2::GradientColor(c) = img {
                if st.bg_clip_text && c.a > 0 {
                    st.color = c;
                    st.bg_image = BgImageV2::None;
                    return Some(true);
                }
            }
            st.bg_image = img;
            Some(true)
        }
        "background-size" => {
            let sz = match low {
                "cover" => BgSizeV2::Cover,
                "contain" => BgSizeV2::Contain,
                "auto" | "initial" | "unset" | "revert" => BgSizeV2::Auto,
                _ => {
                    let toks = split_top_level(low, b' ');
                    if toks.is_empty() || toks.len() > 2 {
                        return Some(false);
                    }
                    let valid = toks.iter().all(|t| {
                        *t == "auto"
                            || t.ends_with('%')
                            || eval_length_px(t, ctx.pw, st.font_size, ctx.env).is_some()
                    });
                    if !valid {
                        return Some(false);
                    }
                    BgSizeV2::Auto
                }
            };
            st.bg_size = sz;
            Some(true)
        }
        "background-position" => {
            if matches!(low, "initial" | "unset" | "revert") {
                st.bg_pos = None;
                return Some(true);
            }
            let Some(pos) = parse_bg_position(low) else {
                return Some(false);
            };
            st.bg_pos = Some(pos);
            Some(true)
        }
        "background-repeat" => Some(matches!(
            low,
            "repeat"
                | "no-repeat"
                | "repeat-x"
                | "repeat-y"
                | "space"
                | "round"
                | "initial"
                | "unset"
                | "revert"
        )),
        "background-clip" | "-webkit-background-clip" => {
            if low == "text" {
                st.bg_clip_text = true;
                if st.background.a > 0 {
                    st.color = st.background;
                    st.background = ColorRgba::TRANSPARENT;
                } else if let BgImageV2::GradientColor(c) = st.bg_image {
                    if c.a > 0 {
                        st.color = c;
                        st.bg_image = BgImageV2::None;
                    }
                }
                Some(true)
            } else {
                Some(matches!(low, "border-box" | "padding-box" | "content-box"))
            }
        }
        "color" | "-webkit-text-fill-color" => {
            let c = if low == "initial" {
                ColorRgba::BLACK
            } else if matches!(low, "inherit" | "unset") {
                ctx.parent_color
            } else {
                let Some(parsed) = parse_color_with_context(low, dark, ctx.parent_color) else {
                    return Some(false);
                };
                parsed
            };
            if !(st.bg_clip_text && c.a == 0) {
                st.color = c;
            }
            Some(true)
        }
        "border-color" => Some(apply_border_color_prop(st, low, 4, dark)),
        "border-top-color"
        | "border-right-color"
        | "border-bottom-color"
        | "border-left-color" => Some(apply_border_color_prop(st, low, 1, dark)),
        "border-style" => Some(apply_border_style_prop(st, low, 4, None)),
        "border-top-style" => Some(apply_border_style_prop(st, low, 1, Some(0))),
        "border-right-style" => Some(apply_border_style_prop(st, low, 1, Some(1))),
        "border-bottom-style" => Some(apply_border_style_prop(st, low, 1, Some(2))),
        "border-left-style" => Some(apply_border_style_prop(st, low, 1, Some(3))),
        "border-width" => Some(apply_border_width_prop(st, low, ctx.pw, ctx.env, 4, None)),
        "border-top-width" => Some(apply_border_width_prop(st, low, ctx.pw, ctx.env, 1, Some(0))),
        "border-right-width" => Some(apply_border_width_prop(st, low, ctx.pw, ctx.env, 1, Some(1))),
        "border-bottom-width" => {
            Some(apply_border_width_prop(st, low, ctx.pw, ctx.env, 1, Some(2)))
        }
        "border-left-width" => Some(apply_border_width_prop(st, low, ctx.pw, ctx.env, 1, Some(3))),
        "border" => Some(apply_border_shorthand(st, low, ctx.pw, ctx.env, dark, None)),
        "border-top" => Some(apply_border_shorthand(st, low, ctx.pw, ctx.env, dark, Some(0))),
        "border-right" => Some(apply_border_shorthand(st, low, ctx.pw, ctx.env, dark, Some(1))),
        "border-bottom" => Some(apply_border_shorthand(st, low, ctx.pw, ctx.env, dark, Some(2))),
        "border-left" => Some(apply_border_shorthand(st, low, ctx.pw, ctx.env, dark, Some(3))),
        "border-radius" => {
            let Some(r) = ctx.px_w(st, low) else {
                return Some(false);
            };
            st.border_radius = r;
            Some(true)
        }
        _ => None,
    }
}

fn apply_font_text(st: &mut StyleV2, k: &str, low: &str, ctx: &ApplyCtx<'_>) -> Option<bool> {
    match k {
        "font-size" => {
            let fs_opt = match low {
                "inherit" => Some(ctx.parent_fs),
                "smaller" => Some(ctx.parent_fs.saturating_mul(5) / 6),
                "larger" => Some(ctx.parent_fs.saturating_mul(6) / 5),
                "xx-small" => Some(9),
                "x-small" => Some(10),
                "small" => Some(13),
                "medium" => Some(16),
                "large" => Some(18),
                "x-large" => Some(24),
                "xx-large" => Some(32),
                _ => eval_length_px(low, ctx.parent_fs, ctx.parent_fs, ctx.env)
                    .map(|n| n.max(0) as u32),
            };
            let Some(fs) = fs_opt else {
                return Some(false);
            };
            st.font_size = fs.max(1);
            st.line_height = match st.line_height_mult {
                Some(m) => (st.font_size.saturating_mul(u32::from(m)).saturating_add(50) / 100)
                    .max(st.font_size),
                None => ((st.font_size as f32 * 1.32).round() as u32)
                    .max(st.font_size.saturating_add(4)),
            };
            Some(true)
        }
        "line-height" => {
            if low == "normal" {
                st.line_height_mult = None;
                st.line_height = ((st.font_size as f32 * 1.32).round() as u32)
                    .max(st.font_size.saturating_add(4));
                return Some(true);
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
                Some(true)
            } else if let Some(lh) = eval_length_px(low, st.font_size, st.font_size, ctx.env)
                .map(|n| n.max(0) as u32)
            {
                st.line_height_mult = None;
                st.line_height = lh.max(st.font_size);
                Some(true)
            } else {
                Some(false)
            }
        }
        "font-weight" => {
            if matches!(low, "normal" | "lighter") {
                st.font_bold = false;
                Some(true)
            } else if matches!(low, "bold" | "bolder") {
                st.font_bold = true;
                Some(true)
            } else if let Some(n) = low.parse::<u32>().ok().filter(|v| (1..=1000).contains(v)) {
                st.font_bold = n >= 600;
                Some(true)
            } else {
                Some(false)
            }
        }
        "font-family" => {
            st.font_mono = low.contains("mono")
                || low.contains("courier")
                || low.contains("consolas")
                || low.contains("menlo")
                || low.contains("jetbrains");
            Some(true)
        }
        "text-align" => {
            st.text_align = match low {
                "left" | "start" | "justify" => TextAlign::Left,
                "center" => TextAlign::Center,
                "right" | "end" => TextAlign::Right,
                _ => return Some(false),
            };
            Some(true)
        }
        "white-space" => {
            if !matches!(
                low,
                "normal" | "pre" | "pre-wrap" | "pre-line" | "nowrap" | "break-spaces"
            ) {
                return Some(false);
            }
            st.preserve_newlines = matches!(low, "pre" | "pre-wrap" | "pre-line");
            st.nowrap = low == "nowrap";
            Some(true)
        }
        _ => None,
    }
}

fn apply_svg_paint_prop(
    st: &mut StyleV2,
    is_fill: bool,
    low: &str,
    dark_mode: bool,
) -> bool {
    let bit = if is_fill { SVG_EXP_FILL } else { SVG_EXP_STROKE };
    let val = if matches!(low, "inherit" | "unset") {
        st.svg_explicit &= !bit;
        if is_fill {
            st.svg_fill = SvgCssPaint::Unset;
        } else {
            st.svg_stroke = SvgCssPaint::Unset;
        }
        return true;
    } else if low == "initial" {
        if is_fill { SvgCssPaint::CurrentColor } else { SvgCssPaint::None }
    } else if low == "none" {
        SvgCssPaint::None
    } else if low == "currentcolor" {
        SvgCssPaint::CurrentColor
    } else {
        let Some(c) = parse_color_with_context(low, dark_mode, st.color) else {
            return false;
        };
        SvgCssPaint::Color(c)
    };
    if is_fill {
        st.svg_fill = val;
    } else {
        st.svg_stroke = val;
    }
    st.svg_explicit |= bit;
    true
}

fn apply_svg_opacity_prop(st: &mut StyleV2, is_fill: bool, low: &str) -> bool {
    let bit = if is_fill { SVG_EXP_FILL_OP } else { SVG_EXP_STROKE_OP };
    let v = if matches!(low, "inherit" | "unset") {
        st.svg_explicit &= !bit;
        return true;
    } else if low == "initial" {
        1.0
    } else {
        let Some(parsed) = low.parse::<f32>().ok().filter(|n| n.is_finite()) else {
            return false;
        };
        parsed.min(1.0).max(0.0)
    };
    if is_fill {
        st.svg_fill_opacity = v;
    } else {
        st.svg_stroke_opacity = v;
    }
    st.svg_explicit |= bit;
    true
}

fn apply_svg_prop(st: &mut StyleV2, k: &str, low: &str, ctx: &ApplyCtx<'_>) -> Option<bool> {
    let dark = st.color_scheme.unwrap_or(ctx.env.dark_mode);
    match k {
        "fill" => Some(apply_svg_paint_prop(st, true, low, dark)),
        "stroke" => Some(apply_svg_paint_prop(st, false, low, dark)),
        "fill-opacity" => Some(apply_svg_opacity_prop(st, true, low)),
        "stroke-opacity" => Some(apply_svg_opacity_prop(st, false, low)),
        "stroke-width" => {
            if matches!(low, "inherit" | "unset") {
                st.svg_explicit &= !SVG_EXP_STROKE_W;
                return Some(true);
            }
            let sw = if low == "initial" {
                1.0
            } else if let Some(n) = low
                .strip_suffix("px")
                .unwrap_or(low)
                .trim()
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite() && *v >= 0.0)
            {
                n
            } else if let Some(px) = eval_length_px(low, ctx.pw, st.font_size, ctx.env) {
                px.max(0) as f32
            } else {
                return Some(false);
            };
            st.svg_stroke_width = sw;
            st.svg_explicit |= SVG_EXP_STROKE_W;
            Some(true)
        }
        _ => None,
    }
}

pub(super) fn apply_visual_text_prop(
    st: &mut StyleV2,
    k: &str,
    low: &str,
    raw: &str,
    ctx: &ApplyCtx<'_>,
) -> Option<bool> {
    apply_paint_border(st, k, low, raw, ctx)
        .or_else(|| apply_svg_prop(st, k, low, ctx))
        .or_else(|| apply_font_text(st, k, low, ctx))
}
