//! WHATWG `ReadableStream`, controller, reader, and `TransformStream` stubs.

use crate::constants::webapi::{KEY_KIND, KEY_RS_CLOSED, KEY_RS_CTRL, KEY_RS_ERRORED, KEY_RS_ERR_VAL, KEY_RS_QUEUE, KEY_RS_STREAM};
use super::webapi_events::{alloc_web_obj, class_id_by_name};
use super::webapi_platform::set_obj_props;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

pub(super) fn init_rs_state(vm: &mut RegVm, inst: JsWord, items: Vec<JsWord>) -> Result<JsWord, JsTrap> {
    let kw = vm.alloc_str("ReadableStream".to_string());
    let q = vm.alloc_arr(items)?;
    let ctrl = alloc_web_obj(vm, "ReadableStreamDefaultController", "ReadableStreamDefaultController")?;
    vm.set_obj_prop_name(ctrl, KEY_RS_STREAM, inst)?;
    vm.set_obj_prop_name(ctrl, "desiredSize", JsWord::from_int(1))?;
    for (k, v) in [
        (KEY_KIND, kw),
        (KEY_RS_QUEUE, q),
        (KEY_RS_CLOSED, JsWord::FALSE),
        (KEY_RS_ERRORED, JsWord::FALSE),
        (KEY_RS_ERR_VAL, JsWord::UNDEFINED),
        (KEY_RS_CTRL, ctrl),
        ("locked", JsWord::FALSE),
    ] {
        vm.set_obj_prop_name(inst, k, v)?;
    }
    Ok(ctrl)
}

pub(super) fn init_readable_stream(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let ctrl = init_rs_state(vm, inst, Vec::new())?;
    if let Some(&src) = args.first() {
        if let Some(src_oid) = src.as_obj_id() {
            if let Some(start_fn) = vm.get_obj_prop_by_name(src_oid, "start") {
                if start_fn.as_func_id().is_some() || start_fn.as_nat_id().is_some() {
                    let _ = vm.call_word(start_fn, src, &[ctrl], doc.as_deref_mut())?;
                }
            }
        }
    }
    Ok(inst)
}

pub(super) fn call_readable_stream_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "getReader" => {
            if vm.get_obj_prop_by_name(oid, "locked").is_some_and(|w| vm.is_truthy(w)) {
                return Err(JsTrap::TypeError("ReadableStream is locked".to_string()));
            }
            vm.set_obj_prop_name(recv, "locked", JsWord::TRUE)?;
            let reader = alloc_web_obj(vm, "ReadableStreamDefaultReader", "ReadableStreamDefaultReader")?;
            let closed = vm.make_resolved_promise(JsWord::UNDEFINED)?;
            vm.set_obj_prop_name(reader, KEY_RS_STREAM, recv)?;
            vm.set_obj_prop_name(reader, "closed", closed)?;
            Ok(reader)
        }
        "cancel" => {
            vm.set_obj_prop_name(recv, KEY_RS_CLOSED, JsWord::TRUE)?;
            vm.make_resolved_promise(args.first().copied().unwrap_or(JsWord::UNDEFINED))
        }
        "pipeThrough" => {
            let readable = args
                .first()
                .and_then(|w| w.as_obj_id())
                .and_then(|toid| vm.get_obj_prop_by_name(toid, "readable"));
            Ok(readable.unwrap_or(recv))
        }
        "pipeTo" => vm.make_resolved_promise(JsWord::UNDEFINED),
        "tee" => {
            let items = vm
                .get_obj_prop_by_name(oid, KEY_RS_QUEUE)
                .and_then(|w| w.as_arr_id())
                .and_then(|aid| vm.arrays.get(aid as usize).cloned())
                .unwrap_or_default();
            let closed = vm
                .get_obj_prop_by_name(oid, KEY_RS_CLOSED)
                .unwrap_or(JsWord::FALSE);
            let cid = class_id_by_name(vm, "ReadableStream");
            let s1 = vm.alloc_obj(cid)?;
            let _ = init_rs_state(vm, s1, items.clone())?;
            vm.set_obj_prop_name(s1, KEY_RS_CLOSED, closed)?;
            let s2 = vm.alloc_obj(cid)?;
            let _ = init_rs_state(vm, s2, items)?;
            vm.set_obj_prop_name(s2, KEY_RS_CLOSED, closed)?;
            vm.set_obj_prop_name(recv, "locked", JsWord::TRUE)?;
            vm.alloc_arr(vec![s1, s2])
        }
        _ => Err(JsTrap::TypeError(format!("unknown ReadableStream.{name}"))),
    }
}

pub(super) fn call_rs_controller_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(stream_w) = vm.get_obj_prop_by_name(oid, KEY_RS_STREAM) else {
        return Ok(JsWord::UNDEFINED);
    };
    let Some(soid) = stream_w.as_obj_id() else {
        return Ok(JsWord::UNDEFINED);
    };
    match name {
        "enqueue" => {
            let chunk = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if let Some(aid) = vm.get_obj_prop_by_name(soid, KEY_RS_QUEUE).and_then(|w| w.as_arr_id()) {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    arr.push(chunk);
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "close" | "terminate" => {
            vm.set_obj_prop_name(stream_w, KEY_RS_CLOSED, JsWord::TRUE)?;
            vm.set_obj_prop_name(recv, "desiredSize", JsWord::from_int(0))?;
            Ok(JsWord::UNDEFINED)
        }
        "error" => {
            let err_val = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            vm.set_obj_prop_name(stream_w, KEY_RS_ERRORED, JsWord::TRUE)?;
            vm.set_obj_prop_name(stream_w, KEY_RS_ERR_VAL, err_val)?;
            vm.set_obj_prop_name(recv, "desiredSize", JsWord::NULL)?;
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown ReadableStreamDefaultController.{name}"))),
    }
}

pub(super) fn call_rs_reader_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(stream_w) = vm.get_obj_prop_by_name(oid, KEY_RS_STREAM) else {
        return Ok(JsWord::UNDEFINED);
    };
    let Some(soid) = stream_w.as_obj_id() else {
        return Ok(JsWord::UNDEFINED);
    };
    match name {
        "read" => {
            if vm.get_obj_prop_by_name(soid, KEY_RS_ERRORED).is_some_and(|w| vm.is_truthy(w)) {
                let reason = vm.get_obj_prop_by_name(soid, KEY_RS_ERR_VAL).unwrap_or(JsWord::UNDEFINED);
                return vm.make_rejected_promise(reason);
            }
            let next = vm
                .get_obj_prop_by_name(soid, KEY_RS_QUEUE)
                .and_then(|w| w.as_arr_id())
                .and_then(|aid| vm.arrays.get_mut(aid as usize))
                .and_then(|arr| if arr.is_empty() { None } else { Some(arr.remove(0)) });
            let res = vm.alloc_obj(None)?;
            match next {
                Some(val) => {
                    vm.set_obj_prop_name(res, "value", val)?;
                    vm.set_obj_prop_name(res, "done", JsWord::FALSE)?;
                }
                None => {
                    vm.set_obj_prop_name(res, "value", JsWord::UNDEFINED)?;
                    vm.set_obj_prop_name(res, "done", JsWord::TRUE)?;
                }
            }
            vm.make_resolved_promise(res)
        }
        "releaseLock" => {
            vm.set_obj_prop_name(stream_w, "locked", JsWord::FALSE)?;
            Ok(JsWord::UNDEFINED)
        }
        "cancel" => {
            vm.set_obj_prop_name(stream_w, KEY_RS_CLOSED, JsWord::TRUE)?;
            vm.set_obj_prop_name(stream_w, "locked", JsWord::FALSE)?;
            vm.make_resolved_promise(args.first().copied().unwrap_or(JsWord::UNDEFINED))
        }
        _ => Err(JsTrap::TypeError(format!("unknown ReadableStreamDefaultReader.{name}"))),
    }
}


pub(super) fn init_transform_stream(
    vm: &mut RegVm,
    inst: JsWord,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let readable = alloc_web_obj(vm, "ReadableStream", "ReadableStream")?;
    let _ = init_rs_state(vm, readable, Vec::new())?;
    let writable = vm.alloc_obj(None)?;
    set_obj_props(vm, writable, &[("locked", JsWord::FALSE)])?;
    set_obj_props(vm, inst, &[("readable", readable), ("writable", writable)])
}

// =========================================================================
// Async Fetch Airlock, Response, History, TrustedTypes, Observers & EventLoop Hooks
// =========================================================================

