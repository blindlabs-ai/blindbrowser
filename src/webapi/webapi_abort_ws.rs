//! `AbortController` and `AbortSignal`.

use crate::constants::webapi::KEY_ABORT_LISTENERS;
use super::webapi_events::alloc_web_obj_props;
use super::webapi_platform::init_tagged_props;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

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

