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

fn has_nested_media_parens(inner: &str) -> bool {
    let bytes = inner.as_bytes();
    let (mut depth, mut prev_ident) = (0usize, false);
    for &b in bytes {
        if b == b'(' {
            if depth == 0 && !prev_ident {
                return true;
            }
            depth = depth.saturating_add(1);
            prev_ident = false;
        } else if b == b')' {
            depth = depth.saturating_sub(1);
            prev_ident = false;
        } else {
            prev_ident = b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
        }
    }
    false
}

fn feature_px(name: &str, env: &MediaEnv) -> Option<(u32, f64)> {
    match name {
        "width" => Some((env.viewport_w, f64::from(env.viewport_w))),
        "height" => Some((env.viewport_h, f64::from(env.viewport_h))),
        _ => None,
    }
}

fn cmp_media_op(lhs: f64, op: &str, rhs: f64) -> bool {
    match op {
        "<=" => lhs <= rhs,
        ">=" => lhs >= rhs,
        "<" => lhs < rhs,
        ">" => lhs > rhs,
        "=" => (lhs - rhs).abs() < 0.5,
        _ => false,
    }
}

fn eval_media_range(inner: &str, env: &MediaEnv) -> bool {
    let bytes = inner.as_bytes();
    let (mut p_depth, mut i) = (0usize, 0usize);
    let mut ops: [(usize, usize, &str); 2] = [(0, 0, ""); 2];
    let mut op_cnt = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'(' {
            p_depth = p_depth.saturating_add(1);
        } else if b == b')' {
            p_depth = p_depth.saturating_sub(1);
        } else if p_depth == 0 && matches!(b, b'<' | b'>' | b'=') {
            let two = bytes.get(i.saturating_add(1)).copied() == Some(b'=');
            let (op_str, len) = match (b, two) {
                (b'<', true) => ("<=", 2usize),
                (b'>', true) => (">=", 2usize),
                (b'<', false) => ("<", 1usize),
                (b'>', false) => (">", 1usize),
                (b'=', false) => ("=", 1usize),
                _ => return false,
            };
            if op_cnt >= 2 {
                return false;
            }
            ops[op_cnt] = (i, i.saturating_add(len), op_str);
            op_cnt = op_cnt.saturating_add(1);
            i = i.saturating_add(len);
            continue;
        }
        i = i.saturating_add(1);
    }
    if op_cnt == 1 {
        let (s, e, op) = ops[0];
        let a = inner.get(..s).unwrap_or("").trim();
        let b = inner.get(e..).unwrap_or("").trim();
        if a.is_empty() || b.is_empty() {
            return false;
        }
        let a_low = a.to_ascii_lowercase();
        if let Some((base_px, fval)) = feature_px(&a_low, env) {
            return eval_length_f64(b, Some(base_px), env.root_font_px, env, 0)
                .is_some_and(|rhs| cmp_media_op(fval, op, rhs));
        }
        let b_low = b.to_ascii_lowercase();
        if let Some((base_px, fval)) = feature_px(&b_low, env) {
            return eval_length_f64(a, Some(base_px), env.root_font_px, env, 0)
                .is_some_and(|lhs| cmp_media_op(lhs, op, fval));
        }
        return false;
    }
    if op_cnt == 2 {
        let (s1, e1, op1) = ops[0];
        let (s2, e2, op2) = ops[1];
        let same_dir = (op1.starts_with('<') && op2.starts_with('<'))
            || (op1.starts_with('>') && op2.starts_with('>'));
        if !same_dir {
            return false;
        }
        let a = inner.get(..s1).unwrap_or("").trim();
        let mid = inner.get(e1..s2).unwrap_or("").trim().to_ascii_lowercase();
        let b = inner.get(e2..).unwrap_or("").trim();
        if a.is_empty() || b.is_empty() {
            return false;
        }
        let Some((base_px, fval)) = feature_px(&mid, env) else { return false };
        let Some(lv) = eval_length_f64(a, Some(base_px), env.root_font_px, env, 0) else { return false };
        let Some(rv) = eval_length_f64(b, Some(base_px), env.root_font_px, env, 0) else { return false };
        return cmp_media_op(lv, op1, fval) && cmp_media_op(fval, op2, rv);
    }
    false
}

fn eval_media_feature(inner: &str, env: &MediaEnv) -> bool {
    let Some((k, v)) = inner.split_once(':') else {
        return eval_media_range(inner, env);
    };
    let (key, val) = (k.trim().to_ascii_lowercase(), v.trim().to_ascii_lowercase());
    match key.as_str() {
        "max-width" => eval_length_f64(&val, Some(env.viewport_w), env.root_font_px, env, 0)
            .is_some_and(|px| f64::from(env.viewport_w) <= px),
        "min-width" => eval_length_f64(&val, Some(env.viewport_w), env.root_font_px, env, 0)
            .is_some_and(|px| f64::from(env.viewport_w) >= px),
        "max-height" => eval_length_f64(&val, Some(env.viewport_h), env.root_font_px, env, 0)
            .is_some_and(|px| f64::from(env.viewport_h) <= px),
        "min-height" => eval_length_f64(&val, Some(env.viewport_h), env.root_font_px, env, 0)
            .is_some_and(|px| f64::from(env.viewport_h) >= px),
        "width" => eval_length_f64(&val, Some(env.viewport_w), env.root_font_px, env, 0)
            .is_some_and(|px| (f64::from(env.viewport_w) - px).abs() < 0.5),
        "height" => eval_length_f64(&val, Some(env.viewport_h), env.root_font_px, env, 0)
            .is_some_and(|px| (f64::from(env.viewport_h) - px).abs() < 0.5),
        "prefers-color-scheme" => {
            (val == "dark" && env.dark_mode) || (val == "light" && !env.dark_mode)
        }
        "hover" => val == "hover",
        "pointer" => val == "fine",
        "prefers-reduced-motion" => val == "no-preference",
        "forced-colors" => val == "none",
        "orientation" => {
            (val == "landscape" && env.viewport_w >= env.viewport_h)
                || (val == "portrait" && env.viewport_h > env.viewport_w)
        }
        _ => false,
    }
}

fn eval_media_atom(tok: &str, env: &MediaEnv, depth: usize) -> bool {
    if depth > 8 {
        return false;
    }
    if !tok.starts_with('(') {
        return matches!(tok.to_ascii_lowercase().as_str(), "all" | "screen");
    }
    let Some(inner) = tok.strip_prefix('(').and_then(|s| s.strip_suffix(')')).map(str::trim) else {
        return false;
    };
    if inner.is_empty() {
        return false;
    }
    let low = inner.to_ascii_lowercase();
    if low.starts_with("not ") || has_nested_media_parens(inner) {
        return single_media_query_matches_depth(inner, env, depth.saturating_add(1));
    }
    eval_media_feature(inner, env)
}

fn single_media_query_matches_depth(query: &str, env: &MediaEnv, depth: usize) -> bool {
    if depth > 8 {
        return false;
    }
    let mut q = query.trim();
    if q.is_empty() {
        return true;
    }
    let mut negate = false;
    if q.len() >= 4 && q.as_bytes()[..3].eq_ignore_ascii_case(b"not") && q.as_bytes()[3].is_ascii_whitespace() {
        negate = true;
        q = q[4..].trim_start();
    } else if q.len() >= 5 && q.as_bytes()[..4].eq_ignore_ascii_case(b"only") && q.as_bytes()[4].is_ascii_whitespace() {
        q = q[5..].trim_start();
    }
    let toks = split_top_level(q, b' ');
    if toks.is_empty() {
        return false;
    }
    let mut any_or_true = false;
    let mut clause_ok = true;
    let mut clause_has_term = false;
    let mut neg_next = false;
    for raw_part in toks {
        let p = raw_part.trim();
        if p.is_empty() || p.eq_ignore_ascii_case("and") {
            continue;
        }
        if p.eq_ignore_ascii_case("or") {
            if clause_has_term && clause_ok {
                any_or_true = true;
                break;
            }
            clause_ok = true;
            clause_has_term = false;
            neg_next = false;
            continue;
        }
        if p.eq_ignore_ascii_case("not") {
            neg_next = !neg_next;
            continue;
        }
        clause_has_term = true;
        if clause_ok {
            let res = eval_media_atom(p, env, depth.saturating_add(1));
            let eff = if neg_next { !res } else { res };
            if !eff {
                clause_ok = false;
            }
        }
        neg_next = false;
    }
    let matched = any_or_true || (clause_has_term && clause_ok);
    if negate { !matched } else { matched }
}

pub(crate) fn media_matches(cond: &str, env: &MediaEnv) -> bool {
    let parts = split_top_level(cond, b',');
    if parts.is_empty() {
        return true;
    }
    parts.into_iter().any(|q| single_media_query_matches_depth(q, env, 0))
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
    eval_length_px_opt(raw, Some(parent_px), font_px, env)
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
        "%" => parent_px.map(|p| f64::from(p) / 100.0),
        _ => None,
    }
}

fn eval_length_f64(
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
                    Some(cur) => if is_max { cur.max(v) } else { cur.min(v) },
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

    fn parse_expr(&mut self) -> Option<f64> {
        let mut lhs = self.parse_term()?;
        loop {
            self.skip_ws();
            let op = match self.bytes.get(self.pos).copied() {
                Some(b @ (b'+' | b'-')) => b,
                _ => break,
            };
            self.pos = self.pos.saturating_add(1);
            let rhs = self.parse_term()?;
            lhs = if op == b'+' { lhs + rhs } else { lhs - rhs };
        }
        Some(lhs)
    }

    fn parse_term(&mut self) -> Option<f64> {
        let mut lhs = self.parse_unary()?;
        loop {
            self.skip_ws();
            let op = match self.bytes.get(self.pos).copied() {
                Some(b @ (b'*' | b'/')) => b,
                _ => break,
            };
            self.pos = self.pos.saturating_add(1);
            let rhs = self.parse_unary()?;
            if op == b'*' {
                lhs *= rhs;
            } else if rhs != 0.0 {
                lhs /= rhs;
            } else {
                return None;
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
            let v = self.parse_expr()?;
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
                && rest.get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix))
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
        let num_end = self.pos;
        let num_val = self.src.get(start..num_end)?.parse::<f64>().ok().filter(|v| v.is_finite())?;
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
    let val = cur.parse_expr()?;
    cur.skip_ws();
    if cur.pos != cur.bytes.len() || !val.is_finite() {
        return None;
    }
    Some(val)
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
