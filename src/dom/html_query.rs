//! Unified CSS selector matching (` `, `>`, `+`, `~`, structural pseudos) and inline style helpers.

use std::borrow::Cow;

use crate::html_dom::dom_shadow::{MAX_DOM_DEPTH, MAX_DOM_NODES};
use crate::html_dom::{Document, ElementData, NodeId, NodeKind};
use crate::html_sanitize::sanitize_inline_style;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Combinator {
    Descendant,
    Child,
    Adjacent,
    Sibling,
}

impl Document {
    pub fn text_content(&self, id: NodeId) -> String {
        let mut out = String::new();
        self.collect_text(id, &mut out, 0);
        out
    }

    fn collect_text(&self, id: NodeId, out: &mut String, depth: usize) {
        if depth > MAX_DOM_DEPTH {
            return;
        }
        let Some(node) = self.node(id) else {
            return;
        };
        match &node.kind {
            NodeKind::Text(t) => out.push_str(t),
            NodeKind::Comment(_) => {}
            NodeKind::Document => {
                for &child in &node.children {
                    self.collect_text(child, out, depth.saturating_add(1));
                }
            }
            NodeKind::Element(el) => {
                if depth > 0 && matches!(el.tag.as_str(), "script" | "style") {
                    return;
                }
                if el.tag == "style" && node.children.is_empty() && !el.value.is_empty() {
                    out.push_str(&el.value);
                    return;
                }
                for &child in &node.children {
                    self.collect_text(child, out, depth.saturating_add(1));
                }
            }
        }
    }

    pub fn set_inline_style(&mut self, id: NodeId, key: &str, value: &str) -> bool {
        let Some(el) = self.element_mut(id) else {
            return false;
        };
        let Some(updated) = merge_inline_style(&el.inline_style, key, value) else {
            return false;
        };
        el.inline_style = updated;
        true
    }

    /// Evaluates CSS selector list `sel` scoped to `root` descendants (`is_xml` controls case).
    pub fn query_selector_all_scoped(
        &self,
        root: NodeId,
        sel: &str,
        first_only: bool,
        is_xml: bool,
    ) -> Vec<NodeId> {
        let Some(root_node) = self.node(root) else {
            return Vec::new();
        };
        let groups = split_selector_groups(sel);
        if groups.is_empty() {
            return Vec::new();
        }
        let scope = self.resolve_selector_scope(root);
        let mut out = Vec::new();
        let mut stack: Vec<NodeId> = root_node.children.iter().rev().copied().collect();
        let mut visited: usize = 0;
        while let Some(nid) = stack.pop() {
            if visited >= MAX_DOM_NODES {
                break;
            }
            visited = visited.saturating_add(1);
            if self.element(nid).is_some()
                && groups.iter().any(|chain| {
                    match_selector_chain(self, nid, chain, chain.len() - 1, scope, is_xml)
                })
            {
                out.push(nid);
                if first_only {
                    return out;
                }
            }
            if let Some(node) = self.node(nid) {
                stack.extend(node.children.iter().rev().copied());
            }
        }
        out
    }

    /// Returns true if element `id` matches CSS selector `sel` (auto-detecting XML mode).
    pub fn matches_selector(&self, id: NodeId, sel: &str) -> bool {
        self.matches_selector_mode(id, sel, self.is_xml_node(id))
    }

    /// Returns true if element `id` matches CSS selector `sel` under explicit `is_xml` mode.
    pub fn matches_selector_mode(&self, id: NodeId, sel: &str, is_xml: bool) -> bool {
        if self.element(id).is_none() {
            return false;
        }
        let groups = split_selector_groups(sel);
        groups.iter().any(|chain| {
            !chain.is_empty() && match_selector_chain(self, id, chain, chain.len() - 1, id, is_xml)
        })
    }

    /// Walks ancestors from `id` inclusive and returns the nearest element matching `sel`.
    pub fn closest_selector(&self, id: NodeId, sel: &str) -> Option<NodeId> {
        self.closest_selector_mode(id, sel, self.is_xml_node(id))
    }

    /// Walks ancestors from `id` inclusive under explicit `is_xml` mode.
    pub fn closest_selector_mode(&self, id: NodeId, sel: &str, is_xml: bool) -> Option<NodeId> {
        let groups = split_selector_groups(sel);
        if groups.is_empty() {
            return None;
        }
        let mut cur = Some(id);
        let mut hops: usize = 0;
        while let Some(nid) = cur {
            if hops >= 512 {
                break;
            }
            hops = hops.saturating_add(1);
            if self.element(nid).is_some()
                && groups.iter().any(|chain| {
                    match_selector_chain(self, nid, chain, chain.len() - 1, id, is_xml)
                })
            {
                return Some(nid);
            }
            cur = self.node(nid).and_then(|n| n.parent);
        }
        None
    }

    fn resolve_selector_scope(&self, root: NodeId) -> NodeId {
        if self.is_document_node(root) {
            if let Some(doc_el) = self
                .node(root)
                .and_then(|n| n.children.iter().copied().find(|&c| self.element(c).is_some()))
            {
                return doc_el;
            }
        }
        root
    }
}

pub(crate) fn query_doc_scoped(
    doc: &Document,
    root: NodeId,
    sel: &str,
    first_only: bool,
    is_xml: bool,
) -> Vec<NodeId> {
    doc.query_selector_all_scoped(root, sel, first_only, is_xml)
}

pub(crate) fn split_selector_groups(sel: &str) -> Vec<Vec<(Option<Combinator>, &str)>> {
    let mut groups = Vec::new();
    let bytes = sel.as_bytes();
    let mut start: usize = 0;
    let mut i: usize = 0;
    let mut bracket: usize = 0;
    let mut paren: usize = 0;
    let mut quote: Option<u8> = None;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            i = if b == b'\\' { i.saturating_add(2) } else { i.saturating_add(1) };
            if b == q {
                quote = None;
            }
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'[' {
            bracket = bracket.saturating_add(1);
        } else if b == b']' {
            bracket = bracket.saturating_sub(1);
        } else if b == b'(' && bracket == 0 {
            paren = paren.saturating_add(1);
        } else if b == b')' && bracket == 0 {
            paren = paren.saturating_sub(1);
        } else if b == b',' && bracket == 0 && paren == 0 {
            if let Some(chain) = parse_selector_chain(sel.get(start..i).unwrap_or("")) {
                groups.push(chain);
            }
            start = i.saturating_add(1);
        }
        i = i.saturating_add(1);
    }
    if let Some(tail) = parse_selector_chain(sel.get(start..).unwrap_or("")) {
        groups.push(tail);
    }
    groups
}

fn parse_selector_chain(group: &str) -> Option<Vec<(Option<Combinator>, &str)>> {
    let bytes = group.as_bytes();
    let mut parts: Vec<(Option<Combinator>, &str)> = Vec::new();
    let mut i: usize = 0;
    let mut pending_comb: Option<Combinator> = None;
    let mut quote: Option<u8> = None;
    let mut bracket: usize = 0;
    let mut paren: usize = 0;

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            if pending_comb.is_none() && !parts.is_empty() {
                pending_comb = Some(Combinator::Descendant);
            }
            i = i.saturating_add(1);
        }
        if i >= bytes.len() {
            break;
        }
        let comb = match bytes[i] {
            b'>' => Some(Combinator::Child),
            b'+' => Some(Combinator::Adjacent),
            b'~' => Some(Combinator::Sibling),
            _ => None,
        };
        if let Some(c) = comb {
            let bad_comb = matches!(pending_comb, Some(c2) if c2 != Combinator::Descendant);
            if parts.is_empty() || bad_comb {
                return None;
            }
            pending_comb = Some(c);
            i = i.saturating_add(1);
            continue;
        }
        let start = i;
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(q) = quote {
                i = if b == b'\\' { i.saturating_add(2) } else { i.saturating_add(1) };
                if b == q {
                    quote = None;
                }
                continue;
            }
            if b == b'"' || b == b'\'' {
                quote = Some(b);
            } else if b == b'[' {
                bracket = bracket.saturating_add(1);
            } else if b == b']' {
                bracket = bracket.saturating_sub(1);
            } else if b == b'(' && bracket == 0 {
                paren = paren.saturating_add(1);
            } else if b == b')' && bracket == 0 {
                paren = paren.saturating_sub(1);
            } else if bracket == 0
                && paren == 0
                && (b.is_ascii_whitespace() || matches!(b, b'>' | b'+' | b'~'))
            {
                break;
            }
            i = i.saturating_add(1);
        }
        let tok = group.get(start..i).unwrap_or("").trim();
        if !tok.is_empty() {
            let c = if parts.is_empty() {
                None
            } else {
                pending_comb.or(Some(Combinator::Descendant))
            };
            parts.push((c, tok));
            pending_comb = None;
        }
    }
    if parts.is_empty() || pending_comb.is_some() {
        return None;
    }
    Some(parts)
}

fn match_selector_chain(
    doc: &Document,
    id: NodeId,
    chain: &[(Option<Combinator>, &str)],
    idx: usize,
    scope: NodeId,
    is_xml: bool,
) -> bool {
    let Some(&(comb, simple)) = chain.get(idx) else {
        return false;
    };
    if !matches_simple_selector(doc, id, simple, scope, is_xml) {
        return false;
    }
    if idx == 0 {
        return true;
    }
    let Some(c) = comb else {
        return false;
    };
    match c {
        Combinator::Child => {
            let Some(pid) = doc.node(id).and_then(|n| n.parent) else {
                return false;
            };
            let prev_simple = chain[idx - 1].1.trim();
            if doc.element(pid).is_none() && !(pid == scope && prev_simple == ":scope") {
                return false;
            }
            match_selector_chain(doc, pid, chain, idx - 1, scope, is_xml)
        }
        Combinator::Descendant => {
            let mut cur = doc.node(id).and_then(|n| n.parent);
            let mut hops: usize = 0;
            while let Some(pid) = cur {
                if hops >= 512 {
                    break;
                }
                hops = hops.saturating_add(1);
                if doc.element(pid).is_some()
                    && match_selector_chain(doc, pid, chain, idx - 1, scope, is_xml)
                {
                    return true;
                }
                cur = doc.node(pid).and_then(|n| n.parent);
            }
            false
        }
        Combinator::Adjacent => {
            let Some(prev) = doc.previous_element_sibling(id) else {
                return false;
            };
            match_selector_chain(doc, prev, chain, idx - 1, scope, is_xml)
        }
        Combinator::Sibling => {
            let mut cur = doc.previous_element_sibling(id);
            let mut hops: usize = 0;
            while let Some(prev) = cur {
                if hops >= MAX_DOM_NODES {
                    break;
                }
                hops = hops.saturating_add(1);
                if match_selector_chain(doc, prev, chain, idx - 1, scope, is_xml) {
                    return true;
                }
                cur = doc.previous_element_sibling(prev);
            }
            false
        }
    }
}

fn matches_simple_selector(
    doc: &Document,
    id: NodeId,
    sel: &str,
    scope: NodeId,
    is_xml: bool,
) -> bool {
    let sel = sel.trim();
    if sel.is_empty() {
        return false;
    }
    if sel == ":scope" {
        return id == scope;
    }
    let Some(el) = doc.element(id) else {
        return false;
    };
    let bytes = sel.as_bytes();
    let mut i: usize = 0;
    if !matches!(bytes.first().copied(), Some(b'#' | b'.' | b'[' | b':')) {
        if bytes.first().copied() == Some(b'*') {
            i = 1;
        } else {
            let end = scan_ident_end(bytes, 0);
            let tag = sel.get(..end).unwrap_or("");
            if tag.is_empty() {
                return false;
            }
            let tag_ok = if is_xml {
                el.tag == tag
            } else {
                el.tag.eq_ignore_ascii_case(tag)
            };
            if !tag_ok {
                return false;
            }
            i = end;
        }
    }
    while i < bytes.len() {
        match bytes.get(i).copied() {
            Some(b'#') => {
                let start = i.saturating_add(1);
                let end = scan_ident_end(bytes, start);
                let want_id = sel.get(start..end).unwrap_or("");
                if want_id.is_empty() || el.id != want_id {
                    return false;
                }
                i = end;
            }
            Some(b'.') => {
                let start = i.saturating_add(1);
                let end = scan_ident_end(bytes, start);
                let want_cls = sel.get(start..end).unwrap_or("");
                if want_cls.is_empty() || !el.classes.iter().any(|c| c == want_cls) {
                    return false;
                }
                i = end;
            }
            Some(b'[') => {
                let Some(close) = find_attr_close(bytes, i.saturating_add(1)) else {
                    return false;
                };
                let inside = sel.get(i.saturating_add(1)..close).unwrap_or("");
                if !matches_attr_selector(el, inside, is_xml) {
                    return false;
                }
                i = close.saturating_add(1);
            }
            Some(b':') => {
                let start = i.saturating_add(1);
                if bytes.get(start).copied() == Some(b':') {
                    return false;
                }
                let end = scan_pseudo_end(bytes, start);
                let pseudo = sel.get(start..end).unwrap_or("");
                if !matches_pseudo(doc, id, pseudo, scope, is_xml) {
                    return false;
                }
                i = end;
            }
            _ => return false,
        }
    }
    true
}

fn matches_pseudo(
    doc: &Document,
    id: NodeId,
    pseudo: &str,
    scope: NodeId,
    is_xml: bool,
) -> bool {
    if let Some(inner) = pseudo.strip_prefix("not(").and_then(|s| s.strip_suffix(')')) {
        let groups = split_selector_groups(inner);
        return !groups.is_empty()
            && !groups.iter().any(|chain| {
                match_selector_chain(doc, id, chain, chain.len() - 1, scope, is_xml)
            });
    }
    match pseudo {
        "root" => doc
            .node(id)
            .and_then(|n| n.parent)
            .is_some_and(|p| doc.is_document_node(p)),
        "scope" => id == scope,
        "first-child" => {
            doc.node(id).and_then(|n| n.parent).is_some()
                && doc.previous_element_sibling(id).is_none()
        }
        "last-child" => {
            doc.node(id).and_then(|n| n.parent).is_some()
                && doc.next_element_sibling(id).is_none()
        }
        "only-child" => {
            doc.node(id).and_then(|n| n.parent).is_some()
                && doc.previous_element_sibling(id).is_none()
                && doc.next_element_sibling(id).is_none()
        }
        "empty" => doc.node(id).is_some_and(|n| {
            !n.children.iter().any(|&c| {
                matches!(
                    doc.node(c).map(|cn| &cn.kind),
                    Some(NodeKind::Element(_) | NodeKind::Text(_))
                )
            })
        }),
        _ => false,
    }
}

fn scan_ident_end(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() {
        if matches!(bytes.get(i).copied(), Some(b'#' | b'.' | b'[' | b':' | b'*')) {
            break;
        }
        i = i.saturating_add(1);
    }
    i
}

fn scan_pseudo_end(bytes: &[u8], mut i: usize) -> usize {
    let mut depth: usize = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'(' {
            depth = depth.saturating_add(1);
        } else if b == b')' {
            if depth == 0 {
                break;
            }
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return i.saturating_add(1);
            }
        } else if depth == 0 && matches!(b, b'#' | b'.' | b'[' | b':' | b'*') {
            break;
        }
        i = i.saturating_add(1);
    }
    i
}

fn find_attr_close(bytes: &[u8], start: usize) -> Option<usize> {
    let mut quote: Option<u8> = None;
    let mut esc = false;
    for (off, &b) in bytes.get(start..)?.iter().enumerate() {
        if esc {
            esc = false;
            continue;
        }
        if quote.is_some() {
            if b == b'\\' {
                esc = true;
            } else if Some(b) == quote {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b']' {
            return Some(start.saturating_add(off));
        }
    }
    None
}

fn lookup_attr<'a>(el: &'a ElementData, attr_name: &str, is_xml: bool) -> Option<&'a str> {
    let found = el.attrs.iter().find(|a| {
        if is_xml {
            a.name == attr_name
        } else {
            a.name.eq_ignore_ascii_case(attr_name)
        }
    });
    if let Some(a) = found {
        return Some(a.value.as_str());
    }
    let is_id = if is_xml { attr_name == "id" } else { attr_name.eq_ignore_ascii_case("id") };
    if is_id && !el.id.is_empty() {
        return Some(el.id.as_str());
    }
    let is_style =
        if is_xml { attr_name == "style" } else { attr_name.eq_ignore_ascii_case("style") };
    if is_style && !el.inline_style.is_empty() {
        return Some(el.inline_style.as_str());
    }
    None
}

fn matches_attr_selector(el: &ElementData, inside: &str, is_xml: bool) -> bool {
    let s = inside.trim();
    if s.is_empty() {
        return false;
    }
    let bytes = s.as_bytes();
    let mut i: usize = 0;
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if b.is_ascii_whitespace() || matches!(b, b'=' | b'~' | b'|' | b'^' | b'$' | b'*') {
            break;
        }
        i = i.saturating_add(1);
    }
    let raw_name = s.get(..i).unwrap_or("");
    if raw_name.is_empty() {
        return false;
    }
    let Some(actual) = lookup_attr(el, raw_name, is_xml) else {
        return false;
    };
    let rest = s.get(i..).unwrap_or("").trim_start();
    if rest.is_empty() {
        return true;
    }
    let (op, val_raw) = if let Some(r) = rest.strip_prefix('=') {
        ("=", r)
    } else if let Some(prefix) =
        rest.get(..2).filter(|p| matches!(*p, "*=" | "^=" | "$=" | "~=" | "|="))
    {
        (prefix, rest.get(2..).unwrap_or(""))
    } else {
        return false;
    };
    let Some((want, ci)) = parse_attr_value(val_raw.trim()) else {
        return false;
    };
    eval_attr_op(op, actual, &want, ci)
}

fn parse_attr_flag(flag: &str) -> Option<bool> {
    match flag.trim() {
        "" | "s" | "S" => Some(false),
        "i" | "I" => Some(true),
        _ => None,
    }
}

fn find_closing_quote(bytes: &[u8], q: u8) -> Option<usize> {
    let mut esc = false;
    for (off, &b) in bytes.get(1..)?.iter().enumerate() {
        if esc {
            esc = false;
            continue;
        }
        if b == b'\\' {
            esc = true;
        } else if b == q {
            return Some(off.saturating_add(1));
        }
    }
    None
}

fn parse_attr_value(raw: &str) -> Option<(Cow<'_, str>, bool)> {
    let first = raw.as_bytes().first().copied()?;
    if first == b'"' || first == b'\'' {
        let close = find_closing_quote(raw.as_bytes(), first)?;
        let ci = parse_attr_flag(raw.get(close.saturating_add(1)..).unwrap_or(""))?;
        let inner = raw.get(1..close)?;
        if !inner.contains('\\') {
            return Some((Cow::Borrowed(inner), ci));
        }
        return Some((Cow::Owned(unescape_css_str(inner)), ci));
    }
    let (val, flag) = match raw.find(char::is_whitespace) {
        Some(pos) => (raw.get(..pos)?, raw.get(pos..).unwrap_or("")),
        None => (raw, ""),
    };
    if val.is_empty() || val.contains(['"', '\'', '[', ']']) {
        return None;
    }
    let ci = parse_attr_flag(flag)?;
    Some((Cow::Borrowed(val), ci))
}

fn unescape_css_str(inner: &str) -> String {
    let mut out = String::new();
    let mut esc = false;
    for ch in inner.chars() {
        if esc {
            out.push(ch);
            esc = false;
        } else if ch == '\\' {
            esc = true;
        } else {
            out.push(ch);
        }
    }
    out
}

fn eval_attr_op(op: &str, actual: &str, want: &str, ci: bool) -> bool {
    let (a_cow, w_cow): (Cow<'_, str>, Cow<'_, str>) = if ci {
        (Cow::Owned(actual.to_ascii_lowercase()), Cow::Owned(want.to_ascii_lowercase()))
    } else {
        (Cow::Borrowed(actual), Cow::Borrowed(want))
    };
    let (a, w) = (a_cow.as_ref(), w_cow.as_ref());
    match op {
        "=" => a == w,
        "*=" => !w.is_empty() && a.contains(w),
        "^=" => !w.is_empty() && a.starts_with(w),
        "$=" => !w.is_empty() && a.ends_with(w),
        "~=" => {
            !w.is_empty()
                && !w.chars().any(char::is_whitespace)
                && a.split_whitespace().any(|t| t == w)
        }
        "|=" => a == w || a.strip_prefix(w).is_some_and(|rest| rest.starts_with('-')),
        _ => false,
    }
}

pub(crate) fn merge_inline_style(existing: &str, key: &str, value: &str) -> Option<String> {
    let clean_k = key.trim().to_ascii_lowercase();
    let clean_v = sanitize_inline_style(value);
    if clean_k.is_empty() || clean_v.is_empty() {
        return None;
    }
    let mut pairs: Vec<(String, String)> = existing
        .split(';')
        .filter_map(|decl| {
            let (k, v) = decl.split_once(':')?;
            let kt = k.trim().to_ascii_lowercase();
            let vt = v.trim().to_string();
            (!kt.is_empty() && !vt.is_empty()).then_some((kt, vt))
        })
        .collect();
    if let Some(entry) = pairs.iter_mut().find(|(k, _)| *k == clean_k) {
        entry.1 = clean_v;
    } else {
        pairs.push((clean_k, clean_v));
    }
    Some(
        pairs
            .into_iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<String>>()
            .join("; "),
    )
}

#[cfg(test)]
mod tests {
    use crate::html5_tree::parse_html5;

    #[test]
    fn css_attribute_selectors_match_all_operators_and_quotes() {
        let html = concat!(
            "<div id='box' class='a b'>",
            "<script id='ot' class='stub vendor' ",
            "src='https://cdn.cookielaw.org/scripttemplates/otSDKStub.js' ",
            "data-domain='abc-123' data-tags='gdpr consent ccpa' ",
            "data-phrase='hello, world' lang='en-US' async></script>",
            "<span id='s1'>ok</span>",
            "</div>",
        );
        let doc = parse_html5(html);
        let ot = doc.get_element_by_id("ot").expect("ot");
        assert_eq!(doc.query_selector("script[async]"), Some(ot));
        assert_eq!(doc.query_selector("script[ASYNC]"), Some(ot));
        assert_eq!(doc.query_selector("script[data-domain=abc-123]"), Some(ot));
        assert_eq!(doc.query_selector("script[src*='otSDKStub']"), Some(ot));
        assert_eq!(doc.query_selector("script[SRC *= \"otSDKStub\"]"), Some(ot));
        assert_eq!(doc.query_selector("script[src^='https://cdn.cookielaw.org/']"), Some(ot));
        assert_eq!(doc.query_selector("script[src$='otSDKStub.js']"), Some(ot));
        assert_eq!(doc.query_selector("script[data-tags~='consent']"), Some(ot));
        assert_eq!(doc.query_selector("script[lang|='en']"), Some(ot));
        assert_eq!(doc.query_selector("script[data-phrase='hello, world']"), Some(ot));
        assert_eq!(
            doc.query_selector("div#box.a.b script#ot.stub.vendor[data-domain='abc-123']"),
            Some(ot)
        );
        assert_eq!(doc.query_selector("*[src*='otsdkstub' i]"), Some(ot));

        assert_eq!(doc.query_selector("script[src*='']"), None);
        assert_eq!(doc.query_selector("script[src^='']"), None);
        assert_eq!(doc.query_selector("script[src$='']"), None);
        assert_eq!(doc.query_selector("script[data-tags~='gdpr consent']"), None);
        assert_eq!(doc.query_selector("script[lang|='e']"), None);
        assert_eq!(doc.query_selector("span[value]"), None);
    }

    #[test]
    fn css_combinators_pseudos_and_rustdoc_vars() {
        let html = concat!(
            "<!doctype html><html><head>",
            "<meta name=\"rustdoc-vars\" data-root-path=\"../\" data-themes=\"\">",
            "</head><body>",
            "<div id='wrap'><h1 id='h1'>A</h1><p id='p1'></p><p id='p2'>B</p></div>",
            "</body></html>",
        );
        let doc = parse_html5(html);
        let meta = doc.query_selector("head > meta[name='rustdoc-vars']").expect("rustdoc-vars");
        assert_eq!(doc.get_attr(meta, "data-root-path"), Some("../"));
        assert_eq!(doc.get_attr(meta, "data-themes"), Some(""));
        let h1 = doc.get_element_by_id("h1").expect("h1");
        let p1 = doc.get_element_by_id("p1").expect("p1");
        let p2 = doc.get_element_by_id("p2").expect("p2");
        assert_eq!(doc.query_selector("h1 + p"), Some(p1));
        assert_eq!(doc.query_selector_all("h1 ~ p"), vec![p1, p2]);
        assert_eq!(doc.query_selector("#wrap > p:empty"), Some(p1));
        assert_eq!(doc.query_selector("#wrap > :first-child"), Some(h1));
        assert_eq!(doc.query_selector("#wrap > :last-child"), Some(p2));
        assert_eq!(doc.query_selector(":root > body"), doc.query_selector("body"));
        assert!(doc.matches_selector(p2, "div#wrap > p:last-child"));
        assert_eq!(doc.closest_selector(p2, "body > div"), doc.get_element_by_id("wrap"));
    }
}
