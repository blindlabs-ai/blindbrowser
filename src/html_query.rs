//! Selector matching and inline style mutation helpers for HTML DOM.

use std::borrow::Cow;

use crate::html_dom::{Document, ElementData, NodeId, NodeKind};
use crate::html_sanitize::sanitize_inline_style;

impl Document {
    pub fn text_content(&self, id: NodeId) -> String {
        let mut out = String::new();
        self.collect_text(id, &mut out, 0);
        out
    }

    fn collect_text(&self, id: NodeId, out: &mut String, depth: usize) {
        if depth > 64 {
            return;
        }
        let Some(node) = self.nodes.get(id) else {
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
}

pub(crate) fn split_selector_groups(sel: &str) -> Vec<Vec<&str>> {
    let mut groups: Vec<Vec<&str>> = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    let bytes = sel.as_bytes();
    let mut i: usize = 0;
    let mut tok_start: Option<usize> = None;
    let mut bracket_depth: usize = 0;
    let mut quote: Option<u8> = None;

    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if let Some(q) = quote {
            i = if b == b'\\' { i.saturating_add(2) } else { i.saturating_add(1) };
            if b == q {
                quote = None;
            }
            continue;
        }
        if b == b'"' || b == b'\'' {
            tok_start.get_or_insert(i);
            quote = Some(b);
        } else if b == b'[' {
            tok_start.get_or_insert(i);
            bracket_depth = bracket_depth.saturating_add(1);
        } else if b == b']' {
            bracket_depth = bracket_depth.saturating_sub(1);
        } else if bracket_depth == 0 && (b == b',' || b.is_ascii_whitespace()) {
            if let Some(start) = tok_start.take() {
                if let Some(tok) = sel.get(start..i).filter(|t| !t.is_empty()) {
                    current.push(tok);
                }
            }
            if b == b',' && !current.is_empty() {
                groups.push(std::mem::take(&mut current));
            }
        } else {
            tok_start.get_or_insert(i);
        }
        i = i.saturating_add(1);
    }
    if let Some(tok) = tok_start.and_then(|s| sel.get(s..)).filter(|t| !t.is_empty()) {
        current.push(tok);
    }
    if !current.is_empty() {
        groups.push(current);
    }
    groups
}

pub(crate) fn matches_simple_selector(doc: &Document, id: NodeId, sel: &str) -> bool {
    let Some(el) = doc.element(id) else {
        return false;
    };
    let sel = sel.trim();
    if sel.is_empty() {
        return false;
    }
    let bytes = sel.as_bytes();
    let mut i: usize = 0;
    if !matches!(bytes.first().copied(), Some(b'#' | b'.' | b'[' | b':')) {
        if bytes.first().copied() == Some(b'*') {
            i = 1;
        } else {
            let end = scan_ident_end(bytes, 0);
            let tag = sel.get(..end).unwrap_or("");
            if tag.is_empty() || el.tag != tag.to_ascii_lowercase() {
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
                if !matches_attr_selector(el, inside) {
                    return false;
                }
                i = close.saturating_add(1);
            }
            _ => return false,
        }
    }
    true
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

fn lookup_attr<'a>(el: &'a ElementData, attr_name: &str) -> Option<&'a str> {
    if let Some(found) = el.attrs.iter().find(|a| a.name == attr_name) {
        return Some(found.value.as_str());
    }
    if attr_name == "id" && !el.id.is_empty() {
        return Some(el.id.as_str());
    }
    if attr_name == "style" && !el.inline_style.is_empty() {
        return Some(el.inline_style.as_str());
    }
    None
}

fn matches_attr_selector(el: &ElementData, inside: &str) -> bool {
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
    let attr_name = s.get(..i).unwrap_or("").to_ascii_lowercase();
    if attr_name.is_empty() {
        return false;
    }
    let Some(actual) = lookup_attr(el, &attr_name) else {
        return false;
    };
    let rest = s.get(i..).unwrap_or("").trim_start();
    if rest.is_empty() {
        return true;
    }
    let (op, val_raw) = if let Some(r) = rest.strip_prefix('=') {
        ("=", r)
    } else if let Some(prefix) = rest.get(..2).filter(|p| matches!(*p, "*=" | "^=" | "$=" | "~=" | "|=")) {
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
        "~=" => !w.is_empty() && !w.chars().any(char::is_whitespace) && a.split_whitespace().any(|t| t == w),
        "|=" => a == w || a.strip_prefix(w).is_some_and(|rest| rest.starts_with('-')),
        _ => false,
    }
}

pub(crate) fn matches_ancestors(doc: &Document, id: NodeId, parts: &[&str]) -> bool {
    if parts.len() <= 1 {
        return true;
    }
    let mut cur = doc.node(id).and_then(|n| n.parent);
    let mut idx = parts.len().saturating_sub(2);
    loop {
        let Some(target) = parts.get(idx).copied() else {
            return true;
        };
        let mut found = None;
        while let Some(pid) = cur {
            if matches_simple_selector(doc, pid, target) {
                found = Some(pid);
                break;
            }
            cur = doc.node(pid).and_then(|n| n.parent);
        }
        let Some(matched) = found else {
            return false;
        };
        if idx == 0 {
            return true;
        }
        idx = idx.saturating_sub(1);
        cur = doc.node(matched).and_then(|n| n.parent);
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
        assert_eq!(doc.query_selector("div#box.a.b script#ot.stub.vendor[data-domain='abc-123']"), Some(ot));
        assert_eq!(doc.query_selector("*[src*='otsdkstub' i]"), Some(ot));

        assert_eq!(doc.query_selector("script[src*='']"), None);
        assert_eq!(doc.query_selector("script[src^='']"), None);
        assert_eq!(doc.query_selector("script[src$='']"), None);
        assert_eq!(doc.query_selector("script[data-tags~='gdpr consent']"), None);
        assert_eq!(doc.query_selector("script[lang|='e']"), None);
        assert_eq!(doc.query_selector("span[value]"), None);
    }
}
