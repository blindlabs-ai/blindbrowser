//! W3C CSS Color 4/5 parser and conversions (sRGB, HSL, HWB, Lab/LCH, Oklab/Oklch, color-mix).

use std::f64::consts::PI;

use crate::css_layout::ColorRgba;
use crate::css_selectors::MediaEnv;

use super::length::eval_length_f64;
use super::stylesheet::split_top_level;

#[derive(Clone, Copy)]
struct FgRgba {
    r: f64,
    g: f64,
    b: f64,
    a: f64,
}

#[derive(Clone, Copy)]
enum MixSpace {
    Srgb,
    SrgbLinear,
    Oklab,
    Oklch,
    Lab,
    Lch,
    Hsl,
    Hwb,
}

#[derive(Clone, Copy)]
enum HueMethod {
    Shorter,
    Longer,
    Increasing,
    Decreasing,
}

#[inline]
fn clamp01(v: f64) -> f64 {
    if !v.is_finite() || v <= 0.0 {
        0.0
    } else if v >= 1.0 {
        1.0
    } else {
        v
    }
}

#[inline]
fn to_u8_unit(v: f64) -> u8 {
    let r = (clamp01(v) * 255.0).round();
    if r <= 0.0 {
        0
    } else if r >= 255.0 {
        255
    } else {
        r as u8
    }
}

#[inline]
fn to_u8_255(v: f64) -> u8 {
    if !v.is_finite() || v <= 0.0 {
        0
    } else if v >= 255.0 {
        255
    } else {
        v.round() as u8
    }
}

#[inline]
fn srgb_to_linear(c: f64) -> f64 {
    let sign = if c < 0.0 { -1.0 } else { 1.0 };
    let abs = c.abs();
    if abs <= 0.04045 {
        c / 12.92
    } else {
        sign * ((abs + 0.055) / 1.055).powf(2.4)
    }
}

#[inline]
fn linear_to_srgb(c: f64) -> f64 {
    let clamped = clamp01(c);
    if clamped <= 0.0031308 {
        12.92 * clamped
    } else {
        1.055 * clamped.powf(1.0 / 2.4) - 0.055
    }
}

fn eval_color_num(tok: &str, pct_scale: f64) -> Option<f64> {
    let t = tok.trim();
    if t.eq_ignore_ascii_case("none") {
        return Some(0.0);
    }
    if t.contains('(') {
        let env = MediaEnv::new(1280, 720);
        if t.contains('%') {
            return eval_length_f64(t, Some(1), 16, &env, 0).map(|v| v * pct_scale);
        }
        return eval_length_f64(t, None, 16, &env, 0);
    }
    if let Some(p) = t.strip_suffix('%') {
        return p
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
            .map(|v| v / 100.0 * pct_scale);
    }
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn eval_angle_deg(tok: &str) -> Option<f64> {
    let t = tok.trim();
    if t.eq_ignore_ascii_case("none") {
        return Some(0.0);
    }
    let deg = if let Some(v) = t.strip_suffix("deg") {
        v.trim().parse::<f64>().ok()?
    } else if let Some(v) = t.strip_suffix("rad") {
        v.trim().parse::<f64>().ok()? * (180.0 / PI)
    } else if let Some(v) = t.strip_suffix("grad") {
        v.trim().parse::<f64>().ok()? * 0.9
    } else if let Some(v) = t.strip_suffix("turn") {
        v.trim().parse::<f64>().ok()? * 360.0
    } else if t.contains('(') {
        eval_color_num(t, 360.0)?
    } else {
        t.parse::<f64>().ok()?
    };
    if !deg.is_finite() {
        return None;
    }
    Some(deg.rem_euclid(360.0))
}

fn split_func_args(inner: &str) -> Vec<&str> {
    let mut out = Vec::new();
    for comma_part in split_top_level(inner, b',') {
        for slash_part in split_top_level(comma_part, b'/') {
            for ws_part in split_top_level(slash_part, b' ') {
                if !ws_part.is_empty() {
                    out.push(ws_part);
                }
            }
        }
    }
    out
}

fn parse_alpha(opt_tok: Option<&str>) -> Option<f64> {
    match opt_tok {
        None => Some(1.0),
        Some(t) => eval_color_num(t, 1.0).map(clamp01),
    }
}

fn oklab_to_linear_srgb(l: f64, a: f64, b: f64) -> (f64, f64, f64) {
    let l_ = l + 0.3963377774 * a + 0.2158037573 * b;
    let m_ = l - 0.1055613458 * a - 0.0638541728 * b;
    let s_ = l - 0.0894841775 * a - 1.2914855480 * b;
    let (lms_l, lms_m, lms_s) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
    (
        4.0767416621 * lms_l - 3.3077115913 * lms_m + 0.2309699292 * lms_s,
        -1.2684380046 * lms_l + 2.6097574011 * lms_m - 0.3413193965 * lms_s,
        -0.0041960863 * lms_l - 0.7034186147 * lms_m + 1.7076147010 * lms_s,
    )
}

fn linear_srgb_to_oklab(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let l = 0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b;
    let m = 0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b;
    let s = 0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b;
    let (l_, m_, s_) = (l.cbrt(), m.cbrt(), s.cbrt());
    (
        0.2104542553 * l_ + 0.7936177850 * m_ - 0.0040720468 * s_,
        1.9779984951 * l_ - 2.4285922050 * m_ + 0.4505937099 * s_,
        0.0259040371 * l_ + 0.7827717662 * m_ - 0.8086757660 * s_,
    )
}

fn lab_to_linear_srgb(l: f64, a: f64, b: f64) -> (f64, f64, f64) {
    const KAPPA: f64 = 24389.0 / 27.0;
    const EPSILON: f64 = 216.0 / 24389.0;
    let fy = (l + 16.0) / 116.0;
    let fx = a / 500.0 + fy;
    let fz = fy - b / 200.0;
    let xr = {
        let fx3 = fx * fx * fx;
        if fx3 > EPSILON { fx3 } else { (116.0 * fx - 16.0) / KAPPA }
    };
    let yr = if l > KAPPA * EPSILON { ((l + 16.0) / 116.0).powi(3) } else { l / KAPPA };
    let zr = {
        let fz3 = fz * fz * fz;
        if fz3 > EPSILON { fz3 } else { (116.0 * fz - 16.0) / KAPPA }
    };
    // D50 white point -> XYZ D50 -> Bradford D65 -> linear sRGB
    let (x50, y50, z50) = (xr * 0.3457 / 0.3585, yr, zr * (1.0 - 0.3457 - 0.3585) / 0.3585);
    let x65 = 0.9554734527 * x50 - 0.0230985369 * y50 + 0.0632593087 * z50;
    let y65 = -0.0283697069 * x50 + 1.0099954580 * y50 + 0.0210413989 * z50;
    let z65 = 0.0123140017 * x50 - 0.0205076964 * y50 + 1.3303659366 * z50;
    (
        3.2409699419 * x65 - 1.5373831776 * y65 - 0.4986107603 * z65,
        -0.9692436363 * x65 + 1.8759675015 * y65 + 0.0415550574 * z65,
        0.0556300797 * x65 - 0.2039769589 * y65 + 1.0569715142 * z65,
    )
}

fn linear_srgb_to_lab(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    const KAPPA: f64 = 24389.0 / 27.0;
    const EPSILON: f64 = 216.0 / 24389.0;
    let x65 = 0.4123907993 * r + 0.3575843394 * g + 0.1804807884 * b;
    let y65 = 0.2126390059 * r + 0.7151686788 * g + 0.0721923154 * b;
    let z65 = 0.0193308187 * r + 0.1191947798 * g + 0.9505321522 * b;
    let x50 = 1.0479298208 * x65 + 0.0229467933 * y65 - 0.0501922295 * z65;
    let y50 = 0.0296278157 * x65 + 0.9904344846 * y65 - 0.0170738250 * z65;
    let z50 = -0.0092430582 * x65 + 0.0150551449 * y65 + 0.7518742899 * z65;
    let f = |v: f64| if v > EPSILON { v.cbrt() } else { (KAPPA * v + 16.0) / 116.0 };
    let (fx, fy, fz) = (
        f(x50 / (0.3457 / 0.3585)),
        f(y50),
        f(z50 / ((1.0 - 0.3457 - 0.3585) / 0.3585)),
    );
    (116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz))
}

fn hsl_to_srgb(h_deg: f64, s: f64, l: f64) -> (f64, f64, f64) {
    let h = h_deg.rem_euclid(360.0);
    let a = s * l.min(1.0 - l);
    let ch = |n: f64| {
        let k = (n + h / 30.0).rem_euclid(12.0);
        l - a * (k - 3.0).min(9.0 - k).min(1.0).max(-1.0)
    };
    (ch(0.0), ch(8.0), ch(4.0))
}

fn srgb_to_hsl(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let d = max - min;
    let l = (min + max) * 0.5;
    if d <= 1e-12 {
        return (0.0, 0.0, l);
    }
    let s = if l == 0.0 || l == 1.0 { 0.0 } else { (max - l) / l.min(1.0 - l) };
    let h = if (max - r).abs() <= 1e-12 {
        ((g - b) / d + if g < b { 6.0 } else { 0.0 }) * 60.0
    } else if (max - g).abs() <= 1e-12 {
        ((b - r) / d + 2.0) * 60.0
    } else {
        ((r - g) / d + 4.0) * 60.0
    };
    (h.rem_euclid(360.0), s, l)
}

fn hwb_to_srgb(h_deg: f64, w: f64, b: f64) -> (f64, f64, f64) {
    if w + b >= 1.0 {
        let gray = w / (w + b);
        return (gray, gray, gray);
    }
    let (r, g, bl) = hsl_to_srgb(h_deg, 1.0, 0.5);
    let scale = 1.0 - w - b;
    (r * scale + w, g * scale + w, bl * scale + w)
}

fn parse_rgb_color(low: &str) -> Option<ColorRgba> {
    let inner = low.get(low.find('(')? + 1..low.rfind(')')?)?;
    let parts = split_func_args(inner);
    if parts.len() < 3 {
        return None;
    }
    let ch = |tok: &str| eval_color_num(tok, 255.0).map(to_u8_255);
    let (r, g, b) = (ch(parts[0])?, ch(parts[1])?, ch(parts[2])?);
    let a = match parts.get(3).copied() {
        None => 255,
        Some(t) => {
            let v = eval_color_num(t, 1.0)?;
            to_u8_255(if t.contains('%') || v <= 1.0 { v * 255.0 } else { v })
        }
    };
    Some(ColorRgba { r, g, b, a })
}

fn parse_hsl_color(low: &str) -> Option<ColorRgba> {
    let inner = low.get(low.find('(')? + 1..low.rfind(')')?)?;
    let parts = split_func_args(inner);
    if parts.len() < 3 {
        return None;
    }
    let h = eval_angle_deg(parts[0])?;
    let s = eval_color_num(parts[1], 100.0)? / 100.0;
    let l = eval_color_num(parts[2], 100.0)? / 100.0;
    let a = parse_alpha(parts.get(3).copied())?;
    let (r, g, b) = hsl_to_srgb(h, clamp01(s), clamp01(l));
    Some(ColorRgba { r: to_u8_unit(r), g: to_u8_unit(g), b: to_u8_unit(b), a: to_u8_unit(a) })
}

fn parse_hwb_color(low: &str) -> Option<ColorRgba> {
    let inner = low.get(low.find('(')? + 1..low.rfind(')')?)?;
    let parts = split_func_args(inner);
    if parts.len() < 3 {
        return None;
    }
    let h = eval_angle_deg(parts[0])?;
    let w = eval_color_num(parts[1], 1.0)?.max(0.0);
    let b = eval_color_num(parts[2], 1.0)?.max(0.0);
    let a = parse_alpha(parts.get(3).copied())?;
    let (r, g, bl) = hwb_to_srgb(h, w, b);
    Some(ColorRgba { r: to_u8_unit(r), g: to_u8_unit(g), b: to_u8_unit(bl), a: to_u8_unit(a) })
}

fn parse_lab_lch_color(low: &str, is_ok: bool, is_lch: bool) -> Option<ColorRgba> {
    let inner = low.get(low.find('(')? + 1..low.rfind(')')?)?;
    let parts = split_func_args(inner);
    if parts.len() < 3 {
        return None;
    }
    let (l_scale, c_scale, ab_scale) = if is_ok {
        (1.0, 0.4, 0.4)
    } else {
        (100.0, 150.0, 125.0)
    };
    let l = eval_color_num(parts[0], l_scale)?;
    let (a, b) = if is_lch {
        let c = eval_color_num(parts[1], c_scale)?.max(0.0);
        let h_rad = eval_angle_deg(parts[2])? * PI / 180.0;
        (c * h_rad.cos(), c * h_rad.sin())
    } else {
        (eval_color_num(parts[1], ab_scale)?, eval_color_num(parts[2], ab_scale)?)
    };
    let alpha = parse_alpha(parts.get(3).copied())?;
    let (rl, gl, bl) = if is_ok {
        oklab_to_linear_srgb(l, a, b)
    } else {
        lab_to_linear_srgb(l, a, b)
    };
    Some(ColorRgba {
        r: to_u8_unit(linear_to_srgb(rl)),
        g: to_u8_unit(linear_to_srgb(gl)),
        b: to_u8_unit(linear_to_srgb(bl)),
        a: to_u8_unit(alpha),
    })
}

fn parse_mix_arg(arg: &str, dark_mode: bool, current: ColorRgba) -> Option<(FgRgba, Option<f64>)> {
    let toks = split_top_level(arg.trim(), b' ');
    let (c_tok, p_tok) = match toks.as_slice() {
        [c] => (*c, None),
        [a, b] => {
            let pct_or_calc = a.contains('%') || a.contains("calc(");
            if let Some(p) = eval_color_num(a, 100.0).filter(|_| pct_or_calc) {
                (*b, Some(p))
            } else {
                (*a, eval_color_num(b, 100.0))
            }
        }
        _ => return None,
    };
    let c = parse_color_with_context(c_tok, dark_mode, current)?;
    Some((
        FgRgba {
            r: f64::from(c.r) / 255.0,
            g: f64::from(c.g) / 255.0,
            b: f64::from(c.b) / 255.0,
            a: f64::from(c.a) / 255.0,
        },
        p_tok.filter(|&p| p >= 0.0 && p <= 100.0),
    ))
}

fn interp_hue(h1: f64, h2: f64, w1: f64, w2: f64, method: HueMethod) -> f64 {
    let mut a = h1.rem_euclid(360.0);
    let mut b = h2.rem_euclid(360.0);
    match method {
        HueMethod::Shorter => {
            if b - a > 180.0 { a += 360.0; } else if a - b > 180.0 { b += 360.0; }
        }
        HueMethod::Longer => {
            if (0.0..180.0).contains(&(b - a)) {
                a += 360.0;
            } else if (0.0..=180.0).contains(&(a - b)) {
                b += 360.0;
            }
        }
        HueMethod::Increasing => {
            if b < a { b += 360.0; }
        }
        HueMethod::Decreasing => {
            if a < b { a += 360.0; }
        }
    }
    (a * w1 + b * w2).rem_euclid(360.0)
}

fn interp_hue_opt(
    h1: f64,
    p1: bool,
    h2: f64,
    p2: bool,
    w1: f64,
    w2: f64,
    method: HueMethod,
) -> f64 {
    if p1 && p2 {
        0.0
    } else if p1 {
        h2.rem_euclid(360.0)
    } else if p2 {
        h1.rem_euclid(360.0)
    } else {
        interp_hue(h1, h2, w1, w2, method)
    }
}

fn parse_color_mix(inner: &str, dark_mode: bool, current: ColorRgba) -> Option<ColorRgba> {
    let args = split_top_level(inner, b',');
    if args.len() != 3 {
        return None;
    }
    let method_toks = split_top_level(args[0], b' ');
    if method_toks.first().copied() != Some("in") {
        return None;
    }
    let space = match method_toks.get(1).copied()? {
        "srgb" => MixSpace::Srgb,
        "srgb-linear" => MixSpace::SrgbLinear,
        "oklab" => MixSpace::Oklab,
        "oklch" => MixSpace::Oklch,
        "lab" => MixSpace::Lab,
        "lch" => MixSpace::Lch,
        "hsl" => MixSpace::Hsl,
        "hwb" => MixSpace::Hwb,
        _ => return None,
    };
    let hue_method = match method_toks.get(2).copied() {
        Some("longer") => HueMethod::Longer,
        Some("increasing") => HueMethod::Increasing,
        Some("decreasing") => HueMethod::Decreasing,
        _ => HueMethod::Shorter,
    };
    let (c1, p1_opt) = parse_mix_arg(args[1], dark_mode, current)?;
    let (c2, p2_opt) = parse_mix_arg(args[2], dark_mode, current)?;
    let (p1, p2) = match (p1_opt, p2_opt) {
        (None, None) => (50.0, 50.0),
        (Some(p), None) => (p, 100.0 - p),
        (None, Some(p)) => (100.0 - p, p),
        (Some(a), Some(b)) => (a, b),
    };
    let sum = p1 + p2;
    if sum <= 0.0 {
        return None;
    }
    let alpha_mult = if sum < 100.0 { sum / 100.0 } else { 1.0 };
    let (w1, w2) = (p1 / sum, p2 / sum);
    let mix_a = clamp01(c1.a * w1 + c2.a * w2);
    if mix_a <= 1e-6 {
        return Some(ColorRgba::TRANSPARENT);
    }
    let unpre = |x: f64| x / mix_a;
    let to_space = |c: FgRgba| -> (f64, f64, f64) {
        match space {
            MixSpace::Srgb => (c.r, c.g, c.b),
            MixSpace::SrgbLinear => {
                (srgb_to_linear(c.r), srgb_to_linear(c.g), srgb_to_linear(c.b))
            }
            MixSpace::Oklab => linear_srgb_to_oklab(
                srgb_to_linear(c.r),
                srgb_to_linear(c.g),
                srgb_to_linear(c.b),
            ),
            MixSpace::Oklch => {
                let (l, a, b) = linear_srgb_to_oklab(
                    srgb_to_linear(c.r),
                    srgb_to_linear(c.g),
                    srgb_to_linear(c.b),
                );
                (l, (a * a + b * b).sqrt(), b.atan2(a) * 180.0 / PI)
            }
            MixSpace::Lab => linear_srgb_to_lab(
                srgb_to_linear(c.r),
                srgb_to_linear(c.g),
                srgb_to_linear(c.b),
            ),
            MixSpace::Lch => {
                let (l, a, b) = linear_srgb_to_lab(
                    srgb_to_linear(c.r),
                    srgb_to_linear(c.g),
                    srgb_to_linear(c.b),
                );
                (l, (a * a + b * b).sqrt(), b.atan2(a) * 180.0 / PI)
            }
            MixSpace::Hsl => srgb_to_hsl(c.r, c.g, c.b),
            MixSpace::Hwb => {
                let (h, _, _) = srgb_to_hsl(c.r, c.g, c.b);
                (h, c.r.min(c.g).min(c.b), 1.0 - c.r.max(c.g).max(c.b))
            }
        }
    };
    let (v1, v2) = (to_space(c1), to_space(c2));
    let (r, g, b) = match space {
        MixSpace::Oklch | MixSpace::Lch => {
            let l = unpre(v1.0 * c1.a * w1 + v2.0 * c2.a * w2);
            let ch = unpre(v1.1 * c1.a * w1 + v2.1 * c2.a * w2);
            let h_deg = interp_hue_opt(
                v1.2,
                v1.1 < 1e-5,
                v2.2,
                v2.1 < 1e-5,
                w1,
                w2,
                hue_method,
            );
            let h_rad = h_deg * PI / 180.0;
            let (rl, gl, bl) = if matches!(space, MixSpace::Oklch) {
                oklab_to_linear_srgb(l, ch * h_rad.cos(), ch * h_rad.sin())
            } else {
                lab_to_linear_srgb(l, ch * h_rad.cos(), ch * h_rad.sin())
            };
            (linear_to_srgb(rl), linear_to_srgb(gl), linear_to_srgb(bl))
        }
        MixSpace::Hsl | MixSpace::Hwb => {
            let is_hsl = matches!(space, MixSpace::Hsl);
            let (p1_pow, p2_pow) = if is_hsl {
                (v1.1 < 1e-5, v2.1 < 1e-5)
            } else {
                (v1.1 + v1.2 >= 1.0 - 1e-5, v2.1 + v2.2 >= 1.0 - 1e-5)
            };
            let h = interp_hue_opt(v1.0, p1_pow, v2.0, p2_pow, w1, w2, hue_method);
            let c_a = unpre(v1.1 * c1.a * w1 + v2.1 * c2.a * w2);
            let c_b = unpre(v1.2 * c1.a * w1 + v2.2 * c2.a * w2);
            if is_hsl {
                hsl_to_srgb(h, c_a, c_b)
            } else {
                hwb_to_srgb(h, c_a, c_b)
            }
        }
        MixSpace::Srgb => (
            unpre(v1.0 * c1.a * w1 + v2.0 * c2.a * w2),
            unpre(v1.1 * c1.a * w1 + v2.1 * c2.a * w2),
            unpre(v1.2 * c1.a * w1 + v2.2 * c2.a * w2),
        ),
        MixSpace::SrgbLinear => (
            linear_to_srgb(unpre(v1.0 * c1.a * w1 + v2.0 * c2.a * w2)),
            linear_to_srgb(unpre(v1.1 * c1.a * w1 + v2.1 * c2.a * w2)),
            linear_to_srgb(unpre(v1.2 * c1.a * w1 + v2.2 * c2.a * w2)),
        ),
        MixSpace::Oklab | MixSpace::Lab => {
            let (x0, x1, x2) = (
                unpre(v1.0 * c1.a * w1 + v2.0 * c2.a * w2),
                unpre(v1.1 * c1.a * w1 + v2.1 * c2.a * w2),
                unpre(v1.2 * c1.a * w1 + v2.2 * c2.a * w2),
            );
            let (rl, gl, bl) = if matches!(space, MixSpace::Oklab) {
                oklab_to_linear_srgb(x0, x1, x2)
            } else {
                lab_to_linear_srgb(x0, x1, x2)
            };
            (linear_to_srgb(rl), linear_to_srgb(gl), linear_to_srgb(bl))
        }
    };
    Some(ColorRgba {
        r: to_u8_unit(r),
        g: to_u8_unit(g),
        b: to_u8_unit(b),
        a: to_u8_unit(mix_a * alpha_mult),
    })
}

fn parse_hex_color(hex: &str) -> Option<ColorRgba> {
    if hex.len() == 3 || hex.len() == 4 {
        let r = u8::from_str_radix(hex.get(0..1)?, 16).ok()?;
        let g = u8::from_str_radix(hex.get(1..2)?, 16).ok()?;
        let b = u8::from_str_radix(hex.get(2..3)?, 16).ok()?;
        let a = if hex.len() == 4 {
            u8::from_str_radix(hex.get(3..4)?, 16).ok()?.saturating_mul(17)
        } else {
            255
        };
        return Some(ColorRgba {
            r: r.saturating_mul(17),
            g: g.saturating_mul(17),
            b: b.saturating_mul(17),
            a,
        });
    }
    if hex.len() == 6 || hex.len() == 8 {
        let r = u8::from_str_radix(hex.get(0..2)?, 16).ok()?;
        let g = u8::from_str_radix(hex.get(2..4)?, 16).ok()?;
        let b = u8::from_str_radix(hex.get(4..6)?, 16).ok()?;
        let a = if hex.len() == 8 { u8::from_str_radix(hex.get(6..8)?, 16).ok()? } else { 255 };
        return Some(ColorRgba { r, g, b, a });
    }
    None
}

pub(crate) fn parse_color_with_scheme(s: &str, dark_mode: bool) -> Option<ColorRgba> {
    parse_color_with_context(s, dark_mode, ColorRgba::BLACK)
}

pub(crate) fn parse_color_with_context(
    s: &str,
    dark_mode: bool,
    current_color: ColorRgba,
) -> Option<ColorRgba> {
    let low = s.trim().to_ascii_lowercase();
    if let Some(inner) = low.strip_prefix("light-dark(").and_then(|r| r.strip_suffix(')')) {
        let parts = split_top_level(inner, b',');
        if parts.len() == 2 {
            let light = parse_color_with_context(parts[0], dark_mode, current_color)?;
            let dark = parse_color_with_context(parts[1], dark_mode, current_color)?;
            return Some(if dark_mode { dark } else { light });
        }
        return None;
    }
    if let Some(inner) = low.strip_prefix("color-mix(").and_then(|r| r.strip_suffix(')')) {
        return parse_color_mix(inner, dark_mode, current_color);
    }
    if let Some(hex) = low.strip_prefix('#') {
        return parse_hex_color(hex);
    }
    if low.starts_with("rgb(") || low.starts_with("rgba(") {
        return parse_rgb_color(&low);
    }
    if low.starts_with("hsl(") || low.starts_with("hsla(") {
        return parse_hsl_color(&low);
    }
    if low.starts_with("hwb(") {
        return parse_hwb_color(&low);
    }
    if low.starts_with("oklch(") {
        return parse_lab_lch_color(&low, true, true);
    }
    if low.starts_with("oklab(") {
        return parse_lab_lch_color(&low, true, false);
    }
    if low.starts_with("lch(") {
        return parse_lab_lch_color(&low, false, true);
    }
    if low.starts_with("lab(") {
        return parse_lab_lch_color(&low, false, false);
    }
    match low.as_str() {
        "currentcolor" => Some(current_color),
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
