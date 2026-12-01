//! Monotonic clocks, `Performance`, `Date`, `Promise.finally`, and `requestAnimationFrame`.

use crate::constants::codec_util::{UtcFormat, format_hms_utc, format_iso_ms, format_utc_kind, format_utc_ms, ms_to_utc_parts};
use crate::constants::webapi::{KEY_CONST_RET_PROTO, KEY_DATE_MS, KEY_FINALLY_FULFILL_PROTO, KEY_FINALLY_REJECT_PROTO, KEY_KIND, KEY_PERF_ENTRIES, KEY_PERF_EPOCH, KEY_PERF_LAST, KEY_RAF_TRAMP_PROTO};
use super::reg_webapi::{ensure_sys_dispatch_class, HOOK_FINALLY_FULFILL, HOOK_FINALLY_REJECT};
use super::webapi_events::get_obj_str_prop;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_bytecode::{CallSite, Inst, RegOp, RegProto, RegProtoCode, UpvalDesc};
use crate::reg_vm::{Microtask, NativeFn, PromHandler, RegClosure, RegVm};
use crate::zero_js_ast::JsTrap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn unix_epoch_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

pub(crate) fn performance_now_ms(vm: &mut RegVm) -> f64 {
    let now = unix_epoch_ms();
    let epoch_sym = vm.syms.intern(KEY_PERF_EPOCH);
    let last_sym = vm.syms.intern(KEY_PERF_LAST);
    let start = match vm.globals.get(&epoch_sym).and_then(|w| w.as_f64()) {
        Some(v) => v,
        None => {
            vm.globals.insert(epoch_sym, JsWord::from_f64(now));
            now
        }
    };
    let last = vm.globals.get(&last_sym).and_then(|w| w.as_f64()).unwrap_or(0.0);
    let elapsed = (now - start).max(last).max(0.0);
    vm.globals.insert(last_sym, JsWord::from_f64(elapsed));
    elapsed
}


fn perf_entries_aid(vm: &RegVm) -> Option<u32> {
    vm.syms.get(KEY_PERF_ENTRIES).and_then(|s| vm.globals.get(&s)).and_then(|w| w.as_arr_id())
}

fn push_perf_entry(vm: &mut RegVm, mname: String, kind: &str, start: f64, dur: f64) -> Result<JsWord, JsTrap> {
    let aid = match perf_entries_aid(vm) {
        Some(a) => a,
        None => {
            let sym = vm.syms.intern(KEY_PERF_ENTRIES);
            let aw = vm.alloc_arr(Vec::new())?;
            vm.globals.insert(sym, aw);
            aw.as_arr_id().ok_or_else(|| JsTrap::RuntimeError("perf entries".to_string()))?
        }
    };
    let (entry, nw, tw) = (vm.alloc_obj(None)?, vm.alloc_str(mname), vm.alloc_str(kind.to_string()));
    for (k, v) in [("name", nw), ("entryType", tw), ("startTime", JsWord::from_f64(start)), ("duration", JsWord::from_f64(dur))] {
        vm.set_obj_prop_name(entry, k, v)?;
    }
    if let Some(a) = vm.arrays.get_mut(aid as usize) { a.push(entry); }
    Ok(entry)
}

fn find_perf_time(vm: &RegVm, arg: Option<&JsWord>) -> Option<f64> {
    let target = vm.format_word(arg.copied().filter(|&v| !v.is_nullish())?);
    vm.arrays.get(perf_entries_aid(vm)? as usize)?.iter().rev().find_map(|&ew| {
        let oid = ew.as_obj_id()?;
        (get_obj_str_prop(vm, oid, "name").as_deref() == Some(target.as_str()))
            .then(|| vm.get_obj_prop_by_name(oid, "startTime").and_then(|v| v.as_f64())).flatten()
    })
}

pub(super) fn call_performance_method(vm: &mut RegVm, name: &str, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let a0 = args.first().copied().filter(|&w| !w.is_nullish()).map(|w| vm.format_word(w));
    match name {
        "now" => Ok(JsWord::from_f64(performance_now_ms(vm))),
        "mark" => { let now = performance_now_ms(vm); push_perf_entry(vm, a0.unwrap_or_default(), "mark", now, 0.0) }
        "measure" => {
            let (now, st) = (performance_now_ms(vm), find_perf_time(vm, args.get(1)).unwrap_or(0.0));
            let en = find_perf_time(vm, args.get(2)).unwrap_or(now);
            push_perf_entry(vm, a0.unwrap_or_default(), "measure", st, (en - st).max(0.0))
        }
        "getEntries" | "getEntriesByName" | "getEntriesByType" => {
            let Some(aid) = perf_entries_aid(vm) else { return vm.alloc_arr(Vec::new()); };
            let (fname, ftype) = match name {
                "getEntriesByName" => (Some(a0.unwrap_or_default()), args.get(1).copied().filter(|&w| !w.is_nullish()).map(|w| vm.format_word(w))),
                "getEntriesByType" => (None, a0),
                _ => (None, None),
            };
            let out = vm.arrays.get(aid as usize).cloned().unwrap_or_default().into_iter().filter(|&w| {
                w.as_obj_id().is_some_and(|o| fname.as_deref().is_none_or(|n| get_obj_str_prop(vm, o, "name").as_deref() == Some(n))
                    && ftype.as_deref().is_none_or(|t| get_obj_str_prop(vm, o, "entryType").as_deref() == Some(t)))
            }).collect();
            vm.alloc_arr(out)
        }
        "clearMarks" | "clearMeasures" => {
            if let Some(aid) = perf_entries_aid(vm) {
                let kind = if name == "clearMarks" { "mark" } else { "measure" };
                let kept = vm.arrays.get(aid as usize).cloned().unwrap_or_default().into_iter().filter(|&w| {
                    w.as_obj_id().is_none_or(|o| !(get_obj_str_prop(vm, o, "entryType").as_deref() == Some(kind)
                        && a0.as_deref().is_none_or(|n| get_obj_str_prop(vm, o, "name").as_deref() == Some(n))))
                }).collect();
                if let Some(a) = vm.arrays.get_mut(aid as usize) { *a = kept; }
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown performance.{name}"))),
    }
}


// =========================================================================
// Promise.prototype.finally support
// =========================================================================

pub(crate) fn attach_promise_finally(
    vm: &mut RegVm,
    pid: u32,
    on_finally: Option<JsWord>,
) -> Result<JsWord, JsTrap> {
    let is_callable = |w: &JsWord| w.as_func_id().is_some() || w.as_nat_id().is_some();
    let cb = on_finally.filter(is_callable);
    let (on_ful, on_rej) = if let Some(fn_w) = cb {
        let ful_wrap = make_finally_wrapper(vm, fn_w, false)?;
        let rej_wrap = make_finally_wrapper(vm, fn_w, true)?;
        (Some(ful_wrap), Some(rej_wrap))
    } else {
        (None, None)
    };
    attach_then_simple(vm, pid, on_ful, on_rej)
}

pub(super) fn attach_then_simple(
    vm: &mut RegVm,
    pid: u32,
    on_fulfilled: Option<JsWord>,
    on_rejected: Option<JsWord>,
) -> Result<JsWord, JsTrap> {
    let next_id = vm.make_pending_promise()?;
    let settled = vm
        .promises
        .get(pid as usize)
        .and_then(|p| p.settled.then_some((p.rejected, p.value)));
    if let Some((rejected, value)) = settled {
        let cb = if rejected { on_rejected } else { on_fulfilled };
        vm.microtasks.push_back(Microtask {
            cb,
            arg: value,
            is_reject: rejected,
            target_prom: Some(next_id),
        });
    } else if let Some(p) = vm.promises.get_mut(pid as usize) {
        p.handlers.push(PromHandler {
            on_fulfilled,
            on_rejected,
            target_prom: next_id,
        });
    }
    Ok(JsWord::from_prom_id(next_id))
}

fn make_finally_wrapper(
    vm: &mut RegVm,
    on_finally: JsWord,
    is_reject: bool,
) -> Result<JsWord, JsTrap> {
    let key = if is_reject {
        KEY_FINALLY_REJECT_PROTO
    } else {
        KEY_FINALLY_FULFILL_PROTO
    };
    let proto_id = get_or_create_finally_proto(vm, key, is_reject);
    vm.check_heap()?;
    let uid = vm.upvals.len() as u32;
    vm.upvals.push(on_finally);
    let fid = vm.closures.len() as u32;
    vm.closures.push(RegClosure { proto_id, upvals: vec![uid], props_obj: None });
    Ok(JsWord::from_func_id(fid))
}

fn get_or_create_finally_proto(vm: &mut RegVm, key: &str, is_reject: bool) -> u32 {
    let sym = vm.syms.intern(key);
    if let Some(pid) = vm.globals.get(&sym).and_then(|w| w.as_int()) {
        return pid as u32;
    }
    let sys_cid = ensure_sys_dispatch_class(vm);
    let hook = if is_reject { HOOK_FINALLY_REJECT } else { HOOK_FINALLY_FULFILL };
    let hook_sym = vm.syms.intern(hook);
    let mut code = RegProtoCode::empty(1, false, false, None);
    code.ops = vec![
        Inst::abx(RegOp::LoadConst, 0, 0),
        Inst::abc(RegOp::Move, 2, 1, 0),
        Inst::abx(RegOp::LoadUpval, 1, 0),
        Inst::abc(RegOp::CallMethod, 3, 0, 0),
        Inst::abc(RegOp::Return, 3, 0, 0),
    ];
    code.consts = vec![JsWord::from_class_id(sys_cid)];
    code.call_sites = vec![CallSite { sym: hook_sym, argc: 2, optional: false }];
    code.upvals = vec![UpvalDesc { is_local: false, index: 0 }];
    let pid = vm.protos.len() as u32;
    vm.protos.push(RegProto { code: Arc::new(code), prop_sites: Vec::new() });
    vm.globals.insert(sym, JsWord::from_int(pid as i32));
    pid
}

fn make_cached_upval_closure(vm: &mut RegVm, key: &str, ops: Vec<Inst>, vals: &[JsWord]) -> Result<JsWord, JsTrap> {
    let sym = vm.syms.intern(key);
    let proto_id = if let Some(pid) = vm.globals.get(&sym).and_then(|w| w.as_int()) {
        pid as u32
    } else {
        let upvals = (0..vals.len()).map(|i| UpvalDesc { is_local: false, index: i as u8 }).collect();
        let mut code = RegProtoCode::empty(0, false, false, None);
        code.ops = ops;
        code.upvals = upvals;
        let pid = vm.protos.len() as u32;
        vm.protos.push(RegProto { code: Arc::new(code), prop_sites: Vec::new() });
        vm.globals.insert(sym, JsWord::from_int(pid as i32));
        pid
    };
    vm.check_heap()?;
    let mut up_ids = Vec::with_capacity(vals.len());
    for &v in vals { up_ids.push(vm.upvals.len() as u32); vm.upvals.push(v); }
    let fid = vm.closures.len() as u32;
    vm.closures.push(RegClosure { proto_id, upvals: up_ids, props_obj: None });
    Ok(JsWord::from_func_id(fid))
}

pub(super) fn make_const_return_closure(vm: &mut RegVm, val: JsWord) -> Result<JsWord, JsTrap> {
    make_cached_upval_closure(vm, KEY_CONST_RET_PROTO, vec![Inst::abx(RegOp::LoadUpval, 1, 0), Inst::abc(RegOp::Return, 1, 0, 0)], &[val])
}

pub(super) fn make_raf_wrapper(vm: &mut RegVm, cb: JsWord, ts: JsWord) -> Result<JsWord, JsTrap> {
    make_cached_upval_closure(vm, KEY_RAF_TRAMP_PROTO, vec![
        Inst::abx(RegOp::LoadUpval, 1, 0), Inst::abx(RegOp::LoadUpval, 2, 1),
        Inst::abc(RegOp::Call, 3, 1, 1), Inst::abc(RegOp::Return, 3, 0, 0),
    ], &[cb, ts])
}

// =========================================================================
// URL & URLSearchParams
// =========================================================================


pub(super) fn init_date(vm: &mut RegVm, inst: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let ms = match args.first().copied().filter(|&w| w != JsWord::UNDEFINED) {
        Some(arg) => vm.to_num(arg),
        None => unix_epoch_ms().floor(),
    };
    let kind_w = vm.alloc_str("Date".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kind_w)?;
    vm.set_obj_prop_name(inst, KEY_DATE_MS, JsWord::from_f64(ms))?;
    Ok(inst)
}

fn refresh_date_own_methods(vm: &mut RegVm, recv: JsWord, oid: u32, new_ms: f64) -> Result<(), JsTrap> {
    if vm.get_obj_prop_by_name(oid, KEY_DATE_MS).is_some() {
        vm.set_obj_prop_name(recv, KEY_DATE_MS, JsWord::from_f64(new_ms))?;
    }
    if vm.get_obj_prop_by_name(oid, "__date_ms").is_some() {
        let ms_w = JsWord::from_f64(new_ms);
        let iso_w = vm.alloc_str(format_iso_ms(new_ms));
        let utc_w = vm.alloc_str(format_utc_ms(new_ms));
        vm.set_obj_prop_name(recv, "__date_ms", ms_w)?;
        for (prop, val) in [
            ("getTime", ms_w),
            ("valueOf", ms_w),
            ("toISOString", iso_w),
            ("toString", iso_w),
            ("toUTCString", utc_w),
            ("toGMTString", utc_w),
        ] {
            if vm.get_obj_prop_by_name(oid, prop).is_some() {
                let fn_w = vm.alloc_native(NativeFn::ConstReturn(val))?;
                vm.set_obj_prop_name(recv, prop, fn_w)?;
            }
        }
    }
    Ok(())
}

pub(super) fn call_date_ms_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let ms = vm
        .get_obj_prop_by_name(oid, KEY_DATE_MS)
        .or_else(|| vm.get_obj_prop_by_name(oid, "__date_ms"))
        .and_then(|w| w.as_f64())
        .unwrap_or(f64::NAN);
    if name == "setTime" {
        let new_ms = args.first().map_or(f64::NAN, |&w| vm.to_num(w));
        refresh_date_own_methods(vm, recv, oid, new_ms)?;
        return Ok(JsWord::from_f64(new_ms));
    }
    match name {
        "getTime" | "valueOf" => Ok(JsWord::from_f64(ms)),
        "getTimezoneOffset" => Ok(if ms.is_finite() { JsWord::from_int(0) } else { JsWord::from_f64(f64::NAN) }),
        "toISOString" | "toString" | "toLocaleString" => Ok(vm.alloc_str(format_iso_ms(ms))),
        "toJSON" => Ok(if ms.is_finite() { vm.alloc_str(format_iso_ms(ms)) } else { JsWord::NULL }),
        "toUTCString" | "toGMTString" => Ok(vm.alloc_str(format_utc_ms(ms))),
        "toDateString" | "toLocaleDateString" => Ok(vm.alloc_str(format_utc_kind(ms, UtcFormat::DateShort))),
        "toTimeString" | "toLocaleTimeString" => Ok(vm.alloc_str(format_hms_utc(ms))),
        "getFullYear" | "getUTCFullYear" | "getMonth" | "getUTCMonth" | "getDate" | "getUTCDate"
        | "getDay" | "getUTCDay" | "getHours" | "getUTCHours" | "getMinutes" | "getUTCMinutes"
        | "getSeconds" | "getUTCSeconds" | "getMilliseconds" | "getUTCMilliseconds" => {
            let Some((y, m, d, h, mi, s, r_ms, dow)) = ms_to_utc_parts(ms) else {
                return Ok(JsWord::from_f64(f64::NAN));
            };
            let v = match name {
                "getFullYear" | "getUTCFullYear" => y as f64,
                "getMonth" | "getUTCMonth" => m.saturating_sub(1) as f64,
                "getDate" | "getUTCDate" => d as f64,
                "getDay" | "getUTCDay" => dow as f64,
                "getHours" | "getUTCHours" => h as f64,
                "getMinutes" | "getUTCMinutes" => mi as f64,
                "getSeconds" | "getUTCSeconds" => s as f64,
                _ => r_ms as f64,
            };
            Ok(JsWord::from_f64(v))
        }
        _ => Err(JsTrap::TypeError(format!("unknown Date.{name}"))),
    }
}

// =========================================================================
// Shared ShapeObj slot lookup helpers
// =========================================================================


pub(crate) fn is_raf_timer(vm: &RegVm, cb: JsWord) -> bool {
    let Some(fid) = cb.as_func_id() else { return false };
    let Some(cl) = vm.closures.get(fid as usize) else { return false };
    let Some(raf_pid) = vm
        .syms
        .get(KEY_RAF_TRAMP_PROTO)
        .and_then(|s| vm.globals.get(&s))
        .and_then(|w| w.as_int())
    else {
        return false;
    };
    cl.proto_id == raf_pid as u32
}

