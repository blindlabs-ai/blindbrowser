//! 1:1 Direct `dom.idl` / `html.idl` -> `Document` / `DomNode` field projection.
//! Eliminates duplicated `match prop` shadow lists across `elem_prop.rs` and
//! `webapi_dom_proto.rs` by projecting canonical DOM IDL attributes from one SSOT module.

use super::webapi_doc::make_or_get_dom_implementation;
use super::webapi_events::get_obj_str_prop;
use super::webapi_headers_usp::read_kv_entries;
use super::webapi_url::get_detached_anchor_url_prop;
use super::webidl_reflect::{reflect_get_attrs, reflect_get_word, ReflectVal};
use super::webidl_table::lookup_constant;
use crate::constants::webapi::KEY_WEB_ATTRS;
use crate::html_dom::{dom_shadow, Document, DomNodeRole, HtmlNamespace, NodeKind};
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_intrinsics::reg_webapi::{
    make_dom_token_list, make_dom_token_list_attr, make_named_node_map, make_or_get_css_style,
    make_or_get_dom_string_map, webapi_elem_iface_name,
};
use crate::reg_intrinsics_std::resolve_page_url;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

fn live_sibling(d: &Document, id: usize, prev: bool, elems_only: bool) -> JsWord {
    let Some(pid) = d.node(id).and_then(|n| n.parent) else {
        return JsWord::NULL;
    };
    let Some(pnode) = d.node(pid) else {
        return JsWord::NULL;
    };
    let Some(pos) = pnode.children.iter().position(|&c| c == id) else {
        return JsWord::NULL;
    };
    let matches_kind = |&c: &usize| !elems_only || d.element(c).is_some();
    let target = if prev {
        pnode.children[..pos].iter().rev().copied().find(matches_kind)
    } else {
        pnode.children[pos + 1..].iter().copied().find(matches_kind)
    };
    target.map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32))
}

/// Collects direct children of `d.root` (`elems_only == true` -> `HTMLCollection`).
pub(crate) fn doc_root_children(d: &Document, elems_only: bool) -> Vec<JsWord> {
    d.node(d.root).map_or_else(Vec::new, |n| {
        n.children
            .iter()
            .copied()
            .filter(|&c| !elems_only || d.element(c).is_some())
            .map(|c| JsWord::from_elem_id(c as u32))
            .collect()
    })
}

fn proj_shadow_root_prop(
    vm: &mut RegVm,
    d: &Document,
    id: usize,
    name: &str,
) -> Result<Option<JsWord>, JsTrap> {
    let out = match name {
        "host" => dom_shadow::shadow_host_of_node(d, id)
            .map_or(JsWord::NULL, |hid| JsWord::from_elem_id(hid as u32)),
        "mode" => {
            let mode_s = d
                .node(id)
                .and_then(|n| match n.node_role {
                    DomNodeRole::ShadowRoot { mode, .. } => Some(
                        if matches!(mode, dom_shadow::ShadowMode::Open) {
                            "open"
                        } else {
                            "closed"
                        },
                    ),
                    _ => None,
                })
                .unwrap_or("open");
            vm.alloc_str(mode_s.to_string())
        }
        "delegatesFocus" => JsWord::FALSE,
        "slotAssignment" => vm.alloc_str("named".to_string()),
        "activeElement" | "fullscreenElement" | "pointerLockElement" => JsWord::NULL,
        "styleSheets" => vm.alloc_arr(Vec::new())?,
        "adoptedStyleSheets" => {
            if let Some(sym) = vm.syms.get("adoptedStyleSheets") {
                if let Some(v) = vm.get_elem_expando(id as u32, sym) {
                    return Ok(Some(v));
                }
            }
            vm.alloc_arr(Vec::new())?
        }
        _ => return Ok(None),
    };
    Ok(Some(out))
}

fn proj_subdoc_prop(
    vm: &mut RegVm,
    d: &Document,
    id: usize,
    name: &str,
) -> Result<Option<JsWord>, JsTrap> {
    let is_xml = d.is_xml_node(id);
    let out = match name {
        "nodeType" => JsWord::from_int(9),
        "nodeName" => vm.alloc_str("#document".to_string()),
        "tagName" | "localName" => JsWord::UNDEFINED,
        "nodeValue" | "textContent" | "parentNode" | "parentElement" | "previousSibling"
        | "nextSibling" | "previousElementSibling" | "nextElementSibling"
        | "ownerDocument" | "defaultView" | "activeElement" | "fullscreenElement"
        | "pointerLockElement" => JsWord::NULL,
        "doctype" => vm
            .syms
            .get("\x01subdoc_doctype")
            .and_then(|s| vm.get_elem_expando(id as u32, s))
            .unwrap_or(JsWord::NULL),
        "isConnected" => JsWord::FALSE,
        "URL" | "documentURI" | "baseURI" => vm.alloc_str(vm.page_url.clone()),
        "compatMode" => vm.alloc_str("CSS1Compat".to_string()),
        "characterSet" | "charset" | "inputEncoding" => vm.alloc_str("UTF-8".to_string()),
        "implementation" => make_or_get_dom_implementation(vm)?,
        "documentElement" => d
            .node(id)
            .and_then(|n| n.children.iter().copied().find(|&c| d.element(c).is_some()))
            .map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32)),
        "head" | "body" => {
            if is_xml {
                JsWord::NULL
            } else {
                d.query_selector_all_in(id, name)
                    .into_iter()
                    .next()
                    .map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32))
            }
        }
        "title" => {
            let t = d
                .query_selector_all_in(id, "title")
                .into_iter()
                .next()
                .map_or_else(String::new, |tid| d.text_content(tid));
            vm.alloc_str(t)
        }
        "contentType" => {
            let ct = if is_xml { "application/xml" } else { "text/html" };
            vm.alloc_str(ct.to_string())
        }
        "readyState" => vm.alloc_str("complete".to_string()),
        "styleSheets" | "adoptedStyleSheets" => vm.alloc_arr(Vec::new())?,
        _ => return Ok(None),
    };
    Ok(Some(out))
}

fn proj_element_special_prop(
    vm: &mut RegVm,
    d: &Document,
    id: usize,
    name: &str,
) -> Result<Option<JsWord>, JsTrap> {
    let eid = id as u32;
    match name {
        "classList" => Ok(Some(make_dom_token_list(vm, eid, Some(d))?)),
        "relList"
            if d.element(id).is_some_and(|e| {
                e.tag.eq_ignore_ascii_case("link")
                    || e.tag.eq_ignore_ascii_case("a")
                    || e.tag.eq_ignore_ascii_case("area")
            }) =>
        {
            Ok(Some(make_dom_token_list_attr(vm, eid, "rel", Some(d))?))
        }
        "sandbox"
            if d.element(id)
                .is_some_and(|e| e.tag.eq_ignore_ascii_case("iframe")) =>
        {
            Ok(Some(make_dom_token_list_attr(vm, eid, "sandbox", Some(d))?))
        }
        "dataset" => Ok(Some(make_or_get_dom_string_map(vm, eid, Some(d))?)),
        "style" => Ok(Some(make_or_get_css_style(vm, eid, Some(d))?)),
        "attributes" => {
            if d.element(id).is_none() {
                Ok(Some(JsWord::UNDEFINED))
            } else {
                Ok(Some(make_named_node_map(vm, eid, Some(d))?))
            }
        }
        _ => super::webapi_dom_idl_ext::proj_elem_collection_prop(vm, d, id, name),
    }
}

fn proj_node_core_prop(
    vm: &mut RegVm,
    d: &Document,
    id: usize,
    name: &str,
) -> Result<Option<JsWord>, JsTrap> {
    let w = match name {
        "nodeType" => {
            let t = if d.element(id).is_some() {
                1
            } else if d.is_comment(id) {
                8
            } else if d.is_document_fragment(id) || d.is_shadow_root(id) {
                11
            } else if matches!(d.node(id).map(|n| &n.kind), Some(NodeKind::Document)) {
                9
            } else {
                3
            };
            JsWord::from_int(t)
        }
        "nodeName" => {
            if let Some(e) = d.element(id) {
                let preserve = d.is_xml_node(id) || e.namespace != HtmlNamespace::Html;
                let s = if preserve { e.tag.clone() } else { e.tag.to_ascii_uppercase() };
                vm.alloc_str(s)
            } else {
                let s = if d.is_comment(id) {
                    "#comment"
                } else if d.is_document_fragment(id) || d.is_shadow_root(id) {
                    "#document-fragment"
                } else if matches!(d.node(id).map(|n| &n.kind), Some(NodeKind::Document)) {
                    "#document"
                } else {
                    "#text"
                };
                vm.alloc_str(s.to_string())
            }
        }
        "baseURI" => vm.alloc_str(vm.page_url.clone()),
        "isConnected" => JsWord::from_bool(dom_shadow::is_connected_to_document(d, id)),
        "ownerDocument" => d.owning_subdoc(id).map_or_else(
            || JsWord::from_host(HostBuiltin::Document),
            |sid| JsWord::from_elem_id(sid as u32),
        ),
        "parentNode" => d.node(id).and_then(|n| n.parent).map_or(JsWord::NULL, |p| {
            if p == d.root {
                JsWord::from_host(HostBuiltin::Document)
            } else {
                JsWord::from_elem_id(p as u32)
            }
        }),
        "parentElement" => d
            .node(id)
            .and_then(|n| n.parent)
            .filter(|&p| d.element(p).is_some())
            .map_or(JsWord::NULL, |p| JsWord::from_elem_id(p as u32)),
        "previousSibling" => live_sibling(d, id, true, false),
        "nextSibling" => live_sibling(d, id, false, false),
        "firstChild" => d
            .node(id)
            .and_then(|n| n.children.first().copied())
            .map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32)),
        "lastChild" => d
            .node(id)
            .and_then(|n| n.children.last().copied())
            .map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32)),
        "childNodes" => {
            let kids = d.node(id).map_or_else(Vec::new, |n| {
                n.children
                    .iter()
                    .copied()
                    .map(|c| JsWord::from_elem_id(c as u32))
                    .collect()
            });
            super::webapi_dom_idl_ext::make_node_list(vm, kids)?
        }
        "children" => {
            let kids = d.node(id).map_or_else(Vec::new, |n| {
                n.children
                    .iter()
                    .copied()
                    .filter(|&c| d.element(c).is_some())
                    .map(|c| JsWord::from_elem_id(c as u32))
                    .collect()
            });
            super::webapi_dom_idl_ext::make_html_collection(vm, kids)?
        }
        "firstElementChild" => d
            .node(id)
            .and_then(|n| n.children.iter().copied().find(|&c| d.element(c).is_some()))
            .map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32)),
        "lastElementChild" => d
            .node(id)
            .and_then(|n| {
                n.children
                    .iter()
                    .rev()
                    .copied()
                    .find(|&c| d.element(c).is_some())
            })
            .map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32)),
        "childElementCount" => {
            let cnt = d.node(id).map_or(0, |n| {
                n.children
                    .iter()
                    .filter(|&&c| d.element(c).is_some())
                    .count()
            });
            JsWord::from_int(cnt as i32)
        }
        "previousElementSibling" => live_sibling(d, id, true, true),
        "nextElementSibling" => live_sibling(d, id, false, true),
        "textContent" | "innerText" => {
            let s = d
                .comment_data(id)
                .map_or_else(|| d.text_content(id), str::to_string);
            vm.alloc_str(s)
        }
        "nodeValue" => {
            if let Some(c) = d.comment_data(id) {
                vm.alloc_str(c.to_string())
            } else if matches!(d.node(id).map(|n| &n.kind), Some(NodeKind::Text(_))) {
                vm.alloc_str(d.text_content(id))
            } else {
                JsWord::NULL
            }
        }
        "data" => {
            if let Some(c) = d.comment_data(id) {
                vm.alloc_str(c.to_string())
            } else if matches!(d.node(id).map(|n| &n.kind), Some(NodeKind::Text(_))) {
                vm.alloc_str(d.text_content(id))
            } else {
                return Ok(None);
            }
        }
        "length" => {
            if let Some(c) = d.comment_data(id) {
                JsWord::from_int(c.encode_utf16().count() as i32)
            } else if matches!(d.node(id).map(|n| &n.kind), Some(NodeKind::Text(_))) {
                let n = d.text_content(id).encode_utf16().count() as i32;
                JsWord::from_int(n)
            } else {
                return Ok(None);
            }
        }
        "wholeText" => {
            let Some(wt) = super::webapi_dom_idl_ext::text_whole_text_live(d, id) else {
                return Ok(None);
            };
            vm.alloc_str(wt)
        }
        "assignedSlot"
            if d.element(id).is_some()
                || matches!(d.node(id).map(|n| &n.kind), Some(NodeKind::Text(_))) =>
        {
            d.node(id)
                .and_then(|n| n.assigned_slot)
                .map_or(JsWord::NULL, |s| JsWord::from_elem_id(s as u32))
        }
        _ => return Ok(None),
    };
    Ok(Some(w))
}

fn proj_element_prop(
    vm: &mut RegVm,
    d: &Document,
    id: usize,
    name: &str,
) -> Result<Option<JsWord>, JsTrap> {
    let is_media = d
        .element(id)
        .is_some_and(|e| matches!(e.tag.as_str(), "audio" | "video"));
    let is_img = d
        .element(id)
        .is_some_and(|e| e.tag.eq_ignore_ascii_case("img"));
    let out = match name {
        "namespaceURI" => match d.element(id) {
            Some(e) => vm.alloc_str(e.namespace.uri().to_string()),
            None => return Ok(None),
        },
        "prefix" => match d.element(id) {
            Some(e) if d.is_xml_node(id) || e.namespace != HtmlNamespace::Html => e
                .tag
                .split_once(':')
                .map_or(JsWord::NULL, |(p, _)| vm.alloc_str(p.to_string())),
            Some(_) => JsWord::NULL,
            None => return Ok(None),
        },
        "localName" => match d.element(id) {
            Some(e) => {
                let s = if d.is_xml_node(id) || e.namespace != HtmlNamespace::Html {
                    e.tag.split_once(':').map_or(e.tag.clone(), |(_, l)| l.to_string())
                } else {
                    e.tag.to_ascii_lowercase()
                };
                vm.alloc_str(s)
            }
            None => JsWord::UNDEFINED,
        },
        "tagName" => match d.element(id) {
            Some(e) => {
                let preserve = d.is_xml_node(id) || e.namespace != HtmlNamespace::Html;
                let s = if preserve { e.tag.clone() } else { e.tag.to_ascii_uppercase() };
                vm.alloc_str(s)
            }
            None => JsWord::UNDEFINED,
        },
        "id" => vm.alloc_str(d.element(id).map_or_else(String::new, |e| e.id.clone())),
        "className" => {
            vm.alloc_str(d.element(id).map_or_else(String::new, |e| e.classes.join(" ")))
        }
        "slot" => vm.alloc_str(d.get_attr(id, "slot").unwrap_or("").to_string()),
        "shadowRoot" => d
            .shadow_root_of(id)
            .map_or(JsWord::NULL, |s| JsWord::from_elem_id(s as u32)),
        "customElementRegistry" if d.element(id).is_some() => JsWord::NULL,
        "innerHTML" => vm.alloc_str(d.get_inner_html(id)),
        "outerHTML" => {
            let out = if let Some(e) = d.element(id) {
                format!("<{}>{}</{}>", e.tag, d.get_inner_html(id), e.tag)
            } else if let Some(c) = d.comment_data(id) {
                format!("<!--{c}-->")
            } else {
                d.text_content(id)
            };
            vm.alloc_str(out)
        }
        "value" => vm.alloc_str(d.get_value(id).unwrap_or("").to_string()),
        "src" => vm.resolve_elem_src_word(d, id),
        "currentSrc" if is_media || is_img => vm.resolve_elem_src_word(d, id),
        "naturalWidth" | "naturalHeight" if is_img => JsWord::from_int(0),
        "complete" if is_img => JsWord::FALSE,
        "paused" if is_media => JsWord::TRUE,
        "ended" | "muted" if is_media => JsWord::FALSE,
        "currentTime" | "readyState" if is_media => JsWord::from_int(0),
        "volume" if is_media => JsWord::from_int(1),
        "duration" if is_media => JsWord::from_f64(f64::NAN),
        "preload" if is_media => vm.alloc_str("auto".to_string()),
        "href" => {
            let is_url_elem = d
                .element(id)
                .is_some_and(|e| matches!(e.tag.as_str(), "a" | "area" | "link" | "base"));
            let out = match d.get_attr(id, "href") {
                Some(raw) if is_url_elem => resolve_page_url(&vm.page_url, raw),
                Some(raw) => raw.to_string(),
                None => String::new(),
            };
            vm.alloc_str(out)
        }
        "pathname" | "protocol" | "host" | "hostname" | "port" | "origin" | "search" | "hash"
            if d.element(id)
                .is_some_and(|e| matches!(e.tag.as_str(), "a" | "area")) =>
        {
            let out = match d.get_attr(id, "href") {
                None => vm.alloc_str(String::new()),
                Some(raw) => vm.anchor_url_part_word(raw, name),
            };
            out
        }
        "content" if d.element(id).is_some_and(|e| e.tag == "template") => d
            .template_content(id)
            .map_or(JsWord::NULL, |frag| JsWord::from_elem_id(frag as u32)),
        "contentWindow" | "contentDocument"
            if d.element(id).is_some_and(|e| e.tag == "iframe") =>
        {
            JsWord::NULL
        }
        "scrollLeft" | "scrollTop" => JsWord::from_int(0),
        "clientTop" | "clientLeft" if d.element(id).is_some() => JsWord::from_int(0),
        "currentCSSZoom" if d.element(id).is_some() => JsWord::from_num(1.0),
        "clientWidth" | "offsetWidth" | "scrollWidth" => {
            let (_, _, w, _) = vm.elem_layout_rect(d, id);
            JsWord::from_int(w as i32)
        }
        "clientHeight" | "offsetHeight" | "scrollHeight" => {
            let (_, _, _, h) = vm.elem_layout_rect(d, id);
            JsWord::from_int(h as i32)
        }
        "offsetLeft" => {
            let (x, _, _, _) = vm.elem_layout_rect(d, id);
            JsWord::from_int(x as i32)
        }
        "offsetTop" => {
            let (_, y, _, _) = vm.elem_layout_rect(d, id);
            JsWord::from_int(y as i32)
        }
        "checked" | "selected" => JsWord::from_bool(d.has_attr(id, name)),
        "crossOrigin" => {
            let is_co = d.element(id).is_some_and(|e| {
                matches!(e.tag.as_str(), "script" | "link" | "img" | "video" | "audio")
            });
            if !is_co {
                return Ok(None);
            }
            d.get_attr(id, "crossorigin")
                .map_or(JsWord::NULL, |s| vm.alloc_str(s.to_string()))
        }
        "role" | "charset" => vm.alloc_str(d.get_attr(id, name).unwrap_or("").to_string()),
        "frameBorder" | "scrolling" if d.element(id).is_some_and(|e| e.tag == "iframe") => vm
            .alloc_str(
                d.get_attr(id, &name.to_ascii_lowercase())
                    .unwrap_or("")
                    .to_string(),
            ),
        "text" => {
            let is_t = d.element(id).is_some_and(|e| {
                matches!(e.tag.as_str(), "script" | "option" | "title" | "a")
            });
            if !is_t {
                return Ok(None);
            }
            vm.alloc_str(d.text_content(id))
        }
        _ => {
            let iface = webapi_elem_iface_name(vm, id as u32, Some(d));
            if let Some(w) = reflect_get_word(vm, id as u32, iface, name, Some(d)) {
                w
            } else if let Some(val) = lookup_constant(iface, name) {
                JsWord::from_num(val as f64)
            } else {
                return Ok(None);
            }
        }
    };
    Ok(Some(out))
}

/// Projects any `dom.idl`/`html.idl` property onto a live arena `DomNode` (or `SubDocument` /
/// `ShadowRoot`) directly from `Document` fields.
pub(crate) fn proj_live_node_prop(
    vm: &mut RegVm,
    d: &Document,
    id: usize,
    name: &str,
) -> Result<Option<JsWord>, JsTrap> {
    if matches!(name, "validity" | "willValidate" | "validationMessage")
        && super::webapi_elem_valid::is_validity_elem(d, id)
    {
        return Ok(Some(super::webapi_elem_valid::proj_elem_validity_prop(
            vm, d, id, name,
        )?));
    }
    if let Some(w) = proj_element_special_prop(vm, d, id, name)? {
        return Ok(Some(w));
    }
    if d.is_shadow_root(id) {
        if let Some(w) = proj_shadow_root_prop(vm, d, id, name)? {
            return Ok(Some(w));
        }
    }
    if d.is_document_node(id) {
        if let Some(w) = proj_subdoc_prop(vm, d, id, name)? {
            return Ok(Some(w));
        }
    }
    if let Some(w) = proj_node_core_prop(vm, d, id, name)? {
        return Ok(Some(w));
    }
    proj_element_prop(vm, d, id, name)
}

/// Projects WebIDL DOM prototype getter invocations onto live `ElemId` nodes.
pub(crate) fn proj_elem_proto_get(
    vm: &mut RegVm,
    recv: JsWord,
    eid: u32,
    prop: &str,
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let id = eid as usize;
    let hit = vm.with_doc_ref(doc, |vm, d| {
        if let Some(sym) = vm.syms.get(prop) {
            if let Some(v) = vm.get_elem_expando(eid, sym) {
                return Ok(Some(v));
            }
        }
        proj_live_node_prop(vm, d, id, prop)
    })?;
    if let Some(w) = hit {
        return Ok(w);
    }
    let sym = vm.syms.intern(prop);
    vm.get_prop_non_obj(recv, sym, doc)
}

fn make_or_get_doc_doctype(vm: &mut RegVm, d: &Document) -> Result<JsWord, JsTrap> {
    let Some((pos, dt)) = d.doctype.as_ref() else {
        return Ok(JsWord::NULL);
    };
    let sym = vm.syms.intern("\x01doc_doctype");
    let obj = if let Some(&cached) = vm.globals.get(&sym) {
        if cached.as_obj_id().is_some() {
            cached
        } else {
            let o = super::webapi_events::alloc_web_obj(vm, "DocumentType", "DocumentType")?;
            vm.globals.insert(sym, o);
            o
        }
    } else {
        let o = super::webapi_events::alloc_web_obj(vm, "DocumentType", "DocumentType")?;
        vm.globals.insert(sym, o);
        o
    };
    let name_s = dt.name.as_deref().unwrap_or("html").to_string();
    let pub_s = dt.public_id.as_deref().unwrap_or("").to_string();
    let sys_s = dt.system_id.as_deref().unwrap_or("").to_string();
    let nm = vm.alloc_str(name_s);
    let pb = vm.alloc_str(pub_s);
    let sy = vm.alloc_str(sys_s);
    let root_kids = d.node(d.root).map(|n| n.children.as_slice()).unwrap_or(&[]);
    let idx = (*pos).min(root_kids.len());
    let prev_w = idx
        .checked_sub(1)
        .and_then(|i| root_kids.get(i).copied())
        .map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32));
    let next_w = root_kids
        .get(idx)
        .copied()
        .map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32));
    vm.set_own_slot_name(obj, "\x01dt_name", nm)?;
    vm.set_own_slot_name(obj, "\x01dt_publicId", pb)?;
    vm.set_own_slot_name(obj, "\x01dt_systemId", sy)?;
    vm.set_own_slot_name(obj, "\x01dt_parent", JsWord::from_host(HostBuiltin::Document))?;
    vm.set_own_slot_name(obj, "\x01dt_prev", prev_w)?;
    vm.set_own_slot_name(obj, "\x01dt_next", next_w)?;
    Ok(obj)
}

fn doc_root_all_children(vm: &mut RegVm, d: &Document) -> Result<Vec<JsWord>, JsTrap> {
    let mut kids = doc_root_children(d, false);
    if let Some((pos, _)) = d.doctype.as_ref() {
        let dt_w = make_or_get_doc_doctype(vm, d)?;
        if dt_w != JsWord::NULL {
            let idx = (*pos).min(kids.len());
            kids.insert(idx, dt_w);
        }
    }
    Ok(kids)
}

/// Projects `Node`/`ParentNode`/`Document` prototype getters onto `HostBuiltin::Document`.
pub(crate) fn proj_host_doc_prop(
    vm: &mut RegVm,
    recv: JsWord,
    prop: &str,
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    match prop {
        "doctype" => vm.with_doc_ref(doc, make_or_get_doc_doctype),
        "documentElement" => vm.with_doc_ref(doc, |_vm, d| {
            Ok(doc_root_children(d, true).into_iter().next().unwrap_or(JsWord::NULL))
        }),
        "firstChild" => vm.with_doc_ref(doc, |vm, d| {
            Ok(doc_root_all_children(vm, d)?.into_iter().next().unwrap_or(JsWord::NULL))
        }),
        "lastChild" => vm.with_doc_ref(doc, |vm, d| {
            Ok(doc_root_all_children(vm, d)?.into_iter().last().unwrap_or(JsWord::NULL))
        }),
        "childNodes" => {
            let kids = vm.with_doc_ref(doc, doc_root_all_children)?;
            super::webapi_dom_idl_ext::make_node_list(vm, kids)
        }
        "children" => {
            let kids = vm.with_doc_ref(doc, |_vm, d| Ok(doc_root_children(d, true)))?;
            super::webapi_dom_idl_ext::make_html_collection(vm, kids)
        }
        "customElementRegistry" => super::webapi_dom_idl_ext::make_or_get_doc_custom_element_registry(vm),
        "firstElementChild" => vm.with_doc_ref(doc, |_vm, d| {
            Ok(doc_root_children(d, true).into_iter().next().unwrap_or(JsWord::NULL))
        }),
        "lastElementChild" => vm.with_doc_ref(doc, |_vm, d| {
            Ok(doc_root_children(d, true).into_iter().last().unwrap_or(JsWord::NULL))
        }),
        "childElementCount" => {
            let n = vm.with_doc_ref(doc, |_vm, d| Ok(doc_root_children(d, true).len()))?;
            Ok(JsWord::from_int(n as i32))
        }
        "pointerLockElement" => Ok(JsWord::NULL),
        _ => {
            let sym = vm.syms.intern(prop);
            vm.get_prop_non_obj(recv, sym, doc)
        }
    }
}

fn serialize_detached_outer_html(vm: &mut RegVm, oid: u32) -> JsWord {
    let tag = get_obj_str_prop(vm, oid, "localName")
        .or_else(|| get_obj_str_prop(vm, oid, "tagName").map(|t| t.to_ascii_lowercase()));
    let Some(local) = tag else {
        return JsWord::UNDEFINED;
    };
    let inner = get_obj_str_prop(vm, oid, "innerHTML").unwrap_or_default();
    let attrs = read_kv_entries(vm, oid, KEY_WEB_ATTRS);
    let mut out = String::with_capacity(local.len() * 2 + inner.len() + 8);
    out.push('<');
    out.push_str(&local);
    for (k, v) in attrs {
        out.push(' ');
        out.push_str(&k);
        out.push_str("=\"");
        out.push_str(&v);
        out.push('"');
    }
    out.push('>');
    out.push_str(&inner);
    out.push_str("</");
    out.push_str(&local);
    out.push('>');
    vm.alloc_str(out)
}

fn detached_attr_or_empty(vm: &mut RegVm, oid: u32, attr: &str) -> JsWord {
    let val = read_kv_entries(vm, oid, KEY_WEB_ATTRS)
        .into_iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(attr))
        .map(|(_, v)| v)
        .unwrap_or_default();
    vm.alloc_str(val)
}

fn detached_elem_ns_uri(kind: &str) -> &'static str {
    if kind.starts_with("SVG") {
        HtmlNamespace::Svg.uri()
    } else if kind == "MathMLElement" {
        HtmlNamespace::MathMl.uri()
    } else {
        HtmlNamespace::Html.uri()
    }
}

/// Returns `true` if `prop` is a `URLUtils` property on `HTMLAnchorElement` / `HTMLAreaElement`.
pub(crate) fn is_url_utils_prop(prop: &str) -> bool {
    matches!(
        prop,
        "href"
            | "origin"
            | "protocol"
            | "username"
            | "password"
            | "host"
            | "hostname"
            | "port"
            | "pathname"
            | "search"
            | "hash"
    )
}

fn detached_children_len(vm: &RegVm, oid: u32) -> usize {
    let Some(w) = vm.get_obj_prop_by_name(oid, "children") else {
        return 0;
    };
    if let Some(aid) = w.as_arr_id() {
        return vm.arrays.get(aid as usize).map_or(0, Vec::len);
    }
    w.as_obj_id()
        .and_then(|coid| vm.get_obj_prop_by_name(coid, "\x01col_len"))
        .and_then(|v| v.as_int())
        .unwrap_or(0)
        .max(0) as usize
}

fn detached_children_edge(vm: &RegVm, oid: u32, first: bool) -> JsWord {
    let Some(w) = vm.get_obj_prop_by_name(oid, "children") else {
        return JsWord::NULL;
    };
    if let Some(aid) = w.as_arr_id() {
        return vm
            .arrays
            .get(aid as usize)
            .and_then(|a| if first { a.first() } else { a.last() }.copied())
            .unwrap_or(JsWord::NULL);
    }
    let Some(coid) = w.as_obj_id() else {
        return JsWord::NULL;
    };
    let len = detached_children_len(vm, oid);
    if len == 0 {
        return JsWord::NULL;
    }
    let idx = if first { 0 } else { len - 1 };
    vm.get_obj_prop_by_name(coid, &idx.to_string())
        .unwrap_or(JsWord::NULL)
}

/// Projects `dom.idl` / `html.idl` attributes onto detached `ObjId` DOM nodes.
pub(crate) fn proj_detached_node_prop(
    vm: &mut RegVm,
    oid: u32,
    kind: &str,
    prop: &str,
) -> Result<JsWord, JsTrap> {
    if matches!(kind, "HTMLAnchorElement" | "HTMLAreaElement") && is_url_utils_prop(prop) {
        return Ok(get_detached_anchor_url_prop(vm, oid, prop));
    }
    if let Some(v) = vm.get_obj_prop_by_name(oid, prop) {
        return Ok(v);
    }
    let is_elem = (kind.starts_with("HTML")
        && !matches!(kind, "HTMLCollection" | "HTMLDocument"))
        || kind.starts_with("SVG")
        || matches!(kind, "Element" | "MathMLElement");
    let is_doc_or_sr = matches!(kind, "Document" | "HTMLDocument" | "XMLDocument" | "ShadowRoot");
    let v = match prop {
        "childElementCount" => JsWord::from_int(detached_children_len(vm, oid) as i32),
        "firstElementChild" => detached_children_edge(vm, oid, true),
        "lastElementChild" => detached_children_edge(vm, oid, false),
        "localName" => match get_obj_str_prop(vm, oid, "tagName") {
            Some(t) => vm.alloc_str(t.to_ascii_lowercase()),
            None => JsWord::UNDEFINED,
        },
        "namespaceURI" if is_elem => vm.alloc_str(detached_elem_ns_uri(kind).to_string()),
        "prefix" if is_elem => JsWord::NULL,
        "baseURI" => vm.alloc_str(vm.page_url.clone()),
        "innerText" => vm
            .get_obj_prop_by_name(oid, "textContent")
            .unwrap_or_else(|| vm.alloc_str(String::new())),
        "textContent" => vm
            .get_obj_prop_by_name(oid, "data")
            .unwrap_or_else(|| {
                if matches!(kind, "Document" | "HTMLDocument" | "XMLDocument" | "DocumentType") {
                    JsWord::NULL
                } else {
                    vm.alloc_str(String::new())
                }
            }),
        "wholeText" if kind == "Text" => vm
            .get_obj_prop_by_name(oid, "data")
            .unwrap_or_else(|| vm.alloc_str(String::new())),
        "nodeValue" => vm.get_obj_prop_by_name(oid, "data").unwrap_or(JsWord::NULL),
        "nodeType" if kind == "DocumentType" => JsWord::from_int(10),
        "name" | "publicId" | "systemId" if kind == "DocumentType" => {
            let slot = match prop {
                "name" => "\x01dt_name",
                "publicId" => "\x01dt_publicId",
                _ => "\x01dt_systemId",
            };
            vm.get_obj_prop_by_name(oid, slot)
                .unwrap_or_else(|| vm.alloc_str(String::new()))
        }
        "nodeName" if kind == "DocumentType" => vm
            .get_obj_prop_by_name(oid, "\x01dt_name")
            .or_else(|| vm.get_obj_prop_by_name(oid, "name"))
            .unwrap_or_else(|| vm.alloc_str(String::new())),
        "parentNode" if kind == "DocumentType" => vm
            .get_obj_prop_by_name(oid, "\x01dt_parent")
            .unwrap_or(JsWord::NULL),
        "previousSibling" if kind == "DocumentType" => vm
            .get_obj_prop_by_name(oid, "\x01dt_prev")
            .unwrap_or(JsWord::NULL),
        "nextSibling" if kind == "DocumentType" => vm
            .get_obj_prop_by_name(oid, "\x01dt_next")
            .unwrap_or(JsWord::NULL),
        "innerHTML" if is_elem => vm.alloc_str(String::new()),
        "outerHTML" if is_elem => serialize_detached_outer_html(vm, oid),
        "id" | "slot" | "title" if is_elem => detached_attr_or_empty(vm, oid, prop),
        "className" if is_elem => detached_attr_or_empty(vm, oid, "class"),
        "hidden" if is_elem => {
            let has = read_kv_entries(vm, oid, KEY_WEB_ATTRS)
                .iter()
                .any(|(k, _)| k.eq_ignore_ascii_case("hidden"));
            JsWord::from_bool(has)
        }
        "tabIndex" if is_elem => JsWord::from_int(0),
        "activeElement" | "fullscreenElement" | "pointerLockElement" if is_doc_or_sr => {
            JsWord::NULL
        }
        "styleSheets" | "adoptedStyleSheets" if is_doc_or_sr => vm.alloc_arr(Vec::new())?,
        "host" if kind == "ShadowRoot" => JsWord::NULL,
        "mode" if kind == "ShadowRoot" => vm.alloc_str("open".to_string()),
        "delegatesFocus" if kind == "ShadowRoot" => JsWord::FALSE,
        "slotAssignment" if kind == "ShadowRoot" => vm.alloc_str("named".to_string()),
        "isConnected" => JsWord::FALSE,
        "ownerDocument" => {
            if matches!(kind, "Document" | "HTMLDocument" | "XMLDocument") {
                JsWord::NULL
            } else {
                JsWord::from_host(HostBuiltin::Document)
            }
        }
        "parentNode" | "parentElement" | "firstChild" | "lastChild" | "previousSibling"
        | "nextSibling" | "previousElementSibling" | "nextElementSibling" | "shadowRoot"
        | "assignedSlot" => JsWord::NULL,
        "childNodes" => super::webapi_dom_idl_ext::make_node_list(vm, Vec::new())?,
        "children" => super::webapi_dom_idl_ext::make_html_collection(vm, Vec::new())?,
        _ => {
            if is_elem {
                let attrs = read_kv_entries(vm, oid, KEY_WEB_ATTRS);
                let base = vm.page_url.clone();
                if let Some(rv) = reflect_get_attrs(&attrs, kind, prop, Some(&base)) {
                    return Ok(match rv {
                        ReflectVal::Str(s) => vm.alloc_str(s),
                        ReflectVal::Bool(b) => JsWord::from_bool(b),
                        ReflectVal::Long(n) => JsWord::from_int(n),
                        ReflectVal::ULong(n) => JsWord::from_num(f64::from(n)),
                    });
                }
            }
            JsWord::UNDEFINED
        }
    };
    Ok(v)
}
