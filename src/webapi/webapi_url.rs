//! WHATWG `URL` parser, relative/dot-segment resolver, and `URL.createObjectURL` store.

use crate::constants::codec_util::{decode_percent, encode_percent, split_host_port};
use crate::constants::webapi::{KEY_KIND, KEY_OBJECT_URLS, KEY_OBJECT_URL_SEQ, KEY_WEB_ATTRS};
use crate::reg_intrinsics_std::url_origin;
use super::webapi_events::{alloc_web_obj, get_obj_str_prop};
use super::webapi_fetch::ensure_global_arr_id;
use super::webapi_headers_usp::{
    init_usp_obj, read_kv_entries, sync_usp_entries_only, write_kv_entries,
};
use super::webapi_platform::set_own_prop_slot;
use crate::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

pub(super) const KEY_URL_HREF: &str = "\x01url_href";
const KEY_URL_ORIGIN: &str = "\x01url_origin";
const KEY_URL_PROTOCOL: &str = "\x01url_protocol";
const KEY_URL_USERNAME: &str = "\x01url_username";
const KEY_URL_PASSWORD: &str = "\x01url_password";
const KEY_URL_HOST: &str = "\x01url_host";
const KEY_URL_HOSTNAME: &str = "\x01url_hostname";
const KEY_URL_PORT: &str = "\x01url_port";
const KEY_URL_PATHNAME: &str = "\x01url_pathname";
const KEY_URL_SEARCH: &str = "\x01url_search";
const KEY_URL_HASH: &str = "\x01url_hash";
const KEY_URL_PARAMS: &str = "\x01url_search_params";
const KEY_URL_OPAQUE: &str = "\x01url_opaque";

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

fn default_port_for_scheme(scheme: &str) -> &'static str {
    match scheme {
        "http" | "ws" => "80",
        "https" | "wss" => "443",
        "ftp" => "21",
        _ => "",
    }
}

fn compute_origin(protocol: &str, host: &str) -> String {
    let scheme = protocol.strip_suffix(':').unwrap_or(protocol);
    if matches!(scheme, "http" | "https" | "ws" | "wss") && !host.is_empty() {
        format!("{protocol}//{host}")
    } else {
        "null".to_string()
    }
}

fn recompute_url_href(u: &ParsedUrl, opaque: bool) -> String {
    if opaque {
        format!("{}{}{}{}", u.protocol, u.pathname, u.search, u.hash)
    } else {
        build_href(
            &u.protocol,
            &u.username,
            &u.password,
            &u.host,
            &u.pathname,
            &u.search,
            &u.hash,
        )
    }
}

fn store_url_slots(
    vm: &mut RegVm,
    inst: JsWord,
    u: &ParsedUrl,
    opaque: bool,
) -> Result<(), JsTrap> {
    for (k, v) in [
        (KEY_URL_HREF, u.href.as_str()),
        (KEY_URL_ORIGIN, u.origin.as_str()),
        (KEY_URL_PROTOCOL, u.protocol.as_str()),
        (KEY_URL_USERNAME, u.username.as_str()),
        (KEY_URL_PASSWORD, u.password.as_str()),
        (KEY_URL_HOST, u.host.as_str()),
        (KEY_URL_HOSTNAME, u.hostname.as_str()),
        (KEY_URL_PORT, u.port.as_str()),
        (KEY_URL_PATHNAME, u.pathname.as_str()),
        (KEY_URL_SEARCH, u.search.as_str()),
        (KEY_URL_HASH, u.hash.as_str()),
    ] {
        let w = vm.alloc_str(v.to_string());
        set_own_prop_slot(vm, inst, k, w)?;
    }
    set_own_prop_slot(vm, inst, KEY_URL_OPAQUE, JsWord::from_bool(opaque))?;
    Ok(())
}

fn load_url_slots(vm: &RegVm, oid: u32) -> (ParsedUrl, bool) {
    let g = |k: &str| get_obj_str_prop(vm, oid, k).unwrap_or_default();
    let opaque = vm
        .get_obj_prop_by_name(oid, KEY_URL_OPAQUE)
        .is_some_and(|w| vm.is_truthy(w));
    let u = ParsedUrl {
        protocol: g(KEY_URL_PROTOCOL),
        username: g(KEY_URL_USERNAME),
        password: g(KEY_URL_PASSWORD),
        hostname: g(KEY_URL_HOSTNAME),
        port: g(KEY_URL_PORT),
        host: g(KEY_URL_HOST),
        origin: g(KEY_URL_ORIGIN),
        pathname: g(KEY_URL_PATHNAME),
        search: g(KEY_URL_SEARCH),
        hash: g(KEY_URL_HASH),
        href: g(KEY_URL_HREF),
    };
    (u, opaque)
}

fn apply_url_component(
    cur: &ParsedUrl,
    opaque: bool,
    prop: &str,
    raw_val: &str,
    base: Option<&str>,
) -> Result<Option<(ParsedUrl, bool)>, JsTrap> {
    if prop == "href" {
        let p = parse_url_components(raw_val, base)?;
        let is_op = p.host.is_empty() && !p.href.contains("://");
        return Ok(Some((p, is_op)));
    }
    let mut next = cur.clone();
    match prop {
        "protocol" => {
            let trimmed = raw_val.trim();
            let cand = trimmed.split(':').next().unwrap_or("");
            if !is_valid_scheme(cand) {
                return Ok(None);
            }
            next.protocol = format!("{}:", cand.to_ascii_lowercase());
            next.origin = compute_origin(&next.protocol, &next.host);
        }
        "username" if !opaque => next.username = raw_val.to_string(),
        "password" if !opaque => next.password = raw_val.to_string(),
        "host" if !opaque => {
            let trimmed = raw_val.trim();
            if trimmed.is_empty()
                || trimmed.bytes().any(|b| b.is_ascii_whitespace() || b == b'\\')
            {
                return Ok(None);
            }
            let (hn, rp) = split_host_port(trimmed);
            if hn.is_empty() {
                return Ok(None);
            }
            let scheme = next.protocol.strip_suffix(':').unwrap_or("");
            let port = if rp == default_port_for_scheme(scheme) { String::new() } else { rp };
            next.hostname = hn;
            next.port = port;
            next.host = if next.port.is_empty() {
                next.hostname.clone()
            } else {
                format!("{}:{}", next.hostname, next.port)
            };
            next.origin = compute_origin(&next.protocol, &next.host);
        }
        "hostname" if !opaque => {
            let trimmed = raw_val.trim();
            if trimmed.is_empty()
                || trimmed.contains(':')
                || trimmed.bytes().any(|b| b.is_ascii_whitespace())
            {
                return Ok(None);
            }
            next.hostname = trimmed.to_string();
            next.host = if next.port.is_empty() {
                next.hostname.clone()
            } else {
                format!("{}:{}", next.hostname, next.port)
            };
            next.origin = compute_origin(&next.protocol, &next.host);
        }
        "port" if !opaque => {
            let trimmed = raw_val.trim();
            let port = if trimmed.is_empty() {
                String::new()
            } else if trimmed.bytes().all(|b| b.is_ascii_digit())
                && trimmed.parse::<u16>().is_ok()
            {
                let scheme = next.protocol.strip_suffix(':').unwrap_or("");
                if trimmed == default_port_for_scheme(scheme) {
                    String::new()
                } else {
                    trimmed.to_string()
                }
            } else {
                return Ok(None);
            };
            next.port = port;
            next.host = if next.port.is_empty() {
                next.hostname.clone()
            } else {
                format!("{}:{}", next.hostname, next.port)
            };
            next.origin = compute_origin(&next.protocol, &next.host);
        }
        "pathname" => {
            let trimmed = raw_val.trim();
            if opaque {
                next.pathname = trimmed.to_string();
            } else {
                let mut norm = rfc3986_remove_dot_segments(trimmed);
                if !norm.starts_with('/') {
                    norm.insert(0, '/');
                }
                next.pathname = norm;
            }
        }
        "search" => {
            let trimmed = raw_val.trim();
            next.search = if trimmed.is_empty() || trimmed == "?" {
                String::new()
            } else if trimmed.starts_with('?') {
                trimmed.to_string()
            } else {
                format!("?{trimmed}")
            };
        }
        "hash" => {
            let trimmed = raw_val.trim();
            next.hash = if trimmed.is_empty() || trimmed == "#" {
                String::new()
            } else if trimmed.starts_with('#') {
                trimmed.to_string()
            } else {
                format!("#{trimmed}")
            };
        }
        _ => return Ok(None),
    }
    next.href = recompute_url_href(&next, opaque);
    Ok(Some((next, opaque)))
}

pub(super) fn init_url_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    super::webapi_dom_proto::ensure_dom_proto_accessors(vm)?;
    let raw = match args.first().copied() {
        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
        None => String::new(),
    };
    let base = match args.get(1).copied().filter(|&w| !w.is_nullish()) {
        Some(w) => Some(vm.to_string_word(w, doc)?),
        None => None,
    };
    let parsed = parse_url_components(&raw, base.as_deref())?;
    let opaque = parsed.host.is_empty() && !parsed.href.contains("://");
    let kind_w = vm.alloc_str("URL".to_string());
    set_own_prop_slot(vm, inst, KEY_KIND, kind_w)?;
    store_url_slots(vm, inst, &parsed, opaque)?;
    let usp_obj = alloc_web_obj(vm, "URLSearchParams", "URLSearchParams")?;
    let init_q = vm.alloc_str(parsed.search);
    let _ = init_usp_obj(vm, usp_obj, Some(init_q), Some(inst))?;
    set_own_prop_slot(vm, inst, KEY_URL_PARAMS, usp_obj)?;
    Ok(inst)
}

pub(super) fn get_url_prop(vm: &RegVm, oid: u32, prop: &str) -> Result<JsWord, JsTrap> {
    let key = match prop {
        "href" => KEY_URL_HREF,
        "origin" => KEY_URL_ORIGIN,
        "protocol" => KEY_URL_PROTOCOL,
        "username" => KEY_URL_USERNAME,
        "password" => KEY_URL_PASSWORD,
        "host" => KEY_URL_HOST,
        "hostname" => KEY_URL_HOSTNAME,
        "port" => KEY_URL_PORT,
        "pathname" => KEY_URL_PATHNAME,
        "search" => KEY_URL_SEARCH,
        "hash" => KEY_URL_HASH,
        "searchParams" => KEY_URL_PARAMS,
        _ => return Ok(JsWord::UNDEFINED),
    };
    Ok(vm.get_obj_prop_by_name(oid, key).unwrap_or(JsWord::UNDEFINED))
}

pub(super) fn set_url_prop(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    prop: &str,
    val: JsWord,
    doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    if matches!(prop, "origin" | "searchParams") {
        return Ok(());
    }
    let raw = vm.to_string_word(val, doc)?;
    let (cur, opaque) = load_url_slots(vm, oid);
    let Some((next, next_opaque)) = apply_url_component(&cur, opaque, prop, &raw, None)? else {
        return Ok(());
    };
    store_url_slots(vm, recv, &next, next_opaque)?;
    if matches!(prop, "href" | "search") {
        if let Some(usp_oid) = vm
            .get_obj_prop_by_name(oid, KEY_URL_PARAMS)
            .and_then(|w| w.as_obj_id())
        {
            let entries = parse_search_params(&next.search);
            sync_usp_entries_only(vm, usp_oid, &entries)?;
        }
    }
    Ok(())
}

pub(super) fn sync_url_search_from_usp(
    vm: &mut RegVm,
    owner: JsWord,
    owner_oid: u32,
    search_str: &str,
) -> Result<(), JsTrap> {
    let (mut cur, opaque) = load_url_slots(vm, owner_oid);
    cur.search = search_str.to_string();
    cur.href = recompute_url_href(&cur, opaque);
    let sw = vm.alloc_str(cur.search);
    let hw = vm.alloc_str(cur.href);
    set_own_prop_slot(vm, owner, KEY_URL_SEARCH, sw)?;
    set_own_prop_slot(vm, owner, KEY_URL_HREF, hw)?;
    Ok(())
}

pub(super) fn resolve_anchor_url_part(
    page_url: &str,
    raw_href: Option<&str>,
    prop: &str,
) -> String {
    let Some(raw_href) = raw_href else {
        return String::new();
    };
    match parse_url_components(raw_href, Some(page_url)) {
        Ok(p) => match prop {
            "href" => p.href,
            "origin" => p.origin,
            "protocol" => p.protocol,
            "username" => p.username,
            "password" => p.password,
            "host" => p.host,
            "hostname" => p.hostname,
            "port" => p.port,
            "pathname" => p.pathname,
            "search" => p.search,
            "hash" => p.hash,
            _ => String::new(),
        },
        Err(_) if prop == "href" => raw_href.to_string(),
        Err(_) => String::new(),
    }
}

pub(super) fn compute_anchor_updated_href(
    page_url: &str,
    cur_raw: &str,
    prop: &str,
    raw_val: &str,
) -> Option<String> {
    if prop == "href" {
        return Some(raw_val.to_string());
    }
    let cur = parse_url_components(cur_raw, Some(page_url)).ok()?;
    let opaque = cur.host.is_empty() && !cur.href.contains("://");
    let (next, _) = apply_url_component(&cur, opaque, prop, raw_val, None).ok()??;
    Some(next.href)
}

pub(super) fn get_detached_anchor_url_prop(vm: &mut RegVm, oid: u32, prop: &str) -> JsWord {
    let raw = read_kv_entries(vm, oid, KEY_WEB_ATTRS)
        .into_iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("href"))
        .map(|(_, v)| v);
    let out = resolve_anchor_url_part(&vm.page_url, raw.as_deref(), prop);
    vm.alloc_str(out)
}

pub(super) fn set_detached_anchor_url_prop(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    prop: &str,
    val: JsWord,
    doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    if prop == "origin" {
        return Ok(());
    }
    let raw = vm.to_string_word(val, doc)?;
    let mut attrs = read_kv_entries(vm, oid, KEY_WEB_ATTRS);
    let cur_raw = attrs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case("href"))
        .map(|(_, v)| v.as_str())
        .unwrap_or("");
    let Some(new_href) = compute_anchor_updated_href(&vm.page_url, cur_raw, prop, &raw) else {
        return Ok(());
    };
    if let Some((_, slot)) = attrs.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case("href")) {
        *slot = new_href;
    } else {
        attrs.push(("href".to_string(), new_href));
    }
    write_kv_entries(vm, recv, oid, KEY_WEB_ATTRS, &attrs, true)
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
    call_str_prop_method(vm, oid, KEY_URL_HREF, name, false, "URL")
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

