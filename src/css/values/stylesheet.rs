//! CSS3 stylesheet block parser, nesting expansion, declaration splitting, and var() resolution.

use std::collections::BTreeMap;

use crate::css_apply_v2::css_supports_condition;
use crate::css_props::strip_css_comments;
use crate::css_selectors::{selector_specificity, MediaEnv};

use super::media::{container_matches, media_matches};
use super::types::{CssDeclV2, CssRuleV2};

pub fn parse_stylesheet_v2(css: &str, env: &MediaEnv) -> Vec<CssRuleV2> {
    let mut rules = Vec::new();
    let mut layers = LayerTree::new();
    let mut prop_inits = Vec::new();
    let mut kf_count = 0usize;
    if css.contains("/*") {
        let stripped = strip_css_comments(css);
        parse_blocks(&stripped, env, &mut rules, 0, None, &mut layers, 0, &mut prop_inits, &mut kf_count);
    } else {
        parse_blocks(css, env, &mut rules, 0, None, &mut layers, 0, &mut prop_inits, &mut kf_count);
    }
    let ranks = layers.flatten_ranks();
    for r in &mut rules {
        r.layer = ranks.get(r.layer as usize).copied().unwrap_or(u32::MAX);
    }
    let mut inherit_decls = Vec::new();
    let mut non_inherit_decls = Vec::new();
    for (prop, val, inherits) in prop_inits {
        let decl = CssDeclV2 { prop, val, important: false };
        if inherits {
            inherit_decls.push(decl);
        } else {
            non_inherit_decls.push(decl);
        }
    }
    let mut final_rules = Vec::with_capacity(rules.len() + 2);
    if !inherit_decls.is_empty() {
        final_rules.push(CssRuleV2 {
            selector: ":root".to_string(),
            specificity: (0, 0, 0),
            layer: 0,
            decls: inherit_decls,
        });
    }
    if !non_inherit_decls.is_empty() {
        final_rules.push(CssRuleV2 {
            selector: "*".to_string(),
            specificity: (0, 0, 0),
            layer: 0,
            decls: non_inherit_decls,
        });
    }
    final_rules.extend(rules);
    final_rules
}

struct LayerNode {
    children: Vec<(Option<String>, usize)>,
}

struct LayerTree {
    nodes: Vec<LayerNode>,
}

impl LayerTree {
    fn new() -> Self {
        Self { nodes: vec![LayerNode { children: Vec::new() }] }
    }

    fn add_anon(&mut self, parent: usize) -> usize {
        let id = self.nodes.len();
        self.nodes.push(LayerNode { children: Vec::new() });
        if let Some(p) = self.nodes.get_mut(parent) {
            p.children.push((None, id));
        }
        id
    }

    fn register_dotted(&mut self, base: usize, name: &str) -> usize {
        let mut cur = base;
        for seg in name.split('.') {
            let s = seg.trim();
            if s.is_empty() {
                continue;
            }
            let existing = self
                .nodes
                .get(cur)
                .and_then(|n| n.children.iter().find(|(k, _)| k.as_deref() == Some(s)))
                .map(|&(_, id)| id);
            cur = match existing {
                Some(id) => id,
                None => {
                    let id = self.nodes.len();
                    self.nodes.push(LayerNode { children: Vec::new() });
                    if let Some(p) = self.nodes.get_mut(cur) {
                        p.children.push((Some(s.to_string()), id));
                    }
                    id
                }
            };
        }
        cur
    }

    fn flatten_ranks(&self) -> Vec<u32> {
        let mut ranks = vec![u32::MAX; self.nodes.len()];
        let mut next_rank = 1u32;
        fn visit(tree: &LayerTree, id: usize, ranks: &mut [u32], next: &mut u32) {
            let children: Vec<usize> = tree
                .nodes
                .get(id)
                .map(|n| n.children.iter().map(|&(_, c)| c).collect())
                .unwrap_or_default();
            for c in children {
                visit(tree, c, ranks, next);
            }
            if id != 0 {
                if let Some(slot) = ranks.get_mut(id) {
                    *slot = *next;
                    *next = next.saturating_add(1);
                }
            }
        }
        visit(self, 0, &mut ranks, &mut next_rank);
        ranks
    }
}

fn process_top_level_statements(stmts: &str, layers: &mut LayerTree, cur_layer: usize) {
    for raw_st in split_top_level(stmts, b';') {
        let st = raw_st.trim();
        let Some(rest) = strip_at_kw(st, "@layer") else { continue };
        let trimmed = rest.trim();
        if trimmed.is_empty() {
            continue;
        }
        for name in split_top_level(trimmed, b',') {
            let n = name.trim();
            if !n.is_empty() {
                let _ = layers.register_dotted(cur_layer, n);
            }
        }
    }
}

fn strip_at_kw<'a>(s: &'a str, kw: &str) -> Option<&'a str> {
    if s.len() < kw.len() || !s.get(..kw.len())?.eq_ignore_ascii_case(kw) {
        return None;
    }
    let rest = s.get(kw.len()..)?;
    if rest.is_empty() || rest.starts_with(|c: char| c.is_ascii_whitespace() || c == '(') {
        Some(rest)
    } else {
        None
    }
}

fn scan_brace(bytes: &[u8], start: usize, match_close: bool) -> Option<usize> {
    let (mut d, mut k, mut quote, mut esc) = (usize::from(match_close), start, 0u8, false);
    while k < bytes.len() {
        let b = bytes[k];
        if esc {
            esc = false;
        } else if b == b'\\' {
            esc = true;
        } else if quote != 0 {
            if b == quote {
                quote = 0;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = b,
                b'{' if !match_close => return Some(k),
                b'{' => d = d.saturating_add(1),
                b'}' if match_close => {
                    d = d.saturating_sub(1);
                    if d == 0 {
                        return Some(k);
                    }
                }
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
            if out.len() >= 64 {
                return out;
            }
            if c.contains('&') {
                out.push(c.replace('&', p));
            } else {
                out.push(format!("{p} {c}"));
            }
        }
    }
    out
}

fn split_leading_decls(raw_hdr: &str) -> (&str, Option<&str>) {
    if !raw_hdr.contains(';') {
        return (raw_hdr, None);
    }
    let parts = split_top_level(raw_hdr, b';');
    let Some(&tail) = parts.last() else {
        return ("", Some(raw_hdr));
    };
    let base_ptr = raw_hdr.as_ptr() as usize;
    let tail_start = (tail.as_ptr() as usize).saturating_sub(base_ptr);
    let tail_end = tail_start.saturating_add(tail.len());
    if parts.len() == 1 && tail_start == 0 && tail_end == raw_hdr.len() {
        return (raw_hdr, None);
    }
    if tail_end < raw_hdr.len()
        && raw_hdr
            .get(tail_end..)
            .unwrap_or("")
            .trim_start()
            .starts_with(';')
    {
        return ("", Some(raw_hdr));
    }
    let lead = raw_hdr.get(..tail_start).unwrap_or("").trim_end();
    let lead = lead.strip_suffix(';').unwrap_or(lead);
    (tail, Some(lead))
}

fn parse_blocks(
    src: &str,
    env: &MediaEnv,
    out: &mut Vec<CssRuleV2>,
    depth: usize,
    parent_sels: Option<&[&str]>,
    layers: &mut LayerTree,
    cur_layer: usize,
    prop_inits: &mut Vec<(String, String, bool)>,
    kf_count: &mut usize,
) {
    if depth > 8 {
        return;
    }
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut direct_css = String::new();
    while i < bytes.len() {
        let Some(open) = scan_brace(bytes, i, false) else {
            let tail = src.get(i..).unwrap_or("");
            if parent_sels.is_some() {
                direct_css.push_str(tail);
            } else {
                process_top_level_statements(tail, layers, cur_layer);
            }
            break;
        };
        let raw_hdr = src.get(i..open).unwrap_or("").trim();
        let (header, leading_decls) = split_leading_decls(raw_hdr);
        if let Some(lead) = leading_decls {
            if parent_sels.is_some() {
                direct_css.push_str(lead);
                direct_css.push(';');
            } else {
                process_top_level_statements(lead, layers, cur_layer);
            }
        }
        flush_direct_decls(&mut direct_css, parent_sels, cur_layer, out);
        let body_start = open.saturating_add(1);
        let Some(body_end) = scan_brace(bytes, body_start, true) else {
            break;
        };
        let body = src.get(body_start..body_end).unwrap_or("");
        i = body_end.saturating_add(1);
        if let Some(cond) = strip_at_kw(header, "@media") {
            if media_matches(cond.trim(), env) {
                parse_blocks(
                    body, env, out, depth.saturating_add(1), parent_sels, layers, cur_layer,
                    prop_inits, kf_count,
                );
            }
            continue;
        }
        if let Some(cond) = strip_at_kw(header, "@supports") {
            if css_supports_condition(cond.trim()) {
                parse_blocks(
                    body, env, out, depth.saturating_add(1), parent_sels, layers, cur_layer,
                    prop_inits, kf_count,
                );
            }
            continue;
        }
        if let Some(cond) = strip_at_kw(header, "@container") {
            if container_matches(cond.trim(), env) {
                parse_blocks(
                    body, env, out, depth.saturating_add(1), parent_sels, layers, cur_layer,
                    prop_inits, kf_count,
                );
            }
            continue;
        }
        if let Some(layer_name) = strip_at_kw(header, "@layer") {
            let lname = layer_name.trim();
            let next_layer = if lname.is_empty() {
                layers.add_anon(cur_layer)
            } else {
                layers.register_dotted(cur_layer, lname)
            };
            parse_blocks(
                body, env, out, depth.saturating_add(1), parent_sels, layers, next_layer,
                prop_inits, kf_count,
            );
            continue;
        }
        if strip_at_kw(header, "@scope").is_some() {
            parse_blocks(
                body, env, out, depth.saturating_add(1), parent_sels, layers, cur_layer,
                prop_inits, kf_count,
            );
            continue;
        }
        if let Some(kf_name) = strip_at_kw(header, "@keyframes")
            .or_else(|| strip_at_kw(header, "@-webkit-keyframes"))
        {
            emit_keyframes_block(kf_name.trim(), body, cur_layer, out, kf_count);
            continue;
        }
        if let Some(prop_name) = strip_at_kw(header, "@property") {
            let name = prop_name.trim();
            if name.starts_with("--") {
                let mut inherits = false;
                let mut init_val: Option<String> = None;
                for d in parse_decls_v2(body) {
                    if d.prop == "inherits" {
                        inherits = d.val.eq_ignore_ascii_case("true");
                    } else if d.prop == "initial-value"
                        && !matches!(
                            d.val.to_ascii_lowercase().as_str(),
                            "" | "initial" | "inherit" | "unset"
                        )
                    {
                        init_val = Some(d.val);
                    }
                }
                if let Some(val) = init_val {
                    prop_inits.push((name.to_string(), val, inherits));
                }
            }
            continue;
        }
        if header.starts_with('@') || header.is_empty() {
            continue;
        }
        if let Some(parents) = parent_sels {
            let nested = expand_nested_selectors(parents, header);
            let nested_refs: Vec<&str> = nested.iter().map(String::as_str).collect();
            emit_rule_body(
                body, &nested_refs, env, out, depth, layers, cur_layer, prop_inits, kf_count,
            );
        } else {
            let sels = split_top_level(header, b',');
            if !sels.is_empty() {
                emit_rule_body(
                    body, &sels, env, out, depth, layers, cur_layer, prop_inits, kf_count,
                );
            }
        }
    }
    flush_direct_decls(&mut direct_css, parent_sels, cur_layer, out);
}

const MAX_KEYFRAME_RULES: usize = 256;

fn kf_selector_is_end(raw: &str) -> (bool, bool) {
    let s = raw.trim().to_ascii_lowercase();
    if s == "from" {
        return (true, false);
    }
    if s == "to" {
        return (false, true);
    }
    if let Some(p) = s.strip_suffix('%').and_then(|n| n.trim().parse::<f32>().ok()) {
        if p == 0.0 {
            return (true, false);
        }
        if p == 100.0 {
            return (false, true);
        }
    }
    (false, false)
}

fn unquote_kf_header(raw: &str) -> &str {
    raw.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| raw.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(raw)
        .trim()
}

fn emit_keyframes_block(
    raw_name: &str,
    body: &str,
    cur_layer: usize,
    out: &mut Vec<CssRuleV2>,
    kf_count: &mut usize,
) {
    if *kf_count >= MAX_KEYFRAME_RULES {
        return;
    }
    let name = unquote_kf_header(raw_name).to_ascii_lowercase();
    if name.is_empty() {
        return;
    }
    let bytes = body.as_bytes();
    let (mut i, mut from_decls, mut to_decls) = (0usize, Vec::new(), Vec::new());
    while i < bytes.len() {
        let Some(open) = scan_brace(bytes, i, false) else {
            break;
        };
        let sel_hdr = body.get(i..open).unwrap_or("");
        let start = open.saturating_add(1);
        let Some(end) = scan_brace(bytes, start, true) else {
            break;
        };
        let decl_src = body.get(start..end).unwrap_or("");
        i = end.saturating_add(1);
        let (mut is_from, mut is_to) = (false, false);
        for sel in split_top_level(sel_hdr, b',') {
            let (f, t) = kf_selector_is_end(sel);
            is_from |= f;
            is_to |= t;
        }
        if !is_from && !is_to {
            continue;
        }
        let decls: Vec<CssDeclV2> = parse_decls_v2(decl_src)
            .into_iter()
            .filter(|d| !d.important)
            .collect();
        if is_from {
            from_decls.extend(decls.iter().cloned());
        }
        if is_to {
            to_decls.extend(decls);
        }
    }
    let layer = cur_layer as u32;
    out.push(CssRuleV2 {
        selector: format!("@kf/f/{name}!"),
        specificity: (0, 0, 0),
        layer,
        decls: from_decls,
    });
    out.push(CssRuleV2 {
        selector: format!("@kf/t/{name}!"),
        specificity: (0, 0, 0),
        layer,
        decls: to_decls,
    });
    *kf_count = kf_count.saturating_add(1);
}

fn push_rules_for_sels(
    sels: &[&str],
    cur_layer: usize,
    decls: Vec<CssDeclV2>,
    out: &mut Vec<CssRuleV2>,
) {
    if decls.is_empty() {
        return;
    }
    for &sel in sels {
        out.push(CssRuleV2 {
            selector: sel.to_string(),
            specificity: selector_specificity(sel),
            layer: cur_layer as u32,
            decls: decls.clone(),
        });
    }
}

fn flush_direct_decls(
    direct_css: &mut String,
    parent_sels: Option<&[&str]>,
    cur_layer: usize,
    out: &mut Vec<CssRuleV2>,
) {
    if let Some(parents) = parent_sels {
        if !direct_css.trim().is_empty() {
            push_rules_for_sels(parents, cur_layer, parse_decls_v2(direct_css), out);
        }
    }
    direct_css.clear();
}

fn emit_rule_body(
    body: &str,
    sels: &[&str],
    env: &MediaEnv,
    out: &mut Vec<CssRuleV2>,
    depth: usize,
    layers: &mut LayerTree,
    cur_layer: usize,
    prop_inits: &mut Vec<(String, String, bool)>,
    kf_count: &mut usize,
) {
    if body.contains('{') && depth < 8 {
        parse_blocks(
            body, env, out, depth.saturating_add(1), Some(sels), layers, cur_layer, prop_inits,
            kf_count,
        );
        return;
    }
    push_rules_for_sels(sels, cur_layer, parse_decls_v2(body), out);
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
            let final_val = if prop.starts_with("--") && val.is_empty() {
                " ".to_string()
            } else {
                val
            };
            (!prop.is_empty() && !final_val.is_empty()).then_some(CssDeclV2 {
                prop,
                val: final_val,
                important,
            })
        })
        .collect()
}

pub fn resolve_var_expr(raw: &str, vars: &BTreeMap<String, String>, depth: usize) -> String {
    resolve_var_expr_opt(raw, vars, depth).unwrap_or_default()
}

pub(crate) fn resolve_var_expr_opt(
    raw: &str,
    vars: &BTreeMap<String, String>,
    depth: usize,
) -> Option<String> {
    if !raw.contains("var(") {
        return Some(raw.to_string());
    }
    if depth > 16 {
        return None;
    }
    let mut cur = raw.to_string();
    let mut cursor = 0usize;
    for _ in 0..64 {
        let Some(rel) = cur.get(cursor..).and_then(|s| s.find("var(")) else {
            break;
        };
        let pos = cursor.saturating_add(rel);
        let after = cur.get(pos.saturating_add(4)..).unwrap_or("");
        let (mut d, mut end, mut quote, mut esc) = (1usize, None, 0u8, false);
        for (idx, &b) in after.as_bytes().iter().enumerate() {
            if esc {
                esc = false;
            } else if b == b'\\' {
                esc = true;
            } else if quote != 0 {
                if b == quote {
                    quote = 0;
                }
            } else if b == b'"' || b == b'\'' {
                quote = b;
            } else if b == b'(' {
                d = d.saturating_add(1);
            } else if b == b')' {
                d = d.saturating_sub(1);
                if d == 0 {
                    end = Some(idx);
                    break;
                }
            }
        }
        let Some(end_i) = end else { break };
        let inner = after.get(..end_i).unwrap_or("");
        let (name, fb) = inner
            .split_once(',')
            .map_or((inner.trim(), None), |(n, f)| (n.trim(), Some(f.trim())));
        let resolved_var = vars
            .get(name)
            .filter(|v| !v.is_empty())
            .and_then(|val| resolve_var_expr_opt(val, vars, depth.saturating_add(1)));
        let repl = match resolved_var {
            Some(r) => r,
            None => resolve_var_expr_opt(fb?, vars, depth.saturating_add(1))?,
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
    Some(cur)
}

pub(crate) fn split_top_level(s: &str, sep: u8) -> Vec<&str> {
    let (mut p_depth, mut b_depth, mut quote, mut esc) = (0usize, 0usize, 0u8, false);
    let (mut start, mut out) = (0usize, Vec::new());
    for (i, &b) in s.as_bytes().iter().enumerate() {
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
            b')' => p_depth = p_depth.saturating_sub(1),
            b'[' => b_depth = b_depth.saturating_add(1),
            b']' => b_depth = b_depth.saturating_sub(1),
            _ if p_depth == 0
                && b_depth == 0
                && ((sep == b' ' && b.is_ascii_whitespace()) || (sep != b' ' && b == sep)) =>
            {
                let tok = s.get(start..i).unwrap_or("").trim();
                if !tok.is_empty() {
                    out.push(tok);
                }
                start = i.saturating_add(1);
            }
            _ => {}
        }
    }
    let tail = s.get(start..).unwrap_or("").trim();
    if !tail.is_empty() {
        out.push(tail);
    }
    out
}
