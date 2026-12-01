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
    if css.contains("/*") {
        let stripped = strip_css_comments(css);
        parse_blocks(&stripped, env, &mut rules, 0, None);
    } else {
        parse_blocks(css, env, &mut rules, 0, None);
    }
    rules
}

fn find_matching_brace(bytes: &[u8], body_start: usize) -> Option<usize> {
    let (mut d, mut k, mut quote, mut esc) = (1usize, body_start, 0u8, false);
    while k < bytes.len() {
        let b = bytes[k];
        if esc {
            esc = false;
        } else if quote != 0 {
            if b == b'\\' { esc = true; }
            else if b == quote { quote = 0; }
        } else {
            match b {
                b'"' | b'\'' => quote = b,
                b'{' => d = d.saturating_add(1),
                b'}' => {
                    d = d.saturating_sub(1);
                    if d == 0 { return Some(k); }
                }
                _ => {}
            }
        }
        k = k.saturating_add(1);
    }
    None
}

fn find_top_level_open_brace(src: &str, start: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let (mut k, mut quote, mut esc) = (start, 0u8, false);
    while k < bytes.len() {
        let b = bytes[k];
        if esc {
            esc = false;
        } else if quote != 0 {
            if b == b'\\' { esc = true; }
            else if b == quote { quote = 0; }
        } else {
            match b {
                b'"' | b'\'' => quote = b,
                b'{' => return Some(k),
                _ => {}
            }
        }
        k = k.saturating_add(1);
    }
    None
}

fn expand_nested_selectors(parents: &[&str], child_hdr: &str) -> Vec<String> {
    let children = split_top_level(child_hdr, b',');
    let mut out = Vec::new();
    for p in parents {
        for c in &children {
            if out.len() >= 64 { return out; }
            if c.contains('&') {
                out.push(c.replace('&', p));
            } else {
                out.push(format!("{p} {c}"));
            }
        }
    }
    out
}

fn parse_blocks(
    src: &str,
    env: &MediaEnv,
    out: &mut Vec<CssRuleV2>,
    depth: usize,
    parent_sels: Option<&[&str]>,
) {
    if depth > 8 { return; }
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut direct_css = String::new();
    while i < bytes.len() {
        let Some(open) = find_top_level_open_brace(src, i) else {
            if parent_sels.is_some() {
                direct_css.push_str(src.get(i..).unwrap_or(""));
            }
            break;
        };
        let raw_hdr = src.get(i..open).unwrap_or("").trim();
        let (header, leading_decls) = match raw_hdr.rsplit_once(';') {
            Some((lead, tail)) => (tail.trim(), Some(lead)),
            None => (raw_hdr, None),
        };
        if let Some(lead) = leading_decls {
            if parent_sels.is_some() {
                direct_css.push_str(lead);
                direct_css.push(';');
            }
        }
        let body_start = open.saturating_add(1);
        let Some(body_end) = find_matching_brace(bytes, body_start) else { break };
        let body = src.get(body_start..body_end).unwrap_or("");
        i = body_end.saturating_add(1);
        if let Some(cond) = header.strip_prefix("@media") {
            if media_matches(cond.trim(), env) {
                parse_blocks(body, env, out, depth.saturating_add(1), parent_sels);
            }
            continue;
        }
        if header.starts_with("@layer")
            || header.starts_with("@supports")
            || header.starts_with("@container")
            || header.starts_with("@scope")
        {
            parse_blocks(body, env, out, depth.saturating_add(1), parent_sels);
            continue;
        }
        if header.starts_with('@') || header.is_empty() { continue; }
        if let Some(parents) = parent_sels {
            let nested = expand_nested_selectors(parents, header);
            let nested_refs: Vec<&str> = nested.iter().map(String::as_str).collect();
            emit_rule_body(body, &nested_refs, env, out, depth);
        } else {
            let sels = split_top_level(header, b',');
            if !sels.is_empty() {
                emit_rule_body(body, &sels, env, out, depth);
            }
        }
    }
    if let Some(parents) = parent_sels {
        if !direct_css.trim().is_empty() {
            let decls = parse_decls_v2(&direct_css);
            if !decls.is_empty() {
                for &sel in parents {
                    out.push(CssRuleV2 {
                        selector: sel.to_string(),
                        specificity: selector_specificity(sel),
                        decls: decls.clone(),
                    });
                }
            }
        }
    }
}

fn emit_rule_body(
    body: &str,
    sels: &[&str],
    env: &MediaEnv,
    out: &mut Vec<CssRuleV2>,
    depth: usize,
) {
    if body.contains('{') && depth < 8 {
        parse_blocks(body, env, out, depth.saturating_add(1), Some(sels));
        return;
    }
    let decls = parse_decls_v2(body);
    if decls.is_empty() { return; }
    for &sel in sels {
        out.push(CssRuleV2 {
            selector: sel.to_string(),
            specificity: selector_specificity(sel),
            decls: decls.clone(),
        });
    }
}

fn single_media_query_matches(query: &str, env: &MediaEnv) -> bool {
    let mut q = query.trim();
    if q.is_empty() { return true; }
    let mut negate = false;
    if let Some(rest) = q.strip_prefix("not ").or_else(|| q.strip_prefix("NOT ")) {
        negate = true;
        q = rest.trim_start();
    } else if let Some(rest) = q.strip_prefix("only ").or_else(|| q.strip_prefix("ONLY ")) {
        q = rest.trim_start();
    }
    let mut matched = true;
    for raw_part in split_top_level(q, b' ') {
        let p = raw_part.trim();
        if p.is_empty() || p.eq_ignore_ascii_case("and") { continue; }
        if !p.starts_with('(') {
            let ty = p.to_ascii_lowercase();
            if !matches!(ty.as_str(), "all" | "screen") {
                matched = false;
                break;
            }
            continue;
        }
        let inner = p.strip_prefix('(').and_then(|s| s.strip_suffix(')')).unwrap_or(p).trim();
        let Some((k, v)) = inner.split_once(':') else { continue };
        let (key, val) = (k.trim().to_ascii_lowercase(), v.trim().to_ascii_lowercase());
        let ok = match key.as_str() {
            "max-width" => eval_length_px(&val, env.viewport_w, env.root_font_px, env)
                .is_none_or(|px| (env.viewport_w as i32) <= px),
            "min-width" => eval_length_px(&val, env.viewport_w, env.root_font_px, env)
                .is_none_or(|px| (env.viewport_w as i32) >= px),
            "prefers-color-scheme" => !((val == "dark" && !env.dark_mode) || (val == "light" && env.dark_mode)),
            _ => true,
        };
        if !ok {
            matched = false;
            break;
        }
    }
    if negate { !matched } else { matched }
}

fn media_matches(cond: &str, env: &MediaEnv) -> bool {
    let parts = split_top_level(cond, b',');
    if parts.is_empty() { return true; }
    parts.into_iter().any(|q| single_media_query_matches(q, env))
}

pub(crate) fn parse_decls_v2(part: &str) -> Vec<CssDeclV2> {
    split_top_level(part, b';')
        .into_iter()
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
    if depth > 16 || !raw.contains("var(") {
        return raw.to_string();
    }
    let mut cur = raw.to_string();
    let mut cursor = 0usize;
    for _ in 0..64 {
        let Some(rel) = cur.get(cursor..).and_then(|s| s.find("var(")) else { break };
        let pos = cursor.saturating_add(rel);
        let after = cur.get(pos.saturating_add(4)..).unwrap_or("");
        let (mut d, mut end, mut quote, mut esc) = (1usize, None, 0u8, false);
        for (idx, &b) in after.as_bytes().iter().enumerate() {
            if esc {
                esc = false;
            } else if quote != 0 {
                if b == b'\\' { esc = true; }
                else if b == quote { quote = 0; }
            } else if b == b'"' || b == b'\'' {
                quote = b;
            } else if b == b'(' {
                d = d.saturating_add(1);
            } else if b == b')' {
                d = d.saturating_sub(1);
                if d == 0 { end = Some(idx); break; }
            }
        }
        let Some(end_i) = end else { break };
        let inner = after.get(..end_i).unwrap_or("");
        let (name, fb) = inner
            .split_once(',')
            .map_or((inner.trim(), None), |(n, f)| (n.trim(), Some(f.trim())));
        let repl = if let Some(val) = vars.get(name).filter(|v| !v.is_empty()) {
            let resolved = resolve_var_expr(val, vars, depth.saturating_add(1));
            if resolved.is_empty() {
                fb.map(|f| resolve_var_expr(f, vars, depth.saturating_add(1))).unwrap_or_default()
            } else {
                resolved
            }
        } else {
            fb.map(|f| resolve_var_expr(f, vars, depth.saturating_add(1))).unwrap_or_default()
        };
        let tail_start = pos.saturating_add(4).saturating_add(end_i).saturating_add(1);
        cur = format!(
            "{}{}{}",
            cur.get(..pos).unwrap_or(""),
            repl,
            cur.get(tail_start..).unwrap_or("")
        );
        cursor = pos.saturating_add(repl.len());
    }
    cur
}

pub(crate) fn split_top_level(s: &str, sep: u8) -> Vec<&str> {
    let (mut p_depth, mut b_depth, mut quote, mut esc) = (0usize, 0usize, 0u8, false);
    let (mut start, mut out) = (0usize, Vec::new());
    for (i, &b) in s.as_bytes().iter().enumerate() {
        if esc {
            esc = false;
            continue;
        }
        if quote != 0 {
            if b == b'\\' { esc = true; }
            else if b == quote { quote = 0; }
            continue;
        }
        match b {
            b'"' | b'\'' => quote = b,
            b'(' => p_depth = p_depth.saturating_add(1),
            b')' => p_depth = p_depth.saturating_sub(1),
            b'[' => b_depth = b_depth.saturating_add(1),
            b']' => b_depth = b_depth.saturating_sub(1),
            _ if p_depth == 0 && b_depth == 0
                && ((sep == b' ' && b.is_ascii_whitespace()) || (sep != b' ' && b == sep)) =>
            {
                let tok = s.get(start..i).unwrap_or("").trim();
                if !tok.is_empty() { out.push(tok); }
                start = i.saturating_add(1);
            }
            _ => {}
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
        return eval_calc_expr(inner, parent_px, font_px, env);
    }
    if let Some(inner) = s.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
        return eval_calc_expr(inner, parent_px, font_px, env);
    }
    let units: [(&str, f32); 9] = [
        ("px", 1.0), ("pt", 4.0 / 3.0), ("rem", env.root_font_px as f32), ("em", font_px as f32),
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

fn eval_calc_expr(inner: &str, parent_px: u32, font_px: u32, env: &MediaEnv) -> Option<i32> {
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
    Some(acc.round() as i32)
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
