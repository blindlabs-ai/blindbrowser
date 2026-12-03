//! Element DOM WebAPI method dispatch and `DOMTokenList` (`classList`) adapter.

use crate::constants::vm_sentinels::MAX_DOM_NODES;
use crate::constants::webapi::{KEY_CE_PREFIX, KEY_CL_ELEM, KEY_NNM_ELEM};
use super::webapi_custom_elements::{flush_ce_reactions_opt, try_invoke_ce_method};
use super::webapi_events::{alloc_web_obj, get_obj_str_prop};
use super::webapi_media::{make_animation_obj, throw_dom_exception};
use super::webapi_platform::set_uniform_prop;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

const KEY_ELEM_INTERNALS_MAP: &str = "\x01elem_internals_map";
const VALIDITY_FLAG_KEYS: &[&str] = &[
    "valueMissing",
    "typeMismatch",
    "patternMismatch",
    "tooLong",
    "tooShort",
    "rangeUnderflow",
    "rangeOverflow",
    "stepMismatch",
    "badInput",
    "customError",
];

/// Builds a WHATWG `ElementInternals` instance attached to a live or detached element.
pub(super) fn alloc_element_internals(
    vm: &mut RegVm,
    shadow_root: JsWord,
    form: JsWord,
) -> Result<JsWord, JsTrap> {
    let ei = alloc_web_obj(vm, "ElementInternals", "ElementInternals")?;
    let validity = vm.alloc_obj(None)?;
    set_uniform_prop(vm, validity, VALIDITY_FLAG_KEYS, JsWord::FALSE)?;
    vm.set_obj_prop_name(validity, "valid", JsWord::TRUE)?;
    vm.check_heap()?;
    let sid = vm.sets.len() as u32;
    vm.sets.push(Vec::new());
    let states = JsWord::from_set_id(sid);
    let empty_w = vm.alloc_str(String::new());
    let labels = vm.alloc_arr(Vec::new())?;
    for (k, v) in [
        ("shadowRoot", shadow_root),
        ("form", form),
        ("states", states),
        ("role", JsWord::NULL),
        ("validity", validity),
        ("validationMessage", empty_w),
        ("willValidate", JsWord::FALSE),
        ("labels", labels),
    ] {
        vm.set_obj_prop_name(ei, k, v)?;
    }
    Ok(ei)
}

/// Dispatches `ElementInternals` prototype methods (`setFormValue`, `setValidity`, etc.).
pub(super) fn call_element_internals_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "setFormValue" => {
            let val = args.first().copied().unwrap_or(JsWord::NULL);
            let state = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            vm.set_obj_prop_name(recv, "\x01ei_form_value", val)?;
            vm.set_obj_prop_name(recv, "\x01ei_form_state", state)?;
            Ok(JsWord::UNDEFINED)
        }
        "setValidity" => {
            let flags_oid = args.first().and_then(|w| w.as_obj_id());
            let mut any_invalid = false;
            let mut flag_vals = Vec::with_capacity(VALIDITY_FLAG_KEYS.len());
            for &key in VALIDITY_FLAG_KEYS {
                let on = flags_oid
                    .and_then(|fo| vm.get_obj_prop_by_name(fo, key))
                    .is_some_and(|w| vm.is_truthy(w));
                if on {
                    any_invalid = true;
                }
                flag_vals.push((key, on));
            }
            let msg = args
                .get(1)
                .copied()
                .filter(|w| !w.is_nullish())
                .map(|w| vm.format_word(w))
                .unwrap_or_default();
            if any_invalid && msg.is_empty() {
                return Err(JsTrap::TypeError(
                    "ElementInternals.setValidity requires message when invalid".to_string(),
                ));
            }
            if let Some(val_obj) = vm.get_obj_prop_by_name(oid, "validity") {
                for (key, on) in flag_vals {
                    vm.set_obj_prop_name(val_obj, key, JsWord::from_bool(on))?;
                }
                vm.set_obj_prop_name(val_obj, "valid", JsWord::from_bool(!any_invalid))?;
            }
            let mw = vm.alloc_str(if any_invalid { msg } else { String::new() });
            vm.set_obj_prop_name(recv, "validationMessage", mw)?;
            Ok(JsWord::UNDEFINED)
        }
        "checkValidity" | "reportValidity" => {
            let valid = vm
                .get_obj_prop_by_name(oid, "validity")
                .and_then(|w| w.as_obj_id())
                .and_then(|vo| vm.get_obj_prop_by_name(vo, "valid"))
                .is_none_or(|w| vm.is_truthy(w));
            Ok(JsWord::from_bool(valid))
        }
        _ => Err(JsTrap::TypeError(format!("unknown ElementInternals.{name}"))),
    }
}

fn find_ancestor_form(d: &Document, start: usize) -> JsWord {
    let mut cur = d.node(start).and_then(|n| n.parent);
    let mut hops: usize = 0;
    while let Some(nid) = cur {
        if d.element(nid).is_some_and(|e| e.tag == "form") {
            return JsWord::from_elem_id(nid as u32);
        }
        hops = hops.saturating_add(1);
        if hops >= 512 {
            break;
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
    vm.set_obj_prop_name(map_obj, &key, ei)?;
    Ok(ei)
}

fn collect_assigned_nodes_flat(
    doc: &Document,
    slot_id: usize,
    flatten: bool,
    out: &mut Vec<usize>,
) {
    let mut stack: Vec<(usize, usize)> = vec![(slot_id, 0)];
    let mut steps: usize = 0;
    while let Some((nid, depth)) = stack.pop() {
        if steps >= 4096 {
            break;
        }
        steps = steps.saturating_add(1);
        let should_expand =
            depth == 0 || (flatten && crate::html_dom::dom_shadow::is_slot_element(doc, nid));
        if should_expand {
            if depth < 32 {
                for child in doc.slot_assigned_nodes(nid).into_iter().rev() {
                    stack.push((child, depth.saturating_add(1)));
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

fn coerce_arg_str(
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

fn parse_ns_arg_coerced(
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
    match name {
        "setAttribute" | "setAttributeNS" => {
            let is_ns = name == "setAttributeNS";
            let (key, val_idx) = coerce_attr_key_and_next(vm, args, is_ns, doc.as_deref_mut())?;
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
        "getAttribute" | "getAttributeNS" => {
            let is_ns = name == "getAttributeNS";
            let (key, _) = coerce_attr_key_and_next(vm, args, is_ns, doc.as_deref_mut())?;
            let out = vm.with_doc_ref(doc.as_deref(), |vm, d| {
                Ok(d.get_attr(id, &key).map_or(JsWord::NULL, |v| vm.alloc_str(v.to_string())))
            })?;
            Ok(Some(out))
        }
        "hasAttribute" | "hasAttributeNS" => {
            let is_ns = name == "hasAttributeNS";
            let (key, _) = coerce_attr_key_and_next(vm, args, is_ns, doc.as_deref_mut())?;
            let has = vm.with_doc_ref(doc.as_deref(), |_vm, d| Ok(d.has_attr(id, &key)))?;
            Ok(Some(JsWord::from_bool(has)))
        }
        "removeAttribute" | "removeAttributeNS" => {
            let is_ns = name == "removeAttributeNS";
            let (key, _) = coerce_attr_key_and_next(vm, args, is_ns, doc.as_deref_mut())?;
            vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                let _ = d.remove_attr(id, &key);
                Ok(())
            })?;
            apply_attr_side_effects(vm, doc, eid, &key, None)?;
            Ok(Some(JsWord::UNDEFINED))
        }
        "toggleAttribute" => {
            let k = coerce_arg_str(vm, args, 0, doc.as_deref_mut())?;
            let key = canonical_attr_ns_key(None, &k);
            let force = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED);
            let force = force.map(|w| vm.is_truthy(w));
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
            Ok(Some(JsWord::from_bool(want)))
        }
        _ => Ok(None),
    }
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
            let mut hops: usize = 0;
            while let Some(nid) = cur {
                if nid == cid {
                    return Err(JsTrap::TypeError("appendChild cycle detected".to_string()));
                }
                hops = hops.saturating_add(1);
                if hops >= 512 {
                    break;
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
            let cid = require_elem_arg(args, 0, "removeChild requires Element")?;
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
    if name == "getContext" {
        return Ok(Some(JsWord::NULL));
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
            "elementFromPoint" if is_subdoc => return Ok(Some(JsWord::NULL)),
            "elementsFromPoint" if is_subdoc => return Ok(Some(vm.alloc_arr(Vec::new())?)),
            "elementFromPoint" => {
                let hits = vm.with_doc_ref(doc.as_deref(), |vm, d| {
                    Ok(super::webapi_doc::hit_test_elements_at_point(
                        vm,
                        Some(d),
                        Some(id),
                        args,
                    ))
                })?;
                return Ok(Some(hits.first().copied().unwrap_or(JsWord::NULL)));
            }
            "elementsFromPoint" => {
                let hits = vm.with_doc_ref(doc.as_deref(), |vm, d| {
                    Ok(super::webapi_doc::hit_test_elements_at_point(
                        vm,
                        Some(d),
                        Some(id),
                        args,
                    ))
                })?;
                return Ok(Some(vm.alloc_arr(hits)?));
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
            let sr = vm.with_doc_mut(doc, |_vm, d| d.attach_shadow(id, mode))?;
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
                let mut visited: usize = 0;
                while let Some(nid) = stack.pop() {
                    if visited >= 65_536 {
                        break;
                    }
                    visited = visited.saturating_add(1);
                    if nid != id && d.element(nid).is_some_and(|e| e.id == target_id) {
                        return Ok(Some(nid));
                    }
                    if let Some(node) = d.node(nid) {
                        for &cid in node.children.iter().rev() {
                            stack.push(cid);
                        }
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
            enum ChildArg {
                Elem(usize),
                Text(String),
            }
            let mut coerced = Vec::with_capacity(args.len());
            for &arg in args {
                if let Some(cid) = arg.as_elem_id() {
                    coerced.push(ChildArg::Elem(cid as usize));
                } else if !arg.is_nullish() {
                    coerced.push(ChildArg::Text(vm.to_string_word(arg, doc.as_deref_mut())?));
                }
            }
            let need_ce = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                let mut new_cids = Vec::with_capacity(coerced.len());
                for item in &coerced {
                    match item {
                        ChildArg::Elem(cid) => new_cids.push(*cid),
                        ChildArg::Text(s) => {
                            if d.nodes.len() >= MAX_DOM_NODES {
                                return Err(JsTrap::HeapLimitExceeded);
                            }
                            new_cids.push(d.create_text(s));
                        }
                    }
                }
                let old_children = d.node(id).map(|n| n.children.clone()).unwrap_or_default();
                for old_cid in old_children {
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
            "appendChild" | "insertBefore" | "removeChild" | "replaceChild" | "remove" | "setText"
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

fn sync_dom_token_list_props(
    vm: &mut RegVm,
    obj: JsWord,
    doc: Option<&Document>,
    id: usize,
) -> Result<(), JsTrap> {
    let classes: Vec<String> = doc
        .and_then(|d| d.element(id))
        .map(|e| e.classes.clone())
        .unwrap_or_default();
    let old_len = obj
        .as_obj_id()
        .and_then(|oid| vm.get_obj_prop_by_name(oid, "length"))
        .and_then(|w| w.as_int())
        .unwrap_or(0)
        .max(0) as usize;
    let vw = vm.alloc_str(classes.join(" "));
    vm.set_obj_prop_name(obj, "length", JsWord::from_int(classes.len() as i32))?;
    vm.set_obj_prop_name(obj, "value", vw)?;
    for (i, c) in classes.iter().enumerate() {
        let cw = vm.alloc_str(c.clone());
        vm.set_obj_prop_name(obj, &i.to_string(), cw)?;
    }
    for i in classes.len()..old_len {
        vm.set_obj_prop_name(obj, &i.to_string(), JsWord::UNDEFINED)?;
    }
    Ok(())
}

fn dom_token_list_items(
    vm: &mut RegVm,
    oid: u32,
    eid: u32,
    doc: Option<&Document>,
) -> Vec<JsWord> {
    if let Some(classes) = doc.and_then(|d| d.element(eid as usize)).map(|e| e.classes.clone()) {
        return classes.into_iter().map(|c| vm.alloc_str(c)).collect();
    }
    let len = vm
        .get_obj_prop_by_name(oid, "length")
        .and_then(|w| w.as_int())
        .unwrap_or(0)
        .max(0) as usize;
    (0..len)
        .filter_map(|i| vm.get_obj_prop_by_name(oid, &i.to_string()).filter(|w| *w != JsWord::UNDEFINED))
        .collect()
}

pub(crate) fn make_dom_token_list(
    vm: &mut RegVm,
    eid: u32,
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let obj = alloc_web_obj(vm, "DOMTokenList", "DOMTokenList")?;
    vm.set_obj_prop_name(obj, KEY_CL_ELEM, JsWord::from_elem_id(eid))?;
    let eff_doc = doc.unwrap_or(&vm.detached_dom);
    let classes: Vec<String> = eff_doc
        .element(eid as usize)
        .map(|e| e.classes.clone())
        .unwrap_or_default();
    let vw = vm.alloc_str(classes.join(" "));
    vm.set_obj_prop_name(obj, "length", JsWord::from_int(classes.len() as i32))?;
    vm.set_obj_prop_name(obj, "value", vw)?;
    for (i, c) in classes.iter().enumerate() {
        let cw = vm.alloc_str(c.clone());
        vm.set_obj_prop_name(obj, &i.to_string(), cw)?;
    }
    Ok(obj)
}

pub(super) fn call_dom_token_list_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(eid) = vm.get_obj_prop_by_name(oid, KEY_CL_ELEM).and_then(|w| w.as_elem_id()) else {
        return Ok(JsWord::UNDEFINED);
    };
    match name {
        "values" | "Symbol(Symbol.iterator)" => {
            let items = vm.with_doc_ref(doc.as_deref(), |vm, d| {
                Ok(dom_token_list_items(vm, oid, eid, Some(d)))
            })?;
            return crate::reg_intrinsics::alloc_builtin_iter(vm, items);
        }
        "keys" => {
            let len = vm.with_doc_ref(doc.as_deref(), |vm, d| {
                Ok(dom_token_list_items(vm, oid, eid, Some(d)).len())
            })?;
            let ks: Vec<JsWord> = (0..len).map(|i| JsWord::from_int(i as i32)).collect();
            return crate::reg_intrinsics::alloc_builtin_iter(vm, ks);
        }
        "entries" => {
            let items = vm.with_doc_ref(doc.as_deref(), |vm, d| {
                Ok(dom_token_list_items(vm, oid, eid, Some(d)))
            })?;
            let mut pairs = Vec::with_capacity(items.len());
            for (i, v) in items.into_iter().enumerate() {
                pairs.push(vm.alloc_arr(vec![JsWord::from_int(i as i32), v])?);
            }
            return crate::reg_intrinsics::alloc_builtin_iter(vm, pairs);
        }
        "forEach" => {
            let items = vm.with_doc_ref(doc.as_deref(), |vm, d| {
                Ok(dom_token_list_items(vm, oid, eid, Some(d)))
            })?;
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let this_arg = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            for (i, v) in items.into_iter().enumerate() {
                let _ = vm.call_word(cb, this_arg, &[v, JsWord::from_int(i as i32), recv], doc.as_deref_mut())?;
            }
            return Ok(JsWord::UNDEFINED);
        }
        _ => {}
    }
    let id = eid as usize;
    match name {
        "add" | "remove" => {
            let mut toks = Vec::with_capacity(args.len());
            for i in 0..args.len() {
                toks.push(coerce_arg_str(vm, args, i, doc.as_deref_mut())?);
            }
            vm.with_doc_mut(doc, |vm, d| {
                for t in &toks {
                    let _ = if name == "add" {
                        d.class_list_add(id, t)
                    } else {
                        d.class_list_remove(id, t)
                    };
                }
                sync_dom_token_list_props(vm, recv, Some(d), id)?;
                Ok(JsWord::UNDEFINED)
            })
        }
        "toggle" => {
            let a0 = coerce_arg_str(vm, args, 0, doc.as_deref_mut())?;
            let force = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED);
            let force = force.map(|w| vm.is_truthy(w));
            vm.with_doc_mut(doc, |vm, d| {
                let res = d.class_list_toggle(id, &a0, force);
                sync_dom_token_list_props(vm, recv, Some(d), id)?;
                Ok(JsWord::from_bool(res))
            })
        }
        "replace" => {
            let old_s = coerce_arg_str(vm, args, 0, doc.as_deref_mut())?;
            let new_s = coerce_arg_str(vm, args, 1, doc.as_deref_mut())?;
            let (old_tok, new_tok) = (old_s.trim(), new_s.trim());
            if old_tok.is_empty() || new_tok.is_empty()
                || old_tok.bytes().any(|b| b.is_ascii_whitespace())
                || new_tok.bytes().any(|b| b.is_ascii_whitespace())
            {
                return Ok(JsWord::FALSE);
            }
            vm.with_doc_mut(doc, |vm, d| {
                let Some(mut list) = d.element(id).map(|el| el.classes.clone()) else {
                    return Ok(JsWord::FALSE);
                };
                let Some(pos) = list.iter().position(|c| c == old_tok) else {
                    return Ok(JsWord::FALSE);
                };
                if old_tok != new_tok {
                    if list.iter().any(|c| c == new_tok) {
                        list.remove(pos);
                    } else if let Some(slot) = list.get_mut(pos) {
                        *slot = new_tok.to_string();
                    }
                    let _ = d.set_attr(id, "class", &list.join(" "));
                    sync_dom_token_list_props(vm, recv, Some(d), id)?;
                }
                Ok(JsWord::TRUE)
            })
        }
        "item" => {
            let idx_opt = parse_nonneg_index(vm, args);
            vm.with_doc_ref(doc.as_deref(), |vm, d| {
                Ok(idx_opt.and_then(|i| d.element(id).and_then(|el| el.classes.get(i)))
                    .map_or(JsWord::NULL, |s| vm.alloc_str(s.clone())))
            })
        }
        "contains" => {
            let a0 = coerce_arg_str(vm, args, 0, doc.as_deref_mut())?;
            vm.with_doc_ref(doc.as_deref(), |_vm, d| {
                Ok(JsWord::from_bool(d.class_list_contains(id, &a0)))
            })
        }
        "toString" => vm.with_doc_ref(doc.as_deref(), |vm, d| {
            Ok(vm.alloc_str(d.element(id).map_or_else(String::new, |e| e.classes.join(" "))))
        }),
        _ => Err(JsTrap::TypeError(format!("unknown DOMTokenList.{name}"))),
    }
}

fn build_attr_obj(vm: &mut RegVm, eid: u32, name: &str, value: &str) -> Result<JsWord, JsTrap> {
    let attr_obj = alloc_web_obj(vm, "Attr", "Attr")?;
    let name_w = vm.alloc_str(name.to_string());
    let local_name = name.split_once(':').map_or(name, |(_, l)| l);
    let local_w = if local_name == name {
        name_w
    } else {
        vm.alloc_str(local_name.to_string())
    };
    let val_w = vm.alloc_str(value.to_string());
    let owner = JsWord::from_elem_id(eid);
    for (k, v) in [
        ("name", name_w),
        ("localName", local_w),
        ("nodeName", name_w),
        ("value", val_w),
        ("nodeValue", val_w),
        ("textContent", val_w),
        ("specified", JsWord::TRUE),
        ("ownerElement", owner),
        ("namespaceURI", JsWord::NULL),
        ("prefix", JsWord::NULL),
    ] {
        vm.set_obj_prop_name(attr_obj, k, v)?;
    }
    Ok(attr_obj)
}

fn is_nnm_reserved_key(name: &str) -> bool {
    name.starts_with('\x01')
        || name.parse::<usize>().is_ok()
        || matches!(
            name,
            "length"
                | "item"
                | "getNamedItem"
                | "getNamedItemNS"
                | "setNamedItem"
                | "removeNamedItem"
                | "toString"
                | "valueOf"
                | "constructor"
                | "__proto__"
        )
}

pub(crate) fn make_named_node_map(
    vm: &mut RegVm,
    eid: u32,
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let obj = alloc_web_obj(vm, "NamedNodeMap", "NamedNodeMap")?;
    vm.set_obj_prop_name(obj, KEY_NNM_ELEM, JsWord::from_elem_id(eid))?;
    let attrs: Vec<(String, String)> = doc
        .unwrap_or(&vm.detached_dom)
        .element(eid as usize)
        .map(|e| e.attrs.iter().map(|a| (a.name.clone(), a.value.clone())).collect())
        .unwrap_or_default();
    let len = attrs.len() as i32;
    for (idx, (name, val)) in attrs.iter().enumerate() {
        let attr_obj = build_attr_obj(vm, eid, name, val)?;
        vm.set_obj_prop_name(obj, &idx.to_string(), attr_obj)?;
        if !is_nnm_reserved_key(name) {
            vm.set_obj_prop_name(obj, name, attr_obj)?;
        }
    }
    vm.set_obj_prop_name(obj, "length", JsWord::from_int(len))?;
    Ok(obj)
}

fn parse_nonneg_index(vm: &RegVm, args: &[JsWord]) -> Option<usize> {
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
            let pair = parse_nonneg_index(vm, args).and_then(|i| {
                doc.as_deref()
                    .unwrap_or(&vm.detached_dom)
                    .element(eid as usize)
                    .and_then(|el| el.attrs.get(i))
                    .map(|a| (a.name.clone(), a.value.clone()))
            });
            opt_attr_obj(vm, eid, pair)
        }
        "getNamedItem" => {
            let key = coerce_arg_str(vm, args, 0, doc.as_deref_mut())?;
            let pair = doc
                .as_deref()
                .unwrap_or(&vm.detached_dom)
                .element(eid as usize)
                .and_then(|el| {
                    el.attrs
                        .iter()
                        .find(|a| a.name == key)
                        .or_else(|| el.attrs.iter().find(|a| a.name.eq_ignore_ascii_case(&key)))
                        .map(|a| (a.name.clone(), a.value.clone()))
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
            let pair = doc
                .as_deref()
                .unwrap_or(&vm.detached_dom)
                .element(eid as usize)
                .and_then(|el| {
                    el.attrs
                        .iter()
                        .find(|a| a.name.eq_ignore_ascii_case(&canon))
                        .or_else(|| {
                            ns.is_none().then(|| {
                                el.attrs.iter().find(|a| {
                                    let ln = a
                                        .name
                                        .split_once(':')
                                        .map_or(a.name.as_str(), |p| p.1);
                                    ln == local
                                })
                            }).flatten()
                        })
                        .map(|a| (a.name.clone(), a.value.clone()))
                });
            opt_attr_obj(vm, eid, pair)
        }
        "setNamedItem" => {
            let Some(attr_oid) = args.first().and_then(|w| w.as_obj_id()) else {
                return Err(JsTrap::TypeError("setNamedItem requires Attr".to_string()));
            };
            let aname = get_obj_str_prop(vm, attr_oid, "name").unwrap_or_default();
            let aval = get_obj_str_prop(vm, attr_oid, "value").unwrap_or_default();
            let prev = vm.with_doc_mut(doc, |_vm, d| {
                let old = d.get_attr(eid as usize, &aname).map(str::to_string);
                let _ = d.set_attr(eid as usize, &aname, &aval);
                Ok(old.map(|v| (aname, v)))
            })?;
            opt_attr_obj(vm, eid, prev)
        }
        "removeNamedItem" => {
            let key = coerce_arg_str(vm, args, 0, doc.as_deref_mut())?;
            let prev = vm.with_doc_mut(doc, |_vm, d| {
                let old = d.get_attr(eid as usize, &key).map(str::to_string);
                if old.is_some() {
                    let _ = d.remove_attr(eid as usize, &key);
                }
                Ok(old.map(|v| (key, v)))
            })?;
            opt_attr_obj(vm, eid, prev)
        }
        "Symbol(Symbol.iterator)" => {
            let pairs: Vec<(String, String)> = doc
                .as_deref()
                .unwrap_or(&vm.detached_dom)
                .element(eid as usize)
                .map(|el| el.attrs.iter().map(|a| (a.name.clone(), a.value.clone())).collect())
                .unwrap_or_default();
            let mut items = Vec::with_capacity(pairs.len());
            for (n, v) in pairs {
                items.push(build_attr_obj(vm, eid, &n, &v)?);
            }
            crate::reg_intrinsics::alloc_builtin_iter(vm, items)
        }
        _ => Err(JsTrap::TypeError(format!("unknown NamedNodeMap.{name}"))),
    }
}

