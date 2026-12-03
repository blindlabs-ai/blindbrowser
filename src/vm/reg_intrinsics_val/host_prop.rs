//! HostBuiltin property getters (Math, Window, Location, Navigator, Document).

use crate::constants::vm_sentinels::{PREFIX_WIN, SENTINEL_CHAR};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_intrinsics::reg_storage::get_document_cookie_str;
use crate::reg_intrinsics::reg_webapi::{
    make_or_get_current_script_stub, make_or_get_dom_implementation, make_or_get_font_face_set,
    node_type_const,
};
use crate::reg_vm::{BuiltInProtoKind, RegVm};
use crate::zero_js_ast::JsTrap;

impl RegVm {
    pub(super) fn get_host_builtin_prop(
        &mut self,
        host: HostBuiltin,
        obj: JsWord,
        sym: SymId,
        name: &str,
        doc: Option<&Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        match host {
            HostBuiltin::Math => match name {
                "PI" => return Ok(Some(JsWord::from_f64(std::f64::consts::PI))),
                "E" => return Ok(Some(JsWord::from_f64(std::f64::consts::E))),
                "LN2" => return Ok(Some(JsWord::from_f64(std::f64::consts::LN_2))),
                "LN10" => return Ok(Some(JsWord::from_f64(std::f64::consts::LN_10))),
                "LOG2E" => return Ok(Some(JsWord::from_f64(std::f64::consts::LOG2_E))),
                "LOG10E" => return Ok(Some(JsWord::from_f64(std::f64::consts::LOG10_E))),
                "SQRT2" => return Ok(Some(JsWord::from_f64(std::f64::consts::SQRT_2))),
                "SQRT1_2" => return Ok(Some(JsWord::from_f64(std::f64::consts::FRAC_1_SQRT_2))),
                _ => {}
            },
            HostBuiltin::Zero if name == "version" => {
                return Ok(Some(self.alloc_str("zerorun-v2".to_string())));
            }
            HostBuiltin::Window => {
                return Ok(Some(self.get_window_host_prop(obj, sym, name)?));
            }
            HostBuiltin::Location => {
                let v = self.get_location_prop(name);
                if v != JsWord::UNDEFINED {
                    return Ok(Some(v));
                }
            }
            HostBuiltin::Navigator => {
                if let Some(v) = self.get_navigator_prop(name)? {
                    return Ok(Some(v));
                }
            }
            HostBuiltin::Document => {
                if let Some(v) = self.get_document_host_prop(name, doc)? {
                    return Ok(Some(v));
                }
            }
            _ => {}
        }
        Ok(None)
    }

    fn get_window_host_prop(
        &mut self,
        obj: JsWord,
        sym: SymId,
        name: &str,
    ) -> Result<JsWord, JsTrap> {
        if name == "eval" || name == "import" {
            return Err(JsTrap::DynamicCodeForbidden);
        }
        if name.starts_with(SENTINEL_CHAR) {
            return Ok(JsWord::UNDEFINED);
        }
        if let Some(&val) = self.globals.get(&sym) {
            return Ok(val);
        }
        Ok(match name {
            "innerWidth" | "outerWidth" => JsWord::from_int(self.viewport_w as i32),
            "innerHeight" | "outerHeight" => JsWord::from_int(self.viewport_h as i32),
            "devicePixelRatio" => JsWord::from_num(self.host_env.device_pixel_ratio),
            "scrollX" | "pageXOffset" => JsWord::from_num(self.host_env.scroll_x),
            "scrollY" | "pageYOffset" => JsWord::from_num(self.host_env.scroll_y),
            "screenX" | "screenY" | "screenLeft" | "screenTop" | "length" => JsWord::from_int(0),
            "constructor" => {
                return Ok(self
                    .syms
                    .get("Window")
                    .and_then(|s| self.globals.get(&s).copied())
                    .unwrap_or(JsWord::UNDEFINED));
            }
            "closed" => JsWord::FALSE,
            "origin" => self.get_location_prop("origin"),
            "history" => return crate::reg_intrinsics::reg_webapi::make_or_get_history(self),
            "trustedTypes" => {
                return crate::reg_intrinsics::reg_webapi::make_or_get_trusted_types(self);
            }
            "screen" | "visualViewport" => return self.alloc_window_sub_obj(name),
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
                if let Some(m) = Self::static_host_method_name(HostBuiltin::Window, name) {
                    return self.alloc_bound_tearoff(BuiltInProtoKind::Object, m, obj);
                }
                JsWord::UNDEFINED
            }
        })
    }

    fn get_navigator_prop(&mut self, name: &str) -> Result<Option<JsWord>, JsTrap> {
        let out = match name {
            "userAgent" => self.alloc_str(self.host_env.user_agent()),
            "appVersion" => {
                let ua = self.host_env.user_agent();
                let ver = ua.strip_prefix("Mozilla/").unwrap_or(&ua).to_string();
                self.alloc_str(ver)
            }
            "appName" => self.alloc_str("Netscape".to_string()),
            "appCodeName" => self.alloc_str("Mozilla".to_string()),
            "product" => self.alloc_str("Gecko".to_string()),
            "productSub" => self.alloc_str("20030107".to_string()),
            "language" => self.alloc_str(self.host_env.language.clone()),
            "platform" => self.alloc_str(self.host_env.platform()),
            "vendor" => self.alloc_str(String::new()),
            "hardwareConcurrency" => JsWord::from_int(self.host_env.hardware_concurrency as i32),
            "maxTouchPoints" => JsWord::from_int(0),
            "onLine" | "cookieEnabled" => JsWord::TRUE,
            "languages" => {
                let langs: Vec<JsWord> = self
                    .host_env
                    .languages()
                    .into_iter()
                    .map(|l| self.alloc_str(l))
                    .collect();
                return Ok(Some(self.alloc_arr(langs)?));
            }
            _ => return Ok(None),
        };
        Ok(Some(out))
    }

    fn get_document_host_prop(
        &mut self,
        name: &str,
        doc: Option<&Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        match name {
            "cookie" => {
                let c = get_document_cookie_str(self);
                return Ok(Some(self.alloc_str(c)));
            }
            "fonts" => return Ok(Some(make_or_get_font_face_set(self)?)),
            "implementation" => return Ok(Some(make_or_get_dom_implementation(self)?)),
            "defaultView" => return Ok(Some(JsWord::from_host(HostBuiltin::Window))),
            "constructor" => {
                return Ok(self
                    .syms
                    .get("HTMLDocument")
                    .and_then(|s| self.globals.get(&s).copied()));
            }
            "location" => return Ok(Some(JsWord::from_host(HostBuiltin::Location))),
            "readyState" => return Ok(Some(self.alloc_str(self.doc_ready_state.to_string()))),
            "visibilityState" => return Ok(Some(self.alloc_str("visible".to_string()))),
            "hidden" | "prerendering" => return Ok(Some(JsWord::FALSE)),
            "fullscreenElement" | "pointerLockElement" => return Ok(Some(JsWord::NULL)),
            "referrer" => return Ok(Some(self.alloc_str(String::new()))),
            "URL" | "documentURI" | "baseURI" => {
                return Ok(Some(self.alloc_str(self.page_url.clone())));
            }
            "domain" => {
                let (_, host, _, _, _) = parse_location_parts(self.page_url.trim());
                return Ok(Some(self.alloc_str(host)));
            }
            "scripts" => {
                let els = self.with_doc_ref(doc, |_vm, d| {
                    Ok(d.query_selector_all("script")
                        .into_iter()
                        .map(|id| JsWord::from_elem_id(id as u32))
                        .collect())
                })?;
                return Ok(Some(self.alloc_arr(els)?));
            }
            "styleSheets" => {
                let sheets = self.with_doc_ref(doc, |vm, d| {
                    let mut out = Vec::new();
                    for css in &d.styles {
                        if !css.trim().is_empty() {
                            out.push(alloc_css_sheet(vm, JsWord::NULL)?);
                        }
                    }
                    for id in d.query_selector_all("style, link") {
                        let is_sheet = d.element(id).is_some_and(|e| {
                            e.tag == "style"
                                || (e.tag == "link"
                                    && d.get_attr(id, "rel").is_some_and(|r| {
                                        r.split_whitespace()
                                            .any(|w| w.eq_ignore_ascii_case("stylesheet"))
                                    }))
                        });
                        if is_sheet {
                            let owner = JsWord::from_elem_id(id as u32);
                            out.push(alloc_css_sheet(vm, owner)?);
                        }
                    }
                    Ok(out)
                })?;
                return Ok(Some(self.alloc_arr(sheets)?));
            }
            "links" => {
                let els = self.with_doc_ref(doc, |_vm, d| {
                    Ok(d.query_selector_all("a, area")
                        .into_iter()
                        .filter(|&id| d.has_attr(id, "href"))
                        .map(|id| JsWord::from_elem_id(id as u32))
                        .collect())
                })?;
                return Ok(Some(self.alloc_arr(els)?));
            }
            "anchors" => {
                let els = self.with_doc_ref(doc, |_vm, d| {
                    Ok(d.query_selector_all("a")
                        .into_iter()
                        .filter(|&id| d.has_attr(id, "name"))
                        .map(|id| JsWord::from_elem_id(id as u32))
                        .collect())
                })?;
                return Ok(Some(self.alloc_arr(els)?));
            }
            "embeds" | "plugins" => {
                let els = self.with_doc_ref(doc, |_vm, d| {
                    Ok(d.query_selector_all("embed")
                        .into_iter()
                        .map(|id| JsWord::from_elem_id(id as u32))
                        .collect())
                })?;
                return Ok(Some(self.alloc_arr(els)?));
            }
            "adoptedStyleSheets" => {
                if let Some(w) = self
                    .syms
                    .get(crate::reg_intrinsics::reg_webapi::KEY_DOC_ADOPTED_SHEETS)
                    .and_then(|s| self.globals.get(&s))
                    .copied()
                {
                    return Ok(Some(w));
                }
                return Ok(Some(self.alloc_arr(Vec::new())?));
            }
            "doctype" => {
                let has_html = self.with_doc_ref(doc, |_vm, d| {
                    Ok(d.query_selector("html").is_some())
                })?;
                if has_html {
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
                    return Ok(Some(dt));
                }
                return Ok(Some(JsWord::NULL));
            }
            "compatMode" => return Ok(Some(self.alloc_str("CSS1Compat".to_string()))),
            "characterSet" | "charset" | "inputEncoding" => {
                return Ok(Some(self.alloc_str("UTF-8".to_string())));
            }
            "contentType" => return Ok(Some(self.alloc_str("text/html".to_string()))),
            "dir" => return Ok(Some(self.alloc_str(String::new()))),
            "nodeType" => return Ok(Some(JsWord::from_int(9))),
            "nodeName" => return Ok(Some(self.alloc_str("#document".to_string()))),
            "nodeValue" | "textContent" | "ownerDocument" | "parentNode" | "parentElement"
            | "previousSibling" | "nextSibling" => return Ok(Some(JsWord::NULL)),
            "isConnected" => return Ok(Some(JsWord::TRUE)),
            "activeElement" | "scrollingElement" => {
                let w = self.with_doc_ref(doc, |_vm, d| {
                    Ok(d.query_selector("body")
                        .or_else(|| (doc.is_some()).then_some(d.root))
                        .map_or(JsWord::NULL, |x| JsWord::from_elem_id(x as u32)))
                })?;
                return Ok(Some(w));
            }
            "currentScript" => {
                let found = self.with_doc_ref(doc, |_vm, d| {
                    Ok(d.query_selector_all("script")
                        .into_iter()
                        .find(|&id| d.get_attr(id, "src").is_some_and(|s| !s.trim().is_empty()))
                        .or_else(|| d.query_selector("script")))
                })?;
                if let Some(sid) = found {
                    return Ok(Some(JsWord::from_elem_id(sid as u32)));
                }
                return Ok(Some(make_or_get_current_script_stub(self)?));
            }
            "head" => {
                let id = self.with_doc_ref(doc, |_vm, d| {
                    Ok(d.query_selector("head").or_else(|| doc.is_some().then_some(d.root)))
                })?;
                return Ok(id.map(|x| JsWord::from_elem_id(x as u32)));
            }
            "body" => {
                let id = self.with_doc_ref(doc, |_vm, d| {
                    Ok(d.query_selector("body").or_else(|| doc.is_some().then_some(d.root)))
                })?;
                return Ok(id.map(|x| JsWord::from_elem_id(x as u32)));
            }
            "documentElement" => {
                let id = self.with_doc_ref(doc, |_vm, d| {
                    Ok(d.query_selector("html").or_else(|| doc.is_some().then_some(d.root)))
                })?;
                return Ok(id.map(|x| JsWord::from_elem_id(x as u32)));
            }
            "title" => {
                let t = self.with_doc_ref(doc, |_vm, d| {
                    Ok(d.query_selector("title")
                        .map_or_else(String::new, |id| d.text_content(id)))
                })?;
                return Ok(Some(self.alloc_str(t)));
            }
            "images" => {
                let els = self.with_doc_ref(doc, |_vm, d| {
                    Ok(d.query_selector_all("img")
                        .into_iter()
                        .map(|id| JsWord::from_elem_id(id as u32))
                        .collect())
                })?;
                return Ok(Some(self.alloc_arr(els)?));
            }
            "forms" => {
                let els = self.with_doc_ref(doc, |_vm, d| {
                    Ok(d.query_selector_all("form")
                        .into_iter()
                        .map(|id| JsWord::from_elem_id(id as u32))
                        .collect())
                })?;
                return Ok(Some(self.alloc_arr(els)?));
            }
            _ => {}
        }
        Ok(node_type_const(name))
    }

    pub(super) fn get_location_prop(&mut self, name: &str) -> JsWord {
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
                    ("width", 1280),
                    ("height", 720),
                    ("availWidth", 1280),
                    ("availHeight", 720),
                    ("colorDepth", 24),
                    ("pixelDepth", 24),
                ] {
                    self.set_obj_prop_name(obj, k, JsWord::from_int(v))?;
                }
            }
            _ => {
                for (k, v) in [
                    ("width", 1280),
                    ("height", 720),
                    ("scale", 1),
                    ("offsetLeft", 0),
                    ("offsetTop", 0),
                    ("pageLeft", 0),
                    ("pageTop", 0),
                ] {
                    self.set_obj_prop_name(obj, k, JsWord::from_int(v))?;
                }
            }
        }
        self.globals.insert(sym, obj);
        Ok(obj)
    }
}

pub(super) fn parse_location_parts(url: &str) -> (String, String, String, String, String) {
    let Some(pos) = url.find("://") else {
        let proto = url
            .find(':')
            .map_or_else(String::new, |p| url.get(..=p).unwrap_or("").to_string());
        return (
            proto,
            String::new(),
            "null".to_string(),
            url.to_string(),
            String::new(),
        );
    };
    let protocol = format!("{}:", url.get(..pos).unwrap_or(""));
    let rest = url.get(pos.saturating_add(3)..).unwrap_or("");
    let auth_len = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let auth = rest.get(..auth_len).unwrap_or("");
    let origin = url
        .get(..pos.saturating_add(3).saturating_add(auth_len))
        .unwrap_or("")
        .to_string();
    let host_port = auth.split('@').next_back().unwrap_or("");
    let hostname = host_port.split(':').next().unwrap_or("").to_string();
    let tail = rest.get(auth_len..).unwrap_or("");
    let no_hash = tail.split('#').next().unwrap_or("");
    let (pathname, search) = match no_hash.find('?') {
        Some(q) => {
            let p = no_hash.get(..q).unwrap_or("");
            let s = no_hash.get(q..).unwrap_or("");
            (
                if p.is_empty() {
                    "/".to_string()
                } else {
                    p.to_string()
                },
                s.to_string(),
            )
        }
        None => (
            if no_hash.is_empty() {
                "/".to_string()
            } else {
                no_hash.to_string()
            },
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

pub(super) fn extract_location_host_port(trimmed: &str, hostname: &str) -> (String, String) {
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
