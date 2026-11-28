//! Per-origin isolated storage (`localStorage`, `sessionStorage`, `document.cookie`)
//! with strict origin isolation and instant zero-trace Stealth clear.

use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;
use std::collections::BTreeMap;

const KEY_LOCAL_STORE: &str = "\x01local_origin_map";
const KEY_SESSION_STORE: &str = "\x01session_origin_map";
const KEY_COOKIE_STORE: &str = "\x01cookie_origin_map";
const KEY_STEALTH_FLAG: &str = "\x01stealth_mode";

const MAX_KEYS_PER_ORIGIN: usize = 512;
const MAX_BYTES_PER_ORIGIN: usize = 1_048_576;
const MAX_COOKIES_PER_ORIGIN: usize = 128;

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

fn split_host_port(host_port: &str) -> (String, String) {
    if let Some(rest) = host_port.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let host = host_port.get(..end.saturating_add(2)).unwrap_or("").to_ascii_lowercase();
            let tail = host_port.get(end.saturating_add(2)..).unwrap_or("");
            let port = tail.strip_prefix(':').unwrap_or("").to_string();
            return (host, port);
        }
    }
    match host_port.rfind(':') {
        Some(idx) => {
            let h = host_port.get(..idx).unwrap_or("").to_ascii_lowercase();
            let p = host_port.get(idx.saturating_add(1)..).unwrap_or("");
            if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) {
                (h, p.to_string())
            } else {
                (host_port.to_ascii_lowercase(), String::new())
            }
        }
        None => (host_port.to_ascii_lowercase(), String::new()),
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OriginStorageJar {
    local: BTreeMap<String, BTreeMap<String, String>>,
    session: BTreeMap<String, BTreeMap<String, String>>,
    cookies: BTreeMap<String, Vec<StoredCookie>>,
    stealth: bool,
}

impl OriginStorageJar {
    pub fn new(stealth: bool) -> Self {
        Self {
            local: BTreeMap::new(),
            session: BTreeMap::new(),
            cookies: BTreeMap::new(),
            stealth,
        }
    }

    pub fn is_stealth(&self) -> bool {
        self.stealth
    }

    pub fn set_stealth(&mut self, enabled: bool) {
        self.stealth = enabled;
        if enabled {
            let _ = self.stealth_clear();
        }
    }

    pub fn local_set(&mut self, page_url: &str, key: &str, val: &str) -> bool {
        let origin = normalize_origin(page_url);
        set_kv_bounded(&mut self.local, &origin, key, val)
    }

    pub fn local_get(&self, page_url: &str, key: &str) -> Option<&str> {
        let origin = normalize_origin(page_url);
        self.local.get(&origin).and_then(|m| m.get(key)).map(String::as_str)
    }

    pub fn local_remove(&mut self, page_url: &str, key: &str) {
        let origin = normalize_origin(page_url);
        if let Some(m) = self.local.get_mut(&origin) {
            let _ = m.remove(key);
        }
    }

    pub fn local_clear(&mut self, page_url: &str) {
        let origin = normalize_origin(page_url);
        if let Some(m) = self.local.get_mut(&origin) {
            scrub_btree(m);
        }
    }

    pub fn local_len(&self, page_url: &str) -> usize {
        let origin = normalize_origin(page_url);
        self.local.get(&origin).map_or(0, BTreeMap::len)
    }

    pub fn local_key(&self, page_url: &str, index: usize) -> Option<&str> {
        let origin = normalize_origin(page_url);
        self.local
            .get(&origin)
            .and_then(|m| m.keys().nth(index))
            .map(String::as_str)
    }

    pub fn session_set(&mut self, page_url: &str, key: &str, val: &str) -> bool {
        let origin = normalize_origin(page_url);
        set_kv_bounded(&mut self.session, &origin, key, val)
    }

    pub fn session_get(&self, page_url: &str, key: &str) -> Option<&str> {
        let origin = normalize_origin(page_url);
        self.session.get(&origin).and_then(|m| m.get(key)).map(String::as_str)
    }

    pub fn session_remove(&mut self, page_url: &str, key: &str) {
        let origin = normalize_origin(page_url);
        if let Some(m) = self.session.get_mut(&origin) {
            let _ = m.remove(key);
        }
    }

    pub fn session_clear(&mut self, page_url: &str) {
        let origin = normalize_origin(page_url);
        if let Some(m) = self.session.get_mut(&origin) {
            scrub_btree(m);
        }
    }

    pub fn session_len(&self, page_url: &str) -> usize {
        let origin = normalize_origin(page_url);
        self.session.get(&origin).map_or(0, BTreeMap::len)
    }

    pub fn set_cookie(&mut self, page_url: &str, raw: &str, from_http_header: bool) -> bool {
        let origin = normalize_origin(page_url);
        let https = is_https_origin(&origin);
        let Some(mut_op) = parse_cookie_assignment(raw, https, from_http_header) else {
            return false;
        };
        let list = self.cookies.entry(origin).or_default();
        match mut_op {
            CookieMutation::Delete(name) => {
                if let Some(pos) = list.iter().position(|c| c.name == name) {
                    if !from_http_header && list.get(pos).is_some_and(|c| c.http_only) {
                        return false;
                    }
                    let _ = list.remove(pos);
                }
                true
            }
            CookieMutation::Set(cookie) => {
                if let Some(existing) = list.iter_mut().find(|c| c.name == cookie.name) {
                    if !from_http_header && existing.http_only {
                        return false;
                    }
                    *existing = cookie;
                    true
                } else if list.len() < MAX_COOKIES_PER_ORIGIN {
                    list.push(cookie);
                    true
                } else {
                    false
                }
            }
        }
    }

    pub fn document_cookie(&self, page_url: &str) -> String {
        let origin = normalize_origin(page_url);
        let https = is_https_origin(&origin);
        self.cookies
            .get(&origin)
            .map_or_else(String::new, |list| serialize_document_cookie(list, https))
    }

    pub fn stealth_clear(&mut self) -> usize {
        let mut wiped: usize = 0;
        for m in self.local.values_mut() {
            wiped = wiped.saturating_add(m.len());
            scrub_btree(m);
        }
        self.local.clear();
        for m in self.session.values_mut() {
            wiped = wiped.saturating_add(m.len());
            scrub_btree(m);
        }
        self.session.clear();
        for list in self.cookies.values_mut() {
            wiped = wiped.saturating_add(list.len());
            for c in list.iter_mut() {
                scrub_string(&mut c.name);
                scrub_string(&mut c.value);
                scrub_string(&mut c.path);
            }
            list.clear();
        }
        self.cookies.clear();
        wiped
    }
}

fn scrub_string(s: &mut String) {
    let n = s.len();
    if n > 0 {
        s.replace_range(.., &"0".repeat(n));
        s.clear();
        s.shrink_to(0);
    }
}

fn scrub_btree(m: &mut BTreeMap<String, String>) {
    for v in m.values_mut() {
        scrub_string(v);
    }
    m.clear();
}

fn set_kv_bounded(
    outer: &mut BTreeMap<String, BTreeMap<String, String>>,
    origin: &str,
    key: &str,
    val: &str,
) -> bool {
    let map = outer.entry(origin.to_string()).or_default();
    let exists = map.contains_key(key);
    if !exists && map.len() >= MAX_KEYS_PER_ORIGIN {
        return false;
    }
    let cur_bytes: usize = map.iter().map(|(k, v)| k.len().saturating_add(v.len())).sum();
    let next_bytes = cur_bytes.saturating_add(key.len()).saturating_add(val.len());
    if next_bytes > MAX_BYTES_PER_ORIGIN {
        return false;
    }
    map.insert(key.to_string(), val.to_string());
    true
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

fn store_global_key(is_local: bool) -> &'static str {
    if is_local {
        KEY_LOCAL_STORE
    } else {
        KEY_SESSION_STORE
    }
}

fn find_origin_map_id(vm: &RegVm, store_key: &str, origin: &str) -> Option<u32> {
    let sym = vm.syms.get(store_key)?;
    let outer_id = vm.globals.get(&sym)?.as_map_id()?;
    let outer = vm.maps.get(outer_id as usize)?;
    for &(ok, ov) in outer {
        if let Some(sid) = ok.as_str_id() {
            if vm.strings.get(sid as usize).is_some_and(|s| s == origin) {
                return ov.as_map_id();
            }
        }
    }
    None
}

fn get_or_create_origin_map_id(
    vm: &mut RegVm,
    store_key: &str,
    origin: &str,
) -> Result<u32, JsTrap> {
    if let Some(mid) = find_origin_map_id(vm, store_key, origin) {
        return Ok(mid);
    }
    let sym = vm.syms.intern(store_key);
    let outer_id = if let Some(mid) = vm.globals.get(&sym).and_then(|w| w.as_map_id()) {
        mid
    } else {
        vm.check_heap()?;
        let mid = vm.maps.len() as u32;
        vm.maps.push(Vec::new());
        vm.globals.insert(sym, JsWord::from_map_id(mid));
        mid
    };
    vm.check_heap()?;
    let inner_id = vm.maps.len() as u32;
    vm.maps.push(Vec::new());
    let orig_w = vm.alloc_str(origin.to_string());
    if let Some(outer) = vm.maps.get_mut(outer_id as usize) {
        outer.push((orig_w, JsWord::from_map_id(inner_id)));
    }
    Ok(inner_id)
}

pub(crate) fn storage_length(vm: &RegVm, is_local: bool) -> i32 {
    let origin = normalize_origin(&vm.page_url);
    let Some(mid) = find_origin_map_id(vm, store_global_key(is_local), &origin) else {
        return 0;
    };
    vm.maps.get(mid as usize).map_or(0, Vec::len) as i32
}

pub(crate) fn storage_get_item_opt(vm: &RegVm, is_local: bool, key: &str) -> Option<String> {
    let origin = normalize_origin(&vm.page_url);
    let mid = find_origin_map_id(vm, store_global_key(is_local), &origin)?;
    let entries = vm.maps.get(mid as usize)?;
    for &(kw, vw) in entries {
        if let Some(ksid) = kw.as_str_id() {
            if vm.strings.get(ksid as usize).is_some_and(|s| s == key) {
                return vw.as_str_id().and_then(|vsid| vm.strings.get(vsid as usize).cloned());
            }
        }
    }
    None
}

pub(crate) fn storage_set_item(
    vm: &mut RegVm,
    is_local: bool,
    key: &str,
    val: &str,
) -> Result<(), JsTrap> {
    let origin = normalize_origin(&vm.page_url);
    let mid = get_or_create_origin_map_id(vm, store_global_key(is_local), &origin)?;
    let existing = vm.maps.get(mid as usize).and_then(|entries| {
        entries.iter().position(|&(kw, _)| {
            kw.as_str_id()
                .and_then(|sid| vm.strings.get(sid as usize))
                .is_some_and(|s| s == key)
        })
    });
    if existing.is_none() {
        let len = vm.maps.get(mid as usize).map_or(0, Vec::len);
        if len >= MAX_KEYS_PER_ORIGIN {
            return Err(JsTrap::HeapLimitExceeded);
        }
    }
    let total_bytes: usize = vm
        .maps
        .get(mid as usize)
        .map(|entries| {
            entries
                .iter()
                .map(|&(kw, vw)| {
                    let kl = kw
                        .as_str_id()
                        .and_then(|id| vm.strings.get(id as usize))
                        .map_or(0, String::len);
                    let vl = vw
                        .as_str_id()
                        .and_then(|id| vm.strings.get(id as usize))
                        .map_or(0, String::len);
                    kl.saturating_add(vl)
                })
                .sum()
        })
        .unwrap_or(0);
    if total_bytes.saturating_add(key.len()).saturating_add(val.len()) > MAX_BYTES_PER_ORIGIN {
        return Err(JsTrap::HeapLimitExceeded);
    }
    let val_w = vm.alloc_str(val.to_string());
    if let Some(idx) = existing {
        if let Some(slot) = vm.maps.get_mut(mid as usize).and_then(|m| m.get_mut(idx)) {
            slot.1 = val_w;
        }
    } else {
        let key_w = vm.alloc_str(key.to_string());
        if let Some(entries) = vm.maps.get_mut(mid as usize) {
            entries.push((key_w, val_w));
        }
    }
    Ok(())
}

pub(crate) fn call_storage_method(
    vm: &mut RegVm,
    is_local: bool,
    name: &str,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    let origin = normalize_origin(&vm.page_url);
    let store_key = store_global_key(is_local);
    match name {
        "getItem" => {
            let k = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            Ok(storage_get_item_opt(vm, is_local, &k)
                .map_or(JsWord::NULL, |v| vm.alloc_str(v)))
        }
        "setItem" => {
            let k = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let v = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            storage_set_item(vm, is_local, &k, &v)?;
            Ok(JsWord::UNDEFINED)
        }
        "removeItem" => {
            let k = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            if let Some(mid) = find_origin_map_id(vm, store_key, &origin) {
                let pos = vm.maps.get(mid as usize).and_then(|entries| {
                    entries.iter().position(|&(kw, _)| {
                        kw.as_str_id()
                            .and_then(|sid| vm.strings.get(sid as usize))
                            .is_some_and(|s| s.as_str() == k.as_str())
                    })
                });
                if let Some(idx) = pos {
                    if let Some(entries) = vm.maps.get_mut(mid as usize) {
                        let _ = entries.remove(idx);
                    }
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "clear" => {
            if let Some(mid) = find_origin_map_id(vm, store_key, &origin) {
                scrub_vm_inner_map(vm, mid);
            }
            Ok(JsWord::UNDEFINED)
        }
        "key" => {
            let idx = args.first().map_or(0usize, |&w| vm.to_num(w).max(0.0) as usize);
            let Some(mid) = find_origin_map_id(vm, store_key, &origin) else {
                return Ok(JsWord::NULL);
            };
            let key_w = vm
                .maps
                .get(mid as usize)
                .and_then(|entries| entries.get(idx))
                .map(|&(kw, _)| kw);
            Ok(key_w.unwrap_or(JsWord::NULL))
        }
        _ => Err(JsTrap::TypeError(format!("unknown Storage.{name}"))),
    }
}

pub(crate) fn get_document_cookie_str(vm: &RegVm) -> String {
    let origin = normalize_origin(&vm.page_url);
    let https = is_https_origin(&origin);
    let Some(mid) = find_origin_map_id(vm, KEY_COOKIE_STORE, &origin) else {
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
    let mid = get_or_create_origin_map_id(vm, KEY_COOKIE_STORE, &origin)?;
    match op {
        CookieMutation::Delete(name) => {
            let pos = vm.maps.get(mid as usize).and_then(|entries| {
                entries.iter().position(|&(kw, _)| {
                    kw.as_str_id()
                        .and_then(|sid| vm.strings.get(sid as usize))
                        .is_some_and(|s| s.as_str() == name.as_str())
                })
            });
            if let Some(idx) = pos {
                let is_http_only = vm
                    .maps
                    .get(mid as usize)
                    .and_then(|m| m.get(idx))
                    .and_then(|&(_, vw)| vw.as_str_id())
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
            let pos = vm.maps.get(mid as usize).and_then(|entries| {
                entries.iter().position(|&(kw, _)| {
                    kw.as_str_id()
                        .and_then(|sid| vm.strings.get(sid as usize))
                        .is_some_and(|s| s.as_str() == cookie.name.as_str())
                })
            });
            let encoded = encode_cookie_record(&cookie);
            if let Some(idx) = pos {
                let is_http_only = vm
                    .maps
                    .get(mid as usize)
                    .and_then(|m| m.get(idx))
                    .and_then(|&(_, vw)| vw.as_str_id())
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

pub(crate) fn set_stealth_mode_vm(vm: &mut RegVm, enabled: bool) {
    let sym = vm.syms.intern(KEY_STEALTH_FLAG);
    vm.globals.insert(sym, JsWord::from_bool(enabled));
    if enabled {
        let _ = stealth_clear_vm(vm);
    }
}

pub(crate) fn is_stealth_mode_vm(vm: &RegVm) -> bool {
    vm.syms
        .get(KEY_STEALTH_FLAG)
        .and_then(|sym| vm.globals.get(&sym))
        .is_some_and(|&w| w == JsWord::TRUE)
}

pub(crate) fn stealth_clear_vm(vm: &mut RegVm) -> usize {
    let mut wiped: usize = 0;
    for key in [KEY_LOCAL_STORE, KEY_SESSION_STORE, KEY_COOKIE_STORE] {
        let outer_id = vm
            .syms
            .get(key)
            .and_then(|sym| vm.globals.get(&sym))
            .and_then(|w| w.as_map_id());
        let Some(oid) = outer_id else {
            continue;
        };
        let pairs = vm.maps.get(oid as usize).cloned().unwrap_or_default();
        for (orig_w, inner_w) in pairs {
            if let Some(inner_id) = inner_w.as_map_id() {
                wiped = wiped.saturating_add(scrub_vm_inner_map(vm, inner_id));
            }
            if let Some(osid) = orig_w.as_str_id() {
                if let Some(s) = vm.strings.get_mut(osid as usize) {
                    scrub_string(s);
                }
            }
        }
        if let Some(outer) = vm.maps.get_mut(oid as usize) {
            outer.clear();
        }
    }
    wiped
}

fn scrub_vm_inner_map(vm: &mut RegVm, inner_id: u32) -> usize {
    let entries = vm.maps.get(inner_id as usize).cloned().unwrap_or_default();
    let count = entries.len();
    for (kw, vw) in entries {
        if let Some(ksid) = kw.as_str_id() {
            if let Some(s) = vm.strings.get_mut(ksid as usize) {
                scrub_string(s);
            }
        }
        if let Some(vsid) = vw.as_str_id() {
            if let Some(s) = vm.strings.get_mut(vsid as usize) {
                scrub_string(s);
            }
        }
    }
    if let Some(inner) = vm.maps.get_mut(inner_id as usize) {
        inner.clear();
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zero_js_dom::{JsPolicy, JsVal};

    #[test]
    fn origin_storage_jar_isolates_origins_and_stealth_burns_zero_trace() {
        let mut jar = OriginStorageJar::new(false);
        assert!(jar.local_set("https://alpha.example:443/app", "token", "secret_alpha"));
        assert!(jar.local_set("https://beta.example/app", "token", "secret_beta"));
        assert!(jar.session_set("https://alpha.example/p2", "tab", "s1"));
        assert!(jar.set_cookie("https://alpha.example/", "sid=abc123; Path=/; Secure; SameSite=Strict", false));
        assert!(jar.set_cookie("https://alpha.example/", "priv=hidden; HttpOnly; Secure", true));
        assert!(!jar.set_cookie("http://alpha.example/", "bad=1; Secure", false));

        // Same origin across default port and different path shares storage
        assert_eq!(jar.local_get("https://alpha.example/other", "token"), Some("secret_alpha"));
        // Cross-origin and scheme mismatch have zero bleed
        assert_eq!(jar.local_get("https://beta.example/", "token"), Some("secret_beta"));
        assert_ne!(
            jar.local_get("https://alpha.example/", "token"),
            jar.local_get("https://beta.example/", "token")
        );
        assert_eq!(jar.local_get("http://alpha.example/", "token"), None);
        assert_eq!(jar.local_len("https://alpha.example/"), 1);
        assert_eq!(jar.local_len("http://alpha.example/"), 0);

        // HttpOnly cookie is hidden from document.cookie and cannot be overwritten by script
        assert_eq!(jar.document_cookie("https://alpha.example/"), "sid=abc123");
        assert!(!jar.set_cookie("https://alpha.example/", "priv=pwned", false));
        assert_eq!(jar.document_cookie("https://beta.example/"), "");
        assert_ne!(
            jar.document_cookie("https://alpha.example/"),
            jar.document_cookie("https://beta.example/")
        );

        // Max-Age=0 deletes cookie
        assert!(jar.set_cookie("https://alpha.example/", "sid=; Max-Age=0", false));
        assert_eq!(jar.document_cookie("https://alpha.example/"), "");

        // Re-populate and prove Stealth mode zero-trace burn
        assert!(jar.set_cookie("https://alpha.example/", "k=v; Secure", false));
        let before = jar.local_get("https://alpha.example/", "token").map(str::to_string);
        jar.set_stealth(true);
        assert!(jar.is_stealth());
        let after = jar.local_get("https://alpha.example/", "token").map(str::to_string);
        assert_ne!(before, after);
        assert_eq!(after, None);
        assert_eq!(jar.local_len("https://alpha.example/"), 0);
        assert_eq!(jar.local_len("https://beta.example/"), 0);
        assert_eq!(jar.session_len("https://alpha.example/"), 0);
        assert_eq!(jar.document_cookie("https://alpha.example/"), "");
    }

    #[test]
    fn reg_vm_local_session_storage_and_cookie_origin_isolation_counterfactual() {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        vm.set_page_url("https://site-a.test/home");
        vm.eval_ts(r#"
localStorage.setItem("user", "alice");
localStorage.setItem("theme", "dark");
sessionStorage.setItem("draft", "hello");
document["cookie"] = "auth=tokA; Path=/; Secure; SameSite=Strict";
"#)
            .expect("write origin A");

        let a_read = vm
            .eval_ts(r#"localStorage.getItem("user") + "|" + localStorage.length + "|" + sessionStorage.getItem("draft") + "|" + document.cookie"#)
            .expect("read origin A");
        assert_eq!(
            vm.word_to_jsval(a_read),
            JsVal::Str("alice|2|hello|auth=tokA".to_string())
        );

        // Switch to origin B: zero cross-origin bleed
        vm.set_page_url("https://site-b.test/home");
        let b_read = vm
            .eval_ts(r#"localStorage.getItem("user") + "|" + localStorage.length + "|" + sessionStorage.getItem("draft") + "|" + document.cookie"#)
            .expect("read origin B");
        assert_eq!(
            vm.word_to_jsval(b_read),
            JsVal::Str("null|0|null|".to_string())
        );
        assert_ne!(vm.word_to_jsval(a_read), vm.word_to_jsval(b_read));

        // Origin B writes and clears only origin B; origin A remains intact
        vm.eval_ts(r#"localStorage.setItem("user", "mallory"); localStorage.clear();"#)
            .expect("clear origin B");
        vm.set_page_url("https://site-a.test/settings");
        let a_still = vm
            .eval_ts(r#"localStorage.getItem("user") + "|" + localStorage.length"#)
            .expect("origin A intact");
        assert_eq!(vm.word_to_jsval(a_still), JsVal::Str("alice|2".to_string()));

        // removeItem updates length
        vm.eval_ts(r#"localStorage.removeItem("theme");"#).expect("removeItem");
        let a_after_rm = vm
            .eval_ts(r#"localStorage.getItem("theme") + "|" + localStorage.length"#)
            .expect("after remove");
        assert_eq!(vm.word_to_jsval(a_after_rm), JsVal::Str("null|1".to_string()));

        // Stealth zero-trace burn wipes all origins immediately
        let wiped = vm.stealth_clear();
        assert!(wiped >= 3, "expected >=3 wiped entries, got {wiped}");
        let a_burned = vm
            .eval_ts(r#"localStorage.getItem("user") + "|" + localStorage.length + "|" + document.cookie"#)
            .expect("after stealth burn");
        assert_eq!(vm.word_to_jsval(a_burned), JsVal::Str("null|0|".to_string()));
        assert_ne!(vm.word_to_jsval(a_still), vm.word_to_jsval(a_burned));
    }
}
