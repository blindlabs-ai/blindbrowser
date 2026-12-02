//! Element/Node non-object property getters and layout rectangle calculation.

use crate::html_dom::{dom_shadow::is_connected_to_document, Document, NodeKind};
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_intrinsics::reg_webapi::{
    make_dom_token_list, make_named_node_map, make_or_get_css_style,
    make_or_get_dom_implementation, make_or_get_dom_string_map, node_type_const,
};
use crate::reg_intrinsics_std::resolve_page_url;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

use super::host_prop::{extract_location_host_port, parse_location_parts};

impl RegVm {
    pub(super) fn get_elem_prop_non_obj(
        &mut self,
        obj: JsWord,
        eid: u32,
        sym: SymId,
        name: &str,
        doc: Option<&Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        if let Some(val) = self.get_elem_expando(eid, sym) {
            return Ok(Some(val));
        }
        let id = eid as usize;
        self.with_doc_ref(doc, |vm, d| {
            match name {
                "classList" => return Ok(Some(make_dom_token_list(vm, eid, Some(d))?)),
                "dataset" => return Ok(Some(make_or_get_dom_string_map(vm, eid, Some(d))?)),
                "style" => return Ok(Some(make_or_get_css_style(vm, eid, Some(d))?)),
                "attributes" => {
                    if d.element(id).is_none() {
                        return Ok(Some(JsWord::UNDEFINED));
                    }
                    return Ok(Some(make_named_node_map(vm, eid, Some(d))?));
                }
                _ => {}
            }
            if d.is_shadow_root(id)
                && matches!(
                    name,
                    "host"
                        | "mode"
                        | "delegatesFocus"
                        | "slotAssignment"
                        | "activeElement"
                        | "fullscreenElement"
                        | "pointerLockElement"
                        | "styleSheets"
                        | "adoptedStyleSheets"
                )
            {
                return Ok(Some(crate::webapi::webapi_dom_proto::get_elem_extra_prop(
                    vm,
                    obj,
                    eid,
                    name,
                    Some(d),
                )?));
            }
            if d.is_document_node(id) {
                if let Some(res) = vm.get_subdoc_elem_prop(d, id, name)? {
                    return Ok(Some(res));
                }
            }
            Ok(vm.get_arena_node_prop(d, id, name)?)
        })
    }

    fn get_subdoc_elem_prop(
        &mut self,
        d: &Document,
        id: usize,
        name: &str,
    ) -> Result<Option<JsWord>, JsTrap> {
        let is_xml = d.is_xml_node(id);
        let out = match name {
            "nodeType" => JsWord::from_int(9),
            "nodeName" => self.alloc_str("#document".to_string()),
            "tagName" | "localName" => JsWord::UNDEFINED,
            "nodeValue" | "textContent" | "parentNode" | "parentElement" | "previousSibling"
            | "nextSibling" | "previousElementSibling" | "nextElementSibling"
            | "ownerDocument" | "defaultView" | "activeElement" | "fullscreenElement"
            | "pointerLockElement" => JsWord::NULL,
            "isConnected" => JsWord::FALSE,
            "implementation" => make_or_get_dom_implementation(self)?,
            "documentElement" => d
                .node(id)
                .and_then(|n| n.children.iter().copied().find(|&c| d.element(c).is_some()))
                .map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32)),
            "head" => {
                if is_xml {
                    JsWord::NULL
                } else {
                    d.query_selector_all_in(id, "head")
                        .into_iter()
                        .next()
                        .map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32))
                }
            }
            "body" => {
                if is_xml {
                    JsWord::NULL
                } else {
                    d.query_selector_all_in(id, "body")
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
                self.alloc_str(t)
            }
            "contentType" => {
                let ct = if is_xml { "application/xml" } else { "text/html" };
                self.alloc_str(ct.to_string())
            }
            "readyState" => self.alloc_str("complete".to_string()),
            "styleSheets" | "adoptedStyleSheets" => self.alloc_arr(Vec::new())?,
            _ => return Ok(None),
        };
        Ok(Some(out))
    }

    fn get_arena_node_prop(
        &mut self,
        d: &Document,
        id: usize,
        name: &str,
    ) -> Result<Option<JsWord>, JsTrap> {
        let node_sibling = |prev: bool| -> JsWord {
            let Some(pid) = d.node(id).and_then(|n| n.parent) else {
                return JsWord::NULL;
            };
            let Some(pnode) = d.node(pid) else {
                return JsWord::NULL;
            };
            let Some(pos) = pnode.children.iter().position(|&c| c == id) else {
                return JsWord::NULL;
            };
            let target = if prev {
                pos.checked_sub(1).and_then(|i| pnode.children.get(i))
            } else {
                pnode.children.get(pos + 1)
            };
            target.map_or(JsWord::NULL, |&c| JsWord::from_elem_id(c as u32))
        };
        let is_media = d
            .element(id)
            .is_some_and(|e| matches!(e.tag.as_str(), "audio" | "video"));
        let found = match name {
            "textContent" | "innerText" => {
                let s = d
                    .comment_data(id)
                    .map_or_else(|| d.text_content(id), str::to_string);
                Some(Ok(self.alloc_str(s)))
            }
            "innerHTML" => Some(Ok(self.alloc_str(d.get_inner_html(id)))),
            "outerHTML" => {
                let out = if let Some(e) = d.element(id) {
                    format!("<{}>{}</{}>", e.tag, d.get_inner_html(id), e.tag)
                } else if let Some(c) = d.comment_data(id) {
                    format!("<!--{c}-->")
                } else {
                    d.text_content(id)
                };
                Some(Ok(self.alloc_str(out)))
            }
            "nodeValue" => {
                let v = if let Some(c) = d.comment_data(id) {
                    self.alloc_str(c.to_string())
                } else if matches!(d.node(id).map(|n| &n.kind), Some(NodeKind::Text(_))) {
                    self.alloc_str(d.text_content(id))
                } else {
                    JsWord::NULL
                };
                Some(Ok(v))
            }
            "data" => {
                if let Some(c) = d.comment_data(id) {
                    Some(Ok(self.alloc_str(c.to_string())))
                } else if matches!(d.node(id).map(|n| &n.kind), Some(NodeKind::Text(_))) {
                    Some(Ok(self.alloc_str(d.text_content(id))))
                } else {
                    None
                }
            }
            "length" => {
                if let Some(c) = d.comment_data(id) {
                    Some(Ok(JsWord::from_int(c.encode_utf16().count() as i32)))
                } else if matches!(d.node(id).map(|n| &n.kind), Some(NodeKind::Text(_))) {
                    let n = d.text_content(id).encode_utf16().count() as i32;
                    Some(Ok(JsWord::from_int(n)))
                } else {
                    None
                }
            }
            "ownerDocument" => {
                let owner = d.owning_subdoc(id).map_or_else(
                    || JsWord::from_host(HostBuiltin::Document),
                    |sid| JsWord::from_elem_id(sid as u32),
                );
                Some(Ok(owner))
            }
            "isConnected" => Some(Ok(JsWord::from_bool(is_connected_to_document(d, id)))),
            "previousSibling" => Some(Ok(node_sibling(true))),
            "nextSibling" => Some(Ok(node_sibling(false))),
            "firstChild" => Some(Ok(d
                .node(id)
                .and_then(|n| n.children.first().copied())
                .map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32)))),
            "lastChild" => Some(Ok(d
                .node(id)
                .and_then(|n| n.children.last().copied())
                .map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32)))),
            "value" => Some(Ok(self.alloc_str(d.get_value(id).unwrap_or("").to_string()))),
            "id" => Some(Ok(self.alloc_str(
                d.element(id).map_or_else(String::new, |e| e.id.clone()),
            ))),
            "className" => Some(Ok(self.alloc_str(
                d.element(id)
                    .map_or_else(String::new, |e| e.classes.join(" ")),
            ))),
            "src" => Some(Ok(self.resolve_elem_src(d, id))),
            "currentSrc" if is_media => Some(Ok(self.resolve_elem_src(d, id))),
            "paused" if is_media => Some(Ok(JsWord::TRUE)),
            "ended" | "muted" | "loop" | "autoplay" if is_media => Some(Ok(JsWord::FALSE)),
            "currentTime" | "readyState" if is_media => Some(Ok(JsWord::from_int(0))),
            "volume" if is_media => Some(Ok(JsWord::from_int(1))),
            "duration" if is_media => Some(Ok(JsWord::from_f64(f64::NAN))),
            "preload" if is_media => Some(Ok(self.alloc_str("auto".to_string()))),
            "href" => {
                let is_url_elem = d
                    .element(id)
                    .is_some_and(|e| matches!(e.tag.as_str(), "a" | "area" | "link" | "base"));
                let out = match d.get_attr(id, "href") {
                    Some(raw) if is_url_elem => resolve_page_url(&self.page_url, raw),
                    Some(raw) => raw.to_string(),
                    None => String::new(),
                };
                Some(Ok(self.alloc_str(out)))
            }
            "pathname" | "protocol" | "host" | "hostname" | "port" | "origin" | "search"
            | "hash"
                if d.element(id)
                    .is_some_and(|e| matches!(e.tag.as_str(), "a" | "area")) =>
            {
                let out = match d.get_attr(id, "href") {
                    None => String::new(),
                    Some(raw) => anchor_url_part(&self.page_url, raw, name),
                };
                Some(Ok(self.alloc_str(out)))
            }
            "tagName" | "nodeName" => {
                if let Some(e) = d.element(id) {
                    let s = if d.is_xml_node(id) {
                        e.tag.clone()
                    } else {
                        e.tag.to_ascii_uppercase()
                    };
                    Some(Ok(self.alloc_str(s)))
                } else if name == "tagName" {
                    Some(Ok(JsWord::UNDEFINED))
                } else {
                    let s = if d.is_comment(id) {
                        "#comment"
                    } else if d.is_document_fragment(id) {
                        "#document-fragment"
                    } else if matches!(d.node(id).map(|n| &n.kind), Some(NodeKind::Document)) {
                        "#document"
                    } else {
                        "#text"
                    };
                    Some(Ok(self.alloc_str(s.to_string())))
                }
            }
            "localName" => Some(Ok(d.element(id).map_or(JsWord::UNDEFINED, |e| {
                let s = if d.is_xml_node(id) {
                    e.tag.clone()
                } else {
                    e.tag.to_ascii_lowercase()
                };
                self.alloc_str(s)
            }))),
            "nodeType" => {
                let t = if d.element(id).is_some() {
                    1
                } else if d.is_comment(id) {
                    8
                } else if d.is_document_fragment(id) {
                    11
                } else if matches!(d.node(id).map(|n| &n.kind), Some(NodeKind::Document)) {
                    9
                } else {
                    3
                };
                Some(Ok(JsWord::from_int(t)))
            }
            "parentNode" | "parentElement" => Some(Ok(d
                .node(id)
                .and_then(|n| n.parent)
                .map_or(JsWord::NULL, |p| JsWord::from_elem_id(p as u32)))),
            "previousElementSibling" => {
                Some(Ok(crate::webapi::webapi_dom_proto::live_elem_sibling(d, id, true)))
            }
            "nextElementSibling" => {
                Some(Ok(crate::webapi::webapi_dom_proto::live_elem_sibling(d, id, false)))
            }
            "firstElementChild" => {
                let fc = d
                    .node(id)
                    .and_then(|n| n.children.iter().copied().find(|&c| d.element(c).is_some()));
                Some(Ok(fc.map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32))))
            }
            "lastElementChild" => {
                let lc = d.node(id).and_then(|n| {
                    n.children
                        .iter()
                        .rev()
                        .copied()
                        .find(|&c| d.element(c).is_some())
                });
                Some(Ok(lc.map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32))))
            }
            "childElementCount" => {
                let cnt = d.node(id).map_or(0, |n| {
                    n.children
                        .iter()
                        .filter(|&&c| d.element(c).is_some())
                        .count()
                });
                Some(Ok(JsWord::from_int(cnt as i32)))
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
                Some(self.alloc_arr(kids))
            }
            "childNodes" => {
                let kids = d.node(id).map_or_else(Vec::new, |n| {
                    n.children
                        .iter()
                        .copied()
                        .map(|c| JsWord::from_elem_id(c as u32))
                        .collect()
                });
                Some(self.alloc_arr(kids))
            }
            "shadowRoot" => Some(Ok(d
                .shadow_root_of(id)
                .map_or(JsWord::NULL, |s| JsWord::from_elem_id(s as u32)))),
            "content" if d.element(id).is_some_and(|e| e.tag == "template") => Some(Ok(d
                .template_content(id)
                .map_or(JsWord::NULL, |frag| JsWord::from_elem_id(frag as u32)))),
            "contentWindow" | "contentDocument"
                if d.element(id).is_some_and(|e| e.tag == "iframe") =>
            {
                Some(Ok(JsWord::NULL))
            }
            "scrollLeft" | "scrollTop" | "tabIndex" => Some(Ok(JsWord::from_int(0))),
            "clientWidth" | "offsetWidth" | "scrollWidth" => {
                let (_, _, w, _) = self.elem_layout_rect(d, id);
                Some(Ok(JsWord::from_int(w as i32)))
            }
            "clientHeight" | "offsetHeight" | "scrollHeight" => {
                let (_, _, _, h) = self.elem_layout_rect(d, id);
                Some(Ok(JsWord::from_int(h as i32)))
            }
            "offsetLeft" => {
                let (x, _, _, _) = self.elem_layout_rect(d, id);
                Some(Ok(JsWord::from_int(x as i32)))
            }
            "offsetTop" => {
                let (_, y, _, _) = self.elem_layout_rect(d, id);
                Some(Ok(JsWord::from_int(y as i32)))
            }
            "hidden" | "disabled" | "checked" | "selected" | "async" | "defer" => {
                Some(Ok(JsWord::from_bool(d.has_attr(id, name))))
            }
            "readOnly" => Some(Ok(JsWord::from_bool(d.has_attr(id, "readonly")))),
            "noModule" => d
                .element(id)
                .filter(|e| e.tag == "script")
                .map(|_| Ok(JsWord::from_bool(d.has_attr(id, "nomodule")))),
            "crossOrigin" => d
                .element(id)
                .filter(|e| {
                    matches!(e.tag.as_str(), "script" | "link" | "img" | "video" | "audio")
                })
                .map(|_| {
                    Ok(d.get_attr(id, "crossorigin")
                        .map_or(JsWord::NULL, |s| self.alloc_str(s.to_string())))
                }),
            "type" | "title" | "name" | "role" | "alt" | "placeholder" | "rel" | "target" => {
                Some(Ok(self.alloc_str(
                    d.get_attr(id, name).unwrap_or("").to_string(),
                )))
            }
            "text" => d
                .element(id)
                .filter(|e| matches!(e.tag.as_str(), "script" | "option" | "title" | "a"))
                .map(|_| Ok(self.alloc_str(d.text_content(id)))),
            _ => d
                .element(id)
                .and_then(|e| reflected_html_attr(&e.tag, name))
                .map(|attr| Ok(self.alloc_str(d.get_attr(id, attr).unwrap_or("").to_string())))
                .or_else(|| node_type_const(name).map(Ok)),
        };
        match found {
            Some(res) => Ok(Some(res?)),
            None => Ok(None),
        }
    }

    fn resolve_elem_src(&mut self, d: &Document, id: usize) -> JsWord {
        let raw = d.get_attr(id, "src").unwrap_or("").trim();
        let out = if raw.is_empty() {
            String::new()
        } else if raw.starts_with("blob:") {
            raw.to_string()
        } else {
            resolve_page_url(&self.page_url, raw)
        };
        self.alloc_str(out)
    }

    pub(crate) fn elem_layout_rect(&self, d: &Document, id: usize) -> (u32, u32, u32, u32) {
        let mut cur = Some(id);
        let mut connected = false;
        for _ in 0..512 {
            let Some(nid) = cur else { break };
            if d.has_attr(nid, "hidden") {
                return (0, 0, 0, 0);
            }
            if let Some(st) = d.get_attr(nid, "style") {
                let low = st.to_ascii_lowercase();
                if low.contains("display:none") || low.contains("display: none") {
                    return (0, 0, 0, 0);
                }
            }
            if nid == d.root {
                connected = true;
                break;
            }
            cur = d.node(nid).and_then(|n| n.parent);
        }
        if let Some(&(x, y, w, h)) = self.layout_bounds.get(&(id as u32)) {
            return (x, y, w, h);
        }
        if !connected {
            return (0, 0, 0, 0);
        }
        let is_root = d
            .element(id)
            .is_some_and(|e| matches!(e.tag.as_str(), "html" | "body"));
        (0, 0, self.viewport_w, if is_root { self.viewport_h } else { 0 })
    }
}

fn reflected_html_attr(tag: &str, prop: &str) -> Option<&'static str> {
    match prop {
        "content" if tag == "meta" => Some("content"),
        "httpEquiv" if tag == "meta" => Some("http-equiv"),
        "nonce" => Some("nonce"),
        "charset" => Some("charset"),
        "lang" => Some("lang"),
        "dir" => Some("dir"),
        "accessKey" => Some("accesskey"),
        "as" if tag == "link" => Some("as"),
        "media" if matches!(tag, "link" | "style" | "meta" | "source") => Some("media"),
        "integrity" if matches!(tag, "script" | "link") => Some("integrity"),
        "action" if tag == "form" => Some("action"),
        "method" if tag == "form" => Some("method"),
        "srcdoc" if tag == "iframe" => Some("srcdoc"),
        "sandbox" if tag == "iframe" => Some("sandbox"),
        "allow" if tag == "iframe" => Some("allow"),
        "scrolling" if tag == "iframe" => Some("scrolling"),
        "width" if tag == "iframe" => Some("width"),
        "height" if tag == "iframe" => Some("height"),
        "loading" if matches!(tag, "iframe" | "img") => Some("loading"),
        "frameBorder" if tag == "iframe" => Some("frameborder"),
        "referrerPolicy" if matches!(tag, "iframe" | "script" | "link" | "a" | "img") => {
            Some("referrerpolicy")
        }
        _ => None,
    }
}

fn anchor_url_part(page_url: &str, raw: &str, prop: &str) -> String {
    if let Ok(p) = crate::reg_intrinsics::reg_webapi::parse_url_components(raw, Some(page_url)) {
        return match prop {
            "pathname" => p.pathname,
            "protocol" => p.protocol,
            "host" => p.host,
            "hostname" => p.hostname,
            "port" => p.port,
            "origin" => p.origin,
            "search" => p.search,
            _ => p.hash,
        };
    }
    let resolved = resolve_page_url(page_url, raw);
    let trimmed = resolved.trim();
    let (protocol, hostname, origin, pathname, search) = parse_location_parts(trimmed);
    let (host, port) = extract_location_host_port(trimmed, &hostname);
    let hash = trimmed
        .find('#')
        .map_or_else(String::new, |h| trimmed.get(h..).unwrap_or("").to_string());
    match prop {
        "pathname" => pathname,
        "protocol" => protocol,
        "host" => host,
        "hostname" => hostname,
        "port" => port,
        "origin" => origin,
        "search" => search,
        _ => hash,
    }
}
