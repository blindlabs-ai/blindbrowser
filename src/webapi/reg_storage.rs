//! Per-origin isolated storage (`localStorage`, `sessionStorage`, `document.cookie`)
//! with strict origin isolation and instant zero-trace Stealth clear.

pub use super::reg_cookies::{
    is_https_origin, normalize_origin, parse_cookie_assignment, serialize_document_cookie,
    CookieMutation, SameSite, StoredCookie,
};
pub(crate) use super::reg_cookies::{get_document_cookie_str, set_document_cookie_str};
use super::reg_cookies::MAX_COOKIES_PER_ORIGIN;
use crate::constants::vm_sentinels::{
    KEY_COOKIE_ORIGIN_MAP, KEY_LOCAL_ORIGIN_MAP, KEY_SESSION_ORIGIN_MAP, KEY_STEALTH_MODE,
};
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;
use std::collections::BTreeMap;

const MAX_KEYS_PER_ORIGIN: usize = 512;
const MAX_BYTES_PER_ORIGIN: usize = 1_048_576;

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

    fn storage_area(&self, is_session: bool) -> &BTreeMap<String, BTreeMap<String, String>> {
        if is_session { &self.session } else { &self.local }
    }

    fn storage_area_mut(
        &mut self,
        is_session: bool,
    ) -> &mut BTreeMap<String, BTreeMap<String, String>> {
        if is_session { &mut self.session } else { &mut self.local }
    }

    fn set_area(&mut self, is_session: bool, page_url: &str, key: &str, val: &str) -> bool {
        let origin = normalize_origin(page_url);
        set_kv_bounded(self.storage_area_mut(is_session), &origin, key, val)
    }

    fn read_area(&self, is_session: bool, page_url: &str, key: Option<&str>, index: usize) -> Option<&str> {
        let origin = normalize_origin(page_url);
        let m = self.storage_area(is_session).get(&origin)?;
        match key {
            Some(k) => m.get(k).map(String::as_str),
            None => m.keys().nth(index).map(String::as_str),
        }
    }

    fn remove_area(&mut self, is_session: bool, page_url: &str, key: &str) {
        let origin = normalize_origin(page_url);
        if let Some(m) = self.storage_area_mut(is_session).get_mut(&origin) {
            let _ = m.remove(key);
        }
    }

    fn clear_area(&mut self, is_session: bool, page_url: &str) {
        let origin = normalize_origin(page_url);
        if let Some(m) = self.storage_area_mut(is_session).get_mut(&origin) {
            scrub_btree(m);
        }
    }

    fn len_area(&self, is_session: bool, page_url: &str) -> usize {
        let origin = normalize_origin(page_url);
        self.storage_area(is_session).get(&origin).map_or(0, BTreeMap::len)
    }

    pub fn local_set(&mut self, page_url: &str, key: &str, val: &str) -> bool {
        self.set_area(false, page_url, key, val)
    }

    pub fn local_get(&self, page_url: &str, key: &str) -> Option<&str> {
        self.read_area(false, page_url, Some(key), 0)
    }

    pub fn local_remove(&mut self, page_url: &str, key: &str) {
        self.remove_area(false, page_url, key);
    }

    pub fn local_clear(&mut self, page_url: &str) {
        self.clear_area(false, page_url);
    }

    pub fn local_len(&self, page_url: &str) -> usize {
        self.len_area(false, page_url)
    }

    pub fn local_key(&self, page_url: &str, index: usize) -> Option<&str> {
        self.read_area(false, page_url, None, index)
    }

    pub fn session_set(&mut self, page_url: &str, key: &str, val: &str) -> bool {
        self.set_area(true, page_url, key, val)
    }

    pub fn session_get(&self, page_url: &str, key: &str) -> Option<&str> {
        self.read_area(true, page_url, Some(key), 0)
    }

    pub fn session_remove(&mut self, page_url: &str, key: &str) {
        self.remove_area(true, page_url, key);
    }

    pub fn session_clear(&mut self, page_url: &str) {
        self.clear_area(true, page_url);
    }

    pub fn session_len(&self, page_url: &str) -> usize {
        self.len_area(true, page_url)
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

fn store_global_key(is_local: bool) -> &'static str {
    if is_local {
        KEY_LOCAL_ORIGIN_MAP
    } else {
        KEY_SESSION_ORIGIN_MAP
    }
}

pub(super) fn find_map_str_entry(vm: &RegVm, map_id: u32, key: &str) -> Option<(usize, JsWord)> {
    let entries = vm.maps.get(map_id as usize)?;
    for (idx, &(kw, vw)) in entries.iter().enumerate() {
        if let Some(sid) = kw.as_str_id() {
            if vm.strings.get(sid as usize).is_some_and(|s| s == key) {
                return Some((idx, vw));
            }
        }
    }
    None
}

pub(super) fn find_origin_map_id(vm: &RegVm, store_key: &str, origin: &str) -> Option<u32> {
    let sym = vm.syms.get(store_key)?;
    let outer_id = vm.globals.get(&sym)?.as_map_id()?;
    find_map_str_entry(vm, outer_id, origin).and_then(|(_, ov)| ov.as_map_id())
}

pub(super) fn get_or_create_origin_map_id(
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
    find_map_str_entry(vm, mid, key)
        .and_then(|(_, vw)| vw.as_str_id())
        .and_then(|vsid| vm.strings.get(vsid as usize).cloned())
}

pub(crate) fn storage_set_item(
    vm: &mut RegVm,
    is_local: bool,
    key: &str,
    val: &str,
) -> Result<(), JsTrap> {
    let origin = normalize_origin(&vm.page_url);
    let mid = get_or_create_origin_map_id(vm, store_global_key(is_local), &origin)?;
    let existing = find_map_str_entry(vm, mid, key).map(|(idx, _)| idx);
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
                if let Some((idx, _)) = find_map_str_entry(vm, mid, &k) {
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

pub(crate) fn set_stealth_mode_vm(vm: &mut RegVm, enabled: bool) {
    let sym = vm.syms.intern(KEY_STEALTH_MODE);
    vm.globals.insert(sym, JsWord::from_bool(enabled));
    if enabled {
        let _ = stealth_clear_vm(vm);
    }
}

pub(crate) fn is_stealth_mode_vm(vm: &RegVm) -> bool {
    vm.syms
        .get(KEY_STEALTH_MODE)
        .and_then(|sym| vm.globals.get(&sym))
        .is_some_and(|&w| w == JsWord::TRUE)
}

pub(crate) fn stealth_clear_vm(vm: &mut RegVm) -> usize {
    let mut wiped: usize = 0;
    for key in [KEY_LOCAL_ORIGIN_MAP, KEY_SESSION_ORIGIN_MAP, KEY_COOKIE_ORIGIN_MAP] {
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
