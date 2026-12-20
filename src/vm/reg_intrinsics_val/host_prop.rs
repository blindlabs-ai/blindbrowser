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
    pub(crate) const PREFIX_TYPEOF_GLOBAL: &'static str = "\x01typeof_g:";
    pub(crate) const PREFIX_VAR_INIT: &'static str = "\x01var_init:";

    pub(crate) fn load_global_binding(
        &mut self,
        sym: SymId,
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if let Some(&val) = self.globals.get(&sym) {
            return Ok(val);
        }
        let (allow_missing, lookup_sym, name) = if let Some(stripped) =
            self.syms.resolve(sym).strip_prefix(Self::PREFIX_TYPEOF_GLOBAL)
        {
            let name = stripped.to_string();
            let real_sym = self.syms.intern(&name);
            (true, real_sym, name)
        } else {
            (false, sym, self.syms.resolve(sym).to_string())
        };
        let win = JsWord::from_host(HostBuiltin::Window);
        self.check_prop_read_guard(win, &name)?;
        if let Some(val) = self.lookup_window_host_prop(win, lookup_sym, &name, doc)? {
            return Ok(val);
        }
        if allow_missing {
            return Ok(JsWord::UNDEFINED);
        }
        self.throw_error_kind("ReferenceError", &format!("{name} is not defined"))
    }

    pub(crate) fn store_global_binding(&mut self, sym: SymId, val: JsWord) -> Result<(), JsTrap> {
        if let Some(stripped) = self.syms.resolve(sym).strip_prefix(Self::PREFIX_VAR_INIT) {
            let name = stripped.to_string();
            let real_sym = self.syms.intern(&name);
            if !self.globals.contains_key(&real_sym)
                && !super::mop_webidl::is_window_own_host_prop(&name)
            {
                self.set_window_prop(real_sym, JsWord::UNDEFINED)?;
            }
            return Ok(());
        }
        self.set_window_prop(sym, val)
    }

    pub(crate) fn get_host_builtin_prop(
        &mut self,
        host: HostBuiltin,
        obj: JsWord,
        sym: SymId,
        name: &str,
        doc: Option<&Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        match host {
            HostBuiltin::Math => {
                if crate::reg_intrinsics::normalize_builtin_method_name(name)
                    == "Symbol(Symbol.toStringTag)"
                {
                    return Ok(Some(self.alloc_str("Math".to_string())));
                }
                match name {
                    "PI" => return Ok(Some(JsWord::from_f64(std::f64::consts::PI))),
                    "E" => return Ok(Some(JsWord::from_f64(std::f64::consts::E))),
                    "LN2" => return Ok(Some(JsWord::from_f64(std::f64::consts::LN_2))),
                    "LN10" => return Ok(Some(JsWord::from_f64(std::f64::consts::LN_10))),
                    "LOG2E" => return Ok(Some(JsWord::from_f64(std::f64::consts::LOG2_E))),
                    "LOG10E" => return Ok(Some(JsWord::from_f64(std::f64::consts::LOG10_E))),
                    "SQRT2" => return Ok(Some(JsWord::from_f64(std::f64::consts::SQRT_2))),
                    "SQRT1_2" => return Ok(Some(JsWord::from_f64(std::f64::consts::FRAC_1_SQRT_2))),
                    _ => {}
                }
            }
            HostBuiltin::Json
                if crate::reg_intrinsics::normalize_builtin_method_name(name)
                    == "Symbol(Symbol.toStringTag)" =>
            {
                return Ok(Some(self.alloc_str("JSON".to_string())));
            }
            HostBuiltin::Promise
            | HostBuiltin::Array
            | HostBuiltin::MapCtor
            | HostBuiltin::SetCtor
            | HostBuiltin::Uint8ArrayCtor
                if crate::reg_intrinsics::normalize_builtin_method_name(name)
                    == "Symbol(Symbol.species)" =>
            {
                return Ok(Some(obj));
            }
            HostBuiltin::Zero if name == "version" => {
                return Ok(Some(self.alloc_str("zerorun-v2".to_string())));
            }
            HostBuiltin::Window => {
                if crate::reg_intrinsics::normalize_builtin_method_name(name)
                    == "Symbol(Symbol.toStringTag)"
                {
                    if let Some(pw) = self.lookup_window_proto_prop(sym, None)? {
                        return Ok(Some(pw));
                    }
                    return Ok(Some(self.alloc_str("Window".to_string())));
                }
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
        Ok(self
            .lookup_window_host_prop(obj, sym, name, None)?
            .unwrap_or(JsWord::UNDEFINED))
    }

    fn lookup_window_host_prop(
        &mut self,
        obj: JsWord,
        sym: SymId,
        name: &str,
        doc: Option<&mut Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        if name == "import" {
            return Err(JsTrap::DynamicCodeForbidden);
        }
        if name.starts_with(SENTINEL_CHAR) {
            return Ok(None);
        }
        if let Some(&val) = self.globals.get(&sym) {
            return Ok(Some(val));
        }
        if name == "eval" {
            let eval_fn = self.alloc_native(crate::reg_vm::NativeFn::ProtoTearOff {
                kind: BuiltInProtoKind::Function,
                method: "eval",
            })?;
            self.globals.insert(sym, eval_fn);
            return Ok(Some(eval_fn));
        }
        Ok(Some(match name {
            "innerWidth" | "outerWidth" => JsWord::from_int(self.viewport_w as i32),
            "innerHeight" | "outerHeight" => JsWord::from_int(self.viewport_h as i32),
            "devicePixelRatio" => JsWord::from_num(self.host_env.device_pixel_ratio),
            "scrollX" | "pageXOffset" => JsWord::from_num(self.host_env.scroll_x),
            "scrollY" | "pageYOffset" => JsWord::from_num(self.host_env.scroll_y),
            "screenX" | "screenY" | "screenLeft" | "screenTop" | "length" => JsWord::from_int(0),
            "constructor" => {
                return Ok(Some(
                    self.syms
                        .get("Window")
                        .and_then(|s| self.globals.get(&s).copied())
                        .unwrap_or(JsWord::UNDEFINED),
                ));
            }
            "closed" => JsWord::FALSE,
            "name" => return Ok(Some(self.alloc_str(String::new()))),
            "origin" => self.get_location_prop("origin"),
            "history" => {
                return Ok(Some(crate::reg_intrinsics::reg_webapi::make_or_get_history(
                    self,
                )?));
            }
            "trustedTypes" => {
                return Ok(Some(
                    crate::reg_intrinsics::reg_webapi::make_or_get_trusted_types(self)?,
                ));
            }
            "screen" | "visualViewport" => return Ok(Some(self.alloc_window_sub_obj(name)?)),
            "self" | "window" | "top" | "parent" | "frames" => {
                JsWord::from_host(HostBuiltin::Window)
            }
            "document" => JsWord::from_host(HostBuiltin::Document),
            "navigator" => JsWord::from_host(HostBuiltin::Navigator),
            "location" => JsWord::from_host(HostBuiltin::Location),
            "crypto" => JsWord::from_host(HostBuiltin::Crypto),
            _ => {
                if let Some(pw) = self.lookup_window_proto_prop(sym, doc)? {
                    return Ok(Some(pw));
                }
                if let Some(m) = Self::static_host_method_name(HostBuiltin::Window, name) {
                    return Ok(Some(self.alloc_bound_tearoff(
                        BuiltInProtoKind::Object,
                        m,
                        obj,
                    )?));
                }
                if let Some(m) = Self::find_object_proto_method(name) {
                    return Ok(Some(self.resolve_object_proto_tearoff(m)?));
                }
                return Ok(None);
            }
        }))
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

    fn doc_html_collection<F>(
        &mut self,
        doc: Option<&Document>,
        pick: F,
    ) -> Result<Option<JsWord>, JsTrap>
    where
        F: FnOnce(&Document) -> Vec<usize>,
    {
        let ids = self.with_doc_ref(doc, |_vm, d| Ok(pick(d)))?;
        Ok(Some(crate::webapi::webapi_dom_idl_ext::elems_to_collection(
            self, true, ids,
        )?))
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
            "scripts" => return self.doc_html_collection(doc, |d| d.query_selector_all("script")),
            "styleSheets" => {
                let sheets = self.with_doc_ref(doc, |vm, d| {
                    let mut out = Vec::new();
                    if !d.styles_in_dom {
                        for css in &d.styles {
                            if !css.trim().is_empty() {
                                out.push(alloc_css_sheet(vm, JsWord::NULL)?);
                            }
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
                return self.doc_html_collection(doc, |d| {
                    d.query_selector_all("a, area")
                        .into_iter()
                        .filter(|&id| d.has_attr(id, "href"))
                        .collect()
                });
            }
            "anchors" => {
                return self.doc_html_collection(doc, |d| {
                    d.query_selector_all("a")
                        .into_iter()
                        .filter(|&id| d.has_attr(id, "name"))
                        .collect()
                });
            }
            "embeds" | "plugins" => {
                return self.doc_html_collection(doc, |d| d.query_selector_all("embed"));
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
            "doctype" | "documentElement" | "customElementRegistry" => {
                return Ok(Some(crate::webapi::dom_idl_proj::proj_host_doc_prop(
                    self,
                    JsWord::from_host(HostBuiltin::Document),
                    name,
                    doc,
                )?));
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
                if self.current_module_ns.is_some() {
                    return Ok(Some(JsWord::NULL));
                }
                if let Some(sid) = self.current_script_node {
                    if doc.as_deref().is_none_or(|d| sid < d.nodes.len()) {
                        return Ok(Some(JsWord::from_elem_id(sid as u32)));
                    }
                }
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
            "title" => {
                let t = self.with_doc_ref(doc, |_vm, d| {
                    Ok(d.query_selector("title")
                        .map_or_else(String::new, |id| d.text_content(id)))
                })?;
                return Ok(Some(self.alloc_str(t)));
            }
            "images" => return self.doc_html_collection(doc, |d| d.query_selector_all("img")),
            "forms" => return self.doc_html_collection(doc, |d| d.query_selector_all("form")),
            "firstChild"
            | "lastChild"
            | "childNodes"
            | "children"
            | "firstElementChild"
            | "lastElementChild"
            | "childElementCount" => {
                return Ok(Some(crate::webapi::dom_idl_proj::proj_host_doc_prop(
                    self,
                    JsWord::from_host(HostBuiltin::Document),
                    name,
                    doc,
                )?));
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

    fn alloc_event_target_sub_obj(&mut self) -> Result<JsWord, JsTrap> {
        let cid = self
            .syms
            .get("EventTarget")
            .and_then(|s| self.globals.get(&s))
            .and_then(|w| w.as_class_id());
        let Some(c) = cid else {
            return self.alloc_obj(None);
        };
        let proto_oid = self
            .resolve_proto_prop_mut(JsWord::from_class_id(c))?
            .and_then(|w| w.as_obj_id());
        if let Some(poid) = proto_oid {
            crate::webapi::webidl_nonnode_proto::ensure_webidl_iface_proto(self, c, poid)?;
        }
        let obj = self.alloc_obj_with_proto(Some(c), proto_oid, false, false)?;
        let kind_w = self.alloc_str("EventTarget".to_string());
        self.set_own_slot_name(obj, crate::constants::vm_sentinels::KEY_KIND, kind_w)?;
        Ok(obj)
    }

    fn alloc_window_sub_obj(&mut self, name: &str) -> Result<JsWord, JsTrap> {
        let key = format!("{PREFIX_WIN}{name}");
        let sym = self.syms.intern(&key);
        if let Some(&cached) = self.globals.get(&sym) {
            if name == "visualViewport" {
                self.set_own_slot_name(cached, "width", JsWord::from_int(self.viewport_w as i32))?;
                self.set_own_slot_name(
                    cached,
                    "height",
                    JsWord::from_int(self.viewport_h as i32),
                )?;
            }
            return Ok(cached);
        }
        let (obj, props): (JsWord, &[(&str, i32)]) = if name == "screen" {
            (
                self.alloc_obj(None)?,
                &[
                    ("width", 1280),
                    ("height", 720),
                    ("availWidth", 1280),
                    ("availHeight", 720),
                    ("colorDepth", 24),
                    ("pixelDepth", 24),
                ],
            )
        } else {
            (
                self.alloc_event_target_sub_obj()?,
                &[
                    ("width", self.viewport_w as i32),
                    ("height", self.viewport_h as i32),
                    ("scale", 1),
                    ("offsetLeft", 0),
                    ("offsetTop", 0),
                    ("pageLeft", 0),
                    ("pageTop", 0),
                ],
            )
        };
        for &(k, v) in props {
            self.set_obj_prop_name(obj, k, JsWord::from_int(v))?;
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

#[cfg(test)]
mod eval_wx_tests {
    use super::*;
    use crate::JsPolicy;

    #[test]
    fn eval_read_reference_matches_intrinsic_and_all_invocations_trap_wx() {
        let mut vm = RegVm::new(JsPolicy::browser_default());
        assert_eq!(vm.heap_len(), 0);
        let read_res = vm
            .eval_ts(
                r#"
                var o = { "%eval%": eval };
                [
                    typeof o["%eval%"],
                    typeof eval,
                    typeof globalThis.eval,
                    typeof window.eval,
                    o["%eval%"] === eval,
                    eval === globalThis.eval,
                    eval === window.eval,
                    eval.name,
                    eval instanceof Function,
                    Object.prototype.toString.call(eval),
                ].join("|")
                "#,
            )
            .expect("eval read reference must succeed");
        assert_eq!(
            vm.format_word(read_res),
            "function|function|function|function|true|true|true|eval|true|[object Function]"
        );

        for wx_vec in [
            "eval('1');",
            "(0, eval)('1');",
            "window.eval('1');",
            "globalThis.eval('1');",
            "const e = window.eval; e('1');",
            "eval.call(null, '1');",
            "eval.apply(null, ['1']);",
            "eval.bind(null)('1');",
            "eval.bind(null, '1')();",
            "Reflect.apply(eval, null, ['1']);",
            "Function.prototype.call.call(eval, null, '1');",
            "eval = 1;",
            "window.eval = 1;",
            "Object.defineProperty(window, 'eval', { value: 1 });",
            "delete window.eval;",
            "window.import('/evil.js');",
        ] {
            let trap = vm.eval_ts(wx_vec);
            assert!(
                matches!(trap, Err(JsTrap::DynamicCodeForbidden)),
                "expected DynamicCodeForbidden for `{wx_vec}`, got {trap:?}"
            );
        }
        assert!(matches!(
            vm.eval_ts("new eval('1');"),
            Err(JsTrap::TypeError(_))
        ));
    }
}
