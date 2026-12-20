//! WHATWG `ReadableStream`, controller, and reader.

use super::webapi_events::alloc_web_obj;
use super::webapi_events::class_id_by_name;
use super::webapi_streams::{abort_ws, close_ws, write_chunk_to_ws};
use crate::constants::webapi::{
    KEY_KIND, KEY_RS_CLOSED, KEY_RS_CTRL, KEY_RS_ERRORED, KEY_RS_ERR_VAL, KEY_RS_QUEUE,
    KEY_RS_STREAM,
};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

pub(super) const KEY_RS_PENDING_READS: &str = "\x01rs_pending_reads";
pub(super) const KEY_RS_PIPE_DEST: &str = "\x01rs_pipe_dest";
pub(super) const KEY_RS_PIPE_PREVENT_CLOSE: &str = "\x01rs_pipe_prevent_close";
pub(super) const KEY_RS_PIPE_PROM: &str = "\x01rs_pipe_prom";
pub(super) const KEY_RS_READER_CLOSED: &str = "\x01rs_reader_closed";

/// Allocates a standard `{ value, done }` iterator result object.
pub(crate) fn alloc_iter_result(
    vm: &mut RegVm,
    val: JsWord,
    done: bool,
) -> Result<JsWord, JsTrap> {
    let res = vm.alloc_obj(None)?;
    vm.set_own_slot_name(res, "value", val)?;
    vm.set_own_slot_name(res, "done", JsWord::from_bool(done))?;
    Ok(res)
}

fn push_pending_read(vm: &mut RegVm, stream_w: JsWord, soid: u32, pid: u32) -> Result<(), JsTrap> {
    let pw = JsWord::from_prom_id(pid);
    if let Some(aid) = vm
        .get_obj_prop_by_name(soid, KEY_RS_PENDING_READS)
        .and_then(|w| w.as_arr_id())
    {
        if let Some(arr) = vm.arrays.get_mut(aid as usize) {
            arr.push(pw);
            return Ok(());
        }
    }
    let arr = vm.alloc_arr(vec![pw])?;
    vm.set_own_slot_name(stream_w, KEY_RS_PENDING_READS, arr)
}

fn pop_pending_read(vm: &mut RegVm, soid: u32) -> Option<u32> {
    vm.get_obj_prop_by_name(soid, KEY_RS_PENDING_READS)
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get_mut(aid as usize))
        .and_then(|arr| if arr.is_empty() { None } else { Some(arr.remove(0)) })
        .and_then(|w| w.as_prom_id())
}

fn drain_pending_reads(vm: &mut RegVm, soid: u32) -> Vec<u32> {
    let Some(aid) = vm
        .get_obj_prop_by_name(soid, KEY_RS_PENDING_READS)
        .and_then(|w| w.as_arr_id())
    else {
        return Vec::new();
    };
    let Some(arr) = vm.arrays.get_mut(aid as usize) else {
        return Vec::new();
    };
    std::mem::take(arr)
        .into_iter()
        .filter_map(|w| w.as_prom_id())
        .collect()
}

pub(super) fn deliver_rs_chunk(
    vm: &mut RegVm,
    soid: u32,
    chunk: JsWord,
    doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    if vm.get_obj_prop_by_name(soid, KEY_RS_CLOSED) == Some(JsWord::TRUE)
        || vm.get_obj_prop_by_name(soid, KEY_RS_ERRORED) == Some(JsWord::TRUE)
    {
        return Ok(());
    }
    if let Some(dest) = vm
        .get_obj_prop_by_name(soid, KEY_RS_PIPE_DEST)
        .filter(|w| w.as_obj_id().is_some())
    {
        return write_chunk_to_ws(vm, dest, chunk, doc);
    }
    if let Some(pid) = pop_pending_read(vm, soid) {
        vm.pin_prom(pid);
        let res = alloc_iter_result(vm, chunk, false)
            .and_then(|obj| vm.settle_promise(pid, false, obj));
        vm.unpin_prom(pid);
        return res;
    }
    if let Some(aid) = vm
        .get_obj_prop_by_name(soid, KEY_RS_QUEUE)
        .and_then(|w| w.as_arr_id())
    {
        if let Some(arr) = vm.arrays.get_mut(aid as usize) {
            arr.push(chunk);
        }
    }
    Ok(())
}

pub(super) fn close_rs_stream(
    vm: &mut RegVm,
    stream_w: JsWord,
    soid: u32,
    doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    if vm.get_obj_prop_by_name(soid, KEY_RS_CLOSED) == Some(JsWord::TRUE) {
        return Ok(());
    }
    vm.set_own_slot_name(stream_w, KEY_RS_CLOSED, JsWord::TRUE)?;
    let dest = vm
        .get_obj_prop_by_name(soid, KEY_RS_PIPE_DEST)
        .filter(|w| w.as_obj_id().is_some());
    let pipe_pid = vm
        .get_obj_prop_by_name(soid, KEY_RS_PIPE_PROM)
        .and_then(|w| w.as_prom_id());
    if let Some(dest_w) = dest {
        if let Some(pid) = pipe_pid {
            vm.pin_prom(pid);
        }
        let prep_res = (|| -> Result<bool, JsTrap> {
            let prevent_close =
                vm.get_obj_prop_by_name(soid, KEY_RS_PIPE_PREVENT_CLOSE) == Some(JsWord::TRUE);
            vm.set_own_slot_name(stream_w, KEY_RS_PIPE_DEST, JsWord::UNDEFINED)?;
            vm.set_own_slot_name(stream_w, KEY_RS_PIPE_PROM, JsWord::UNDEFINED)?;
            vm.set_own_slot_name(stream_w, "locked", JsWord::FALSE)?;
            Ok(prevent_close)
        })();
        let prevent_close = match prep_res {
            Ok(v) => v,
            Err(e) => {
                if let Some(pid) = pipe_pid {
                    vm.unpin_prom(pid);
                }
                return Err(e);
            }
        };
        let close_res = if prevent_close {
            Ok(())
        } else {
            close_ws(vm, dest_w, doc)
        };
        let unlock_res = vm.set_own_slot_name(dest_w, "locked", JsWord::FALSE);
        let settle_res = if let Some(pid) = pipe_pid {
            let r = match &close_res {
                Ok(()) => vm.settle_promise(pid, false, JsWord::UNDEFINED),
                Err(trap) => {
                    let ew = vm.alloc_str(format!("{trap:?}"));
                    vm.settle_promise(pid, true, ew)
                }
            };
            vm.unpin_prom(pid);
            r
        } else {
            Ok(())
        };
        unlock_res?;
        settle_res?;
        close_res?;
    }
    let pending = drain_pending_reads(vm, soid);
    for &pid in &pending {
        vm.pin_prom(pid);
    }
    let mut drain_res = Ok(());
    for &pid in &pending {
        if drain_res.is_ok() {
            drain_res = alloc_iter_result(vm, JsWord::UNDEFINED, true)
                .and_then(|res| vm.settle_promise(pid, false, res));
        }
        vm.unpin_prom(pid);
    }
    drain_res?;
    if let Some(pid) = vm
        .get_obj_prop_by_name(soid, KEY_RS_READER_CLOSED)
        .and_then(|w| w.as_prom_id())
    {
        vm.settle_promise(pid, false, JsWord::UNDEFINED)?;
    }
    Ok(())
}

pub(super) fn error_rs_stream(
    vm: &mut RegVm,
    stream_w: JsWord,
    soid: u32,
    reason: JsWord,
    doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    vm.set_own_slot_name(stream_w, KEY_RS_ERRORED, JsWord::TRUE)?;
    vm.set_own_slot_name(stream_w, KEY_RS_ERR_VAL, reason)?;
    let dest = vm
        .get_obj_prop_by_name(soid, KEY_RS_PIPE_DEST)
        .filter(|w| w.as_obj_id().is_some());
    let pipe_pid = vm
        .get_obj_prop_by_name(soid, KEY_RS_PIPE_PROM)
        .and_then(|w| w.as_prom_id());
    if let Some(dest_w) = dest {
        if let Some(pid) = pipe_pid {
            vm.pin_prom(pid);
        }
        let prep_res = (|| -> Result<(), JsTrap> {
            vm.set_own_slot_name(stream_w, KEY_RS_PIPE_DEST, JsWord::UNDEFINED)?;
            vm.set_own_slot_name(stream_w, KEY_RS_PIPE_PROM, JsWord::UNDEFINED)?;
            vm.set_own_slot_name(stream_w, "locked", JsWord::FALSE)
        })();
        if let Err(e) = prep_res {
            if let Some(pid) = pipe_pid {
                vm.unpin_prom(pid);
            }
            return Err(e);
        }
        let abort_res = abort_ws(vm, dest_w, reason, doc);
        let unlock_res = vm.set_own_slot_name(dest_w, "locked", JsWord::FALSE);
        let settle_res = if let Some(pid) = pipe_pid {
            let r = vm.settle_promise(pid, true, reason);
            vm.unpin_prom(pid);
            r
        } else {
            Ok(())
        };
        unlock_res?;
        settle_res?;
        abort_res?;
    }
    let pending = drain_pending_reads(vm, soid);
    for &pid in &pending {
        vm.pin_prom(pid);
    }
    let mut drain_res = Ok(());
    for &pid in &pending {
        if drain_res.is_ok() {
            drain_res = vm.settle_promise(pid, true, reason);
        }
        vm.unpin_prom(pid);
    }
    drain_res?;
    if let Some(pid) = vm
        .get_obj_prop_by_name(soid, KEY_RS_READER_CLOSED)
        .and_then(|w| w.as_prom_id())
    {
        vm.settle_promise(pid, true, reason)?;
    }
    Ok(())
}

pub(super) fn init_rs_state(vm: &mut RegVm, inst: JsWord, items: Vec<JsWord>) -> Result<JsWord, JsTrap> {
    let kw = vm.alloc_str("ReadableStream".to_string());
    let q = vm.alloc_arr(items)?;
    let ctrl = alloc_web_obj(vm, "ReadableStreamDefaultController", "ReadableStreamDefaultController")?;
    vm.set_own_slot_name(ctrl, KEY_RS_STREAM, inst)?;
    vm.set_own_slot_name(ctrl, "desiredSize", JsWord::from_int(1))?;
    for (k, v) in [
        (KEY_KIND, kw),
        (KEY_RS_QUEUE, q),
        (KEY_RS_CLOSED, JsWord::FALSE),
        (KEY_RS_ERRORED, JsWord::FALSE),
        (KEY_RS_ERR_VAL, JsWord::UNDEFINED),
        (KEY_RS_CTRL, ctrl),
        ("locked", JsWord::FALSE),
    ] {
        vm.set_own_slot_name(inst, k, v)?;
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
            vm.set_own_slot_name(recv, "locked", JsWord::TRUE)?;
            let reader =
                alloc_web_obj(vm, "ReadableStreamDefaultReader", "ReadableStreamDefaultReader")?;
            let closed = if vm.get_obj_prop_by_name(oid, KEY_RS_ERRORED) == Some(JsWord::TRUE) {
                let reason = vm
                    .get_obj_prop_by_name(oid, KEY_RS_ERR_VAL)
                    .unwrap_or(JsWord::UNDEFINED);
                vm.make_rejected_promise(reason)?
            } else if vm.get_obj_prop_by_name(oid, KEY_RS_CLOSED) == Some(JsWord::TRUE) {
                vm.make_resolved_promise(JsWord::UNDEFINED)?
            } else if let Some(existing) = vm
                .get_obj_prop_by_name(oid, KEY_RS_READER_CLOSED)
                .filter(|w| w.as_prom_id().is_some())
            {
                existing
            } else {
                let pid = vm.make_pending_promise()?;
                let pw = JsWord::from_prom_id(pid);
                vm.set_own_slot_name(recv, KEY_RS_READER_CLOSED, pw)?;
                pw
            };
            vm.set_own_slot_name(reader, KEY_RS_STREAM, recv)?;
            vm.set_own_slot_name(reader, "closed", closed)?;
            Ok(reader)
        }
        "cancel" => {
            close_rs_stream(vm, recv, oid, _doc)?;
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
            vm.set_own_slot_name(s1, KEY_RS_CLOSED, closed)?;
            let s2 = vm.alloc_obj(cid)?;
            let _ = init_rs_state(vm, s2, items)?;
            vm.set_own_slot_name(s2, KEY_RS_CLOSED, closed)?;
            vm.set_own_slot_name(recv, "locked", JsWord::TRUE)?;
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
    doc: Option<&mut Document>,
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
            deliver_rs_chunk(vm, soid, chunk, doc)?;
            Ok(JsWord::UNDEFINED)
        }
        "close" | "terminate" => {
            close_rs_stream(vm, stream_w, soid, doc)?;
            vm.set_own_slot_name(recv, "desiredSize", JsWord::from_int(0))?;
            Ok(JsWord::UNDEFINED)
        }
        "error" => {
            let err_val = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            error_rs_stream(vm, stream_w, soid, err_val, doc)?;
            vm.set_own_slot_name(recv, "desiredSize", JsWord::NULL)?;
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
    doc: Option<&mut Document>,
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
                let reason =
                    vm.get_obj_prop_by_name(soid, KEY_RS_ERR_VAL).unwrap_or(JsWord::UNDEFINED);
                return vm.make_rejected_promise(reason);
            }
            let next = vm
                .get_obj_prop_by_name(soid, KEY_RS_QUEUE)
                .and_then(|w| w.as_arr_id())
                .and_then(|aid| vm.arrays.get_mut(aid as usize))
                .and_then(|arr| if arr.is_empty() { None } else { Some(arr.remove(0)) });
            if let Some(val) = next {
                let res = alloc_iter_result(vm, val, false)?;
                return vm.make_resolved_promise(res);
            }
            if vm.get_obj_prop_by_name(soid, KEY_RS_CLOSED) == Some(JsWord::TRUE) {
                let res = alloc_iter_result(vm, JsWord::UNDEFINED, true)?;
                return vm.make_resolved_promise(res);
            }
            let pid = vm.make_pending_promise()?;
            vm.pin_prom(pid);
            let push_res = push_pending_read(vm, stream_w, soid, pid);
            vm.unpin_prom(pid);
            push_res?;
            Ok(JsWord::from_prom_id(pid))
        }
        "releaseLock" => {
            vm.set_own_slot_name(stream_w, "locked", JsWord::FALSE)?;
            Ok(JsWord::UNDEFINED)
        }
        "cancel" => {
            close_rs_stream(vm, stream_w, soid, doc)?;
            vm.set_own_slot_name(stream_w, "locked", JsWord::FALSE)?;
            vm.make_resolved_promise(args.first().copied().unwrap_or(JsWord::UNDEFINED))
        }
        _ => Err(JsTrap::TypeError(format!("unknown ReadableStreamDefaultReader.{name}"))),
    }
}

