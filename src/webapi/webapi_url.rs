//! WHATWG `URL` parser, relative/dot-segment resolver, and `URL.createObjectURL` store.

use crate::constants::codec_util::{decode_percent, encode_percent, split_host_port};
use crate::constants::webapi::{KEY_KIND, KEY_OBJECT_URLS, KEY_OBJECT_URL_SEQ};
use crate::reg_intrinsics_std::{resolve_page_url, url_origin};
use super::webapi_events::{alloc_web_obj, get_obj_str_prop};
use super::webapi_fetch::ensure_global_arr_id;
use super::webapi_headers_usp::init_usp_obj;
use crate::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedUrl {
    pub protocol: String,
    pub username: String,
    pub password: String,
    pub hostname: String,
    pub port: String,
    pub host: String,
    pub origin: String,
    pub pathname: String,
    pub search: String,
    pub hash: String,
    pub href: String,
}

pub fn parse_url_components(raw: &str, base: Option<&str>) -> Result<ParsedUrl, JsTrap> {
    let input = raw.trim();
    let full = if input.contains("://") {
        input.to_string()
    } else if let Some(b) = base {
        let b_trim = b.trim();
        if !b_trim.contains("://") {
            return Err(JsTrap::TypeError(format!("Invalid base URL: {b}")));
        }
        resolve_relative_url(b_trim, input)
    } else {
        return Err(JsTrap::TypeError(format!("Invalid URL: {raw}")));
    };

    let Some(pos) = full.find("://") else {
        return Err(JsTrap::TypeError(format!("Invalid URL: {raw}")));
    };
    let scheme = full.get(..pos).unwrap_or("").to_ascii_lowercase();
    if scheme.is_empty() || !scheme.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')) {
        return Err(JsTrap::TypeError(format!("Invalid URL scheme: {raw}")));
    }
    let protocol = format!("{scheme}:");
    let rest = full.get(pos.saturating_add(3)..).unwrap_or("");
    let auth_len = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let auth = rest.get(..auth_len).unwrap_or("");
    let (userinfo, host_port) = match auth.rfind('@') {
        Some(at) => (auth.get(..at).unwrap_or(""), auth.get(at.saturating_add(1)..).unwrap_or("")),
        None => ("", auth),
    };
    let (username, password) = match userinfo.find(':') {
        Some(c) => (
            userinfo.get(..c).unwrap_or("").to_string(),
            userinfo.get(c.saturating_add(1)..).unwrap_or("").to_string(),
        ),
        None => (userinfo.to_string(), String::new()),
    };
    if host_port.is_empty() {
        return Err(JsTrap::TypeError(format!("Invalid URL host: {raw}")));
    }
    let (hostname, raw_port) = split_host_port(host_port);
    if hostname.is_empty() {
        return Err(JsTrap::TypeError(format!("Invalid URL host: {raw}")));
    }
    let default_port = match scheme.as_str() {
        "http" | "ws" => "80",
        "https" | "wss" => "443",
        _ => "",
    };
    let port = if raw_port == default_port { String::new() } else { raw_port };
    let host = if port.is_empty() {
        hostname.clone()
    } else {
        format!("{hostname}:{port}")
    };
    let origin = if matches!(scheme.as_str(), "http" | "https" | "ws" | "wss") {
        format!("{protocol}//{host}")
    } else {
        "null".to_string()
    };

    let tail = rest.get(auth_len..).unwrap_or("");
    let (before_hash, hash) = match tail.find('#') {
        Some(h) => {
            let frag = tail.get(h..).unwrap_or("");
            (tail.get(..h).unwrap_or(""), if frag == "#" { String::new() } else { frag.to_string() })
        }
        None => (tail, String::new()),
    };
    let (raw_path, search) = match before_hash.find('?') {
        Some(q) => {
            let qs = before_hash.get(q..).unwrap_or("");
            (before_hash.get(..q).unwrap_or(""), if qs == "?" { String::new() } else { qs.to_string() })
        }
        None => (before_hash, String::new()),
    };
    let pathname = normalize_dot_segments(raw_path);
    let href = build_href(&protocol, &username, &password, &host, &pathname, &search, &hash);

    Ok(ParsedUrl {
        protocol,
        username,
        password,
        hostname,
        port,
        host,
        origin,
        pathname,
        search,
        hash,
        href,
    })
}

fn resolve_relative_url(base: &str, rel: &str) -> String {
    if rel.is_empty() {
        return base.to_string();
    }
    if let Some(rest) = rel.strip_prefix("//") {
        let scheme = base.split("://").next().unwrap_or("https");
        return format!("{scheme}://{rest}");
    }
    let base_no_hash = base.split('#').next().unwrap_or(base);
    if rel.starts_with('#') {
        return format!("{base_no_hash}{rel}");
    }
    let base_no_query = base_no_hash.split('?').next().unwrap_or(base_no_hash);
    if rel.starts_with('?') {
        return format!("{base_no_query}{rel}");
    }
    resolve_page_url(base, rel)
}

fn normalize_dot_segments(raw_path: &str) -> String {
    if raw_path.is_empty() {
        return "/".to_string();
    }
    let trailing_slash = raw_path.ends_with('/') || raw_path.ends_with("/.") || raw_path.ends_with("/..");
    let mut segs: Vec<&str> = Vec::new();
    for seg in raw_path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                let _ = segs.pop();
            }
            other => segs.push(other),
        }
    }
    let mut out = String::from("/");
    out.push_str(&segs.join("/"));
    if trailing_slash && out.len() > 1 {
        out.push('/');
    }
    out
}

pub(super) fn build_href(
    protocol: &str,
    username: &str,
    password: &str,
    host: &str,
    pathname: &str,
    search: &str,
    hash: &str,
) -> String {
    let mut out = String::new();
    out.push_str(protocol);
    out.push_str("//");
    if !username.is_empty() || !password.is_empty() {
        out.push_str(username);
        if !password.is_empty() {
            out.push(':');
            out.push_str(password);
        }
        out.push('@');
    }
    out.push_str(host);
    out.push_str(pathname);
    out.push_str(search);
    out.push_str(hash);
    out
}

pub fn decode_form_component(s: &str) -> String {
    decode_percent(s, true)
}

fn is_form_safe(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'*' | b'-' | b'.' | b'_')
}

pub fn encode_form_component(s: &str) -> String {
    encode_percent(s, is_form_safe, true)
}

pub fn parse_search_params(query: &str) -> Vec<(String, String)> {
    let trimmed = query.strip_prefix('?').unwrap_or(query);
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for pair in trimmed.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = match pair.find('=') {
            Some(eq) => (pair.get(..eq).unwrap_or(""), pair.get(eq.saturating_add(1)..).unwrap_or("")),
            None => (pair, ""),
        };
        out.push((decode_form_component(k), decode_form_component(v)));
    }
    out
}

pub fn serialize_search_params(entries: &[(String, String)]) -> String {
    let mut parts = Vec::with_capacity(entries.len());
    for (k, v) in entries {
        parts.push(format!("{}={}", encode_form_component(k), encode_form_component(v)));
    }
    parts.join("&")
}

pub(super) fn init_url_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let raw = match args.first().copied() {
        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
        None => String::new(),
    };
    let base = match args.get(1).copied().filter(|&w| !w.is_nullish()) {
        Some(w) => Some(vm.to_string_word(w, doc)?),
        None => None,
    };
    let parsed = parse_url_components(&raw, base.as_deref())?;

    let kind_w = vm.alloc_str("URL".to_string());
    let href_w = vm.alloc_str(parsed.href);
    let origin_w = vm.alloc_str(parsed.origin);
    let proto_w = vm.alloc_str(parsed.protocol);
    let user_w = vm.alloc_str(parsed.username);
    let pass_w = vm.alloc_str(parsed.password);
    let host_w = vm.alloc_str(parsed.host);
    let hostname_w = vm.alloc_str(parsed.hostname);
    let port_w = vm.alloc_str(parsed.port);
    let path_w = vm.alloc_str(parsed.pathname);
    let search_w = vm.alloc_str(parsed.search.clone());
    let hash_w = vm.alloc_str(parsed.hash);

    vm.set_obj_prop_name(inst, KEY_KIND, kind_w)?;
    vm.set_obj_prop_name(inst, "href", href_w)?;
    vm.set_obj_prop_name(inst, "origin", origin_w)?;
    vm.set_obj_prop_name(inst, "protocol", proto_w)?;
    vm.set_obj_prop_name(inst, "username", user_w)?;
    vm.set_obj_prop_name(inst, "password", pass_w)?;
    vm.set_obj_prop_name(inst, "host", host_w)?;
    vm.set_obj_prop_name(inst, "hostname", hostname_w)?;
    vm.set_obj_prop_name(inst, "port", port_w)?;
    vm.set_obj_prop_name(inst, "pathname", path_w)?;
    vm.set_obj_prop_name(inst, "search", search_w)?;
    vm.set_obj_prop_name(inst, "hash", hash_w)?;

    let usp_obj = alloc_web_obj(vm, "URLSearchParams", "URLSearchParams")?;
    let init_q = vm.alloc_str(parsed.search);
    let _ = init_usp_obj(vm, usp_obj, Some(init_q), Some(inst))?;
    vm.set_obj_prop_name(inst, "searchParams", usp_obj)?;
    Ok(inst)
}

pub(super) fn call_str_prop_method(
    vm: &mut RegVm,
    oid: u32,
    prop: &str,
    name: &str,
    allow_value_of: bool,
    iface: &str,
) -> Result<JsWord, JsTrap> {
    if name == "toString" || name == "toJSON" || (allow_value_of && name == "valueOf") {
        let s = get_obj_str_prop(vm, oid, prop).unwrap_or_default();
        return Ok(vm.alloc_str(s));
    }
    Err(JsTrap::TypeError(format!("unknown {iface}.{name}")))
}

pub(super) fn call_url_method(vm: &mut RegVm, oid: u32, name: &str) -> Result<JsWord, JsTrap> {
    call_str_prop_method(vm, oid, "href", name, false, "URL")
}

pub(super) fn url_create_object_url(vm: &mut RegVm, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    if target.is_nullish() {
        return Err(JsTrap::TypeError("URL.createObjectURL requires an object".to_string()));
    }
    let seq_sym = vm.syms.intern(KEY_OBJECT_URL_SEQ);
    let next_seq = vm
        .globals
        .get(&seq_sym)
        .and_then(|w| w.as_int())
        .unwrap_or(0)
        .saturating_add(1);
    vm.globals.insert(seq_sym, JsWord::from_int(next_seq));
    let origin = url_origin(&vm.page_url).unwrap_or("null");
    let blob_url = format!("blob:{origin}/{next_seq}");
    let aid = ensure_global_arr_id(vm, KEY_OBJECT_URLS)?;
    let uw = vm.alloc_str(blob_url);
    let pair = vm.alloc_arr(vec![uw, target])?;
    if let Some(arr) = vm.arrays.get_mut(aid as usize) {
        arr.push(pair);
    }
    Ok(uw)
}

pub(super) fn url_revoke_object_url(vm: &mut RegVm, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let target_url = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    if let Some(aid) = vm.syms.get(KEY_OBJECT_URLS).and_then(|s| vm.globals.get(&s)).and_then(|w| w.as_arr_id()) {
        let kept: Vec<JsWord> = vm
            .arrays
            .get(aid as usize)
            .map(|entries| {
                entries
                    .iter()
                    .copied()
                    .filter(|&p| {
                        p.as_arr_id()
                            .and_then(|pid| vm.arrays.get(pid as usize))
                            .and_then(|pair| pair.first())
                            .is_none_or(|&k| vm.format_word(k) != target_url)
                    })
                    .collect()
            })
            .unwrap_or_default();
        if let Some(arr) = vm.arrays.get_mut(aid as usize) {
            *arr = kept;
        }
    }
    Ok(JsWord::UNDEFINED)
}

pub(super) fn lookup_object_url_target(vm: &RegVm, url: &str) -> Option<JsWord> {
    let target_url = url.trim();
    if target_url.is_empty() {
        return None;
    }
    let aid = vm
        .syms
        .get(KEY_OBJECT_URLS)
        .and_then(|s| vm.globals.get(&s))
        .and_then(|w| w.as_arr_id())?;
    let entries = vm.arrays.get(aid as usize)?;
    for &p in entries.iter().rev() {
        let Some(pid) = p.as_arr_id() else { continue };
        let Some(pair) = vm.arrays.get(pid as usize) else { continue };
        if pair.first().is_some_and(|&k| vm.format_word(k) == target_url) {
            return pair.get(1).copied();
        }
    }
    None
}

