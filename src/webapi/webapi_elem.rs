//! Element DOM WebAPI method dispatch and `NamedNodeMap` (`attributes`) adapter.

use crate::constants::vm_sentinels::{MAX_DOM_NODES, PREFIX_SYM, PREFIX_SYM_FOR};
use crate::constants::webapi::{KEY_CE_PREFIX, KEY_KIND, KEY_NNM_ELEM};
use super::webapi_custom_elements::{flush_ce_reactions_opt, try_invoke_ce_method};
use super::webapi_events::{alloc_web_obj, get_obj_str_prop};
use super::webapi_media::{make_animation_obj, throw_dom_exception};
use super::webapi_platform::set_obj_props;
pub(super) use super::webapi_elem_valid::{
    alloc_element_internals, call_element_internals_method,
};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

const KEY_ELEM_INTERNALS_MAP: &str = "\x01elem_internals_map";

fn find_ancestor_form(d: &Document, start: usize) -> JsWord {
    let mut cur = d.node(start).and_then(|n| n.parent);
    for _ in 0..512 {
        let Some(nid) = cur else { break };
        if d.element(nid).is_some_and(|e| e.tag == "form") {
            return JsWord::from_elem_id(nid as u32);
        }
        cur = d.node(nid).and_then(|n| n.parent);
    }
    JsWord::NULL
}

fn attach_live_element_internals(
    vm: &mut RegVm,
    d: &Document,
    eid: u32,
) -> Result<JsWord, JsTrap> {
    let map_sym = vm.syms.intern(KEY_ELEM_INTERNALS_MAP);
    let map_obj = match vm.globals.get(&map_sym).copied().filter(|w| w.as_obj_id().is_some()) {
        Some(obj) => obj,
        None => {
            let obj = vm.alloc_obj(None)?;
            vm.globals.insert(map_sym, obj);
            obj
        }
    };
    let key = eid.to_string();
    if let Some(moid) = map_obj.as_obj_id() {
        if vm.get_obj_prop_by_name(moid, &key).is_some_and(|w| !w.is_nullish()) {
            return Err(throw_dom_exception(
                vm,
                "NotSupportedError",
                "ElementInternals already attached to this element".to_string(),
            ));
        }
    }
    let id = eid as usize;
    let sr = d
        .shadow_root_of(id)
        .map_or(JsWord::NULL, |s| JsWord::from_elem_id(s as u32));
    let form = find_ancestor_form(d, id);
    let ei = alloc_element_internals(vm, sr, form)?;
    vm.set_own_slot_name(map_obj, &key, ei)?;
    Ok(ei)
}

fn collect_assigned_nodes_flat(
    doc: &Document,
    slot_id: usize,
    flatten: bool,
    out: &mut Vec<usize>,
) {
    let mut stack: Vec<(usize, usize)> = vec![(slot_id, 0)];
    for _ in 0..4096 {
        let Some((nid, depth)) = stack.pop() else { break };
        let expand = depth == 0
            || (flatten && crate::html_dom::dom_shadow::is_slot_element(doc, nid));
        if expand {
            if depth < 32 {
                for child in doc.slot_assigned_nodes(nid).into_iter().rev() {
                    stack.push((child, depth + 1));
                }
            }
        } else {
            out.push(nid);
        }
    }
}

pub(crate) fn clone_node_and_upgrade_opt(
    vm: &mut RegVm,
    mut doc: Option<&mut Document>,
    eid: usize,
    deep: bool,
) -> Result<JsWord, JsTrap> {
    let (cloned, need_ce) = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
        let cloned = d.clone_node(eid, deep)?;
        let has_ce = !d.custom_elements.is_empty();
        if has_ce {
            crate::html_dom::dom_shadow::upgrade_subtree_custom_elements(d, cloned);
        }
        Ok((cloned, has_ce))
    })?;
    if need_ce {
        let _ = flush_ce_reactions_opt(vm, doc)?;
    }
    Ok(JsWord::from_elem_id(cloned as u32))
}

pub(crate) fn elem_ns_method_name(name: &str) -> Option<&'static str> {
    const NS_METHODS: &[&str] = &[
        "setAttributeNS",
        "getAttributeNS",
        "hasAttributeNS",
        "removeAttributeNS",
    ];
    NS_METHODS.iter().find(|&&m| m == name).copied()
}

/// Maps `(namespace_uri, qualified_or_local_name)` to one canonical attribute key.
pub(crate) fn canonical_attr_ns_key(ns: Option<&str>, qname_or_local: &str) -> String {
    let ns_clean = ns.filter(|s| !s.is_empty());
    let local = qname_or_local.rsplit_once(':').map_or(qname_or_local, |(_, l)| l);
    match ns_clean {
        None => qname_or_local.to_string(),
        Some("http://www.w3.org/1999/xlink") => format!("xlink:{local}"),
        Some("http://www.w3.org/2000/xmlns/") => {
            if local == "xmlns" { "xmlns".to_string() } else { format!("xmlns:{local}") }
        }
        Some("http://www.w3.org/XML/1998/namespace") => format!("xml:{local}"),
        Some(uri) => format!("{{{uri}}}{local}"),
    }
}

pub(super) fn coerce_arg_str(
    vm: &mut RegVm,
    args: &[JsWord],
    idx: usize,
    doc: Option<&mut Document>,
) -> Result<String, JsTrap> {
    match args.get(idx).copied() {
        Some(w) => vm.to_string_word(w, doc),
        None => Ok(String::new()),
    }
}

pub(super) fn parse_ns_arg_coerced(
    vm: &mut RegVm,
    w: Option<JsWord>,
    doc: Option<&mut Document>,
) -> Result<Option<String>, JsTrap> {
    let word = w.unwrap_or(JsWord::NULL);
    if word.is_nullish() {
        return Ok(None);
    }
    let s = vm.to_string_word(word, doc)?;
    Ok(if s.is_empty() { None } else { Some(s) })
}

fn coerce_attr_key_and_next(
    vm: &mut RegVm,
    args: &[JsWord],
    is_ns: bool,
    mut doc: Option<&mut Document>,
) -> Result<(String, usize), JsTrap> {
    let ns = if is_ns {
        parse_ns_arg_coerced(vm, args.first().copied(), doc.as_deref_mut())?
    } else {
        None
    };
    let q_idx = usize::from(is_ns);
    let qname = coerce_arg_str(vm, args, q_idx, doc)?;
    Ok((canonical_attr_ns_key(ns.as_deref(), &qname), q_idx + 1))
}

fn apply_attr_side_effects(
    vm: &mut RegVm,
    mut doc: Option<&mut Document>,
    eid: u32,
    key: &str,
    val: Option<&str>,
) -> Result<(), JsTrap> {
    if key.eq_ignore_ascii_case("style") {
        let _ = vm.with_doc_ref(doc.as_deref(), |vm, d| {
            super::webapi_cssom::invalidate_css_style_cache(vm, eid, Some(d))
        })?;
    } else if let Some(v) = val.filter(|_| key.eq_ignore_ascii_case("src")) {
        super::webapi_media::on_media_src_assigned(vm, eid as usize, v, doc.as_deref_mut())?;
    }
    Ok(())
}

/// Unified DOM Level 1/2 attribute dispatch over `(ns, local_name)`.
pub(crate) fn elem_dispatch_attr_method(
    vm: &mut RegVm,
    mut doc: Option<&mut Document>,
    eid: u32,
    name: &str,
    args: &[JsWord],
) -> Result<Option<JsWord>, JsTrap> {
    let id = eid as usize;
    if let Some(stem) = name
        .strip_suffix("AttributeNS")
        .or_else(|| name.strip_suffix("Attribute"))
    {
        let is_ns = name.ends_with("NS");
        if stem == "toggle" {
            let k = coerce_arg_str(vm, args, 0, doc.as_deref_mut())?;
            let key = canonical_attr_ns_key(None, &k);
            let force = args
                .get(1)
                .copied()
                .filter(|&w| w != JsWord::UNDEFINED)
                .map(|w| vm.is_truthy(w));
            let (want, removed) = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                let exists = d.has_attr(id, &key);
                let want = force.unwrap_or(!exists);
                let mut removed = false;
                if want && !exists {
                    let _ = d.set_attr(id, &key, "");
                } else if !want && exists {
                    let _ = d.remove_attr(id, &key);
                    removed = true;
                }
                Ok((want, removed))
            })?;
            if removed {
                apply_attr_side_effects(vm, doc, eid, &key, None)?;
            }
            return Ok(Some(JsWord::from_bool(want)));
        }
        let (key, val_idx) = coerce_attr_key_and_next(vm, args, is_ns, doc.as_deref_mut())?;
        return match stem {
            "set" => {
                if key.is_empty() {
                    return Ok(Some(if is_ns { JsWord::UNDEFINED } else { JsWord::FALSE }));
                }
                let val = coerce_arg_str(vm, args, val_idx, doc.as_deref_mut())?;
                let changed = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                    Ok(d.set_attr(id, &key, &val))
                })?;
                apply_attr_side_effects(vm, doc, eid, &key, Some(&val))?;
                Ok(Some(if is_ns { JsWord::UNDEFINED } else { JsWord::from_bool(changed) }))
            }
            "get" => vm.with_doc_ref(doc.as_deref(), |vm, d| {
                Ok(Some(d.get_attr(id, &key).map_or(JsWord::NULL, |v| vm.alloc_str(v.to_string()))))
            }),
            "has" => {
                let has = vm.with_doc_ref(doc.as_deref(), |_vm, d| Ok(d.has_attr(id, &key)))?;
                Ok(Some(JsWord::from_bool(has)))
            }
            "remove" => {
                vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                    let _ = d.remove_attr(id, &key);
                    Ok(())
                })?;
                apply_attr_side_effects(vm, doc, eid, &key, None)?;
                Ok(Some(JsWord::UNDEFINED))
            }
            _ => Ok(None),
        };
    }
    Ok(None)
}

fn require_elem_arg(args: &[JsWord], idx: usize, msg: &str) -> Result<usize, JsTrap> {
    args.get(idx)
        .and_then(|w| w.as_elem_id())
        .map(|id| id as usize)
        .ok_or_else(|| JsTrap::TypeError(msg.to_string()))
}

fn ce_dom_mutation_op(
    d: &mut Document,
    id: usize,
    name: &str,
    args: &[JsWord],
    set_text_str: Option<&str>,
) -> Result<JsWord, JsTrap> {
    match name {
        "appendChild" => {
            let cid = require_elem_arg(args, 0, "appendChild requires Element")?;
            let mut cur = Some(id);
            for _ in 0..512 {
                let Some(nid) = cur else { break };
                if nid == cid {
                    return Err(JsTrap::TypeError("appendChild cycle detected".to_string()));
                }
                cur = d.node(nid).and_then(|n| n.parent);
            }
            let _ = d.append_child(id, cid);
            Ok(JsWord::from_elem_id(cid as u32))
        }
        "insertBefore" => {
            let new_id = require_elem_arg(args, 0, "insertBefore requires Element")?;
            let ref_id = args.get(1).and_then(|w| w.as_elem_id()).map(|x| x as usize);
            let _ = d.insert_before(id, new_id, ref_id)?;
            Ok(JsWord::from_elem_id(new_id as u32))
        }
        "removeChild" => {
            let cid = require_elem_arg(
                args,
                0,
                "Failed to execute 'removeChild' on 'Node': parameter 1 is not of type 'Node'.",
            )?;
            let _ = d.remove_child(id, cid)?;
            Ok(JsWord::from_elem_id(cid as u32))
        }
        "replaceChild" => {
            let new_id = require_elem_arg(args, 0, "replaceChild requires Element")?;
            let old_id = require_elem_arg(args, 1, "replaceChild requires old Element")?;
            let _ = d.replace_child(id, new_id, old_id)?;
            Ok(JsWord::from_elem_id(old_id as u32))
        }
        "remove" => {
            if let Some(pid) = d.node(id).and_then(|n| n.parent) {
                let _ = d.remove_child(pid, id);
            }
            Ok(JsWord::UNDEFINED)
        }
        "setText" => Ok(JsWord::from_bool(d.set_text_content_fast(id, set_text_str.unwrap_or("")))),
        _ => unreachable!(),
    }
}

pub(crate) fn try_call_elem_webapi_method(
    vm: &mut RegVm,
    recv: JsWord,
    eid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    if matches!(
        name,
        "\x01ctor_html_element" | "\x01ctor_element" | "\x01ctor_node" | "\x01ctor_event_target"
    ) {
        return Ok(Some(recv));
    }
    if !name.starts_with('\x01') {
        let iface = super::reg_webapi::webapi_elem_iface_name(vm, eid, doc.as_deref());
        super::webidl_nonnode_proto::webidl_validate_live_call(
            vm,
            iface,
            name,
            args,
            doc.as_deref_mut(),
        )?;
    }
    if name == "getContext" {
        return super::webapi_canvas2d::get_canvas_context(vm, eid, args, doc).map(Some);
    }
    if name == "animate" {
        return Ok(Some(make_animation_obj(vm, args)?));
    }
    let id = eid as usize;
    let (is_shadow, is_subdoc, anchor_href, has_ce, has_ce_events) = {
        let d = doc.as_deref().unwrap_or(&vm.detached_dom);
        let href = d
            .element(id)
            .filter(|e| matches!(e.tag.as_str(), "a" | "area"))
            .map(|_| d.get_attr(id, "href").map(str::to_string));
        (
            d.is_shadow_root(id),
            d.is_document_node(id),
            href,
            !d.custom_elements.is_empty(),
            !d.custom_elements.events().is_empty(),
        )
    };
    if is_shadow || is_subdoc {
        match name {
            "getSelection" => return Ok(Some(JsWord::NULL)),
            "getAnimations" => return Ok(Some(vm.alloc_arr(Vec::new())?)),
            "createExpression" | "evaluate" if is_subdoc => {
                return super::webapi_xpath::try_document_xpath_method(
                    vm,
                    name,
                    args,
                    doc.as_deref_mut(),
                );
            }
            "elementFromPoint" | "elementsFromPoint" => {
                if is_subdoc {
                    return Ok(Some(if name == "elementFromPoint" {
                        JsWord::NULL
                    } else {
                        vm.alloc_arr(Vec::new())?
                    }));
                }
                let hits = vm.with_doc_ref(doc.as_deref(), |vm, d| {
                    Ok(super::webapi_doc::hit_test_elements_at_point(
                        vm,
                        Some(d),
                        Some(id),
                        args,
                    ))
                })?;
                return Ok(Some(if name == "elementFromPoint" {
                    hits.first().copied().unwrap_or(JsWord::NULL)
                } else {
                    vm.alloc_arr(hits)?
                }));
            }
            _ => {}
        }
    }
    if name == "toString" {
        if let Some(href) = anchor_href {
            let out = super::webapi_url::resolve_anchor_url_part(
                &vm.page_url,
                href.as_deref(),
                "href",
            );
            return Ok(Some(vm.alloc_str(out)));
        }
    }
    match name {
        "click" => {
            return Ok(Some(super::webapi_events::click_element_two_phase(
                vm, recv, id, doc,
            )?));
        }
        "dispatchEvent" => {
            let ev = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let ok = super::webapi_events::dispatch_dom_event_obj(vm, id, recv, ev, doc)?;
            return Ok(Some(JsWord::from_bool(ok)));
        }
        "splitText" => {
            let is_text = doc.as_deref().unwrap_or(&vm.detached_dom).node(id).is_some_and(|n| {
                matches!(n.kind, crate::html_dom::NodeKind::Text(_))
            });
            if !is_text {
                return Err(JsTrap::TypeError("Illegal invocation".to_string()));
            }
            let cur = vm.with_doc_ref(doc.as_deref(), |_vm, d| Ok(d.text_content(id)))?;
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
            let new_id = vm.with_doc_mut(doc, |_vm, d| {
                if d.nodes.len() >= MAX_DOM_NODES {
                    return Err(JsTrap::HeapLimitExceeded);
                }
                let _ = d.set_text_content_fast(id, &head);
                let new_id = d.create_text(&tail);
                if let Some(pid) = d.node(id).and_then(|n| n.parent) {
                    let next_sib = d.node(pid).and_then(|pn| {
                        pn.children
                            .iter()
                            .position(|&c| c == id)
                            .and_then(|p| pn.children.get(p + 1).copied())
                    });
                    let _ = d.insert_before(pid, new_id, next_sib);
                }
                Ok(new_id)
            })?;
            return Ok(Some(JsWord::from_elem_id(new_id as u32)));
        }
        "insertAdjacentHTML" | "insertAdjacentElement" | "insertAdjacentText"
        | "compareDocumentPosition" => {
            return super::webapi_dom_parser::try_call_elem_nav_or_adjacent(
                vm, recv, eid, name, args, doc,
            );
        }
        "attachShadow" => {
            let mode_str = args
                .first()
                .and_then(|w| w.as_obj_id())
                .and_then(|o| get_obj_str_prop(vm, o, "mode"))
                .unwrap_or_default();
            let mode = match mode_str.as_str() {
                "open" => crate::html_dom::dom_shadow::ShadowMode::Open,
                "closed" => crate::html_dom::dom_shadow::ShadowMode::Closed,
                _ => {
                    return Err(JsTrap::TypeError(
                        "attachShadow requires mode 'open' or 'closed'".to_string(),
                    ))
                }
            };
            let sr = match vm.with_doc_mut(doc, |_vm, d| d.attach_shadow(id, mode)) {
                Ok(sr) => sr,
                Err(JsTrap::RuntimeError(msg)) => match msg.strip_prefix("NotSupportedError: ") {
                    Some(rest) => {
                        return Err(throw_dom_exception(vm, "NotSupportedError", rest.to_string()));
                    }
                    None => return Err(JsTrap::RuntimeError(msg)),
                },
                Err(e) => return Err(e),
            };
            return Ok(Some(JsWord::from_elem_id(sr as u32)));
        }
        "assignedNodes" | "assignedElements" => {
            let flatten = args
                .first()
                .and_then(|w| w.as_obj_id())
                .and_then(|o| vm.get_obj_prop_by_name(o, "flatten"))
                .is_some_and(|w| vm.is_truthy(w));
            let words = vm.with_doc_ref(doc.as_deref(), |_vm, d| {
                let mut nodes = Vec::new();
                collect_assigned_nodes_flat(d, id, flatten, &mut nodes);
                if name == "assignedElements" {
                    nodes.retain(|&nid| d.element(nid).is_some());
                }
                Ok(nodes.into_iter().map(|nid| JsWord::from_elem_id(nid as u32)).collect())
            })?;
            return Ok(Some(vm.alloc_arr(words)?));
        }
        "getElementById" => {
            let target_id = match args.first().copied() {
                Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                None => String::new(),
            };
            if target_id.is_empty() {
                return Ok(Some(JsWord::NULL));
            }
            let hit = vm.with_doc_ref(doc.as_deref(), |_vm, d| {
                if d.is_document_node(id) {
                    return Ok(d.get_element_by_id_in(id, &target_id));
                }
                let mut stack = vec![id];
                for _ in 0..65_536 {
                    let Some(nid) = stack.pop() else { break };
                    if nid != id && d.element(nid).is_some_and(|e| e.id == target_id) {
                        return Ok(Some(nid));
                    }
                    if let Some(node) = d.node(nid) {
                        stack.extend(node.children.iter().rev().copied());
                    }
                }
                Ok(None)
            })?;
            return Ok(Some(hit.map_or(JsWord::NULL, |nid| JsWord::from_elem_id(nid as u32))));
        }
        "cloneNode" => {
            let deep = args.first().is_some_and(|&w| vm.is_truthy(w));
            return Ok(Some(clone_node_and_upgrade_opt(vm, doc, id, deep)?));
        }
        "attachInternals" => {
            let ei = vm.with_doc_ref(doc.as_deref(), |vm, d| {
                attach_live_element_internals(vm, d, eid)
            })?;
            return Ok(Some(ei));
        }
        "replaceChildren" => {
            let mut coerced = Vec::with_capacity(args.len());
            for &arg in args {
                if let Some(cid) = arg.as_elem_id() {
                    coerced.push(Ok(cid as usize));
                } else if !arg.is_nullish() {
                    coerced.push(Err(vm.to_string_word(arg, doc.as_deref_mut())?));
                }
            }
            let need_ce = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                let mut new_cids = Vec::with_capacity(coerced.len());
                for item in &coerced {
                    match item {
                        Ok(cid) => new_cids.push(*cid),
                        Err(s) => {
                            if d.nodes.len() >= MAX_DOM_NODES {
                                return Err(JsTrap::HeapLimitExceeded);
                            }
                            new_cids.push(d.create_text(s));
                        }
                    }
                }
                for old_cid in d.node(id).map(|n| n.children.clone()).unwrap_or_default() {
                    let _ = d.remove_child(id, old_cid);
                }
                for new_cid in new_cids {
                    let _ = d.append_child(id, new_cid);
                }
                Ok(!d.custom_elements.is_empty())
            })?;
            if need_ce {
                let _ = flush_ce_reactions_opt(vm, doc)?;
            }
            return Ok(Some(JsWord::UNDEFINED));
        }
        "removeChild" => {
            let child = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if let Some(cid) = child.as_elem_id() {
                vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                    let _ = d.remove_child(id, cid as usize)?;
                    Ok(())
                })?;
                if has_ce {
                    let _ = flush_ce_reactions_opt(vm, doc)?;
                }
                return Ok(Some(child));
            }
            if child.as_obj_id().is_some_and(|oid| {
                get_obj_str_prop(vm, oid, KEY_KIND)
                    .is_some_and(|k| super::webapi_dom_proto::is_detached_dom_kind(&k))
            }) {
                return Err(throw_dom_exception(
                    vm,
                    "NotFoundError",
                    "Failed to execute 'removeChild' on 'Node': \
                     The node to be removed is not a child of this node."
                        .to_string(),
                ));
            }
            return Err(JsTrap::TypeError(
                "Failed to execute 'removeChild' on 'Node': \
                 parameter 1 is not of type 'Node'."
                    .to_string(),
            ));
        }
        "getElementsByTagNameNS" => {
            return Ok(Some(super::webapi_doc::get_elements_by_tag_name_ns_arr(
                vm, id, false, args, doc,
            )?));
        }
        "querySelectorAll" | "getElementsByTagName" | "getElementsByClassName" => {
            let arg = coerce_arg_str(vm, args, 0, doc.as_deref_mut())?;
            return vm.with_doc_ref(doc.as_deref(), |vm, d| {
                let (is_col, ids) = match name {
                    "querySelectorAll" => (false, d.query_selector_all_in(id, &arg)),
                    "getElementsByTagName" => (true, d.get_elements_by_tag_name_in(id, &arg)),
                    _ => (true, d.get_elements_by_class_name_in(id, &arg)),
                };
                Ok(Some(super::webapi_dom_idl_ext::elems_to_collection(vm, is_col, ids)?))
            });
        }
        "getAttributeNode" | "getAttributeNodeNS" | "setAttributeNode"
        | "setAttributeNodeNS" | "removeAttributeNode" => {
            if let Some(res) = super::webapi_dom_idl_ext::try_call_elem_attr_node_op(
                vm, recv, eid, name, args, doc.as_deref_mut(),
            )? {
                return Ok(Some(res));
            }
        }
        "normalize" | "lookupPrefix" | "lookupNamespaceURI" | "isDefaultNamespace"
        | "moveBefore" => {
            if let Some(res) = super::webapi_dom_idl_ext::try_call_live_node_idl_ext(
                vm, id, name, args, doc.as_deref_mut(),
            )? {
                return Ok(Some(res));
            }
        }
        "getBBox" | "getComputedTextLength" | "getTotalLength" | "getPointAtLength" => {
            if let Some(res) = super::webapi_svg_geom::try_call_svg_geom_method(
                vm, id, name, args, doc.as_deref_mut(),
            )? {
                return Ok(Some(res));
            }
        }
        _ => {}
    }
    if has_ce {
        if has_ce_events {
            let _ = flush_ce_reactions_opt(vm, doc.as_deref_mut())?;
        }
        let ce_res = if let Some(attr_res) =
            elem_dispatch_attr_method(vm, doc.as_deref_mut(), eid, name, args)?
        {
            Some(attr_res)
        } else if matches!(
            name,
            "appendChild" | "insertBefore" | "replaceChild" | "remove" | "setText"
        ) {
            let set_text_str = if name == "setText" {
                let w0 = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                Some(if w0 == JsWord::UNDEFINED {
                    String::new()
                } else {
                    vm.to_string_word(w0, doc.as_deref_mut())?
                })
            } else {
                None
            };
            Some(vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                ce_dom_mutation_op(d, id, name, args, set_text_str.as_deref())
            })?)
        } else {
            None
        };
        if let Some(res) = ce_res {
            let _ = flush_ce_reactions_opt(vm, doc)?;
            return Ok(Some(res));
        }
        let tag_opt = doc
            .as_deref()
            .unwrap_or(&vm.detached_dom)
            .element(id)
            .map(|e| e.tag.clone());
        if let Some(tag) = tag_opt {
            let ce_key = format!("{KEY_CE_PREFIX}{tag}");
            if let Some(ctor) = vm.syms.get(&ce_key).and_then(|s| vm.globals.get(&s)).copied() {
                if let Some(res) = try_invoke_ce_method(vm, ctor, recv, name, args, doc)? {
                    return Ok(Some(res));
                }
            }
        }
    }
    Ok(None)
}

pub(super) fn build_attr_obj(
    vm: &mut RegVm,
    eid: u32,
    name: &str,
    value: &str,
) -> Result<JsWord, JsTrap> {
    let attr_obj = alloc_web_obj(vm, "Attr", "Attr")?;
    let name_w = vm.alloc_str(name.to_string());
    let local_name = name.split_once(':').map_or(name, |(_, l)| l);
    let local_w = if local_name == name { name_w } else { vm.alloc_str(local_name.to_string()) };
    let val_w = vm.alloc_str(value.to_string());
    set_obj_props(
        vm,
        attr_obj,
        &[
            ("name", name_w),
            ("localName", local_w),
            ("nodeName", name_w),
            ("value", val_w),
            ("nodeValue", val_w),
            ("textContent", val_w),
            ("specified", JsWord::TRUE),
            ("ownerElement", JsWord::from_elem_id(eid)),
            ("namespaceURI", JsWord::NULL),
            ("prefix", JsWord::NULL),
        ],
    )
}

fn is_nnm_reserved_key(name: &str) -> bool {
    name.starts_with('\x01')
        || name.starts_with(PREFIX_SYM)
        || name.starts_with(PREFIX_SYM_FOR)
        || name.parse::<usize>().is_ok()
        || matches!(
            name,
            "length"
                | "item"
                | "getNamedItem"
                | "getNamedItemNS"
                | "setNamedItem"
                | "setNamedItemNS"
                | "removeNamedItem"
                | "removeNamedItemNS"
                | "toString"
                | "valueOf"
                | "toLocaleString"
                | "hasOwnProperty"
                | "isPrototypeOf"
                | "propertyIsEnumerable"
                | "constructor"
                | "__proto__"
        )
}

fn parse_canonical_nnm_index(prop: &str) -> Option<usize> {
    if prop == "0" {
        return Some(0);
    }
    if prop.starts_with(|c: char| ('1'..='9').contains(&c))
        && prop.bytes().all(|b| b.is_ascii_digit())
    {
        return prop.parse::<u32>().ok().filter(|&n| n < u32::MAX).map(|n| n as usize);
    }
    None
}

fn collect_elem_attr_pairs(vm: &RegVm, doc: Option<&Document>, eid: u32) -> Vec<(String, String)> {
    doc.unwrap_or(&vm.detached_dom)
        .element(eid as usize)
        .map(|el| el.attrs.iter().map(|a| (a.name.clone(), a.value.clone())).collect())
        .unwrap_or_default()
}

pub(crate) fn make_named_node_map(
    vm: &mut RegVm,
    eid: u32,
    _doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let obj = alloc_web_obj(vm, "NamedNodeMap", "NamedNodeMap")?;
    vm.set_own_slot_name(obj, KEY_NNM_ELEM, JsWord::from_elem_id(eid))?;
    Ok(obj)
}

/// Resolves live indexed (`e[0]`) and non-reserved named (`e["data-k"]`) reads on `NamedNodeMap`.
pub(crate) fn get_named_node_map_live_prop(
    vm: &mut RegVm,
    oid: u32,
    prop: &str,
    doc: Option<&Document>,
) -> Result<Option<JsWord>, JsTrap> {
    let Some(eid) = vm.get_obj_prop_by_name(oid, KEY_NNM_ELEM).and_then(|w| w.as_elem_id()) else {
        return Ok(None);
    };
    let pair = if let Some(idx) = parse_canonical_nnm_index(prop) {
        nnm_find_attr(vm, doc, eid, |attrs| attrs.get(idx))
    } else if !is_nnm_reserved_key(prop) {
        nnm_find_attr(vm, doc, eid, |attrs| {
            attrs
                .iter()
                .find(|a| a.name == prop)
                .or_else(|| attrs.iter().find(|a| a.name.eq_ignore_ascii_case(prop)))
        })
    } else {
        return Ok(None);
    };
    match pair {
        Some((n, v)) => build_attr_obj(vm, eid, &n, &v).map(Some),
        None => Ok(None),
    }
}

pub(super) fn parse_nonneg_index(vm: &RegVm, args: &[JsWord]) -> Option<usize> {
    let idx_n = vm.to_num(args.first().copied().unwrap_or(JsWord::UNDEFINED));
    if idx_n.is_nan() || !idx_n.is_finite() {
        Some(0usize)
    } else if idx_n >= 0.0 && idx_n <= u32::MAX as f64 {
        Some(idx_n.trunc() as usize)
    } else {
        None
    }
}

fn opt_attr_obj(
    vm: &mut RegVm,
    eid: u32,
    pair: Option<(String, String)>,
) -> Result<JsWord, JsTrap> {
    match pair {
        Some((n, v)) => build_attr_obj(vm, eid, &n, &v),
        None => Ok(JsWord::NULL),
    }
}

fn nnm_find_attr(
    vm: &RegVm,
    doc: Option<&Document>,
    eid: u32,
    f: impl FnOnce(&[crate::html_dom::Attr]) -> Option<&crate::html_dom::Attr>,
) -> Option<(String, String)> {
    doc.unwrap_or(&vm.detached_dom)
        .element(eid as usize)
        .and_then(|el| f(&el.attrs))
        .map(|a| (a.name.clone(), a.value.clone()))
}

pub(super) fn call_named_node_map_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(eid) = vm.get_obj_prop_by_name(oid, KEY_NNM_ELEM).and_then(|w| w.as_elem_id()) else {
        return Ok(JsWord::UNDEFINED);
    };
    match name {
        "item" => {
            let pair = parse_nonneg_index(vm, args)
                .and_then(|i| nnm_find_attr(vm, doc.as_deref(), eid, |attrs| attrs.get(i)));
            opt_attr_obj(vm, eid, pair)
        }
        "getNamedItem" => {
            let key = coerce_arg_str(vm, args, 0, doc.as_deref_mut())?;
            let pair = nnm_find_attr(vm, doc.as_deref(), eid, |attrs| {
                attrs.iter().find(|a| a.name == key)
                    .or_else(|| attrs.iter().find(|a| a.name.eq_ignore_ascii_case(&key)))
            });
            opt_attr_obj(vm, eid, pair)
        }
        "getNamedItemNS" => {
            let ns = parse_ns_arg_coerced(vm, args.first().copied(), doc.as_deref_mut())?;
            if args.get(1).is_none_or(|w| w.is_nullish()) {
                return Ok(JsWord::NULL);
            }
            let local = coerce_arg_str(vm, args, 1, doc.as_deref_mut())?;
            let canon = canonical_attr_ns_key(ns.as_deref(), &local);
            let pair = nnm_find_attr(vm, doc.as_deref(), eid, |attrs| {
                attrs.iter().find(|a| a.name.eq_ignore_ascii_case(&canon)).or_else(|| {
                    ns.is_none().then(|| {
                        attrs.iter().find(|a| {
                            a.name.split_once(':').map_or(a.name.as_str(), |p| p.1) == local
                        })
                    }).flatten()
                })
            });
            opt_attr_obj(vm, eid, pair)
        }
        "setNamedItem" | "removeNamedItem" => {
            let (key, next_val) = if name == "setNamedItem" {
                let Some(attr_oid) = args.first().and_then(|w| w.as_obj_id()) else {
                    return Err(JsTrap::TypeError("setNamedItem requires Attr".to_string()));
                };
                let k = get_obj_str_prop(vm, attr_oid, "name").unwrap_or_default();
                let v = get_obj_str_prop(vm, attr_oid, "value").unwrap_or_default();
                (k, Some(v))
            } else {
                (coerce_arg_str(vm, args, 0, doc.as_deref_mut())?, None)
            };
            let prev = vm.with_doc_mut(doc, |_vm, d| {
                let old = d.get_attr(eid as usize, &key).map(str::to_string);
                if let Some(v) = &next_val {
                    let _ = d.set_attr(eid as usize, &key, v);
                } else if old.is_some() {
                    let _ = d.remove_attr(eid as usize, &key);
                }
                Ok(old.map(|v| (key, v)))
            })?;
            opt_attr_obj(vm, eid, prev)
        }
        "Symbol(Symbol.iterator)" => {
            let pairs = collect_elem_attr_pairs(vm, doc.as_deref(), eid);
            let mut items = Vec::with_capacity(pairs.len());
            for (n, v) in pairs {
                items.push(build_attr_obj(vm, eid, &n, &v)?);
            }
            crate::reg_intrinsics::alloc_builtin_iter(vm, items)
        }
        _ => Err(JsTrap::TypeError(format!("unknown NamedNodeMap.{name}"))),
    }
}

