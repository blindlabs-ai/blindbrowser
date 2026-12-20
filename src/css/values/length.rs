//! CSS length, unit, calc()/min()/max()/clamp()/env(), and box-edge parsers.

use crate::css_selectors::MediaEnv;

use super::stylesheet::split_top_level;

pub fn eval_length_px(raw: &str, parent_px: u32, font_px: u32, env: &MediaEnv) -> Option<i32> {
    eval_length_px_opt(raw, Some(parent_px), font_px, env)
}

/// Evaluates a linear CSS length/percentage/calc expression into `(px_offset, pct_ratio)`.
/// Resolved value for any parent basis `p` is `px_offset + pct_ratio * p`.
pub(crate) fn eval_length_linear(raw: &str, font_px: u32, env: &MediaEnv) -> Option<(f32, f32)> {
    let s = raw.trim();
    if !s.contains('%') {
        let v = eval_length_f64(s, None, font_px, env, 0)?;
        return Some((v as f32, 0.0));
    }
    let low = s.to_ascii_lowercase();
    if low.contains("min(") || low.contains("max(") || low.contains("clamp(") {
        return None;
    }
    let v0 = eval_length_f64(s, Some(0), font_px, env, 0)?;
    let v1000 = eval_length_f64(s, Some(1000), font_px, env, 0)?;
    let pct_ratio = ((v1000 - v0) / 1000.0) as f32;
    Some((v0 as f32, pct_ratio))
}

pub(crate) fn eval_length_px_opt(
    raw: &str,
    parent_px: Option<u32>,
    font_px: u32,
    env: &MediaEnv,
) -> Option<i32> {
    eval_length_f64(raw, parent_px, font_px, env, 0).map(|v| v.round() as i32)
}

fn unit_multiplier(
    unit: &str,
    parent_px: Option<u32>,
    font_px: u32,
    env: &MediaEnv,
) -> Option<f64> {
    match unit {
        "" | "px" => Some(1.0),
        "pt" => Some(4.0 / 3.0),
        "rem" => Some(f64::from(env.root_font_px)),
        "em" => Some(f64::from(font_px)),
        "vw" => Some(f64::from(env.viewport_w) / 100.0),
        "dvh" | "svh" | "vh" => Some(f64::from(env.viewport_h) / 100.0),
        "vmin" => Some(f64::from(env.viewport_w.min(env.viewport_h)) / 100.0),
        "vmax" => Some(f64::from(env.viewport_w.max(env.viewport_h)) / 100.0),
        "%" => parent_px.map(|p| f64::from(p) / 100.0),
        _ => None,
    }
}

pub(super) fn eval_length_f64(
    raw: &str,
    parent_px: Option<u32>,
    font_px: u32,
    env: &MediaEnv,
    depth: usize,
) -> Option<f64> {
    if depth > 16 {
        return None;
    }
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let nd = depth.saturating_add(1);
    if let Some(inner) = strip_ci_fn(s, "env(") {
        let parts = split_top_level(inner, b',');
        return parts
            .get(1)
            .and_then(|fb| eval_length_f64(fb, parent_px, font_px, env, nd))
            .or(Some(0.0));
    }
    for (prefix, is_max) in [("max(", true), ("min(", false)] {
        if let Some(inner) = strip_ci_fn(s, prefix) {
            let mut best: Option<f64> = None;
            for tok in split_top_level(inner, b',') {
                let v = eval_length_f64(tok, parent_px, font_px, env, nd)?;
                best = Some(match best {
                    None => v,
                    Some(cur) => {
                        if is_max {
                            cur.max(v)
                        } else {
                            cur.min(v)
                        }
                    }
                });
            }
            return best;
        }
    }
    if let Some(inner) = strip_ci_fn(s, "clamp(") {
        let parts = split_top_level(inner, b',');
        if parts.len() >= 3 {
            let lo = eval_length_f64(parts[0], parent_px, font_px, env, nd)?;
            let mid = eval_length_f64(parts[1], parent_px, font_px, env, nd)?;
            let hi = eval_length_f64(parts[2], parent_px, font_px, env, nd)?;
            return Some(mid.max(lo).min(hi));
        }
        return None;
    }
    if let Some(inner) = strip_ci_fn(s, "calc(") {
        return eval_calc_expr_f64(inner, parent_px, font_px, env, nd);
    }
    if let Some(inner) = s.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        return eval_calc_expr_f64(inner, parent_px, font_px, env, nd);
    }
    let bytes = s.as_bytes();
    let mut split = bytes.len();
    while split > 0 && (bytes[split - 1].is_ascii_alphabetic() || bytes[split - 1] == b'%') {
        split = split.saturating_sub(1);
    }
    let num_s = s.get(..split)?.trim();
    let unit_s = s.get(split..)?.trim().to_ascii_lowercase();
    let val = num_s.parse::<f64>().ok().filter(|v| v.is_finite())?;
    let mul = unit_multiplier(&unit_s, parent_px, font_px, env)?;
    Some(val * mul)
}

fn strip_ci_fn<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() > prefix.len()
        && s.ends_with(')')
        && s.get(..prefix.len())?.eq_ignore_ascii_case(prefix)
    {
        s.get(prefix.len()..s.len().saturating_sub(1))
    } else {
        None
    }
}

struct CalcCursor<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    parent_px: Option<u32>,
    font_px: u32,
    env: &'a MediaEnv,
    depth: usize,
}

impl<'a> CalcCursor<'a> {
    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if !b.is_ascii_whitespace() {
                break;
            }
            self.pos = self.pos.saturating_add(1);
        }
    }

    fn parse_binop(&mut self, mul_div: bool) -> Option<f64> {
        let mut lhs = if mul_div {
            self.parse_unary()?
        } else {
            self.parse_binop(true)?
        };
        loop {
            self.skip_ws();
            let op = self.bytes.get(self.pos).copied();
            let matched = if mul_div {
                matches!(op, Some(b'*' | b'/'))
            } else {
                matches!(op, Some(b'+' | b'-'))
            };
            if !matched {
                break;
            }
            self.pos = self.pos.saturating_add(1);
            let rhs = if mul_div {
                self.parse_unary()?
            } else {
                self.parse_binop(true)?
            };
            match op {
                Some(b'+') => lhs += rhs,
                Some(b'-') => lhs -= rhs,
                Some(b'*') => lhs *= rhs,
                Some(b'/') if rhs != 0.0 => lhs /= rhs,
                _ => return None,
            }
        }
        Some(lhs)
    }

    fn parse_unary(&mut self) -> Option<f64> {
        self.skip_ws();
        match self.bytes.get(self.pos).copied() {
            Some(b'+') => {
                self.pos = self.pos.saturating_add(1);
                self.parse_unary()
            }
            Some(b'-') => {
                self.pos = self.pos.saturating_add(1);
                self.parse_unary().map(|v| -v)
            }
            _ => self.parse_primary(),
        }
    }

    fn parse_primary(&mut self) -> Option<f64> {
        self.skip_ws();
        let start = self.pos;
        if self.bytes.get(start).copied() == Some(b'(') {
            self.pos = start.saturating_add(1);
            let v = self.parse_binop(false)?;
            self.skip_ws();
            if self.bytes.get(self.pos).copied() != Some(b')') {
                return None;
            }
            self.pos = self.pos.saturating_add(1);
            return Some(v);
        }
        let rest = self.src.get(start..)?;
        for prefix in ["calc(", "min(", "max(", "clamp(", "env("] {
            if rest.len() >= prefix.len()
                && rest
                    .get(..prefix.len())
                    .is_some_and(|p| p.eq_ignore_ascii_case(prefix))
            {
                let mut d = 1usize;
                let mut k = start.saturating_add(prefix.len());
                while k < self.bytes.len() {
                    match self.bytes[k] {
                        b'(' => d = d.saturating_add(1),
                        b')' => {
                            d = d.saturating_sub(1);
                            if d == 0 {
                                let end = k.saturating_add(1);
                                self.pos = end;
                                return eval_length_f64(
                                    self.src.get(start..end)?,
                                    self.parent_px,
                                    self.font_px,
                                    self.env,
                                    self.depth.saturating_add(1),
                                );
                            }
                        }
                        _ => {}
                    }
                    k = k.saturating_add(1);
                }
                return None;
            }
        }
        let mut seen_digit = false;
        let mut seen_dot = false;
        while let Some(&b) = self.bytes.get(self.pos) {
            if b.is_ascii_digit() {
                seen_digit = true;
                self.pos = self.pos.saturating_add(1);
            } else if b == b'.' && !seen_dot {
                seen_dot = true;
                self.pos = self.pos.saturating_add(1);
            } else {
                break;
            }
        }
        if !seen_digit {
            return None;
        }
        if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
            let saved = self.pos;
            self.pos = self.pos.saturating_add(1);
            if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
                self.pos = self.pos.saturating_add(1);
            }
            let exp_start = self.pos;
            while let Some(&b) = self.bytes.get(self.pos) {
                if b.is_ascii_digit() {
                    self.pos = self.pos.saturating_add(1);
                } else {
                    break;
                }
            }
            if self.pos == exp_start {
                self.pos = saved;
            }
        }
        let num_end = self.pos;
        let num_val = self
            .src
            .get(start..num_end)?
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())?;
        let unit_start = self.pos;
        if self.bytes.get(self.pos).copied() == Some(b'%') {
            self.pos = self.pos.saturating_add(1);
        } else {
            while let Some(&b) = self.bytes.get(self.pos) {
                if !b.is_ascii_alphabetic() {
                    break;
                }
                self.pos = self.pos.saturating_add(1);
            }
        }
        let unit_raw = self.src.get(unit_start..self.pos)?;
        let unit_low = unit_raw.to_ascii_lowercase();
        let mul = unit_multiplier(&unit_low, self.parent_px, self.font_px, self.env)?;
        Some(num_val * mul)
    }
}

fn eval_calc_expr_f64(
    inner: &str,
    parent_px: Option<u32>,
    font_px: u32,
    env: &MediaEnv,
    depth: usize,
) -> Option<f64> {
    if depth > 16 {
        return None;
    }
    let mut cur = CalcCursor {
        src: inner,
        bytes: inner.as_bytes(),
        pos: 0,
        parent_px,
        font_px,
        env,
        depth,
    };
    let val = cur.parse_binop(false)?;
    cur.skip_ws();
    if cur.pos != cur.bytes.len() || !val.is_finite() {
        return None;
    }
    Some(val)
}

pub(crate) fn expand_edges_4<T: Copy>(vals: &[T], zero: T) -> [T; 4] {
    match vals {
        [a] => [*a, *a, *a, *a],
        [v, h] => [*v, *h, *v, *h],
        [t, h, b] => [*t, *h, *b, *h],
        [t, r, b, l, ..] => [*t, *r, *b, *l],
        [] => [zero; 4],
    }
}

pub(crate) fn parse_edges_v2(raw: &str, pw: u32, fs: u32, env: &MediaEnv) -> [u32; 4] {
    let vals: Vec<u32> = split_top_level(raw, b' ')
        .into_iter()
        .filter_map(|t| {
            if t == "auto" {
                Some(0)
            } else {
                eval_length_px(t, pw, fs, env).map(|n| n.max(0) as u32)
            }
        })
        .collect();
    expand_edges_4(&vals, 0)
}

pub(crate) fn parse_edges_v2_signed(raw: &str, pw: u32, fs: u32, env: &MediaEnv) -> [i32; 4] {
    let vals: Vec<i32> = split_top_level(raw, b' ')
        .into_iter()
        .filter_map(|t| {
            if t == "auto" {
                Some(0)
            } else {
                eval_length_px(t, pw, fs, env)
            }
        })
        .collect();
    expand_edges_4(&vals, 0)
}
