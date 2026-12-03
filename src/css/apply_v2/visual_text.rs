//! Background, border, color, font, and text property declaration handlers.

use crate::css_cascade::{StyleV2, TextAlign};
use crate::css_layout::ColorRgba;
use crate::css_props::parse_color_with_scheme;
use crate::css_selectors::MediaEnv;
use crate::css_values::{eval_length_px, split_top_level};

use super::types::ApplyCtx;

fn extract_gradient_color(tok: &str, dark_mode: bool) -> Option<ColorRgba> {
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
            if let Some(c) = parse_color_with_scheme(part, dark_mode) {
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

fn find_color_token(low: &str, dark_mode: bool) -> Option<ColorRgba> {
    if let Some(c) = parse_color_with_scheme(low, dark_mode) {
        return Some(c);
    }
    let layers = split_top_level(low, b',');
    for layer in layers.iter().rev() {
        for tok in split_top_level(layer, b' ') {
            if let Some(c) = parse_color_with_scheme(tok, dark_mode) {
                if c.a > 0 {
                    return Some(c);
                }
            }
        }
    }
    for layer in layers.iter().rev() {
        for tok in split_top_level(layer, b' ') {
            if let Some(c) = extract_gradient_color(tok, dark_mode) {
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
}

fn apply_border_shorthand(
    st: &mut StyleV2,
    low: &str,
    pw: u32,
    env: &MediaEnv,
    dark_mode: bool,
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
            if let Some(c) = parse_color_with_scheme(tok, dark_mode) {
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
    let Some(first_c) = toks.iter().try_fold(None, |acc, tok| {
        let c = parse_color_with_scheme(tok, dark_mode)?;
        Some(acc.or(Some(c)))
    }) else {
        return false;
    };
    st.border_color = first_c;
    true
}

fn apply_paint_border(st: &mut StyleV2, k: &str, low: &str, ctx: &ApplyCtx<'_>) -> Option<bool> {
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
        "background" | "background-color" => {
            if (k == "background" && low == "none") || matches!(low, "initial" | "unset") {
                st.background = ColorRgba::TRANSPARENT;
                return Some(true);
            }
            let Some(c) = find_color_token(low, dark) else {
                return Some(false);
            };
            if st.bg_clip_text && c.a > 0 {
                st.color = c;
                st.background = ColorRgba::TRANSPARENT;
            } else {
                st.background = c;
            }
            Some(true)
        }
        "background-clip" | "-webkit-background-clip" => {
            if low == "text" {
                st.bg_clip_text = true;
                if st.background.a > 0 {
                    st.color = st.background;
                    st.background = ColorRgba::TRANSPARENT;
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
                let Some(parsed) = parse_color_with_scheme(low, dark) else {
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
        "border-style" => Some(apply_border_style_prop(st, low, 4)),
        "border-top-style"
        | "border-right-style"
        | "border-bottom-style"
        | "border-left-style" => Some(apply_border_style_prop(st, low, 1)),
        "border-width" => Some(apply_border_width_prop(st, low, ctx.pw, ctx.env, 4)),
        "border-top-width"
        | "border-right-width"
        | "border-bottom-width"
        | "border-left-width" => Some(apply_border_width_prop(st, low, ctx.pw, ctx.env, 1)),
        "border" | "border-top" | "border-right" | "border-bottom" | "border-left" => {
            Some(apply_border_shorthand(st, low, ctx.pw, ctx.env, dark))
        }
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

pub(super) fn apply_visual_text_prop(
    st: &mut StyleV2,
    k: &str,
    low: &str,
    ctx: &ApplyCtx<'_>,
) -> Option<bool> {
    apply_paint_border(st, k, low, ctx).or_else(|| apply_font_text(st, k, low, ctx))
}
