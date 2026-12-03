//! `HTMLScriptElement`, `DOMImplementation`, and `HTMLDocument` WebAPI adapters.

use crate::constants::vm_sentinels::MAX_DOM_NODES;
use crate::constants::webapi::{KEY_DOC_CUR_SCRIPT, KEY_DOC_IMPL, KEY_KIND, RECT_KEYS};
use crate::reg_intrinsics_std::{doc_create_and_upgrade_element_opt, elems_to_arr};
use super::webapi_events::{alloc_web_obj, alloc_web_obj_props, class_id_by_name};
use super::webapi_geom::make_document_range;
use super::webapi_platform::{set_own_prop_slot, set_uniform_prop};
use super::webapi_timers::performance_now_ms;
use super::webapi_tree_walker::make_tree_walker;
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

pub(crate) fn hit_test_elements_at_point(
    vm: &RegVm,
    doc: Option<&Document>,
    root: Option<usize>,
    args: &[JsWord],
) -> Vec<JsWord> {
    let Some(d) = doc else {
        return Vec::new();
    };
    let x = args.first().map_or(f64::NAN, |&w| vm.to_num(w));
    let y = args.get(1).map_or(f64::NAN, |&w| vm.to_num(w));
    if !x.is_finite()
        || !y.is_finite()
        || x < 0.0
        || y < 0.0
        || x >= f64::from(vm.viewport_w)
        || y >= f64::from(vm.viewport_h)
    {
        return Vec::new();
    }
    let start = root.unwrap_or(d.root);
    let mut stack = vec![start];
    let mut hits = Vec::new();
    let mut visited: usize = 0;
    while let Some(nid) = stack.pop() {
        if visited >= 65_536 {
            break;
        }
        visited = visited.saturating_add(1);
        if nid != start && d.element(nid).is_some() {
            let (rx, ry, rw, rh) = vm.elem_layout_rect(d, nid);
            if rw > 0 && rh > 0 {
                let inside = x >= f64::from(rx)
                    && y >= f64::from(ry)
                    && x < f64::from(rx.saturating_add(rw))
                    && y < f64::from(ry.saturating_add(rh));
                if inside {
                    hits.push(JsWord::from_elem_id(nid as u32));
                }
            }
        }
        if let Some(node) = d.node(nid) {
            for &cid in node.children.iter().rev() {
                stack.push(cid);
            }
        }
    }
    hits.reverse();
    hits
}

pub(crate) fn make_or_get_current_script_stub(vm: &mut RegVm) -> Result<JsWord, JsTrap> {
    let sym = vm.syms.intern(KEY_DOC_CUR_SCRIPT);
    if let Some(&cached) = vm.globals.get(&sym) {
        return Ok(cached);
    }
    let obj = alloc_web_obj(vm, "HTMLScriptElement", "HTMLScriptElement")?;
    let tag_w = vm.alloc_str("SCRIPT".to_string());
    let empty_w = vm.alloc_str(String::new());
    let children = vm.alloc_arr(Vec::new())?;
    let child_nodes = vm.alloc_arr(Vec::new())?;
    let ds = vm.alloc_obj(class_id_by_name(vm, "DOMStringMap"))?;
    let st = alloc_web_obj(vm, "CSSStyleDeclaration", "CSSStyleDeclaration")?;
    for (k, v) in [
        ("tagName", tag_w),
        ("nodeName", tag_w),
        ("nodeType", JsWord::from_int(1)),
        ("previousElementSibling", JsWord::NULL),
        ("nextElementSibling", JsWord::NULL),
        ("previousSibling", JsWord::NULL),
        ("nextSibling", JsWord::NULL),
        ("firstChild", JsWord::NULL),
        ("lastChild", JsWord::NULL),
        ("parentElement", JsWord::NULL),
        ("parentNode", JsWord::NULL),
        ("ownerDocument", JsWord::from_host(HostBuiltin::Document)),
        ("isConnected", JsWord::TRUE),
        ("children", children),
        ("childNodes", child_nodes),
        ("async", JsWord::FALSE),
        ("defer", JsWord::FALSE),
        ("type", empty_w),
        ("src", empty_w),
        ("text", empty_w),
        ("textContent", empty_w),
        ("dataset", ds),
        ("style", st),
    ] {
        set_own_prop_slot(vm, obj, k, v)?;
    }
    vm.globals.insert(sym, obj);
    Ok(obj)
}

pub(super) fn call_html_script_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if let Some(res) = super::webapi_dom_nodes::web_elem_event_op(vm, recv, oid, name, args, doc)? {
        return Ok(res);
    }
    match name {
        "remove" | "setAttribute" | "removeAttribute" | "focus" | "blur" | "click"
        | "append" | "prepend" | "before" | "after" | "replaceWith"
        | "insertAdjacentHTML" | "insertAdjacentElement" | "insertAdjacentText" => {
            vm.record_usecounter_host_stub_noop();
            Ok(JsWord::UNDEFINED)
        }
        "getAttribute" | "closest" | "querySelector" | "getRootNode" => {
            vm.record_usecounter_host_stub_noop();
            Ok(JsWord::NULL)
        }
        "hasAttribute" | "toggleAttribute" | "hasAttributes" | "matches"
        | "contains" | "isSameNode" | "isEqualNode" | "hasChildNodes" => Ok(JsWord::FALSE),
        "querySelectorAll" | "getAttributeNames" | "getClientRects" => vm.alloc_arr(Vec::new()),
        "getBoundingClientRect" => {
            let r = vm.alloc_obj(None)?;
            set_uniform_prop(vm, r, RECT_KEYS, JsWord::from_int(0))?;
            Ok(r)
        }
        _ => Err(JsTrap::TypeError(format!("unknown HTMLScriptElement.{name}"))),
    }
}

pub(crate) fn make_or_get_dom_implementation(vm: &mut RegVm) -> Result<JsWord, JsTrap> {
    let sym = vm.syms.intern(KEY_DOC_IMPL);
    if let Some(&cached) = vm.globals.get(&sym) {
        return Ok(cached);
    }
    let obj = vm.alloc_obj(None)?;
    let kw = vm.alloc_str("DOMImplementation".to_string());
    vm.set_obj_prop_name(obj, KEY_KIND, kw)?;
    vm.globals.insert(sym, obj);
    Ok(obj)
}

pub(super) fn call_dom_implementation_method(
    vm: &mut RegVm,
    recv: JsWord,
    _oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "hasFeature" => Ok(JsWord::TRUE),
        "createHTMLDocument" => {
            let title = match args.first().copied().filter(|&w| !w.is_nullish()) {
                Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                None => String::new(),
            };
            let subdoc_id = vm.with_doc_mut(doc, |_vm, d| {
                if d.nodes.len().saturating_add(4) >= MAX_DOM_NODES {
                    return Err(JsTrap::HeapLimitExceeded);
                }
                let subdoc_id = d.create_sub_document(false);
                let html_id = d.create_element("html");
                let head_id = d.create_element("head");
                let body_id = d.create_element("body");
                let _ = d.append_child(subdoc_id, html_id);
                let _ = d.append_child(html_id, head_id);
                let _ = d.append_child(html_id, body_id);
                Ok(subdoc_id)
            })?;
            let eid = subdoc_id as u32;
            let title_w = vm.alloc_str(title);
            let ct_w = vm.alloc_str("text/html".to_string());
            let ready_w = vm.alloc_str("complete".to_string());
            vm.set_elem_expando_by_name(eid, "title", title_w)?;
            vm.set_elem_expando_by_name(eid, "contentType", ct_w)?;
            vm.set_elem_expando_by_name(eid, "readyState", ready_w)?;
            vm.set_elem_expando_by_name(eid, "implementation", recv)?;
            Ok(JsWord::from_elem_id(eid))
        }
        _ => Err(JsTrap::TypeError(format!("unknown DOMImplementation.{name}"))),
    }
}

pub(crate) fn collect_elements_by_name(d: &Document, root: usize, target: &str) -> Vec<usize> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(nid) = stack.pop() {
        if d.get_attr(nid, "name") == Some(target) {
            out.push(nid);
        }
        if let Some(n) = d.node(nid) {
            for &c in n.children.iter().rev() {
                stack.push(c);
            }
        }
    }
    out
}

pub(crate) fn make_created_event(vm: &mut RegVm, ev_type: &str) -> Result<JsWord, JsTrap> {
    let tw = vm.alloc_str(ev_type.to_string());
    let empty_w = vm.alloc_str(String::new());
    let now_ms = performance_now_ms(vm);
    let ev = alloc_web_obj_props(
        vm,
        "Event",
        "Event",
        &[
            ("type", tw),
            ("returnValue", JsWord::TRUE),
            ("eventPhase", JsWord::from_int(0)),
            ("timeStamp", JsWord::from_f64(now_ms)),
            ("key", empty_w),
        ],
    )?;
    set_uniform_prop(
        vm,
        ev,
        &["bubbles", "cancelable", "composed", "defaultPrevented", "cancelBubble", "isTrusted"],
        JsWord::FALSE,
    )?;
    set_uniform_prop(vm, ev, &["target", "currentTarget"], JsWord::NULL)?;
    Ok(ev)
}

pub(super) fn call_html_document_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if let Some(res) =
        super::webapi_dom_nodes::web_elem_event_op(vm, recv, oid, name, args, doc.as_deref_mut())?
    {
        return Ok(res);
    }
    if let Some(res) =
        super::webapi_dom_nodes::call_detached_parent_mutation(vm, recv, oid, name, args)?
    {
        return Ok(res);
    }
    if name == "createTreeWalker" {
        return make_tree_walker(vm, args, doc.as_deref());
    }
    if name == "createEvent" {
        let ev_ty = match args.first().copied() {
            Some(w) => vm.to_string_word(w, doc)?,
            None => String::new(),
        };
        return make_created_event(vm, &ev_ty);
    }
    if name == "createRange" {
        return make_document_range(vm, doc);
    }
    if matches!(name, "createExpression" | "evaluate") {
        return super::webapi_xpath::try_document_xpath_method(vm, name, args, doc)?
            .ok_or_else(|| JsTrap::TypeError(format!("unknown HTMLDocument.{name}")));
    }
    if name == "createElementNS" {
        let qname = match args.get(1).copied() {
            Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
            None => String::new(),
        };
        return doc_create_and_upgrade_element_opt(vm, doc, &qname, true, false);
    }
    let root_id = vm
        .get_obj_prop_by_name(oid, "\x01subdoc_id")
        .and_then(|w| w.as_int())
        .map(|i| i as usize)
        .unwrap_or_else(|| {
            vm.get_obj_prop_by_name(oid, "documentElement")
                .and_then(|w| w.as_elem_id())
                .map_or_else(
                    || doc.as_deref().unwrap_or(&vm.detached_dom).root,
                    |id| id as usize,
                )
        });
    match name {
        "createElement" => {
            let arg = match args.first().copied() {
                Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                None => String::new(),
            };
            doc_create_and_upgrade_element_opt(vm, doc, &arg, false, true)
        }
        "createTextNode" | "createComment" => {
            let arg = match args.first().copied() {
                Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                None => String::new(),
            };
            vm.with_doc_mut(doc, |_vm, d| {
                if d.nodes.len() >= MAX_DOM_NODES {
                    return Err(JsTrap::HeapLimitExceeded);
                }
                let nid = if name == "createTextNode" {
                    d.create_text(&arg)
                } else {
                    d.create_comment(&arg)
                };
                Ok(JsWord::from_elem_id(nid as u32))
            })
        }
        "createDocumentFragment" => vm.with_doc_mut(doc, |_vm, d| {
            if d.nodes.len() >= MAX_DOM_NODES {
                return Err(JsTrap::HeapLimitExceeded);
            }
            Ok(JsWord::from_elem_id(d.create_document_fragment() as u32))
        }),
        "querySelector"
        | "querySelectorAll"
        | "getElementsByTagName"
        | "getElementsByClassName"
        | "getElementsByName"
        | "getElementById" => {
            let arg = match args.first().copied() {
                Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                None => String::new(),
            };
            vm.with_doc_ref(doc.as_deref(), |vm, d| match name {
                "querySelector" => Ok(d
                    .query_selector_all_in(root_id, &arg)
                    .into_iter()
                    .next()
                    .map_or(JsWord::NULL, |id| JsWord::from_elem_id(id as u32))),
                "querySelectorAll" => elems_to_arr(vm, d.query_selector_all_in(root_id, &arg)),
                "getElementsByTagName" => {
                    elems_to_arr(vm, d.get_elements_by_tag_name_in(root_id, &arg))
                }
                "getElementsByClassName" => {
                    elems_to_arr(vm, d.get_elements_by_class_name_in(root_id, &arg))
                }
                "getElementsByName" => {
                    elems_to_arr(vm, collect_elements_by_name(d, root_id, &arg))
                }
                "getElementById" => Ok(d
                    .get_element_by_id_in(root_id, &arg)
                    .map_or(JsWord::NULL, |id| JsWord::from_elem_id(id as u32))),
                _ => unreachable!(),
            })
        }
        "importNode" => {
            let deep = args.get(1).is_some_and(|&w| vm.is_truthy(w));
            if let Some(eid) = args.first().and_then(|&w| w.as_elem_id()) {
                return super::reg_webapi::clone_node_and_upgrade_opt(vm, doc, eid as usize, deep);
            }
            if let Some(obj_id) = args.first().and_then(|&w| w.as_obj_id()) {
                return super::webapi_dom_proto::clone_detached_dom_node(vm, obj_id, deep, 0);
            }
            Ok(args.first().copied().unwrap_or(JsWord::NULL))
        }
        "adoptNode" => Ok(args.first().copied().unwrap_or(JsWord::NULL)),
        "hasFocus" => Ok(JsWord::FALSE),
        "getSelection" => Ok(JsWord::NULL),
        "elementFromPoint" => {
            let hits = vm.with_doc_ref(doc.as_deref(), |vm, d| {
                Ok(hit_test_elements_at_point(vm, Some(d), None, args))
            })?;
            Ok(hits.first().copied().unwrap_or(JsWord::NULL))
        }
        "elementsFromPoint" => {
            let hits = vm.with_doc_ref(doc.as_deref(), |vm, d| {
                Ok(hit_test_elements_at_point(vm, Some(d), None, args))
            })?;
            vm.alloc_arr(hits)
        }
        "getAnimations" => vm.alloc_arr(Vec::new()),
        "compareDocumentPosition" => {
            super::webapi_dom_parser::compare_host_doc_pos(vm, args, doc.as_deref())
        }
        "write" | "writeln" => {
            vm.record_usecounter_host_stub_noop();
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown HTMLDocument.{name}"))),
    }
}

