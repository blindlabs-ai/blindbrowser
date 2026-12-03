//! CSS declaration application, length/edge parsers, and color parsers.

use crate::css_parse::{Align, ColorRgba, ComputedStyle, Display, Edges, FlexDir, Justify};

pub fn apply_decl(st: &mut ComputedStyle, key: &str, val: &str) {
    let low = val.trim().to_ascii_lowercase();
    match key {
        "display" => match low.as_str() {
            "none" => st.display = Display::None,
            "flex" => st.display = Display::Flex,
            _ => st.display = Display::Block,
        },
        "flex-direction" => match low.as_str() {
            "column" => st.flex_direction = FlexDir::Column,
            _ => st.flex_direction = FlexDir::Row,
        },
        "justify-content" => match low.as_str() {
            "center" => st.justify_content = Justify::Center,
            "flex-end" | "end" => st.justify_content = Justify::End,
            "space-between" => st.justify_content = Justify::SpaceBetween,
            _ => st.justify_content = Justify::Start,
        },
        "align-items" => match low.as_str() {
            "flex-start" | "start" => st.align_items = Align::Start,
            "center" => st.align_items = Align::Center,
            "flex-end" | "end" => st.align_items = Align::End,
            _ => st.align_items = Align::Stretch,
        },
        "gap" => st.gap = parse_px(&low).unwrap_or(st.gap),
        "padding" => st.padding = parse_edges(&low),
        "margin" => st.margin = parse_edges(&low),
        "width" => st.width = parse_px(&low),
        "height" => st.height = parse_px(&low),
        "background" | "background-color" => {
            if let Some(c) = parse_color(&low) {
                st.background = c;
            }
        }
        "color" => {
            if let Some(c) = parse_color(&low) {
                st.color = c;
            }
        }
        "border-color" => st.border_color = parse_color(&low),
        "border" => {
            for tok in low.split_whitespace() {
                if let Some(c) = parse_color(tok) {
                    st.border_color = Some(c);
                }
            }
        }
        "border-radius" => st.border_radius = parse_px(&low).unwrap_or(st.border_radius),
        "font-size" => {
            if let Some(px) = parse_px(&low) {
                st.font_size = px.max(8);
            }
        }
        "font-weight" => {
            st.font_bold = low == "bold" || low.parse::<u32>().is_ok_and(|n| n >= 600);
        }
        _ => {}
    }
}

fn parse_px(s: &str) -> Option<u32> {
    s.trim().trim_end_matches("px").parse::<u32>().ok()
}

fn parse_edges(s: &str) -> Edges {
    let vals: Vec<u32> = s.split_whitespace().filter_map(parse_px).collect();
    match vals.as_slice() {
        [a] => Edges { top: *a, right: *a, bottom: *a, left: *a },
        [v, h] => Edges { top: *v, right: *h, bottom: *v, left: *h },
        [t, h, b] => Edges { top: *t, right: *h, bottom: *b, left: *h },
        [t, r, b, l, ..] => Edges { top: *t, right: *r, bottom: *b, left: *l },
        [] => Edges::ZERO,
    }
}

pub fn parse_color(s: &str) -> Option<ColorRgba> {
    parse_color_with_scheme(s, false)
}

pub fn parse_color_with_scheme(s: &str, dark_mode: bool) -> Option<ColorRgba> {
    let low = s.trim().to_ascii_lowercase();
    if let Some(inner) = low.strip_prefix("light-dark(").and_then(|r| r.strip_suffix(')')) {
        let parts = crate::css_values::split_top_level(inner, b',');
        if parts.len() == 2 {
            let light = parse_color_with_scheme(parts[0], dark_mode)?;
            let dark = parse_color_with_scheme(parts[1], dark_mode)?;
            return Some(if dark_mode { dark } else { light });
        }
        return None;
    }
    if let Some(hex) = low.strip_prefix('#') {
        return parse_hex_color(hex);
    }
    if low.starts_with("rgb(") || low.starts_with("rgba(") {
        return parse_rgb_color(&low);
    }
    match low.as_str() {
        "transparent" => Some(ColorRgba::TRANSPARENT),
        "white" => Some(ColorRgba::WHITE),
        "black" => Some(ColorRgba { r: 0, g: 0, b: 0, a: 255 }),
        "red" => Some(ColorRgba { r: 220, g: 38, b: 38, a: 255 }),
        "green" => Some(ColorRgba { r: 22, g: 163, b: 74, a: 255 }),
        "blue" => Some(ColorRgba { r: 37, g: 99, b: 235, a: 255 }),
        "gray" | "grey" => Some(ColorRgba { r: 107, g: 114, b: 128, a: 255 }),
        "orange" => Some(ColorRgba { r: 234, g: 88, b: 12, a: 255 }),
        "yellow" => Some(ColorRgba { r: 234, g: 179, b: 8, a: 255 }),
        "cyan" => Some(ColorRgba { r: 6, g: 182, b: 212, a: 255 }),
        "navy" => Some(ColorRgba { r: 30, g: 58, b: 138, a: 255 }),
        "tan" => Some(ColorRgba { r: 210, g: 180, b: 140, a: 255 }),
        "silver" => Some(ColorRgba { r: 192, g: 192, b: 192, a: 255 }),
        "maroon" => Some(ColorRgba { r: 128, g: 0, b: 0, a: 255 }),
        "purple" => Some(ColorRgba { r: 128, g: 0, b: 128, a: 255 }),
        "fuchsia" | "magenta" => Some(ColorRgba { r: 255, g: 0, b: 255, a: 255 }),
        "lime" => Some(ColorRgba { r: 0, g: 255, b: 0, a: 255 }),
        "olive" => Some(ColorRgba { r: 128, g: 128, b: 0, a: 255 }),
        "teal" => Some(ColorRgba { r: 0, g: 128, b: 128, a: 255 }),
        "aqua" => Some(ColorRgba { r: 0, g: 255, b: 255, a: 255 }),
        "pink" => Some(ColorRgba { r: 255, g: 192, b: 203, a: 255 }),
        "brown" => Some(ColorRgba { r: 165, g: 42, b: 42, a: 255 }),
        "gold" => Some(ColorRgba { r: 255, g: 215, b: 0, a: 255 }),
        "indigo" => Some(ColorRgba { r: 75, g: 0, b: 130, a: 255 }),
        "violet" => Some(ColorRgba { r: 238, g: 130, b: 238, a: 255 }),
        "coral" => Some(ColorRgba { r: 255, g: 127, b: 80, a: 255 }),
        "crimson" => Some(ColorRgba { r: 220, g: 20, b: 60, a: 255 }),
        "khaki" => Some(ColorRgba { r: 240, g: 230, b: 140, a: 255 }),
        "plum" => Some(ColorRgba { r: 221, g: 160, b: 221, a: 255 }),
        "salmon" => Some(ColorRgba { r: 250, g: 128, b: 114, a: 255 }),
        "sienna" => Some(ColorRgba { r: 160, g: 82, b: 45, a: 255 }),
        "thistle" => Some(ColorRgba { r: 216, g: 191, b: 216, a: 255 }),
        "tomato" => Some(ColorRgba { r: 255, g: 99, b: 71, a: 255 }),
        "turquoise" => Some(ColorRgba { r: 64, g: 224, b: 208, a: 255 }),
        "wheat" => Some(ColorRgba { r: 245, g: 222, b: 179, a: 255 }),
        "rebeccapurple" => Some(ColorRgba { r: 102, g: 51, b: 153, a: 255 }),
        _ => None,
    }
}

fn parse_rgb_color(low: &str) -> Option<ColorRgba> {
    let open = low.find('(')?;
    let inner = low.get(open.saturating_add(1)..low.rfind(')')?)?;
    let parts: Vec<&str> = inner
        .split(|c: char| c == ',' || c == '/' || c.is_ascii_whitespace())
        .filter(|t| !t.is_empty())
        .collect();
    if parts.len() < 3 {
        return None;
    }
    let bound_u8 = |v: f32| -> u8 {
        let r = v.round();
        if r <= 0.0 { 0 } else if r >= 255.0 { 255 } else { r as u8 }
    };
    let ch = |tok: &str| -> Option<u8> {
        if let Some(p) = tok.strip_suffix('%') {
            return p.parse::<f32>().ok().map(|v| bound_u8(v * 2.55));
        }
        tok.parse::<f32>().ok().map(bound_u8)
    };
    let (r, g, b) = (ch(parts[0])?, ch(parts[1])?, ch(parts[2])?);
    let a = match parts.get(3).copied() {
        None => 255,
        Some(t) => {
            if let Some(p) = t.strip_suffix('%') {
                p.parse::<f32>().ok().map(|v| bound_u8(v * 2.55))?
            } else {
                let v = t.parse::<f32>().ok()?;
                let scaled = if v <= 1.0 { v * 255.0 } else { v };
                bound_u8(scaled)
            }
        }
    };
    Some(ColorRgba { r, g, b, a })
}

fn parse_hex_color(hex: &str) -> Option<ColorRgba> {
    if hex.len() == 3 {
        let r = u8::from_str_radix(hex.get(0..1)?, 16).ok()?;
        let g = u8::from_str_radix(hex.get(1..2)?, 16).ok()?;
        let b = u8::from_str_radix(hex.get(2..3)?, 16).ok()?;
        return Some(ColorRgba {
            r: r.saturating_mul(17),
            g: g.saturating_mul(17),
            b: b.saturating_mul(17),
            a: 255,
        });
    }
    if hex.len() == 6 || hex.len() == 8 {
        let r = u8::from_str_radix(hex.get(0..2)?, 16).ok()?;
        let g = u8::from_str_radix(hex.get(2..4)?, 16).ok()?;
        let b = u8::from_str_radix(hex.get(4..6)?, 16).ok()?;
        let a = if hex.len() == 8 {
            u8::from_str_radix(hex.get(6..8)?, 16).ok()?
        } else {
            255
        };
        return Some(ColorRgba { r, g, b, a });
    }
    None
}

pub fn strip_css_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(pos) = rest.find("/*") {
        out.push_str(rest.get(..pos).unwrap_or(""));
        let after = rest.get(pos.saturating_add(2)..).unwrap_or("");
        match after.find("*/") {
            Some(end) => rest = after.get(end.saturating_add(2)..).unwrap_or(""),
            None => return out,
        }
    }
    out.push_str(rest);
    out
}

pub(crate) fn parse_aspect_ratio(low: &str) -> Option<(u32, u32)> {
    let cleaned = low.replace("auto", "");
    let s = cleaned.trim();
    if s.is_empty() {
        return None;
    }
    if let Some((a_s, b_s)) = s.split_once('/') {
        let (a, b) = (a_s.trim().parse::<f32>().ok()?, b_s.trim().parse::<f32>().ok()?);
        if !a.is_finite() || !b.is_finite() || a <= 0.0 || b <= 0.0 {
            return None;
        }
        let (ai, bi) = (a.round(), b.round());
        if (a - ai).abs() < 0.001 && (b - bi).abs() < 0.001 && ai >= 1.0 && bi >= 1.0 {
            return Some((ai as u32, bi as u32));
        }
        return Some((((a * 1000.0).round() as u32).max(1), ((b * 1000.0).round() as u32).max(1)));
    }
    let r = s.parse::<f32>().ok()?;
    if !r.is_finite() || r <= 0.0 {
        return None;
    }
    Some((((r * 1000.0).round() as u32).max(1), 1000))
}

fn next_transform_call(s: &str) -> Option<(&str, &str, &str)> {
    let trimmed = s.trim_start();
    let open = trimmed.find('(')?;
    let fn_name = trimmed.get(..open)?.trim();
    let after = trimmed.get(open.saturating_add(1)..)?;
    let mut depth = 1usize;
    let mut end = None;
    for (idx, b) in after.bytes().enumerate() {
        if b == b'(' {
            depth = depth.saturating_add(1);
        } else if b == b')' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                end = Some(idx);
                break;
            }
        }
    }
    let end_i = end?;
    Some((fn_name, after.get(..end_i)?, after.get(end_i.saturating_add(1)..)?))
}

pub(crate) fn parse_transform_translate(
    low: &str,
    pw: u32,
    ph: u32,
    fs: u32,
    env: &crate::css_selectors::MediaEnv,
) -> (i32, i32, i32, i32, bool) {
    if low == "none" || low.is_empty() {
        return (0, 0, 0, 0, false);
    }
    let (mut tx, mut ty, mut tx_pct, mut ty_pct, mut has_t) = (0i32, 0i32, 0i32, 0i32, false);
    let mut rest = low;
    let parse_arg = |arg: &str, parent_px: u32| -> (i32, i32) {
        let t = arg.trim();
        if let Some(p) = t.strip_suffix('%') {
            if let Ok(v) = p.trim().parse::<f32>() {
                return (0, (v * 100.0).round() as i32);
            }
        }
        (crate::css_values::eval_length_px(t, parent_px, fs, env).unwrap_or(0), 0)
    };
    while let Some((fn_name, inner, next_rest)) = next_transform_call(rest) {
        rest = next_rest;
        has_t = true;
        let args = crate::css_values::split_top_level(inner, b',');
        match fn_name {
            "translate" | "translate3d" => {
                if let Some(a0) = args.first() {
                    let (px, pct) = parse_arg(a0, pw);
                    tx = tx.saturating_add(px);
                    tx_pct = tx_pct.saturating_add(pct);
                }
                if let Some(a1) = args.get(1) {
                    let (px, pct) = parse_arg(a1, ph);
                    ty = ty.saturating_add(px);
                    ty_pct = ty_pct.saturating_add(pct);
                }
            }
            "translatex" => {
                if let Some(a0) = args.first() {
                    let (px, pct) = parse_arg(a0, pw);
                    tx = tx.saturating_add(px);
                    tx_pct = tx_pct.saturating_add(pct);
                }
            }
            "translatey" => {
                if let Some(a0) = args.first() {
                    let (px, pct) = parse_arg(a0, ph);
                    ty = ty.saturating_add(px);
                    ty_pct = ty_pct.saturating_add(pct);
                }
            }
            _ => {}
        }
    }
    (tx, ty, tx_pct, ty_pct, has_t)
}
