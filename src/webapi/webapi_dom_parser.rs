//! WHATWG `DOMParser` (`text/html` + XML 1.0) and DOM position / adjacent insertion.

use crate::constants::vm_sentinels::MAX_DOM_NODES;
use crate::constants::webapi::{KEY_KIND, KEY_WEB_ATTRS};
use crate::dom::dom_arena::{
    build_parsererror_tree, parse_subdoc_from_tree, parse_xml_strict, parsed_tree_from_html_doc,
};
use crate::html_dom::{Document, NodeKind};
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

use super::webapi_dom_nodes::{
    detach_from_parent, init_char_data_comment, init_char_data_text, init_web_kind,
    is_detached_elem_node, read_child_nodes, sync_detached_parent_links,
};
use super::webapi_events::{alloc_web_obj, get_obj_str_prop};
use super::webapi_headers_usp::write_kv_entries;
use super::webapi_platform::set_own_prop_slot;

/// WHATWG `DOMParser.prototype.parseFromString(str, type)` entry point.
pub(super) fn call_dom_parser_method(
    vm: &mut RegVm,
    _recv: JsWord,
    _oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if name != "parseFromString" {
        return Err(JsTrap::TypeError(format!("unknown DOMParser.{name}")));
    }
    let raw = match args.first().copied() {
        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
        None => String::new(),
    };
    let mime = match args.get(1).copied().filter(|&w| !w.is_nullish()) {
        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?.trim().to_ascii_lowercase(),
        None => "text/html".to_string(),
    };
    let is_xml = matches!(
        mime.as_str(),
        "text/xml" | "application/xml" | "application/xhtml+xml" | "image/svg+xml"
    );
    if !is_xml && mime != "text/html" {
        return Err(JsTrap::TypeError(format!("unsupported DOMParser type: {mime}")));
    }
    let tree = if is_xml {
        match parse_xml_strict(&raw) {
            Ok(ok) => ok,
            Err(err) => build_parsererror_tree(err),
        }
    } else {
        let parsed = crate::parse_html5(&raw);
        parsed_tree_from_html_doc(&parsed)
    };
    let sub_id = vm.with_doc_mut(doc, |_vm, d| {
        parse_subdoc_from_tree(d, &tree, is_xml).ok_or(JsTrap::HeapLimitExceeded)
    })?;
    let ct_w = vm.alloc_str(mime);
    let ready_w = vm.alloc_str("complete".to_string());
    let eid = sub_id as u32;
    vm.set_elem_expando_by_name(eid, "contentType", ct_w)?;
    vm.set_elem_expando_by_name(eid, "readyState", ready_w)?;
    Ok(JsWord::from_elem_id(eid))
}

#[derive(Clone, Copy)]
enum AdjPos {
    BeforeBegin,
    AfterBegin,
    BeforeEnd,
    AfterEnd,
}

fn parse_adj_pos(vm: &mut RegVm, method: &str, raw: &str) -> Result<AdjPos, JsTrap> {
    match raw.to_ascii_lowercase().as_str() {
        "beforebegin" => Ok(AdjPos::BeforeBegin),
        "afterbegin" => Ok(AdjPos::AfterBegin),
        "beforeend" => Ok(AdjPos::BeforeEnd),
        "afterend" => Ok(AdjPos::AfterEnd),
        _ => Err(super::webapi_media::throw_dom_exception(
            vm,
            "SyntaxError",
            format!("Invalid position '{raw}' for {method}"),
        )),
    }
}

fn collect_ancestor_chain(start: u64, mut parent_of: impl FnMut(u64) -> Option<u64>) -> Vec<u64> {
    let mut out = Vec::new();
    let mut cur = Some(start);
    for _ in 0..crate::dom::dom_shadow::MAX_DOM_DEPTH {
        let Some(id) = cur else { break };
        out.push(id);
        cur = parent_of(id).filter(|pid| !out.contains(pid));
    }
    out.reverse();
    out
}

fn compare_ancestor_chains(
    chain_a: &[u64],
    chain_b: &[u64],
    other_before_self: impl FnOnce(u64, u64, u64) -> bool,
) -> i32 {
    if chain_a.first() != chain_b.first() {
        let a_id = chain_a.last().copied().unwrap_or(0);
        let b_id = chain_b.last().copied().unwrap_or(0);
        return 1 | 32 | if b_id < a_id { 2 } else { 4 };
    }
    let mut k = 0usize;
    let common = chain_a.len().min(chain_b.len());
    while k < common && chain_a[k] == chain_b[k] {
        k += 1;
    }
    if k == chain_a.len() {
        return 16 | 4;
    }
    if k == chain_b.len() {
        return 8 | 2;
    }
    let lca = chain_a[k - 1];
    if other_before_self(lca, chain_a[k], chain_b[k]) {
        2
    } else {
        4
    }
}

fn resolve_live_node_id(d: &Document, w: JsWord) -> Option<usize> {
    if let Some(eid) = w.as_elem_id() {
        let id = eid as usize;
        return d.node(id).map(|_| id);
    }
    if w.as_host() == Some(HostBuiltin::Document) {
        return Some(d.root);
    }
    None
}

fn is_detached_node_word(vm: &RegVm, w: JsWord) -> bool {
    let Some(oid) = w.as_obj_id() else { return false };
    vm.get_obj_prop_by_name(oid, "nodeType").is_some()
        || get_obj_str_prop(vm, oid, KEY_KIND).is_some()
}

pub(crate) fn compare_live_doc_pos_ids(
    vm: &RegVm,
    self_id: usize,
    other_w: JsWord,
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let d = doc.unwrap_or(&vm.detached_dom);
    if let Some(other_id) = resolve_live_node_id(d, other_w) {
        if self_id == other_id {
            return Ok(JsWord::from_int(0));
        }
        let mut live_parent = |id: u64| {
            d.node(id as usize).and_then(|n| n.parent).map(|p| p as u64)
        };
        let ca = collect_ancestor_chain(self_id as u64, &mut live_parent);
        let cb = collect_ancestor_chain(other_id as u64, &mut live_parent);
        let mask = compare_ancestor_chains(&ca, &cb, |lca, sa, sb| {
            let kids = d.node(lca as usize).map(|n| &n.children);
            let pa = kids.and_then(|c| c.iter().position(|&x| x == sa as usize));
            let pb = kids.and_then(|c| c.iter().position(|&x| x == sb as usize));
            matches!((pa, pb), (Some(ia), Some(ib)) if ib < ia)
        });
        return Ok(JsWord::from_int(mask));
    }
    if is_detached_node_word(vm, other_w) {
        return Ok(JsWord::from_int(1 | 32 | 4));
    }
    Err(JsTrap::TypeError(
        "compareDocumentPosition requires a Node".to_string(),
    ))
}

pub(super) fn compare_host_doc_pos(
    vm: &RegVm,
    args: &[JsWord],
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let root = doc.unwrap_or(&vm.detached_dom).root;
    let other = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    compare_live_doc_pos_ids(vm, root, other, doc)
}

pub(super) fn compare_detached_doc_pos(
    vm: &RegVm,
    recv: JsWord,
    oid: u32,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    let other = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    if other == recv {
        return Ok(JsWord::from_int(0));
    }
    if other.as_elem_id().is_some() || other.as_host() == Some(HostBuiltin::Document) {
        return Ok(JsWord::from_int(1 | 32 | 2));
    }
    let Some(other_oid) = other.as_obj_id().filter(|_| is_detached_node_word(vm, other)) else {
        return Err(JsTrap::TypeError(
            "compareDocumentPosition requires a Node".to_string(),
        ));
    };
    let mut det_parent = |id: u64| {
        vm.get_obj_prop_by_name(id as u32, "parentNode")
            .and_then(|w| w.as_obj_id())
            .map(u64::from)
    };
    let ca = collect_ancestor_chain(u64::from(oid), &mut det_parent);
    let cb = collect_ancestor_chain(u64::from(other_oid), &mut det_parent);
    let mask = compare_ancestor_chains(&ca, &cb, |lca, sa, sb| {
        let kids = read_child_nodes(vm, lca as u32);
        let pa = kids.iter().position(|w| w.as_obj_id() == Some(sa as u32));
        let pb = kids.iter().position(|w| w.as_obj_id() == Some(sb as u32));
        matches!((pa, pb), (Some(ia), Some(ib)) if ib < ia)
    });
    Ok(JsWord::from_int(mask))
}

fn live_adj_parent_before(
    d: &Document,
    id: usize,
    pos: AdjPos,
) -> Option<(usize, Option<usize>)> {
    match pos {
        AdjPos::BeforeBegin => d.node(id).and_then(|n| n.parent).map(|p| (p, Some(id))),
        AdjPos::AfterBegin => Some((id, d.node(id).and_then(|n| n.children.first().copied()))),
        AdjPos::BeforeEnd => Some((id, None)),
        AdjPos::AfterEnd => {
            let p = d.node(id).and_then(|n| n.parent)?;
            let next = d.node(p).and_then(|pn| {
                pn.children
                    .iter()
                    .position(|&c| c == id)
                    .and_then(|i| pn.children.get(i + 1).copied())
            });
            Some((p, next))
        }
    }
}

pub(crate) fn try_call_elem_nav_or_adjacent(
    vm: &mut RegVm,
    _recv: JsWord,
    eid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    if name == "compareDocumentPosition" {
        let other = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        let res = compare_live_doc_pos_ids(vm, eid as usize, other, doc.as_deref())?;
        return Ok(Some(res));
    }
    let pos_raw = match args.first().copied() {
        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
        None => String::new(),
    };
    let pos = parse_adj_pos(vm, name, &pos_raw)?;
    let id = eid as usize;
    if name == "insertAdjacentElement" {
        let elem_w = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
        let child_id = elem_w
            .as_elem_id()
            .filter(|&cid| {
                doc.as_deref()
                    .unwrap_or(&vm.detached_dom)
                    .element(cid as usize)
                    .is_some()
            })
            .ok_or_else(|| {
                JsTrap::TypeError("insertAdjacentElement requires an Element".to_string())
            })? as usize;
        let (out, need_ce) = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
            let Some((parent_id, before_id)) = live_adj_parent_before(d, id, pos) else {
                return Ok((JsWord::NULL, false));
            };
            let _ = d.insert_before(parent_id, child_id, before_id)?;
            Ok((elem_w, !d.custom_elements.is_empty()))
        })?;
        if need_ce {
            let _ = super::reg_webapi::flush_ce_reactions_opt(vm, doc)?;
        }
        return Ok(Some(out));
    }
    let text = match args.get(1).copied() {
        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
        None => String::new(),
    };
    let is_html = name == "insertAdjacentHTML";
    let no_parent = doc
        .as_deref()
        .unwrap_or(&vm.detached_dom)
        .node(id)
        .and_then(|n| n.parent)
        .is_none();
    if matches!(pos, AdjPos::BeforeBegin | AdjPos::AfterEnd) && no_parent {
        return Err(super::webapi_media::throw_dom_exception(
            vm,
            "NoModificationAllowedError",
            format!("{name} target has no parent node"),
        ));
    }
    let need_ce = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
        if d.nodes.len().saturating_add(1) >= MAX_DOM_NODES {
            return Err(JsTrap::HeapLimitExceeded);
        }
        let Some((parent_id, before_id)) = live_adj_parent_before(d, id, pos) else {
            return Ok(false);
        };
        if is_html {
            let frag = d.create_document_fragment();
            if !text.is_empty() {
                let _ = d.set_inner_html(frag, &text)?;
            }
            let _ = d.insert_before(parent_id, frag, before_id)?;
        } else {
            let tid = d.create_text(&text);
            let _ = d.insert_before(parent_id, tid, before_id)?;
        }
        Ok(!d.custom_elements.is_empty())
    })?;
    if need_ce {
        let _ = super::reg_webapi::flush_ce_reactions_opt(vm, doc)?;
    }
    Ok(Some(JsWord::UNDEFINED))
}

fn parsed_node_to_detached(
    vm: &mut RegVm,
    parsed: &Document,
    nid: usize,
    depth: usize,
) -> Result<Option<JsWord>, JsTrap> {
    if depth >= 64 {
        return Ok(None);
    }
    let Some(node) = parsed.node(nid) else {
        return Ok(None);
    };
    match &node.kind {
        NodeKind::Text(t) => {
            let w = alloc_web_obj(vm, "Text", "Text")?;
            let tw = vm.alloc_str(t.clone());
            let _ = init_char_data_text(vm, w, &[tw], None)?;
            Ok(Some(w))
        }
        NodeKind::Comment(c) => {
            let w = alloc_web_obj(vm, "Comment", "Comment")?;
            let cw = vm.alloc_str(c.clone());
            let _ = init_char_data_comment(vm, w, &[cw], None)?;
            Ok(Some(w))
        }
        NodeKind::Element(e) => {
            let w = alloc_web_obj(vm, "HTMLElement", "HTMLElement")?;
            let _ = init_web_kind(vm, w, "HTMLElement")?;
            let tag_up = vm.alloc_str(e.tag.to_ascii_uppercase());
            set_own_prop_slot(vm, w, "tagName", tag_up)?;
            set_own_prop_slot(vm, w, "nodeName", tag_up)?;
            let pairs: Vec<(String, String)> =
                e.attrs.iter().map(|a| (a.name.clone(), a.value.clone())).collect();
            if let Some(oid) = w.as_obj_id() {
                write_kv_entries(vm, w, oid, KEY_WEB_ATTRS, &pairs, true)?;
            }
            let mut kids = Vec::new();
            for &cid in &node.children {
                if let Some(cw) = parsed_node_to_detached(vm, parsed, cid, depth + 1)? {
                    kids.push(cw);
                }
            }
            if !kids.is_empty() {
                sync_detached_parent_links(vm, w, kids)?;
            }
            Ok(Some(w))
        }
        NodeKind::Document => Ok(None),
    }
}

pub(super) fn call_detached_insert_adjacent(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    let pos_raw = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    let pos = parse_adj_pos(vm, name, &pos_raw)?;
    let (target_parent, is_after, is_before_or_after_end) = match pos {
        AdjPos::BeforeBegin => (
            vm.get_obj_prop_by_name(oid, "parentNode").unwrap_or(JsWord::NULL),
            false,
            true,
        ),
        AdjPos::AfterBegin => (recv, false, false),
        AdjPos::BeforeEnd => (recv, true, false),
        AdjPos::AfterEnd => (
            vm.get_obj_prop_by_name(oid, "parentNode").unwrap_or(JsWord::NULL),
            true,
            true,
        ),
    };
    let Some(poid) = target_parent.as_obj_id() else {
        if name == "insertAdjacentElement" {
            return Ok(JsWord::NULL);
        }
        return Err(super::webapi_media::throw_dom_exception(
            vm,
            "NoModificationAllowedError",
            format!("{name} target has no parent node"),
        ));
    };
    let (inserted, ret_val) = if name == "insertAdjacentElement" {
        let el = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
        if !is_detached_elem_node(vm, el) {
            return Err(JsTrap::TypeError(
                "insertAdjacentElement requires an Element".to_string(),
            ));
        }
        (vec![el], el)
    } else if name == "insertAdjacentText" {
        let tw = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
        let s = if tw == JsWord::UNDEFINED {
            String::new()
        } else {
            vm.format_word(tw)
        };
        let txt = alloc_web_obj(vm, "Text", "Text")?;
        let sw = vm.alloc_str(s);
        let _ = init_char_data_text(vm, txt, &[sw], None)?;
        (vec![txt], JsWord::UNDEFINED)
    } else {
        let hw = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
        let html = if hw == JsWord::UNDEFINED {
            String::new()
        } else {
            vm.format_word(hw)
        };
        let parsed = crate::html5_tree::parse_html5_fragment(&html);
        let root_kids = parsed
            .node(parsed.root)
            .map(|n| n.children.clone())
            .unwrap_or_default();
        let mut nodes = Vec::with_capacity(root_kids.len());
        for cid in root_kids {
            if let Some(nw) = parsed_node_to_detached(vm, &parsed, cid, 0)? {
                nodes.push(nw);
            }
        }
        (nodes, JsWord::UNDEFINED)
    };
    for &n in &inserted {
        if n != recv {
            detach_from_parent(vm, n)?;
        }
    }
    let mut kids = read_child_nodes(vm, poid);
    kids.retain(|w| !inserted.contains(w));
    let idx = if is_before_or_after_end {
        let pos_self = kids.iter().position(|&w| w == recv).unwrap_or(kids.len());
        if is_after { pos_self + 1 } else { pos_self }
    } else if is_after {
        kids.len()
    } else {
        0
    };
    let at = idx.min(kids.len());
    kids.splice(at..at, inserted);
    sync_detached_parent_links(vm, target_parent, kids)?;
    Ok(ret_val)
}
