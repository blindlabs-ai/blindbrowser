//! Per-origin cookie parser, serializer, and `document.cookie` VM helpers.

use super::reg_storage::{find_map_str_entry, find_origin_map_id, get_or_create_origin_map_id};
use crate::constants::codec_util::split_host_port;
use crate::constants::vm_sentinels::KEY_COOKIE_ORIGIN_MAP;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

pub(super) const MAX_COOKIES_PER_ORIGIN: usize = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SameSite {
    Strict,
    Lax,
    None,
}

impl SameSite {
    fn code(self) -> char {
        match self {
            Self::Strict => 'S',
            Self::Lax => 'L',
            Self::None => 'N',
        }
    }

    fn from_code(c: char) -> Self {
        match c {
            'S' => Self::Strict,
            'N' => Self::None,
            _ => Self::Lax,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredCookie {
    pub name: String,
    pub value: String,
    pub path: String,
    pub same_site: SameSite,
    pub secure: bool,
    pub http_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CookieMutation {
    Set(StoredCookie),
    Delete(String),
}

pub fn normalize_origin(url: &str) -> String {
    let trimmed = url.trim();
    let Some(pos) = trimmed.find("://") else {
        return "opaque://null".to_string();
    };
    let scheme = trimmed.get(..pos).unwrap_or("").to_ascii_lowercase();
    if !matches!(scheme.as_str(), "http" | "https" | "ws" | "wss") {
        return "opaque://null".to_string();
    }
    let after = trimmed.get(pos.saturating_add(3)..).unwrap_or("");
    let auth_len = after.find(['/', '?', '#']).unwrap_or(after.len());
    let auth = after.get(..auth_len).unwrap_or("");
    let host_port = auth.split('@').next_back().unwrap_or("").trim();
    if host_port.is_empty() {
        return "opaque://null".to_string();
    }
    let (host, port) = split_host_port(host_port);
    if host.is_empty() {
        return "opaque://null".to_string();
    }
    let default_port = match scheme.as_str() {
        "http" | "ws" => "80",
        "https" | "wss" => "443",
        _ => "",
    };
    if port.is_empty() || port == default_port {
        format!("{scheme}://{host}")
    } else {
        format!("{scheme}://{host}:{port}")
    }
}

pub fn is_https_origin(origin: &str) -> bool {
    origin.starts_with("https://")
}

pub fn parse_cookie_assignment(
    raw: &str,
    is_https: bool,
    from_http_header: bool,
) -> Option<CookieMutation> {
    if raw.bytes().any(|b| b == b'\r' || b == b'\n' || b == 0) {
        return None;
    }
    let mut parts = raw.split(';');
    let first = parts.next()?.trim();
    if first.is_empty() {
        return None;
    }
    let (name_raw, val_raw) = match first.find('=') {
        Some(eq) => (first.get(..eq).unwrap_or(""), first.get(eq.saturating_add(1)..).unwrap_or("")),
        None => return None,
    };
    let name = name_raw.trim();
    if name.is_empty()
        || name.len() > 256
        || name.bytes().any(|b| b <= 0x20 || b == b';' || b == b'=')
    {
        return None;
    }
    let value = val_raw.trim();
    if value.len() > 4_096 {
        return None;
    }
    let mut path = "/".to_string();
    let mut same_site = SameSite::Lax;
    let mut secure = false;
    let mut http_only = false;
    let mut delete_now = false;

    for attr in parts {
        let trimmed = attr.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (ak, av) = match trimmed.find('=') {
            Some(eq) => (
                trimmed.get(..eq).unwrap_or("").trim().to_ascii_lowercase(),
                Some(trimmed.get(eq.saturating_add(1)..).unwrap_or("").trim()),
            ),
            None => (trimmed.to_ascii_lowercase(), None),
        };
        match ak.as_str() {
            "path" => {
                if let Some(p) = av {
                    if !p.is_empty() && p.starts_with('/') {
                        path = p.to_string();
                    }
                }
            }
            "samesite" => {
                if let Some(sv) = av {
                    same_site = match sv.to_ascii_lowercase().as_str() {
                        "strict" => SameSite::Strict,
                        "none" => SameSite::None,
                        _ => SameSite::Lax,
                    };
                }
            }
            "secure" => secure = true,
            "httponly" => {
                if from_http_header {
                    http_only = true;
                }
            }
            "max-age" => {
                if let Some(mv) = av {
                    if let Ok(secs) = mv.parse::<i64>() {
                        if secs <= 0 {
                            delete_now = true;
                        }
                    }
                }
            }
            "expires" => {
                if let Some(ev) = av {
                    if ev.contains("1970") || ev.contains("1969") {
                        delete_now = true;
                    }
                }
            }
            _ => {}
        }
    }

    if delete_now {
        return Some(CookieMutation::Delete(name.to_string()));
    }
    if secure && !is_https {
        return None;
    }
    if same_site == SameSite::None && !secure {
        return None;
    }
    Some(CookieMutation::Set(StoredCookie {
        name: name.to_string(),
        value: value.to_string(),
        path,
        same_site,
        secure,
        http_only,
    }))
}

pub fn serialize_document_cookie(cookies: &[StoredCookie], is_https: bool) -> String {
    let mut pairs = Vec::new();
    for c in cookies {
        if c.http_only {
            continue;
        }
        if c.secure && !is_https {
            continue;
        }
        pairs.push(format!("{}={}", c.name, c.value));
    }
    pairs.join("; ")
}

fn encode_cookie_record(c: &StoredCookie) -> String {
    let h = if c.http_only { '1' } else { '0' };
    let s = if c.secure { '1' } else { '0' };
    let ss = c.same_site.code();
    format!("{h}{s}{ss}|{}", c.value)
}

fn decode_cookie_record(name: &str, raw: &str) -> Option<StoredCookie> {
    let mut chars = raw.chars();
    let http_only = chars.next()? == '1';
    let secure = chars.next()? == '1';
    let same_site = SameSite::from_code(chars.next()?);
    if chars.next()? != '|' {
        return None;
    }
    let value = chars.as_str().to_string();
    Some(StoredCookie {
        name: name.to_string(),
        value,
        path: "/".to_string(),
        same_site,
        secure,
        http_only,
    })
}

pub(crate) fn get_document_cookie_str(vm: &RegVm) -> String {
    let origin = normalize_origin(&vm.page_url);
    let https = is_https_origin(&origin);
    let Some(mid) = find_origin_map_id(vm, KEY_COOKIE_ORIGIN_MAP, &origin) else {
        return String::new();
    };
    let Some(entries) = vm.maps.get(mid as usize) else {
        return String::new();
    };
    let mut list = Vec::new();
    for &(kw, vw) in entries {
        if let (Some(ksid), Some(vsid)) = (kw.as_str_id(), vw.as_str_id()) {
            if let (Some(name), Some(enc)) =
                (vm.strings.get(ksid as usize), vm.strings.get(vsid as usize))
            {
                if let Some(c) = decode_cookie_record(name, enc) {
                    list.push(c);
                }
            }
        }
    }
    serialize_document_cookie(&list, https)
}

pub(crate) fn set_document_cookie_str(
    vm: &mut RegVm,
    raw: &str,
    from_http_header: bool,
) -> Result<(), JsTrap> {
    let origin = normalize_origin(&vm.page_url);
    let https = is_https_origin(&origin);
    let Some(op) = parse_cookie_assignment(raw, https, from_http_header) else {
        return Ok(());
    };
    let mid = get_or_create_origin_map_id(vm, KEY_COOKIE_ORIGIN_MAP, &origin)?;
    match op {
        CookieMutation::Delete(name) => {
            if let Some((idx, vw)) = find_map_str_entry(vm, mid, &name) {
                let is_http_only = vw
                    .as_str_id()
                    .and_then(|sid| vm.strings.get(sid as usize))
                    .is_some_and(|s| s.starts_with('1'));
                if !from_http_header && is_http_only {
                    return Ok(());
                }
                if let Some(entries) = vm.maps.get_mut(mid as usize) {
                    let _ = entries.remove(idx);
                }
            }
            Ok(())
        }
        CookieMutation::Set(cookie) => {
            let pos = find_map_str_entry(vm, mid, &cookie.name);
            let encoded = encode_cookie_record(&cookie);
            if let Some((idx, vw)) = pos {
                let is_http_only = vw
                    .as_str_id()
                    .and_then(|sid| vm.strings.get(sid as usize))
                    .is_some_and(|s| s.starts_with('1'));
                if !from_http_header && is_http_only {
                    return Ok(());
                }
                let val_w = vm.alloc_str(encoded);
                if let Some(slot) = vm.maps.get_mut(mid as usize).and_then(|m| m.get_mut(idx)) {
                    slot.1 = val_w;
                }
            } else {
                let len = vm.maps.get(mid as usize).map_or(0, Vec::len);
                if len >= MAX_COOKIES_PER_ORIGIN {
                    return Ok(());
                }
                let key_w = vm.alloc_str(cookie.name);
                let val_w = vm.alloc_str(encoded);
                if let Some(entries) = vm.maps.get_mut(mid as usize) {
                    entries.push((key_w, val_w));
                }
            }
            Ok(())
        }
    }
}
