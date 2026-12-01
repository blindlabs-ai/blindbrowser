//! CSS3 stylesheet parser, @media queries, var(--*), calc(), units, and grid-track parsing.

use crate::css_cascade::GridTrack;
use crate::css_props::strip_css_comments;
use crate::css_selectors::{selector_specificity, MediaEnv, Specificity};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CssDeclV2 {
    pub prop: String,
    pub val: String,
    pub important: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CssRuleV2 {
    pub selector: String,
    pub specificity: Specificity,
    pub decls: Vec<CssDeclV2>,
}

pub fn parse_stylesheet_v2(css: &str, env: &MediaEnv) -> Vec<CssRuleV2> {
    let mut rules = Vec::new();
    parse_blocks(&strip_css_comments(css), env, &mut rules, 0);
    rules
}

fn parse_blocks(src: &str, env: &MediaEnv, out: &mut Vec<CssRuleV2>, depth: usize) {
    if depth > 4 { return; }
    let (bytes, mut i) = (src.as_bytes(), 0usize);
    while let Some(rest) = src.get(i..) {
        let Some(open) = rest.find('{') else { break };
        let raw_hdr = rest.get(..open).unwrap_or("").trim();
        let header = raw_hdr.rsplit_once(';').map_or(raw_hdr, |(_, tail)| tail.trim());
        let body_start = i.saturating_add(open).saturating_add(1);
        let (mut d, mut end_i, mut k) = (1usize, None, body_start);
        while k < bytes.len() {
            match bytes.get(k).copied() {
                Some(b'{') => d = d.saturating_add(1),
                Some(b'}') => {
                    d = d.saturating_sub(1);
                    if d == 0 { end_i = Some(k); break; }
                }
                _ => {}
            }
            k = k.saturating_add(1);
        }
        let Some(body_end) = end_i else { break };
        let body = src.get(body_start..body_end).unwrap_or("");
        i = body_end.saturating_add(1);
        if let Some(cond) = header.strip_prefix("@media") {
            if media_matches(cond.trim(), env) {
                parse_blocks(body, env, out, depth.saturating_add(1));
            }
            continue;
        }
        if header.starts_with("@layer") || header.starts_with("@supports") {
            parse_blocks(body, env, out, depth.saturating_add(1));
            continue;
        }
        if header.starts_with('@') || header.is_empty() { continue; }
        let decls = parse_decls_v2(body);
        if decls.is_empty() { continue; }
        for sel in header.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            out.push(CssRuleV2 {
                selector: sel.to_string(),
                specificity: selector_specificity(sel),
                decls: decls.clone(),
            });
        }
    }
}

fn media_matches(cond: &str, env: &MediaEnv) -> bool {
    for part in cond.split("and") {
        let p = part.trim().trim_start_matches('(').trim_end_matches(')').trim();
        let Some((k, v)) = p.split_once(':') else { continue };
        let (key, val) = (k.trim().to_ascii_lowercase(), v.trim().to_ascii_lowercase());
        match key.as_str() {
            "max-width" => if val.trim_end_matches("px").parse::<u32>().is_ok_and(|px| env.viewport_w > px) { return false; },
            "min-width" => if val.trim_end_matches("px").parse::<u32>().is_ok_and(|px| env.viewport_w < px) { return false; },
            "prefers-color-scheme" => if (val == "dark" && !env.dark_mode) || (val == "light" && env.dark_mode) { return false; },
            _ => {}
        }
    }
    true
}

pub(crate) fn parse_decls_v2(part: &str) -> Vec<CssDeclV2> {
    part.split(';')
        .filter_map(|item| {
            let (k, v) = item.split_once(':')?;
            let k_trim = k.trim();
            let prop = if k_trim.starts_with("--") {
                k_trim.to_string()
            } else {
                k_trim.to_ascii_lowercase()
            };
            let trimmed = v.trim();
            let low_end = trimmed.to_ascii_lowercase();
            let (val, important) = if low_end.ends_with("!important") {
                let cut = trimmed.len().saturating_sub(10);
                (trimmed.get(..cut).unwrap_or("").trim().to_string(), true)
            } else {
                (trimmed.to_string(), false)
            };
            (!prop.is_empty() && !val.is_empty()).then_some(CssDeclV2 { prop, val, important })
        })
        .collect()
}

pub fn resolve_var_expr(raw: &str, vars: &BTreeMap<String, String>, depth: usize) -> String {
    if depth > 12 { return raw.to_string(); }
    let Some(pos) = raw.find("var(") else { return raw.to_string() };
    let after = raw.get(pos.saturating_add(4)..).unwrap_or("");
    let (mut d, mut end) = (1usize, None);
    for (idx, &b) in after.as_bytes().iter().enumerate() {
        if b == b'(' { d = d.saturating_add(1); }
        else if b == b')' {
            d = d.saturating_sub(1);
            if d == 0 { end = Some(idx); break; }
        }
    }
    let Some(end_i) = end else { return raw.to_string() };
    let inner = after.get(..end_i).unwrap_or("");
    let (name, fb) = inner
        .split_once(',')
        .map_or((inner.trim(), None), |(n, f)| (n.trim(), Some(f.trim())));
    let src = vars.get(name).map(String::as_str).or(fb).unwrap_or("");
    let repl = resolve_var_expr(src, vars, depth.saturating_add(1));
    let merged = format!(
        "{}{}{}",
        raw.get(..pos).unwrap_or(""), repl, after.get(end_i.saturating_add(1)..).unwrap_or("")
    );
    resolve_var_expr(&merged, vars, depth.saturating_add(1))
}

pub(crate) fn split_top_level(s: &str, sep: u8) -> Vec<&str> {
    let (mut depth, mut start, mut out) = (0usize, 0usize, Vec::new());
    for (i, &b) in s.as_bytes().iter().enumerate() {
        if b == b'(' { depth = depth.saturating_add(1); }
        else if b == b')' { depth = depth.saturating_sub(1); }
        else if depth == 0 && ((sep == b' ' && b.is_ascii_whitespace()) || (sep != b' ' && b == sep)) {
            let tok = s.get(start..i).unwrap_or("").trim();
            if !tok.is_empty() { out.push(tok); }
            start = i.saturating_add(1);
        }
    }
    let tail = s.get(start..).unwrap_or("").trim();
    if !tail.is_empty() { out.push(tail); }
    out
}

pub fn eval_length_px(raw: &str, parent_px: u32, font_px: u32, env: &MediaEnv) -> Option<i32> {
    let s = raw.trim();
    if let Some(inner) = s.strip_prefix("env(").and_then(|t| t.strip_suffix(')')) {
        let parts = split_top_level(inner, b',');
        return parts.get(1).and_then(|fb| eval_length_px(fb, parent_px, font_px, env)).or(Some(0));
    }
    for (prefix, is_max) in [("max(", true), ("min(", false)] {
        if let Some(inner) = s.strip_prefix(prefix).and_then(|t| t.strip_suffix(')')) {
            let it = split_top_level(inner, b',').into_iter()
                .filter_map(|t| eval_length_px(t, parent_px, font_px, env));
            return if is_max { it.max() } else { it.min() };
        }
    }
    if let Some(inner) = s.strip_prefix("clamp(").and_then(|t| t.strip_suffix(')')) {
        let vals: Vec<i32> = split_top_level(inner, b',').into_iter()
            .filter_map(|t| eval_length_px(t, parent_px, font_px, env))
            .collect();
        if vals.len() >= 3 { return Some(vals[1].max(vals[0]).min(vals[2])); }
    }
    if let Some(inner) = s.strip_prefix("calc(").and_then(|t| t.strip_suffix(')')) {
        let toks = split_top_level(inner, b' ');
        let mut acc = eval_length_px(toks.first()?, parent_px, font_px, env)? as f32;
        let mut i: usize = 1;
        while i.saturating_add(1) < toks.len() {
            let (op, rhs_s) = (*toks.get(i)?, *toks.get(i.saturating_add(1))?);
            let rhs = rhs_s.parse::<f32>().ok()
                .or_else(|| eval_length_px(rhs_s, parent_px, font_px, env).map(|v| v as f32))?;
            acc = match op {
                "+" => acc + rhs, "-" => acc - rhs, "*" => acc * rhs,
                "/" if rhs != 0.0 => acc / rhs, _ => acc,
            };
            i = i.saturating_add(2);
        }
        return Some(acc.round() as i32);
    }
    let units: [(&str, f32); 8] = [
        ("px", 1.0), ("rem", env.root_font_px as f32), ("em", font_px as f32),
        ("vw", env.viewport_w as f32 / 100.0), ("dvh", env.viewport_h as f32 / 100.0),
        ("svh", env.viewport_h as f32 / 100.0), ("vh", env.viewport_h as f32 / 100.0),
        ("%", parent_px as f32 / 100.0),
    ];
    for (u, mul) in units {
        if let Some(v) = s.strip_suffix(u).and_then(|n| n.trim().parse::<f32>().ok()) {
            return Some((v * mul).round() as i32);
        }
    }
    s.parse::<f32>().ok().map(|v| v.round() as i32)
}

pub(crate) fn parse_edges_v2(raw: &str, pw: u32, fs: u32, env: &MediaEnv) -> [u32; 4] {
    let vals: Vec<u32> = split_top_level(raw, b' ')
        .into_iter()
        .filter_map(|t| if t == "auto" { Some(0) } else { eval_length_px(t, pw, fs, env).map(|n| n.max(0) as u32) })
        .collect();
    match vals.as_slice() {
        [a] => [*a, *a, *a, *a],
        [v, h] => [*v, *h, *v, *h],
        [t, h, b] => [*t, *h, *b, *h],
        [t, r, b, l, ..] => [*t, *r, *b, *l],
        [] => [0; 4],
    }
}

fn parse_single_track(raw: &str, pw: u32, fs: u32, env: &MediaEnv) -> Option<GridTrack> {
    let t = raw.trim();
    if let Some(inner) = t.strip_prefix("minmax(").and_then(|s| s.strip_suffix(')')) {
        let parts = split_top_level(inner, b',');
        return parts.get(1).or(parts.first()).and_then(|m| parse_single_track(m, pw, fs, env));
    }
    if let Some(inner) = t.strip_prefix("fit-content(").and_then(|s| s.strip_suffix(')')) {
        return parse_single_track(inner, pw, fs, env);
    }
    if matches!(t, "auto" | "min-content" | "max-content") { return Some(GridTrack::Fr(100)); }
    if let Some(f) = t.strip_suffix("fr").and_then(|n| n.trim().parse::<f32>().ok()) {
        return Some(GridTrack::Fr(((f * 100.0).round() as u32).max(1)));
    }
    if let Some(p) = t.strip_suffix('%').and_then(|n| n.trim().parse::<f32>().ok()) {
        return Some(GridTrack::Pct(p.round().max(0.0) as u32));
    }
    eval_length_px(t, pw, fs, env).map(|px| GridTrack::Px(px.max(0) as u32))
}

pub(crate) fn parse_grid_tracks(raw: &str, pw: u32, fs: u32, env: &MediaEnv) -> Vec<GridTrack> {
    let mut out = Vec::new();
    for tok in split_top_level(raw, b' ') {
        if let Some(inner) = tok.strip_prefix("repeat(").and_then(|s| s.strip_suffix(')')) {
            let parts = split_top_level(inner, b',');
            if parts.len() >= 2 {
                let cnt = parts[0].trim().parse::<usize>().unwrap_or_else(|_| {
                    let auto_c = pw / 220;
                    if auto_c < 1 { 1 } else if auto_c > 4 { 4 } else { auto_c as usize }
                }).min(32);
                let sub = parse_grid_tracks(parts[1], pw, fs, env);
                for _ in 0..cnt { out.extend_from_slice(&sub); }
                continue;
            }
        }
        if let Some(tr) = parse_single_track(tok, pw, fs, env) {
            out.push(tr);
        }
    }
    out
}
