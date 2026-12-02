//! Detached JS-DOM CSS selector (`querySelector`, `matches`, `closest`) and DOM queries.

use crate::constants::webapi::KEY_WEB_ATTRS;
use super::webapi_events::get_obj_str_prop;
use super::webapi_headers_usp::read_kv_entries;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

const MAX_XML_NODES: usize = 16_384;
const MAX_XML_DEPTH: usize = 256;

enum Combinator {
    Descendant,
    Child,
    Adjacent,
    Sibling,
}

fn parse_selector_chain(group: &str) -> Vec<(Option<Combinator>, String)> {
    let bytes = group.as_bytes();
    let mut parts = Vec::new();
    let mut i: usize = 0;
    let mut pending_comb: Option<Combinator> = None;
    let mut quote: Option<u8> = None;
    let mut bracket: usize = 0;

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
            } else if bracket == 0 && (b.is_ascii_whitespace() || matches!(b, b'>' | b'+' | b'~')) {
                break;
            }
            i = i.saturating_add(1);
        }
        let tok = group[start..i].trim();
        if !tok.is_empty() {
            let c = if parts.is_empty() {
                None
            } else {
                pending_comb.or(Some(Combinator::Descendant))
            };
            parts.push((c, tok.to_string()));
            pending_comb = None;
        }
    }
    parts
}

fn split_top_selector_groups(selector: &str) -> Vec<Vec<(Option<Combinator>, String)>> {
    let mut groups = Vec::new();
    let bytes = selector.as_bytes();
    let mut start: usize = 0;
    let mut i: usize = 0;
    let mut bracket: usize = 0;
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
        } else if b == b',' && bracket == 0 {
            let chain = parse_selector_chain(&selector[start..i]);
            if !chain.is_empty() {
                groups.push(chain);
            }
            start = i + 1;
        }
        i = i.saturating_add(1);
    }
    let tail = parse_selector_chain(&selector[start..]);
    if !tail.is_empty() {
        groups.push(tail);
    }
    groups
}

fn lookup_js_elem_attr(vm: &RegVm, oid: u32, name: &str) -> Option<String> {
    let attrs = read_kv_entries(vm, oid, KEY_WEB_ATTRS);
    if let Some((_, v)) = attrs.into_iter().find(|(k, _)| k.eq_ignore_ascii_case(name)) {
        return Some(v);
    }
    if name.eq_ignore_ascii_case("id") {
        let id = get_obj_str_prop(vm, oid, "id").unwrap_or_default();
        if !id.is_empty() {
            return Some(id);
        }
    }
    if name.eq_ignore_ascii_case("class") {
        let cls = get_obj_str_prop(vm, oid, "className").unwrap_or_default();
        if !cls.is_empty() {
            return Some(cls);
        }
    }
    None
}

fn match_js_attr(vm: &RegVm, oid: u32, inside: &str) -> bool {
    let s = inside.trim();
    if s.is_empty() {
        return false;
    }
    let bytes = s.as_bytes();
    let mut i: usize = 0;
    while i < bytes.len()
        && !bytes[i].is_ascii_whitespace()
        && !matches!(bytes[i], b'=' | b'~' | b'|' | b'^' | b'$' | b'*')
    {
        i = i.saturating_add(1);
    }
    let attr_name = s[..i].trim();
    let Some(actual) = lookup_js_elem_attr(vm, oid, attr_name) else {
        return false;
    };
    let rest = s[i..].trim_start();
    if rest.is_empty() {
        return true;
    }
    let (op, raw_val) = if let Some(r) = rest.strip_prefix('=') {
        ("=", r.trim())
    } else if let Some(p) = rest
        .get(..2)
        .filter(|p| matches!(*p, "*=" | "^=" | "$=" | "~=" | "|="))
    {
        (p, rest[2..].trim())
    } else {
        return false;
    };
    let (want, ci) = if let Some(q) = raw_val.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        let Some(end) = raw_val[1..].find(q) else { return false };
        let flag = raw_val[1 + end + 1..].trim();
        (&raw_val[1..1 + end], flag.eq_ignore_ascii_case("i"))
    } else {
        let mut parts = raw_val.split_whitespace();
        let v = parts.next().unwrap_or("");
        let f = parts.next().unwrap_or("");
        (v, f.eq_ignore_ascii_case("i"))
    };
    let (a, w) = if ci {
        (actual.to_ascii_lowercase(), want.to_ascii_lowercase())
    } else {
        (actual, want.to_string())
    };
    match op {
        "=" => a == w,
        "*=" => !w.is_empty() && a.contains(&w),
        "^=" => !w.is_empty() && a.starts_with(&w),
        "$=" => !w.is_empty() && a.ends_with(&w),
        "~=" => !w.is_empty() && a.split_whitespace().any(|t| t == w),
        "|=" => a == w || a.strip_prefix(&w).is_some_and(|r| r.starts_with('-')),
        _ => false,
    }
}

fn is_js_element(vm: &RegVm, word: JsWord) -> bool {
    let Some(oid) = word.as_obj_id() else { return false };
    vm.get_obj_prop_by_name(oid, "nodeType").and_then(|w| w.as_int()) == Some(1)
}

fn match_js_simple(vm: &RegVm, node: JsWord, simple: &str, scope: JsWord) -> bool {
    let Some(oid) = node.as_obj_id() else { return false };
    if !is_js_element(vm, node) {
        return false;
    }
    let bytes = simple.as_bytes();
    let mut i: usize = 0;
    if !matches!(bytes.first().copied(), Some(b'#' | b'.' | b'[' | b':')) {
        if bytes.first().copied() == Some(b'*') {
            i = 1;
        } else {
            while i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b'[' | b':' | b'*') {
                i = i.saturating_add(1);
            }
            let want_tag = &simple[..i];
            let local = get_obj_str_prop(vm, oid, "localName")
                .or_else(|| get_obj_str_prop(vm, oid, "tagName"))
                .unwrap_or_default();
            if want_tag.is_empty() || !local.eq_ignore_ascii_case(want_tag) {
                return false;
            }
        }
    }
    while i < bytes.len() {
        match bytes[i] {
            b'#' => {
                let start = i + 1;
                i = start;
                while i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b'[' | b':') {
                    i = i.saturating_add(1);
                }
                let want = &simple[start..i];
                let got = get_obj_str_prop(vm, oid, "id").unwrap_or_default();
                if want.is_empty() || got != want {
                    return false;
                }
            }
            b'.' => {
                let start = i + 1;
                i = start;
                while i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b'[' | b':') {
                    i = i.saturating_add(1);
                }
                let want = &simple[start..i];
                let cls = get_obj_str_prop(vm, oid, "className").unwrap_or_default();
                if want.is_empty() || !cls.split_whitespace().any(|c| c == want) {
                    return false;
                }
            }
            b'[' => {
                let mut j = i + 1;
                let mut q: Option<u8> = None;
                while j < bytes.len() {
                    let b = bytes[j];
                    if let Some(qc) = q {
                        j = if b == b'\\' { j.saturating_add(2) } else { j.saturating_add(1) };
                        if b == qc {
                            q = None;
                        }
                        continue;
                    }
                    if b == b'"' || b == b'\'' {
                        q = Some(b);
                    } else if b == b']' {
                        break;
                    }
                    j = j.saturating_add(1);
                }
                if j >= bytes.len() || !match_js_attr(vm, oid, &simple[i + 1..j]) {
                    return false;
                }
                i = j + 1;
            }
            b':' => {
                let start = i + 1;
                i = start;
                while i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b'[' | b':') {
                    i = i.saturating_add(1);
                }
                let pseudo = &simple[start..i];
                match pseudo {
                    "root" => {
                        let parent = vm
                            .get_obj_prop_by_name(oid, "parentNode")
                            .unwrap_or(JsWord::NULL);
                        let p_is_doc = parent
                            .as_obj_id()
                            .and_then(|po| vm.get_obj_prop_by_name(po, "nodeType"))
                            .and_then(|w| w.as_int())
                            == Some(9);
                        if !parent.is_nullish() && !p_is_doc {
                            return false;
                        }
                    }
                    "scope" => {
                        if node != scope {
                            return false;
                        }
                    }
                    "first-child" => {
                        let prev = vm.get_obj_prop_by_name(oid, "previousElementSibling");
                        if prev.is_some_and(|w| !w.is_nullish()) {
                            return false;
                        }
                    }
                    "last-child" => {
                        let next = vm.get_obj_prop_by_name(oid, "nextElementSibling");
                        if next.is_some_and(|w| !w.is_nullish()) {
                            return false;
                        }
                    }
                    "empty" => {
                        let has = vm
                            .get_obj_prop_by_name(oid, "childNodes")
                            .and_then(|w| w.as_arr_id())
                            .and_then(|aid| vm.arrays.get(aid as usize))
                            .is_some_and(|a| !a.is_empty());
                        if has {
                            return false;
                        }
                    }
                    _ => return false,
                }
            }
            _ => return false,
        }
    }
    true
}

fn match_js_chain(
    vm: &RegVm,
    node: JsWord,
    chain: &[(Option<Combinator>, String)],
    idx: usize,
    scope: JsWord,
) -> bool {
    let Some((_, simple)) = chain.get(idx) else { return false };
    if !match_js_simple(vm, node, simple, scope) {
        return false;
    }
    if idx == 0 {
        return true;
    }
    let Some(ref comb) = chain[idx].0 else { return false };
    let Some(oid) = node.as_obj_id() else { return false };
    match comb {
        Combinator::Child => {
            let parent = vm.get_obj_prop_by_name(oid, "parentNode").unwrap_or(JsWord::NULL);
            let scope_oid = scope.as_obj_id().unwrap_or(u32::MAX);
            let valid_parent = parent
                .as_obj_id()
                .is_some_and(|po| is_js_element(vm, parent) || po == scope_oid);
            let target = if valid_parent { parent } else { JsWord::NULL };
            !target.is_nullish() && match_js_chain(vm, target, chain, idx - 1, scope)
        }
        Combinator::Descendant => {
            let mut cur = vm.get_obj_prop_by_name(oid, "parentNode").unwrap_or(JsWord::NULL);
            let mut hops: usize = 0;
            while let Some(coid) = cur.as_obj_id() {
                if is_js_element(vm, cur) && match_js_chain(vm, cur, chain, idx - 1, scope) {
                    return true;
                }
                hops = hops.saturating_add(1);
                if hops >= MAX_XML_DEPTH {
                    break;
                }
                cur = vm.get_obj_prop_by_name(coid, "parentNode").unwrap_or(JsWord::NULL);
            }
            false
        }
        Combinator::Adjacent => {
            let prev = vm
                .get_obj_prop_by_name(oid, "previousElementSibling")
                .unwrap_or(JsWord::NULL);
            !prev.is_nullish() && match_js_chain(vm, prev, chain, idx - 1, scope)
        }
        Combinator::Sibling => {
            let mut cur = vm
                .get_obj_prop_by_name(oid, "previousElementSibling")
                .unwrap_or(JsWord::NULL);
            let mut hops: usize = 0;
            while let Some(coid) = cur.as_obj_id() {
                if match_js_chain(vm, cur, chain, idx - 1, scope) {
                    return true;
                }
                hops = hops.saturating_add(1);
                if hops >= MAX_XML_NODES {
                    break;
                }
                cur = vm
                    .get_obj_prop_by_name(coid, "previousElementSibling")
                    .unwrap_or(JsWord::NULL);
            }
            false
        }
    }
}

fn collect_js_descendants(vm: &RegVm, root: JsWord, out: &mut Vec<JsWord>) {
    let Some(roid) = root.as_obj_id() else { return };
    let initial = vm
        .get_obj_prop_by_name(roid, "children")
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get(aid as usize))
        .cloned()
        .unwrap_or_default();
    let mut stack: Vec<JsWord> = initial.into_iter().rev().collect();
    while let Some(cur) = stack.pop() {
        if out.len() >= MAX_XML_NODES {
            break;
        }
        if is_js_element(vm, cur) {
            out.push(cur);
        }
        if let Some(coid) = cur.as_obj_id() {
            if let Some(kids) = vm
                .get_obj_prop_by_name(coid, "children")
                .and_then(|w| w.as_arr_id())
                .and_then(|aid| vm.arrays.get(aid as usize))
            {
                for &k in kids.iter().rev() {
                    stack.push(k);
                }
            }
        }
    }
}

fn resolve_scope_word(vm: &RegVm, root: JsWord) -> JsWord {
    let Some(roid) = root.as_obj_id() else { return root };
    let is_doc = vm.get_obj_prop_by_name(roid, "nodeType").and_then(|w| w.as_int()) == Some(9);
    if is_doc {
        vm.get_obj_prop_by_name(roid, "documentElement")
            .filter(|w| !w.is_nullish())
            .unwrap_or(root)
    } else {
        root
    }
}

/// Evaluates `querySelector` / `querySelectorAll` on a detached JS `Document`, `Element`,
/// or `DocumentFragment`.
pub(super) fn js_dom_query_selector(
    vm: &RegVm,
    root: JsWord,
    selector: &str,
    first_only: bool,
) -> Vec<JsWord> {
    let groups = split_top_selector_groups(selector);
    if groups.is_empty() {
        return Vec::new();
    }
    let scope = resolve_scope_word(vm, root);
    let mut candidates = Vec::new();
    collect_js_descendants(vm, root, &mut candidates);
    let mut out = Vec::new();
    for cand in candidates {
        let hit = groups
            .iter()
            .any(|g| match_js_chain(vm, cand, g, g.len().saturating_sub(1), scope));
        if hit {
            out.push(cand);
            if first_only {
                break;
            }
        }
    }
    out
}

/// Evaluates `Element.prototype.matches` / `closest` on a detached JS DOM element.
pub(super) fn js_dom_matches(vm: &RegVm, elem: JsWord, selector: &str) -> bool {
    let groups = split_top_selector_groups(selector);
    if groups.is_empty() || !is_js_element(vm, elem) {
        return false;
    }
    groups
        .iter()
        .any(|g| match_js_chain(vm, elem, g, g.len().saturating_sub(1), elem))
}

/// Evaluates `Element.prototype.closest` on a detached JS DOM element.
pub(super) fn js_dom_closest(vm: &RegVm, elem: JsWord, selector: &str) -> JsWord {
    let groups = split_top_selector_groups(selector);
    if groups.is_empty() {
        return JsWord::NULL;
    }
    let mut cur = elem;
    let mut hops: usize = 0;
    while let Some(oid) = cur.as_obj_id() {
        if is_js_element(vm, cur)
            && groups
                .iter()
                .any(|g| match_js_chain(vm, cur, g, g.len().saturating_sub(1), cur))
        {
            return cur;
        }
        hops = hops.saturating_add(1);
        if hops >= MAX_XML_DEPTH {
            break;
        }
        cur = vm.get_obj_prop_by_name(oid, "parentElement").unwrap_or(JsWord::NULL);
    }
    JsWord::NULL
}

/// Evaluates `getElementsByTagName`, `getElementsByClassName`, or `getElementById`
/// on detached JS DOM.
pub(super) fn js_dom_query_by_kind(
    vm: &RegVm,
    root: JsWord,
    kind: &str,
    arg: &str,
) -> Vec<JsWord> {
    let mut candidates = Vec::new();
    collect_js_descendants(vm, root, &mut candidates);
    match kind {
        "tag" => {
            let t = arg.trim();
            candidates
                .into_iter()
                .filter(|&w| {
                    t == "*"
                        || w.as_obj_id()
                            .and_then(|oid| get_obj_str_prop(vm, oid, "localName"))
                            .is_some_and(|ln| ln.eq_ignore_ascii_case(t))
                })
                .collect()
        }
        "class" => {
            let want: Vec<&str> = arg.split_whitespace().collect();
            if want.is_empty() {
                return Vec::new();
            }
            candidates
                .into_iter()
                .filter(|&w| {
                    w.as_obj_id()
                        .and_then(|oid| get_obj_str_prop(vm, oid, "className"))
                        .is_some_and(|cls| {
                            want.iter()
                                .all(|c| cls.split_whitespace().any(|x| x == *c))
                        })
                })
                .collect()
        }
        "id" => {
            if arg.is_empty() {
                return Vec::new();
            }
            candidates
                .into_iter()
                .find(|&w| {
                    w.as_obj_id()
                        .and_then(|oid| get_obj_str_prop(vm, oid, "id"))
                        .is_some_and(|id| id == arg)
                })
                .into_iter()
                .collect()
        }
        _ => Vec::new(),
    }
}

/// Shared JS-DOM selector/traversal method dispatcher for detached `Document`, `Element`,
/// and `DocumentFragment`.
pub(super) fn try_js_dom_query_method(
    vm: &mut RegVm,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
) -> Result<Option<JsWord>, JsTrap> {
    let arg = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    match name {
        "querySelector" => Ok(Some(
            js_dom_query_selector(vm, recv, &arg, true)
                .into_iter()
                .next()
                .unwrap_or(JsWord::NULL),
        )),
        "querySelectorAll" => Ok(Some(vm.alloc_arr(js_dom_query_selector(
            vm, recv, &arg, false,
        ))?)),
        "getElementsByTagName" => Ok(Some(vm.alloc_arr(js_dom_query_by_kind(
            vm, recv, "tag", &arg,
        ))?)),
        "getElementsByClassName" => Ok(Some(vm.alloc_arr(js_dom_query_by_kind(
            vm, recv, "class", &arg,
        ))?)),
        "getElementById" => Ok(Some(
            js_dom_query_by_kind(vm, recv, "id", &arg)
                .into_iter()
                .next()
                .unwrap_or(JsWord::NULL),
        )),
        "matches" => Ok(Some(JsWord::from_bool(js_dom_matches(vm, recv, &arg)))),
        "closest" => Ok(Some(js_dom_closest(vm, recv, &arg))),
        _ => Ok(None),
    }
}
