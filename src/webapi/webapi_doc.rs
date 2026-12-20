//! `HTMLScriptElement`, `DOMImplementation`, and `HTMLDocument` WebAPI adapters.

use crate::constants::vm_sentinels::MAX_DOM_NODES;
use crate::constants::webapi::{KEY_DOC_CUR_SCRIPT, KEY_DOC_IMPL, RECT_KEYS};
use crate::reg_intrinsics_std::doc_create_and_upgrade_element_opt;
use super::webapi_dom_nodes::init_char_data_common;
use super::webapi_events::{alloc_web_obj, class_id_by_name, init_event_slots};
use super::webapi_geom::make_document_range;
use super::webapi_media::throw_dom_exception;
use super::webapi_platform::{set_own_prop_slot, set_uniform_prop};
use super::webapi_tree_walker::make_tree_walker;
use crate::html_dom::{Document, HtmlNamespace};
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
    let children = super::webapi_dom_idl_ext::make_html_collection(vm, Vec::new())?;
    let child_nodes = super::webapi_dom_idl_ext::make_node_list(vm, Vec::new())?;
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
        "querySelectorAll" => super::webapi_dom_idl_ext::make_node_list(vm, Vec::new()),
        "getAttributeNames" | "getClientRects" => vm.alloc_arr(Vec::new()),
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
    let obj = alloc_web_obj(vm, "DOMImplementation", "DOMImplementation")?;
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
        "createDocumentType" => {
            let qname = match args.first().copied() {
                Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                None => String::new(),
            };
            if qname.trim().is_empty() {
                return Err(JsTrap::TypeError(
                    "InvalidCharacterError: DocumentType qualifiedName must be non-empty"
                        .to_string(),
                ));
            }
            let pub_id = match args.get(1).copied() {
                Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                None => String::new(),
            };
            let sys_id = match args.get(2).copied() {
                Some(w) => vm.to_string_word(w, doc)?,
                None => String::new(),
            };
            let dt = alloc_web_obj(vm, "DocumentType", "DocumentType")?;
            let nw = vm.alloc_str(qname);
            let pw = vm.alloc_str(pub_id);
            let sw = vm.alloc_str(sys_id);
            set_own_prop_slot(vm, dt, "\x01dt_name", nw)?;
            set_own_prop_slot(vm, dt, "\x01dt_publicId", pw)?;
            set_own_prop_slot(vm, dt, "\x01dt_systemId", sw)?;
            Ok(dt)
        }
        "createDocument" => {
            let ns_uri = match args.first().copied().filter(|&w| !w.is_nullish()) {
                Some(w) => Some(vm.to_string_word(w, doc.as_deref_mut())?),
                None => None,
            };
            let qname = match args.get(1).copied().filter(|&w| !w.is_nullish()) {
                Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                None => String::new(),
            };
            let doctype = args.get(2).copied().filter(|&w| !w.is_nullish());
            let subdoc_id = vm.with_doc_mut(doc, |_vm, d| {
                if d.nodes.len().saturating_add(2) >= MAX_DOM_NODES {
                    return Err(JsTrap::HeapLimitExceeded);
                }
                let subdoc_id = d.create_sub_document(true);
                let trimmed = qname.trim();
                if !trimmed.is_empty() {
                    let ns = HtmlNamespace::from_uri(ns_uri.as_deref());
                    let root_el = d.create_element_raw(trimmed, true);
                    if let Some(el) = d.element_mut(root_el) {
                        el.namespace = ns;
                    }
                    let _ = d.append_child(subdoc_id, root_el);
                }
                Ok(subdoc_id)
            })?;
            let eid = subdoc_id as u32;
            let ct = match ns_uri.as_deref() {
                Some("http://www.w3.org/1999/xhtml") => "application/xhtml+xml",
                Some("http://www.w3.org/2000/svg") => "image/svg+xml",
                _ => "application/xml",
            };
            let ct_w = vm.alloc_str(ct.to_string());
            let ready_w = vm.alloc_str("complete".to_string());
            vm.set_elem_expando_by_name(eid, "contentType", ct_w)?;
            vm.set_elem_expando_by_name(eid, "readyState", ready_w)?;
            vm.set_elem_expando_by_name(eid, "implementation", recv)?;
            if let Some(dt_w) = doctype {
                vm.set_elem_expando_by_name(eid, "\x01subdoc_doctype", dt_w)?;
            }
            Ok(JsWord::from_elem_id(eid))
        }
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

pub(crate) fn doc_create_cdata_section(
    vm: &mut RegVm,
    is_xml: bool,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if !is_xml {
        return Err(throw_dom_exception(
            vm,
            "NotSupportedError",
            "Failed to execute 'createCDATASection' on 'Document': \
             Operation is not supported on HTML documents."
                .to_string(),
        ));
    }
    let data = match args.first().copied() {
        Some(w) => vm.to_string_word(w, doc)?,
        None => String::new(),
    };
    let dw = vm.alloc_str(data);
    let obj = alloc_web_obj(vm, "CDATASection", "CDATASection")?;
    init_char_data_common(vm, obj, "CDATASection", "#cdata-section", 4, &[dw])?;
    Ok(obj)
}

pub(crate) fn doc_create_processing_instruction(
    vm: &mut RegVm,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let target = match args.first().copied() {
        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
        None => String::new(),
    };
    if target.is_empty() {
        return Err(throw_dom_exception(
            vm,
            "InvalidCharacterError",
            "ProcessingInstruction target must be non-empty".to_string(),
        ));
    }
    let data = match args.get(1).copied() {
        Some(w) => vm.to_string_word(w, doc)?,
        None => String::new(),
    };
    let tw = vm.alloc_str(target.clone());
    let dw = vm.alloc_str(data);
    let obj = alloc_web_obj(vm, "ProcessingInstruction", "ProcessingInstruction")?;
    init_char_data_common(vm, obj, "ProcessingInstruction", &target, 7, &[dw])?;
    set_own_prop_slot(vm, obj, "target", tw)?;
    Ok(obj)
}

pub(crate) fn get_elements_by_tag_name_ns_arr(
    vm: &mut RegVm,
    root_id: usize,
    include_root: bool,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let ns_arg = match args.first().copied().filter(|w| !w.is_nullish()) {
        Some(w) => {
            let s = vm.to_string_word(w, doc.as_deref_mut())?;
            if s.is_empty() { None } else { Some(s) }
        }
        None => None,
    };
    let local = match args.get(1).copied() {
        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
        None => String::new(),
    };
    let want_ns = ns_arg.as_deref().map(|s| HtmlNamespace::from_uri(Some(s)));
    let any_ns = ns_arg.as_deref() == Some("*");
    let any_local = local == "*";
    vm.with_doc_ref(doc.as_deref(), |vm, d| {
        let mut hits = Vec::new();
        let mut stack = vec![root_id];
        while let Some(nid) = stack.pop() {
            if (include_root || nid != root_id) && d.element(nid).is_some() {
                if let Some(el) = d.element(nid) {
                    let ns_ok = any_ns
                        || match (&want_ns, &el.namespace) {
                            (None, HtmlNamespace::Html) => false,
                            (None, _) => false,
                            (Some(w), cur) => w == cur,
                        };
                    let loc_ok = any_local
                        || if el.namespace == HtmlNamespace::Html {
                            el.tag.eq_ignore_ascii_case(&local)
                        } else {
                            el.tag == local
                        };
                    if ns_ok && loc_ok {
                        hits.push(nid);
                    }
                }
            }
            if let Some(n) = d.node(nid) {
                for &cid in n.children.iter().rev() {
                    stack.push(cid);
                }
            }
        }
        super::webapi_dom_idl_ext::elems_to_collection(vm, true, hits)
    })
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
    let ev = alloc_web_obj(vm, "Event", "Event")?;
    init_event_slots(
        vm,
        ev,
        tw,
        JsWord::FALSE,
        JsWord::FALSE,
        JsWord::FALSE,
        false,
        None,
    )?;
    set_own_prop_slot(vm, ev, "key", empty_w)?;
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
        let ns_uri = match args.first().copied().filter(|&w| !w.is_nullish()) {
            Some(w) => Some(vm.to_string_word(w, doc.as_deref_mut())?),
            None => None,
        };
        let qname = match args.get(1).copied() {
            Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
            None => String::new(),
        };
        let elem_w = doc_create_and_upgrade_element_opt(
            vm,
            doc.as_deref_mut(),
            &qname,
            true,
            false,
        )?;
        let ns = crate::html_dom::HtmlNamespace::from_uri(ns_uri.as_deref());
        if ns != crate::html_dom::HtmlNamespace::Html {
            if let Some(eid) = elem_w.as_elem_id() {
                let local_q = qname.split_once(':').map_or(qname.as_str(), |(_, l)| l);
                vm.with_doc_mut(doc, |_vm, d| {
                    if let Some(el) = d.element_mut(eid as usize) {
                        el.namespace = ns;
                        if el.tag.eq_ignore_ascii_case(local_q) {
                            el.tag = local_q.to_string();
                        }
                    }
                    Ok(())
                })?;
            }
        }
        return Ok(elem_w);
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
        "createCDATASection" => {
            let is_xml = doc.as_deref().unwrap_or(&vm.detached_dom).is_xml_node(root_id);
            doc_create_cdata_section(vm, is_xml, args, doc)
        }
        "createProcessingInstruction" => doc_create_processing_instruction(vm, args, doc),
        "getElementsByTagNameNS" => {
            get_elements_by_tag_name_ns_arr(vm, root_id, false, args, doc)
        }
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
                "querySelectorAll" => super::webapi_dom_idl_ext::elems_to_collection(
                    vm,
                    false,
                    d.query_selector_all_in(root_id, &arg),
                ),
                "getElementsByTagName" => super::webapi_dom_idl_ext::elems_to_collection(
                    vm,
                    true,
                    d.get_elements_by_tag_name_in(root_id, &arg),
                ),
                "getElementsByClassName" => super::webapi_dom_idl_ext::elems_to_collection(
                    vm,
                    true,
                    d.get_elements_by_class_name_in(root_id, &arg),
                ),
                "getElementsByName" => super::webapi_dom_idl_ext::elems_to_collection(
                    vm,
                    false,
                    collect_elements_by_name(d, root_id, &arg),
                ),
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
        "createAttribute" => super::webapi_dom_idl_ext::doc_create_attribute(vm, false, args, doc),
        "createAttributeNS" => super::webapi_dom_idl_ext::doc_create_attribute(vm, true, args, doc),
        "createNodeIterator" => super::webapi_dom_idl_ext::doc_create_node_iterator(vm, args),
        "createNSResolver" => super::webapi_dom_idl_ext::doc_create_ns_resolver(vm, args),
        "normalize" | "lookupPrefix" | "lookupNamespaceURI" | "isDefaultNamespace"
        | "moveBefore" => super::webapi_dom_idl_ext::try_call_live_node_idl_ext(
            vm, root_id, name, args, doc,
        )?
        .ok_or_else(|| JsTrap::TypeError(format!("unknown HTMLDocument.{name}"))),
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

