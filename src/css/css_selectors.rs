//! CSS3/4 selector specificity, pre-compiled functional pseudos, combinators, and bucketing.

use std::borrow::Cow;
use std::collections::VecDeque;

use crate::css_values::split_top_level;
use crate::html_dom::{shadow_root_ancestor, Document, DomNodeRole, NodeId, NodeKind};

pub type Specificity = (u16, u16, u16);

const MAX_SELECTOR_DEPTH: usize = 8;
const MAX_HAS_VISITED: usize = 8192;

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
    CompiledSelector::parse(sel).specificity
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
struct AttrExpr {
    key: String,
    op: u8,
    val: String,
    ci: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HasRel {
    Descendant,
    Child,
    NextSibling,
    LaterSibling,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HasBranch {
    rel: HasRel,
    sel: CompiledSelector,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SimplePseudo {
    Host,
    Root,
    Hover,
    Focus,
    Checked,
    Disabled,
    Enabled,
    Empty,
    PopoverOpen,
    Defined,
    Link,
    FirstChild,
    LastChild,
    OnlyChild,
    FirstOfType,
    LastOfType,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum PseudoFn {
    Host(Vec<SimpleAtom>),
    Slotted(Vec<SimpleAtom>),
    Is(Vec<CompiledSelector>),
    Where(Vec<CompiledSelector>),
    Not(Vec<CompiledSelector>),
    Has(Vec<HasBranch>),
    NthChild(Option<(isize, isize)>),
    DepthExceeded,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum SimpleAtom {
    Id(String),
    Class(String),
    Tag(String),
    Attr(AttrExpr),
    Pseudo(SimplePseudo),
    PseudoFn(PseudoFn),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CompiledPart {
    comb: char,
    atoms: Vec<SimpleAtom>,
    is_host: bool,
    has_slotted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CompiledSelector {
    pub(crate) parts: Vec<CompiledPart>,
    specificity: Specificity,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BucketKey<'a> {
    Id(&'a str),
    Class(&'a str),
    Tag(&'a str),
    Universal,
}

fn bucket_cost(k: BucketKey<'_>) -> usize {
    match k {
        BucketKey::Id(_) => 1,
        BucketKey::Class(_) => 2,
        BucketKey::Tag(_) => 3,
        BucketKey::Universal => 10_000,
    }
}

fn parse_attr_expr(inside: &str) -> AttrExpr {
    let Some((raw_k, raw_v)) = inside.split_once('=') else {
        return AttrExpr {
            key: inside.to_string(),
            op: 0,
            val: String::new(),
            ci: false,
        };
    };
    let mut rv = raw_v.trim();
    let mut ci = false;
    if rv.len() >= 2 && (rv.ends_with(" i") || rv.ends_with(" I")) {
        ci = true;
        rv = rv.get(..rv.len().saturating_sub(2)).unwrap_or("").trim();
    } else if rv.len() >= 2 && (rv.ends_with(" s") || rv.ends_with(" S")) {
        rv = rv.get(..rv.len().saturating_sub(2)).unwrap_or("").trim();
    }
    let val_raw = rv.trim_matches('"').trim_matches('\'');
    let (op, key) = match raw_k.as_bytes().last().copied() {
        Some(c @ (b'~' | b'|' | b'^' | b'$' | b'*')) => {
            (c, raw_k.get(..raw_k.len().saturating_sub(1)).unwrap_or("").trim())
        }
        _ => (b'=', raw_k.trim()),
    };
    let val = if ci { val_raw.to_ascii_lowercase() } else { val_raw.to_string() };
    AttrExpr { key: key.to_string(), op, val, ci }
}

fn parse_an_plus_b(raw: &str) -> Option<(isize, isize)> {
    let clean: String = raw
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    match clean.as_str() {
        "odd" => Some((2, 1)),
        "even" => Some((2, 0)),
        _ => {
            let Some((a_s, b_s)) = clean.split_once('n') else {
                let n = clean.parse::<usize>().ok()?;
                return isize::try_from(n).ok().map(|b| (0, b));
            };
            let a: isize = match a_s {
                "" | "+" => 1,
                "-" => -1,
                _ => a_s.parse::<isize>().ok()?,
            };
            let b: isize = if b_s.is_empty() { 0 } else { b_s.parse::<isize>().ok()? };
            Some((a, b))
        }
    }
}

fn parse_simple_pseudo(raw: &str) -> SimplePseudo {
    let low = raw.to_ascii_lowercase();
    match low.as_str() {
        "host" => SimplePseudo::Host,
        "root" => SimplePseudo::Root,
        "hover" => SimplePseudo::Hover,
        "focus" => SimplePseudo::Focus,
        "checked" => SimplePseudo::Checked,
        "disabled" => SimplePseudo::Disabled,
        "enabled" => SimplePseudo::Enabled,
        "empty" => SimplePseudo::Empty,
        "popover-open" => SimplePseudo::PopoverOpen,
        "defined" => SimplePseudo::Defined,
        "link" | "any-link" => SimplePseudo::Link,
        "first-child" => SimplePseudo::FirstChild,
        "last-child" => SimplePseudo::LastChild,
        "only-child" => SimplePseudo::OnlyChild,
        "first-of-type" => SimplePseudo::FirstOfType,
        "last-of-type" => SimplePseudo::LastOfType,
        _ => SimplePseudo::Unknown,
    }
}

fn parse_selector_list(arg: &str, depth: usize) -> (Vec<CompiledSelector>, Specificity) {
    let mut list = Vec::new();
    let mut best = (0u16, 0u16, 0u16);
    for sub in split_top_level(arg, b',') {
        let trimmed = sub.trim();
        if trimmed.is_empty() {
            continue;
        }
        let compiled = CompiledSelector::parse_depth(trimmed, depth);
        if compiled.specificity > best {
            best = compiled.specificity;
        }
        list.push(compiled);
    }
    (list, best)
}

fn parse_has_branches(arg: &str, depth: usize) -> (Vec<HasBranch>, Specificity) {
    let mut branches = Vec::new();
    let mut best = (0u16, 0u16, 0u16);
    for raw_sub in split_top_level(arg, b',') {
        let sub = raw_sub.trim();
        if sub.is_empty() {
            continue;
        }
        let (rel, rest) = if let Some(r) = sub.strip_prefix('>') {
            (HasRel::Child, r.trim())
        } else if let Some(r) = sub.strip_prefix('+') {
            (HasRel::NextSibling, r.trim())
        } else if let Some(r) = sub.strip_prefix('~') {
            (HasRel::LaterSibling, r.trim())
        } else {
            (HasRel::Descendant, sub)
        };
        let sel = CompiledSelector::parse_depth(rest, depth);
        if sel.specificity > best {
            best = sel.specificity;
        }
        branches.push(HasBranch { rel, sel });
    }
    (branches, best)
}

fn add_spec(dst: &mut Specificity, rhs: Specificity) {
    dst.0 = dst.0.saturating_add(rhs.0);
    dst.1 = dst.1.saturating_add(rhs.1);
    dst.2 = dst.2.saturating_add(rhs.2);
}

fn parse_compound(raw: &str, depth: usize) -> (Vec<SimpleAtom>, Specificity, bool, bool) {
    let (bytes, mut i) = (raw.as_bytes(), 0usize);
    let mut atoms = Vec::new();
    let mut spec = (0u16, 0u16, 0u16);
    let (mut is_host, mut has_slotted) = (false, false);
    while i < bytes.len() {
        let start_i = i;
        match bytes.get(i).copied() {
            Some(b'*') => i = i.saturating_add(1),
            Some(b'#') => {
                let e = skip_ident(bytes, i.saturating_add(1));
                let s = unescape_css_ident(raw.get(i.saturating_add(1)..e).unwrap_or(""));
                atoms.push(SimpleAtom::Id(s.into_owned()));
                spec.0 = spec.0.saturating_add(1);
                i = e;
            }
            Some(b'.') => {
                let e = skip_ident(bytes, i.saturating_add(1));
                let s = unescape_css_ident(raw.get(i.saturating_add(1)..e).unwrap_or(""));
                atoms.push(SimpleAtom::Class(s.into_owned()));
                spec.1 = spec.1.saturating_add(1);
                i = e;
            }
            Some(b'[') => {
                let e = skip_bracket(bytes, i.saturating_add(1));
                let end_in = e.saturating_sub(usize::from(bytes.get(e.saturating_sub(1)) == Some(&b']')));
                let inside = raw.get(i.saturating_add(1)..end_in).unwrap_or("").trim();
                atoms.push(SimpleAtom::Attr(parse_attr_expr(inside)));
                spec.1 = spec.1.saturating_add(1);
                i = e;
            }
            Some(b':') => {
                let is_double = bytes.get(i.saturating_add(1)) == Some(&b':');
                let start = i.saturating_add(if is_double { 2 } else { 1 });
                let e = skip_ident(bytes, start);
                let token = raw.get(start..e).unwrap_or("");
                let atom = if is_double {
                    spec.1 = spec.1.saturating_add(1);
                    if let Some((name, arg)) = split_pseudo_fn(token) {
                        if name.eq_ignore_ascii_case("slotted") {
                            has_slotted = true;
                            if depth >= MAX_SELECTOR_DEPTH {
                                SimpleAtom::PseudoFn(PseudoFn::DepthExceeded)
                            } else {
                                let (sub, _, _, _) = parse_compound(arg.trim(), depth.saturating_add(1));
                                SimpleAtom::PseudoFn(PseudoFn::Slotted(sub))
                            }
                        } else {
                            SimpleAtom::Pseudo(SimplePseudo::Unknown)
                        }
                    } else {
                        SimpleAtom::Pseudo(SimplePseudo::Unknown)
                    }
                } else if let Some((name, arg)) = split_pseudo_fn(token) {
                    let next_d = depth.saturating_add(1);
                    if name.eq_ignore_ascii_case("where") {
                        if depth >= MAX_SELECTOR_DEPTH {
                            SimpleAtom::PseudoFn(PseudoFn::DepthExceeded)
                        } else {
                            let (list, _) = parse_selector_list(arg, next_d);
                            SimpleAtom::PseudoFn(PseudoFn::Where(list))
                        }
                    } else if name.eq_ignore_ascii_case("is") {
                        if depth >= MAX_SELECTOR_DEPTH {
                            SimpleAtom::PseudoFn(PseudoFn::DepthExceeded)
                        } else {
                            let (list, best) = parse_selector_list(arg, next_d);
                            add_spec(&mut spec, best);
                            SimpleAtom::PseudoFn(PseudoFn::Is(list))
                        }
                    } else if name.eq_ignore_ascii_case("not") {
                        if depth >= MAX_SELECTOR_DEPTH {
                            SimpleAtom::PseudoFn(PseudoFn::DepthExceeded)
                        } else {
                            let (list, best) = parse_selector_list(arg, next_d);
                            add_spec(&mut spec, best);
                            SimpleAtom::PseudoFn(PseudoFn::Not(list))
                        }
                    } else if name.eq_ignore_ascii_case("has") {
                        if depth >= MAX_SELECTOR_DEPTH {
                            SimpleAtom::PseudoFn(PseudoFn::DepthExceeded)
                        } else {
                            let (branches, best) = parse_has_branches(arg, next_d);
                            add_spec(&mut spec, best);
                            SimpleAtom::PseudoFn(PseudoFn::Has(branches))
                        }
                    } else if name.eq_ignore_ascii_case("host") {
                        spec.1 = spec.1.saturating_add(1);
                        if start_i == 0 {
                            is_host = true;
                        }
                        if depth >= MAX_SELECTOR_DEPTH {
                            SimpleAtom::PseudoFn(PseudoFn::DepthExceeded)
                        } else {
                            let (sub, _, _, _) = parse_compound(arg.trim(), next_d);
                            SimpleAtom::PseudoFn(PseudoFn::Host(sub))
                        }
                    } else if name.eq_ignore_ascii_case("nth-child") {
                        spec.1 = spec.1.saturating_add(1);
                        SimpleAtom::PseudoFn(PseudoFn::NthChild(parse_an_plus_b(arg)))
                    } else {
                        spec.1 = spec.1.saturating_add(1);
                        SimpleAtom::Pseudo(SimplePseudo::Unknown)
                    }
                } else {
                    spec.1 = spec.1.saturating_add(1);
                    let sp = parse_simple_pseudo(token);
                    if start_i == 0 && sp == SimplePseudo::Host {
                        is_host = true;
                    }
                    SimpleAtom::Pseudo(sp)
                };
                atoms.push(atom);
                i = e;
            }
            _ => {
                let e = skip_ident(bytes, i);
                let t = unescape_css_ident(raw.get(i..e).unwrap_or(""));
                atoms.push(SimpleAtom::Tag(t.to_ascii_lowercase()));
                spec.2 = spec.2.saturating_add(1);
                i = e;
            }
        }
    }
    (atoms, spec, is_host, has_slotted)
}

fn push_unique_bucket<'a>(out: &mut Vec<BucketKey<'a>>, k: BucketKey<'a>) {
    if !out.contains(&k) {
        out.push(k);
    }
}

fn branch_union_buckets<'a>(branches: &'a [CompiledSelector]) -> Option<Vec<BucketKey<'a>>> {
    if branches.is_empty() {
        return None;
    }
    let mut union = Vec::new();
    for br in branches {
        let sub = br.rightmost_buckets();
        if sub.is_empty() {
            return None;
        }
        for k in sub {
            if k == BucketKey::Universal {
                return None;
            }
            push_unique_bucket(&mut union, k);
        }
    }
    if union.is_empty() { None } else { Some(union) }
}

impl CompiledSelector {
    pub(crate) fn parse(sel: &str) -> Self {
        Self::parse_depth(sel, 0)
    }

    fn parse_depth(sel: &str, depth: usize) -> Self {
        if depth > MAX_SELECTOR_DEPTH {
            return Self { parts: Vec::new(), specificity: (0, 0, 0) };
        }
        let bytes = sel.as_bytes();
        let (mut parts, mut comb, mut total_spec) = (Vec::new(), ' ', (0u16, 0u16, 0u16));
        let (mut paren, mut bracket, mut quote, mut esc) = (0usize, 0usize, 0u8, false);
        let (mut i, mut start) = (0usize, None::<usize>);
        let mut push_tok = |comb_c: char, tok: &str| {
            let (atoms, sp, is_host, has_slotted) = parse_compound(tok, depth);
            add_spec(&mut total_spec, sp);
            parts.push(CompiledPart { comb: comb_c, atoms, is_host, has_slotted });
        };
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
                        push_tok(comb, tok);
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
                push_tok(comb, tok);
            }
        }
        Self { parts, specificity: total_spec }
    }

    pub(crate) fn rightmost_buckets(&self) -> Vec<BucketKey<'_>> {
        let Some(last) = self.parts.last() else {
            return vec![BucketKey::Universal];
        };
        let (mut found_id, mut found_cls, mut found_tag) = (None, None, None);
        for atom in &last.atoms {
            match atom {
                SimpleAtom::Id(s) if !s.is_empty() && found_id.is_none() => {
                    found_id = Some(s.as_str());
                }
                SimpleAtom::Class(s) if !s.is_empty() && found_cls.is_none() => {
                    found_cls = Some(s.as_str());
                }
                SimpleAtom::Tag(s) if !s.is_empty() && found_tag.is_none() => {
                    found_tag = Some(s.as_str());
                }
                _ => {}
            }
        }
        if let Some(id) = found_id {
            return vec![BucketKey::Id(id)];
        }
        if let Some(cls) = found_cls {
            return vec![BucketKey::Class(cls)];
        }
        if let Some(tag) = found_tag {
            return vec![BucketKey::Tag(tag)];
        }
        let mut best: Option<((usize, usize), Vec<BucketKey<'_>>)> = None;
        for atom in &last.atoms {
            let branches = match atom {
                SimpleAtom::PseudoFn(PseudoFn::Is(b) | PseudoFn::Where(b)) => b.as_slice(),
                _ => continue,
            };
            if let Some(union) = branch_union_buckets(branches) {
                let cost = union.iter().map(|&k| bucket_cost(k)).sum::<usize>();
                let rank = (union.len(), cost);
                if best.as_ref().is_none_or(|(br, _)| rank < *br) {
                    best = Some((rank, union));
                }
            }
        }
        match best {
            Some((_, union)) => union,
            None => vec![BucketKey::Universal],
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
    depth <= MAX_SELECTOR_DEPTH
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
    let compiled = CompiledSelector::parse(sel);
    selector_matches_compiled_depth(doc, id, &compiled, env, scope_root, 0)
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
    part: &CompiledPart,
    scope_root: Option<NodeId>,
) -> Option<NodeId> {
    if scope_root.is_some() && part.has_slotted {
        if let Some(slot_id) = doc.node(id).and_then(|n| n.assigned_slot) {
            return doc.node(slot_id).and_then(|n| n.parent);
        }
    }
    doc.node(id).and_then(|n| n.parent)
}

fn match_chain(
    doc: &Document,
    id: NodeId,
    parts: &[CompiledPart],
    idx: usize,
    env: &MediaEnv,
    scope_root: Option<NodeId>,
    depth: usize,
) -> bool {
    if depth > MAX_SELECTOR_DEPTH {
        return false;
    }
    let Some(part) = parts.get(idx) else { return false };
    if !match_atoms(doc, id, &part.atoms, env, scope_root, depth) {
        return false;
    }
    if idx == 0 {
        return true;
    }
    let prev = idx.saturating_sub(1);
    let Some(prev_part) = parts.get(prev) else { return false };
    match part.comb {
        '>' => {
            if scope_root == Some(id) { return false; }
            let Some(p) = parent_for_chain(doc, id, part, scope_root) else { return false };
            if scope_root == Some(p) && prev == 0 && prev_part.is_host {
                return shadow_host_for_scope(doc, p)
                    .is_some_and(|host| match_atoms(doc, host, &prev_part.atoms, env, Some(host), depth));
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
            let mut cur = parent_for_chain(doc, id, part, scope_root);
            while let Some(p) = cur {
                if scope_root == Some(p) && prev == 0 && prev_part.is_host {
                    if shadow_host_for_scope(doc, p)
                        .is_some_and(|host| match_atoms(doc, host, &prev_part.atoms, env, Some(host), depth))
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

fn match_attr(doc: &Document, id: NodeId, expr: &AttrExpr) -> bool {
    let Some(actual) = doc.get_attr(id, &expr.key) else { return false };
    if expr.op == 0 {
        return true;
    }
    if expr.ci {
        let a_low = actual.to_ascii_lowercase();
        return match_attr_op(expr.op, &a_low, &expr.val);
    }
    match_attr_op(expr.op, actual, &expr.val)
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

fn match_atoms(
    doc: &Document,
    id: NodeId,
    atoms: &[SimpleAtom],
    env: &MediaEnv,
    scope_root: Option<NodeId>,
    depth: usize,
) -> bool {
    let Some(el) = doc.element(id) else { return false };
    for atom in atoms {
        let ok = match atom {
            SimpleAtom::Id(w) => el.id == w.as_str(),
            SimpleAtom::Class(w) => el.classes.iter().any(|c| c == w),
            SimpleAtom::Tag(t) => el.tag.eq_ignore_ascii_case(t),
            SimpleAtom::Attr(expr) => match_attr(doc, id, expr),
            SimpleAtom::Pseudo(sp) => match_simple_pseudo(doc, id, el.tag.as_str(), *sp, env, scope_root),
            SimpleAtom::PseudoFn(pf) => match_pseudo_fn(doc, id, pf, env, scope_root, depth),
        };
        if !ok {
            return false;
        }
    }
    true
}

fn match_has_branches(
    doc: &Document,
    id: NodeId,
    branches: &[HasBranch],
    env: &MediaEnv,
    scope_root: Option<NodeId>,
    depth: usize,
) -> bool {
    let next_d = depth.saturating_add(1);
    for br in branches {
        match br.rel {
            HasRel::Child => {
                if let Some(node) = doc.node(id) {
                    if node.children.iter().any(|&c| {
                        doc.element(c).is_some()
                            && selector_matches_compiled_depth(doc, c, &br.sel, env, scope_root, next_d)
                    }) {
                        return true;
                    }
                }
            }
            HasRel::NextSibling | HasRel::LaterSibling => {
                let only_next = br.rel == HasRel::NextSibling;
                if let Some(p) = doc.node(id).and_then(|n| n.parent).and_then(|pid| doc.node(pid)) {
                    let mut after = false;
                    for &c in &p.children {
                        if c == id { after = true; continue; }
                        if after && doc.element(c).is_some() {
                            if selector_matches_compiled_depth(doc, c, &br.sel, env, scope_root, next_d) {
                                return true;
                            }
                            if only_next { break; }
                        }
                    }
                }
            }
            HasRel::Descendant => {
                let Some(node) = doc.node(id) else { continue };
                if node.children.is_empty() { continue; }
                let mut queue: VecDeque<NodeId> = node.children.iter().copied().collect();
                let mut visited: usize = 0;
                while let Some(cid) = queue.pop_front() {
                    visited = visited.saturating_add(1);
                    if visited > MAX_HAS_VISITED { break; }
                    if doc.element(cid).is_some()
                        && selector_matches_compiled_depth(doc, cid, &br.sel, env, scope_root, next_d)
                    {
                        return true;
                    }
                    if let Some(cn) = doc.node(cid) {
                        if !cn.children.is_empty() {
                            queue.extend(cn.children.iter().copied());
                        }
                    }
                }
            }
        }
    }
    false
}

fn match_pseudo_fn(
    doc: &Document,
    id: NodeId,
    pf: &PseudoFn,
    env: &MediaEnv,
    scope_root: Option<NodeId>,
    depth: usize,
) -> bool {
    let next_d = depth.saturating_add(1);
    match pf {
        PseudoFn::DepthExceeded => false,
        PseudoFn::Slotted(atoms) => {
            if depth >= MAX_SELECTOR_DEPTH { return false; }
            let Some(slot_id) = doc.node(id).and_then(|n| n.assigned_slot) else {
                return false;
            };
            if let Some(sr) = scope_root {
                if shadow_root_ancestor(doc, slot_id) != Some(sr) {
                    return false;
                }
            }
            match_atoms(doc, id, atoms, env, None, next_d)
        }
        PseudoFn::Host(atoms) => {
            depth < MAX_SELECTOR_DEPTH
                && scope_root == Some(id)
                && match_atoms(doc, id, atoms, env, None, next_d)
        }
        PseudoFn::Is(branches) | PseudoFn::Where(branches) => {
            depth < MAX_SELECTOR_DEPTH
                && branches.iter().any(|sub| {
                    selector_matches_compiled_depth(doc, id, sub, env, scope_root, next_d)
                })
        }
        PseudoFn::Not(branches) => {
            depth < MAX_SELECTOR_DEPTH
                && !branches.iter().any(|sub| {
                    selector_matches_compiled_depth(doc, id, sub, env, scope_root, next_d)
                })
        }
        PseudoFn::Has(branches) => {
            depth < MAX_SELECTOR_DEPTH && match_has_branches(doc, id, branches, env, scope_root, depth)
        }
        PseudoFn::NthChild(ab) => {
            sibling_pos(doc, id, None).is_some_and(|(idx, _)| match_an_plus_b(*ab, idx))
        }
    }
}

fn sibling_pos(doc: &Document, id: NodeId, tag_filter: Option<&str>) -> Option<(usize, usize)> {
    let p = doc.node(doc.node(id)?.parent?)?;
    let (mut pos, mut total) = (None, 0usize);
    for &c in &p.children {
        let matched = match tag_filter {
            None => doc.element(c).is_some(),
            Some(tag) => doc.element(c).is_some_and(|e| e.tag.eq_ignore_ascii_case(tag)),
        };
        if matched {
            total = total.saturating_add(1);
            if c == id {
                pos = Some(total);
            }
        }
    }
    pos.map(|idx| (idx, total))
}

fn match_simple_pseudo(
    doc: &Document,
    id: NodeId,
    tag: &str,
    sp: SimplePseudo,
    env: &MediaEnv,
    scope_root: Option<NodeId>,
) -> bool {
    let is_form = |t: &str| {
        matches!(t, "button" | "input" | "select" | "textarea" | "optgroup" | "option" | "fieldset")
    };
    match sp {
        SimplePseudo::Host => scope_root == Some(id),
        SimplePseudo::Root => doc.node(id).and_then(|n| n.parent) == Some(doc.root),
        SimplePseudo::Hover => env.hovered == Some(id),
        SimplePseudo::Focus => env.focused == Some(id),
        SimplePseudo::Checked => doc.element(id).is_some_and(|e| {
            e.attrs.iter().any(|a| a.name == "checked")
                || (e.tag == "option" && doc.get_attr(id, "selected").is_some())
        }),
        SimplePseudo::Disabled => is_form(tag) && doc.get_attr(id, "disabled").is_some(),
        SimplePseudo::Enabled => is_form(tag) && doc.get_attr(id, "disabled").is_none(),
        SimplePseudo::Empty => doc.node(id).is_some_and(|n| {
            n.children.iter().all(|&c| match doc.node(c).map(|cn| &cn.kind) {
                Some(NodeKind::Comment(_)) => true,
                Some(NodeKind::Text(t)) => t.is_empty(),
                _ => false,
            })
        }),
        SimplePseudo::PopoverOpen => doc.get_attr(id, "popover-open").is_some(),
        SimplePseudo::Defined => match_defined_pseudo(doc, id),
        SimplePseudo::Link => matches!(tag, "a" | "area") && doc.get_attr(id, "href").is_some(),
        SimplePseudo::FirstChild => sibling_pos(doc, id, None).is_some_and(|(i, _)| i == 1),
        SimplePseudo::LastChild => sibling_pos(doc, id, None).is_some_and(|(i, t)| i == t),
        SimplePseudo::OnlyChild => sibling_pos(doc, id, None).is_some_and(|(i, t)| i == 1 && t == 1),
        SimplePseudo::FirstOfType => sibling_pos(doc, id, Some(tag)).is_some_and(|(i, _)| i == 1),
        SimplePseudo::LastOfType => sibling_pos(doc, id, Some(tag)).is_some_and(|(i, t)| i == t),
        SimplePseudo::Unknown => false,
    }
}

fn match_defined_pseudo(doc: &Document, elem_id: usize) -> bool {
    let Some(el) = doc.element(elem_id) else {
        return false;
    };
    let tag = el.tag.to_ascii_lowercase();
    if crate::html_dom::dom_shadow::CustomElementRegistry::is_valid_name(&tag) {
        return doc.get_custom_element(&tag).is_some();
    }
    if let Some(is_attr) = doc.get_attr(elem_id, "is") {
        let is_low = is_attr.to_ascii_lowercase();
        if crate::html_dom::dom_shadow::CustomElementRegistry::is_valid_name(&is_low) {
            return doc.get_custom_element(&is_low).is_some();
        }
    }
    true
}

fn match_an_plus_b(ab: Option<(isize, isize)>, idx: usize) -> bool {
    let Some((a, b)) = ab else { return false };
    let Ok(idx_i) = isize::try_from(idx) else { return false };
    if a == 0 {
        return idx_i == b;
    }
    let diff = idx_i.wrapping_sub(b);
    diff.checked_rem(a) == Some(0) && diff.checked_div(a).is_some_and(|q| q >= 0)
}
