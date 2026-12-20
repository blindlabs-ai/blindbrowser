//! CSS @media query list, range, and feature evaluator.

use crate::css_selectors::MediaEnv;

use super::length::eval_length_f64;
use super::stylesheet::split_top_level;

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
        "width" | "inline-size" | "device-width" => {
            Some((env.viewport_w, f64::from(env.viewport_w)))
        }
        "height" | "block-size" | "device-height" => {
            Some((env.viewport_h, f64::from(env.viewport_h)))
        }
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
        let Some((base_px, fval)) = feature_px(&mid, env) else {
            return false;
        };
        let Some(lv) = eval_length_f64(a, Some(base_px), env.root_font_px, env, 0) else {
            return false;
        };
        let Some(rv) = eval_length_f64(b, Some(base_px), env.root_font_px, env, 0) else {
            return false;
        };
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
        "max-width" | "max-inline-size" => {
            eval_length_f64(&val, Some(env.viewport_w), env.root_font_px, env, 0)
                .is_some_and(|px| f64::from(env.viewport_w) <= px)
        }
        "min-width" | "min-inline-size" => {
            eval_length_f64(&val, Some(env.viewport_w), env.root_font_px, env, 0)
                .is_some_and(|px| f64::from(env.viewport_w) >= px)
        }
        "max-height" | "max-block-size" => {
            eval_length_f64(&val, Some(env.viewport_h), env.root_font_px, env, 0)
                .is_some_and(|px| f64::from(env.viewport_h) <= px)
        }
        "min-height" | "min-block-size" => {
            eval_length_f64(&val, Some(env.viewport_h), env.root_font_px, env, 0)
                .is_some_and(|px| f64::from(env.viewport_h) >= px)
        }
        "width" | "inline-size" => {
            eval_length_f64(&val, Some(env.viewport_w), env.root_font_px, env, 0)
                .is_some_and(|px| (f64::from(env.viewport_w) - px).abs() < 0.5)
        }
        "height" | "block-size" => {
            eval_length_f64(&val, Some(env.viewport_h), env.root_font_px, env, 0)
                .is_some_and(|px| (f64::from(env.viewport_h) - px).abs() < 0.5)
        }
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
        if let Some(rest) = tok
            .strip_prefix("not(")
            .or_else(|| tok.strip_prefix("NOT("))
            .and_then(|s| s.strip_suffix(')'))
        {
            return !single_media_query_matches_depth(rest, env, depth.saturating_add(1));
        }
        return matches!(tok.to_ascii_lowercase().as_str(), "all" | "screen");
    }
    let Some(inner) = tok
        .strip_prefix('(')
        .and_then(|s| s.strip_suffix(')'))
        .map(str::trim)
    else {
        return false;
    };
    if inner.is_empty() {
        return false;
    }
    let low = inner.to_ascii_lowercase();
    if low.starts_with("not ") || low.starts_with("not(") || has_nested_media_parens(inner) {
        return single_media_query_matches_depth(inner, env, depth.saturating_add(1));
    }
    eval_media_feature(inner, env)
}

fn split_media_tokens(s: &str) -> Vec<&str> {
    let bytes = s.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut out = Vec::new();
    while i < len {
        while i < len && bytes[i].is_ascii_whitespace() {
            i = i.saturating_add(1);
        }
        if i >= len {
            break;
        }
        let start = i;
        if bytes[i] == b'(' {
            let (mut p_depth, mut quote, mut esc) = (0usize, 0u8, false);
            while i < len {
                let b = bytes[i];
                i = i.saturating_add(1);
                if esc {
                    esc = false;
                    continue;
                }
                if b == b'\\' {
                    esc = true;
                    continue;
                }
                if quote != 0 {
                    if b == quote {
                        quote = 0;
                    }
                    continue;
                }
                match b {
                    b'"' | b'\'' => quote = b,
                    b'(' => p_depth = p_depth.saturating_add(1),
                    b')' => {
                        p_depth = p_depth.saturating_sub(1);
                        if p_depth == 0 {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            if let Some(tok) = s.get(start..i).map(str::trim).filter(|t| !t.is_empty()) {
                out.push(tok);
            }
        } else {
            let (mut quote, mut esc) = (0u8, false);
            while i < len {
                let b = bytes[i];
                if esc {
                    esc = false;
                    i = i.saturating_add(1);
                    continue;
                }
                if b == b'\\' {
                    esc = true;
                    i = i.saturating_add(1);
                    continue;
                }
                if quote != 0 {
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
                if b.is_ascii_whitespace() || b == b'(' {
                    break;
                }
                i = i.saturating_add(1);
            }
            if let Some(tok) = s.get(start..i).map(str::trim).filter(|t| !t.is_empty()) {
                out.push(tok);
            }
        }
    }
    out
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
    if q.len() >= 4
        && q.as_bytes()[..3].eq_ignore_ascii_case(b"not")
        && (q.as_bytes()[3].is_ascii_whitespace() || q.as_bytes()[3] == b'(')
    {
        negate = true;
        q = q[3..].trim_start();
    } else if q.len() >= 5
        && q.as_bytes()[..4].eq_ignore_ascii_case(b"only")
        && (q.as_bytes()[4].is_ascii_whitespace() || q.as_bytes()[4] == b'(')
    {
        q = q[4..].trim_start();
    }
    let toks = split_media_tokens(q);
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
    if negate {
        !matched
    } else {
        matched
    }
}

pub(crate) fn media_matches(cond: &str, env: &MediaEnv) -> bool {
    let parts = split_top_level(cond, b',');
    if parts.is_empty() {
        return true;
    }
    parts
        .into_iter()
        .any(|q| single_media_query_matches_depth(q, env, 0))
}

fn strip_container_name(s: &str) -> &str {
    let trimmed = s.trim();
    if trimmed.starts_with('(') {
        return trimmed;
    }
    let Some((first, rest)) = trimmed.split_once(char::is_whitespace) else {
        return trimmed;
    };
    if first.contains('(')
        || first.eq_ignore_ascii_case("not")
        || first.eq_ignore_ascii_case("and")
        || first.eq_ignore_ascii_case("or")
    {
        return trimmed;
    }
    rest.trim_start()
}

pub(crate) fn container_matches(cond: &str, env: &MediaEnv) -> bool {
    let query = strip_container_name(cond);
    if query.is_empty() {
        return false;
    }
    media_matches(query, env)
}
