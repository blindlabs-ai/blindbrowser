//! WHATWG `URL` parser, relative/dot-segment resolver, and `URL.createObjectURL` store.

use crate::constants::codec_util::{decode_percent, encode_percent, split_host_port};
use crate::constants::webapi::{KEY_KIND, KEY_OBJECT_URLS, KEY_OBJECT_URL_SEQ};
use crate::reg_intrinsics_std::url_origin;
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

fn is_valid_scheme(scheme: &str) -> bool {
    let mut bytes = scheme.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && bytes.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
}

fn split_scheme(raw: &str) -> Option<(&str, &str)> {
    let colon = raw.find(':')?;
    let scheme = raw.get(..colon)?;
    if !is_valid_scheme(scheme) {
        return None;
    }
    let after = raw.get(colon.saturating_add(1)..)?;
    Some((scheme, after))
}

fn pop_output_segment(out: &mut String) {
    if let Some(slash) = out.rfind('/') {
        out.truncate(slash);
    } else {
        out.clear();
    }
}

/// Exact RFC 3986 Section 5.2.4 `remove_dot_segments` path normalizer.
pub fn rfc3986_remove_dot_segments(path: &str) -> String {
    let mut input = path.to_string();
    let mut output = String::with_capacity(path.len());
    while !input.is_empty() {
        if let Some(rest) = input.strip_prefix("../") {
            input = rest.to_string();
        } else if let Some(rest) = input.strip_prefix("./") {
            input = rest.to_string();
        } else if let Some(rest) = input.strip_prefix("/./") {
            input = format!("/{rest}");
        } else if input == "/." {
            input = "/".to_string();
        } else if let Some(rest) = input.strip_prefix("/../") {
            input = format!("/{rest}");
            pop_output_segment(&mut output);
        } else if input == "/.." {
            input = "/".to_string();
            pop_output_segment(&mut output);
        } else if input == "." || input == ".." {
            input.clear();
        } else {
            let start = usize::from(input.starts_with('/'));
            let next_slash = input[start..].find('/').map(|idx| start.saturating_add(idx));
            let seg_end = next_slash.unwrap_or(input.len());
            output.push_str(&input[..seg_end]);
            input.drain(..seg_end);
        }
    }
    output
}

fn has_ascii_ctrl(raw: &str) -> bool {
    raw.bytes().any(|b| b < 0x20 || b == 0x7f)
}

/// Canonicalizes an `http://` or `https://` URL via RFC 3986 Sec 5.2.4 path dot-segment
/// removal while preserving query/fragment and rejecting control chars or invalid schemes.
pub fn canonicalize_http_url(raw: &str) -> Option<String> {
    if has_ascii_ctrl(raw) {
        return None;
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (raw_scheme, after_colon) = split_scheme(trimmed)?;
    let scheme = raw_scheme.to_ascii_lowercase();
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let rest = after_colon.strip_prefix("//")?;
    let auth_len = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let auth = rest.get(..auth_len)?;
    if auth.is_empty() || auth.bytes().any(|b| b.is_ascii_whitespace() || b == b'\\') {
        return None;
    }
    let host_port = match auth.rfind('@') {
        Some(at) => auth.get(at.saturating_add(1)..)?,
        None => auth,
    };
    let (hostname, _) = split_host_port(host_port);
    if hostname.is_empty() {
        return None;
    }
    let tail = rest.get(auth_len..).unwrap_or("");
    if tail.bytes().any(|b| b.is_ascii_whitespace()) {
        return None;
    }
    let (before_hash, hash) = match tail.find('#') {
        Some(h) => (tail.get(..h).unwrap_or(""), tail.get(h..).unwrap_or("")),
        None => (tail, ""),
    };
    let (raw_path, search) = match before_hash.find('?') {
        Some(q) => (before_hash.get(..q).unwrap_or(""), before_hash.get(q..).unwrap_or("")),
        None => (before_hash, ""),
    };
    let path = if raw_path.is_empty() {
        "/".to_string()
    } else {
        let mut norm = rfc3986_remove_dot_segments(raw_path);
        if !norm.starts_with('/') {
            norm.insert(0, '/');
        }
        norm
    };
    Some(format!("{scheme}://{auth}{path}{search}{hash}"))
}

fn split_tail_query_hash(tail: &str) -> (&str, String, String) {
    let (before_hash, hash) = match tail.find('#') {
        Some(h) => {
            let frag = tail.get(h..).unwrap_or("");
            let clean = if frag == "#" { String::new() } else { frag.to_string() };
            (tail.get(..h).unwrap_or(""), clean)
        }
        None => (tail, String::new()),
    };
    let (raw_path, search) = match before_hash.find('?') {
        Some(q) => {
            let qs = before_hash.get(q..).unwrap_or("");
            let clean = if qs == "?" { String::new() } else { qs.to_string() };
            (before_hash.get(..q).unwrap_or(""), clean)
        }
        None => (before_hash, String::new()),
    };
    (raw_path, search, hash)
}

fn resolve_relative_url(base: &str, b_scheme: &str, b_after: &str, rel: &str) -> Option<String> {
    let scheme_lc = b_scheme.to_ascii_lowercase();
    if rel.is_empty() {
        return Some(base.to_string());
    }
    let base_no_hash = base.split('#').next().unwrap_or(base);
    if rel.starts_with('#') {
        return Some(format!("{base_no_hash}{rel}"));
    }
    if !b_after.starts_with("//") && !b_after.starts_with('/') {
        return None;
    }
    let base_no_query = base_no_hash.split('?').next().unwrap_or(base_no_hash);
    if rel.starts_with('?') {
        return Some(format!("{base_no_query}{rel}"));
    }
    if let Some(rest) = rel.strip_prefix("//") {
        return Some(format!("{scheme_lc}://{rest}"));
    }
    if let Some(rest) = b_after.strip_prefix("//") {
        let auth_len = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let auth = rest.get(..auth_len).unwrap_or("");
        if rel.starts_with('/') {
            return Some(format!("{scheme_lc}://{auth}{rel}"));
        }
        let b_path_tail = rest.get(auth_len..).unwrap_or("/");
        let b_path = b_path_tail.split(['?', '#']).next().unwrap_or("/");
        let dir = match b_path.rfind('/') {
            Some(pos) => b_path.get(..=pos).unwrap_or("/"),
            None => "/",
        };
        return Some(format!("{scheme_lc}://{auth}{dir}{rel}"));
    }
    if rel.starts_with('/') {
        return Some(format!("{scheme_lc}:{rel}"));
    }
    let b_path = b_after.split(['?', '#']).next().unwrap_or("/");
    let dir = match b_path.rfind('/') {
        Some(pos) => b_path.get(..=pos).unwrap_or("/"),
        None => "/",
    };
    Some(format!("{scheme_lc}:{dir}{rel}"))
}

pub fn parse_url_components(raw: &str, base: Option<&str>) -> Result<ParsedUrl, JsTrap> {
    if has_ascii_ctrl(raw) {
        return Err(JsTrap::TypeError(format!("Invalid URL: {raw}")));
    }
    let input = raw.trim();
    let full = if split_scheme(input).is_some() {
        input.to_string()
    } else if let Some(b) = base {
        let b_trim = b.trim();
        let Some((b_scheme, b_after)) = split_scheme(b_trim) else {
            return Err(JsTrap::TypeError(format!("Invalid base URL: {b}")));
        };
        resolve_relative_url(b_trim, b_scheme, b_after, input)
            .ok_or_else(|| JsTrap::TypeError(format!("Invalid base URL: {b}")))?
    } else {
        return Err(JsTrap::TypeError(format!("Invalid URL: {raw}")));
    };

    let Some((raw_scheme, after_colon)) = split_scheme(&full) else {
        return Err(JsTrap::TypeError(format!("Invalid URL: {raw}")));
    };
    let scheme = raw_scheme.to_ascii_lowercase();
    let protocol = format!("{scheme}:");
    let is_special = matches!(scheme.as_str(), "http" | "https" | "ws" | "wss" | "ftp" | "file");

    let Some(rest) = after_colon.strip_prefix("//") else {
        if is_special && scheme != "file" {
            return Err(JsTrap::TypeError(format!("Invalid URL: {raw}")));
        }
        let (raw_path, search, hash) = split_tail_query_hash(after_colon);
        let pathname = if raw_path.starts_with('/') {
            rfc3986_remove_dot_segments(raw_path)
        } else {
            raw_path.to_string()
        };
        let href = format!("{protocol}{pathname}{search}{hash}");
        return Ok(ParsedUrl {
            protocol,
            username: String::new(),
            password: String::new(),
            hostname: String::new(),
            port: String::new(),
            host: String::new(),
            origin: "null".to_string(),
            pathname,
            search,
            hash,
            href,
        });
    };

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
    let (hostname, raw_port) = if host_port.is_empty() {
        if is_special && scheme != "file" {
            return Err(JsTrap::TypeError(format!("Invalid URL host: {raw}")));
        }
        (String::new(), String::new())
    } else {
        let (hn, rp) = split_host_port(host_port);
        if hn.is_empty() {
            return Err(JsTrap::TypeError(format!("Invalid URL host: {raw}")));
        }
        (hn, rp)
    };
    let default_port = match scheme.as_str() {
        "http" | "ws" => "80",
        "https" | "wss" => "443",
        "ftp" => "21",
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
    let (raw_path, search, hash) = split_tail_query_hash(tail);
    let pathname = if raw_path.is_empty() {
        if is_special || !host.is_empty() {
            "/".to_string()
        } else {
            String::new()
        }
    } else {
        let mut norm = rfc3986_remove_dot_segments(raw_path);
        if !norm.starts_with('/') {
            norm.insert(0, '/');
        }
        norm
    };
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

