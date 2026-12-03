//! CSS3 selector specificity, combinators (descendant/child/adjacent), attributes, and pseudos.

use std::borrow::Cow;
use std::collections::VecDeque;

use crate::css_values::split_top_level;
use crate::html_dom::{shadow_root_ancestor, Document, DomNodeRole, NodeId, NodeKind};

pub type Specificity = (u16, u16, u16);

fn unescape_css_ident(raw: &str) -> Cow<'_, str> {
    if !raw.contains('\\') {
        return Cow::Borrowed(raw);
    }
    let mut out = String::with_capacity(raw.len());
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            let mut j = i + 1;
            let mut val: u32 = 0;
            let mut hex_cnt = 0usize;
            while j < bytes.len() && hex_cnt < 6 && bytes[j].is_ascii_hexdigit() {
                let d = match bytes[j] {
                    b'0'..=b'9' => (bytes[j] - b'0') as u32,
                    b'a'..=b'f' => (bytes[j] - b'a' + 10) as u32,
                    b'A'..=b'F' => (bytes[j] - b'A' + 10) as u32,
                    _ => 0,
                };
                val = (val << 4) | d;
                hex_cnt += 1;
                j += 1;
            }
            if hex_cnt > 0 {
                if j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if let Some(ch) = char::from_u32(val).filter(|&c| c != '\0') {
                    out.push(ch);
                }
                i = j;
                continue;
            }
            if let Some(ch) = raw.get(i + 1..).and_then(|s| s.chars().next()) {
                out.push(ch);
                i += 1 + ch.len_utf8();
                continue;
            }
        }
        if let Some(ch) = raw.get(i..).and_then(|s| s.chars().next()) {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    Cow::Owned(out)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaEnv {
    pub viewport_w: u32,
    pub viewport_h: u32,
    pub dark_mode: bool,
    pub root_font_px: u32,
    pub hovered: Option<NodeId>,
    pub focused: Option<NodeId>,
    pub scroll_y: u32,
}

impl MediaEnv {
    pub fn new(viewport_w: u32, viewport_h: u32) -> Self {
        Self {
            viewport_w,
            viewport_h,
            dark_mode: false,
            root_font_px: 16,
            hovered: None,
            focused: None,
            scroll_y: 0,
        }
    }
}

pub fn selector_specificity(sel: &str) -> Specificity {
    selector_specificity_depth(sel, 0)
}

fn selector_specificity_depth(sel: &str, depth: usize) -> Specificity {
    if depth > 8 {
        return (0, 0, 0);
    }
    let compiled = CompiledSelector::parse(sel);
    let (mut ids, mut cls, mut tags) = (0u16, 0u16, 0u16);
    for (_, raw) in &compiled.parts {
        let (bytes, mut i) = (raw.as_bytes(), 0usize);
        while i < bytes.len() {
            match bytes.get(i).copied() {
                Some(b'#') => {
                    ids = ids.saturating_add(1);
                    i = skip_ident(bytes, i.saturating_add(1));
                }
                Some(b'.') => {
                    cls = cls.saturating_add(1);
                    i = skip_ident(bytes, i.saturating_add(1));
                }
                Some(b':') => {
                    let start = if bytes.get(i.saturating_add(1)) == Some(&b':') {
                        i.saturating_add(2)
                    } else {
                        i.saturating_add(1)
                    };
                    let e = skip_ident(bytes, start);
                    let token = raw.get(start..e).unwrap_or("");
                    if let Some((name, inner)) = split_pseudo_fn(token) {
                        if name.eq_ignore_ascii_case("where") {
                            i = e;
                            continue;
                        }
                        if matches!(name.to_ascii_lowercase().as_str(), "is" | "not" | "has") {
                            let best = split_top_level(inner, b',')
                                .into_iter()
                                .map(|sub| selector_specificity_depth(sub, depth.saturating_add(1)))
                                .max()
                                .unwrap_or((0, 0, 0));
                            ids = ids.saturating_add(best.0);
                            cls = cls.saturating_add(best.1);
                            tags = tags.saturating_add(best.2);
                            i = e;
                            continue;
                        }
                    }
                    cls = cls.saturating_add(1);
                    i = e;
                }
                Some(b'[') => {
                    cls = cls.saturating_add(1);
                    i = skip_bracket(bytes, i.saturating_add(1));
                }
                Some(b'*') => i = i.saturating_add(1),
                _ => {
                    tags = tags.saturating_add(1);
                    i = skip_ident(bytes, i);
                }
            }
        }
    }
    (ids, cls, tags)
}

fn split_pseudo_fn(token: &str) -> Option<(&str, &str)> {
    let open = token.find('(')?;
    let inner = token.get(open.saturating_add(1)..token.len().checked_sub(1)?)?;
    if !token.ends_with(')') {
        return None;
    }
    Some((token.get(..open)?, inner))
}

fn skip_bracket(bytes: &[u8], mut i: usize) -> usize {
    let (mut quote, mut esc) = (0u8, false);
    while let Some(&b) = bytes.get(i) {
        if esc {
            esc = false;
        } else if quote != 0 {
            if b == b'\\' { esc = true; }
            else if b == quote { quote = 0; }
        } else if b == b'\\' {
            esc = true;
        } else if b == b'"' || b == b'\'' {
            quote = b;
        } else if b == b']' {
            return i.saturating_add(1);
        }
        i = i.saturating_add(1);
    }
    i
}

fn skip_ident(bytes: &[u8], mut i: usize) -> usize {
    let (mut paren, mut bracket, mut quote, mut esc) = (0usize, 0usize, 0u8, false);
    while let Some(&b) = bytes.get(i) {
        if esc {
            esc = false;
        } else if quote != 0 {
            if b == b'\\' { esc = true; }
            else if b == quote { quote = 0; }
        } else if b == b'\\' {
            esc = true;
        } else {
            if paren == 0 && bracket == 0 && matches!(b, b'#' | b'.' | b':' | b'[') {
                break;
            }
            match b {
                b'"' | b'\'' if paren > 0 || bracket > 0 => quote = b,
                b'(' => paren = paren.saturating_add(1),
                b')' => paren = paren.saturating_sub(1),
                b'[' => bracket = bracket.saturating_add(1),
                b']' => bracket = bracket.saturating_sub(1),
                _ => {}
            }
        }
        i = i.saturating_add(1);
    }
    i
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CompiledSelector {
    pub(crate) parts: Vec<(char, String)>,
}

pub(crate) enum BucketKey<'a> {
    Id(Cow<'a, str>),
    Class(Cow<'a, str>),
    Tag(String),
    Universal,
}

impl CompiledSelector {
    pub(crate) fn parse(sel: &str) -> Self {
        let bytes = sel.as_bytes();
        let (mut parts, mut comb) = (Vec::new(), ' ');
        let (mut paren, mut bracket, mut quote, mut esc) = (0usize, 0usize, 0u8, false);
        let (mut i, mut start) = (0usize, None::<usize>);
        while let Some(&b) = bytes.get(i) {
            if esc {
                esc = false;
                i = i.saturating_add(1);
                continue;
            }
            if b == b'\\' {
                if start.is_none() { start = Some(i); }
                esc = true;
                i = i.saturating_add(1);
                continue;
            }
            if quote != 0 {
                if b == quote { quote = 0; }
                i = i.saturating_add(1);
                continue;
            }
            if b == b'"' || b == b'\'' {
                if start.is_none() { start = Some(i); }
                quote = b;
                i = i.saturating_add(1);
                continue;
            }
            if b == b'(' {
                if start.is_none() { start = Some(i); }
                paren = paren.saturating_add(1);
                i = i.saturating_add(1);
                continue;
            }
            if b == b')' {
                paren = paren.saturating_sub(1);
                i = i.saturating_add(1);
                continue;
            }
            if b == b'[' {
                if start.is_none() { start = Some(i); }
                bracket = bracket.saturating_add(1);
                i = i.saturating_add(1);
                continue;
            }
            if b == b']' {
                bracket = bracket.saturating_sub(1);
                i = i.saturating_add(1);
                continue;
            }
            if paren == 0 && bracket == 0 && (b.is_ascii_whitespace() || matches!(b, b'>' | b'+' | b'~')) {
                if let Some(st) = start.take() {
                    if let Some(tok) = sel.get(st..i) {
                        parts.push((comb, tok.to_string()));
                        comb = ' ';
                    }
                }
                if !b.is_ascii_whitespace() {
                    comb = b as char;
                }
                i = i.saturating_add(1);
                continue;
            }
            if start.is_none() { start = Some(i); }
            i = i.saturating_add(1);
        }
        if let Some(st) = start {
            if let Some(tok) = sel.get(st..) {
                parts.push((comb, tok.to_string()));
            }
        }
        Self { parts }
    }

    pub(crate) fn rightmost_bucket(&self) -> BucketKey<'_> {
        let Some((_, raw)) = self.parts.last() else {
            return BucketKey::Universal;
        };
        let (bytes, mut i) = (raw.as_bytes(), 0usize);
        let (mut found_id, mut found_cls, mut found_tag) = (None, None, None);
        while i < bytes.len() {
            match bytes.get(i).copied() {
                Some(b'*') => i = i.saturating_add(1),
                Some(b'#') => {
                    let e = skip_ident(bytes, i.saturating_add(1));
                    let s = unescape_css_ident(raw.get(i.saturating_add(1)..e).unwrap_or(""));
                    if !s.is_empty() && found_id.is_none() {
                        found_id = Some(s);
                    }
                    i = e;
                }
                Some(b'.') => {
                    let e = skip_ident(bytes, i.saturating_add(1));
                    let s = unescape_css_ident(raw.get(i.saturating_add(1)..e).unwrap_or(""));
                    if !s.is_empty() && found_cls.is_none() {
                        found_cls = Some(s);
                    }
                    i = e;
                }
                Some(b'[') => {
                    i = skip_bracket(bytes, i.saturating_add(1));
                }
                Some(b':') => {
                    let is_double = bytes.get(i.saturating_add(1)) == Some(&b':');
                    let start = i.saturating_add(if is_double { 2 } else { 1 });
                    i = skip_ident(bytes, start);
                }
                _ => {
                    let e = skip_ident(bytes, i);
                    let s = unescape_css_ident(raw.get(i..e).unwrap_or(""));
                    if !s.is_empty() && found_tag.is_none() {
                        found_tag = Some(s.to_ascii_lowercase());
                    }
                    i = e;
                }
            }
        }
        if let Some(id) = found_id {
            BucketKey::Id(id)
        } else if let Some(cls) = found_cls {
            BucketKey::Class(cls)
        } else if let Some(tag) = found_tag {
            BucketKey::Tag(tag)
        } else {
            BucketKey::Universal
        }
    }
}

pub(crate) fn selector_matches_compiled(
    doc: &Document,
    id: NodeId,
    sel: &CompiledSelector,
    env: &MediaEnv,
    scope_root: Option<NodeId>,
) -> bool {
    selector_matches_compiled_depth(doc, id, sel, env, scope_root, 0)
}

fn selector_matches_compiled_depth(
    doc: &Document,
    id: NodeId,
    sel: &CompiledSelector,
    env: &MediaEnv,
    scope_root: Option<NodeId>,
    depth: usize,
) -> bool {
    depth <= 8
        && !sel.parts.is_empty()
        && match_chain(doc, id, &sel.parts, sel.parts.len().saturating_sub(1), env, scope_root, depth)
}

pub fn selector_matches_v2(doc: &Document, id: NodeId, sel: &str, env: &MediaEnv) -> bool {
    selector_matches_in_scope(doc, id, sel, env, None)
}

pub fn selector_matches_in_scope(
    doc: &Document,
    id: NodeId,
    sel: &str,
    env: &MediaEnv,
    scope_root: Option<NodeId>,
) -> bool {
    selector_matches_in_scope_depth(doc, id, sel, env, scope_root, 0)
}

fn selector_matches_in_scope_depth(
    doc: &Document,
    id: NodeId,
    sel: &str,
    env: &MediaEnv,
    scope_root: Option<NodeId>,
    depth: usize,
) -> bool {
    let compiled = CompiledSelector::parse(sel);
    selector_matches_compiled_depth(doc, id, &compiled, env, scope_root, depth)
}

fn is_host_compound(s: &str) -> bool {
    let t = s.trim_start();
    t == ":host"
        || t.starts_with(":host(")
        || t.starts_with(":host.")
        || t.starts_with(":host#")
        || t.starts_with(":host[")
        || t.starts_with(":host:")
}

fn shadow_host_for_scope(doc: &Document, scope_id: NodeId) -> Option<NodeId> {
    match doc.node(scope_id).map(|n| n.node_role) {
        Some(DomNodeRole::ShadowRoot { host, .. }) => Some(host),
        _ => {
            if doc.element(scope_id).is_some_and(|el| {
                matches!(el.tag.as_str(), "#shadow-root" | "shadow-root")
                    || doc.get_attr(scope_id, "shadowrootmode").is_some()
                    || doc.get_attr(scope_id, "shadowroot").is_some()
                    || doc.get_attr(scope_id, "data-shadow-root").is_some()
            }) {
                doc.node(scope_id).and_then(|n| n.parent)
            } else {
                None
            }
        }
    }
}

fn parent_for_chain(
    doc: &Document,
    id: NodeId,
    compound: &str,
    scope_root: Option<NodeId>,
) -> Option<NodeId> {
    if scope_root.is_some() && compound.contains("::slotted(") {
        if let Some(slot_id) = doc.node(id).and_then(|n| n.assigned_slot) {
            return doc.node(slot_id).and_then(|n| n.parent);
        }
    }
    doc.node(id).and_then(|n| n.parent)
}

fn match_chain(
    doc: &Document,
    id: NodeId,
    parts: &[(char, String)],
    idx: usize,
    env: &MediaEnv,
    scope_root: Option<NodeId>,
    depth: usize,
) -> bool {
    if depth > 8 { return false; }
    let Some((comb, compound)) = parts.get(idx) else { return false };
    if !match_compound_depth(doc, id, compound, env, scope_root, depth) {
        return false;
    }
    if idx == 0 {
        return true;
    }
    let prev = idx.saturating_sub(1);
    let prev_compound = parts.get(prev).map(|(_, s)| s.as_str()).unwrap_or("");
    match *comb {
        '>' => {
            if scope_root == Some(id) { return false; }
            let Some(p) = parent_for_chain(doc, id, compound, scope_root) else { return false };
            if scope_root == Some(p) && prev == 0 && is_host_compound(prev_compound) {
                return shadow_host_for_scope(doc, p)
                    .is_some_and(|host| match_compound_depth(doc, host, prev_compound, env, Some(host), depth));
            }
            match_chain(doc, p, parts, prev, env, scope_root, depth)
        }
        '+' => {
            let mut sib = None;
            if let Some(p) = doc.node(id).and_then(|n| n.parent).and_then(|pid| doc.node(pid)) {
                for &c in &p.children {
                    if c == id { break; }
                    if doc.element(c).is_some() { sib = Some(c); }
                }
            }
            sib.is_some_and(|s| match_chain(doc, s, parts, prev, env, scope_root, depth))
        }
        '~' => {
            if let Some(p) = doc.node(id).and_then(|n| n.parent).and_then(|pid| doc.node(pid)) {
                for &c in &p.children {
                    if c == id { break; }
                    if doc.element(c).is_some() && match_chain(doc, c, parts, prev, env, scope_root, depth) {
                        return true;
                    }
                }
            }
            false
        }
        _ => {
            if scope_root == Some(id) { return false; }
            let mut cur = parent_for_chain(doc, id, compound, scope_root);
            while let Some(p) = cur {
                if scope_root == Some(p) && prev == 0 && is_host_compound(prev_compound) {
                    if shadow_host_for_scope(doc, p)
                        .is_some_and(|host| match_compound_depth(doc, host, prev_compound, env, Some(host), depth))
                    {
                        return true;
                    }
                }
                if match_chain(doc, p, parts, prev, env, scope_root, depth) { return true; }
                if scope_root == Some(p) { break; }
                cur = doc.node(p).and_then(|n| n.parent);
            }
            false
        }
    }
}

fn match_attr_expr(doc: &Document, id: NodeId, inside: &str) -> bool {
    let Some((raw_k, raw_v)) = inside.split_once('=') else {
        return doc.get_attr(id, inside).is_some();
    };
    let mut rv = raw_v.trim();
    let mut ci = false;
    if rv.len() >= 2 && (rv.ends_with(" i") || rv.ends_with(" I")) {
        ci = true;
        rv = rv.get(..rv.len().saturating_sub(2)).unwrap_or("").trim();
    } else if rv.len() >= 2 && (rv.ends_with(" s") || rv.ends_with(" S")) {
        rv = rv.get(..rv.len().saturating_sub(2)).unwrap_or("").trim();
    }
    let val = rv.trim_matches('"').trim_matches('\'');
    let (op, key) = match raw_k.as_bytes().last().copied() {
        Some(c @ (b'~' | b'|' | b'^' | b'$' | b'*')) => {
            (c, raw_k.get(..raw_k.len().saturating_sub(1)).unwrap_or("").trim())
        }
        _ => (b'=', raw_k.trim()),
    };
    let Some(actual) = doc.get_attr(id, key) else { return false };
    if ci {
        let a_low = actual.to_ascii_lowercase();
        let v_low = val.to_ascii_lowercase();
        return match_attr_op(op, &a_low, &v_low);
    }
    match_attr_op(op, actual, val)
}

fn match_attr_op(op: u8, actual: &str, val: &str) -> bool {
    match op {
        b'~' => !val.is_empty() && actual.split_ascii_whitespace().any(|w| w == val),
        b'|' => actual == val || (actual.starts_with(val) && actual.as_bytes().get(val.len()) == Some(&b'-')),
        b'^' => !val.is_empty() && actual.starts_with(val),
        b'$' => !val.is_empty() && actual.ends_with(val),
        b'*' => !val.is_empty() && actual.contains(val),
        _ => actual == val,
    }
}

fn match_compound_depth(
    doc: &Document,
    id: NodeId,
    raw: &str,
    env: &MediaEnv,
    scope_root: Option<NodeId>,
    depth: usize,
) -> bool {
    let Some(el) = doc.element(id) else { return false };
    let (bytes, mut i) = (raw.as_bytes(), 0usize);
    while i < bytes.len() {
        match bytes.get(i).copied() {
            Some(b'*') => i = i.saturating_add(1),
            Some(b'#') => {
                let e = skip_ident(bytes, i.saturating_add(1));
                let w = unescape_css_ident(raw.get(i.saturating_add(1)..e).unwrap_or(""));
                if el.id != w.as_ref() { return false; }
                i = e;
            }
            Some(b'.') => {
                let e = skip_ident(bytes, i.saturating_add(1));
                let w = unescape_css_ident(raw.get(i.saturating_add(1)..e).unwrap_or(""));
                if !el.classes.iter().any(|c| c == w.as_ref()) { return false; }
                i = e;
            }
            Some(b'[') => {
                let e = skip_bracket(bytes, i.saturating_add(1));
                let end_in = e.saturating_sub(usize::from(bytes.get(e.saturating_sub(1)) == Some(&b']')));
                let inside = raw.get(i.saturating_add(1)..end_in).unwrap_or("").trim();
                if !match_attr_expr(doc, id, inside) { return false; }
                i = e;
            }
            Some(b':') => {
                let is_double = bytes.get(i.saturating_add(1)) == Some(&b':');
                let start = i.saturating_add(if is_double { 2 } else { 1 });
                let e = skip_ident(bytes, start);
                let p = raw.get(start..e).unwrap_or("");
                if !match_pseudo(doc, id, p, env, scope_root, is_double, depth) { return false; }
                i = e;
            }
            _ => {
                let e = skip_ident(bytes, i);
                let t = unescape_css_ident(raw.get(i..e).unwrap_or(""));
                if !el.tag.eq_ignore_ascii_case(t.as_ref()) { return false; }
                i = e;
            }
        }
    }
    true
}

fn match_has_arg(
    doc: &Document,
    id: NodeId,
    arg: &str,
    env: &MediaEnv,
    scope_root: Option<NodeId>,
    depth: usize,
) -> bool {
    for raw_sub in split_top_level(arg, b',') {
        let sub = raw_sub.trim();
        if sub.is_empty() { continue; }
        if let Some(rest) = sub.strip_prefix('>') {
            let sel = rest.trim();
            if let Some(node) = doc.node(id) {
                if node.children.iter().any(|&c| {
                    doc.element(c).is_some()
                        && selector_matches_in_scope_depth(doc, c, sel, env, scope_root, depth.saturating_add(1))
                }) {
                    return true;
                }
            }
            continue;
        }
        if let Some(rest) = sub.strip_prefix('+').or_else(|| sub.strip_prefix('~')) {
            let only_next = sub.starts_with('+');
            let sel = rest.trim();
            if let Some(p) = doc.node(id).and_then(|n| n.parent).and_then(|pid| doc.node(pid)) {
                let mut after = false;
                for &c in &p.children {
                    if c == id { after = true; continue; }
                    if after && doc.element(c).is_some() {
                        if selector_matches_in_scope_depth(doc, c, sel, env, scope_root, depth.saturating_add(1)) {
                            return true;
                        }
                        if only_next { break; }
                    }
                }
            }
            continue;
        }
        let mut queue: VecDeque<NodeId> =
            doc.node(id).map(|n| n.children.iter().copied().collect()).unwrap_or_default();
        let mut visited: usize = 0;
        while let Some(cid) = queue.pop_front() {
            visited = visited.saturating_add(1);
            if visited > 8192 { break; }
            if doc.element(cid).is_some()
                && selector_matches_in_scope_depth(doc, cid, sub, env, scope_root, depth.saturating_add(1))
            {
                return true;
            }
            if let Some(cn) = doc.node(cid) {
                queue.extend(cn.children.iter().copied());
            }
        }
    }
    false
}

fn match_pseudo(
    doc: &Document,
    id: NodeId,
    pseudo_raw: &str,
    env: &MediaEnv,
    scope_root: Option<NodeId>,
    is_double: bool,
    depth: usize,
) -> bool {
    if is_double {
        if let Some((name, arg)) = split_pseudo_fn(pseudo_raw) {
            if name.eq_ignore_ascii_case("slotted") {
                let Some(slot_id) = doc.node(id).and_then(|n| n.assigned_slot) else {
                    return false;
                };
                if let Some(sr) = scope_root {
                    if shadow_root_ancestor(doc, slot_id) != Some(sr) {
                        return false;
                    }
                }
                return match_compound_depth(doc, id, arg.trim(), env, None, depth.saturating_add(1));
            }
        }
        return false;
    }
    if let Some((name, arg)) = split_pseudo_fn(pseudo_raw) {
        let low_name = name.to_ascii_lowercase();
        match low_name.as_str() {
            "host" => {
                if scope_root != Some(id) { return false; }
                return match_compound_depth(doc, id, arg.trim(), env, None, depth.saturating_add(1));
            }
            "is" | "where" => {
                if depth >= 8 { return false; }
                return split_top_level(arg, b',').into_iter().any(|sub| {
                    selector_matches_in_scope_depth(doc, id, sub, env, scope_root, depth.saturating_add(1))
                });
            }
            "not" => {
                if depth >= 8 { return false; }
                return !split_top_level(arg, b',').into_iter().any(|sub| {
                    selector_matches_in_scope_depth(doc, id, sub, env, scope_root, depth.saturating_add(1))
                });
            }
            "has" => {
                if depth >= 8 { return false; }
                return match_has_arg(doc, id, arg, env, scope_root, depth);
            }
            "nth-child" => {
                let p = doc.node(id).and_then(|n| n.parent).and_then(|pid| doc.node(pid));
                let Some(p) = p else { return false };
                let elems: Vec<NodeId> = p.children.iter().copied().filter(|&c| doc.element(c).is_some()).collect();
                let Some(pos) = elems.iter().position(|&c| c == id) else { return false };
                let idx = pos.saturating_add(1);
                return match_an_plus_b(&arg.trim().to_ascii_lowercase(), idx);
            }
            _ => return false,
        }
    }
    let elem_idx = || -> Option<(usize, usize)> {
        let p = doc.node(doc.node(id)?.parent?)?;
        let elems: Vec<NodeId> = p.children.iter().copied().filter(|&c| doc.element(c).is_some()).collect();
        elems.iter().position(|&c| c == id).map(|pos| (pos.saturating_add(1), elems.len()))
    };
    let type_idx = || -> Option<(usize, usize)> {
        let tag = &doc.element(id)?.tag;
        let p = doc.node(doc.node(id)?.parent?)?;
        let elems: Vec<NodeId> = p
            .children
            .iter()
            .copied()
            .filter(|&c| doc.element(c).is_some_and(|e| e.tag.eq_ignore_ascii_case(tag)))
            .collect();
        elems.iter().position(|&c| c == id).map(|pos| (pos.saturating_add(1), elems.len()))
    };
    let is_form = |tag: &str| {
        matches!(
            tag,
            "button" | "input" | "select" | "textarea" | "optgroup" | "option" | "fieldset"
        )
    };
    let low = pseudo_raw.to_ascii_lowercase();
    match low.as_str() {
        "host" => scope_root == Some(id),
        "root" => doc.node(id).and_then(|n| n.parent) == Some(doc.root),
        "hover" => env.hovered == Some(id),
        "focus" => env.focused == Some(id),
        "checked" => doc.element(id).is_some_and(|e| {
            e.attrs.iter().any(|a| a.name == "checked")
                || (e.tag == "option" && doc.get_attr(id, "selected").is_some())
        }),
        "disabled" => doc
            .element(id)
            .is_some_and(|e| is_form(&e.tag) && doc.get_attr(id, "disabled").is_some()),
        "enabled" => doc
            .element(id)
            .is_some_and(|e| is_form(&e.tag) && doc.get_attr(id, "disabled").is_none()),
        "empty" => doc.node(id).is_some_and(|n| {
            n.children.iter().all(|&c| match doc.node(c).map(|cn| &cn.kind) {
                Some(NodeKind::Comment(_)) => true,
                Some(NodeKind::Text(t)) => t.is_empty(),
                _ => false,
            })
        }),
        "popover-open" => doc.get_attr(id, "popover-open").is_some(),
        "link" | "any-link" => doc.element(id).is_some_and(|e| {
            matches!(e.tag.as_str(), "a" | "area") && doc.get_attr(id, "href").is_some()
        }),
        "visited" => false,
        "first-child" => elem_idx().is_some_and(|(i, _)| i == 1),
        "last-child" => elem_idx().is_some_and(|(i, t)| i == t),
        "only-child" => elem_idx().is_some_and(|(i, t)| i == 1 && t == 1),
        "first-of-type" => type_idx().is_some_and(|(i, _)| i == 1),
        "last-of-type" => type_idx().is_some_and(|(i, t)| i == t),
        _ => false,
    }
}

fn match_an_plus_b(expr: &str, idx: usize) -> bool {
    match expr {
        "odd" => idx % 2 == 1,
        "even" => idx % 2 == 0,
        _ => {
            let clean: String = expr.chars().filter(|c| !c.is_ascii_whitespace()).collect();
            let Some((a_s, b_s)) = clean.split_once('n') else {
                return clean.parse::<usize>().ok() == Some(idx);
            };
            let a: isize = match a_s {
                "" | "+" => 1,
                "-" => -1,
                _ => match a_s.parse::<isize>() {
                    Ok(v) => v,
                    Err(_) => return false,
                },
            };
            let b: isize = if b_s.is_empty() {
                0
            } else {
                match b_s.parse::<isize>() {
                    Ok(v) => v,
                    Err(_) => return false,
                }
            };
            let idx_i = idx as isize;
            if a == 0 {
                return idx_i == b;
            }
            let diff = idx_i - b;
            diff % a == 0 && diff / a >= 0
        }
    }
}
