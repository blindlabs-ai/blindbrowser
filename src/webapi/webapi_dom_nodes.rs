//! Detached/inert DOM `Node`, `Element`, `Text`, and `Comment` WebAPI instances.

use crate::constants::vm_sentinels::MAX_DOM_NODES;
use crate::constants::webapi::{KEY_ABORT_LISTENERS, KEY_KIND, KEY_WEB_ATTRS, RECT_KEYS};
use crate::reg_intrinsics_std::apply_char_data_method;
use super::webapi_events::{alloc_web_obj, class_id_by_name, get_obj_str_prop};
use super::webapi_headers_usp::{read_kv_entries, write_kv_entries};
use super::webapi_platform::{
    init_tagged_obj, init_tagged_props, set_obj_props, set_own_prop_slot, set_uniform_prop,
};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

fn init_dom_node_fields(vm: &mut RegVm, inst: JsWord, kind: &str) -> Result<(), JsTrap> {
    let child_nodes = super::webapi_dom_idl_ext::make_node_list(vm, Vec::new())?;
    init_tagged_props(
        vm,
        inst,
        kind,
        &[
            ("parentNode", JsWord::NULL),
            ("parentElement", JsWord::NULL),
            ("previousSibling", JsWord::NULL),
            ("nextSibling", JsWord::NULL),
            ("firstChild", JsWord::NULL),
            ("lastChild", JsWord::NULL),
            ("ownerDocument", JsWord::from_host(HostBuiltin::Document)),
            ("isConnected", JsWord::FALSE),
            ("childNodes", child_nodes),
        ],
    )?;
    Ok(())
}

pub(super) fn init_web_kind(vm: &mut RegVm, inst: JsWord, kind: &str) -> Result<JsWord, JsTrap> {
    if matches!(kind, "EventTarget") {
        return init_tagged_obj(vm, inst, kind);
    }
    init_dom_node_fields(vm, inst, kind)?;
    let children = super::webapi_dom_idl_ext::make_html_collection(vm, Vec::new())?;
    let empty_w = vm.alloc_str(String::new());
    set_own_prop_slot(vm, inst, "textContent", empty_w)?;
    if matches!(kind, "DocumentFragment" | "ShadowRoot") {
        let frag_name = vm.alloc_str("#document-fragment".to_string());
        return set_obj_props(
            vm,
            inst,
            &[
                ("nodeName", frag_name),
                ("nodeType", JsWord::from_int(11)),
                ("children", children),
            ],
        );
    }
    if matches!(
        kind,
        "Element" | "HTMLElement" | "HTMLAnchorElement" | "HTMLAreaElement"
    ) {
        let div_w = vm.alloc_str("DIV".to_string());
        let st = alloc_web_obj(vm, "CSSStyleDeclaration", "CSSStyleDeclaration")?;
        let ds = vm.alloc_obj(class_id_by_name(vm, "DOMStringMap"))?;
        set_obj_props(
            vm,
            inst,
            &[
                ("nodeType", JsWord::from_int(1)),
                ("tagName", div_w),
                ("nodeName", div_w),
                ("children", children),
                ("innerHTML", empty_w),
                ("id", empty_w),
                ("className", empty_w),
                ("style", st),
                ("dataset", ds),
            ],
        )
    } else {
        set_obj_props(vm, inst, &[("nodeType", JsWord::from_int(1))])
    }
}

pub(super) fn init_char_data_common(
    vm: &mut RegVm,
    inst: JsWord,
    kind: &str,
    node_name: &str,
    node_type: i32,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    let data = args
        .first()
        .copied()
        .filter(|&w| w != JsWord::UNDEFINED)
        .map(|w| vm.format_word(w))
        .unwrap_or_default();
    let len = data.encode_utf16().count() as i32;
    let dw = vm.alloc_str(data);
    let nm = vm.alloc_str(node_name.to_string());
    init_dom_node_fields(vm, inst, kind)?;
    set_obj_props(
        vm,
        inst,
        &[
            ("nodeType", JsWord::from_int(node_type)),
            ("nodeName", nm),
            ("data", dw),
            ("nodeValue", dw),
            ("textContent", dw),
            ("length", JsWord::from_int(len)),
        ],
    )
}

pub(super) fn init_doc_fragment(
    vm: &mut RegVm,
    _inst: JsWord,
    _args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    vm.with_doc_mut(doc, |_vm, d| {
        if d.nodes.len() >= MAX_DOM_NODES {
            return Err(JsTrap::HeapLimitExceeded);
        }
        Ok(JsWord::from_elem_id(d.create_document_fragment() as u32))
    })
}

pub(super) fn init_audio_obj(
    vm: &mut RegVm,
    _inst: JsWord,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let raw_src = match args.first().copied().filter(|&w| !w.is_nullish()) {
        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
        None => String::new(),
    };
    let trimmed_src = raw_src.trim();
    let resolved_src = if trimmed_src.is_empty() {
        String::new()
    } else if trimmed_src.starts_with("blob:") {
        trimmed_src.to_string()
    } else {
        crate::reg_intrinsics_std::resolve_page_url(&vm.page_url, trimmed_src)
    };
    let eid = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
        if d.nodes.len() >= MAX_DOM_NODES {
            return Err(JsTrap::HeapLimitExceeded);
        }
        let id = d.create_element("audio");
        if !resolved_src.is_empty() {
            let _ = d.set_attr(id, "src", &resolved_src);
        }
        Ok(id as u32)
    })?;
    super::webapi_media::attach_media_source_to_url(vm, &resolved_src, doc)?;
    Ok(JsWord::from_elem_id(eid))
}

fn init_char_data_arena(
    vm: &mut RegVm,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
    is_comment: bool,
) -> Result<JsWord, JsTrap> {
    let data = match args.first().copied().filter(|&w| w != JsWord::UNDEFINED) {
        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
        None => String::new(),
    };
    vm.with_doc_mut(doc, |_vm, d| {
        if d.nodes.len() >= MAX_DOM_NODES {
            return Err(JsTrap::HeapLimitExceeded);
        }
        let id = if is_comment {
            d.create_comment(&data)
        } else {
            d.create_text(&data)
        };
        Ok(JsWord::from_elem_id(id as u32))
    })
}

pub(super) fn init_char_data_text(
    vm: &mut RegVm,
    _inst: JsWord,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    init_char_data_arena(vm, args, doc, false)
}

pub(super) fn init_char_data_comment(
    vm: &mut RegVm,
    _inst: JsWord,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    init_char_data_arena(vm, args, doc, true)
}


fn ensure_web_listeners_arr(vm: &mut RegVm, recv: JsWord, oid: u32) -> Result<u32, JsTrap> {
    if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_ABORT_LISTENERS).and_then(|w| w.as_arr_id()) {
        return Ok(aid);
    }
    let arr = vm.alloc_arr(Vec::new())?;
    vm.set_own_slot_name(recv, KEY_ABORT_LISTENERS, arr)?;
    Ok(arr.as_arr_id().unwrap_or(0))
}

fn web_elem_attr_op(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
) -> Result<Option<JsWord>, JsTrap> {
    let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default().to_ascii_lowercase();
    let mut attrs = read_kv_entries(vm, oid, KEY_WEB_ATTRS);
    match name {
        "getAttribute" => {
            let found = attrs.into_iter().find(|(k, _)| k == &a0).map(|(_, v)| v);
            Ok(Some(found.map_or(JsWord::NULL, |v| vm.alloc_str(v))))
        }
        "setAttribute" => {
            let val = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            if let Some((_, slot)) = attrs.iter_mut().find(|(k, _)| k == &a0) {
                *slot = val;
            } else if !a0.is_empty() {
                attrs.push((a0, val));
            }
            write_kv_entries(vm, recv, oid, KEY_WEB_ATTRS, &attrs, true)?;
            Ok(Some(JsWord::UNDEFINED))
        }
        "hasAttribute" => Ok(Some(JsWord::from_bool(attrs.iter().any(|(k, _)| k == &a0)))),
        "removeAttribute" => {
            attrs.retain(|(k, _)| k != &a0);
            write_kv_entries(vm, recv, oid, KEY_WEB_ATTRS, &attrs, true)?;
            Ok(Some(JsWord::UNDEFINED))
        }
        "toggleAttribute" => {
            let exists = attrs.iter().any(|(k, _)| k == &a0);
            let force = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map(|w| vm.is_truthy(w));
            let want = force.unwrap_or(!exists);
            if want && !exists && !a0.is_empty() {
                attrs.push((a0, String::new()));
            } else if !want && exists {
                attrs.retain(|(k, _)| k != &a0);
            }
            write_kv_entries(vm, recv, oid, KEY_WEB_ATTRS, &attrs, true)?;
            Ok(Some(JsWord::from_bool(want)))
        }
        "getAttributeNames" => {
            let mut names = Vec::with_capacity(attrs.len());
            for (k, _) in attrs {
                names.push(vm.alloc_str(k));
            }
            Ok(Some(vm.alloc_arr(names)?))
        }
        "hasAttributes" => Ok(Some(JsWord::from_bool(!attrs.is_empty()))),
        _ => Ok(None),
    }
}

pub(super) fn collect_web_cbs(vm: &RegVm, oid: u32, ev_ty: &str) -> Vec<JsWord> {
    let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_ABORT_LISTENERS).and_then(|w| w.as_arr_id()) else {
        return Vec::new();
    };
    let rows = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
    let mut cbs = Vec::new();
    for r in rows {
        let Some(items) = r.as_arr_id().and_then(|p| vm.arrays.get(p as usize)) else {
            continue;
        };
        if items.first().is_some_and(|&w| vm.format_word(w) == ev_ty) {
            if let Some(&cb) = items.get(1) {
                cbs.push(cb);
            }
        }
    }
    cbs
}

pub(super) fn web_elem_event_op(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default().to_ascii_lowercase();
    match name {
        "addEventListener" => {
            let cb = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            if cb.as_func_id().is_some() || cb.as_nat_id().is_some() {
                let aid = ensure_web_listeners_arr(vm, recv, oid)?;
                let tw = vm.alloc_str(a0);
                let pair = vm.alloc_arr(vec![tw, cb])?;
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    arr.push(pair);
                }
            }
            Ok(Some(JsWord::UNDEFINED))
        }
        "removeEventListener" => {
            let cb = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_ABORT_LISTENERS).and_then(|w| w.as_arr_id()) {
                let rows = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
                let mut kept = Vec::with_capacity(rows.len());
                for r in rows {
                    let match_pair = r.as_arr_id().and_then(|p| vm.arrays.get(p as usize)).is_some_and(|items| {
                        let same_ty = items.first().is_some_and(|&w| vm.format_word(w) == a0);
                        let same_cb = items.get(1).copied() == Some(cb);
                        same_ty && same_cb
                    });
                    if !match_pair {
                        kept.push(r);
                    }
                }
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    *arr = kept;
                }
            }
            Ok(Some(JsWord::UNDEFINED))
        }
        "dispatchEvent" => {
            let ev = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let ev_ty = if let Some(eoid) = ev.as_obj_id() {
                let _ = super::webapi_events::set_ev_slot(vm, ev, "target", recv);
                let _ = super::webapi_events::set_ev_slot(vm, ev, "currentTarget", recv);
                super::webapi_events::get_ev_slot(vm, eoid, "type")
                    .map(|w| vm.format_word(w))
                    .unwrap_or_default()
            } else {
                vm.format_word(ev)
            }
            .to_ascii_lowercase();
            let cbs = collect_web_cbs(vm, oid, &ev_ty);
            for cb in cbs {
                let _ = vm.call_word(cb, recv, &[ev], doc.as_deref_mut())?;
            }
            Ok(Some(JsWord::TRUE))
        }
        _ => Ok(None),
    }
}

pub(super) fn is_detached_elem_node(vm: &RegVm, w: JsWord) -> bool {
    w.as_obj_id()
        .and_then(|oid| vm.get_obj_prop_by_name(oid, "nodeType"))
        .and_then(|v| v.as_int())
        == Some(1)
}

pub(super) fn read_child_nodes(vm: &RegVm, oid: u32) -> Vec<JsWord> {
    let Some(w) = vm.get_obj_prop_by_name(oid, "childNodes") else {
        return Vec::new();
    };
    if let Some(aid) = w.as_arr_id() {
        return vm.arrays.get(aid as usize).cloned().unwrap_or_default();
    }
    if let Some(col_oid) = w.as_obj_id() {
        let len = vm
            .get_obj_prop_by_name(col_oid, "\x01col_len")
            .and_then(|v| v.as_int())
            .unwrap_or(0)
            .max(0) as usize;
        return (0..len)
            .filter_map(|i| vm.get_obj_prop_by_name(col_oid, &i.to_string()))
            .collect();
    }
    Vec::new()
}

fn write_arr_prop(
    vm: &mut RegVm,
    target: JsWord,
    oid: u32,
    prop: &str,
    items: Vec<JsWord>,
) -> Result<(), JsTrap> {
    if let Some(aid) = vm.get_obj_prop_by_name(oid, prop).and_then(|w| w.as_arr_id()) {
        if let Some(arr) = vm.arrays.get_mut(aid as usize) {
            *arr = items;
            return Ok(());
        }
    }
    let val = match prop {
        "childNodes" => super::webapi_dom_idl_ext::make_node_list(vm, items)?,
        "children" => super::webapi_dom_idl_ext::make_html_collection(vm, items)?,
        _ => vm.alloc_arr(items)?,
    };
    set_own_prop_slot(vm, target, prop, val)
}

fn reset_detached_child_links(vm: &mut RegVm, child: JsWord) -> Result<(), JsTrap> {
    if child.as_obj_id().is_none() {
        return Ok(());
    }
    for k in [
        "parentNode",
        "parentElement",
        "previousSibling",
        "nextSibling",
        "previousElementSibling",
        "nextElementSibling",
    ] {
        set_own_prop_slot(vm, child, k, JsWord::NULL)?;
    }
    Ok(())
}

pub(super) fn sync_detached_parent_links(
    vm: &mut RegVm,
    parent: JsWord,
    children: Vec<JsWord>,
) -> Result<(), JsTrap> {
    let Some(poid) = parent.as_obj_id() else {
        return Ok(());
    };
    let parent_elem = if is_detached_elem_node(vm, parent) { parent } else { JsWord::NULL };
    let elems: Vec<JsWord> = children
        .iter()
        .copied()
        .filter(|&w| is_detached_elem_node(vm, w))
        .collect();
    let first = children.first().copied().unwrap_or(JsWord::NULL);
    let last = children.last().copied().unwrap_or(JsWord::NULL);
    set_own_prop_slot(vm, parent, "firstChild", first)?;
    set_own_prop_slot(vm, parent, "lastChild", last)?;
    for i in 0..children.len() {
        let child = children[i];
        if child.as_obj_id().is_none() {
            continue;
        }
        let prev = i.checked_sub(1).and_then(|j| children.get(j).copied()).unwrap_or(JsWord::NULL);
        let next = children.get(i + 1).copied().unwrap_or(JsWord::NULL);
        let prev_el = children[..i]
            .iter()
            .rev()
            .copied()
            .find(|&w| is_detached_elem_node(vm, w))
            .unwrap_or(JsWord::NULL);
        let next_el = children[i + 1..]
            .iter()
            .copied()
            .find(|&w| is_detached_elem_node(vm, w))
            .unwrap_or(JsWord::NULL);
        set_own_prop_slot(vm, child, "parentNode", parent)?;
        set_own_prop_slot(vm, child, "parentElement", parent_elem)?;
        set_own_prop_slot(vm, child, "previousSibling", prev)?;
        set_own_prop_slot(vm, child, "nextSibling", next)?;
        set_own_prop_slot(vm, child, "previousElementSibling", prev_el)?;
        set_own_prop_slot(vm, child, "nextElementSibling", next_el)?;
    }
    write_arr_prop(vm, parent, poid, "childNodes", children)?;
    write_arr_prop(vm, parent, poid, "children", elems)?;
    Ok(())
}

pub(super) fn detach_from_parent(vm: &mut RegVm, node: JsWord) -> Result<(), JsTrap> {
    let Some(oid) = node.as_obj_id() else {
        return Ok(());
    };
    let parent = vm.get_obj_prop_by_name(oid, "parentNode").unwrap_or(JsWord::NULL);
    if let Some(poid) = parent.as_obj_id() {
        let mut kids = read_child_nodes(vm, poid);
        kids.retain(|&w| w != node);
        sync_detached_parent_links(vm, parent, kids)?;
    }
    reset_detached_child_links(vm, node)
}

fn expand_insert_arg(vm: &mut RegVm, arg: JsWord) -> Result<Vec<JsWord>, JsTrap> {
    if let Some(oid) = arg.as_obj_id() {
        if get_obj_str_prop(vm, oid, KEY_KIND).as_deref() == Some("DocumentFragment") {
            let kids = read_child_nodes(vm, oid);
            sync_detached_parent_links(vm, arg, Vec::new())?;
            return Ok(kids);
        }
        return Ok(vec![arg]);
    }
    if arg.as_elem_id().is_some() {
        return Ok(vec![arg]);
    }
    if arg.is_nullish() {
        return Ok(Vec::new());
    }
    let txt = alloc_web_obj(vm, "Text", "Text")?;
    let _ = init_char_data_text(vm, txt, &[arg], None)?;
    Ok(vec![txt])
}

fn expand_node_or_text_args(vm: &mut RegVm, args: &[JsWord]) -> Result<Vec<JsWord>, JsTrap> {
    let mut out = Vec::with_capacity(args.len());
    for &arg in args {
        out.extend(expand_insert_arg(vm, arg)?);
    }
    Ok(out)
}

pub(super) fn call_detached_parent_mutation(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
) -> Result<Option<JsWord>, JsTrap> {
    match name {
        "prepend" | "append" => {
            let nodes = expand_node_or_text_args(vm, args)?;
            for &n in &nodes {
                detach_from_parent(vm, n)?;
            }
            let mut cur = read_child_nodes(vm, oid);
            cur.retain(|w| !nodes.contains(w));
            let next = if name == "prepend" {
                let mut combined = nodes;
                combined.extend(cur);
                combined
            } else {
                cur.extend(nodes);
                cur
            };
            sync_detached_parent_links(vm, recv, next)?;
            Ok(Some(JsWord::UNDEFINED))
        }
        "replaceChildren" => {
            let nodes = expand_node_or_text_args(vm, args)?;
            for &n in &nodes {
                detach_from_parent(vm, n)?;
            }
            for old in read_child_nodes(vm, oid) {
                if !nodes.contains(&old) {
                    reset_detached_child_links(vm, old)?;
                }
            }
            sync_detached_parent_links(vm, recv, nodes)?;
            Ok(Some(JsWord::UNDEFINED))
        }
        _ => Ok(None),
    }
}

fn detached_matches_selector(vm: &RegVm, oid: u32, sel: &str) -> bool {
    let mut chain = Vec::new();
    let mut cur = Some(oid);
    for _ in 0..crate::dom::dom_shadow::MAX_DOM_DEPTH {
        let Some(id) = cur else { break };
        if chain.contains(&id) {
            break;
        }
        chain.push(id);
        cur = vm
            .get_obj_prop_by_name(id, "parentNode")
            .and_then(|w| w.as_obj_id());
    }
    chain.reverse();
    let mut tmp = crate::html_dom::parse_html_sanitized("");
    let mut parent_nid: Option<usize> = None;
    let mut self_nid: Option<usize> = None;
    for noid in chain {
        if !is_detached_elem_node(vm, JsWord::from_obj_id(noid)) {
            parent_nid = None;
            continue;
        }
        let tag = get_obj_str_prop(vm, noid, "tagName")
            .unwrap_or_else(|| "div".to_string())
            .to_ascii_lowercase();
        let nid = tmp.create_element(&tag);
        for (k, v) in read_kv_entries(vm, noid, KEY_WEB_ATTRS) {
            let _ = tmp.set_attr(nid, &k, &v);
        }
        if let Some(id_val) = get_obj_str_prop(vm, noid, "id").filter(|s| !s.is_empty()) {
            let _ = tmp.set_attr(nid, "id", &id_val);
        }
        if let Some(cls) = get_obj_str_prop(vm, noid, "className").filter(|s| !s.is_empty()) {
            let _ = tmp.set_attr(nid, "class", &cls);
        }
        if let Some(pid) = parent_nid {
            let _ = tmp.append_child(pid, nid);
        }
        parent_nid = Some(nid);
        if noid == oid {
            self_nid = Some(nid);
        }
    }
    self_nid.is_some_and(|nid| tmp.matches_selector(nid, sel))
}

pub(super) fn call_web_node_elem_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if let Some(res) = web_elem_attr_op(vm, recv, oid, name, args)? {
        return Ok(res);
    }
    if let Some(res) = web_elem_event_op(vm, recv, oid, name, args, doc.as_deref_mut())? {
        return Ok(res);
    }
    if let Some(res) = call_detached_parent_mutation(vm, recv, oid, name, args)? {
        return Ok(res);
    }
    match name {
        "appendChild" => {
            let child = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if child == recv {
                return Err(JsTrap::TypeError("appendChild cycle detected".to_string()));
            }
            let expanded = expand_insert_arg(vm, child)?;
            for &n in &expanded {
                detach_from_parent(vm, n)?;
            }
            let mut kids = read_child_nodes(vm, oid);
            kids.retain(|w| !expanded.contains(w));
            kids.extend(expanded);
            sync_detached_parent_links(vm, recv, kids)?;
            Ok(child)
        }
        "insertBefore" => {
            let new_child = args.first().copied().unwrap_or(JsWord::NULL);
            let ref_child = args.get(1).copied().filter(|w| !w.is_nullish());
            if new_child == recv {
                return Err(JsTrap::TypeError("insertBefore cycle detected".to_string()));
            }
            let expanded = expand_insert_arg(vm, new_child)?;
            for &n in &expanded {
                detach_from_parent(vm, n)?;
            }
            let mut kids = read_child_nodes(vm, oid);
            kids.retain(|w| !expanded.contains(w));
            let pos = ref_child
                .and_then(|r| kids.iter().position(|&w| w == r))
                .unwrap_or(kids.len());
            kids.splice(pos..pos, expanded);
            sync_detached_parent_links(vm, recv, kids)?;
            Ok(new_child)
        }
        "removeChild" => {
            let child = args.first().copied().unwrap_or(JsWord::NULL);
            let mut kids = read_child_nodes(vm, oid);
            kids.retain(|&w| w != child);
            reset_detached_child_links(vm, child)?;
            sync_detached_parent_links(vm, recv, kids)?;
            Ok(child)
        }
        "replaceChild" => {
            let new_child = args.first().copied().unwrap_or(JsWord::NULL);
            let old_child = args.get(1).copied().unwrap_or(JsWord::NULL);
            let expanded = expand_insert_arg(vm, new_child)?;
            for &n in &expanded {
                detach_from_parent(vm, n)?;
            }
            let mut kids = read_child_nodes(vm, oid);
            let Some(pos) = kids.iter().position(|&w| w == old_child) else {
                return Ok(old_child);
            };
            kids.splice(pos..=pos, expanded);
            if new_child != old_child {
                reset_detached_child_links(vm, old_child)?;
            }
            sync_detached_parent_links(vm, recv, kids)?;
            Ok(old_child)
        }
        "splitText" => {
            if get_obj_str_prop(vm, oid, KEY_KIND).as_deref() != Some("Text") {
                return Err(JsTrap::TypeError("Illegal invocation".to_string()));
            }
            let cur = get_obj_str_prop(vm, oid, "data").unwrap_or_default();
            let units: Vec<u16> = cur.encode_utf16().collect();
            let raw_off = args.first().map_or(0.0, |&w| vm.to_num(w));
            let off = if raw_off.is_finite() && raw_off >= 0.0 {
                raw_off as usize
            } else {
                0
            };
            if off > units.len() {
                return Err(JsTrap::TypeError("IndexSizeError".to_string()));
            }
            let head = String::from_utf16_lossy(&units[..off]);
            let tail = String::from_utf16_lossy(&units[off..]);
            let hw = vm.alloc_str(head);
            set_own_prop_slot(vm, recv, "data", hw)?;
            set_own_prop_slot(vm, recv, "nodeValue", hw)?;
            set_own_prop_slot(vm, recv, "textContent", hw)?;
            set_own_prop_slot(vm, recv, "length", JsWord::from_int(off as i32))?;
            let tw = vm.alloc_str(tail);
            let new_txt = alloc_web_obj(vm, "Text", "Text")?;
            let _ = init_char_data_common(vm, new_txt, "Text", "#text", 3, &[tw])?;
            let parent = vm.get_obj_prop_by_name(oid, "parentNode").unwrap_or(JsWord::NULL);
            if let Some(poid) = parent.as_obj_id() {
                let mut kids = read_child_nodes(vm, poid);
                if let Some(pos) = kids.iter().position(|&w| w == recv) {
                    kids.insert(pos + 1, new_txt);
                    sync_detached_parent_links(vm, parent, kids)?;
                }
            }
            Ok(new_txt)
        }
        "appendData" | "deleteData" | "insertData" | "replaceData" | "substringData" => {
            let kind = get_obj_str_prop(vm, oid, KEY_KIND).unwrap_or_default();
            if kind != "Text" && kind != "Comment" {
                return Err(JsTrap::TypeError(format!("unknown WebElement.{name}")));
            }
            let cur = get_obj_str_prop(vm, oid, "data").unwrap_or_default();
            let (new_s, ret_s) = apply_char_data_method(vm, &cur, name, args)?;
            if let Some(s) = new_s {
                let len = s.encode_utf16().count() as i32;
                let sw = vm.alloc_str(s);
                set_own_prop_slot(vm, recv, "data", sw)?;
                set_own_prop_slot(vm, recv, "nodeValue", sw)?;
                set_own_prop_slot(vm, recv, "textContent", sw)?;
                set_own_prop_slot(vm, recv, "length", JsWord::from_int(len))?;
            }
            Ok(ret_s.map_or(JsWord::UNDEFINED, |s| vm.alloc_str(s)))
        }
        "cloneNode" => {
            let deep = args.first().is_some_and(|&w| vm.is_truthy(w));
            super::webapi_dom_proto::clone_detached_dom_node(vm, oid, deep, 0)
        }
        "hasChildNodes" => Ok(JsWord::from_bool(!read_child_nodes(vm, oid).is_empty())),
        "isSameNode" | "isEqualNode" => Ok(JsWord::from_bool(args.first().copied() == Some(recv))),
        "contains" => {
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if target.is_nullish() {
                return Ok(JsWord::FALSE);
            }
            let mut found = target == recv;
            let mut stack = read_child_nodes(vm, oid);
            let mut steps: usize = 0;
            while !found && !stack.is_empty() && steps < crate::dom::dom_shadow::MAX_DOM_NODES {
                steps = steps.saturating_add(1);
                let cur = stack.pop().unwrap_or(JsWord::UNDEFINED);
                if cur == target {
                    found = true;
                    break;
                }
                if let Some(coid) = cur.as_obj_id() {
                    stack.extend(read_child_nodes(vm, coid));
                }
            }
            Ok(JsWord::from_bool(found))
        }
        "getRootNode" => {
            let composed = args
                .first()
                .and_then(|w| w.as_obj_id())
                .and_then(|o| vm.get_obj_prop_by_name(o, "composed"))
                .is_some_and(|w| vm.is_truthy(w));
            let mut cur = recv;
            let mut hops: usize = 0;
            while hops < crate::dom::dom_shadow::MAX_DOM_DEPTH {
                let Some(coid) = cur.as_obj_id() else { break };
                let parent = vm.get_obj_prop_by_name(coid, "parentNode").unwrap_or(JsWord::NULL);
                let next = if !parent.is_nullish() {
                    parent
                } else if composed {
                    vm.get_obj_prop_by_name(coid, "host").unwrap_or(JsWord::NULL)
                } else {
                    JsWord::NULL
                };
                if next.is_nullish() || next == cur {
                    break;
                }
                cur = next;
                hops = hops.saturating_add(1);
            }
            Ok(cur)
        }
        "attachInternals" => {
            if vm.get_obj_prop_by_name(oid, "\x01elem_internals").is_some_and(|w| !w.is_nullish()) {
                return Err(super::webapi_media::throw_dom_exception(
                    vm,
                    "NotSupportedError",
                    "ElementInternals already attached to this element".to_string(),
                ));
            }
            let ei = super::webapi_elem::alloc_element_internals(vm, JsWord::NULL, JsWord::NULL)?;
            vm.set_own_slot_name(recv, "\x01elem_internals", ei)?;
            Ok(ei)
        }
        "remove" => {
            detach_from_parent(vm, recv)?;
            Ok(JsWord::UNDEFINED)
        }
        "before" | "after" | "replaceWith" => {
            let nodes = expand_node_or_text_args(vm, args)?;
            let parent = vm.get_obj_prop_by_name(oid, "parentNode").unwrap_or(JsWord::NULL);
            if let Some(poid) = parent.as_obj_id() {
                let kids_before = read_child_nodes(vm, poid);
                if let Some(orig_pos) = kids_before.iter().position(|&w| w == recv) {
                    for &n in &nodes {
                        if n != recv {
                            detach_from_parent(vm, n)?;
                        }
                    }
                    let mut kids = read_child_nodes(vm, poid);
                    let cur_pos = kids
                        .iter()
                        .position(|&w| w == recv)
                        .unwrap_or(orig_pos.min(kids.len()));
                    let insert_at = if name == "after" { cur_pos + 1 } else { cur_pos };
                    if name == "replaceWith" {
                        kids.splice(cur_pos..=cur_pos, nodes.clone());
                        if !nodes.contains(&recv) {
                            reset_detached_child_links(vm, recv)?;
                        }
                    } else {
                        kids.retain(|w| !nodes.contains(w));
                        let adj = insert_at.min(kids.len());
                        kids.splice(adj..adj, nodes);
                    }
                    sync_detached_parent_links(vm, parent, kids)?;
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "toString"
            if matches!(
                get_obj_str_prop(vm, oid, KEY_KIND).as_deref(),
                Some("HTMLAnchorElement" | "HTMLAreaElement")
            ) =>
        {
            Ok(super::webapi_url::get_detached_anchor_url_prop(vm, oid, "href"))
        }
        "compareDocumentPosition" => {
            super::webapi_dom_parser::compare_detached_doc_pos(vm, recv, oid, args)
        }
        "insertAdjacentHTML" | "insertAdjacentElement" | "insertAdjacentText" => {
            super::webapi_dom_parser::call_detached_insert_adjacent(vm, recv, oid, name, args)
        }
        "matches" | "webkitMatchesSelector" => {
            let sel = match args.first().copied() {
                Some(w) => vm.to_string_word(w, doc)?,
                None => String::new(),
            };
            Ok(JsWord::from_bool(detached_matches_selector(vm, oid, &sel)))
        }
        "elementFromPoint" | "getSelection" => Ok(JsWord::NULL),
        "elementsFromPoint" | "getAnimations" => vm.alloc_arr(Vec::new()),
        "scrollIntoView" | "scrollTo" | "scroll" | "focus" | "blur" | "click"
        | "load" | "setText" | "setValue" | "setStyle" => {
            vm.record_usecounter_host_stub_noop();
            Ok(JsWord::UNDEFINED)
        }
        "pause" => {
            if get_obj_str_prop(vm, oid, KEY_KIND).as_deref() == Some("HTMLAudioElement") {
                vm.set_own_slot_name(recv, "paused", JsWord::TRUE)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "play" => {
            if get_obj_str_prop(vm, oid, KEY_KIND).as_deref() == Some("HTMLAudioElement") {
                vm.set_own_slot_name(recv, "paused", JsWord::FALSE)?;
            }
            vm.make_resolved_promise(JsWord::UNDEFINED)
        }
        "getClientRects" => vm.alloc_arr(Vec::new()),
        "getText" | "getValue" => Ok(vm.alloc_str(String::new())),
        "canPlayType" => {
            let m = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let r = crate::host_env::DecoderCaps::default().can_play_type(&m);
            Ok(vm.alloc_str(r.to_string()))
        }
        "getBoundingClientRect" => {
            let r = vm.alloc_obj(None)?;
            set_uniform_prop(vm, r, RECT_KEYS, JsWord::from_int(0))?;
            Ok(r)
        }
        _ => {
            if let Some(res) = super::webapi_dom_idl_ext::try_call_detached_node_idl_ext(
                vm, recv, oid, name, args,
            )? {
                return Ok(res);
            }
            Err(JsTrap::TypeError(format!("unknown WebElement.{name}")))
        }
    }
}

