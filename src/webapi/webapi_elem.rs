//! Element DOM WebAPI method dispatch and `DOMTokenList` (`classList`) adapter.

use crate::constants::vm_sentinels::MAX_DOM_NODES;
use crate::constants::webapi::{KEY_CE_PREFIX, KEY_CL_ELEM, KEY_NNM_ELEM};
use super::webapi_custom_elements::{flush_ce_reactions, try_invoke_ce_method};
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

pub(crate) fn clone_node_and_upgrade(
    vm: &mut RegVm,
    d: &mut Document,
    eid: usize,
    deep: bool,
) -> Result<JsWord, JsTrap> {
    let cloned = d.clone_node(eid, deep)?;
    if !d.custom_elements.is_empty() {
        crate::html_dom::dom_shadow::upgrade_subtree_custom_elements(d, cloned);
        let _ = flush_ce_reactions(vm, d)?;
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

fn parse_ns_arg(vm: &RegVm, w: Option<JsWord>) -> Option<String> {
    let word = w.unwrap_or(JsWord::NULL);
    if word.is_nullish() {
        return None;
    }
    let s = vm.format_word(word);
    if s.is_empty() { None } else { Some(s) }
}

fn apply_attr_side_effects(
    vm: &mut RegVm,
    d: &mut Document,
    eid: u32,
    key: &str,
    val: Option<&str>,
) -> Result<(), JsTrap> {
    if key.eq_ignore_ascii_case("style") {
        let _ = super::webapi_cssom::invalidate_css_style_cache(vm, eid, Some(d));
    } else if let Some(v) = val {
        if key.eq_ignore_ascii_case("src") {
            super::webapi_media::on_media_src_assigned(vm, eid as usize, v, Some(d))?;
        }
    }
    Ok(())
}

/// Unified DOM Level 1/2 attribute dispatch over `(ns, local_name)`.
pub(crate) fn elem_dispatch_attr_method(
    vm: &mut RegVm,
    d: &mut Document,
    eid: u32,
    name: &str,
    args: &[JsWord],
) -> Result<Option<JsWord>, JsTrap> {
    let id = eid as usize;
    match name {
        "setAttribute" | "setAttributeNS" => {
            let is_ns = name == "setAttributeNS";
            let ns = if is_ns { parse_ns_arg(vm, args.first().copied()) } else { None };
            let qname_idx = usize::from(is_ns);
            let val_idx = qname_idx + 1;
            let qname = args.get(qname_idx).map(|&w| vm.format_word(w)).unwrap_or_default();
            if qname.is_empty() {
                return Ok(Some(if is_ns { JsWord::UNDEFINED } else { JsWord::FALSE }));
            }
            let val = args.get(val_idx).map(|&w| vm.format_word(w)).unwrap_or_default();
            let key = canonical_attr_ns_key(ns.as_deref(), &qname);
            let changed = d.set_attr(id, &key, &val);
            apply_attr_side_effects(vm, d, eid, &key, Some(&val))?;
            Ok(Some(if is_ns { JsWord::UNDEFINED } else { JsWord::from_bool(changed) }))
        }
        "getAttribute" | "getAttributeNS" => {
            let is_ns = name == "getAttributeNS";
            let ns = if is_ns { parse_ns_arg(vm, args.first().copied()) } else { None };
            let lname = args
                .get(usize::from(is_ns))
                .map(|&w| vm.format_word(w))
                .unwrap_or_default();
            let key = canonical_attr_ns_key(ns.as_deref(), &lname);
            let out = d
                .get_attr(id, &key)
                .map_or(JsWord::NULL, |v| vm.alloc_str(v.to_string()));
            Ok(Some(out))
        }
        "hasAttribute" | "hasAttributeNS" => {
            let is_ns = name == "hasAttributeNS";
            let ns = if is_ns { parse_ns_arg(vm, args.first().copied()) } else { None };
            let lname = args
                .get(usize::from(is_ns))
                .map(|&w| vm.format_word(w))
                .unwrap_or_default();
            let key = canonical_attr_ns_key(ns.as_deref(), &lname);
            Ok(Some(JsWord::from_bool(d.has_attr(id, &key))))
        }
        "removeAttribute" | "removeAttributeNS" => {
            let is_ns = name == "removeAttributeNS";
            let ns = if is_ns { parse_ns_arg(vm, args.first().copied()) } else { None };
            let lname = args
                .get(usize::from(is_ns))
                .map(|&w| vm.format_word(w))
                .unwrap_or_default();
            let key = canonical_attr_ns_key(ns.as_deref(), &lname);
            let _ = d.remove_attr(id, &key);
            apply_attr_side_effects(vm, d, eid, &key, None)?;
            Ok(Some(JsWord::UNDEFINED))
        }
        "toggleAttribute" => {
            let k = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let key = canonical_attr_ns_key(None, &k);
            let exists = d.has_attr(id, &key);
            let force = args
                .get(1)
                .copied()
                .filter(|&w| w != JsWord::UNDEFINED)
                .map(|w| vm.is_truthy(w));
            let want = force.unwrap_or(!exists);
            if want && !exists {
                let _ = d.set_attr(id, &key, "");
            } else if !want && exists {
                let _ = d.remove_attr(id, &key);
                apply_attr_side_effects(vm, d, eid, &key, None)?;
            }
            Ok(Some(JsWord::from_bool(want)))
        }
        _ => Ok(None),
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
    let Some(d) = doc.as_deref_mut() else {
        return Ok(None);
    };
    let id = eid as usize;
    if d.is_shadow_root(id) {
        match name {
            "getSelection" => return Ok(Some(JsWord::NULL)),
            "getAnimations" => return Ok(Some(vm.alloc_arr(Vec::new())?)),
            "elementFromPoint" => {
                let hits = super::webapi_doc::hit_test_elements_at_point(
                    vm, Some(d), Some(id), args,
                );
                return Ok(Some(hits.first().copied().unwrap_or(JsWord::NULL)));
            }
            "elementsFromPoint" => {
                let hits = super::webapi_doc::hit_test_elements_at_point(
                    vm, Some(d), Some(id), args,
                );
                return Ok(Some(vm.alloc_arr(hits)?));
            }
            _ => {}
        }
    }
    if name == "toString"
        && d.element(id).is_some_and(|e| matches!(e.tag.as_str(), "a" | "area"))
    {
        let out = super::webapi_url::resolve_anchor_url_part(
            &vm.page_url,
            d.get_attr(id, "href"),
            "href",
        );
        return Ok(Some(vm.alloc_str(out)));
    }
    match name {
        "attachShadow" => {
            let mode_str = args
                .first()
                .and_then(|w| w.as_obj_id())
                .and_then(|o| get_obj_str_prop(vm, o, "mode"))
                .unwrap_or_default();
            let mode = match mode_str.as_str() {
                "open" => crate::html_dom::dom_shadow::ShadowMode::Open,
                "closed" => crate::html_dom::dom_shadow::ShadowMode::Closed,
                _ => return Err(JsTrap::TypeError("attachShadow requires mode 'open' or 'closed'".to_string())),
            };
            let sr = d.attach_shadow(id, mode)?;
            return Ok(Some(JsWord::from_elem_id(sr as u32)));
        }
        "assignedNodes" | "assignedElements" => {
            let flatten = args
                .first()
                .and_then(|w| w.as_obj_id())
                .and_then(|o| vm.get_obj_prop_by_name(o, "flatten"))
                .is_some_and(|w| vm.is_truthy(w));
            let mut nodes = Vec::new();
            collect_assigned_nodes_flat(d, id, flatten, &mut nodes);
            if name == "assignedElements" {
                nodes.retain(|&nid| d.element(nid).is_some());
            }
            let words: Vec<JsWord> = nodes.into_iter().map(|nid| JsWord::from_elem_id(nid as u32)).collect();
            return Ok(Some(vm.alloc_arr(words)?));
        }
        "getElementById" => {
            let target_id = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            if target_id.is_empty() {
                return Ok(Some(JsWord::NULL));
            }
            let mut stack = vec![id];
            let mut visited: usize = 0;
            while let Some(nid) = stack.pop() {
                if visited >= 65_536 {
                    break;
                }
                visited = visited.saturating_add(1);
                if nid != id && d.element(nid).is_some_and(|e| e.id == target_id) {
                    return Ok(Some(JsWord::from_elem_id(nid as u32)));
                }
                if let Some(node) = d.node(nid) {
                    for &cid in node.children.iter().rev() {
                        stack.push(cid);
                    }
                }
            }
            return Ok(Some(JsWord::NULL));
        }
        "cloneNode" => {
            let deep = args.first().is_some_and(|&w| vm.is_truthy(w));
            return Ok(Some(clone_node_and_upgrade(vm, d, id, deep)?));
        }
        "attachInternals" => {
            return Ok(Some(attach_live_element_internals(vm, d, eid)?));
        }
        "replaceChildren" => {
            let mut new_cids = Vec::with_capacity(args.len());
            for &arg in args {
                if let Some(cid) = arg.as_elem_id() {
                    new_cids.push(cid as usize);
                } else if !arg.is_nullish() {
                    if d.nodes.len() >= MAX_DOM_NODES {
                        return Err(JsTrap::HeapLimitExceeded);
                    }
                    new_cids.push(d.create_text(&vm.format_word(arg)));
                }
            }
            let old_children = d.node(id).map(|n| n.children.clone()).unwrap_or_default();
            for old_cid in old_children {
                let _ = d.remove_child(id, old_cid);
            }
            for new_cid in new_cids {
                let _ = d.append_child(id, new_cid);
            }
            if !d.custom_elements.is_empty() {
                let _ = flush_ce_reactions(vm, d)?;
            }
            return Ok(Some(JsWord::UNDEFINED));
        }
        _ => {}
    }
    if !d.custom_elements.is_empty() {
        if !d.custom_elements.events().is_empty() {
            let _ = flush_ce_reactions(vm, d)?;
        }
        let ce_res = if let Some(attr_res) = elem_dispatch_attr_method(vm, d, eid, name, args)? {
            Some(attr_res)
        } else {
            match name {
                "appendChild" => {
                    let cid = args
                        .first()
                        .and_then(|w| w.as_elem_id())
                        .ok_or_else(|| {
                            JsTrap::TypeError("appendChild requires Element".to_string())
                        })? as usize;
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
                    Some(JsWord::from_elem_id(cid as u32))
                }
                "insertBefore" => {
                    let new_id = args
                        .first()
                        .and_then(|w| w.as_elem_id())
                        .ok_or_else(|| {
                            JsTrap::TypeError("insertBefore requires Element".to_string())
                        })? as usize;
                    let ref_id = args.get(1).and_then(|w| w.as_elem_id()).map(|x| x as usize);
                    let _ = d.insert_before(id, new_id, ref_id)?;
                    Some(JsWord::from_elem_id(new_id as u32))
                }
                "removeChild" => {
                    let cid = args
                        .first()
                        .and_then(|w| w.as_elem_id())
                        .ok_or_else(|| {
                            JsTrap::TypeError("removeChild requires Element".to_string())
                        })? as usize;
                    let _ = d.remove_child(id, cid)?;
                    Some(JsWord::from_elem_id(cid as u32))
                }
                "replaceChild" => {
                    let new_id = args
                        .first()
                        .and_then(|w| w.as_elem_id())
                        .ok_or_else(|| {
                            JsTrap::TypeError("replaceChild requires Element".to_string())
                        })? as usize;
                    let old_id = args
                        .get(1)
                        .and_then(|w| w.as_elem_id())
                        .ok_or_else(|| {
                            JsTrap::TypeError("replaceChild requires old Element".to_string())
                        })? as usize;
                    let _ = d.replace_child(id, new_id, old_id)?;
                    Some(JsWord::from_elem_id(old_id as u32))
                }
                "remove" => {
                    if let Some(pid) = d.node(id).and_then(|n| n.parent) {
                        let _ = d.remove_child(pid, id);
                    }
                    Some(JsWord::UNDEFINED)
                }
                "setText" => {
                    let w0 = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let ok = if w0 == JsWord::UNDEFINED {
                        d.set_text_content_fast(id, "")
                    } else if let Some(sid) = w0.as_str_id() {
                        let s = vm.strings.get(sid as usize).map_or("", String::as_str);
                        d.set_text_content_fast(id, s)
                    } else {
                        let a0 = vm.format_word(w0);
                        d.set_text_content_fast(id, &a0)
                    };
                    Some(JsWord::from_bool(ok))
                }
                _ => None,
            }
        };
        if let Some(res) = ce_res {
            let _ = flush_ce_reactions(vm, d)?;
            return Ok(Some(res));
        }
        if let Some(tag) = d.element(id).map(|e| e.tag.clone()) {
            let ce_key = format!("{KEY_CE_PREFIX}{tag}");
            if let Some(ctor) = vm.syms.get(&ce_key).and_then(|s| vm.globals.get(&s)).copied() {
                if let Some(res) = try_invoke_ce_method(vm, ctor, recv, name, args, d)? {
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
    sync_dom_token_list_props(vm, obj, doc, eid as usize)?;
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
    let Some(eid) = vm.get_obj_prop_by_name(oid, KEY_CL_ELEM).and_then(|w| w.as_elem_id()) else { return Ok(JsWord::UNDEFINED); };
    match name {
        "values" | "Symbol(Symbol.iterator)" => {
            let items = dom_token_list_items(vm, oid, eid, doc.as_deref());
            return crate::reg_intrinsics::alloc_builtin_iter(vm, items);
        }
        "keys" => {
            let len = dom_token_list_items(vm, oid, eid, doc.as_deref()).len();
            let ks: Vec<JsWord> = (0..len).map(|i| JsWord::from_int(i as i32)).collect();
            return crate::reg_intrinsics::alloc_builtin_iter(vm, ks);
        }
        "entries" => {
            let items = dom_token_list_items(vm, oid, eid, doc.as_deref());
            let mut pairs = Vec::with_capacity(items.len());
            for (i, v) in items.into_iter().enumerate() {
                pairs.push(vm.alloc_arr(vec![JsWord::from_int(i as i32), v])?);
            }
            return crate::reg_intrinsics::alloc_builtin_iter(vm, pairs);
        }
        "forEach" => {
            let items = dom_token_list_items(vm, oid, eid, doc.as_deref());
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let this_arg = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            for (i, v) in items.into_iter().enumerate() {
                let _ = vm.call_word(cb, this_arg, &[v, JsWord::from_int(i as i32), recv], doc.as_deref_mut())?;
            }
            return Ok(JsWord::UNDEFINED);
        }
        _ => {}
    }
    let Some(d) = doc else {
        return Ok(match name {
            "contains" | "toggle" | "replace" => JsWord::FALSE,
            "item" => JsWord::NULL,
            _ => JsWord::UNDEFINED,
        });
    };
    let (id, a0) = (eid as usize, args.first().map(|&w| vm.format_word(w)).unwrap_or_default());
    match name {
        "add" | "remove" => {
            for &a in args {
                let t = vm.format_word(a);
                let _ = if name == "add" { d.class_list_add(id, &t) } else { d.class_list_remove(id, &t) };
            }
            sync_dom_token_list_props(vm, recv, Some(d), id)?;
            Ok(JsWord::UNDEFINED)
        }
        "toggle" => {
            let force = args
                .get(1)
                .copied()
                .filter(|&w| w != JsWord::UNDEFINED)
                .map(|w| vm.is_truthy(w));
            let res = d.class_list_toggle(id, &a0, force);
            sync_dom_token_list_props(vm, recv, Some(d), id)?;
            Ok(JsWord::from_bool(res))
        }
        "replace" => {
            let old_tok = a0.trim();
            let new_raw = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            let new_tok = new_raw.trim();
            if old_tok.is_empty()
                || new_tok.is_empty()
                || old_tok.bytes().any(|b| b.is_ascii_whitespace())
                || new_tok.bytes().any(|b| b.is_ascii_whitespace())
            {
                return Ok(JsWord::FALSE);
            }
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
        }
        "item" => {
            let raw_idx = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let idx_n = vm.to_num(raw_idx);
            let idx_opt = if idx_n.is_nan() || !idx_n.is_finite() {
                Some(0usize)
            } else if idx_n >= 0.0 && idx_n <= u32::MAX as f64 {
                Some(idx_n.trunc() as usize)
            } else {
                None
            };
            let out = idx_opt
                .and_then(|i| d.element(id).and_then(|el| el.classes.get(i)))
                .map_or(JsWord::NULL, |s| vm.alloc_str(s.clone()));
            Ok(out)
        }
        "contains" => Ok(JsWord::from_bool(d.class_list_contains(id, &a0))),
        "toString" => Ok(vm.alloc_str(d.element(id).map_or_else(String::new, |e| e.classes.join(" ")))),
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
        .and_then(|d| d.element(eid as usize))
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

fn parse_nnm_index(vm: &RegVm, args: &[JsWord]) -> Option<usize> {
    let raw_idx = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    let idx_n = vm.to_num(raw_idx);
    if idx_n.is_nan() || !idx_n.is_finite() {
        Some(0usize)
    } else if idx_n >= 0.0 && idx_n <= u32::MAX as f64 {
        Some(idx_n.trunc() as usize)
    } else {
        None
    }
}

pub(super) fn call_named_node_map_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(eid) = vm.get_obj_prop_by_name(oid, KEY_NNM_ELEM).and_then(|w| w.as_elem_id()) else {
        return Ok(JsWord::UNDEFINED);
    };
    match name {
        "item" => {
            let idx_opt = parse_nnm_index(vm, args);
            if let Some(d) = doc {
                let pair = idx_opt.and_then(|i| {
                    d.element(eid as usize)
                        .and_then(|el| el.attrs.get(i))
                        .map(|a| (a.name.clone(), a.value.clone()))
                });
                return match pair {
                    Some((n, v)) => build_attr_obj(vm, eid, &n, &v),
                    None => Ok(JsWord::NULL),
                };
            }
            Ok(idx_opt
                .and_then(|i| vm.get_obj_prop_by_name(oid, &i.to_string()))
                .unwrap_or(JsWord::NULL))
        }
        "getNamedItem" => {
            let key = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            if let Some(d) = doc {
                let pair = d.element(eid as usize).and_then(|el| {
                    el.attrs
                        .iter()
                        .find(|a| a.name == key)
                        .or_else(|| el.attrs.iter().find(|a| a.name.eq_ignore_ascii_case(&key)))
                        .map(|a| (a.name.clone(), a.value.clone()))
                });
                return match pair {
                    Some((n, v)) => build_attr_obj(vm, eid, &n, &v),
                    None => Ok(JsWord::NULL),
                };
            }
            Ok(vm
                .get_obj_prop_by_name(oid, &key)
                .filter(|&w| w.as_obj_id().is_some())
                .unwrap_or(JsWord::NULL))
        }
        "getNamedItemNS" => {
            let ns = parse_ns_arg(vm, args.first().copied());
            let local = args
                .get(1)
                .copied()
                .filter(|w| !w.is_nullish())
                .map(|w| vm.format_word(w));
            let Some(local) = local else {
                return Ok(JsWord::NULL);
            };
            let canon = canonical_attr_ns_key(ns.as_deref(), &local);
            if let Some(d) = doc {
                let pair = d.element(eid as usize).and_then(|el| {
                    el.attrs
                        .iter()
                        .find(|a| a.name.eq_ignore_ascii_case(&canon))
                        .or_else(|| {
                            (ns.is_none()).then(|| {
                                el.attrs.iter().find(|a| {
                                    let tail = a.name.split_once(':');
                                    tail.map_or(a.name.as_str(), |(_, l)| l) == local
                                })
                            }).flatten()
                        })
                        .map(|a| (a.name.clone(), a.value.clone()))
                });
                return match pair {
                    Some((n, v)) => build_attr_obj(vm, eid, &n, &v),
                    None => Ok(JsWord::NULL),
                };
            }
            Ok(JsWord::NULL)
        }
        "setNamedItem" => {
            let Some(attr_oid) = args.first().and_then(|w| w.as_obj_id()) else {
                return Err(JsTrap::TypeError("setNamedItem requires Attr".to_string()));
            };
            let aname = get_obj_str_prop(vm, attr_oid, "name").unwrap_or_default();
            let aval = get_obj_str_prop(vm, attr_oid, "value").unwrap_or_default();
            let prev = if let Some(d) = doc {
                let old = d.get_attr(eid as usize, &aname).map(str::to_string);
                let _ = d.set_attr(eid as usize, &aname, &aval);
                old
            } else {
                None
            };
            match prev {
                Some(old_v) => build_attr_obj(vm, eid, &aname, &old_v),
                None => Ok(JsWord::NULL),
            }
        }
        "removeNamedItem" => {
            let key = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            if let Some(d) = doc {
                if let Some(old_v) = d.get_attr(eid as usize, &key).map(str::to_string) {
                    let _ = d.remove_attr(eid as usize, &key);
                    return build_attr_obj(vm, eid, &key, &old_v);
                }
            }
            Ok(JsWord::NULL)
        }
        "Symbol(Symbol.iterator)" => {
            let pairs: Vec<(String, String)> = doc
                .and_then(|d| d.element(eid as usize))
                .map(|el| el.attrs.iter().map(|a| (a.name.clone(), a.value.clone())).collect())
                .unwrap_or_default();
            let items = if !pairs.is_empty() {
                let mut out = Vec::with_capacity(pairs.len());
                for (n, v) in pairs {
                    out.push(build_attr_obj(vm, eid, &n, &v)?);
                }
                out
            } else {
                let len = vm
                    .get_obj_prop_by_name(oid, "length")
                    .and_then(|w| w.as_int())
                    .unwrap_or(0)
                    .max(0) as usize;
                let mut out = Vec::with_capacity(len);
                for i in 0..len {
                    if let Some(aw) = vm.get_obj_prop_by_name(oid, &i.to_string()) {
                        out.push(aw);
                    }
                }
                out
            };
            crate::reg_intrinsics::alloc_builtin_iter(vm, items)
        }
        _ => Err(JsTrap::TypeError(format!("unknown NamedNodeMap.{name}"))),
    }
}

