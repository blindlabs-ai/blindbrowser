//! Value conversion, equality, indexing, non-object property lookup, and string formatting.

use crate::constants::vm_sentinels::{PREFIX_WIN, SENTINEL_CHAR, SLOT_LEN_MASK, SLOT_TAG_MASK};
use crate::constants::webapi::FN_METHODS;
use crate::html_dom::{Document, NodeKind};
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_intrinsics::reg_storage::get_document_cookie_str;
use crate::reg_intrinsics::reg_webapi::{
    class_node_type_const, format_webapi_obj, get_class_singleton_prop, get_typed_array_index,
    is_node_class, is_singleton_class, make_dom_token_list, make_named_node_map,
    make_or_get_css_style, make_or_get_current_script_stub, make_or_get_dom_implementation,
    make_or_get_dom_string_map, make_or_get_font_face_set, node_type_const,
    populate_node_proto_consts, set_typed_array_index, webapi_u8a_ctor_prop, webapi_u8a_prop,
};
use crate::reg_intrinsics::set_non_obj_prop;
use crate::reg_intrinsics_std::resolve_page_url;
use crate::reg_vm::{BuiltInProtoKind, NativeFn, RegVm};
use crate::reg_vm_call::ClassStaticLookup;
use crate::zero_js_ast::JsTrap;

impl RegVm {
    pub(crate) fn get_prop_non_obj(
        &mut self,
        obj: JsWord,
        sym: SymId,
        doc: Option<&Document>,
    ) -> Result<JsWord, JsTrap> {
        let name = self.syms.resolve(sym).to_string();
        self.check_prop_read_guard(obj, &name)?;
        if name == "prototype" {
            if let Some(p) = self.resolve_proto_prop_mut(obj)? {
                if let (Some(cid), Some(poid)) = (obj.as_class_id(), p.as_obj_id()) {
                    if is_node_class(self, cid) {
                        self.maybe_sync_node_proto_consts();
                        populate_node_proto_consts(self, poid)?;
                    }
                }
                return Ok(p);
            }
        }
        if name == "length" {
            if let Some(aid) = obj.as_arr_id() {
                return Ok(JsWord::from_int(self.arrays.get(aid as usize).map_or(0, Vec::len) as i32));
            }
            if let Some(sid) = obj.as_str_id() {
                return Ok(JsWord::from_int(
                    self.strings.get(sid as usize).map_or(0, |s| s.chars().count()) as i32,
                ));
            }
            if let Some(uid) = obj.as_u8a_id() {
                return Ok(JsWord::from_int(self.u8arrays.get(uid as usize).map_or(0, Vec::len) as i32));
            }
        }
        if name == "size" {
            if let Some(mid) = obj.as_map_id() {
                let n = self.map_ht.get(&mid).map_or_else(
                    || self.maps.get(mid as usize).map_or(0, Vec::len),
                    |h| h.live,
                );
                return Ok(JsWord::from_int(n as i32));
            }
            if let Some(sid) = obj.as_set_id() {
                let n = self.set_ht.get(&sid).map_or_else(
                    || self.sets.get(sid as usize).map_or(0, Vec::len),
                    |h| h.live,
                );
                return Ok(JsWord::from_int(n as i32));
            }
        }
        if let Some(host) = obj.as_host() {
            match host {
                HostBuiltin::Math => match name.as_str() {
                    "PI" => return Ok(JsWord::from_f64(std::f64::consts::PI)),
                    "E" => return Ok(JsWord::from_f64(std::f64::consts::E)),
                    "LN2" => return Ok(JsWord::from_f64(std::f64::consts::LN_2)),
                    "LN10" => return Ok(JsWord::from_f64(std::f64::consts::LN_10)),
                    "LOG2E" => return Ok(JsWord::from_f64(std::f64::consts::LOG2_E)),
                    "LOG10E" => return Ok(JsWord::from_f64(std::f64::consts::LOG10_E)),
                    "SQRT2" => return Ok(JsWord::from_f64(std::f64::consts::SQRT_2)),
                    "SQRT1_2" => return Ok(JsWord::from_f64(std::f64::consts::FRAC_1_SQRT_2)),
                    _ => {}
                },
                HostBuiltin::Zero if name == "version" => {
                    return Ok(self.alloc_str("zerorun-v2".to_string()));
                }
                HostBuiltin::Window => {
                    if name == "eval" || name == "import" {
                        return Err(JsTrap::DynamicCodeForbidden);
                    }
                    if name.starts_with(SENTINEL_CHAR) {
                        return Ok(JsWord::UNDEFINED);
                    }
                    if let Some(&val) = self.globals.get(&sym) {
                        return Ok(val);
                    }
                    return Ok(match name.as_str() {
                        "innerWidth" | "outerWidth" => JsWord::from_int(self.viewport_w as i32),
                        "innerHeight" | "outerHeight" => JsWord::from_int(self.viewport_h as i32),
                        "devicePixelRatio" => JsWord::from_num(self.host_env.device_pixel_ratio),
                        "scrollX" | "pageXOffset" => JsWord::from_num(self.host_env.scroll_x),
                        "scrollY" | "pageYOffset" => JsWord::from_num(self.host_env.scroll_y),
                        "screenX" | "screenY" | "screenLeft" | "screenTop" | "length" => {
                            JsWord::from_int(0)
                        }
                        "closed" => JsWord::FALSE,
                        "origin" => return Ok(self.get_location_prop("origin")),
                        "history" => return crate::reg_intrinsics::reg_webapi::make_or_get_history(self),
                        "trustedTypes" => return crate::reg_intrinsics::reg_webapi::make_or_get_trusted_types(self),
                        "screen" | "visualViewport" => {
                            return self.alloc_window_sub_obj(&name);
                        }
                        "self" | "window" | "top" | "parent" | "frames" => {
                            JsWord::from_host(HostBuiltin::Window)
                        }
                        "document" => JsWord::from_host(HostBuiltin::Document),
                        "navigator" => JsWord::from_host(HostBuiltin::Navigator),
                        "location" => JsWord::from_host(HostBuiltin::Location),
                        "crypto" => JsWord::from_host(HostBuiltin::Crypto),
                        _ => {
                            if let Some(pw) = self.lookup_window_proto_prop(sym, None)? {
                                return Ok(pw);
                            }
                            if let Some(m) = Self::static_host_method_name(HostBuiltin::Window, &name) {
                                return self.alloc_bound_tearoff(BuiltInProtoKind::Object, m, obj);
                            }
                            JsWord::UNDEFINED
                        }
                    });
                }
                HostBuiltin::Location => {
                    let v = self.get_location_prop(&name);
                    if v != JsWord::UNDEFINED {
                        return Ok(v);
                    }
                }
                HostBuiltin::Navigator => match name.as_str() {
                    "userAgent" => return Ok(self.alloc_str(self.host_env.user_agent())),
                    "language" => return Ok(self.alloc_str(self.host_env.language.clone())),
                    "platform" => return Ok(self.alloc_str(self.host_env.platform())),
                    "vendor" => return Ok(self.alloc_str(String::new())),
                    "hardwareConcurrency" => {
                        return Ok(JsWord::from_int(self.host_env.hardware_concurrency as i32));
                    }
                    "maxTouchPoints" => return Ok(JsWord::from_int(0)),
                    "onLine" | "cookieEnabled" => return Ok(JsWord::TRUE),
                    "languages" => {
                        let langs: Vec<JsWord> = self
                            .host_env
                            .languages()
                            .into_iter()
                            .map(|l| self.alloc_str(l))
                            .collect();
                        return self.alloc_arr(langs);
                    }
                    _ => {}
                },
                HostBuiltin::Document => {
                    match name.as_str() {
                        "cookie" => {
                            let c = get_document_cookie_str(self);
                            return Ok(self.alloc_str(c));
                        }
                        "fonts" => return make_or_get_font_face_set(self),
                        "implementation" => return make_or_get_dom_implementation(self),
                        "defaultView" => return Ok(JsWord::from_host(HostBuiltin::Window)),
                        "location" => return Ok(JsWord::from_host(HostBuiltin::Location)),
                        "readyState" => return Ok(self.alloc_str(self.doc_ready_state.to_string())),
                        "visibilityState" => return Ok(self.alloc_str("visible".to_string())),
                        "hidden" | "prerendering" => return Ok(JsWord::FALSE),
                        "fullscreenElement" | "pointerLockElement" => return Ok(JsWord::NULL),
                        "referrer" => return Ok(self.alloc_str(String::new())),
                        "URL" | "documentURI" | "baseURI" => return Ok(self.alloc_str(self.page_url.clone())),
                        "domain" => {
                            let (_, host, _, _, _) = parse_location_parts(self.page_url.trim());
                            return Ok(self.alloc_str(host));
                        }
                        "scripts" => {
                            let els = doc.map_or_else(Vec::new, |d| {
                                d.query_selector_all("script")
                                    .into_iter()
                                    .map(|id| JsWord::from_elem_id(id as u32))
                                    .collect()
                            });
                            return self.alloc_arr(els);
                        }
                        "styleSheets" => {
                            let mut sheets = Vec::new();
                            if let Some(d) = doc {
                                for css in &d.styles {
                                    if !css.trim().is_empty() {
                                        sheets.push(alloc_css_sheet(self, JsWord::NULL)?);
                                    }
                                }
                                for id in d.query_selector_all("style, link") {
                                    let is_sheet = d.element(id).is_some_and(|e| {
                                        e.tag == "style"
                                            || (e.tag == "link"
                                                && d.get_attr(id, "rel").is_some_and(|r| {
                                                    r.split_whitespace().any(|w| {
                                                        w.eq_ignore_ascii_case("stylesheet")
                                                    })
                                                }))
                                    });
                                    if is_sheet {
                                        let owner = JsWord::from_elem_id(id as u32);
                                        sheets.push(alloc_css_sheet(self, owner)?);
                                    }
                                }
                            }
                            return self.alloc_arr(sheets);
                        }
                        "links" => {
                            let els = doc.map_or_else(Vec::new, |d| {
                                d.query_selector_all("a, area")
                                    .into_iter()
                                    .filter(|&id| d.has_attr(id, "href"))
                                    .map(|id| JsWord::from_elem_id(id as u32))
                                    .collect()
                            });
                            return self.alloc_arr(els);
                        }
                        "anchors" => {
                            let els = doc.map_or_else(Vec::new, |d| {
                                d.query_selector_all("a")
                                    .into_iter()
                                    .filter(|&id| d.has_attr(id, "name"))
                                    .map(|id| JsWord::from_elem_id(id as u32))
                                    .collect()
                            });
                            return self.alloc_arr(els);
                        }
                        "embeds" | "plugins" => {
                            let els = doc.map_or_else(Vec::new, |d| {
                                d.query_selector_all("embed")
                                    .into_iter()
                                    .map(|id| JsWord::from_elem_id(id as u32))
                                    .collect()
                            });
                            return self.alloc_arr(els);
                        }
                        "adoptedStyleSheets" => {
                            if let Some(w) = self
                                .syms
                                .get(crate::reg_intrinsics::reg_webapi::KEY_DOC_ADOPTED_SHEETS)
                                .and_then(|s| self.globals.get(&s))
                                .copied()
                            {
                                return Ok(w);
                            }
                            return self.alloc_arr(Vec::new());
                        }
                        "doctype" => {
                            if doc.is_some_and(|d| d.query_selector("html").is_some()) {
                                let dt = self.alloc_obj(None)?;
                                let nm = self.alloc_str("html".to_string());
                                let empty = self.alloc_str(String::new());
                                self.set_obj_prop_name(dt, "name", nm)?;
                                self.set_obj_prop_name(dt, "nodeName", nm)?;
                                self.set_obj_prop_name(dt, "nodeType", JsWord::from_int(10))?;
                                self.set_obj_prop_name(dt, "publicId", empty)?;
                                self.set_obj_prop_name(dt, "systemId", empty)?;
                                self.set_obj_prop_name(
                                    dt,
                                    "ownerDocument",
                                    JsWord::from_host(HostBuiltin::Document),
                                )?;
                                return Ok(dt);
                            }
                            return Ok(JsWord::NULL);
                        }
                        "compatMode" => return Ok(self.alloc_str("CSS1Compat".to_string())),
                        "characterSet" | "charset" | "inputEncoding" => {
                            return Ok(self.alloc_str("UTF-8".to_string()));
                        }
                        "contentType" => return Ok(self.alloc_str("text/html".to_string())),
                        "dir" => return Ok(self.alloc_str(String::new())),
                        "nodeType" => return Ok(JsWord::from_int(9)),
                        "nodeName" => return Ok(self.alloc_str("#document".to_string())),
                        "nodeValue" | "textContent" | "ownerDocument" | "parentNode"
                        | "parentElement" | "previousSibling" | "nextSibling" => {
                            return Ok(JsWord::NULL);
                        }
                        "isConnected" => return Ok(JsWord::TRUE),
                        "activeElement" | "scrollingElement" => {
                            let id = doc.map(|d| d.query_selector("body").unwrap_or(d.root));
                            return Ok(id.map_or(JsWord::NULL, |x| JsWord::from_elem_id(x as u32)));
                        }
                        "currentScript" => {
                            if let Some(d) = doc {
                                if let Some(sid) = d
                                    .query_selector_all("script")
                                    .into_iter()
                                    .find(|&id| {
                                        d.get_attr(id, "src")
                                            .is_some_and(|s| !s.trim().is_empty())
                                    })
                                    .or_else(|| d.query_selector("script"))
                                {
                                    return Ok(JsWord::from_elem_id(sid as u32));
                                }
                            }
                            return make_or_get_current_script_stub(self);
                        }
                        _ => {}
                    }
                    if let Some(d) = doc {
                        match name.as_str() {
                            "head" => {
                                let id = d.query_selector("head").unwrap_or(d.root);
                                return Ok(JsWord::from_elem_id(id as u32));
                            }
                            "body" => {
                                let id = d.query_selector("body").unwrap_or(d.root);
                                return Ok(JsWord::from_elem_id(id as u32));
                            }
                            "documentElement" => {
                                let id = d.query_selector("html").unwrap_or(d.root);
                                return Ok(JsWord::from_elem_id(id as u32));
                            }
                            "title" => {
                                let t = d.query_selector("title").map_or_else(String::new, |id| d.text_content(id));
                                return Ok(self.alloc_str(t));
                            }
                            "images" => {
                                let els = d.query_selector_all("img").into_iter().map(|id| JsWord::from_elem_id(id as u32)).collect();
                                return self.alloc_arr(els);
                            }
                            "forms" => {
                                let els = d.query_selector_all("form").into_iter().map(|id| JsWord::from_elem_id(id as u32)).collect();
                                return self.alloc_arr(els);
                            }
                            _ => {}
                        }
                    }
                    if let Some(c) = node_type_const(&name) {
                        return Ok(c);
                    }
                }
                HostBuiltin::Uint8ArrayCtor => {
                    if let Some(v) = webapi_u8a_ctor_prop(&name) {
                        return Ok(v);
                    }
                }
                _ => {}
            }
        }
        if let Some(uid) = obj.as_u8a_id() {
            if let Some(v) = webapi_u8a_prop(self, uid, &name)? {
                return Ok(v);
            }
        }
        if let Some(cid) = obj.as_class_id() {
            if let Some(oid) = self.get_callable_props_oid(obj) {
                if let Some(o) = self.objects.get(oid as usize) {
                    if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                        return Ok(o.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED));
                    }
                }
            }
            if let Some(val) = get_class_singleton_prop(self, cid, &name) {
                return Ok(val);
            }
            if let Some(val) = class_node_type_const(self, cid, &name) {
                return Ok(val);
            }
        }
        if let Some(eid) = obj.as_elem_id() {
            if let Some(val) = self.get_elem_expando(eid, sym) {
                return Ok(val);
            }
            match name.as_str() {
                "classList" => return make_dom_token_list(self, eid, doc),
                "dataset" => return make_or_get_dom_string_map(self, eid, doc),
                "style" => return make_or_get_css_style(self, eid, doc),
                "attributes" => {
                    if doc.is_some_and(|d| d.element(eid as usize).is_none()) {
                        return Ok(JsWord::UNDEFINED);
                    }
                    return make_named_node_map(self, eid, doc);
                }
                _ => {}
            }
            if doc.as_deref().is_some_and(|d| d.is_shadow_root(eid as usize))
                && matches!(
                    name.as_str(),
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
                return crate::webapi::webapi_dom_proto::get_elem_extra_prop(
                    self, obj, eid, &name, doc,
                );
            }
            if let Some(d) = doc {
                let id = eid as usize;
                let node_sibling = |prev: bool| -> JsWord {
                    let Some(pid) = d.node(id).and_then(|n| n.parent) else { return JsWord::NULL; };
                    let Some(pnode) = d.node(pid) else { return JsWord::NULL; };
                    let Some(pos) = pnode.children.iter().position(|&c| c == id) else { return JsWord::NULL; };
                    let target = if prev { pos.checked_sub(1).and_then(|i| pnode.children.get(i)) } else { pnode.children.get(pos + 1) };
                    target.map_or(JsWord::NULL, |&c| JsWord::from_elem_id(c as u32))
                };
                let found = match name.as_str() {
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
                            Some(Ok(JsWord::from_int(d.text_content(id).encode_utf16().count() as i32)))
                        } else {
                            None
                        }
                    }
                    "ownerDocument" => Some(Ok(JsWord::from_host(HostBuiltin::Document))),
                    "isConnected" => Some(Ok(JsWord::from_bool(doc_node_connected(d, id)))),
                    "previousSibling" => Some(Ok(node_sibling(true))),
                    "nextSibling" => Some(Ok(node_sibling(false))),
                    "firstChild" => Some(Ok(d.node(id).and_then(|n| n.children.first().copied()).map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32)))),
                    "lastChild" => Some(Ok(d.node(id).and_then(|n| n.children.last().copied()).map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32)))),
                    "value" => Some(Ok(self.alloc_str(d.get_value(id).unwrap_or("").to_string()))),
                    "id" => Some(Ok(self.alloc_str(d.element(id).map_or_else(String::new, |e| e.id.clone())))),
                    "className" => Some(Ok(self.alloc_str(d.element(id).map_or_else(String::new, |e| e.classes.join(" "))))),
                    "src" => {
                        let raw = d.get_attr(id, "src").unwrap_or("");
                        let out = if raw.trim().is_empty() {
                            String::new()
                        } else {
                            resolve_page_url(&self.page_url, raw)
                        };
                        Some(Ok(self.alloc_str(out)))
                    }
                    "href" => {
                        let is_url_elem = d.element(id).is_some_and(|e| {
                            matches!(e.tag.as_str(), "a" | "area" | "link" | "base")
                        });
                        let out = match d.get_attr(id, "href") {
                            Some(raw) if is_url_elem => resolve_page_url(&self.page_url, raw),
                            Some(raw) => raw.to_string(),
                            None => String::new(),
                        };
                        Some(Ok(self.alloc_str(out)))
                    }
                    "pathname" | "protocol" | "host" | "hostname" | "port" | "origin" | "search" | "hash"
                        if d.element(id).is_some_and(|e| matches!(e.tag.as_str(), "a" | "area")) =>
                    {
                        let out = match d.get_attr(id, "href") {
                            None => String::new(),
                            Some(raw) => anchor_url_part(&self.page_url, raw, &name),
                        };
                        Some(Ok(self.alloc_str(out)))
                    }
                    "tagName" | "nodeName" => {
                        if let Some(e) = d.element(id) {
                            Some(Ok(self.alloc_str(e.tag.to_ascii_uppercase())))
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
                        self.alloc_str(e.tag.to_ascii_lowercase())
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
                    "parentNode" | "parentElement" => {
                        Some(Ok(d.node(id).and_then(|n| n.parent).map_or(JsWord::NULL, |p| JsWord::from_elem_id(p as u32))))
                    }
                    "previousElementSibling" => {
                        Some(Ok(crate::webapi::webapi_dom_proto::live_elem_sibling(d, id, true)))
                    }
                    "nextElementSibling" => {
                        Some(Ok(crate::webapi::webapi_dom_proto::live_elem_sibling(d, id, false)))
                    }
                    "firstElementChild" => {
                        let fc = d.node(id).and_then(|n| n.children.iter().copied().find(|&c| d.element(c).is_some()));
                        Some(Ok(fc.map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32))))
                    }
                    "lastElementChild" => {
                        let lc = d.node(id).and_then(|n| n.children.iter().rev().copied().find(|&c| d.element(c).is_some()));
                        Some(Ok(lc.map_or(JsWord::NULL, |c| JsWord::from_elem_id(c as u32))))
                    }
                    "children" => {
                        let kids = d.node(id).map_or_else(Vec::new, |n| {
                            n.children.iter().copied().filter(|&c| d.element(c).is_some()).map(|c| JsWord::from_elem_id(c as u32)).collect()
                        });
                        Some(self.alloc_arr(kids))
                    }
                    "childNodes" => {
                        let kids = d.node(id).map_or_else(Vec::new, |n| {
                            n.children.iter().copied().map(|c| JsWord::from_elem_id(c as u32)).collect()
                        });
                        Some(self.alloc_arr(kids))
                    }
                    "shadowRoot" => Some(Ok(d.shadow_root_of(id).map_or(JsWord::NULL, |s| JsWord::from_elem_id(s as u32)))),
                    "content" if d.element(id).is_some_and(|e| e.tag == "template") => {
                        Some(Ok(d.template_content(id).map_or(JsWord::NULL, |frag| JsWord::from_elem_id(frag as u32))))
                    }
                    "contentWindow" | "contentDocument" if d.element(id).is_some_and(|e| e.tag == "iframe") => {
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
                        Some(Ok(JsWord::from_bool(d.has_attr(id, &name))))
                    }
                    "readOnly" => Some(Ok(JsWord::from_bool(d.has_attr(id, "readonly")))),
                    "noModule" => d
                        .element(id)
                        .filter(|e| e.tag == "script")
                        .map(|_| Ok(JsWord::from_bool(d.has_attr(id, "nomodule")))),
                    "crossOrigin" => d
                        .element(id)
                        .filter(|e| matches!(e.tag.as_str(), "script" | "link" | "img" | "video" | "audio"))
                        .map(|_| Ok(d.get_attr(id, "crossorigin").map_or(JsWord::NULL, |s| self.alloc_str(s.to_string())))),
                    "type" | "title" | "name" | "role" | "alt" | "placeholder" | "rel" | "target" => {
                        Some(Ok(self.alloc_str(d.get_attr(id, &name).unwrap_or("").to_string())))
                    }
                    "text" => d
                        .element(id)
                        .filter(|e| matches!(e.tag.as_str(), "script" | "option" | "title" | "a"))
                        .map(|_| Ok(self.alloc_str(d.text_content(id)))),
                    _ => d
                        .element(id)
                        .and_then(|e| reflected_html_attr(&e.tag, &name))
                        .map(|attr| Ok(self.alloc_str(d.get_attr(id, attr).unwrap_or("").to_string())))
                        .or_else(|| node_type_const(&name).map(Ok)),
                };
                if let Some(res) = found {
                    return res;
                }
            } else if let Some(c) = node_type_const(&name) {
                return Ok(c);
            }
        }
        if name != "prototype" {
            if let Some(cid) = obj.as_class_id() {
                match self.lookup_class_static_prop(cid, sym) {
                    Some(ClassStaticLookup::Prop(val)) => return Ok(val),
                    Some(ClassStaticLookup::Method(pid)) => return self.alloc_method_closure(pid),
                    None => {}
                }
            }
        }
        if let Some(oid) = self.get_callable_props_oid(obj) {
            if let Some(o) = self.objects.get(oid as usize) {
                if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                    return Ok(o.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED));
                }
            }
        }
        if let Some(pid) = obj.as_prom_id() {
            let k = SLOT_TAG_MASK | (pid & SLOT_LEN_MASK);
            if let Some(&oid) = self.fn_props.get(&k) {
                if let Some(o) = self.objects.get(oid as usize) {
                    if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                        return Ok(o.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED));
                    }
                }
            }
        }
        if let Some(nid) = obj.as_nat_id() {
            if matches!(self.native_fns.get(nid as usize), Some(NativeFn::NumberCtor)) {
                let num_const = match name.as_str() {
                    "MIN_SAFE_INTEGER" => Some(-9_007_199_254_740_991.0),
                    "MAX_SAFE_INTEGER" => Some(9_007_199_254_740_991.0),
                    "MAX_VALUE" => Some(f64::MAX),
                    "MIN_VALUE" => Some(f64::from_bits(1)),
                    "EPSILON" => Some(f64::EPSILON),
                    "NaN" => Some(f64::NAN),
                    "POSITIVE_INFINITY" => Some(f64::INFINITY),
                    "NEGATIVE_INFINITY" => Some(f64::NEG_INFINITY),
                    _ => None,
                };
                if let Some(v) = num_const {
                    return Ok(JsWord::from_num(v));
                }
            }
        }
        if obj.as_elem_id().is_none() {
            if let Some(tear) = self.get_proto_tearoff_for_non_obj(obj, &name)? {
                return Ok(tear);
            }
        }
        Ok(JsWord::UNDEFINED)
    }

    fn alloc_bound_tearoff(
        &mut self,
        kind: BuiltInProtoKind,
        method: &'static str,
        this_val: JsWord,
    ) -> Result<JsWord, JsTrap> {
        let tear = self.alloc_native(NativeFn::ProtoTearOff { kind, method })?;
        self.alloc_native(NativeFn::BoundFn {
            func: tear,
            this_val,
            bound_args: Vec::new(),
        })
    }

    fn static_host_method_name(host: HostBuiltin, name: &str) -> Option<&'static str> {
        let table: &[&str] = match host {
            HostBuiltin::Object => &[
                "keys", "values", "entries", "assign",
                "freeze", "isFrozen", "seal", "isSealed", "preventExtensions", "isExtensible",
                "getOwnPropertyNames", "getOwnPropertySymbols",
                "getOwnPropertyDescriptor", "getOwnPropertyDescriptors",
                "defineProperty", "defineProperties", "getPrototypeOf", "setPrototypeOf",
                "hasOwn", "create", "fromEntries", "is",
            ],
            HostBuiltin::Array => &["isArray", "from", "of"],
            HostBuiltin::Promise => &["resolve", "reject", "all", "allSettled", "any", "race", "withResolvers"],
            HostBuiltin::Json => &["parse", "stringify"],
            HostBuiltin::Console => &[
                "log", "warn", "error", "info", "debug", "trace", "dir", "table",
                "time", "timeEnd", "group", "groupEnd", "assert", "clear",
            ],
            HostBuiltin::Crypto => &["sha256", "getRandomValues", "randomUUID"],
            HostBuiltin::Zero => &["parseHtml", "stealthClear"],
            HostBuiltin::Math => &[
                "abs", "floor", "ceil", "round", "sqrt", "min", "max", "sin",
                "cos", "tan", "asin", "acos", "atan", "atan2", "exp", "log",
                "log2", "log10", "trunc", "sign", "pow", "hypot", "imul",
                "clz32", "fround", "random",
            ],
            HostBuiltin::Location => &["toString", "assign", "replace", "reload"],
            HostBuiltin::Document => &[
                "getElementById", "querySelector", "querySelectorAll",
                "getElementsByTagName", "getElementsByClassName", "getElementsByName",
                "createElement", "createElementNS", "createTreeWalker", "createEvent",
                "createRange", "elementFromPoint", "elementsFromPoint", "getAnimations",
                "createTextNode", "createDocumentFragment", "createComment",
                "importNode", "adoptNode",
                "addEventListener", "removeEventListener", "dispatchEvent",
                "hasFocus", "getSelection", "write", "writeln",
            ],
            HostBuiltin::Window => &[
                "addEventListener", "removeEventListener", "dispatchEvent",
                "matchMedia", "getComputedStyle", "scrollTo", "scroll",
                "scrollBy", "focus", "blur", "requestIdleCallback", "cancelIdleCallback",
                "setInterval", "getSelection", "postMessage",
            ],
            _ => return None,
        };
        table.iter().find(|&&m| m == name).copied()
    }

    fn callable_host_fn_method(host: HostBuiltin, name: &str) -> Option<&'static str> {
        let callable = matches!(
            host,
            HostBuiltin::Fetch
                | HostBuiltin::BlindFetch
                | HostBuiltin::SetTimeout
                | HostBuiltin::QueueMicrotask
                | HostBuiltin::Object
                | HostBuiltin::Array
                | HostBuiltin::Promise
                | HostBuiltin::MapCtor
                | HostBuiltin::SetCtor
                | HostBuiltin::Uint8ArrayCtor
        );
        if !callable {
            return None;
        }
        FN_METHODS.iter().find(|&&m| m == name).copied()
    }

    pub(crate) fn find_nat_ctor_word<F>(&self, global_name: &str, pred: F) -> Option<JsWord>
    where
        F: Fn(&NativeFn) -> bool,
    {
        if let Some(sym) = self.syms.get(global_name) {
            if let Some(&w) = self.globals.get(&sym) {
                if let Some(nid) = w.as_nat_id() {
                    if self.native_fns.get(nid as usize).is_some_and(&pred) {
                        return Some(w);
                    }
                }
            }
        }
        self.native_fns
            .iter()
            .position(pred)
            .map(|i| JsWord::from_nat_id(i as u32))
    }

    pub(crate) fn get_proto_tearoff_for_non_obj(
        &mut self,
        obj: JsWord,
        name: &str,
    ) -> Result<Option<JsWord>, JsTrap> {
        if let Some(host) = obj.as_host() {
            if let Some(m) = Self::static_host_method_name(host, name) {
                return Ok(Some(self.alloc_bound_tearoff(
                    BuiltInProtoKind::Object,
                    m,
                    obj,
                )?));
            }
            if name == "constructor" && Self::callable_host_fn_method(host, "toString").is_some() {
                if let Some(fw) = self.find_nat_ctor_word("Function", |f| matches!(f, NativeFn::FunctionCtor)) {
                    return Ok(Some(fw));
                }
            }
            if let Some(m) = Self::callable_host_fn_method(host, name) {
                return Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::Function,
                    method: m,
                })?));
            }
            if let Some(&m) = [
                "hasOwnProperty",
                "valueOf",
                "isPrototypeOf",
                "propertyIsEnumerable",
                "toString",
            ]
            .iter()
            .find(|&&m| m == name)
            {
                return Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::Object,
                    method: m,
                })?));
            }
            return Ok(None);
        }
        if let Some(nid) = obj.as_nat_id() {
            match self.native_fns.get(nid as usize) {
                Some(NativeFn::DateCtor) if name == "now" => {
                    return Ok(Some(self.alloc_bound_tearoff(
                        BuiltInProtoKind::Object,
                        "now",
                        obj,
                    )?));
                }
                Some(NativeFn::StringCtor) if name == "fromCharCode" => {
                    return Ok(Some(self.alloc_bound_tearoff(
                        BuiltInProtoKind::Object,
                        "fromCharCode",
                        obj,
                    )?));
                }
                Some(NativeFn::NumberCtor) => {
                    if name == "parseInt" {
                        return Ok(Some(self.alloc_native(NativeFn::ParseInt)?));
                    }
                    if name == "parseFloat" {
                        return Ok(Some(self.alloc_native(NativeFn::ParseFloat)?));
                    }
                    if let Some(&m) = ["isNaN", "isFinite", "isInteger", "isSafeInteger"]
                        .iter()
                        .find(|&&m| m == name)
                    {
                        return Ok(Some(self.alloc_bound_tearoff(
                            BuiltInProtoKind::Object,
                            m,
                            obj,
                        )?));
                    }
                }
                _ => {}
            }
        }
        let ctor = if obj.as_arr_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::Array))
        } else if obj.as_u8a_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::Uint8ArrayCtor))
        } else if obj.as_prom_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::Promise))
        } else if obj.as_map_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::MapCtor))
        } else if obj.as_set_id().is_some() {
            Some(JsWord::from_host(HostBuiltin::SetCtor))
        } else if obj.as_str_id().is_some() {
            self.find_nat_ctor_word("String", |f| matches!(f, NativeFn::StringCtor))
        } else if obj.is_number() {
            self.find_nat_ctor_word("Number", |f| matches!(f, NativeFn::NumberCtor))
        } else if obj == JsWord::TRUE || obj == JsWord::FALSE {
            self.find_nat_ctor_word("Boolean", |f| matches!(f, NativeFn::BooleanCtor))
        } else if obj.is_bigint() {
            self.find_nat_ctor_word("BigInt", |f| matches!(f, NativeFn::BigIntCtor))
        } else {
            None
        };
        if let Some(c) = ctor {
            if let Some(poid) = self.resolve_proto_prop_mut(c)?.and_then(|w| w.as_obj_id()) {
                return self.get_builtin_proto_method_mut(poid, name);
            }
        }
        if obj.as_elem_id().is_some() {
            const ELEM_METHODS: &[&str] = &[
                "setText", "getText", "setValue", "getValue", "setStyle",
                "appendData", "deleteData", "insertData", "replaceData", "substringData",
                "setAttribute", "getAttribute", "hasAttribute", "removeAttribute",
                "setAttributeNS", "getAttributeNS", "hasAttributeNS", "removeAttributeNS",
                "toggleAttribute", "getAttributeNames", "hasAttributes",
                "remove", "removeChild", "insertBefore", "replaceChild", "cloneNode",
                "contains", "isSameNode", "isEqualNode", "hasChildNodes", "getRootNode",
                "append", "prepend", "before", "after", "replaceWith",
                "insertAdjacentHTML", "insertAdjacentElement", "insertAdjacentText",
                "matches", "closest",
                "querySelector", "querySelectorAll", "getElementsByTagName", "getElementsByClassName",
                "attachShadow", "elementFromPoint", "elementsFromPoint",
                "getSelection", "getAnimations",
                "load", "pause", "focus", "blur", "click", "scrollIntoView", "scrollTo", "scroll",
                "play", "getBoundingClientRect", "getClientRects", "canPlayType", "appendChild",
                "addEventListener", "removeEventListener", "dispatchEvent",
                "hasOwnProperty", "toString", "valueOf", "isPrototypeOf", "propertyIsEnumerable",
            ];
            if let Some(&m) = ELEM_METHODS.iter().find(|&&m| m == name) {
                let kind = if m == "toString" {
                    BuiltInProtoKind::Document
                } else {
                    BuiltInProtoKind::Object
                };
                return Ok(Some(self.alloc_bound_tearoff(kind, m, obj)?));
            }
            return Ok(None);
        }
        let is_reflect_obj = obj
            .as_nat_id()
            .is_some_and(|nid| matches!(self.native_fns.get(nid as usize), Some(NativeFn::ReflectObj)));
        if let Some(cid) = obj.as_class_id() {
            if is_singleton_class(self, cid) {
                if let Some(m) = crate::reg_intrinsics::reg_webapi::webapi_singleton_method_name(self, cid, name) {
                    return Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                        kind: BuiltInProtoKind::WebClass(cid),
                        method: m,
                    })?));
                }
                if let Some(&m) = [
                    "toString",
                    "hasOwnProperty",
                    "valueOf",
                    "isPrototypeOf",
                    "propertyIsEnumerable",
                ]
                .iter()
                .find(|&&m| m == name)
                {
                    return Ok(Some(self.alloc_bound_tearoff(
                        BuiltInProtoKind::Object,
                        m,
                        obj,
                    )?));
                }
            }
        }
        if (obj.as_func_id().is_some()
            || (obj.as_nat_id().is_some() && !is_reflect_obj)
            || obj.as_class_id().is_some_and(|cid| !is_singleton_class(self, cid)))
            && name != "prototype"
        {
            if name == "constructor" {
                if let Some(fw) = self.find_nat_ctor_word("Function", |f| matches!(f, NativeFn::FunctionCtor)) {
                    return Ok(Some(fw));
                }
            }
            if let Some(&m) = crate::constants::webapi::FN_METHODS
                .iter()
                .find(|&&m| m == name)
            {
                return Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                    kind: BuiltInProtoKind::Function,
                    method: m,
                })?));
            }
            if let Some(&m) = [
                "hasOwnProperty",
                "valueOf",
                "isPrototypeOf",
                "propertyIsEnumerable",
            ]
            .iter()
            .find(|&&m| m == name)
            {
                return Ok(Some(self.alloc_bound_tearoff(
                    BuiltInProtoKind::Object,
                    m,
                    obj,
                )?));
            }
        }
        if is_reflect_obj {
            if let Some(&m) = [
                "toString",
                "hasOwnProperty",
                "valueOf",
                "isPrototypeOf",
                "propertyIsEnumerable",
            ]
            .iter()
            .find(|&&m| m == name)
            {
                return Ok(Some(self.alloc_bound_tearoff(
                    BuiltInProtoKind::Object,
                    m,
                    obj,
                )?));
            }
        }
        Ok(None)
    }

    fn parse_elem_index(&self, idx: JsWord) -> Option<usize> {
        if let Some(n) = idx.as_int() {
            return (n >= 0).then_some(n as usize);
        }
        if let Some(f) = idx.as_f64() {
            if f.is_finite() && f >= 0.0 && f.fract() == 0.0 && f <= u32::MAX as f64 {
                return Some(f as usize);
            }
            return None;
        }
        if let Some(sid) = idx.as_str_id() {
            let s = self.strings.get(sid as usize)?;
            if s == "0" {
                return Some(0);
            }
            if s.starts_with(|c: char| ('1'..='9').contains(&c))
                && s.bytes().all(|b| b.is_ascii_digit())
            {
                return s.parse::<usize>().ok();
            }
        }
        None
    }

    fn get_location_prop(&mut self, name: &str) -> JsWord {
        let url = self.page_url.clone();
        let trimmed = url.trim();
        let (protocol, hostname, origin, pathname, search) = parse_location_parts(trimmed);
        let (host, port) = extract_location_host_port(trimmed, &hostname);
        let hash = trimmed
            .find('#')
            .map_or_else(String::new, |h| trimmed.get(h..).unwrap_or("").to_string());
        match name {
            "href" => self.alloc_str(url),
            "protocol" => self.alloc_str(protocol),
            "host" => self.alloc_str(host),
            "hostname" => self.alloc_str(hostname),
            "port" => self.alloc_str(port),
            "origin" => self.alloc_str(origin),
            "pathname" => self.alloc_str(pathname),
            "search" => self.alloc_str(search),
            "hash" => self.alloc_str(hash),
            _ => JsWord::UNDEFINED,
        }
    }

    pub(crate) fn get_index_word(
        &mut self,
        obj: JsWord,
        idx: JsWord,
        opt: bool,
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if opt && obj.is_nullish() {
            return Ok(JsWord::UNDEFINED);
        }
        if let Some(aid) = obj.as_arr_id() {
            if let Some(i) = self.parse_elem_index(idx) {
                return Ok(self.arrays.get(aid as usize).and_then(|a| a.get(i)).copied().unwrap_or(JsWord::UNDEFINED));
            }
        }
        if let Some(uid) = obj.as_u8a_id() {
            if let Some(i) = self.parse_elem_index(idx) {
                return Ok(self
                    .u8arrays
                    .get(uid as usize)
                    .and_then(|u| u.get(i))
                    .map_or(JsWord::UNDEFINED, |&b| JsWord::from_int(i32::from(b))));
            }
        }
        if let Some(sid) = obj.as_str_id() {
            if let Some(i) = self.parse_elem_index(idx) {
                let ch = self.strings.get(sid as usize).and_then(|s| s.chars().nth(i));
                return Ok(ch.map_or(JsWord::UNDEFINED, |c| self.alloc_str(c.to_string())));
            }
        }
        if let Some(oid) = obj.as_obj_id() {
            if let Some(i) = self.parse_elem_index(idx) {
                if let Some(v) = get_typed_array_index(self, oid, i) {
                    return Ok(v);
                }
            }
        }
        let key = self.format_word(idx);
        self.check_prop_read_guard(obj, &key)?;
        if key == "__proto__" {
            return self.resolve_dunder_proto_read(obj, doc.as_deref());
        }
        if key.starts_with(SENTINEL_CHAR) {
            return Ok(JsWord::UNDEFINED);
        }
        if key == "prototype" {
            if let Some(p) = self.resolve_proto_prop_mut(obj)? {
                return Ok(p);
            }
        }
        let sym = self.syms.intern(&key);
        if let Some(oid) = obj.as_obj_id() {
            if key == "cssText" && crate::webapi::webapi_cssom::is_css_style_obj(self, oid) {
                return Ok(crate::webapi::webapi_cssom::read_css_style_text(self, oid));
            }
            let mut cur = Some(oid);
            let mut hops = 0u8;
            while let Some(id) = cur {
                if hops >= 32 {
                    break;
                }
                hops = hops.saturating_add(1);
                if !self.accessors.is_empty() {
                    if let Some(v) = self.try_get_accessor_prop(obj, id, sym, doc.as_deref_mut())? {
                        return Ok(v);
                    }
                }
                let (slot_val, class_pid, is_sealed, next_proto) = match self.objects.get(id as usize) {
                    Some(o) => (
                        self.shapes
                            .lookup(o.shape, sym)
                            .and_then(|slot| o.slots.get(usize::from(slot)).copied()),
                        o.class_id
                            .and_then(|cid| self.lookup_class_method(cid, sym))
                            .or_else(|| self.user_proto_method_pid(id, sym)),
                        o.sealed_proto,
                        o.proto,
                    ),
                    None => break,
                };
                if let Some(v) = slot_val {
                    return Ok(v);
                }
                if let Some(v) = self.backing_arr_prop(id, &key) {
                    return Ok(v);
                }
                if let Some(pid) = class_pid {
                    return self.alloc_method_closure(pid);
                }
                if is_sealed {
                    if let Some(mw) = self.get_builtin_proto_method_mut(id, &key)? {
                        return Ok(mw);
                    }
                }
                cur = next_proto;
            }
            return self.fallback_obj_proto_prop(oid, &key);
        }
        self.get_non_obj_prop_unified(obj, sym, &key, doc)
    }

    pub(crate) fn set_index_word(
        &mut self,
        obj: JsWord,
        idx: JsWord,
        val: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        if let Some(aid) = obj.as_arr_id() {
            if let Some(i) = self.parse_elem_index(idx) {
                let cap = self.policy.max_heap_objects.min(1_048_576);
                if let Some(arr) = self.arrays.get_mut(aid as usize) {
                    if i < arr.len() {
                        if let Some(s) = arr.get_mut(i) {
                            *s = val;
                        }
                    } else {
                        if i >= cap {
                            return Err(JsTrap::HeapLimitExceeded);
                        }
                        arr.resize(i, JsWord::UNDEFINED);
                        arr.push(val);
                    }
                }
                return Ok(());
            }
        }
        if let Some(uid) = obj.as_u8a_id() {
            if let Some(i) = self.parse_elem_index(idx) {
                let b = (self.to_num(val) as i32 & 0xFF) as u8;
                if let Some(slot) = self.u8arrays.get_mut(uid as usize).and_then(|u| u.get_mut(i)) {
                    *slot = b;
                }
                return Ok(());
            }
        }
        if let Some(oid) = obj.as_obj_id() {
            if let Some(i) = self.parse_elem_index(idx) {
                if set_typed_array_index(self, oid, i, val)? {
                    return Ok(());
                }
            }
        }
        let key = self.format_word(idx);
        self.check_prop_write_guard_val(obj, &key, val)?;
        if key.starts_with(SENTINEL_CHAR) {
            return Ok(());
        }
        if key == "prototype" && self.write_user_ctor_prototype(obj, val)? {
            return Ok(());
        }
        if let Some(eid) = obj.as_elem_id() {
            return self.set_elem_prop(eid as usize, &key, val, doc);
        }
        if obj.as_obj_id().is_none() {
            let sym = self.syms.intern(&key);
            if set_non_obj_prop(self, obj, sym, val, doc.as_deref_mut())? {
                return Ok(());
            }
        }
        self.set_obj_prop_name_doc(obj, &key, val, doc)
    }

    pub fn format_word(&self, w: JsWord) -> String {
        if w == JsWord::UNDEFINED { return "undefined".to_string(); }
        if w == JsWord::NULL { return "null".to_string(); }
        if w == JsWord::TRUE { return "true".to_string(); }
        if w == JsWord::FALSE { return "false".to_string(); }
        if let Some(i) = w.as_int() { return format!("{i}"); }
        if let Some(bid) = w.as_bigint_id() { return self.bigint_val(bid).to_string(); }
        if let Some(n) = w.as_f64() {
            if n.is_nan() { return "NaN".to_string(); }
            if n.is_infinite() {
                return if n.is_sign_negative() { "-Infinity" } else { "Infinity" }.to_string();
            }
            if n.fract() == 0.0 && (-9_007_199_254_740_991.0..=9_007_199_254_740_991.0).contains(&n) {
                return format!("{}", n as i64);
            }
            return format!("{n}");
        }
        if let Some(sid) = w.as_str_id() {
            return self.strings.get(sid as usize).cloned().unwrap_or_default();
        }
        if let Some(aid) = w.as_arr_id() {
            let parts: Vec<String> = self
                .arrays
                .get(aid as usize)
                .map(|a| a.iter().map(|&x| self.format_word(x)).collect())
                .unwrap_or_default();
            return parts.join(",");
        }
        if w.as_host() == Some(HostBuiltin::Location) {
            return self.page_url.clone();
        }
        if let Some(oid) = w.as_obj_id() {
            if let Some(s) = format_webapi_obj(self, oid) {
                return s;
            }
        }
        "[object]".to_string()
    }

    pub(crate) fn to_num(&self, w: JsWord) -> f64 {
        if let Some(sid) = w.as_str_id() {
            return self
                .strings
                .get(sid as usize)
                .and_then(|s| s.trim().parse::<f64>().ok())
                .unwrap_or(f64::NAN);
        }
        w.to_num_lossy()
    }

    pub(crate) fn is_truthy(&self, w: JsWord) -> bool {
        if let Some(sid) = w.as_str_id() {
            return self.strings.get(sid as usize).is_some_and(|s| !s.is_empty());
        }
        if let Some(bid) = w.as_bigint_id() {
            return self.bigint_val(bid) != 0;
        }
        w.is_truthy_non_str()
    }

    pub(crate) fn strict_eq(&self, a: JsWord, b: JsWord) -> bool {
        if a == b {
            return !a.as_f64().is_some_and(f64::is_nan);
        }
        if let (Some(ba), Some(bb)) = (a.as_bigint_id(), b.as_bigint_id()) {
            return self.bigint_val(ba) == self.bigint_val(bb);
        }
        if a.is_number() && b.is_number() {
            return a.to_num_lossy() == b.to_num_lossy();
        }
        if let (Some(sa), Some(sb)) = (a.as_str_id(), b.as_str_id()) {
            return self.strings.get(sa as usize) == self.strings.get(sb as usize);
        }
        false
    }

    pub(crate) fn loose_eq(&self, a: JsWord, b: JsWord) -> bool {
        if self.strict_eq(a, b) {
            return true;
        }
        if a.is_nullish() && b.is_nullish() {
            return true;
        }
        if let Some(bid) = a.as_bigint_id() {
            return self.loose_eq_bigint(self.bigint_val(bid), b);
        }
        if let Some(bid) = b.as_bigint_id() {
            return self.loose_eq_bigint(self.bigint_val(bid), a);
        }
        if (a.is_number() && b.as_str_id().is_some()) || (a.as_str_id().is_some() && b.is_number()) {
            return self.to_num(a) == self.to_num(b);
        }
        false
    }

    fn loose_eq_bigint(&self, bi: i128, other: JsWord) -> bool {
        if let Some(i) = other.as_int() {
            return bi == i128::from(i);
        }
        if let Some(n) = other.as_f64() {
            return n.is_finite()
                && n.fract() == 0.0
                && n >= -170_141_183_460_469_231_731_687_303_715_884_105_728.0
                && n < 170_141_183_460_469_231_731_687_303_715_884_105_728.0
                && (n as i128) == bi;
        }
        if other == JsWord::TRUE {
            return bi == 1;
        }
        if other == JsWord::FALSE {
            return bi == 0;
        }
        if let Some(sid) = other.as_str_id() {
            return self
                .strings
                .get(sid as usize)
                .and_then(|s| crate::reg_vm::parse_bigint(s).ok())
                .is_some_and(|v| v == bi);
        }
        false
    }

    pub(crate) fn typeof_word(&self, w: JsWord) -> &'static str {
        if w == JsWord::UNDEFINED {
            "undefined"
        } else if w == JsWord::NULL {
            "object"
        } else if w.is_bool() {
            "boolean"
        } else if w.is_number() {
            "number"
        } else if w.is_bigint() {
            "bigint"
        } else if w.as_str_id().is_some() {
            "string"
        } else if w.as_func_id().is_some()
            || w.as_class_id().is_some_and(|cid| !is_singleton_class(self, cid))
            || w.as_nat_id().is_some()
            || matches!(
                w.as_host(),
                Some(
                    HostBuiltin::BlindFetch
                        | HostBuiltin::Fetch
                        | HostBuiltin::SetTimeout
                        | HostBuiltin::QueueMicrotask
                        | HostBuiltin::Object
                        | HostBuiltin::Array
                        | HostBuiltin::Promise
                        | HostBuiltin::MapCtor
                        | HostBuiltin::SetCtor
                        | HostBuiltin::Uint8ArrayCtor
                )
            )
        {
            "function"
        } else {
            "object"
        }
    }

    fn alloc_window_sub_obj(&mut self, name: &str) -> Result<JsWord, JsTrap> {
        let key = format!("{PREFIX_WIN}{name}");
        let sym = self.syms.intern(&key);
        if let Some(&cached) = self.globals.get(&sym) {
            return Ok(cached);
        }
        let obj = self.alloc_obj(None)?;
        match name {
            "screen" => {
                for (k, v) in [
                    ("width", 1280), ("height", 720), ("availWidth", 1280),
                    ("availHeight", 720), ("colorDepth", 24), ("pixelDepth", 24),
                ] {
                    self.set_obj_prop_name(obj, k, JsWord::from_int(v))?;
                }
            }
            _ => {
                for (k, v) in [
                    ("width", 1280), ("height", 720), ("scale", 1),
                    ("offsetLeft", 0), ("offsetTop", 0), ("pageLeft", 0), ("pageTop", 0),
                ] {
                    self.set_obj_prop_name(obj, k, JsWord::from_int(v))?;
                }
            }
        }
        self.globals.insert(sym, obj);
        Ok(obj)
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
        let is_root = d.element(id).is_some_and(|e| matches!(e.tag.as_str(), "html" | "body"));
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
        "referrerPolicy" if matches!(tag, "iframe" | "script" | "link" | "a" | "img") => Some("referrerpolicy"),
        _ => None,
    }
}

fn doc_node_connected(d: &Document, id: usize) -> bool {
    let mut cur = Some(id);
    for _ in 0..512 {
        let Some(nid) = cur else {
            return false;
        };
        if nid == d.root {
            return true;
        }
        cur = d.node(nid).and_then(|n| n.parent);
    }
    false
}

fn parse_location_parts(url: &str) -> (String, String, String, String, String) {
    let Some(pos) = url.find("://") else {
        let proto = url.find(':').map_or_else(String::new, |p| url.get(..=p).unwrap_or("").to_string());
        return (proto, String::new(), "null".to_string(), url.to_string(), String::new());
    };
    let protocol = format!("{}:", url.get(..pos).unwrap_or(""));
    let rest = url.get(pos.saturating_add(3)..).unwrap_or("");
    let auth_len = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let auth = rest.get(..auth_len).unwrap_or("");
    let origin = url.get(..pos.saturating_add(3).saturating_add(auth_len)).unwrap_or("").to_string();
    let host_port = auth.split('@').next_back().unwrap_or("");
    let hostname = host_port.split(':').next().unwrap_or("").to_string();
    let tail = rest.get(auth_len..).unwrap_or("");
    let no_hash = tail.split('#').next().unwrap_or("");
    let (pathname, search) = match no_hash.find('?') {
        Some(q) => {
            let p = no_hash.get(..q).unwrap_or("");
            let s = no_hash.get(q..).unwrap_or("");
            (if p.is_empty() { "/".to_string() } else { p.to_string() }, s.to_string())
        }
        None => (
            if no_hash.is_empty() { "/".to_string() } else { no_hash.to_string() },
            String::new(),
        ),
    };
    (protocol, hostname, origin, pathname, search)
}

fn alloc_css_sheet(vm: &mut RegVm, owner: JsWord) -> Result<JsWord, JsTrap> {
    let sheet = vm.alloc_obj(None)?;
    let rules = vm.alloc_arr(Vec::new())?;
    let ty = vm.alloc_str("text/css".to_string());
    vm.set_obj_prop_name(sheet, "ownerNode", owner)?;
    vm.set_obj_prop_name(sheet, "cssRules", rules)?;
    vm.set_obj_prop_name(sheet, "rules", rules)?;
    vm.set_obj_prop_name(sheet, "type", ty)?;
    vm.set_obj_prop_name(sheet, "disabled", JsWord::FALSE)?;
    Ok(sheet)
}

fn extract_location_host_port(trimmed: &str, hostname: &str) -> (String, String) {
    if let Ok(p) = crate::reg_intrinsics::reg_webapi::parse_url_components(trimmed, None) {
        return (p.host, p.port);
    }
    let port = trimmed
        .find("://")
        .and_then(|pos| {
            let rest = trimmed.get(pos.saturating_add(3)..)?;
            let auth_len = rest.find(['/', '?', '#']).unwrap_or(rest.len());
            let auth = rest.get(..auth_len)?;
            let host_port = auth.split('@').next_back()?;
            host_port.strip_prefix(hostname)?.strip_prefix(':')
        })
        .unwrap_or("")
        .to_string();
    let host = if port.is_empty() {
        hostname.to_string()
    } else {
        format!("{hostname}:{port}")
    };
    (host, port)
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
