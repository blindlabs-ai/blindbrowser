//! `AbortController` and `AbortSignal`.

use crate::constants::webapi::{KEY_ABORT_LISTENERS, KEY_KIND};
use super::webapi_events::{alloc_web_obj_props, get_ev_slot, get_obj_str_prop, set_ev_slot};
use super::webapi_platform::init_tagged_props;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

const KEY_ABORT_FOLLOWERS: &str = "\x01abort_followers";
const KEY_SIG_EXTRA_LISTENERS: &str = "\x01sig_extra_listeners";
pub(super) const KEY_SIG_ABORTED: &str = "\x01aborted";
pub(super) const KEY_SIG_REASON: &str = "\x01reason";
pub(super) const KEY_SIG_ONABORT: &str = "\x01onabort";
pub(super) const KEY_CTRL_SIGNAL: &str = "\x01signal";
pub(super) const KEY_REQ_SIGNAL: &str = "\x01req_signal";

pub(super) fn get_abort_signal_slot(vm: &RegVm, oid: u32, prop: &str) -> Option<JsWord> {
    let key = match prop {
        "aborted" => KEY_SIG_ABORTED,
        "reason" => KEY_SIG_REASON,
        "onabort" => KEY_SIG_ONABORT,
        _ => return None,
    };
    vm.get_obj_prop_by_name(oid, key)
        .or_else(|| vm.get_obj_prop_by_name(oid, prop))
}

pub(super) fn set_abort_signal_slot(
    vm: &mut RegVm,
    recv: JsWord,
    prop: &str,
    val: JsWord,
) -> Result<bool, JsTrap> {
    let key = match prop {
        "onabort" => KEY_SIG_ONABORT,
        _ => return Ok(false),
    };
    vm.set_own_slot_name(recv, key, val)?;
    Ok(true)
}

fn is_callable(w: JsWord) -> bool {
    w.as_func_id().is_some() || w.as_nat_id().is_some()
}

pub(super) fn create_abort_signal(vm: &mut RegVm) -> Result<JsWord, JsTrap> {
    let listeners = vm.alloc_arr(Vec::new())?;
    alloc_web_obj_props(
        vm,
        "AbortSignal",
        "AbortSignal",
        &[
            (KEY_SIG_ABORTED, JsWord::FALSE),
            (KEY_SIG_REASON, JsWord::UNDEFINED),
            (KEY_SIG_ONABORT, JsWord::NULL),
            (KEY_ABORT_LISTENERS, listeners),
        ],
    )
}

pub(super) fn follow_abort_signal(vm: &mut RegVm, src: JsWord) -> Result<JsWord, JsTrap> {
    let sig = create_abort_signal(vm)?;
    let Some(soid) = src.as_obj_id() else {
        return Ok(sig);
    };
    if get_abort_signal_slot(vm, soid, "aborted") == Some(JsWord::TRUE) {
        let reason = get_abort_signal_slot(vm, soid, "reason")
            .unwrap_or_else(|| vm.alloc_str("AbortError".to_string()));
        vm.set_own_slot_name(sig, KEY_SIG_ABORTED, JsWord::TRUE)?;
        vm.set_own_slot_name(sig, KEY_SIG_REASON, reason)?;
        return Ok(sig);
    }
    let aid = match vm
        .get_obj_prop_by_name(soid, KEY_ABORT_FOLLOWERS)
        .and_then(|w| w.as_arr_id())
    {
        Some(aid) => aid,
        None => {
            let arr = vm.alloc_arr(Vec::new())?;
            vm.set_own_slot_name(src, KEY_ABORT_FOLLOWERS, arr)?;
            arr.as_arr_id()
                .ok_or_else(|| JsTrap::RuntimeError("abort followers alloc".to_string()))?
        }
    };
    if let Some(list) = vm.arrays.get_mut(aid as usize) {
        if !list.contains(&sig) {
            list.push(sig);
        }
    }
    Ok(sig)
}

pub(super) fn init_abort_ctrl(vm: &mut RegVm, inst: JsWord) -> Result<JsWord, JsTrap> {
    let sig = create_abort_signal(vm)?;
    init_tagged_props(vm, inst, "AbortController", &[(KEY_CTRL_SIGNAL, sig)])
}

fn fire_abort_listeners(
    vm: &mut RegVm,
    sig: JsWord,
    soid: u32,
    ev: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    if let Some(onabort) = get_abort_signal_slot(vm, soid, "onabort").filter(|&w| is_callable(w)) {
        let _ = vm.call_word(onabort, sig, &[ev], doc.as_deref_mut())?;
    }
    let listeners = vm
        .get_obj_prop_by_name(soid, KEY_ABORT_LISTENERS)
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get(aid as usize).cloned())
        .unwrap_or_default();
    for h in listeners {
        if is_callable(h) {
            let _ = vm.call_word(h, sig, &[ev], doc.as_deref_mut())?;
        }
    }
    Ok(())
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
    if get_abort_signal_slot(vm, soid, "aborted") == Some(JsWord::TRUE) {
        return Ok(());
    }
    let reason = if reason_arg == JsWord::UNDEFINED {
        vm.alloc_str("AbortError".to_string())
    } else {
        reason_arg
    };
    vm.set_own_slot_name(sig, KEY_SIG_ABORTED, JsWord::TRUE)?;
    vm.set_own_slot_name(sig, KEY_SIG_REASON, reason)?;

    let ev = vm.alloc_obj(None)?;
    let ty = vm.alloc_str("abort".to_string());
    vm.set_own_slot_name(ev, "type", ty)?;
    vm.set_own_slot_name(ev, "target", sig)?;

    fire_abort_listeners(vm, sig, soid, ev, doc.as_deref_mut())?;
    let followers = vm
        .get_obj_prop_by_name(soid, KEY_ABORT_FOLLOWERS)
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get(aid as usize).cloned())
        .unwrap_or_default();
    for dep in followers {
        fire_abort_on_signal(vm, dep, reason, doc.as_deref_mut())?;
    }
    Ok(())
}

/// Implements `AbortSignal.abort(reason?)`, `AbortSignal.timeout(ms)`, and `AbortSignal.any(signals)`.
pub(super) fn call_abort_signal_static(
    vm: &mut RegVm,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "abort" => {
            let reason = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let sig = create_abort_signal(vm)?;
            fire_abort_on_signal(vm, sig, reason, doc)?;
            Ok(sig)
        }
        "timeout" => {
            let Some(&ms_w) = args.first() else {
                return Err(JsTrap::TypeError(
                    "Failed to execute 'timeout' on 'AbortSignal': 1 argument required".to_string(),
                ));
            };
            let ms = vm.to_num(ms_w);
            if !ms.is_finite() || ms < 0.0 {
                return Err(JsTrap::TypeError(
                    "AbortSignal.timeout: milliseconds out of range".to_string(),
                ));
            }
            create_abort_signal(vm)
        }
        "any" => {
            let Some(&arr_w) = args.first() else {
                return Err(JsTrap::TypeError(
                    "Failed to execute 'any' on 'AbortSignal': 1 argument required".to_string(),
                ));
            };
            let Some(aid) = arr_w.as_arr_id() else {
                return Err(JsTrap::TypeError(
                    "AbortSignal.any: argument must be an iterable of AbortSignal".to_string(),
                ));
            };
            let items = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
            let out = create_abort_signal(vm)?;
            for item in &items {
                let Some(soid) = item.as_obj_id() else {
                    return Err(JsTrap::TypeError(
                        "AbortSignal.any: element is not an AbortSignal".to_string(),
                    ));
                };
                if get_obj_str_prop(vm, soid, KEY_KIND).as_deref() != Some("AbortSignal") {
                    return Err(JsTrap::TypeError(
                        "AbortSignal.any: element is not an AbortSignal".to_string(),
                    ));
                }
            }
            for item in items {
                let Some(soid) = item.as_obj_id() else { continue };
                if get_abort_signal_slot(vm, soid, "aborted") == Some(JsWord::TRUE) {
                    let reason = get_abort_signal_slot(vm, soid, "reason")
                        .unwrap_or(JsWord::UNDEFINED);
                    fire_abort_on_signal(vm, out, reason, doc.as_deref_mut())?;
                    return Ok(out);
                }
                let f_aid = match vm
                    .get_obj_prop_by_name(soid, KEY_ABORT_FOLLOWERS)
                    .and_then(|w| w.as_arr_id())
                {
                    Some(a) => a,
                    None => {
                        let arr = vm.alloc_arr(Vec::new())?;
                        vm.set_own_slot_name(item, KEY_ABORT_FOLLOWERS, arr)?;
                        arr.as_arr_id().unwrap_or(0)
                    }
                };
                if let Some(list) = vm.arrays.get_mut(f_aid as usize) {
                    if !list.contains(&out) {
                        list.push(out);
                    }
                }
            }
            Ok(out)
        }
        _ => Err(JsTrap::TypeError(format!("unknown AbortSignal.{name}"))),
    }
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
            if let Some(sig) = vm
                .get_obj_prop_by_name(oid, KEY_CTRL_SIGNAL)
                .or_else(|| vm.get_obj_prop_by_name(oid, "signal"))
            {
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
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "addEventListener" => {
            let ev_ty = args
                .first()
                .map(|&w| vm.format_word(w))
                .unwrap_or_default()
                .to_ascii_lowercase();
            let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            if is_callable(handler) {
                if ev_ty == "abort" {
                    if let Some(aid) = vm
                        .get_obj_prop_by_name(oid, KEY_ABORT_LISTENERS)
                        .and_then(|w| w.as_arr_id())
                    {
                        if let Some(list) = vm.arrays.get_mut(aid as usize) {
                            if !list.contains(&handler) {
                                list.push(handler);
                            }
                        }
                    }
                } else if !ev_ty.is_empty() {
                    let aid = match vm
                        .get_obj_prop_by_name(oid, KEY_SIG_EXTRA_LISTENERS)
                        .and_then(|w| w.as_arr_id())
                    {
                        Some(aid) => aid,
                        None => {
                            let arr = vm.alloc_arr(Vec::new())?;
                            vm.set_own_slot_name(recv, KEY_SIG_EXTRA_LISTENERS, arr)?;
                            arr.as_arr_id().ok_or_else(|| {
                                JsTrap::RuntimeError("signal listeners alloc".to_string())
                            })?
                        }
                    };
                    let tw = vm.alloc_str(ev_ty);
                    let pair = vm.alloc_arr(vec![tw, handler])?;
                    if let Some(list) = vm.arrays.get_mut(aid as usize) {
                        list.push(pair);
                    }
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "removeEventListener" => {
            let ev_ty = args
                .first()
                .map(|&w| vm.format_word(w))
                .unwrap_or_default()
                .to_ascii_lowercase();
            let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            if ev_ty == "abort" {
                if let Some(aid) = vm
                    .get_obj_prop_by_name(oid, KEY_ABORT_LISTENERS)
                    .and_then(|w| w.as_arr_id())
                {
                    if let Some(list) = vm.arrays.get_mut(aid as usize) {
                        list.retain(|&h| h != handler);
                    }
                }
            } else if let Some(aid) = vm
                .get_obj_prop_by_name(oid, KEY_SIG_EXTRA_LISTENERS)
                .and_then(|w| w.as_arr_id())
            {
                let rows = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
                let mut kept = Vec::with_capacity(rows.len());
                for r in rows {
                    let hit = r
                        .as_arr_id()
                        .and_then(|p| vm.arrays.get(p as usize))
                        .is_some_and(|items| {
                            items.first().is_some_and(|&w| vm.format_word(w) == ev_ty)
                                && items.get(1).copied() == Some(handler)
                        });
                    if !hit {
                        kept.push(r);
                    }
                }
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    *arr = kept;
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "dispatchEvent" => {
            let ev = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let ev_ty = if let Some(eoid) = ev.as_obj_id() {
                if get_obj_str_prop(vm, eoid, KEY_KIND).as_deref() == Some("Event") {
                    let _ = set_ev_slot(vm, ev, "target", recv);
                    let _ = set_ev_slot(vm, ev, "currentTarget", recv);
                } else {
                    let _ = vm.set_own_slot_name(ev, "target", recv);
                    let _ = vm.set_own_slot_name(ev, "currentTarget", recv);
                }
                get_ev_slot(vm, eoid, "type")
                    .map(|w| vm.format_word(w))
                    .unwrap_or_default()
            } else {
                vm.format_word(ev)
            }
            .to_ascii_lowercase();
            if ev_ty == "abort" {
                fire_abort_listeners(vm, recv, oid, ev, doc)?;
            } else if !ev_ty.is_empty() {
                let rows = vm
                    .get_obj_prop_by_name(oid, KEY_SIG_EXTRA_LISTENERS)
                    .and_then(|w| w.as_arr_id())
                    .and_then(|aid| vm.arrays.get(aid as usize).cloned())
                    .unwrap_or_default();
                for r in rows {
                    let cb = r.as_arr_id().and_then(|p| vm.arrays.get(p as usize)).and_then(|it| {
                        let same = it.first().is_some_and(|&w| vm.format_word(w) == ev_ty);
                        same.then(|| it.get(1).copied()).flatten()
                    });
                    if let Some(h) = cb.filter(|&w| is_callable(w)) {
                        let _ = vm.call_word(h, recv, &[ev], doc.as_deref_mut())?;
                    }
                }
            }
            let canceled = ev
                .as_obj_id()
                .and_then(|eoid| get_ev_slot(vm, eoid, "defaultPrevented"))
                .is_some_and(|w| vm.is_truthy(w));
            Ok(JsWord::from_bool(!canceled))
        }
        "throwIfAborted" => {
            if get_abort_signal_slot(vm, oid, "aborted") == Some(JsWord::TRUE) {
                let reason = get_abort_signal_slot(vm, oid, "reason")
                    .unwrap_or_else(|| vm.alloc_str("AbortError".to_string()));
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
    let sig_oid = vm
        .get_obj_prop_by_name(init_oid, KEY_REQ_SIGNAL)
        .or_else(|| vm.get_obj_prop_by_name(init_oid, "signal"))?
        .as_obj_id()?;
    if get_abort_signal_slot(vm, sig_oid, "aborted") == Some(JsWord::TRUE) {
        return Some(get_abort_signal_slot(vm, sig_oid, "reason").unwrap_or(JsWord::UNDEFINED));
    }
    None
}

