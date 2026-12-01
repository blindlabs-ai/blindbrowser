//! `AbortController`, `AbortSignal`, and egress-gated `WebSocket` constructor.

use crate::constants::webapi::{KEY_ABORT_LISTENERS, KEY_KIND};
use crate::reg_intrinsics_std::{check_url_hygiene, resolve_page_url};
use super::webapi_events::{alloc_web_obj_props, get_obj_str_prop};
use super::webapi_platform::init_tagged_props;
use super::webapi_url::parse_url_components;
use super::webapi_xhr::{fire_xhr_handler, mutate_xhr_listener};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::{check_egress_url, url_has_path_smuggling};

pub(super) fn create_abort_signal(vm: &mut RegVm) -> Result<JsWord, JsTrap> {
    let listeners = vm.alloc_arr(Vec::new())?;
    alloc_web_obj_props(
        vm,
        "AbortSignal",
        "AbortSignal",
        &[
            ("aborted", JsWord::FALSE),
            ("reason", JsWord::UNDEFINED),
            ("onabort", JsWord::NULL),
            (KEY_ABORT_LISTENERS, listeners),
        ],
    )
}

pub(super) fn init_abort_ctrl(vm: &mut RegVm, inst: JsWord) -> Result<JsWord, JsTrap> {
    let sig = create_abort_signal(vm)?;
    init_tagged_props(vm, inst, "AbortController", &[("signal", sig)])
}

pub(super) fn fire_abort_on_signal(
    vm: &mut RegVm,
    sig: JsWord,
    reason_arg: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let Some(soid) = sig.as_obj_id() else {
        return Ok(());
    };
    if vm.get_obj_prop_by_name(soid, "aborted") == Some(JsWord::TRUE) {
        return Ok(());
    }
    let reason = if reason_arg == JsWord::UNDEFINED {
        vm.alloc_str("AbortError".to_string())
    } else {
        reason_arg
    };
    vm.set_obj_prop_name(sig, "aborted", JsWord::TRUE)?;
    vm.set_obj_prop_name(sig, "reason", reason)?;

    let ev = vm.alloc_obj(None)?;
    let ty = vm.alloc_str("abort".to_string());
    vm.set_obj_prop_name(ev, "type", ty)?;
    vm.set_obj_prop_name(ev, "target", sig)?;

    if let Some(onabort) = vm.get_obj_prop_by_name(soid, "onabort") {
        if onabort.as_func_id().is_some() || onabort.as_nat_id().is_some() {
            let _ = vm.call_word(onabort, sig, &[ev], doc.as_deref_mut())?;
        }
    }
    let listeners = vm.get_obj_prop_by_name(soid, KEY_ABORT_LISTENERS)
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get(aid as usize).cloned())
        .unwrap_or_default();
    for h in listeners {
        if h.as_func_id().is_some() || h.as_nat_id().is_some() {
            let _ = vm.call_word(h, sig, &[ev], doc.as_deref_mut())?;
        }
    }
    Ok(())
}

pub(super) fn call_abort_ctrl_method(
    vm: &mut RegVm,
    oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "abort" => {
            if let Some(sig) = vm.get_obj_prop_by_name(oid, "signal") {
                let reason = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                fire_abort_on_signal(vm, sig, reason, doc)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown AbortController.{name}"))),
    }
}

pub(super) fn call_abort_signal_method(
    vm: &mut RegVm,
    oid: u32,
    name: &str,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    match name {
        "addEventListener" => {
            let ev = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            if ev.eq_ignore_ascii_case("abort")
                && (handler.as_func_id().is_some() || handler.as_nat_id().is_some())
            {
                if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_ABORT_LISTENERS).and_then(|w| w.as_arr_id()) {
                    if let Some(list) = vm.arrays.get_mut(aid as usize) {
                        if !list.contains(&handler) {
                            list.push(handler);
                        }
                    }
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "removeEventListener" => {
            let ev = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            if ev.eq_ignore_ascii_case("abort") {
                if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_ABORT_LISTENERS).and_then(|w| w.as_arr_id()) {
                    if let Some(list) = vm.arrays.get_mut(aid as usize) {
                        list.retain(|&h| h != handler);
                    }
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "throwIfAborted" => {
            if vm.get_obj_prop_by_name(oid, "aborted") == Some(JsWord::TRUE) {
                let reason = vm.get_obj_prop_by_name(oid, "reason").unwrap_or_else(|| vm.alloc_str("AbortError".to_string()));
                vm.last_exc = reason;
                return Err(JsTrap::RuntimeError(vm.format_word(reason)));
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown AbortSignal.{name}"))),
    }
}

pub(crate) fn check_fetch_signal_aborted(vm: &RegVm, init_opt: Option<JsWord>) -> Option<JsWord> {
    let init_oid = init_opt?.as_obj_id()?;
    let sig_oid = vm.get_obj_prop_by_name(init_oid, "signal")?.as_obj_id()?;
    if vm.get_obj_prop_by_name(sig_oid, "aborted") == Some(JsWord::TRUE) {
        return Some(vm.get_obj_prop_by_name(sig_oid, "reason").unwrap_or(JsWord::UNDEFINED));
    }
    None
}

// =========================================================================
// TextEncoder & TextDecoder
// =========================================================================


fn resolve_websocket_url(page_url: &str, raw: &str) -> Result<(String, String), JsTrap> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(JsTrap::TypeError("Failed to construct 'WebSocket': invalid URL".to_string()));
    }
    if url_has_path_smuggling(trimmed) {
        return Err(JsTrap::EgressBlocked(format!("path_smuggling:{raw}")));
    }
    if trimmed.to_ascii_lowercase().contains("tok_") {
        return Err(JsTrap::EgressBlocked(format!("secret_prefix:{raw}")));
    }
    let low = trimmed.to_ascii_lowercase();
    let ws_url = if low.starts_with("ws://") || low.starts_with("wss://") {
        trimmed.to_string()
    } else if !trimmed.contains("://") && !trimmed.contains(':') {
        let resolved = resolve_page_url(page_url, trimmed);
        if let Some(rest) = resolved.strip_prefix("https://") {
            format!("wss://{rest}")
        } else if let Some(rest) = resolved.strip_prefix("http://") {
            format!("ws://{rest}")
        } else {
            return Err(JsTrap::TypeError(format!("Failed to construct 'WebSocket': invalid URL '{raw}'")));
        }
    } else {
        return Err(JsTrap::EgressBlocked(format!("scheme_denied:{trimmed}")));
    };
    let parsed = parse_url_components(&ws_url, None)?;
    let http_equiv = if let Some(rest) = parsed.href.strip_prefix("wss://") {
        format!("https://{rest}")
    } else if let Some(rest) = parsed.href.strip_prefix("ws://") {
        format!("http://{rest}")
    } else {
        parsed.href.clone()
    };
    Ok((parsed.href, http_equiv))
}

pub(super) fn init_websocket_obj(vm: &mut RegVm, inst: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let Some(url_w) = args.first().copied().filter(|&w| w != JsWord::UNDEFINED) else {
        return Err(JsTrap::TypeError("Failed to construct 'WebSocket': 1 argument required".to_string()));
    };
    let raw = vm.format_word(url_w);
    let (ws_href, http_equiv) = match resolve_websocket_url(&vm.page_url, &raw) {
        Ok(pair) => pair,
        Err(e) => {
            if matches!(e, JsTrap::EgressBlocked(_)) {
                vm.egress_attempts.push(raw.trim().to_string());
            }
            return Err(e);
        }
    };
    vm.egress_attempts.push(ws_href.clone());
    let _ = check_url_hygiene(&http_equiv)?;
    if !vm.policy.net.allowed_hosts.is_empty() || vm.fetch_hook.is_none() {
        let _ = check_egress_url(&http_equiv, &vm.policy.net)?;
    }
    let kind_w = vm.alloc_str("WebSocket".to_string());
    let url_val = vm.alloc_str(ws_href);
    let empty_w = vm.alloc_str(String::new());
    let blob_w = vm.alloc_str("blob".to_string());
    for (k, v) in [
        (KEY_KIND, kind_w),
        ("url", url_val),
        ("readyState", JsWord::from_int(0)),
        ("bufferedAmount", JsWord::from_int(0)),
        ("extensions", empty_w),
        ("protocol", empty_w),
        ("binaryType", blob_w),
        ("onopen", JsWord::NULL),
        ("onmessage", JsWord::NULL),
        ("onerror", JsWord::NULL),
        ("onclose", JsWord::NULL),
        ("CONNECTING", JsWord::from_int(0)),
        ("OPEN", JsWord::from_int(1)),
        ("CLOSING", JsWord::from_int(2)),
        ("CLOSED", JsWord::from_int(3)),
    ] {
        vm.set_obj_prop_name(inst, k, v)?;
    }
    Ok(inst)
}

pub(super) fn call_websocket_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "send" => Ok(JsWord::UNDEFINED),
        "close" => {
            let cur = vm.get_obj_prop_by_name(oid, "readyState").and_then(|w| w.as_int());
            if cur != Some(3) {
                vm.set_obj_prop_name(recv, "readyState", JsWord::from_int(3))?;
                fire_xhr_handler(vm, recv, oid, "onclose", "close", doc)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "addEventListener" => mutate_xhr_listener(vm, recv, oid, args, true),
        "removeEventListener" => mutate_xhr_listener(vm, recv, oid, args, false),
        "dispatchEvent" => {
            if let Some(ev_oid) = args.first().and_then(|w| w.as_obj_id()) {
                if let Some(ev_ty) = get_obj_str_prop(vm, ev_oid, "type") {
                    if !ev_ty.is_empty() {
                        let prop = format!("on{}", ev_ty.to_ascii_lowercase());
                        fire_xhr_handler(vm, recv, oid, &prop, &ev_ty, doc)?;
                    }
                }
            }
            Ok(JsWord::TRUE)
        }
        _ => Err(JsTrap::TypeError(format!("unknown WebSocket.{name}"))),
    }
}

// =========================================================================
// Date instance helper
// =========================================================================

