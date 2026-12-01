//! CSS3 selector specificity, combinators (descendant/child/adjacent), attributes, and pseudos.

use crate::html_dom::{shadow_root_ancestor, Document, DomNodeRole, NodeId};

pub type Specificity = (u16, u16, u16);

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
    let (mut ids, mut cls, mut tags) = (0u16, 0u16, 0u16);
    for raw in sel.split_whitespace().filter(|t| !matches!(*t, ">" | "+" | "~")) {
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
                    cls = cls.saturating_add(1);
                    i = skip_ident(bytes, start);
                }
                Some(b'[') => {
                    cls = cls.saturating_add(1);
                    while i < bytes.len() && bytes.get(i).copied() != Some(b']') {
                        i = i.saturating_add(1);
                    }
                    i = i.saturating_add(1);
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

fn skip_ident(bytes: &[u8], mut i: usize) -> usize {
    let mut paren: usize = 0;
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if b == b'(' {
            paren = paren.saturating_add(1);
        } else if b == b')' {
            paren = paren.saturating_sub(1);
        } else if paren == 0 && matches!(b, b'#' | b'.' | b':' | b'[') {
            break;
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
    Id(&'a str),
    Class(&'a str),
    Tag(String),
    Universal,
}

impl CompiledSelector {
    pub(crate) fn parse(sel: &str) -> Self {
        let (mut parts, mut comb) = (Vec::new(), ' ');
        let spaced = sel.replace('>', " > ").replace('+', " + ").replace('~', " ~ ");
        for tok in spaced.split_whitespace() {
            if tok == ">" {
                comb = '>';
            } else if tok == "+" {
                comb = '+';
            } else if tok == "~" {
                comb = '~';
            } else {
                parts.push((comb, tok.to_string()));
                comb = ' ';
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
                    let s = raw.get(i.saturating_add(1)..e).unwrap_or("");
                    if !s.is_empty() && found_id.is_none() {
                        found_id = Some(s);
                    }
                    i = e;
                }
                Some(b'.') => {
                    let e = skip_ident(bytes, i.saturating_add(1));
                    let s = raw.get(i.saturating_add(1)..e).unwrap_or("");
                    if !s.is_empty() && found_cls.is_none() {
                        found_cls = Some(s);
                    }
                    i = e;
                }
                Some(b'[') => {
                    let mut e = i.saturating_add(1);
                    while e < bytes.len() && bytes.get(e).copied() != Some(b']') {
                        e = e.saturating_add(1);
                    }
                    i = e.saturating_add(1);
                }
                Some(b':') => {
                    let is_double = bytes.get(i.saturating_add(1)) == Some(&b':');
                    let start = i.saturating_add(if is_double { 2 } else { 1 });
                    i = skip_ident(bytes, start);
                }
                _ => {
                    let e = skip_ident(bytes, i);
                    let s = raw.get(i..e).unwrap_or("");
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
    !sel.parts.is_empty()
        && match_chain(doc, id, &sel.parts, sel.parts.len().saturating_sub(1), env, scope_root)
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
    let compiled = CompiledSelector::parse(sel);
    selector_matches_compiled(doc, id, &compiled, env, scope_root)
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
) -> bool {
    let Some((comb, compound)) = parts.get(idx) else { return false };
    if !match_compound(doc, id, compound, env, scope_root) {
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
                    .is_some_and(|host| match_compound(doc, host, prev_compound, env, Some(host)));
            }
            match_chain(doc, p, parts, prev, env, scope_root)
        }
        '+' => {
            let mut sib = None;
            if let Some(p) = doc.node(id).and_then(|n| n.parent).and_then(|pid| doc.node(pid)) {
                for &c in &p.children {
                    if c == id { break; }
                    if doc.element(c).is_some() { sib = Some(c); }
                }
            }
            sib.is_some_and(|s| match_chain(doc, s, parts, prev, env, scope_root))
        }
        '~' => {
            if let Some(p) = doc.node(id).and_then(|n| n.parent).and_then(|pid| doc.node(pid)) {
                for &c in &p.children {
                    if c == id { break; }
                    if doc.element(c).is_some() && match_chain(doc, c, parts, prev, env, scope_root) {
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
                        .is_some_and(|host| match_compound(doc, host, prev_compound, env, Some(host)))
                    {
                        return true;
                    }
                }
                if match_chain(doc, p, parts, prev, env, scope_root) { return true; }
                if scope_root == Some(p) { break; }
                cur = doc.node(p).and_then(|n| n.parent);
            }
            false
        }
    }
}

fn match_compound(
    doc: &Document,
    id: NodeId,
    raw: &str,
    env: &MediaEnv,
    scope_root: Option<NodeId>,
) -> bool {
    let Some(el) = doc.element(id) else { return false };
    let (bytes, mut i) = (raw.as_bytes(), 0usize);
    while i < bytes.len() {
        match bytes.get(i).copied() {
            Some(b'*') => i = i.saturating_add(1),
            Some(b'#') => {
                let e = skip_ident(bytes, i.saturating_add(1));
                if el.id != raw.get(i.saturating_add(1)..e).unwrap_or("") { return false; }
                i = e;
            }
            Some(b'.') => {
                let e = skip_ident(bytes, i.saturating_add(1));
                let w = raw.get(i.saturating_add(1)..e).unwrap_or("");
                if !el.classes.iter().any(|c| c == w) { return false; }
                i = e;
            }
            Some(b'[') => {
                let mut e = i.saturating_add(1);
                while e < bytes.len() && bytes.get(e).copied() != Some(b']') {
                    e = e.saturating_add(1);
                }
                let inside = raw.get(i.saturating_add(1)..e).unwrap_or("").trim();
                let ok = inside.split_once('=').map_or_else(
                    || doc.get_attr(id, inside).is_some(),
                    |(k, v)| doc.get_attr(id, k.trim()) == Some(v.trim().trim_matches('"').trim_matches('\'')),
                );
                if !ok { return false; }
                i = e.saturating_add(1);
            }
            Some(b':') => {
                let is_double = bytes.get(i.saturating_add(1)) == Some(&b':');
                let start = i.saturating_add(if is_double { 2 } else { 1 });
                let e = skip_ident(bytes, start);
                let p = raw.get(start..e).unwrap_or("").to_ascii_lowercase();
                if !match_pseudo(doc, id, &p, env, scope_root, is_double) { return false; }
                i = e;
            }
            _ => {
                let e = skip_ident(bytes, i);
                if !el.tag.eq_ignore_ascii_case(raw.get(i..e).unwrap_or("")) { return false; }
                i = e;
            }
        }
    }
    true
}

fn match_pseudo(
    doc: &Document,
    id: NodeId,
    pseudo: &str,
    env: &MediaEnv,
    scope_root: Option<NodeId>,
    is_double: bool,
) -> bool {
    if is_double {
        if let Some(arg) = pseudo.strip_prefix("slotted(").and_then(|s| s.strip_suffix(')')) {
            let Some(slot_id) = doc.node(id).and_then(|n| n.assigned_slot) else {
                return false;
            };
            if let Some(sr) = scope_root {
                if shadow_root_ancestor(doc, slot_id) != Some(sr) {
                    return false;
                }
            }
            return match_compound(doc, id, arg.trim(), env, None);
        }
        return false;
    }
    let elem_idx = || -> Option<(usize, usize)> {
        let p = doc.node(doc.node(id)?.parent?)?;
        let elems: Vec<NodeId> = p.children.iter().copied().filter(|&c| doc.element(c).is_some()).collect();
        elems.iter().position(|&c| c == id).map(|pos| (pos.saturating_add(1), elems.len()))
    };
    if let Some(arg) = pseudo.strip_prefix("host(").and_then(|s| s.strip_suffix(')')) {
        if scope_root != Some(id) { return false; }
        let inner = arg.trim();
        if match_compound(doc, id, inner, env, None) { return true; }
        return doc.node(id).and_then(|n| n.parent).is_some_and(|hp| match_compound(doc, hp, inner, env, None));
    }
    match pseudo {
        "host" => scope_root == Some(id),
        "root" => doc.node(id).and_then(|n| n.parent) == Some(doc.root),
        "hover" => env.hovered == Some(id),
        "focus" => env.focused == Some(id),
        "checked" => doc.element(id).is_some_and(|e| e.attrs.iter().any(|a| a.name == "checked")),
        "first-child" => elem_idx().is_some_and(|(i, _)| i == 1),
        "last-child" => elem_idx().is_some_and(|(i, t)| i == t),
        _ => pseudo.strip_prefix("nth-child(").and_then(|s| s.strip_suffix(')')).is_some_and(|arg| {
            elem_idx().is_some_and(|(i, _)| match arg.trim() {
                "odd" => i % 2 == 1,
                "even" => i % 2 == 0,
                n => n.parse::<usize>().ok() == Some(i),
            })
        }),
    }
}
