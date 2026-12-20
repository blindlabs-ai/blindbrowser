//! W3C DOM IDL extensions: `NodeList`/`HTMLCollection` wrappers, `Node` NS/normalize,
//! `Element` `Attr`-node ops, `Document` `createAttribute*`/`NodeIterator`, `moveBefore`.

use super::webapi_dom_nodes::{
    detach_from_parent, read_child_nodes, sync_detached_parent_links,
};
use super::webapi_dom_proto::is_detached_dom_kind;
use super::webapi_elem::{
    build_attr_obj, canonical_attr_ns_key, coerce_arg_str, parse_nonneg_index,
    parse_ns_arg_coerced,
};
use super::webapi_events::{alloc_web_obj, get_obj_str_prop};
use super::webapi_media::throw_dom_exception;
use super::webapi_platform::set_obj_props;
use super::webapi_tree_walker::{tw_filter_res, tw_node_word};
use crate::constants::vm_sentinels::MAX_DOM_NODES;
use crate::constants::webapi::{KEY_KIND, KEY_WEB_ATTRS};
use crate::html_dom::{Document, HtmlNamespace, NodeKind};
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

const KEY_COL_LEN: &str = "\x01col_len";
const KEY_DOC_CE_REG: &str = "\x01doc_custom_element_registry";

fn make_collection_obj(vm: &mut RegVm, kind: &str, items: Vec<JsWord>) -> Result<JsWord, JsTrap> {
    let obj = alloc_web_obj(vm, kind, kind)?;
    vm.set_own_slot_name(obj, KEY_COL_LEN, JsWord::from_int(items.len() as i32))?;
    for (idx, item) in items.into_iter().enumerate() {
        vm.set_own_slot_name(obj, &idx.to_string(), item)?;
    }
    Ok(obj)
}

/// Allocates a real `NodeList` WebIDL instance backed by `\x01col_len` and indexed entries.
pub(crate) fn make_node_list(vm: &mut RegVm, items: Vec<JsWord>) -> Result<JsWord, JsTrap> {
    make_collection_obj(vm, "NodeList", items)
}

/// Allocates a real `HTMLCollection` WebIDL instance backed by `\x01col_len` and indexed entries.
pub(crate) fn make_html_collection(vm: &mut RegVm, items: Vec<JsWord>) -> Result<JsWord, JsTrap> {
    make_collection_obj(vm, "HTMLCollection", items)
}

/// Allocates a `NodeList` or `HTMLCollection` from live arena node IDs.
pub(crate) fn elems_to_collection(
    vm: &mut RegVm,
    is_html_col: bool,
    ids: Vec<usize>,
) -> Result<JsWord, JsTrap> {
    let items: Vec<JsWord> = ids.into_iter().map(|id| JsWord::from_elem_id(id as u32)).collect();
    if is_html_col {
        make_html_collection(vm, items)
    } else {
        make_node_list(vm, items)
    }
}

fn col_length(vm: &RegVm, oid: u32) -> usize {
    vm.get_obj_prop_by_name(oid, KEY_COL_LEN)
        .and_then(|w| w.as_int())
        .unwrap_or(0)
        .max(0) as usize
}

fn elem_matches_named_item(vm: &RegVm, doc: Option<&Document>, w: JsWord, key: &str) -> bool {
    if key.is_empty() {
        return false;
    }
    if let Some(eid) = w.as_elem_id() {
        let d = doc.unwrap_or(&vm.detached_dom);
        let id = eid as usize;
        return d.element(id).is_some_and(|e| {
            e.id == key
                || (e.namespace == HtmlNamespace::Html && d.get_attr(id, "name") == Some(key))
        });
    }
    if let Some(oid) = w.as_obj_id() {
        let is_html = get_obj_str_prop(vm, oid, KEY_KIND)
            .is_none_or(|k| !k.starts_with("SVG") && k != "MathMLElement");
        let attrs = super::webapi_headers_usp::read_kv_entries(vm, oid, KEY_WEB_ATTRS);
        let has_id = get_obj_str_prop(vm, oid, "id").as_deref() == Some(key)
            || attrs
                .iter()
                .any(|(k, v)| k.eq_ignore_ascii_case("id") && v == key);
        let has_name = is_html
            && (get_obj_str_prop(vm, oid, "name").as_deref() == Some(key)
                || attrs
                    .iter()
                    .any(|(k, v)| k.eq_ignore_ascii_case("name") && v == key));
        return has_id || has_name;
    }
    false
}

fn direct_child_elems<'a>(d: &'a Document, id: usize) -> impl Iterator<Item = (usize, &'a str)> {
    d.node(id)
        .map(|n| n.children.as_slice())
        .unwrap_or(&[])
        .iter()
        .copied()
        .filter_map(|cid| d.element(cid).map(|e| (cid, e.tag.as_str())))
}

/// Projects `HTMLFormElement.elements`, `HTMLTableElement.{rows,tBodies}`,
/// `HTMLTableRowElement.cells`, and `HTMLSelectElement.options` as `HTMLCollection`.
pub(crate) fn proj_elem_collection_prop(
    vm: &mut RegVm,
    d: &Document,
    id: usize,
    name: &str,
) -> Result<Option<JsWord>, JsTrap> {
    let Some(tag) = d.element(id).map(|e| e.tag.as_str()) else {
        return Ok(None);
    };
    let ids = match (tag, name) {
        ("form", "elements") => {
            let mut out = Vec::new();
            let mut stack: Vec<usize> =
                d.node(id).map(|n| n.children.iter().rev().copied().collect()).unwrap_or_default();
            for _ in 0..65_536 {
                let Some(nid) = stack.pop() else { break };
                if let Some(el) = d.element(nid) {
                    let t = el.tag.as_str();
                    let is_ctrl = matches!(
                        t,
                        "button" | "fieldset" | "input" | "object" | "output" | "select" | "textarea"
                    ) && !(t == "input"
                        && d.get_attr(nid, "type").is_some_and(|v| v.eq_ignore_ascii_case("image")));
                    if is_ctrl {
                        out.push(nid);
                    }
                }
                if let Some(node) = d.node(nid) {
                    stack.extend(node.children.iter().rev().copied());
                }
            }
            out
        }
        ("table", "rows") => {
            let mut head_rows = Vec::new();
            let mut body_rows = Vec::new();
            let mut foot_rows = Vec::new();
            for (cid, ctag) in direct_child_elems(d, id) {
                match ctag {
                    "tr" => body_rows.push(cid),
                    "thead" => {
                        for (rid, rtag) in direct_child_elems(d, cid) {
                            if rtag == "tr" {
                                head_rows.push(rid);
                            }
                        }
                    }
                    "tbody" => {
                        for (rid, rtag) in direct_child_elems(d, cid) {
                            if rtag == "tr" {
                                body_rows.push(rid);
                            }
                        }
                    }
                    "tfoot" => {
                        for (rid, rtag) in direct_child_elems(d, cid) {
                            if rtag == "tr" {
                                foot_rows.push(rid);
                            }
                        }
                    }
                    _ => {}
                }
            }
            head_rows.extend(body_rows);
            head_rows.extend(foot_rows);
            head_rows
        }
        ("table", "tBodies") => direct_child_elems(d, id)
            .filter_map(|(cid, ctag)| (ctag == "tbody").then_some(cid))
            .collect(),
        ("tr", "cells") => direct_child_elems(d, id)
            .filter_map(|(cid, ctag)| matches!(ctag, "td" | "th").then_some(cid))
            .collect(),
        ("select", "options") => {
            let mut out = Vec::new();
            for (cid, ctag) in direct_child_elems(d, id) {
                if ctag == "option" {
                    out.push(cid);
                } else if ctag == "optgroup" {
                    for (oid, otag) in direct_child_elems(d, cid) {
                        if otag == "option" {
                            out.push(oid);
                        }
                    }
                }
            }
            out
        }
        _ => return Ok(None),
    };
    elems_to_collection(vm, true, ids).map(Some)
}

/// Dispatches `NodeList` (`item`) and `HTMLCollection` (`item`, `namedItem`) methods.
pub(super) fn call_collection_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    kind: &str,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let len = col_length(vm, oid);
    match name {
        "item" => {
            let val = parse_nonneg_index(vm, args)
                .filter(|&i| i < len)
                .and_then(|i| vm.get_obj_prop_by_name(oid, &i.to_string()))
                .unwrap_or(JsWord::NULL);
            Ok(val)
        }
        "namedItem" if kind == "HTMLCollection" => {
            let key = coerce_arg_str(vm, args, 0, doc.as_deref_mut())?;
            if key.is_empty() {
                return Ok(JsWord::NULL);
            }
            for i in 0..len {
                if let Some(item) = vm.get_obj_prop_by_name(oid, &i.to_string()) {
                    if elem_matches_named_item(vm, doc.as_deref(), item, &key) {
                        return Ok(item);
                    }
                }
            }
            Ok(JsWord::NULL)
        }
        _ => Err(JsTrap::TypeError(format!("unknown {kind}.{name}"))),
    }
}

/// Returns a cached `CustomElementRegistry` instance for `document.customElementRegistry`.
pub(crate) fn make_or_get_doc_custom_element_registry(vm: &mut RegVm) -> Result<JsWord, JsTrap> {
    let sym = vm.syms.intern(KEY_DOC_CE_REG);
    if let Some(&w) = vm.globals.get(&sym) {
        if w.as_obj_id().is_some() {
            return Ok(w);
        }
    }
    let obj = alloc_web_obj(vm, "CustomElementRegistry", "CustomElementRegistry")?;
    vm.globals.insert(sym, obj);
    Ok(obj)
}

/// Computes `Text.prototype.wholeText` across contiguous `Text` siblings in `d`.
pub(crate) fn text_whole_text_live(d: &Document, id: usize) -> Option<String> {
    if !matches!(d.node(id).map(|n| &n.kind), Some(NodeKind::Text(_))) {
        return None;
    }
    let Some(pid) = d.node(id).and_then(|n| n.parent) else {
        return Some(d.text_content(id));
    };
    let Some(siblings) = d.node(pid).map(|n| &n.children) else {
        return Some(d.text_content(id));
    };
    let Some(pos) = siblings.iter().position(|&c| c == id) else {
        return Some(d.text_content(id));
    };
    let is_text = |nid: usize| matches!(d.node(nid).map(|n| &n.kind), Some(NodeKind::Text(_)));
    let mut start = pos;
    while start > 0 && is_text(siblings[start - 1]) {
        start -= 1;
    }
    let mut end = pos + 1;
    while end < siblings.len() && is_text(siblings[end]) {
        end += 1;
    }
    let mut out = String::new();
    for &nid in &siblings[start..end] {
        out.push_str(&d.text_content(nid));
    }
    Some(out)
}

/// Normalizes a live DOM subtree in-place (`Node.prototype.normalize()`).
pub(crate) fn node_normalize_live(d: &mut Document, root_id: usize) {
    let mut stack = vec![root_id];
    for _ in 0..MAX_DOM_NODES {
        let Some(cur) = stack.pop() else { break };
        let kids = d.node(cur).map(|n| n.children.clone()).unwrap_or_default();
        let mut idx = 0usize;
        while idx < kids.len() {
            let cid = kids[idx];
            let is_txt = matches!(d.node(cid).map(|n| &n.kind), Some(NodeKind::Text(_)));
            if !is_txt {
                stack.push(cid);
                idx += 1;
                continue;
            }
            let mut merged = d.text_content(cid);
            let mut next_idx = idx + 1;
            while next_idx < kids.len() {
                let nid = kids[next_idx];
                if !matches!(d.node(nid).map(|n| &n.kind), Some(NodeKind::Text(_))) {
                    break;
                }
                merged.push_str(&d.text_content(nid));
                let _ = d.remove_child(cur, nid);
                next_idx += 1;
            }
            if merged.is_empty() {
                let _ = d.remove_child(cur, cid);
            } else if next_idx > idx + 1 {
                let _ = d.set_text_content_fast(cid, &merged);
            }
            idx = next_idx;
        }
    }
}

fn elem_ns_and_prefix(d: &Document, id: usize) -> Option<(Option<&str>, Option<&str>)> {
    let el = d.element(id)?;
    let ns = match el.namespace {
        HtmlNamespace::Html => Some("http://www.w3.org/1999/xhtml"),
        HtmlNamespace::Svg => Some("http://www.w3.org/2000/svg"),
        HtmlNamespace::MathMl => Some("http://www.w3.org/1998/Math/MathML"),
    };
    let prefix = el.tag.split_once(':').map(|(p, _)| p);
    Some((ns, prefix))
}

fn lookup_ns_uri_live_inner(d: &Document, start: usize, prefix: Option<&str>) -> Option<String> {
    let mut cur = Some(start);
    if d.is_document_node(start) {
        cur = d.node(start).and_then(|n| n.children.iter().copied().find(|&c| d.element(c).is_some()));
    }
    for _ in 0..crate::dom::dom_shadow::MAX_DOM_DEPTH {
        let Some(nid) = cur else { break };
        if let Some(el) = d.element(nid) {
            if let Some((ns, el_pref)) = elem_ns_and_prefix(d, nid) {
                if ns.is_some() && el_pref == prefix {
                    return ns.map(str::to_string);
                }
            }
            let attr_key = match prefix {
                Some(p) => format!("xmlns:{p}"),
                None => "xmlns".to_string(),
            };
            if let Some(a) = el.attrs.iter().find(|a| a.name == attr_key) {
                return if a.value.is_empty() { None } else { Some(a.value.clone()) };
            }
        }
        cur = d.node(nid).and_then(|n| n.parent);
    }
    None
}

fn lookup_prefix_live_inner(d: &Document, start: usize, ns: &str) -> Option<String> {
    let mut cur = Some(start);
    if d.is_document_node(start) {
        cur = d.node(start).and_then(|n| n.children.iter().copied().find(|&c| d.element(c).is_some()));
    }
    for _ in 0..crate::dom::dom_shadow::MAX_DOM_DEPTH {
        let Some(nid) = cur else { break };
        if let Some(el) = d.element(nid) {
            if let Some((el_ns, Some(pref))) = elem_ns_and_prefix(d, nid) {
                if el_ns == Some(ns) {
                    return Some(pref.to_string());
                }
            }
            for a in &el.attrs {
                if let Some(pref) = a.name.strip_prefix("xmlns:") {
                    if a.value == ns && lookup_ns_uri_live_inner(d, start, Some(pref)).as_deref() == Some(ns) {
                        return Some(pref.to_string());
                    }
                }
            }
        }
        cur = d.node(nid).and_then(|n| n.parent);
    }
    None
}

/// Dispatches `normalize`, `lookupPrefix`, `lookupNamespaceURI`, `isDefaultNamespace` on live nodes.
pub(crate) fn try_call_live_node_idl_ext(
    vm: &mut RegVm,
    id: usize,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    match name {
        "normalize" => {
            vm.with_doc_mut(doc, |_vm, d| {
                node_normalize_live(d, id);
                Ok(())
            })?;
            Ok(Some(JsWord::UNDEFINED))
        }
        "lookupNamespaceURI" => {
            let pref = parse_ns_arg_coerced(vm, args.first().copied(), doc.as_deref_mut())?;
            let found = vm.with_doc_ref(doc.as_deref(), |_vm, d| {
                Ok(lookup_ns_uri_live_inner(d, id, pref.as_deref()))
            })?;
            Ok(Some(found.map_or(JsWord::NULL, |s| vm.alloc_str(s))))
        }
        "lookupPrefix" => {
            let ns = parse_ns_arg_coerced(vm, args.first().copied(), doc.as_deref_mut())?;
            let found = match ns.as_deref() {
                None => None,
                Some(uri) => vm.with_doc_ref(doc.as_deref(), |_vm, d| {
                    Ok(lookup_prefix_live_inner(d, id, uri))
                })?,
            };
            Ok(Some(found.map_or(JsWord::NULL, |s| vm.alloc_str(s))))
        }
        "isDefaultNamespace" => {
            let ns = parse_ns_arg_coerced(vm, args.first().copied(), doc.as_deref_mut())?;
            let def_ns = vm.with_doc_ref(doc.as_deref(), |_vm, d| {
                Ok(lookup_ns_uri_live_inner(d, id, None))
            })?;
            Ok(Some(JsWord::from_bool(def_ns == ns)))
        }
        "moveBefore" => {
            let node_w = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let child_w = args.get(1).copied().unwrap_or(JsWord::NULL);
            let Some(nid) = node_w.as_elem_id().map(|x| x as usize) else {
                return Err(JsTrap::TypeError("moveBefore requires a Node".to_string()));
            };
            let ref_id = if child_w.is_nullish() {
                None
            } else if let Some(cid) = child_w.as_elem_id() {
                Some(cid as usize)
            } else {
                return Err(JsTrap::TypeError("moveBefore child must be Node or null".to_string()));
            };
            let res = vm.with_doc_mut(doc, |_vm, d| {
                if let Some(cid) = ref_id {
                    if d.node(cid).and_then(|n| n.parent) != Some(id) {
                        return Ok(Some("NotFoundError"));
                    }
                    if cid == nid {
                        return Ok(None);
                    }
                }
                let mut cur = Some(id);
                for _ in 0..crate::dom::dom_shadow::MAX_DOM_DEPTH {
                    let Some(anc) = cur else { break };
                    if anc == nid {
                        return Ok(Some("HierarchyRequestError"));
                    }
                    cur = d.node(anc).and_then(|n| n.parent);
                }
                if let Some(old_pid) = d.node(nid).and_then(|n| n.parent) {
                    let _ = d.remove_child(old_pid, nid);
                }
                d.insert_before(id, nid, ref_id)?;
                Ok(None)
            })?;
            if let Some(err_name) = res {
                return Err(throw_dom_exception(
                    vm,
                    err_name,
                    format!("Failed to execute 'moveBefore': {err_name}"),
                ));
            }
            Ok(Some(JsWord::UNDEFINED))
        }
        _ => Ok(None),
    }
}

/// Dispatches `getAttributeNode`, `getAttributeNodeNS`, `setAttributeNode`,
/// `setAttributeNodeNS`, and `removeAttributeNode` on live elements.
pub(crate) fn try_call_elem_attr_node_op(
    vm: &mut RegVm,
    recv: JsWord,
    eid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    let id = eid as usize;
    match name {
        "getAttributeNode" => {
            let key = coerce_arg_str(vm, args, 0, doc.as_deref_mut())?;
            let hit = vm.with_doc_ref(doc.as_deref(), |_vm, d| {
                let Some(el) = d.element(id) else { return Ok(None) };
                let is_html = el.namespace == HtmlNamespace::Html && !d.is_xml_node(id);
                let found = el.attrs.iter().find(|a| {
                    if is_html { a.name.eq_ignore_ascii_case(&key) } else { a.name == key }
                });
                Ok(found.map(|a| (a.name.clone(), a.value.clone())))
            })?;
            match hit {
                Some((k, v)) => Ok(Some(build_attr_obj(vm, eid, &k, &v)?)),
                None => Ok(Some(JsWord::NULL)),
            }
        }
        "getAttributeNodeNS" => {
            let ns = parse_ns_arg_coerced(vm, args.first().copied(), doc.as_deref_mut())?;
            let local = coerce_arg_str(vm, args, 1, doc.as_deref_mut())?;
            let canon = canonical_attr_ns_key(ns.as_deref(), &local);
            let hit = vm.with_doc_ref(doc.as_deref(), |_vm, d| {
                let Some(el) = d.element(id) else { return Ok(None) };
                let found = el.attrs.iter().find(|a| a.name.eq_ignore_ascii_case(&canon)).or_else(|| {
                    ns.is_none().then(|| {
                        el.attrs.iter().find(|a| {
                            a.name.split_once(':').map_or(a.name.as_str(), |p| p.1) == local
                        })
                    }).flatten()
                });
                Ok(found.map(|a| (a.name.clone(), a.value.clone())))
            })?;
            match hit {
                Some((k, v)) => Ok(Some(build_attr_obj(vm, eid, &k, &v)?)),
                None => Ok(Some(JsWord::NULL)),
            }
        }
        "setAttributeNode" | "setAttributeNodeNS" => {
            let attr_w = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let Some(aoid) = attr_w.as_obj_id().filter(|&o| {
                get_obj_str_prop(vm, o, KEY_KIND).as_deref() == Some("Attr")
            }) else {
                return Err(JsTrap::TypeError(format!("{name} requires an Attr")));
            };
            let owner = vm.get_obj_prop_by_name(aoid, "ownerElement").unwrap_or(JsWord::NULL);
            if !owner.is_nullish() && owner != recv {
                return Err(throw_dom_exception(
                    vm,
                    "InUseAttributeError",
                    "Attribute is already in use by another element".to_string(),
                ));
            }
            let attr_name = get_obj_str_prop(vm, aoid, "name").unwrap_or_default();
            let ns_uri = get_obj_str_prop(vm, aoid, "namespaceURI");
            let attr_val = get_obj_str_prop(vm, aoid, "value").unwrap_or_default();
            let store_key = if name == "setAttributeNodeNS" || ns_uri.is_some() {
                canonical_attr_ns_key(ns_uri.as_deref(), &attr_name)
            } else {
                attr_name.clone()
            };
            let old = vm.with_doc_mut(doc, |_vm, d| {
                let prev = d.get_attr(id, &store_key).map(str::to_string);
                let _ = d.set_attr(id, &store_key, &attr_val);
                Ok(prev)
            })?;
            vm.set_own_slot_name(attr_w, "ownerElement", recv)?;
            match old {
                Some(ov) => {
                    let old_attr = build_attr_obj(vm, eid, &store_key, &ov)?;
                    vm.set_own_slot_name(old_attr, "ownerElement", JsWord::NULL)?;
                    Ok(Some(old_attr))
                }
                None => Ok(Some(JsWord::NULL)),
            }
        }
        "removeAttributeNode" => {
            let attr_w = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let Some(aoid) = attr_w.as_obj_id().filter(|&o| {
                get_obj_str_prop(vm, o, KEY_KIND).as_deref() == Some("Attr")
            }) else {
                return Err(JsTrap::TypeError("removeAttributeNode requires an Attr".to_string()));
            };
            let owner = vm.get_obj_prop_by_name(aoid, "ownerElement").unwrap_or(JsWord::NULL);
            if owner != recv {
                return Err(throw_dom_exception(
                    vm,
                    "NotFoundError",
                    "The node to be removed is not an attribute of this element".to_string(),
                ));
            }
            let attr_name = get_obj_str_prop(vm, aoid, "name").unwrap_or_default();
            let ns_uri = get_obj_str_prop(vm, aoid, "namespaceURI");
            let store_key = canonical_attr_ns_key(ns_uri.as_deref(), &attr_name);
            let removed = vm.with_doc_mut(doc, |_vm, d| {
                if d.has_attr(id, &store_key) {
                    let _ = d.remove_attr(id, &store_key);
                    Ok(true)
                } else if d.has_attr(id, &attr_name) {
                    let _ = d.remove_attr(id, &attr_name);
                    Ok(true)
                } else {
                    Ok(false)
                }
            })?;
            if !removed {
                return Err(throw_dom_exception(
                    vm,
                    "NotFoundError",
                    "Attribute not found on element".to_string(),
                ));
            }
            vm.set_own_slot_name(attr_w, "ownerElement", JsWord::NULL)?;
            Ok(Some(attr_w))
        }
        _ => Ok(None),
    }
}

fn is_valid_xml_name_basic(s: &str) -> bool {
    !s.is_empty() && !s.bytes().any(|b| b.is_ascii_whitespace() || matches!(b, b'<' | b'>' | b'"' | b'\'' | b'&'))
}

/// Implements `Document.createAttribute` and `Document.createAttributeNS`.
pub(crate) fn doc_create_attribute(
    vm: &mut RegVm,
    is_ns: bool,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let (ns_uri, qname) = if is_ns {
        let ns = parse_ns_arg_coerced(vm, args.first().copied(), doc.as_deref_mut())?;
        let q = coerce_arg_str(vm, args, 1, doc)?;
        (ns, q)
    } else {
        let raw = coerce_arg_str(vm, args, 0, doc)?;
        (None, raw.to_ascii_lowercase())
    };
    if !is_valid_xml_name_basic(&qname) {
        return Err(throw_dom_exception(
            vm,
            "InvalidCharacterError",
            format!("The string '{qname}' contains invalid characters"),
        ));
    }
    let (prefix, local) = match qname.split_once(':') {
        Some((p, l)) if is_ns => {
            if p.is_empty() || l.is_empty() || l.contains(':') {
                return Err(throw_dom_exception(
                    vm,
                    "InvalidCharacterError",
                    format!("Invalid qualified name '{qname}'"),
                ));
            }
            if ns_uri.is_none()
                || (p == "xml" && ns_uri.as_deref() != Some("http://www.w3.org/XML/1998/namespace"))
                || ((p == "xmlns" || qname == "xmlns")
                    && ns_uri.as_deref() != Some("http://www.w3.org/2000/xmlns/"))
            {
                return Err(throw_dom_exception(
                    vm,
                    "NamespaceError",
                    format!("Invalid namespace for attribute '{qname}'"),
                ));
            }
            (Some(p.to_string()), l.to_string())
        }
        _ => {
            if is_ns && qname == "xmlns" && ns_uri.as_deref() != Some("http://www.w3.org/2000/xmlns/") {
                return Err(throw_dom_exception(
                    vm,
                    "NamespaceError",
                    "xmlns attribute requires XMLNS namespace".to_string(),
                ));
            }
            (None, qname.clone())
        }
    };
    let attr_obj = alloc_web_obj(vm, "Attr", "Attr")?;
    let name_w = vm.alloc_str(qname);
    let local_w = vm.alloc_str(local);
    let empty_w = vm.alloc_str(String::new());
    let ns_w = ns_uri.map_or(JsWord::NULL, |s| vm.alloc_str(s));
    let pref_w = prefix.map_or(JsWord::NULL, |s| vm.alloc_str(s));
    set_obj_props(
        vm,
        attr_obj,
        &[
            ("name", name_w),
            ("localName", local_w),
            ("nodeName", name_w),
            ("nodeType", JsWord::from_int(2)),
            ("value", empty_w),
            ("nodeValue", empty_w),
            ("textContent", empty_w),
            ("specified", JsWord::TRUE),
            ("ownerElement", JsWord::NULL),
            ("ownerDocument", JsWord::from_host(HostBuiltin::Document)),
            ("namespaceURI", ns_w),
            ("prefix", pref_w),
        ],
    )
}

fn is_node_word(vm: &RegVm, w: JsWord) -> bool {
    w.as_elem_id().is_some()
        || w.as_host() == Some(HostBuiltin::Document)
        || w.as_obj_id()
            .and_then(|oid| get_obj_str_prop(vm, oid, KEY_KIND))
            .is_some_and(|k| is_detached_dom_kind(&k) || k == "Attr" || k == "DocumentType")
}

/// Implements `Document.createNodeIterator(root, whatToShow, filter)`.
pub(crate) fn doc_create_node_iterator(
    vm: &mut RegVm,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    let root = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    if !is_node_word(vm, root) {
        return Err(JsTrap::TypeError("createNodeIterator requires a Node".to_string()));
    }
    let what = match args.get(1).copied() {
        None | Some(JsWord::UNDEFINED) => u32::MAX,
        Some(w) => w.as_int().map_or_else(|| vm.to_num(w) as i64 as u32, |i| i as u32),
    };
    let filter = args.get(2).copied().unwrap_or(JsWord::NULL);
    let obj = alloc_web_obj(vm, "NodeIterator", "NodeIterator")?;
    for (k, v) in [
        ("\x01ni_root", root),
        ("\x01ni_ref", root),
        ("\x01ni_before", JsWord::TRUE),
        ("\x01ni_what", JsWord::from_num(f64::from(what))),
        ("\x01ni_filter", filter),
    ] {
        vm.set_own_slot_name(obj, k, v)?;
    }
    Ok(obj)
}

/// Implements `Document.createNSResolver(nodeResolver)`.
pub(crate) fn doc_create_ns_resolver(vm: &RegVm, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let node = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    if !is_node_word(vm, node) {
        return Err(JsTrap::TypeError("createNSResolver requires a Node".to_string()));
    }
    Ok(node)
}

fn is_in_subtree(d: &Document, root: usize, cur: usize) -> bool {
    let mut n = cur;
    for _ in 0..MAX_DOM_NODES {
        if n == root {
            return true;
        }
        let Some(p) = d.node(n).and_then(|nd| nd.parent) else {
            return false;
        };
        n = p;
    }
    false
}

fn next_in_subtree(d: &Document, root: usize, cur: usize) -> Option<usize> {
    if let Some(&first) = d.node(cur).and_then(|nd| nd.children.first()) {
        return Some(first);
    }
    let mut n = cur;
    for _ in 0..MAX_DOM_NODES {
        if n == root {
            return None;
        }
        let parent = d.node(n)?.parent?;
        let children = &d.node(parent)?.children;
        let pos = children.iter().position(|&c| c == n)?;
        if let Some(&sib) = children.get(pos + 1) {
            return Some(sib);
        }
        n = parent;
    }
    None
}

fn prev_in_subtree(d: &Document, root: usize, cur: usize) -> Option<usize> {
    if cur == root {
        return None;
    }
    let parent = d.node(cur)?.parent?;
    let children = &d.node(parent)?.children;
    let idx = children.iter().position(|&c| c == cur)?;
    if idx == 0 {
        return Some(parent);
    }
    let mut x = children[idx - 1];
    for _ in 0..MAX_DOM_NODES {
        match d.node(x).and_then(|nd| nd.children.last().copied()) {
            Some(last) => x = last,
            None => return Some(x),
        }
    }
    Some(x)
}

/// Dispatches `NodeIterator.prototype.{nextNode, previousNode, detach}`.
pub(super) fn call_node_iterator_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "detach" => Ok(JsWord::UNDEFINED),
        "nextNode" | "previousNode" => {
            if vm.get_obj_prop_by_name(oid, "\x01ni_active") == Some(JsWord::TRUE) {
                return Err(throw_dom_exception(
                    vm,
                    "InvalidStateError",
                    "NodeIterator filter is already active".to_string(),
                ));
            }
            let root = vm.get_obj_prop_by_name(oid, "\x01ni_root").unwrap_or(JsWord::NULL);
            let cur = vm.get_obj_prop_by_name(oid, "\x01ni_ref").unwrap_or(root);
            let before = vm.get_obj_prop_by_name(oid, "\x01ni_before") == Some(JsWord::TRUE);
            let what = vm
                .get_obj_prop_by_name(oid, "\x01ni_what")
                .map_or(u32::MAX, |w| vm.to_num(w) as i64 as u32);
            let filter = vm.get_obj_prop_by_name(oid, "\x01ni_filter").unwrap_or(JsWord::NULL);
            let forward = name == "nextNode";
            let (root_id, mut cand) = {
                let d = doc.as_deref().unwrap_or(&vm.detached_dom);
                let Some(rid) = root
                    .as_elem_id()
                    .map(|x| x as usize)
                    .or_else(|| (root.as_host() == Some(HostBuiltin::Document)).then_some(d.root))
                else {
                    return Ok(JsWord::NULL);
                };
                let raw_cid = cur
                    .as_elem_id()
                    .map(|x| x as usize)
                    .or_else(|| (cur.as_host() == Some(HostBuiltin::Document)).then_some(d.root))
                    .unwrap_or(rid);
                let cid = if is_in_subtree(d, rid, raw_cid) {
                    raw_cid
                } else {
                    rid
                };
                let first = if forward {
                    if before {
                        Some(cid)
                    } else {
                        next_in_subtree(d, rid, cid)
                    }
                } else if before {
                    prev_in_subtree(d, rid, cid)
                } else {
                    Some(cid)
                };
                (rid, first)
            };
            let has_filter = !filter.is_nullish();
            while let Some(nid) = cand {
                let fres = if has_filter {
                    vm.set_own_slot_name(recv, "\x01ni_active", JsWord::TRUE)?;
                    let r = tw_filter_res(vm, what, filter, &mut doc, nid, root_id, root);
                    vm.set_own_slot_name(recv, "\x01ni_active", JsWord::FALSE)?;
                    r?
                } else {
                    tw_filter_res(vm, what, filter, &mut doc, nid, root_id, root)?
                };
                if fres == 1 {
                    let nw = tw_node_word(nid, root_id, root);
                    vm.set_own_slot_name(recv, "\x01ni_ref", nw)?;
                    vm.set_own_slot_name(recv, "\x01ni_before", JsWord::from_bool(!forward))?;
                    return Ok(nw);
                }
                let d = doc.as_deref().unwrap_or(&vm.detached_dom);
                cand = if forward {
                    next_in_subtree(d, root_id, nid)
                } else {
                    prev_in_subtree(d, root_id, nid)
                };
            }
            Ok(JsWord::NULL)
        }
        _ => Err(JsTrap::TypeError(format!("unknown NodeIterator.{name}"))),
    }
}

/// Dispatches `normalize`, `lookupPrefix`, `lookupNamespaceURI`, `isDefaultNamespace`, `moveBefore`
/// on detached DOM `ObjId` nodes.
pub(crate) fn try_call_detached_node_idl_ext(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
) -> Result<Option<JsWord>, JsTrap> {
    match name {
        "normalize" => {
            let kids = read_child_nodes(vm, oid);
            let mut new_kids = Vec::with_capacity(kids.len());
            let mut pending_text: Option<(JsWord, String)> = None;
            for k in kids {
                let is_text = k.as_obj_id().is_some_and(|coid| {
                    get_obj_str_prop(vm, coid, KEY_KIND).as_deref() == Some("Text")
                });
                if is_text {
                    let txt = k
                        .as_obj_id()
                        .and_then(|coid| get_obj_str_prop(vm, coid, "data"))
                        .unwrap_or_default();
                    if let Some((_, acc)) = &mut pending_text {
                        acc.push_str(&txt);
                    } else {
                        pending_text = Some((k, txt));
                    }
                } else {
                    if let Some((tw, acc)) = pending_text.take() {
                        if !acc.is_empty() {
                            let s = vm.alloc_str(acc);
                            for p in ["data", "textContent", "nodeValue"] {
                                vm.set_own_slot_name(tw, p, s)?;
                            }
                            new_kids.push(tw);
                        }
                    }
                    if let Some(coid) = k.as_obj_id() {
                        let _ = try_call_detached_node_idl_ext(vm, k, coid, "normalize", &[])?;
                    }
                    new_kids.push(k);
                }
            }
            if let Some((tw, acc)) = pending_text.take() {
                if !acc.is_empty() {
                    let s = vm.alloc_str(acc);
                    for p in ["data", "textContent", "nodeValue"] {
                        vm.set_own_slot_name(tw, p, s)?;
                    }
                    new_kids.push(tw);
                }
            }
            sync_detached_parent_links(vm, recv, new_kids)?;
            Ok(Some(JsWord::UNDEFINED))
        }
        "lookupNamespaceURI" | "lookupPrefix" => {
            let arg = parse_ns_arg_coerced(vm, args.first().copied(), None)?;
            if name == "lookupPrefix" && arg.is_none() {
                return Ok(Some(JsWord::NULL));
            }
            let kind = get_obj_str_prop(vm, oid, KEY_KIND).unwrap_or_default();
            if kind == "Attr" {
                let owner = vm.get_obj_prop_by_name(oid, "ownerElement").unwrap_or(JsWord::NULL);
                if let Some(eid) = owner.as_elem_id() {
                    return try_call_live_node_idl_ext(vm, eid as usize, name, args, None);
                }
                return Ok(Some(JsWord::NULL));
            }
            Ok(Some(JsWord::NULL))
        }
        "isDefaultNamespace" => {
            let ns = parse_ns_arg_coerced(vm, args.first().copied(), None)?;
            let owner = (get_obj_str_prop(vm, oid, KEY_KIND).as_deref() == Some("Attr"))
                .then(|| vm.get_obj_prop_by_name(oid, "ownerElement").unwrap_or(JsWord::NULL))
                .and_then(|w| w.as_elem_id());
            if let Some(eid) = owner {
                return try_call_live_node_idl_ext(vm, eid as usize, name, args, None);
            }
            Ok(Some(JsWord::from_bool(ns.is_none())))
        }
        "moveBefore" => {
            let node_w = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if !is_node_word(vm, node_w) {
                return Err(JsTrap::TypeError("moveBefore requires a Node".to_string()));
            }
            let child_w = args.get(1).copied().unwrap_or(JsWord::NULL);
            detach_from_parent(vm, node_w)?;
            let mut kids = read_child_nodes(vm, oid);
            if child_w.is_nullish() {
                kids.push(node_w);
            } else if let Some(pos) = kids.iter().position(|&c| c == child_w) {
                kids.insert(pos, node_w);
            } else {
                return Err(throw_dom_exception(
                    vm,
                    "NotFoundError",
                    "moveBefore reference child not found".to_string(),
                ));
            }
            sync_detached_parent_links(vm, recv, kids)?;
            Ok(Some(JsWord::UNDEFINED))
        }
        _ => Ok(None),
    }
}

/// Dispatches W3C HTML Legacy Editing `Document` methods (`execCommand`,
/// `queryCommandEnabled`, `queryCommandIndeterm`, `queryCommandState`,
/// `queryCommandSupported`, `queryCommandValue`) with spec-safe defaults
/// (`false` / `""`) and zero clipboard or DOM side effects.
pub(crate) fn call_doc_editing_op(
    vm: &mut RegVm,
    name: &str,
    _args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    match name {
        "execCommand"
        | "queryCommandEnabled"
        | "queryCommandIndeterm"
        | "queryCommandState"
        | "queryCommandSupported" => Ok(JsWord::FALSE),
        "queryCommandValue" => Ok(vm.alloc_str(String::new())),
        _ => Err(JsTrap::TypeError(format!("unknown document.{name}"))),
    }
}
