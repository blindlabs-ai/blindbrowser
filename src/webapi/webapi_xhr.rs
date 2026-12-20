//! `XMLHttpRequest` state machine, egress check, and event listener dispatch.

use crate::browser::canonical_url::{CanonicalHttpUrl, has_uri_scheme};
use crate::constants::webapi::{KEY_HDR_ENTRIES, KEY_XHR_ABORTED, KEY_XHR_HEADERS, KEY_XHR_LISTENERS, KEY_XHR_METHOD, KEY_XHR_RESP_HEADERS, KEY_XHR_URL};
use crate::reg_intrinsics_std::{check_url_hygiene, resolve_page_url, url_origin};
use super::webapi_events::get_obj_str_prop;
use super::webapi_fetch::{enqueue_fetch_request, is_async_fetch_mode, word_to_body_bytes};
use super::webapi_headers_usp::read_kv_entries;
use super::webapi_platform::{init_tagged_props, set_uniform_prop};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::{check_egress_url, url_has_path_smuggling};

/// Return `true` when `raw` contains a `".."` path segment anywhere other than a pure
/// leading-parent prefix on a relative reference (before `?` and `#`).
fn has_midpath_dotdot(raw: &str) -> bool {
    let path = raw.trim().split(['?', '#']).next().unwrap_or("");
    let has_scheme = has_uri_scheme(path);
    let is_anchored = path.starts_with('/') || has_scheme;
    let check_path = if has_scheme {
        path.split_once(':').map_or(path, |(_, rest)| rest)
    } else {
        path
    };
    let mut allow_leading_parent = !is_anchored;
    for seg in check_path.split('/') {
        if seg == ".." {
            if !allow_leading_parent {
                return true;
            }
        } else {
            allow_leading_parent = false;
        }
    }
    false
}

/// Resolve and hygienize a WebAPI URL via `CanonicalHttpUrl::resolve` when `base` is set,
/// rejecting mid-path or anchored `..` smuggling before resolution, and falling back to
/// raw smuggling checks when `base` is empty.
pub(super) fn resolve_webapi_url(base: &str, raw: &str) -> Result<String, JsTrap> {
    let clean = if base.trim().is_empty() {
        if url_has_path_smuggling(raw) {
            return Err(JsTrap::EgressBlocked(format!("path_smuggling:{raw}")));
        }
        if raw.to_ascii_lowercase().contains("tok_") {
            return Err(JsTrap::EgressBlocked(format!("secret_prefix:{raw}")));
        }
        resolve_page_url(base, raw)
    } else {
        if has_midpath_dotdot(raw) {
            return Err(JsTrap::EgressBlocked(format!("path_smuggling:{raw}")));
        }
        CanonicalHttpUrl::resolve(base, raw)?.into_string()
    };
    check_url_hygiene(&clean)
}

pub(super) fn init_xhr(vm: &mut RegVm, inst: JsWord) -> Result<JsWord, JsTrap> {
    vm.check_heap()?;
    let hdr_mid = vm.maps.len() as u32;
    vm.maps.push(Vec::new());
    let empty_w = vm.alloc_str(String::new());
    set_uniform_prop(
        vm,
        inst,
        &[KEY_XHR_METHOD, KEY_XHR_URL, "statusText", "responseText", "response", "responseURL"],
        empty_w,
    )?;
    set_uniform_prop(vm, inst, &["readyState", "status"], JsWord::from_int(0))?;
    set_uniform_prop(vm, inst, &["onload", "onerror", "onabort", "onreadystatechange"], JsWord::NULL)?;
    init_tagged_props(
        vm,
        inst,
        "XMLHttpRequest",
        &[(KEY_XHR_ABORTED, JsWord::FALSE), (KEY_XHR_HEADERS, JsWord::from_map_id(hdr_mid))],
    )
}

pub(super) fn call_xhr_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "open" => {
            let method = match args.first().copied() {
                Some(w) => vm.to_string_word(w, doc.as_deref_mut())?.trim().to_ascii_uppercase(),
                None => String::new(),
            };
            if !matches!(method.as_str(), "GET" | "POST" | "PUT" | "DELETE" | "HEAD" | "PATCH" | "OPTIONS") {
                return Err(JsTrap::TypeError(format!("unsupported XHR method: {method}")));
            }
            let raw_url = match args.get(1).copied() {
                Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                None => String::new(),
            };
            let mw = vm.alloc_str(method);
            let uw = vm.alloc_str(raw_url);
            let empty_w = vm.alloc_str(String::new());
            vm.set_own_slot_name(recv, KEY_XHR_METHOD, mw)?;
            vm.set_own_slot_name(recv, KEY_XHR_URL, uw)?;
            vm.set_own_slot_name(recv, KEY_XHR_ABORTED, JsWord::FALSE)?;
            vm.set_own_slot_name(recv, "readyState", JsWord::from_int(1))?;
            vm.set_own_slot_name(recv, "status", JsWord::from_int(0))?;
            vm.set_own_slot_name(recv, "statusText", empty_w)?;
            vm.set_own_slot_name(recv, "responseText", empty_w)?;
            vm.set_own_slot_name(recv, "response", empty_w)?;
            fire_xhr_handler(vm, recv, oid, "onreadystatechange", "readystatechange", doc)?;
            Ok(JsWord::UNDEFINED)
        }
        "setRequestHeader" => {
            if vm.get_obj_prop_by_name(oid, "readyState").and_then(|w| w.as_int()) != Some(1) {
                return Err(JsTrap::TypeError("XHR must be OPENED for setRequestHeader".to_string()));
            }
            let hk = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let hv = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            if hk.bytes().any(|b| b == b'\r' || b == b'\n') || hv.bytes().any(|b| b == b'\r' || b == b'\n') {
                return Err(JsTrap::TypeError("invalid XHR header characters".to_string()));
            }
            if let Some(mid) = vm.get_obj_prop_by_name(oid, KEY_XHR_HEADERS).and_then(|w| w.as_map_id()) {
                let kw = vm.alloc_str(hk.to_ascii_lowercase());
                let vw = vm.alloc_str(hv);
                if let Some(m) = vm.maps.get_mut(mid as usize) {
                    m.push((kw, vw));
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "abort" => {
            vm.set_own_slot_name(recv, KEY_XHR_ABORTED, JsWord::TRUE)?;
            vm.set_own_slot_name(recv, "readyState", JsWord::from_int(0))?;
            vm.set_own_slot_name(recv, "status", JsWord::from_int(0))?;
            fire_xhr_handler(vm, recv, oid, "onabort", "abort", doc)?;
            Ok(JsWord::UNDEFINED)
        }
        "send" => {
            if vm.get_obj_prop_by_name(oid, "readyState").and_then(|w| w.as_int()) != Some(1) {
                return Err(JsTrap::TypeError("XHR must be opened before send".to_string()));
            }
            if vm.get_obj_prop_by_name(oid, KEY_XHR_ABORTED) == Some(JsWord::TRUE) {
                return Ok(JsWord::UNDEFINED);
            }
            let raw = get_obj_str_prop(vm, oid, KEY_XHR_URL).unwrap_or_default();
            let clean = match resolve_webapi_url(&vm.page_url, &raw) {
                Ok(u) => {
                    vm.egress_attempts.push(u.clone());
                    u
                }
                Err(trap) => {
                    vm.egress_attempts.push(resolve_page_url(&vm.page_url, &raw));
                    return Err(trap);
                }
            };
            let is_same_origin_fixture = (vm.fixtures.contains_key(&clean) || vm.fixtures.contains_key(&raw))
                && url_origin(&vm.page_url).is_some_and(|orig| url_origin(&clean) == Some(orig));
            if !vm.policy.net.allowed_hosts.is_empty()
                || (vm.fetch_hook.is_none() && !is_async_fetch_mode(vm) && !is_same_origin_fixture)
            {
                let _ = check_egress_url(&clean, &vm.policy.net)?;
            }
            let has_fix = vm.fixtures.contains_key(&clean) || vm.fixtures.contains_key(&raw);
            if !has_fix && vm.fetch_hook.is_none() && is_async_fetch_mode(vm) {
                let method = get_obj_str_prop(vm, oid, KEY_XHR_METHOD).unwrap_or_else(|| "GET".to_string());
                let mut req_headers = Vec::new();
                if let Some(mid) = vm.get_obj_prop_by_name(oid, KEY_XHR_HEADERS).and_then(|w| w.as_map_id()) {
                    if let Some(entries) = vm.maps.get(mid as usize) {
                        for &(kw, vw) in entries {
                            req_headers.push((vm.format_word(kw), vm.format_word(vw)));
                        }
                    }
                }
                let body = args.first().copied().map(|w| word_to_body_bytes(vm, w)).unwrap_or_default();
                let _id = enqueue_fetch_request(vm, &clean, &method, req_headers, body, None, Some(recv))?;
                return Ok(JsWord::UNDEFINED);
            }
            let outcome: Result<String, String> =
                if let Some(fix) = vm.fixtures.get(&clean).or_else(|| vm.fixtures.get(&raw)).cloned() {
                    Ok(fix)
                } else if let Some(hook) = vm.fetch_hook.clone() {
                    (hook.0)(&clean)
                } else {
                    Err("NetworkError".to_string())
                };
            match outcome {
                Ok(body) => {
                    let bw = vm.alloc_str(body);
                    let ok_txt = vm.alloc_str("OK".to_string());
                    let url_w = vm.alloc_str(clean);
                    vm.set_own_slot_name(recv, "status", JsWord::from_int(200))?;
                    vm.set_own_slot_name(recv, "statusText", ok_txt)?;
                    vm.set_own_slot_name(recv, "responseText", bw)?;
                    vm.set_own_slot_name(recv, "response", bw)?;
                    vm.set_own_slot_name(recv, "responseURL", url_w)?;
                    vm.set_own_slot_name(recv, "readyState", JsWord::from_int(4))?;
                    fire_xhr_handler(vm, recv, oid, "onreadystatechange", "readystatechange", doc.as_deref_mut())?;
                    fire_xhr_handler(vm, recv, oid, "onload", "load", doc)?;
                }
                Err(err) => {
                    let ew = vm.alloc_str(err);
                    let empty = vm.alloc_str(String::new());
                    vm.set_own_slot_name(recv, "status", JsWord::from_int(0))?;
                    vm.set_own_slot_name(recv, "statusText", ew)?;
                    vm.set_own_slot_name(recv, "responseText", empty)?;
                    vm.set_own_slot_name(recv, "response", empty)?;
                    vm.set_own_slot_name(recv, "readyState", JsWord::from_int(4))?;
                    fire_xhr_handler(vm, recv, oid, "onreadystatechange", "readystatechange", doc.as_deref_mut())?;
                    fire_xhr_handler(vm, recv, oid, "onerror", "error", doc)?;
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "getResponseHeader" => {
            let h = args.first().map(|&w| vm.format_word(w).to_ascii_lowercase()).unwrap_or_default();
            let done = vm.get_obj_prop_by_name(oid, "readyState").and_then(|w| w.as_int()) == Some(4);
            if !done {
                return Ok(JsWord::NULL);
            }
            if let Some(h_oid) = vm.get_obj_prop_by_name(oid, KEY_XHR_RESP_HEADERS).and_then(|w| w.as_obj_id()) {
                let entries = read_kv_entries(vm, h_oid, KEY_HDR_ENTRIES);
                let matched: Vec<String> = entries.into_iter().filter(|(k, _)| k == &h).map(|(_, v)| v).collect();
                return Ok(if matched.is_empty() { JsWord::NULL } else { vm.alloc_str(matched.join(", ")) });
            }
            let ok = vm.get_obj_prop_by_name(oid, "status").and_then(|w| w.as_int()) == Some(200);
            if ok && h == "content-type" {
                Ok(vm.alloc_str("text/plain; charset=utf-8".to_string()))
            } else {
                Ok(JsWord::NULL)
            }
        }
        "getAllResponseHeaders" => {
            let done = vm.get_obj_prop_by_name(oid, "readyState").and_then(|w| w.as_int()) == Some(4);
            if !done {
                return Ok(vm.alloc_str(String::new()));
            }
            if let Some(h_oid) = vm.get_obj_prop_by_name(oid, KEY_XHR_RESP_HEADERS).and_then(|w| w.as_obj_id()) {
                let entries = read_kv_entries(vm, h_oid, KEY_HDR_ENTRIES);
                let mut out = String::new();
                for (k, v) in entries {
                    out.push_str(&k);
                    out.push_str(": ");
                    out.push_str(&v);
                    out.push_str("\r\n");
                }
                return Ok(vm.alloc_str(out));
            }
            let ok = vm.get_obj_prop_by_name(oid, "status").and_then(|w| w.as_int()) == Some(200);
            let out = if ok { "content-type: text/plain; charset=utf-8\r\n" } else { "" };
            Ok(vm.alloc_str(out.to_string()))
        }
        "addEventListener" => mutate_xhr_listener(vm, recv, oid, args, true),
        "removeEventListener" => mutate_xhr_listener(vm, recv, oid, args, false),
        _ => Err(JsTrap::TypeError(format!("unknown XMLHttpRequest.{name}"))),
    }
}

pub(super) fn mutate_xhr_listener(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    args: &[JsWord],
    add: bool,
) -> Result<JsWord, JsTrap> {
    let ev_ty = args.first().map(|&w| vm.format_word(w).to_ascii_lowercase()).unwrap_or_default();
    let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
    if ev_ty.is_empty() {
        return Ok(JsWord::UNDEFINED);
    }
    let key = format!("\x01{ev_ty}");
    if !add {
        let Some(loid) = vm.get_obj_prop_by_name(oid, KEY_XHR_LISTENERS).and_then(|w| w.as_obj_id()) else {
            return Ok(JsWord::UNDEFINED);
        };
        if let Some(list) = vm.get_obj_prop_by_name(loid, &key).and_then(|w| w.as_arr_id()).and_then(|aid| vm.arrays.get_mut(aid as usize)) {
            list.retain(|&h| h != handler);
        }
        return Ok(JsWord::UNDEFINED);
    }
    if handler.as_func_id().is_none() && handler.as_nat_id().is_none() {
        return Ok(JsWord::UNDEFINED);
    }
    let lobj = match vm.get_obj_prop_by_name(oid, KEY_XHR_LISTENERS) {
        Some(w) if w.as_obj_id().is_some() => w,
        _ => {
            let lo = vm.alloc_obj(None)?;
            vm.set_own_slot_name(recv, KEY_XHR_LISTENERS, lo)?;
            lo
        }
    };
    let Some(loid) = lobj.as_obj_id() else {
        return Ok(JsWord::UNDEFINED);
    };
    let arr_w = match vm.get_obj_prop_by_name(loid, &key) {
        Some(w) if w.as_arr_id().is_some() => w,
        _ => {
            let aw = vm.alloc_arr(Vec::new())?;
            vm.set_own_slot_name(lobj, &key, aw)?;
            aw
        }
    };
    if let Some(list) = arr_w.as_arr_id().and_then(|aid| vm.arrays.get_mut(aid as usize)) {
        if !list.contains(&handler) {
            list.push(handler);
        }
    }
    Ok(JsWord::UNDEFINED)
}

pub(super) fn fire_xhr_handler(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    prop: &str,
    event_type: &str,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let handler = vm
        .get_obj_prop_by_name(oid, prop)
        .filter(|h| h.as_func_id().is_some() || h.as_nat_id().is_some());
    let key = format!("\x01{}", event_type.to_ascii_lowercase());
    let extra = vm
        .get_obj_prop_by_name(oid, KEY_XHR_LISTENERS)
        .and_then(|w| w.as_obj_id())
        .and_then(|loid| vm.get_obj_prop_by_name(loid, &key))
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get(aid as usize))
        .cloned()
        .unwrap_or_default();
    if handler.is_none() && extra.is_empty() {
        return Ok(());
    }
    let ev = vm.alloc_obj(None)?;
    let ty = vm.alloc_str(event_type.to_string());
    vm.set_own_slot_name(ev, "type", ty)?;
    vm.set_own_slot_name(ev, "target", recv)?;
    if let Some(h) = handler {
        let _ = vm.call_word(h, recv, &[ev], doc.as_deref_mut())?;
    }
    for h in extra {
        let _ = vm.call_word(h, recv, &[ev], doc.as_deref_mut())?;
    }
    Ok(())
}

// =========================================================================
// WebSocket (Signal-2 egress-gated offline constructor)
// =========================================================================

