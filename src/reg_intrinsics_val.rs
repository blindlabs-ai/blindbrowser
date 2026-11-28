//! Value conversion, equality, indexing, non-object property lookup, and string formatting.

use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_intrinsics::reg_storage::get_document_cookie_str;
use crate::reg_intrinsics::reg_webapi::{
    format_webapi_obj, get_class_singleton_prop, is_singleton_class,
};
use crate::reg_intrinsics::set_non_obj_prop;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::{is_forbidden_global, is_forbidden_prop, JsTrap};

impl RegVm {
    pub(crate) fn get_prop_non_obj(
        &mut self,
        obj: JsWord,
        sym: SymId,
        doc: Option<&Document>,
    ) -> Result<JsWord, JsTrap> {
        let name = self.syms.resolve(sym).to_string();
        if is_forbidden_prop(&name) {
            return Err(JsTrap::PrototypePollutionBlocked);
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
                return Ok(JsWord::from_int(self.maps.get(mid as usize).map_or(0, Vec::len) as i32));
            }
            if let Some(sid) = obj.as_set_id() {
                return Ok(JsWord::from_int(self.sets.get(sid as usize).map_or(0, Vec::len) as i32));
            }
        }
        if let Some(host) = obj.as_host() {
            match host {
                HostBuiltin::Math => {
                    return match name.as_str() {
                        "PI" => Ok(JsWord::from_f64(std::f64::consts::PI)),
                        "E" => Ok(JsWord::from_f64(std::f64::consts::E)),
                        _ => Ok(JsWord::UNDEFINED),
                    };
                }
                HostBuiltin::Zero if name == "version" => {
                    return Ok(self.alloc_str("zerorun-v2".to_string()));
                }
                HostBuiltin::Window => {
                    if is_forbidden_global(&name) {
                        return Err(JsTrap::DynamicCodeForbidden);
                    }
                    if name.starts_with('\x01') {
                        return Ok(JsWord::UNDEFINED);
                    }
                    return Ok(self.globals.get(&sym).copied().unwrap_or(JsWord::UNDEFINED));
                }
                HostBuiltin::Location => {
                    return Ok(self.get_location_prop(&name));
                }
                HostBuiltin::Navigator => {
                    return match name.as_str() {
                        "userAgent" => Ok(self.alloc_str("BlindBrowser/2.0 (BlindOS)".to_string())),
                        "language" => Ok(self.alloc_str("en-US".to_string())),
                        _ => Ok(JsWord::UNDEFINED),
                    };
                }
                HostBuiltin::Document => {
                    if name == "cookie" {
                        let c = get_document_cookie_str(self);
                        return Ok(self.alloc_str(c));
                    }
                    if let Some(d) = doc {
                        if name == "body" {
                            let id = d.query_selector("body").unwrap_or(d.root);
                            return Ok(JsWord::from_elem_id(id as u32));
                        }
                        if name == "documentElement" {
                            let id = d.query_selector("html").unwrap_or(d.root);
                            return Ok(JsWord::from_elem_id(id as u32));
                        }
                    }
                    return Ok(JsWord::UNDEFINED);
                }
                _ => {}
            }
        }
        if let Some(cid) = obj.as_class_id() {
            if let Some(val) = get_class_singleton_prop(self, cid, &name) {
                return Ok(val);
            }
        }
        if let Some(eid) = obj.as_elem_id() {
            if let Some(d) = doc {
                let id = eid as usize;
                return match name.as_str() {
                    "textContent" | "innerText" => Ok(self.alloc_str(d.text_content(id))),
                    "value" => Ok(self.alloc_str(d.get_value(id).unwrap_or("").to_string())),
                    "id" => Ok(self.alloc_str(d.element(id).map_or_else(String::new, |e| e.id.clone()))),
                    "className" => Ok(self.alloc_str(d.element(id).map_or_else(String::new, |e| e.classes.join(" ")))),
                    "src" => Ok(self.alloc_str(d.get_attr(id, "src").unwrap_or("").to_string())),
                    "tagName" => Ok(self.alloc_str(d.element(id).map_or_else(String::new, |e| e.tag.to_ascii_uppercase()))),
                    _ => Ok(JsWord::UNDEFINED),
                };
            }
        }
        Ok(JsWord::UNDEFINED)
    }

    fn get_location_prop(&mut self, name: &str) -> JsWord {
        let url = self.page_url.clone();
        let trimmed = url.trim();
        let (protocol, hostname, origin, pathname, search) = parse_location_parts(trimmed);
        let hash = trimmed
            .find('#')
            .map_or_else(String::new, |h| trimmed.get(h..).unwrap_or("").to_string());
        match name {
            "href" => self.alloc_str(url),
            "protocol" => self.alloc_str(protocol),
            "hostname" => self.alloc_str(hostname),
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
        doc: Option<&Document>,
    ) -> Result<JsWord, JsTrap> {
        if opt && obj.is_nullish() {
            return Ok(JsWord::UNDEFINED);
        }
        if let Some(aid) = obj.as_arr_id() {
            let i = self.to_num(idx) as usize;
            return Ok(self.arrays.get(aid as usize).and_then(|a| a.get(i)).copied().unwrap_or(JsWord::UNDEFINED));
        }
        if let Some(uid) = obj.as_u8a_id() {
            let i = self.to_num(idx) as usize;
            return Ok(self
                .u8arrays
                .get(uid as usize)
                .and_then(|u| u.get(i))
                .map_or(JsWord::UNDEFINED, |&b| JsWord::from_int(i32::from(b))));
        }
        if let Some(sid) = obj.as_str_id() {
            let i = self.to_num(idx) as usize;
            let ch = self.strings.get(sid as usize).and_then(|s| s.chars().nth(i));
            return Ok(ch.map_or(JsWord::UNDEFINED, |c| self.alloc_str(c.to_string())));
        }
        let key = self.format_word(idx);
        if is_forbidden_prop(&key) {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        if key.starts_with('\x01') {
            return Ok(JsWord::UNDEFINED);
        }
        let sym = self.syms.intern(&key);
        if let Some(oid) = obj.as_obj_id() {
            if let Some(o) = self.objects.get(oid as usize) {
                if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                    return Ok(o.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED));
                }
            }
            return Ok(JsWord::UNDEFINED);
        }
        self.get_prop_non_obj(obj, sym, doc)
    }

    pub(crate) fn set_index_word(
        &mut self,
        obj: JsWord,
        idx: JsWord,
        val: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        if let Some(aid) = obj.as_arr_id() {
            let i = self.to_num(idx) as usize;
            if let Some(arr) = self.arrays.get_mut(aid as usize) {
                if i < arr.len() {
                    if let Some(s) = arr.get_mut(i) {
                        *s = val;
                    }
                } else if i == arr.len() {
                    arr.push(val);
                }
            }
            return Ok(());
        }
        if let Some(uid) = obj.as_u8a_id() {
            let i = self.to_num(idx) as usize;
            let b = (self.to_num(val) as i32 & 0xFF) as u8;
            if let Some(slot) = self.u8arrays.get_mut(uid as usize).and_then(|u| u.get_mut(i)) {
                *slot = b;
            }
            return Ok(());
        }
        let key = self.format_word(idx);
        if key.starts_with('\x01') {
            return Ok(());
        }
        if let Some(eid) = obj.as_elem_id() {
            return self.set_elem_prop(eid as usize, &key, val, doc);
        }
        if obj.as_obj_id().is_none() {
            let sym = self.syms.intern(&key);
            if set_non_obj_prop(self, obj, sym, val)? {
                return Ok(());
            }
        }
        self.set_obj_prop_name(obj, &key, val)
    }

    pub fn format_word(&self, w: JsWord) -> String {
        if w == JsWord::UNDEFINED { return "undefined".to_string(); }
        if w == JsWord::NULL { return "null".to_string(); }
        if w == JsWord::TRUE { return "true".to_string(); }
        if w == JsWord::FALSE { return "false".to_string(); }
        if let Some(i) = w.as_int() { return format!("{i}"); }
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
        w.is_truthy_non_str()
    }

    pub(crate) fn strict_eq(&self, a: JsWord, b: JsWord) -> bool {
        if a == b {
            return !a.as_f64().is_some_and(f64::is_nan);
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
        if (a.is_number() && b.as_str_id().is_some()) || (a.as_str_id().is_some() && b.is_number()) {
            return self.to_num(a) == self.to_num(b);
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
