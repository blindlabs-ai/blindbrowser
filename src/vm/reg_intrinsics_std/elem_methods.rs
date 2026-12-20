//! DOM Node/Element/SubDocument method dispatch extracted from std_methods.

use crate::constants::vm_sentinels::MAX_DOM_NODES;
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

/// Shared WHATWG DOM `Node` tree mutation & query methods for `Element` and `Document`.
pub(super) fn call_node_tree_method(
    vm: &mut RegVm,
    recv: JsWord,
    id: usize,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    let out = match name {
        "isSameNode" | "isEqualNode" => JsWord::from_bool(args.first().copied() == Some(recv)),
        "hasChildNodes" => vm.with_doc_ref(doc.as_deref(), |_vm, d| {
            Ok(JsWord::from_bool(d.node(id).is_some_and(|n| !n.children.is_empty())))
        })?,
        "getRootNode" => {
            let composed = args
                .first()
                .and_then(|w| w.as_obj_id())
                .and_then(|o| vm.get_obj_prop_by_name(o, "composed"))
                .is_some_and(|w| vm.is_truthy(w));
            vm.with_doc_ref(doc.as_deref(), |_vm, d| Ok(doc_root_node_opts(d, id, composed)))?
        }
        "appendChild" => {
            let cid = args.first().and_then(|w| w.as_elem_id()).ok_or_else(|| {
                JsTrap::TypeError("appendChild requires Element".to_string())
            })? as usize;
            vm.with_doc_mut(doc, |_vm, d| {
                let mut cur = Some(id);
                let mut hops: usize = 0;
                while let Some(nid) = cur {
                    if nid == cid {
                        return Err(JsTrap::TypeError("appendChild cycle detected".to_string()));
                    }
                    hops = hops.saturating_add(1);
                    if hops >= 512 {
                        return Err(JsTrap::TypeError(
                            "appendChild ancestor depth exceeded".to_string(),
                        ));
                    }
                    cur = d.node(nid).and_then(|n| n.parent);
                }
                if !d.append_child(id, cid) {
                    return Err(JsTrap::TypeError("appendChild failed".to_string()));
                }
                Ok(JsWord::from_elem_id(cid as u32))
            })?
        }
        "removeChild" => {
            let cid = args.first().and_then(|w| w.as_elem_id()).ok_or_else(|| {
                JsTrap::TypeError("removeChild requires Element".to_string())
            })? as usize;
            vm.with_doc_mut(doc, |_vm, d| {
                let _ = d.remove_child(id, cid)?;
                Ok(JsWord::from_elem_id(cid as u32))
            })?
        }
        "insertBefore" => {
            let new_id = args.first().and_then(|w| w.as_elem_id()).ok_or_else(|| {
                JsTrap::TypeError("insertBefore requires Element".to_string())
            })? as usize;
            let ref_id = args.get(1).and_then(|w| w.as_elem_id()).map(|x| x as usize);
            vm.with_doc_mut(doc, |_vm, d| {
                let _ = d.insert_before(id, new_id, ref_id)?;
                Ok(JsWord::from_elem_id(new_id as u32))
            })?
        }
        "replaceChild" => {
            let new_id = args.first().and_then(|w| w.as_elem_id()).ok_or_else(|| {
                JsTrap::TypeError("replaceChild requires Element".to_string())
            })? as usize;
            let old_id = args.get(1).and_then(|w| w.as_elem_id()).ok_or_else(|| {
                JsTrap::TypeError("replaceChild requires old Element".to_string())
            })? as usize;
            vm.with_doc_mut(doc, |_vm, d| {
                let _ = d.replace_child(id, new_id, old_id)?;
                Ok(JsWord::from_elem_id(old_id as u32))
            })?
        }
        "cloneNode" => {
            let deep = args.first().is_some_and(|&w| vm.is_truthy(w));
            crate::reg_intrinsics::reg_webapi::clone_node_and_upgrade_opt(vm, doc, id, deep)?
        }
        "contains" => {
            let arg0 = args.first().copied();
            let target_elem = arg0.and_then(|w| w.as_elem_id()).map(|x| x as usize);
            let is_doc_arg = arg0.is_some_and(|w| w.as_host() == Some(HostBuiltin::Document));
            if target_elem.is_none() && !is_doc_arg {
                return Ok(Some(JsWord::FALSE));
            }
            vm.with_doc_ref(doc.as_deref(), |_vm, d| {
                let target = target_elem.unwrap_or(d.root);
                let mut cur = Some(target);
                let mut hops: usize = 0;
                while let Some(nid) = cur {
                    if nid == id {
                        return Ok(JsWord::TRUE);
                    }
                    hops = hops.saturating_add(1);
                    if hops >= 512 {
                        break;
                    }
                    cur = d.node(nid).and_then(|n| n.parent);
                }
                Ok(JsWord::FALSE)
            })?
        }
        _ => return Ok(None),
    };
    Ok(Some(out))
}

use super::dom_events_fetch::{
    apply_char_data_method, coerce_child_args, doc_create_and_upgrade_element_opt,
    doc_create_element_ns_opt, doc_create_xml_element_checked, doc_root_node_opts,
    elem_append_prepend_coerced, elem_sibling_mutate_coerced, register_listener,
    remove_listener,
};

pub(super) fn is_elem_webapi_native_method(name: &str) -> bool {
    matches!(
        name,
        "getContext"
            | "animate"
            | "attachShadow"
            | "assignedNodes"
            | "assignedElements"
            | "getElementById"
            | "cloneNode"
            | "attachInternals"
            | "replaceChildren"
            | "appendChild"
            | "insertBefore"
            | "removeChild"
            | "replaceChild"
            | "remove"
            | "setText"
            | "setAttribute"
            | "setAttributeNS"
            | "getAttribute"
            | "getAttributeNS"
            | "hasAttribute"
            | "hasAttributeNS"
            | "removeAttribute"
            | "removeAttributeNS"
            | "toggleAttribute"
            | "toString"
            | "elementFromPoint"
            | "elementsFromPoint"
            | "getSelection"
            | "getAnimations"
            | "querySelectorAll"
            | "getElementsByTagName"
            | "getElementsByTagNameNS"
            | "getElementsByClassName"
            | "getElementsByName"
            | "getAttributeNode"
            | "getAttributeNodeNS"
            | "setAttributeNode"
            | "setAttributeNodeNS"
            | "removeAttributeNode"
            | "normalize"
            | "lookupPrefix"
            | "lookupNamespaceURI"
            | "isDefaultNamespace"
            | "moveBefore"
            | "createAttribute"
            | "createAttributeNS"
            | "createNodeIterator"
            | "createNSResolver"
    )
}

fn opt_dict_bool(vm: &RegVm, opts: Option<JsWord>, key: &str) -> bool {
    opts.and_then(|w| w.as_obj_id())
        .and_then(|o| vm.get_obj_prop_by_name(o, key))
        .is_some_and(|w| vm.is_truthy(w))
}

fn check_visibility_impl(vm: &RegVm, d: &Document, id: usize, opts: Option<JsWord>) -> bool {
    use crate::dom::dom_shadow::is_connected_to_document;
    use crate::html_dom::DomNodeRole;
    use crate::webapi::webapi_cssom_defaults::{is_ua_hidden_tag, read_elem_inline_style_prop};

    if !is_connected_to_document(d, id) {
        return false;
    }
    let check_opacity =
        opt_dict_bool(vm, opts, "checkOpacity") || opt_dict_bool(vm, opts, "opacityProperty");
    let check_vis = opt_dict_bool(vm, opts, "checkVisibilityCSS")
        || opt_dict_bool(vm, opts, "visibilityProperty");
    let cv_auto = opt_dict_bool(vm, opts, "contentVisibilityAuto");
    let mut vis_resolved = false;
    let mut cur = Some(id);
    for _ in 0..512 {
        let Some(nid) = cur else { break };
        let is_self = nid == id;
        let disp = read_elem_inline_style_prop(vm, d, nid, "display", "display");
        if let Some(ref dv) = disp {
            if dv.eq_ignore_ascii_case("none") {
                return false;
            }
            if is_self && dv.eq_ignore_ascii_case("contents") {
                return false;
            }
        } else if d.has_attr(nid, "hidden")
            || d.element(nid).is_some_and(|e| is_ua_hidden_tag(&e.tag))
        {
            return false;
        }
        if !is_self {
            if let Some(cv) =
                read_elem_inline_style_prop(vm, d, nid, "content-visibility", "contentVisibility")
            {
                if cv.eq_ignore_ascii_case("hidden")
                    || (cv_auto && cv.eq_ignore_ascii_case("auto"))
                {
                    return false;
                }
            }
        }
        if check_opacity {
            if let Some(op) = read_elem_inline_style_prop(vm, d, nid, "opacity", "opacity") {
                let num = op
                    .strip_suffix('%')
                    .and_then(|p| p.trim().parse::<f64>().ok().map(|v| v * 0.01))
                    .or_else(|| op.parse::<f64>().ok());
                if num.is_some_and(|v| v.is_finite() && v <= 0.0) {
                    return false;
                }
            }
        }
        if check_vis && !vis_resolved {
            if let Some(vis) = read_elem_inline_style_prop(vm, d, nid, "visibility", "visibility") {
                if vis.eq_ignore_ascii_case("hidden") || vis.eq_ignore_ascii_case("collapse") {
                    return false;
                }
                if vis.eq_ignore_ascii_case("visible") {
                    vis_resolved = true;
                }
            }
        }
        if nid == d.root {
            break;
        }
        cur = d.node(nid).and_then(|n| match n.node_role {
            DomNodeRole::ShadowRoot { host, .. } => Some(host),
            DomNodeRole::SubDocument { .. } => None,
            DomNodeRole::Normal | DomNodeRole::DocumentFragment => n.parent,
        });
    }
    true
}

fn has_hidden_ancestor(d: &Document, id: usize) -> bool {
    let mut cur = Some(id);
    for _ in 0..512 {
        let Some(nid) = cur else { break };
        if d.has_attr(nid, "hidden") {
            return true;
        }
        if let Some(st) = d.get_attr(nid, "style") {
            let low = st.to_ascii_lowercase();
            if low.contains("display:none") || low.contains("display: none") {
                return true;
            }
        }
        if nid == d.root {
            break;
        }
        cur = d.node(nid).and_then(|n| n.parent);
    }
    false
}

fn coerce_opt_str(
    vm: &mut RegVm,
    w: Option<JsWord>,
    doc: Option<&mut Document>,
) -> Result<String, JsTrap> {
    match w {
        Some(val) => vm.to_string_word(val, doc),
        None => Ok(String::new()),
    }
}

fn try_call_subdoc_method(
    vm: &mut RegVm,
    eid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    match name {
        "createElement" => {
            let arg = coerce_opt_str(vm, args.first().copied(), doc.as_deref_mut())?;
            let is_xml = doc.as_deref().unwrap_or(&vm.detached_dom).is_xml_node(eid as usize);
            if is_xml {
                let w = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                    doc_create_xml_element_checked(d, &arg, true)
                })?;
                let _ = crate::reg_intrinsics::reg_webapi::flush_ce_reactions_opt(vm, doc)?;
                Ok(Some(w))
            } else {
                Ok(Some(doc_create_and_upgrade_element_opt(vm, doc, &arg, false, true)?))
            }
        }
        "createElementNS" => Ok(Some(doc_create_element_ns_opt(vm, doc, args)?)),
        "createTextNode" | "createComment" => {
            let arg = coerce_opt_str(vm, args.first().copied(), doc.as_deref_mut())?;
            let w = vm.with_doc_mut(doc, |_vm, d| {
                if d.nodes.len() >= MAX_DOM_NODES {
                    return Err(JsTrap::HeapLimitExceeded);
                }
                let nid = if name == "createTextNode" {
                    d.create_text(&arg)
                } else {
                    d.create_comment(&arg)
                };
                Ok(JsWord::from_elem_id(nid as u32))
            })?;
            Ok(Some(w))
        }
        "createDocumentFragment" => {
            let w = vm.with_doc_mut(doc, |_vm, d| {
                if d.nodes.len() >= MAX_DOM_NODES {
                    return Err(JsTrap::HeapLimitExceeded);
                }
                Ok(JsWord::from_elem_id(d.create_document_fragment() as u32))
            })?;
            Ok(Some(w))
        }
        "importNode" => {
            let deep = args.get(1).is_some_and(|&w| vm.is_truthy(w));
            if let Some(src_id) = args.first().and_then(|&w| w.as_elem_id()) {
                return Ok(Some(crate::reg_intrinsics::reg_webapi::clone_node_and_upgrade_opt(
                    vm,
                    doc,
                    src_id as usize,
                    deep,
                )?));
            }
            Ok(Some(args.first().copied().unwrap_or(JsWord::NULL)))
        }
        "adoptNode" => Ok(Some(args.first().copied().unwrap_or(JsWord::NULL))),
        "createTreeWalker" => Ok(Some(crate::reg_intrinsics::reg_webapi::make_tree_walker(
            vm,
            args,
            doc.as_deref(),
        )?)),
        "createRange" => Ok(Some(crate::reg_intrinsics::reg_webapi::make_document_range(vm, doc)?)),
        "createEvent" => {
            let ty = coerce_opt_str(vm, args.first().copied(), doc)?;
            Ok(Some(crate::reg_intrinsics::reg_webapi::make_created_event(vm, &ty)?))
        }
        "getElementById" => {
            let arg = coerce_opt_str(vm, args.first().copied(), doc.as_deref_mut())?;
            let w = vm.with_doc_ref(doc.as_deref(), |_vm, d| {
                Ok(d.get_element_by_id_in(eid as usize, &arg)
                    .map_or(JsWord::NULL, |id| JsWord::from_elem_id(id as u32)))
            })?;
            Ok(Some(w))
        }
        "getElementsByName" => {
            let arg = coerce_opt_str(vm, args.first().copied(), doc.as_deref_mut())?;
            let w = vm.with_doc_ref(doc.as_deref(), |vm, d| {
                crate::webapi::webapi_dom_idl_ext::elems_to_collection(
                    vm,
                    false,
                    crate::reg_intrinsics::reg_webapi::collect_elements_by_name(
                        d,
                        eid as usize,
                        &arg,
                    ),
                )
            })?;
            Ok(Some(w))
        }
        "hasFocus" => Ok(Some(JsWord::FALSE)),
        "getSelection" | "elementFromPoint" => Ok(Some(JsWord::NULL)),
        "elementsFromPoint" | "getAnimations" => Ok(Some(vm.alloc_arr(Vec::new())?)),
        "write" | "writeln" => {
            vm.record_usecounter_host_stub_noop();
            Ok(Some(JsWord::UNDEFINED))
        }
        _ => Ok(None),
    }
}

fn read_elem_scroll(vm: &mut RegVm, eid: u32, prop: &str) -> f64 {
    let sym = vm.syms.intern(prop);
    vm.get_elem_expando(eid, sym)
        .map(|w| vm.to_num(w))
        .filter(|v| v.is_finite() && *v >= 0.0)
        .unwrap_or(0.0)
}

fn write_elem_scroll(vm: &mut RegVm, eid: u32, x: f64, y: f64) -> Result<(), JsTrap> {
    let sx = if !x.is_finite() || x <= 0.0 { 0.0 } else { x };
    let sy = if !y.is_finite() || y <= 0.0 { 0.0 } else { y };
    vm.set_elem_expando_by_name(eid, "scrollLeft", JsWord::from_num(sx))?;
    vm.set_elem_expando_by_name(eid, "scrollTop", JsWord::from_num(sy))?;
    Ok(())
}

fn direct_children_match(d: &Document, pid: usize, cells: bool) -> Vec<usize> {
    d.node(pid).map_or_else(Vec::new, |n| {
        n.children
            .iter()
            .copied()
            .filter(|&cid| {
                d.element(cid).is_some_and(|e| {
                    if cells {
                        e.tag == "td" || e.tag == "th"
                    } else {
                        e.tag == "tr"
                    }
                })
            })
            .collect()
    })
}

fn first_direct_child_tag(d: &Document, pid: usize, tag: &str) -> Option<usize> {
    d.node(pid).and_then(|n| {
        n.children
            .iter()
            .copied()
            .find(|&cid| d.element(cid).is_some_and(|e| e.tag == tag))
    })
}

fn checked_create_elem(d: &mut Document, tag: &str) -> Result<usize, JsTrap> {
    if d.nodes.len() >= MAX_DOM_NODES {
        return Err(JsTrap::HeapLimitExceeded);
    }
    Ok(d.create_element(tag))
}

fn collect_table_rows(d: &Document, table_id: usize) -> Vec<usize> {
    let mut head_rows = Vec::new();
    let mut body_rows = Vec::new();
    let mut foot_rows = Vec::new();
    let Some(node) = d.node(table_id) else {
        return head_rows;
    };
    for &cid in &node.children {
        let Some(tag) = d.element(cid).map(|e| e.tag.as_str()) else {
            continue;
        };
        match tag {
            "tr" => body_rows.push(cid),
            "thead" => head_rows.extend(direct_children_match(d, cid, false)),
            "tbody" => body_rows.extend(direct_children_match(d, cid, false)),
            "tfoot" => foot_rows.extend(direct_children_match(d, cid, false)),
            _ => {}
        }
    }
    head_rows.extend(body_rows);
    head_rows.extend(foot_rows);
    head_rows
}

fn parse_dom_index(vm: &RegVm, arg: Option<JsWord>, default_val: i64) -> i64 {
    match arg {
        None => default_val,
        Some(w) if w == JsWord::UNDEFINED => default_val,
        Some(w) => {
            let n = vm.to_num(w);
            if n.is_finite() {
                n.trunc() as i64
            } else {
                0
            }
        }
    }
}

fn insert_child_at(
    d: &mut Document,
    parent: usize,
    idx: i64,
    items: &[usize],
    child_tag: &str,
) -> Result<JsWord, JsTrap> {
    if idx < -1 || idx > items.len() as i64 {
        return Err(JsTrap::TypeError("IndexSizeError".to_string()));
    }
    let cid = checked_create_elem(d, child_tag)?;
    if idx == -1 || idx as usize == items.len() {
        let _ = d.append_child(parent, cid);
    } else {
        let _ = d.insert_before(parent, cid, Some(items[idx as usize]))?;
    }
    Ok(JsWord::from_elem_id(cid as u32))
}

fn delete_child_at(d: &mut Document, idx: i64, items: &[usize]) -> Result<JsWord, JsTrap> {
    if idx < -1 || idx >= items.len() as i64 {
        return Err(JsTrap::TypeError("IndexSizeError".to_string()));
    }
    let target = if idx == -1 {
        if items.is_empty() {
            return Ok(JsWord::UNDEFINED);
        }
        items.len() - 1
    } else {
        idx as usize
    };
    let cid = items[target];
    if let Some(pid) = d.node(cid).and_then(|n| n.parent) {
        let _ = d.remove_child(pid, cid)?;
    }
    Ok(JsWord::UNDEFINED)
}

fn insert_table_row(d: &mut Document, table_id: usize, idx: i64) -> Result<JsWord, JsTrap> {
    let rows = collect_table_rows(d, table_id);
    if idx < -1 || idx > rows.len() as i64 {
        return Err(JsTrap::TypeError("IndexSizeError".to_string()));
    }
    if idx == -1 || idx as usize == rows.len() {
        let last_tb = d.node(table_id).and_then(|n| {
            n.children
                .iter()
                .copied()
                .rev()
                .find(|&cid| d.element(cid).is_some_and(|e| e.tag == "tbody"))
        });
        let tb = match last_tb {
            Some(existing) => existing,
            None => {
                if d.nodes.len().saturating_add(2) > MAX_DOM_NODES {
                    return Err(JsTrap::HeapLimitExceeded);
                }
                let created = d.create_element("tbody");
                let _ = d.append_child(table_id, created);
                created
            }
        };
        let tr = checked_create_elem(d, "tr")?;
        let _ = d.append_child(tb, tr);
        return Ok(JsWord::from_elem_id(tr as u32));
    }
    let ref_row = rows[idx as usize];
    let target_parent = d.node(ref_row).and_then(|n| n.parent).unwrap_or(table_id);
    let tr = checked_create_elem(d, "tr")?;
    let _ = d.insert_before(target_parent, tr, Some(ref_row))?;
    Ok(JsWord::from_elem_id(tr as u32))
}

fn try_call_elem_table_method(
    vm: &mut RegVm,
    id: usize,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let is_insert = name == "insertRow" || name == "insertCell";
    let idx = parse_dom_index(vm, args.first().copied(), if is_insert { -1 } else { 0 });
    vm.with_doc_mut(doc, |_vm, d| {
        let tag = d.element(id).map_or("", |e| e.tag.as_str());
        match (tag, name) {
            ("table", "createTHead") => {
                if let Some(cid) = first_direct_child_tag(d, id, "thead") {
                    return Ok(JsWord::from_elem_id(cid as u32));
                }
                let ref_id = d.node(id).and_then(|n| {
                    n.children.iter().copied().find(|&cid| {
                        d.element(cid)
                            .is_some_and(|e| e.tag != "caption" && e.tag != "colgroup")
                    })
                });
                let th = checked_create_elem(d, "thead")?;
                if let Some(r) = ref_id {
                    let _ = d.insert_before(id, th, Some(r))?;
                } else {
                    let _ = d.append_child(id, th);
                }
                Ok(JsWord::from_elem_id(th as u32))
            }
            ("table", "createTBody") => {
                let ref_id = d.node(id).and_then(|n| {
                    let pos = n
                        .children
                        .iter()
                        .rposition(|&cid| d.element(cid).is_some_and(|e| e.tag == "tbody"))?;
                    n.children.get(pos + 1).copied()
                });
                let tb = checked_create_elem(d, "tbody")?;
                if let Some(r) = ref_id {
                    let _ = d.insert_before(id, tb, Some(r))?;
                } else {
                    let _ = d.append_child(id, tb);
                }
                Ok(JsWord::from_elem_id(tb as u32))
            }
            ("table", "createTFoot") => {
                if let Some(cid) = first_direct_child_tag(d, id, "tfoot") {
                    return Ok(JsWord::from_elem_id(cid as u32));
                }
                let tf = checked_create_elem(d, "tfoot")?;
                let _ = d.append_child(id, tf);
                Ok(JsWord::from_elem_id(tf as u32))
            }
            ("table", "createCaption") => {
                if let Some(cid) = first_direct_child_tag(d, id, "caption") {
                    return Ok(JsWord::from_elem_id(cid as u32));
                }
                let first = d.node(id).and_then(|n| n.children.first().copied());
                let cap = checked_create_elem(d, "caption")?;
                if let Some(r) = first {
                    let _ = d.insert_before(id, cap, Some(r))?;
                } else {
                    let _ = d.append_child(id, cap);
                }
                Ok(JsWord::from_elem_id(cap as u32))
            }
            ("table", "deleteTHead" | "deleteTFoot" | "deleteCaption") => {
                let target = match name {
                    "deleteTHead" => "thead",
                    "deleteTFoot" => "tfoot",
                    _ => "caption",
                };
                if let Some(cid) = first_direct_child_tag(d, id, target) {
                    let _ = d.remove_child(id, cid)?;
                }
                Ok(JsWord::UNDEFINED)
            }
            ("table", "insertRow") => insert_table_row(d, id, idx),
            ("table", "deleteRow") => {
                let rows = collect_table_rows(d, id);
                delete_child_at(d, idx, &rows)
            }
            ("thead" | "tbody" | "tfoot", "insertRow") => {
                let rows = direct_children_match(d, id, false);
                insert_child_at(d, id, idx, &rows, "tr")
            }
            ("thead" | "tbody" | "tfoot", "deleteRow") => {
                let rows = direct_children_match(d, id, false);
                delete_child_at(d, idx, &rows)
            }
            ("tr", "insertCell") => {
                let cells = direct_children_match(d, id, true);
                insert_child_at(d, id, idx, &cells, "td")
            }
            ("tr", "deleteCell") => {
                let cells = direct_children_match(d, id, true);
                delete_child_at(d, idx, &cells)
            }
            _ => Err(JsTrap::TypeError(format!("unknown Element.{name}"))),
        }
    })
}

pub(super) fn call_elem_std_method(
    vm: &mut RegVm,
    recv: JsWord,
    eid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if let Some(res) = crate::webapi::webapi_elem::elem_dispatch_attr_method(
        vm,
        doc.as_deref_mut(),
        eid,
        name,
        args,
    )? {
        return Ok(res);
    }
    let is_subdoc = doc.as_deref().unwrap_or(&vm.detached_dom).is_document_node(eid as usize);
    if is_subdoc {
        if let Some(res) = try_call_subdoc_method(vm, eid, name, args, doc.as_deref_mut())? {
            return Ok(res);
        }
    }
    let id = eid as usize;
    if let Some(res) = call_node_tree_method(vm, recv, id, name, args, doc.as_deref_mut())? {
        return Ok(res);
    }
    match name {
        "setText" => {
            let a0 = coerce_opt_str(vm, args.first().copied(), doc.as_deref_mut())?;
            vm.with_doc_mut(doc, |_vm, d| Ok(JsWord::from_bool(d.set_text_content(id, &a0))))
        }
        "getText" => vm.with_doc_ref(doc.as_deref(), |vm, d| {
            Ok(vm.alloc_str(
                d.comment_data(id)
                    .map_or_else(|| d.text_content(id), str::to_string),
            ))
        }),
        "appendData" | "deleteData" | "insertData" | "replaceData" | "substringData" => {
            let cur = vm.with_doc_ref(doc.as_deref(), |_vm, d| {
                if let Some(c) = d.comment_data(id) {
                    Ok(c.to_string())
                } else if matches!(
                    d.node(id).map(|n| &n.kind),
                    Some(crate::html_dom::NodeKind::Text(_))
                ) {
                    Ok(d.text_content(id))
                } else {
                    Err(JsTrap::TypeError(format!("unknown Element.{name}")))
                }
            })?;
            let (new_s, ret_s) = apply_char_data_method(vm, &cur, name, args)?;
            if let Some(s) = new_s {
                vm.with_doc_mut(doc, |_vm, d| {
                    let _ = d.set_text_content(id, &s);
                    Ok(())
                })?;
            }
            Ok(ret_s.map_or(JsWord::UNDEFINED, |s| vm.alloc_str(s)))
        }
        "setValue" => {
            let a0 = coerce_opt_str(vm, args.first().copied(), doc.as_deref_mut())?;
            vm.with_doc_mut(doc, |_vm, d| Ok(JsWord::from_bool(d.set_value(id, &a0))))
        }
        "getValue" => vm.with_doc_ref(doc.as_deref(), |vm, d| {
            Ok(vm.alloc_str(d.get_value(id).unwrap_or("").to_string()))
        }),
        "setStyle" => {
            let a0 = coerce_opt_str(vm, args.first().copied(), doc.as_deref_mut())?;
            vm.with_doc_mut(doc, |_vm, d| Ok(JsWord::from_bool(d.set_attr(id, "style", &a0))))
        }
        "getAttributeNames" => vm.with_doc_ref(doc.as_deref(), |vm, d| {
            let names: Vec<JsWord> = d.element(id).map_or_else(Vec::new, |e| {
                e.attrs.iter().map(|a| vm.alloc_str(a.name.clone())).collect()
            });
            vm.alloc_arr(names)
        }),
        "hasAttributes" => vm.with_doc_ref(doc.as_deref(), |_vm, d| {
            Ok(JsWord::from_bool(d.element(id).is_some_and(|e| !e.attrs.is_empty())))
        }),
        "append" | "prepend" => {
            let coerced = coerce_child_args(vm, args, doc.as_deref_mut())?;
            let need_ce = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                elem_append_prepend_coerced(d, id, &coerced, name == "prepend");
                Ok(!d.custom_elements.is_empty())
            })?;
            if need_ce {
                let _ = crate::reg_intrinsics::reg_webapi::flush_ce_reactions_opt(vm, doc)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "before" | "after" | "replaceWith" => {
            let coerced = coerce_child_args(vm, args, doc.as_deref_mut())?;
            let need_ce = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                elem_sibling_mutate_coerced(d, id, &coerced, name);
                Ok(!d.custom_elements.is_empty())
            })?;
            if need_ce {
                let _ = crate::reg_intrinsics::reg_webapi::flush_ce_reactions_opt(vm, doc)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "insertAdjacentHTML" | "insertAdjacentText" => Ok(JsWord::UNDEFINED),
        "insertAdjacentElement" => Ok(args.get(1).copied().unwrap_or(JsWord::NULL)),
        "getClientRects" | "getAnimations" => vm.alloc_arr(Vec::new()),
        "checkVisibility" => {
            let opts = args.first().copied();
            vm.with_doc_ref(doc.as_deref(), |vm, d| {
                Ok(JsWord::from_bool(check_visibility_impl(vm, d, id, opts)))
            })
        }
        "remove" => vm.with_doc_mut(doc, |_vm, d| {
            if let Some(pid) = d.node(id).and_then(|n| n.parent) {
                let _ = d.remove_child(pid, id);
            }
            Ok(JsWord::UNDEFINED)
        }),
        "matches"
        | "webkitMatchesSelector"
        | "closest"
        | "querySelector"
        | "querySelectorAll"
        | "getElementsByTagName"
        | "getElementsByClassName" => {
            let a0 = coerce_opt_str(vm, args.first().copied(), doc.as_deref_mut())?;
            vm.with_doc_ref(doc.as_deref(), |vm, d| match name {
                "matches" | "webkitMatchesSelector" => {
                    Ok(JsWord::from_bool(d.matches_selector(id, &a0)))
                }
                "closest" => Ok(d
                    .closest_selector(id, &a0)
                    .map_or(JsWord::NULL, |nid| JsWord::from_elem_id(nid as u32))),
                "querySelector" => Ok(d
                    .query_selector_in(id, &a0)
                    .map_or(JsWord::NULL, |nid| JsWord::from_elem_id(nid as u32))),
                "querySelectorAll" => crate::webapi::webapi_dom_idl_ext::elems_to_collection(
                    vm,
                    false,
                    d.query_selector_all_in(id, &a0),
                ),
                "getElementsByTagName" => crate::webapi::webapi_dom_idl_ext::elems_to_collection(
                    vm,
                    true,
                    d.get_elements_by_tag_name_in(id, &a0),
                ),
                "getElementsByClassName" => crate::webapi::webapi_dom_idl_ext::elems_to_collection(
                    vm,
                    true,
                    d.get_elements_by_class_name_in(id, &a0),
                ),
                _ => unreachable!(),
            })
        }
        "pause" => {
            vm.set_elem_expando_by_name(eid, "paused", JsWord::TRUE)?;
            Ok(JsWord::UNDEFINED)
        }
        "load" | "focus" | "blur" | "scrollIntoView" | "setPointerCapture"
        | "releasePointerCapture" => Ok(JsWord::UNDEFINED),
        "hasPointerCapture" => Ok(JsWord::FALSE),
        "scroll" | "scrollTo" => {
            let cur_x = read_elem_scroll(vm, eid, "scrollLeft");
            let cur_y = read_elem_scroll(vm, eid, "scrollTop");
            let (nx, ny) = super::math_prom::parse_scroll_args(vm, args, cur_x, cur_y);
            write_elem_scroll(vm, eid, nx, ny)?;
            Ok(JsWord::UNDEFINED)
        }
        "scrollBy" => {
            let cur_x = read_elem_scroll(vm, eid, "scrollLeft");
            let cur_y = read_elem_scroll(vm, eid, "scrollTop");
            let (dx, dy) = super::math_prom::parse_scroll_args(vm, args, 0.0, 0.0);
            write_elem_scroll(vm, eid, cur_x + dx, cur_y + dy)?;
            Ok(JsWord::UNDEFINED)
        }
        "checkValidity" | "reportValidity" | "setCustomValidity" => {
            crate::webapi::webapi_elem_valid::call_elem_validity_method(vm, eid, name, args, doc)
        }
        "show" | "showModal" | "close" => vm.with_doc_mut(doc, |_vm, d| {
            if !d.element(id).is_some_and(|e| e.tag == "dialog") {
                return Err(JsTrap::TypeError(format!("unknown Element.{name}")));
            }
            if name == "close" {
                let _ = d.remove_attr(id, "open");
            } else {
                let _ = d.set_attr(id, "open", "");
            }
            Ok(JsWord::UNDEFINED)
        }),
        "createTHead"
        | "deleteTHead"
        | "createTBody"
        | "createTFoot"
        | "deleteTFoot"
        | "createCaption"
        | "deleteCaption"
        | "insertRow"
        | "deleteRow"
        | "insertCell"
        | "deleteCell" => try_call_elem_table_method(vm, id, name, args, doc),
        "click" => {
            return crate::webapi::webapi_events::click_element_two_phase(vm, recv, id, doc);
        }
        "play" => {
            vm.set_elem_expando_by_name(eid, "paused", JsWord::FALSE)?;
            vm.make_resolved_promise(JsWord::UNDEFINED)
        }
        "getBoundingClientRect" => vm.with_doc_ref(doc.as_deref(), |vm, d| {
            let (x, y, w, h) = if has_hidden_ancestor(d, id) {
                (0.0, 0.0, 0.0, 0.0)
            } else if let Some(&(rx, ry, rw, rh)) = vm.layout_signed_bounds.get(&(id as u32)) {
                (f64::from(rx), f64::from(ry), f64::from(rw), f64::from(rh))
            } else {
                let (ux, uy, uw, uh) = vm.elem_layout_rect(d, id);
                (f64::from(ux), f64::from(uy), f64::from(uw), f64::from(uh))
            };
            let r = vm.alloc_obj(None)?;
            for (k, v) in [
                ("top", y),
                ("left", x),
                ("right", x + w),
                ("bottom", y + h),
                ("width", w),
                ("height", h),
                ("x", x),
                ("y", y),
            ] {
                vm.set_obj_prop_name(r, k, JsWord::from_f64(v))?;
            }
            Ok(r)
        }),
        "canPlayType" => {
            let a0 = coerce_opt_str(vm, args.first().copied(), doc)?;
            let r = vm.host_env.decoder_caps.can_play_type(&a0);
            Ok(vm.alloc_str(r.to_string()))
        }
        "addEventListener" => {
            let a0 = coerce_opt_str(vm, args.first().copied(), doc)?;
            let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            register_listener(vm, id, &a0, handler, args.get(2).copied());
            Ok(JsWord::UNDEFINED)
        }
        "removeEventListener" => {
            let a0 = coerce_opt_str(vm, args.first().copied(), doc)?;
            let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            remove_listener(vm, id, &a0, handler, args.get(2).copied());
            Ok(JsWord::UNDEFINED)
        }
        "dispatchEvent" => {
            let ev = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let ok = crate::webapi::webapi_events::dispatch_dom_event_obj(vm, id, recv, ev, doc)?;
            Ok(JsWord::from_bool(ok))
        }
        _ => Err(JsTrap::TypeError(format!("unknown Element.{name}"))),
    }
}
