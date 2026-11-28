//! Core Web Platform APIs for ZeroJS/ZeroTS V2:
//! `URL`, `URLSearchParams`, `AbortController`/`AbortSignal`, `TextEncoder`/`TextDecoder`,
//! `XMLHttpRequest`, `Promise.finally` wrappers, `Date.now()`, `performance.now()`,
//! and `requestAnimationFrame`/`cancelAnimationFrame`.

use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_bytecode::{CallSite, ClassSpec, Inst, RegOp, RegProto, RegProtoCode, UpvalDesc};
use crate::reg_intrinsics::reg_storage::{call_storage_method, storage_get_item_opt, storage_length};
use crate::reg_intrinsics_std::{check_url_hygiene, resolve_page_url, url_origin};
use crate::reg_vm::{Microtask, PromHandler, RegClosure, RegVm, TimerEntry};
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::check_egress_url;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) const CLS_LOCAL_STORAGE: &str = "\x01localStorage";
pub(crate) const CLS_SESSION_STORAGE: &str = "\x01sessionStorage";
pub(crate) const CLS_PERFORMANCE: &str = "\x01performance";
pub(crate) const CLS_URL: &str = "\x01URL";
pub(crate) const CLS_URL_SEARCH_PARAMS: &str = "\x01URLSearchParams";
pub(crate) const CLS_ABORT_CONTROLLER: &str = "\x01AbortController";
pub(crate) const CLS_ABORT_SIGNAL: &str = "\x01AbortSignal";
pub(crate) const CLS_TEXT_ENCODER: &str = "\x01TextEncoder";
pub(crate) const CLS_TEXT_DECODER: &str = "\x01TextDecoder";
pub(crate) const CLS_XHR: &str = "\x01XMLHttpRequest";
pub(crate) const CLS_DATE: &str = "\x01Date";
pub(crate) const CLS_SYS_DISPATCH: &str = "\x01SysDispatch";

const KEY_KIND: &str = "\x01kind";
const KEY_USP_ENTRIES: &str = "\x01usp_entries";
const KEY_USP_OWNER: &str = "\x01usp_owner";
const KEY_ABORT_LISTENERS: &str = "\x01abort_listeners";
const KEY_XHR_METHOD: &str = "\x01xhr_method";
const KEY_XHR_URL: &str = "\x01xhr_url";
const KEY_XHR_ABORTED: &str = "\x01xhr_aborted";
const KEY_XHR_HEADERS: &str = "\x01xhr_headers";
const KEY_DATE_MS: &str = "\x01date_ms";
const KEY_PERF_EPOCH: &str = "\x01perf_epoch_ms";
const KEY_PERF_LAST: &str = "\x01perf_last_ms";
const KEY_FINALLY_FULFILL_PROTO: &str = "\x01finally_fulfill_pid";
const KEY_FINALLY_REJECT_PROTO: &str = "\x01finally_reject_pid";
const KEY_CONST_RET_PROTO: &str = "\x01const_ret_pid";
const KEY_RAF_TRAMP_PROTO: &str = "\x01raf_tramp_pid";

pub(crate) fn install_web_apis(vm: &mut RegVm) {
    let marker = vm.syms.intern("\x01webapis_installed");
    if vm.globals.contains_key(&marker) {
        return;
    }
    vm.globals.insert(marker, JsWord::TRUE);

    let now = unix_epoch_ms();
    let epoch_sym = vm.syms.intern(KEY_PERF_EPOCH);
    let last_sym = vm.syms.intern(KEY_PERF_LAST);
    vm.globals.insert(epoch_sym, JsWord::from_f64(now));
    vm.globals.insert(last_sym, JsWord::from_f64(0.0));

    let sys_cid = ensure_sys_dispatch_class(vm);
    let illegal_pid = push_ctor_proto(vm, "\x01illegal_ctor", 0);

    register_class_global(vm, "localStorage", CLS_LOCAL_STORAGE, Some(illegal_pid));
    register_class_global(vm, "sessionStorage", CLS_SESSION_STORAGE, Some(illegal_pid));
    register_class_global(vm, "performance", CLS_PERFORMANCE, Some(illegal_pid));

    let url_ctor = push_ctor_proto(vm, "\x01ctor_url", 2);
    register_class_global(vm, "URL", CLS_URL, Some(url_ctor));

    let usp_ctor = push_ctor_proto(vm, "\x01ctor_usp", 1);
    register_class_global(vm, "URLSearchParams", CLS_URL_SEARCH_PARAMS, Some(usp_ctor));

    let ac_ctor = push_ctor_proto(vm, "\x01ctor_abort_ctrl", 0);
    register_class_global(vm, "AbortController", CLS_ABORT_CONTROLLER, Some(ac_ctor));
    register_class_global(vm, "AbortSignal", CLS_ABORT_SIGNAL, Some(illegal_pid));

    let enc_ctor = push_ctor_proto(vm, "\x01ctor_text_enc", 0);
    register_class_global(vm, "TextEncoder", CLS_TEXT_ENCODER, Some(enc_ctor));

    let dec_ctor = push_ctor_proto(vm, "\x01ctor_text_dec", 2);
    register_class_global(vm, "TextDecoder", CLS_TEXT_DECODER, Some(dec_ctor));

    let xhr_ctor = push_ctor_proto(vm, "\x01ctor_xhr", 0);
    register_class_global(vm, "XMLHttpRequest", CLS_XHR, Some(xhr_ctor));

    let date_sym = vm.syms.intern("Date");
    if !vm.globals.contains_key(&date_sym) {
        let date_ctor = push_ctor_proto(vm, "\x01ctor_date", 1);
        register_class_global(vm, "Date", CLS_DATE, Some(date_ctor));
    }

    let raf_proto = push_global_fn_proto(vm, sys_cid, "\x01raf", 1);
    let cancel_proto = push_global_fn_proto(vm, sys_cid, "\x01cancel_raf", 1);
    install_closure_global(vm, "requestAnimationFrame", raf_proto);
    install_closure_global(vm, "cancelAnimationFrame", cancel_proto);
}

fn ensure_sys_dispatch_class(vm: &mut RegVm) -> u32 {
    let sym = vm.syms.intern(CLS_SYS_DISPATCH);
    if let Some(cid) = vm.globals.get(&sym).and_then(|w| w.as_class_id()) {
        return cid;
    }
    let cid = vm.classes.len() as u32;
    vm.classes.push(ClassSpec {
        name: sym,
        parent_name: None,
        ctor_proto: None,
        methods: Vec::new(),
    });
    vm.globals.insert(sym, JsWord::from_class_id(cid));
    cid
}

fn register_class_global(
    vm: &mut RegVm,
    global_name: &str,
    internal_tag: &str,
    ctor_proto: Option<u32>,
) {
    let gsym = vm.syms.intern(global_name);
    if vm.globals.contains_key(&gsym) {
        return;
    }
    let tag_sym = vm.syms.intern(internal_tag);
    let cid = vm.classes.len() as u32;
    vm.classes.push(ClassSpec {
        name: tag_sym,
        parent_name: None,
        ctor_proto,
        methods: Vec::new(),
    });
    vm.globals.insert(gsym, JsWord::from_class_id(cid));
}

fn push_ctor_proto(vm: &mut RegVm, hook_name: &str, param_count: u8) -> u32 {
    let sym = vm.syms.intern(hook_name);
    let code = RegProtoCode {
        ops: vec![
            Inst::abc(RegOp::CallMethod, 7, 0, 0),
            Inst::abc(RegOp::Return, 0, 0, 0),
        ],
        consts: Vec::new(),
        syms: Vec::new(),
        call_sites: vec![CallSite { sym, argc: param_count, optional: false }],
        upvals: Vec::new(),
        param_count,
        is_async: false,
        owner_class: None,
    };
    let pid = vm.protos.len() as u32;
    vm.protos.push(RegProto { code: Arc::new(code), prop_sites: Vec::new() });
    pid
}

fn push_global_fn_proto(vm: &mut RegVm, sys_cid: u32, hook_name: &str, param_count: u8) -> u32 {
    let sym = vm.syms.intern(hook_name);
    let dst = param_count.saturating_add(1);
    let code = RegProtoCode {
        ops: vec![
            Inst::abx(RegOp::LoadConst, 0, 0),
            Inst::abc(RegOp::CallMethod, dst, 0, 0),
            Inst::abc(RegOp::Return, dst, 0, 0),
        ],
        consts: vec![JsWord::from_class_id(sys_cid)],
        syms: Vec::new(),
        call_sites: vec![CallSite { sym, argc: param_count, optional: false }],
        upvals: Vec::new(),
        param_count,
        is_async: false,
        owner_class: None,
    };
    let pid = vm.protos.len() as u32;
    vm.protos.push(RegProto { code: Arc::new(code), prop_sites: Vec::new() });
    pid
}

fn install_closure_global(vm: &mut RegVm, name: &str, proto_id: u32) {
    let sym = vm.syms.intern(name);
    if vm.globals.contains_key(&sym) {
        return;
    }
    let fid = vm.closures.len() as u32;
    vm.closures.push(RegClosure { proto_id, upvals: Vec::new() });
    vm.globals.insert(sym, JsWord::from_func_id(fid));
}

pub(crate) fn is_singleton_class(vm: &RegVm, cid: u32) -> bool {
    let Some(cls) = vm.classes.get(cid as usize) else {
        return false;
    };
    matches!(
        vm.syms.resolve(cls.name),
        CLS_LOCAL_STORAGE | CLS_SESSION_STORAGE | CLS_PERFORMANCE | CLS_SYS_DISPATCH
    )
}

pub(crate) fn get_class_singleton_prop(vm: &mut RegVm, cid: u32, name: &str) -> Option<JsWord> {
    let tag = vm.classes.get(cid as usize).map(|c| vm.syms.resolve(c.name).to_string())?;
    match tag.as_str() {
        CLS_LOCAL_STORAGE => Some(if name == "length" {
            JsWord::from_int(storage_length(vm, true))
        } else {
            storage_get_item_opt(vm, true, name).map_or(JsWord::UNDEFINED, |v| vm.alloc_str(v))
        }),
        CLS_SESSION_STORAGE => Some(if name == "length" {
            JsWord::from_int(storage_length(vm, false))
        } else {
            storage_get_item_opt(vm, false, name).map_or(JsWord::UNDEFINED, |v| vm.alloc_str(v))
        }),
        _ => None,
    }
}

pub(crate) fn format_webapi_obj(vm: &RegVm, oid: u32) -> Option<String> {
    let kind = get_obj_str_prop(vm, oid, KEY_KIND)?;
    match kind.as_str() {
        "URL" => get_obj_str_prop(vm, oid, "href"),
        "URLSearchParams" => Some(serialize_usp_obj(vm, oid)),
        _ => None,
    }
}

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

pub(crate) fn try_call_webapi_method(
    vm: &mut RegVm,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    // Static Date.now() works regardless of which Date constructor was registered
    if name == "now" {
        if let Some(date_sym) = vm.syms.get("Date") {
            if vm.globals.get(&date_sym).copied() == Some(recv) {
                return Ok(Some(JsWord::from_f64(unix_epoch_ms().floor())));
            }
        }
    }

    if let Some(cid) = recv.as_class_id() {
        let tag = vm.classes.get(cid as usize).map(|c| vm.syms.resolve(c.name).to_string());
        if let Some(tag_str) = tag {
            match tag_str.as_str() {
                CLS_LOCAL_STORAGE => {
                    return Ok(Some(call_storage_method(vm, true, name, args)?));
                }
                CLS_SESSION_STORAGE => {
                    return Ok(Some(call_storage_method(vm, false, name, args)?));
                }
                CLS_PERFORMANCE => {
                    if name == "now" {
                        return Ok(Some(JsWord::from_f64(performance_now_ms(vm))));
                    }
                    return Err(JsTrap::TypeError(format!("unknown performance.{name}")));
                }
                CLS_DATE => {
                    if name == "now" {
                        return Ok(Some(JsWord::from_f64(unix_epoch_ms().floor())));
                    }
                    return Err(JsTrap::TypeError(format!("unknown Date.{name}")));
                }
                CLS_ABORT_SIGNAL => {
                    if name == "abort" {
                        let reason = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                        let sig = create_abort_signal(vm)?;
                        fire_abort_on_signal(vm, sig, reason, doc)?;
                        return Ok(Some(sig));
                    }
                    return Err(JsTrap::TypeError(format!("unknown AbortSignal.{name}")));
                }
                CLS_SYS_DISPATCH => {
                    return Ok(Some(dispatch_sys_call(vm, name, args, doc)?));
                }
                _ => {}
            }
        }
    }

    let Some(oid) = recv.as_obj_id() else {
        return Ok(None);
    };

    if name.starts_with('\x01') {
        return Ok(Some(dispatch_ctor_hook(vm, recv, name, args)?));
    }

    let Some(kind) = get_obj_str_prop(vm, oid, KEY_KIND) else {
        return Ok(None);
    };

    match kind.as_str() {
        "URL" => Ok(Some(call_url_method(vm, oid, name)?)),
        "URLSearchParams" => Ok(Some(call_usp_method(vm, oid, name, args, doc)?)),
        "AbortController" => Ok(Some(call_abort_ctrl_method(vm, oid, name, args, doc)?)),
        "AbortSignal" => Ok(Some(call_abort_signal_method(vm, oid, name, args)?)),
        "TextEncoder" => Ok(Some(call_text_encoder_method(vm, name, args)?)),
        "TextDecoder" => Ok(Some(call_text_decoder_method(vm, oid, name, args)?)),
        "XMLHttpRequest" => Ok(Some(call_xhr_method(vm, recv, oid, name, args, doc)?)),
        "Date" => Ok(Some(call_date_method(vm, oid, name)?)),
        _ => Ok(None),
    }
}

fn dispatch_sys_call(
    vm: &mut RegVm,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "\x01raf" => {
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if cb.as_func_id().is_none() && cb.as_nat_id().is_none() {
                return Err(JsTrap::TypeError("requestAnimationFrame callback must be callable".to_string()));
            }
            let ts = performance_now_ms(vm) + 16.0;
            let wrapped = make_raf_wrapper(vm, cb, JsWord::from_f64(ts))?;
            let seq = vm.next_timer_seq.saturating_add(1);
            vm.next_timer_seq = seq;
            vm.timers.push(TimerEntry { delay_ms: 16, seq, cb: wrapped });
            Ok(JsWord::from_int(seq as i32))
        }
        "\x01cancel_raf" => {
            let id = args.first().map_or(0u64, |&w| vm.to_num(w).max(0.0) as u64);
            vm.timers.retain(|t| t.seq != id);
            Ok(JsWord::UNDEFINED)
        }
        "\x01finally_fulfill" => {
            let on_finally = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let orig_val = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            let res = vm.call_word(on_finally, JsWord::UNDEFINED, &[], doc)?;
            if let Some(rpid) = res.as_prom_id() {
                let ret_fn = make_const_return_closure(vm, orig_val)?;
                return attach_then_simple(vm, rpid, Some(ret_fn), None);
            }
            Ok(orig_val)
        }
        "\x01finally_reject" => {
            let on_finally = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let orig_reason = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            let res = vm.call_word(on_finally, JsWord::UNDEFINED, &[], doc)?;
            let rej = vm.make_rejected_promise(orig_reason)?;
            if let Some(rpid) = res.as_prom_id() {
                let ret_fn = make_const_return_closure(vm, rej)?;
                return attach_then_simple(vm, rpid, Some(ret_fn), None);
            }
            Ok(rej)
        }
        _ => Err(JsTrap::TypeError(format!("unknown sys dispatch {name}"))),
    }
}

fn dispatch_ctor_hook(
    vm: &mut RegVm,
    inst: JsWord,
    name: &str,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    match name {
        "\x01illegal_ctor" => Err(JsTrap::TypeError("Illegal constructor".to_string())),
        "\x01ctor_url" => init_url_obj(vm, inst, args),
        "\x01ctor_usp" => init_usp_obj(vm, inst, args.first().copied(), None),
        "\x01ctor_abort_ctrl" => init_abort_ctrl(vm, inst),
        "\x01ctor_text_enc" => init_text_encoder(vm, inst),
        "\x01ctor_text_dec" => init_text_decoder(vm, inst, args),
        "\x01ctor_xhr" => init_xhr(vm, inst),
        "\x01ctor_date" => init_date(vm, inst, args),
        _ => Err(JsTrap::TypeError(format!("unknown constructor hook {name}"))),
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

fn attach_then_simple(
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
    vm.closures.push(RegClosure { proto_id, upvals: vec![uid] });
    Ok(JsWord::from_func_id(fid))
}

fn get_or_create_finally_proto(vm: &mut RegVm, key: &str, is_reject: bool) -> u32 {
    let sym = vm.syms.intern(key);
    if let Some(pid) = vm.globals.get(&sym).and_then(|w| w.as_int()) {
        return pid as u32;
    }
    let sys_cid = ensure_sys_dispatch_class(vm);
    let hook = if is_reject { "\x01finally_reject" } else { "\x01finally_fulfill" };
    let hook_sym = vm.syms.intern(hook);
    let code = RegProtoCode {
        ops: vec![
            Inst::abx(RegOp::LoadConst, 0, 0),
            Inst::abc(RegOp::Move, 2, 1, 0),
            Inst::abx(RegOp::LoadUpval, 1, 0),
            Inst::abc(RegOp::CallMethod, 3, 0, 0),
            Inst::abc(RegOp::Return, 3, 0, 0),
        ],
        consts: vec![JsWord::from_class_id(sys_cid)],
        syms: Vec::new(),
        call_sites: vec![CallSite { sym: hook_sym, argc: 2, optional: false }],
        upvals: vec![UpvalDesc { is_local: false, index: 0 }],
        param_count: 1,
        is_async: false,
        owner_class: None,
    };
    let pid = vm.protos.len() as u32;
    vm.protos.push(RegProto { code: Arc::new(code), prop_sites: Vec::new() });
    vm.globals.insert(sym, JsWord::from_int(pid as i32));
    pid
}

fn make_const_return_closure(vm: &mut RegVm, val: JsWord) -> Result<JsWord, JsTrap> {
    let sym = vm.syms.intern(KEY_CONST_RET_PROTO);
    let proto_id = if let Some(pid) = vm.globals.get(&sym).and_then(|w| w.as_int()) {
        pid as u32
    } else {
        let code = RegProtoCode {
            ops: vec![
                Inst::abx(RegOp::LoadUpval, 1, 0),
                Inst::abc(RegOp::Return, 1, 0, 0),
            ],
            consts: Vec::new(),
            syms: Vec::new(),
            call_sites: Vec::new(),
            upvals: vec![UpvalDesc { is_local: false, index: 0 }],
            param_count: 0,
            is_async: false,
            owner_class: None,
        };
        let pid = vm.protos.len() as u32;
        vm.protos.push(RegProto { code: Arc::new(code), prop_sites: Vec::new() });
        vm.globals.insert(sym, JsWord::from_int(pid as i32));
        pid
    };
    vm.check_heap()?;
    let uid = vm.upvals.len() as u32;
    vm.upvals.push(val);
    let fid = vm.closures.len() as u32;
    vm.closures.push(RegClosure { proto_id, upvals: vec![uid] });
    Ok(JsWord::from_func_id(fid))
}

fn make_raf_wrapper(vm: &mut RegVm, cb: JsWord, ts: JsWord) -> Result<JsWord, JsTrap> {
    let sym = vm.syms.intern(KEY_RAF_TRAMP_PROTO);
    let proto_id = if let Some(pid) = vm.globals.get(&sym).and_then(|w| w.as_int()) {
        pid as u32
    } else {
        let code = RegProtoCode {
            ops: vec![
                Inst::abx(RegOp::LoadUpval, 1, 0),
                Inst::abx(RegOp::LoadUpval, 2, 1),
                Inst::abc(RegOp::Call, 3, 1, 1),
                Inst::abc(RegOp::Return, 3, 0, 0),
            ],
            consts: Vec::new(),
            syms: Vec::new(),
            call_sites: Vec::new(),
            upvals: vec![
                UpvalDesc { is_local: false, index: 0 },
                UpvalDesc { is_local: false, index: 1 },
            ],
            param_count: 0,
            is_async: false,
            owner_class: None,
        };
        let pid = vm.protos.len() as u32;
        vm.protos.push(RegProto { code: Arc::new(code), prop_sites: Vec::new() });
        vm.globals.insert(sym, JsWord::from_int(pid as i32));
        pid
    };
    vm.check_heap()?;
    let u0 = vm.upvals.len() as u32;
    vm.upvals.push(cb);
    let u1 = vm.upvals.len() as u32;
    vm.upvals.push(ts);
    let fid = vm.closures.len() as u32;
    vm.closures.push(RegClosure { proto_id, upvals: vec![u0, u1] });
    Ok(JsWord::from_func_id(fid))
}

// =========================================================================
// URL & URLSearchParams
// =========================================================================

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedUrl {
    pub protocol: String,
    pub username: String,
    pub password: String,
    pub hostname: String,
    pub port: String,
    pub host: String,
    pub origin: String,
    pub pathname: String,
    pub search: String,
    pub hash: String,
    pub href: String,
}

pub fn parse_url_components(raw: &str, base: Option<&str>) -> Result<ParsedUrl, JsTrap> {
    let input = raw.trim();
    let full = if input.contains("://") {
        input.to_string()
    } else if let Some(b) = base {
        let b_trim = b.trim();
        if !b_trim.contains("://") {
            return Err(JsTrap::TypeError(format!("Invalid base URL: {b}")));
        }
        resolve_relative_url(b_trim, input)
    } else {
        return Err(JsTrap::TypeError(format!("Invalid URL: {raw}")));
    };

    let Some(pos) = full.find("://") else {
        return Err(JsTrap::TypeError(format!("Invalid URL: {raw}")));
    };
    let scheme = full.get(..pos).unwrap_or("").to_ascii_lowercase();
    if scheme.is_empty() || !scheme.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')) {
        return Err(JsTrap::TypeError(format!("Invalid URL scheme: {raw}")));
    }
    let protocol = format!("{scheme}:");
    let rest = full.get(pos.saturating_add(3)..).unwrap_or("");
    let auth_len = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let auth = rest.get(..auth_len).unwrap_or("");
    let (userinfo, host_port) = match auth.rfind('@') {
        Some(at) => (auth.get(..at).unwrap_or(""), auth.get(at.saturating_add(1)..).unwrap_or("")),
        None => ("", auth),
    };
    let (username, password) = match userinfo.find(':') {
        Some(c) => (
            userinfo.get(..c).unwrap_or("").to_string(),
            userinfo.get(c.saturating_add(1)..).unwrap_or("").to_string(),
        ),
        None => (userinfo.to_string(), String::new()),
    };
    if host_port.is_empty() {
        return Err(JsTrap::TypeError(format!("Invalid URL host: {raw}")));
    }
    let (hostname, raw_port) = split_url_host_port(host_port);
    if hostname.is_empty() {
        return Err(JsTrap::TypeError(format!("Invalid URL host: {raw}")));
    }
    let default_port = match scheme.as_str() {
        "http" | "ws" => "80",
        "https" | "wss" => "443",
        _ => "",
    };
    let port = if raw_port == default_port { String::new() } else { raw_port };
    let host = if port.is_empty() {
        hostname.clone()
    } else {
        format!("{hostname}:{port}")
    };
    let origin = if matches!(scheme.as_str(), "http" | "https" | "ws" | "wss") {
        format!("{protocol}//{host}")
    } else {
        "null".to_string()
    };

    let tail = rest.get(auth_len..).unwrap_or("");
    let (before_hash, hash) = match tail.find('#') {
        Some(h) => {
            let frag = tail.get(h..).unwrap_or("");
            (tail.get(..h).unwrap_or(""), if frag == "#" { String::new() } else { frag.to_string() })
        }
        None => (tail, String::new()),
    };
    let (raw_path, search) = match before_hash.find('?') {
        Some(q) => {
            let qs = before_hash.get(q..).unwrap_or("");
            (before_hash.get(..q).unwrap_or(""), if qs == "?" { String::new() } else { qs.to_string() })
        }
        None => (before_hash, String::new()),
    };
    let pathname = normalize_dot_segments(raw_path);
    let href = build_href(&protocol, &username, &password, &host, &pathname, &search, &hash);

    Ok(ParsedUrl {
        protocol,
        username,
        password,
        hostname,
        port,
        host,
        origin,
        pathname,
        search,
        hash,
        href,
    })
}

fn resolve_relative_url(base: &str, rel: &str) -> String {
    if rel.is_empty() {
        return base.to_string();
    }
    if let Some(rest) = rel.strip_prefix("//") {
        let scheme = base.split("://").next().unwrap_or("https");
        return format!("{scheme}://{rest}");
    }
    let base_no_hash = base.split('#').next().unwrap_or(base);
    if rel.starts_with('#') {
        return format!("{base_no_hash}{rel}");
    }
    let base_no_query = base_no_hash.split('?').next().unwrap_or(base_no_hash);
    if rel.starts_with('?') {
        return format!("{base_no_query}{rel}");
    }
    resolve_page_url(base, rel)
}

fn split_url_host_port(host_port: &str) -> (String, String) {
    if let Some(rest) = host_port.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let h = host_port.get(..end.saturating_add(2)).unwrap_or("").to_ascii_lowercase();
            let tail = host_port.get(end.saturating_add(2)..).unwrap_or("");
            let p = tail.strip_prefix(':').unwrap_or("").to_string();
            return (h, p);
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

fn normalize_dot_segments(raw_path: &str) -> String {
    if raw_path.is_empty() {
        return "/".to_string();
    }
    let trailing_slash = raw_path.ends_with('/') || raw_path.ends_with("/.") || raw_path.ends_with("/..");
    let mut segs: Vec<&str> = Vec::new();
    for seg in raw_path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                let _ = segs.pop();
            }
            other => segs.push(other),
        }
    }
    let mut out = String::from("/");
    out.push_str(&segs.join("/"));
    if trailing_slash && out.len() > 1 {
        out.push('/');
    }
    out
}

fn build_href(
    protocol: &str,
    username: &str,
    password: &str,
    host: &str,
    pathname: &str,
    search: &str,
    hash: &str,
) -> String {
    let mut out = String::new();
    out.push_str(protocol);
    out.push_str("//");
    if !username.is_empty() || !password.is_empty() {
        out.push_str(username);
        if !password.is_empty() {
            out.push(':');
            out.push_str(password);
        }
        out.push('@');
    }
    out.push_str(host);
    out.push_str(pathname);
    out.push_str(search);
    out.push_str(hash);
    out
}

pub fn decode_form_component(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i: usize = 0;
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if b == b'+' {
            out.push(b' ');
            i = i.saturating_add(1);
        } else if b == b'%' && i.saturating_add(2) < bytes.len() {
            let h1 = bytes.get(i.saturating_add(1)).copied().and_then(hex_val);
            let h2 = bytes.get(i.saturating_add(2)).copied().and_then(hex_val);
            if let (Some(hi), Some(lo)) = (h1, h2) {
                out.push((hi << 4) | lo);
                i = i.saturating_add(3);
                continue;
            }
            out.push(b);
            i = i.saturating_add(1);
        } else {
            out.push(b);
            i = i.saturating_add(1);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn encode_form_component(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b == b' ' {
            out.push('+');
        } else if b.is_ascii_alphanumeric() || matches!(b, b'*' | b'-' | b'.' | b'_') {
            out.push(char::from(b));
        } else {
            out.push('%');
            let hi = usize::from((b >> 4) & 0x0F);
            let lo = usize::from(b & 0x0F);
            out.push(char::from(HEX.get(hi).copied().unwrap_or(b'0')));
            out.push(char::from(HEX.get(lo).copied().unwrap_or(b'0')));
        }
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn parse_search_params(query: &str) -> Vec<(String, String)> {
    let trimmed = query.strip_prefix('?').unwrap_or(query);
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for pair in trimmed.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = match pair.find('=') {
            Some(eq) => (pair.get(..eq).unwrap_or(""), pair.get(eq.saturating_add(1)..).unwrap_or("")),
            None => (pair, ""),
        };
        out.push((decode_form_component(k), decode_form_component(v)));
    }
    out
}

pub fn serialize_search_params(entries: &[(String, String)]) -> String {
    let mut parts = Vec::with_capacity(entries.len());
    for (k, v) in entries {
        parts.push(format!("{}={}", encode_form_component(k), encode_form_component(v)));
    }
    parts.join("&")
}

fn init_url_obj(vm: &mut RegVm, inst: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let raw = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    let base = args
        .get(1)
        .copied()
        .filter(|&w| !w.is_nullish())
        .map(|w| vm.format_word(w));
    let parsed = parse_url_components(&raw, base.as_deref())?;

    let kind_w = vm.alloc_str("URL".to_string());
    let href_w = vm.alloc_str(parsed.href);
    let origin_w = vm.alloc_str(parsed.origin);
    let proto_w = vm.alloc_str(parsed.protocol);
    let user_w = vm.alloc_str(parsed.username);
    let pass_w = vm.alloc_str(parsed.password);
    let host_w = vm.alloc_str(parsed.host);
    let hostname_w = vm.alloc_str(parsed.hostname);
    let port_w = vm.alloc_str(parsed.port);
    let path_w = vm.alloc_str(parsed.pathname);
    let search_w = vm.alloc_str(parsed.search.clone());
    let hash_w = vm.alloc_str(parsed.hash);

    vm.set_obj_prop_name(inst, KEY_KIND, kind_w)?;
    vm.set_obj_prop_name(inst, "href", href_w)?;
    vm.set_obj_prop_name(inst, "origin", origin_w)?;
    vm.set_obj_prop_name(inst, "protocol", proto_w)?;
    vm.set_obj_prop_name(inst, "username", user_w)?;
    vm.set_obj_prop_name(inst, "password", pass_w)?;
    vm.set_obj_prop_name(inst, "host", host_w)?;
    vm.set_obj_prop_name(inst, "hostname", hostname_w)?;
    vm.set_obj_prop_name(inst, "port", port_w)?;
    vm.set_obj_prop_name(inst, "pathname", path_w)?;
    vm.set_obj_prop_name(inst, "search", search_w)?;
    vm.set_obj_prop_name(inst, "hash", hash_w)?;

    let usp_obj = vm.alloc_obj(None)?;
    let init_q = vm.alloc_str(parsed.search);
    let _ = init_usp_obj(vm, usp_obj, Some(init_q), Some(inst))?;
    vm.set_obj_prop_name(inst, "searchParams", usp_obj)?;
    Ok(inst)
}

fn call_url_method(vm: &mut RegVm, oid: u32, name: &str) -> Result<JsWord, JsTrap> {
    match name {
        "toString" | "toJSON" => {
            let href = get_obj_str_prop(vm, oid, "href").unwrap_or_default();
            Ok(vm.alloc_str(href))
        }
        _ => Err(JsTrap::TypeError(format!("unknown URL.{name}"))),
    }
}

fn init_usp_obj(
    vm: &mut RegVm,
    inst: JsWord,
    init: Option<JsWord>,
    owner_url: Option<JsWord>,
) -> Result<JsWord, JsTrap> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(arg) = init {
        if let Some(sid) = arg.as_str_id() {
            let s = vm.strings.get(sid as usize).cloned().unwrap_or_default();
            pairs = parse_search_params(&s);
        } else if let Some(aid) = arg.as_arr_id() {
            let rows = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
            for row in rows {
                if let Some(rid) = row.as_arr_id() {
                    let pair = vm.arrays.get(rid as usize).cloned().unwrap_or_default();
                    let k = pair.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                    let v = pair.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
                    pairs.push((k, v));
                }
            }
        } else if let Some(oid) = arg.as_obj_id() {
            if get_obj_str_prop(vm, oid, KEY_KIND).as_deref() == Some("URLSearchParams") {
                pairs = read_usp_entries(vm, oid);
            } else {
                let (syms, slots) = vm
                    .objects
                    .get(oid as usize)
                    .map(|o| (vm.shapes.prop_syms(o.shape).to_vec(), o.slots.clone()))
                    .unwrap_or_default();
                for (s, v) in syms.into_iter().zip(slots) {
                    let k = vm.syms.resolve(s).to_string();
                    if !k.starts_with('\x01') {
                        pairs.push((k, vm.format_word(v)));
                    }
                }
            }
        }
    }

    let mut flat = Vec::with_capacity(pairs.len().saturating_mul(2));
    for (k, v) in &pairs {
        flat.push(vm.alloc_str(k.clone()));
        flat.push(vm.alloc_str(v.clone()));
    }
    let arr_w = vm.alloc_arr(flat)?;
    let kind_w = vm.alloc_str("URLSearchParams".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kind_w)?;
    vm.set_obj_prop_name(inst, KEY_USP_ENTRIES, arr_w)?;
    vm.set_obj_prop_name(inst, "size", JsWord::from_int(pairs.len() as i32))?;
    if let Some(owner) = owner_url {
        vm.set_obj_prop_name(inst, KEY_USP_OWNER, owner)?;
    }
    Ok(inst)
}

fn read_usp_entries(vm: &RegVm, oid: u32) -> Vec<(String, String)> {
    let Some(aid) = get_obj_word_prop(vm, oid, KEY_USP_ENTRIES).and_then(|w| w.as_arr_id()) else {
        return Vec::new();
    };
    let Some(items) = vm.arrays.get(aid as usize) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len() / 2);
    let mut i: usize = 0;
    while i.saturating_add(1) < items.len() {
        let k = items.get(i).map(|&w| vm.format_word(w)).unwrap_or_default();
        let v = items.get(i.saturating_add(1)).map(|&w| vm.format_word(w)).unwrap_or_default();
        out.push((k, v));
        i = i.saturating_add(2);
    }
    out
}

fn write_usp_entries(vm: &mut RegVm, oid: u32, entries: &[(String, String)]) -> Result<(), JsTrap> {
    let mut flat = Vec::with_capacity(entries.len().saturating_mul(2));
    for (k, v) in entries {
        flat.push(vm.alloc_str(k.clone()));
        flat.push(vm.alloc_str(v.clone()));
    }
    if let Some(aid) = get_obj_word_prop(vm, oid, KEY_USP_ENTRIES).and_then(|w| w.as_arr_id()) {
        if let Some(arr) = vm.arrays.get_mut(aid as usize) {
            *arr = flat;
        }
    }
    vm.set_obj_prop_name(JsWord::from_obj_id(oid), "size", JsWord::from_int(entries.len() as i32))?;
    if let Some(owner) = get_obj_word_prop(vm, oid, KEY_USP_OWNER).filter(|w| w.as_obj_id().is_some()) {
        let owner_oid = owner.as_obj_id().unwrap_or(0);
        let serialized = serialize_search_params(entries);
        let search_str = if serialized.is_empty() {
            String::new()
        } else {
            format!("?{serialized}")
        };
        let protocol = get_obj_str_prop(vm, owner_oid, "protocol").unwrap_or_default();
        let username = get_obj_str_prop(vm, owner_oid, "username").unwrap_or_default();
        let password = get_obj_str_prop(vm, owner_oid, "password").unwrap_or_default();
        let host = get_obj_str_prop(vm, owner_oid, "host").unwrap_or_default();
        let pathname = get_obj_str_prop(vm, owner_oid, "pathname").unwrap_or_default();
        let hash = get_obj_str_prop(vm, owner_oid, "hash").unwrap_or_default();
        let href = build_href(&protocol, &username, &password, &host, &pathname, &search_str, &hash);
        let sw = vm.alloc_str(search_str);
        let hw = vm.alloc_str(href);
        vm.set_obj_prop_name(owner, "search", sw)?;
        vm.set_obj_prop_name(owner, "href", hw)?;
    }
    Ok(())
}

fn serialize_usp_obj(vm: &RegVm, oid: u32) -> String {
    serialize_search_params(&read_usp_entries(vm, oid))
}

fn call_usp_method(
    vm: &mut RegVm,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let mut entries = read_usp_entries(vm, oid);
    let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    match name {
        "get" => Ok(entries
            .iter()
            .find(|(k, _)| k == &a0)
            .map_or(JsWord::NULL, |(_, v)| vm.alloc_str(v.clone()))),
        "getAll" => {
            let vals: Vec<JsWord> = entries
                .iter()
                .filter(|(k, _)| k == &a0)
                .map(|(_, v)| vm.alloc_str(v.clone()))
                .collect();
            vm.alloc_arr(vals)
        }
        "has" => Ok(JsWord::from_bool(entries.iter().any(|(k, _)| k == &a0))),
        "set" => {
            let val = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            let mut found = false;
            entries.retain_mut(|(k, v)| {
                if k == &a0 {
                    if !found {
                        *v = val.clone();
                        found = true;
                        true
                    } else {
                        false
                    }
                } else {
                    true
                }
            });
            if !found {
                entries.push((a0, val));
            }
            write_usp_entries(vm, oid, &entries)?;
            Ok(JsWord::UNDEFINED)
        }
        "append" => {
            let val = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            entries.push((a0, val));
            write_usp_entries(vm, oid, &entries)?;
            Ok(JsWord::UNDEFINED)
        }
        "delete" => {
            entries.retain(|(k, _)| k != &a0);
            write_usp_entries(vm, oid, &entries)?;
            Ok(JsWord::UNDEFINED)
        }
        "sort" => {
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            write_usp_entries(vm, oid, &entries)?;
            Ok(JsWord::UNDEFINED)
        }
        "toString" => Ok(vm.alloc_str(serialize_search_params(&entries))),
        "keys" => {
            let ks: Vec<JsWord> = entries.iter().map(|(k, _)| vm.alloc_str(k.clone())).collect();
            vm.alloc_arr(ks)
        }
        "values" => {
            let vs: Vec<JsWord> = entries.iter().map(|(_, v)| vm.alloc_str(v.clone())).collect();
            vm.alloc_arr(vs)
        }
        "entries" => {
            let mut out = Vec::with_capacity(entries.len());
            for (k, v) in entries {
                let kw = vm.alloc_str(k);
                let vw = vm.alloc_str(v);
                out.push(vm.alloc_arr(vec![kw, vw])?);
            }
            vm.alloc_arr(out)
        }
        "forEach" => {
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let self_w = JsWord::from_obj_id(oid);
            for (k, v) in entries {
                let kw = vm.alloc_str(k);
                let vw = vm.alloc_str(v);
                let _ = vm.call_word(cb, JsWord::UNDEFINED, &[vw, kw, self_w], doc.as_deref_mut())?;
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown URLSearchParams.{name}"))),
    }
}

// =========================================================================
// AbortController & AbortSignal
// =========================================================================

fn create_abort_signal(vm: &mut RegVm) -> Result<JsWord, JsTrap> {
    let sig = vm.alloc_obj(None)?;
    let kind_w = vm.alloc_str("AbortSignal".to_string());
    let listeners = vm.alloc_arr(Vec::new())?;
    vm.set_obj_prop_name(sig, KEY_KIND, kind_w)?;
    vm.set_obj_prop_name(sig, "aborted", JsWord::FALSE)?;
    vm.set_obj_prop_name(sig, "reason", JsWord::UNDEFINED)?;
    vm.set_obj_prop_name(sig, "onabort", JsWord::NULL)?;
    vm.set_obj_prop_name(sig, KEY_ABORT_LISTENERS, listeners)?;
    Ok(sig)
}

fn init_abort_ctrl(vm: &mut RegVm, inst: JsWord) -> Result<JsWord, JsTrap> {
    let sig = create_abort_signal(vm)?;
    let kind_w = vm.alloc_str("AbortController".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kind_w)?;
    vm.set_obj_prop_name(inst, "signal", sig)?;
    Ok(inst)
}

fn fire_abort_on_signal(
    vm: &mut RegVm,
    sig: JsWord,
    reason_arg: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let Some(soid) = sig.as_obj_id() else {
        return Ok(());
    };
    if get_obj_word_prop(vm, soid, "aborted") == Some(JsWord::TRUE) {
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

    if let Some(onabort) = get_obj_word_prop(vm, soid, "onabort") {
        if onabort.as_func_id().is_some() || onabort.as_nat_id().is_some() {
            let _ = vm.call_word(onabort, sig, &[ev], doc.as_deref_mut())?;
        }
    }
    let listeners = get_obj_word_prop(vm, soid, KEY_ABORT_LISTENERS)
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

fn call_abort_ctrl_method(
    vm: &mut RegVm,
    oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "abort" => {
            if let Some(sig) = get_obj_word_prop(vm, oid, "signal") {
                let reason = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                fire_abort_on_signal(vm, sig, reason, doc)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown AbortController.{name}"))),
    }
}

fn call_abort_signal_method(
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
                if let Some(aid) = get_obj_word_prop(vm, oid, KEY_ABORT_LISTENERS).and_then(|w| w.as_arr_id()) {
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
                if let Some(aid) = get_obj_word_prop(vm, oid, KEY_ABORT_LISTENERS).and_then(|w| w.as_arr_id()) {
                    if let Some(list) = vm.arrays.get_mut(aid as usize) {
                        list.retain(|&h| h != handler);
                    }
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "throwIfAborted" => {
            if get_obj_word_prop(vm, oid, "aborted") == Some(JsWord::TRUE) {
                let reason = get_obj_word_prop(vm, oid, "reason").unwrap_or_else(|| vm.alloc_str("AbortError".to_string()));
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
    let sig_oid = get_obj_word_prop(vm, init_oid, "signal")?.as_obj_id()?;
    if get_obj_word_prop(vm, sig_oid, "aborted") == Some(JsWord::TRUE) {
        return Some(get_obj_word_prop(vm, sig_oid, "reason").unwrap_or(JsWord::UNDEFINED));
    }
    None
}

// =========================================================================
// TextEncoder & TextDecoder
// =========================================================================

fn init_text_encoder(vm: &mut RegVm, inst: JsWord) -> Result<JsWord, JsTrap> {
    let kind_w = vm.alloc_str("TextEncoder".to_string());
    let enc_w = vm.alloc_str("utf-8".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kind_w)?;
    vm.set_obj_prop_name(inst, "encoding", enc_w)?;
    Ok(inst)
}

fn call_text_encoder_method(
    vm: &mut RegVm,
    name: &str,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    match name {
        "encode" => {
            let text = args
                .first()
                .copied()
                .filter(|&w| w != JsWord::UNDEFINED)
                .map(|w| vm.format_word(w))
                .unwrap_or_default();
            vm.check_heap()?;
            let id = vm.u8arrays.len() as u32;
            vm.u8arrays.push(text.into_bytes());
            Ok(JsWord::from_u8a_id(id))
        }
        "encodeInto" => {
            let text = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let Some(uid) = args.get(1).and_then(|w| w.as_u8a_id()) else {
                return Err(JsTrap::TypeError("encodeInto requires Uint8Array destination".to_string()));
            };
            let mut read: usize = 0;
            let mut written: usize = 0;
            if let Some(dst) = vm.u8arrays.get_mut(uid as usize) {
                for ch in text.chars() {
                    let mut buf = [0u8; 4];
                    let enc = ch.encode_utf8(&mut buf).as_bytes();
                    if written.saturating_add(enc.len()) > dst.len() {
                        break;
                    }
                    if let Some(slice) = dst.get_mut(written..written.saturating_add(enc.len())) {
                        slice.copy_from_slice(enc);
                    }
                    written = written.saturating_add(enc.len());
                    read = read.saturating_add(ch.len_utf16());
                }
            }
            let out = vm.alloc_obj(None)?;
            vm.set_obj_prop_name(out, "read", JsWord::from_int(read as i32))?;
            vm.set_obj_prop_name(out, "written", JsWord::from_int(written as i32))?;
            Ok(out)
        }
        _ => Err(JsTrap::TypeError(format!("unknown TextEncoder.{name}"))),
    }
}

fn init_text_decoder(vm: &mut RegVm, inst: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let raw_label = args
        .first()
        .copied()
        .filter(|&w| w != JsWord::UNDEFINED)
        .map(|w| vm.format_word(w).trim().to_ascii_lowercase())
        .unwrap_or_else(|| "utf-8".to_string());
    let encoding = match raw_label.as_str() {
        "utf-8" | "utf8" | "unicode-1-1-utf-8" => "utf-8",
        "ascii" | "us-ascii" | "latin1" | "iso-8859-1" | "windows-1252" => "windows-1252",
        _ => return Err(JsTrap::TypeError(format!("unsupported TextDecoder encoding: {raw_label}"))),
    };
    let mut fatal = false;
    let mut ignore_bom = false;
    if let Some(opts_oid) = args.get(1).and_then(|w| w.as_obj_id()) {
        if let Some(fw) = get_obj_word_prop(vm, opts_oid, "fatal") {
            fatal = vm.is_truthy(fw);
        }
        if let Some(bw) = get_obj_word_prop(vm, opts_oid, "ignoreBOM") {
            ignore_bom = vm.is_truthy(bw);
        }
    }
    let kind_w = vm.alloc_str("TextDecoder".to_string());
    let enc_w = vm.alloc_str(encoding.to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kind_w)?;
    vm.set_obj_prop_name(inst, "encoding", enc_w)?;
    vm.set_obj_prop_name(inst, "fatal", JsWord::from_bool(fatal))?;
    vm.set_obj_prop_name(inst, "ignoreBOM", JsWord::from_bool(ignore_bom))?;
    Ok(inst)
}

fn call_text_decoder_method(
    vm: &mut RegVm,
    oid: u32,
    name: &str,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    if name != "decode" {
        return Err(JsTrap::TypeError(format!("unknown TextDecoder.{name}")));
    }
    let Some(&input) = args.first().filter(|&&w| !w.is_nullish()) else {
        return Ok(vm.alloc_str(String::new()));
    };
    let bytes: Vec<u8> = if let Some(uid) = input.as_u8a_id() {
        vm.u8arrays.get(uid as usize).cloned().unwrap_or_default()
    } else if let Some(aid) = input.as_arr_id() {
        vm.arrays
            .get(aid as usize)
            .map(|a| a.iter().map(|&w| (vm.to_num(w) as i32 & 0xFF) as u8).collect())
            .unwrap_or_default()
    } else {
        return Err(JsTrap::TypeError("TextDecoder.decode requires Uint8Array".to_string()));
    };

    let encoding = get_obj_str_prop(vm, oid, "encoding").unwrap_or_else(|| "utf-8".to_string());
    let fatal = get_obj_word_prop(vm, oid, "fatal") == Some(JsWord::TRUE);
    let ignore_bom = get_obj_word_prop(vm, oid, "ignoreBOM") == Some(JsWord::TRUE);

    let decoded = if encoding == "utf-8" {
        let slice = if !ignore_bom && bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            bytes.get(3..).unwrap_or(&[])
        } else {
            bytes.as_slice()
        };
        if fatal {
            String::from_utf8(slice.to_vec())
                .map_err(|_| JsTrap::TypeError("invalid UTF-8 byte sequence".to_string()))?
        } else {
            String::from_utf8_lossy(slice).into_owned()
        }
    } else {
        bytes.into_iter().map(char::from).collect()
    };
    Ok(vm.alloc_str(decoded))
}

// =========================================================================
// XMLHttpRequest
// =========================================================================

fn init_xhr(vm: &mut RegVm, inst: JsWord) -> Result<JsWord, JsTrap> {
    vm.check_heap()?;
    let hdr_mid = vm.maps.len() as u32;
    vm.maps.push(Vec::new());
    let kind_w = vm.alloc_str("XMLHttpRequest".to_string());
    let empty_w = vm.alloc_str(String::new());
    vm.set_obj_prop_name(inst, KEY_KIND, kind_w)?;
    vm.set_obj_prop_name(inst, KEY_XHR_METHOD, empty_w)?;
    vm.set_obj_prop_name(inst, KEY_XHR_URL, empty_w)?;
    vm.set_obj_prop_name(inst, KEY_XHR_ABORTED, JsWord::FALSE)?;
    vm.set_obj_prop_name(inst, KEY_XHR_HEADERS, JsWord::from_map_id(hdr_mid))?;
    vm.set_obj_prop_name(inst, "readyState", JsWord::from_int(0))?;
    vm.set_obj_prop_name(inst, "status", JsWord::from_int(0))?;
    vm.set_obj_prop_name(inst, "statusText", empty_w)?;
    vm.set_obj_prop_name(inst, "responseText", empty_w)?;
    vm.set_obj_prop_name(inst, "response", empty_w)?;
    vm.set_obj_prop_name(inst, "responseURL", empty_w)?;
    vm.set_obj_prop_name(inst, "onload", JsWord::NULL)?;
    vm.set_obj_prop_name(inst, "onerror", JsWord::NULL)?;
    vm.set_obj_prop_name(inst, "onabort", JsWord::NULL)?;
    vm.set_obj_prop_name(inst, "onreadystatechange", JsWord::NULL)?;
    Ok(inst)
}

fn call_xhr_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "open" => {
            let method = args
                .first()
                .map(|&w| vm.format_word(w).trim().to_ascii_uppercase())
                .unwrap_or_default();
            if !matches!(method.as_str(), "GET" | "POST" | "PUT" | "DELETE" | "HEAD" | "PATCH" | "OPTIONS") {
                return Err(JsTrap::TypeError(format!("unsupported XHR method: {method}")));
            }
            let raw_url = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            let mw = vm.alloc_str(method);
            let uw = vm.alloc_str(raw_url);
            let empty_w = vm.alloc_str(String::new());
            vm.set_obj_prop_name(recv, KEY_XHR_METHOD, mw)?;
            vm.set_obj_prop_name(recv, KEY_XHR_URL, uw)?;
            vm.set_obj_prop_name(recv, KEY_XHR_ABORTED, JsWord::FALSE)?;
            vm.set_obj_prop_name(recv, "readyState", JsWord::from_int(1))?;
            vm.set_obj_prop_name(recv, "status", JsWord::from_int(0))?;
            vm.set_obj_prop_name(recv, "statusText", empty_w)?;
            vm.set_obj_prop_name(recv, "responseText", empty_w)?;
            vm.set_obj_prop_name(recv, "response", empty_w)?;
            fire_xhr_handler(vm, recv, oid, "onreadystatechange", "readystatechange", doc)?;
            Ok(JsWord::UNDEFINED)
        }
        "setRequestHeader" => {
            if get_obj_word_prop(vm, oid, "readyState").and_then(|w| w.as_int()) != Some(1) {
                return Err(JsTrap::TypeError("XHR must be OPENED for setRequestHeader".to_string()));
            }
            let hk = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let hv = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            if hk.bytes().any(|b| b == b'\r' || b == b'\n') || hv.bytes().any(|b| b == b'\r' || b == b'\n') {
                return Err(JsTrap::TypeError("invalid XHR header characters".to_string()));
            }
            if let Some(mid) = get_obj_word_prop(vm, oid, KEY_XHR_HEADERS).and_then(|w| w.as_map_id()) {
                let kw = vm.alloc_str(hk.to_ascii_lowercase());
                let vw = vm.alloc_str(hv);
                if let Some(m) = vm.maps.get_mut(mid as usize) {
                    m.push((kw, vw));
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "abort" => {
            vm.set_obj_prop_name(recv, KEY_XHR_ABORTED, JsWord::TRUE)?;
            vm.set_obj_prop_name(recv, "readyState", JsWord::from_int(0))?;
            vm.set_obj_prop_name(recv, "status", JsWord::from_int(0))?;
            fire_xhr_handler(vm, recv, oid, "onabort", "abort", doc)?;
            Ok(JsWord::UNDEFINED)
        }
        "send" => {
            if get_obj_word_prop(vm, oid, "readyState").and_then(|w| w.as_int()) != Some(1) {
                return Err(JsTrap::TypeError("XHR must be opened before send".to_string()));
            }
            if get_obj_word_prop(vm, oid, KEY_XHR_ABORTED) == Some(JsWord::TRUE) {
                return Ok(JsWord::UNDEFINED);
            }
            let raw = get_obj_str_prop(vm, oid, KEY_XHR_URL).unwrap_or_default();
            let resolved = resolve_page_url(&vm.page_url, &raw);
            vm.egress_attempts.push(resolved.clone());
            if raw.contains("..") || raw.to_ascii_lowercase().contains("%2e%2e") {
                return Err(JsTrap::EgressBlocked(format!("path_smuggling:{raw}")));
            }
            if raw.to_ascii_lowercase().contains("tok_") {
                return Err(JsTrap::EgressBlocked(format!("secret_prefix:{raw}")));
            }
            let clean = check_url_hygiene(&resolved)?;
            let is_same_origin_fixture = (vm.fixtures.contains_key(&clean) || vm.fixtures.contains_key(&raw))
                && url_origin(&vm.page_url).is_some_and(|orig| url_origin(&clean) == Some(orig));
            if !vm.policy.net.allowed_hosts.is_empty()
                || (vm.fetch_hook.is_none() && !is_same_origin_fixture)
            {
                let _ = check_egress_url(&clean, &vm.policy.net)?;
            }
            let outcome: Result<String, String> =
                if let Some(fix) = vm.fixtures.get(&clean).or_else(|| vm.fixtures.get(&raw)).cloned() {
                    Ok(fix)
                } else if let Some(hook) = vm.fetch_hook.clone() {
                    (hook.0)(&clean)
                } else {
                    Ok("OK".to_string())
                };
            match outcome {
                Ok(body) => {
                    let bw = vm.alloc_str(body);
                    let ok_txt = vm.alloc_str("OK".to_string());
                    let url_w = vm.alloc_str(clean);
                    vm.set_obj_prop_name(recv, "status", JsWord::from_int(200))?;
                    vm.set_obj_prop_name(recv, "statusText", ok_txt)?;
                    vm.set_obj_prop_name(recv, "responseText", bw)?;
                    vm.set_obj_prop_name(recv, "response", bw)?;
                    vm.set_obj_prop_name(recv, "responseURL", url_w)?;
                    vm.set_obj_prop_name(recv, "readyState", JsWord::from_int(4))?;
                    fire_xhr_handler(vm, recv, oid, "onreadystatechange", "readystatechange", doc.as_deref_mut())?;
                    fire_xhr_handler(vm, recv, oid, "onload", "load", doc)?;
                }
                Err(err) => {
                    let ew = vm.alloc_str(err);
                    let empty = vm.alloc_str(String::new());
                    vm.set_obj_prop_name(recv, "status", JsWord::from_int(0))?;
                    vm.set_obj_prop_name(recv, "statusText", ew)?;
                    vm.set_obj_prop_name(recv, "responseText", empty)?;
                    vm.set_obj_prop_name(recv, "response", empty)?;
                    vm.set_obj_prop_name(recv, "readyState", JsWord::from_int(4))?;
                    fire_xhr_handler(vm, recv, oid, "onreadystatechange", "readystatechange", doc.as_deref_mut())?;
                    fire_xhr_handler(vm, recv, oid, "onerror", "error", doc)?;
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "getResponseHeader" => {
            let h = args.first().map(|&w| vm.format_word(w).to_ascii_lowercase()).unwrap_or_default();
            let done = get_obj_word_prop(vm, oid, "readyState").and_then(|w| w.as_int()) == Some(4);
            let ok = get_obj_word_prop(vm, oid, "status").and_then(|w| w.as_int()) == Some(200);
            if done && ok && h == "content-type" {
                Ok(vm.alloc_str("text/plain; charset=utf-8".to_string()))
            } else {
                Ok(JsWord::NULL)
            }
        }
        "getAllResponseHeaders" => {
            let done = get_obj_word_prop(vm, oid, "readyState").and_then(|w| w.as_int()) == Some(4);
            let ok = get_obj_word_prop(vm, oid, "status").and_then(|w| w.as_int()) == Some(200);
            let out = if done && ok { "content-type: text/plain; charset=utf-8\r\n" } else { "" };
            Ok(vm.alloc_str(out.to_string()))
        }
        _ => Err(JsTrap::TypeError(format!("unknown XMLHttpRequest.{name}"))),
    }
}

fn fire_xhr_handler(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    prop: &str,
    event_type: &str,
    doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let Some(handler) = get_obj_word_prop(vm, oid, prop) else {
        return Ok(());
    };
    if handler.as_func_id().is_none() && handler.as_nat_id().is_none() {
        return Ok(());
    }
    let ev = vm.alloc_obj(None)?;
    let ty = vm.alloc_str(event_type.to_string());
    vm.set_obj_prop_name(ev, "type", ty)?;
    vm.set_obj_prop_name(ev, "target", recv)?;
    let _ = vm.call_word(handler, recv, &[ev], doc)?;
    Ok(())
}

// =========================================================================
// Date instance helper
// =========================================================================

fn init_date(vm: &mut RegVm, inst: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let ms = match args.first().copied().filter(|&w| w != JsWord::UNDEFINED) {
        Some(arg) => vm.to_num(arg),
        None => unix_epoch_ms().floor(),
    };
    let kind_w = vm.alloc_str("Date".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kind_w)?;
    vm.set_obj_prop_name(inst, KEY_DATE_MS, JsWord::from_f64(ms))?;
    Ok(inst)
}

fn call_date_method(vm: &mut RegVm, oid: u32, name: &str) -> Result<JsWord, JsTrap> {
    let ms = get_obj_word_prop(vm, oid, KEY_DATE_MS)
        .and_then(|w| w.as_f64())
        .unwrap_or(f64::NAN);
    match name {
        "getTime" | "valueOf" => Ok(JsWord::from_f64(ms)),
        "toISOString" => Ok(vm.alloc_str(format_epoch_ms_iso(ms))),
        _ => Err(JsTrap::TypeError(format!("unknown Date.{name}"))),
    }
}

fn format_epoch_ms_iso(ms: f64) -> String {
    if !ms.is_finite() {
        return "Invalid Date".to_string();
    }
    let total_ms = ms as i64;
    let total_secs = total_ms.div_euclid(1_000);
    let rem_ms = total_ms.rem_euclid(1_000);
    let days = total_secs.div_euclid(86_400);
    let day_secs = total_secs.rem_euclid(86_400);
    let hour = day_secs / 3_600;
    let min = (day_secs % 3_600) / 60;
    let sec = day_secs % 60;
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.{rem_ms:03}Z")
}

fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z.saturating_add(719_468);
    let era = if z >= 0 { z } else { z.saturating_sub(146_096) } / 146_097;
    let doe = (z.saturating_sub(era.saturating_mul(146_097))) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64).saturating_add(era.saturating_mul(400));
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if m <= 2 { y.saturating_add(1) } else { y };
    (year, m as u32, d as u32)
}

// =========================================================================
// Shared ShapeObj slot lookup helpers
// =========================================================================

fn get_obj_word_prop(vm: &RegVm, oid: u32, prop: &str) -> Option<JsWord> {
    let sym = vm.syms.get(prop)?;
    let obj = vm.objects.get(oid as usize)?;
    let slot = vm.shapes.lookup(obj.shape, sym)?;
    obj.slots.get(usize::from(slot)).copied()
}

fn get_obj_str_prop(vm: &RegVm, oid: u32, prop: &str) -> Option<String> {
    let sid = get_obj_word_prop(vm, oid, prop)?.as_str_id()?;
    vm.strings.get(sid as usize).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zero_js_dom::{JsPolicy, JsVal, NetCapability};

    #[test]
    fn url_and_url_search_params_round_trip_counterfactual() {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        let out = vm
            .eval_ts(r#"
const u = new URL("/watch?v=abc123&list=PL+1#t=42", "https://www.youtube.com/feed/subscriptions");
const before = u.searchParams.get("v") + "|" + u.searchParams.get("list") + "|" + u.searchParams.has("foo");
u.searchParams.set("v", "xyz 99");
u.searchParams.set("foo", "bar");
const after = u.origin + "|" + u.pathname + "|" + u.search + "|" + u.hash + "|" + u.searchParams.toString();

const p = new URLSearchParams("a=1&b=hello+world&a=2");
const pBefore = p.get("a") + "|" + p.get("b") + "|" + p.has("b");
p.set("a", "9");
const pAfter = p.toString();
before + "::" + after + "::" + pBefore + "::" + pAfter
"#)
            .expect("URL + URLSearchParams");
        let got = vm.word_to_jsval(out);
        assert_eq!(
            got,
            JsVal::Str(
                "abc123|PL 1|false::https://www.youtube.com|/watch|?v=xyz+99&list=PL+1&foo=bar|#t=42|v=xyz+99&list=PL+1&foo=bar::1|hello world|true::a=9&b=hello+world"
                    .to_string()
            )
        );

        let mut vm_cf = RegVm::new(JsPolicy::default());
        vm_cf.install_web_apis();
        let cf = vm_cf
            .eval_ts(r#"new URL("/watch?v=abc123", "https://www.youtube.com/").searchParams.toString()"#)
            .expect("counterfactual url");
        assert_ne!(got, vm_cf.word_to_jsval(cf));

        let bad = vm.eval_ts(r#"new URL("not_a_valid_url")"#);
        assert!(matches!(bad, Err(JsTrap::TypeError(_))));
    }

    #[test]
    fn text_encoder_and_decoder_utf8_round_trip_counterfactual() {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        let src = r#"
const enc = new TextEncoder();
const dec = new TextDecoder("utf-8");
const sample = "BlindOS caf\u00E9 \u{1F680}";
const bytes = enc.encode(sample);
const back = dec.decode(bytes);
const exactUtf8 = bytes[11] === 0xC3 && bytes[12] === 0xA9 && bytes[14] === 0xF0 && bytes[17] === 0x80;
(back === sample && exactUtf8) + "|" + bytes.length + "|" + enc.encoding + "|" + dec.encoding
"#;
        let out = vm.eval_ts(src).expect("TextEncoder/TextDecoder round-trip");
        // "BlindOS " (8) + "caf\u{00E9}" (5 bytes) + " " (1) + "\u{1F680}" (4 bytes) = 18 bytes
        assert_eq!(
            vm.word_to_jsval(out),
            JsVal::Str("true|18|utf-8|utf-8".to_string())
        );

        let ascii_only = vm
            .eval_ts(r#"new TextEncoder().encode("BlindOS").length"#)
            .expect("ascii len");
        assert_ne!(vm.word_to_jsval(out), vm.word_to_jsval(ascii_only));

        // Counterfactual: fatal TextDecoder rejects invalid UTF-8 bytes
        let fatal_err = vm.eval_ts(r#"
const d = new TextDecoder("utf-8", { fatal: true });
d.decode(new Uint8Array([0xFF, 0xFE]));
"#);
        assert!(matches!(fatal_err, Err(JsTrap::TypeError(_))));
    }

    #[test]
    fn abort_controller_and_xhr_and_fetch_signal_counterfactual() {
        let mut vm = RegVm::new(JsPolicy {
            net: NetCapability { allowed_hosts: vec!["api.blindlabs.test".to_string()] },
            ..JsPolicy::default()
        });
        vm.install_web_apis();
        vm.set_page_url("https://api.blindlabs.test/app");
        vm.register_fetch_fixture("https://api.blindlabs.test/v1/status", "{\"ok\":true,\"v\":7}");

        let out = vm
            .eval_ts(r#"
const ctrl = new AbortController();
let abortedEvents = 0;
ctrl.signal.addEventListener("abort", () => { abortedEvents = abortedEvents + 1; });
const beforeAbort = ctrl.signal.aborted;
ctrl.abort("user_cancel");
const afterAbort = ctrl.signal.aborted;

let fetchRejected = "";
fetch("/v1/status", { signal: ctrl.signal }).catch((r) => { fetchRejected = "" + r; });

let xhrLoaded = "";
const xhr = new XMLHttpRequest();
xhr.onload = () => { xhrLoaded = xhr.status + ":" + xhr.responseText; };
xhr.open("GET", "/v1/status");
xhr.send();
"#)
            .expect("abort + xhr eval");
        let _ = out;
        let summary = vm
            .eval_ts(r#"beforeAbort + "|" + afterAbort + "|" + abortedEvents + "|" + fetchRejected + "|" + xhrLoaded"#)
            .expect("read summary");
        assert_eq!(
            vm.word_to_jsval(summary),
            JsVal::Str("false|true|1|user_cancel|200:{\"ok\":true,\"v\":7}".to_string())
        );

        // Counterfactual: unaborted fetch succeeds with status 200
        let mut vm_ok = RegVm::new(JsPolicy {
            net: NetCapability { allowed_hosts: vec!["api.blindlabs.test".to_string()] },
            ..JsPolicy::default()
        });
        vm_ok.install_web_apis();
        vm_ok.set_page_url("https://api.blindlabs.test/app");
        vm_ok.register_fetch_fixture("https://api.blindlabs.test/v1/status", "{\"ok\":true,\"v\":7}");
        vm_ok
            .eval_ts(r#"
let body = "";
const c2 = new AbortController();
fetch("/v1/status", { signal: c2.signal }).then((r) => r.text()).then((t) => { body = t; });
"#)
            .expect("unaborted fetch");
        let body = vm_ok.eval_ts("body").expect("read body");
        assert_eq!(vm_ok.word_to_jsval(body), JsVal::Str("{\"ok\":true,\"v\":7}".to_string()));
        assert_ne!(vm.word_to_jsval(summary), vm_ok.word_to_jsval(body));

        // Security invariant: XHR blocks tok_ and disallowed hosts
        let bad_tok = vm.eval_ts(r#"const x = new XMLHttpRequest(); x.open("GET", "https://api.blindlabs.test/tok_leak"); x.send();"#);
        assert!(matches!(bad_tok, Err(JsTrap::EgressBlocked(_))));
        let bad_host = vm.eval_ts(r#"const x = new XMLHttpRequest(); x.open("GET", "https://evil.test/data"); x.send();"#);
        assert!(matches!(bad_host, Err(JsTrap::EgressBlocked(_))));
    }

    #[test]
    fn promise_race_finally_date_performance_and_raf_counterfactual() {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        vm.eval_ts(r#"
let finFulfill = "";
let finReject = "";
let raceWin = "";
let rafCalled = 0;
let rafCancelled = 0;

Promise.resolve("ok42")
  .finally(() => { finFulfill = finFulfill + "F>"; })
  .then((v) => { finFulfill = finFulfill + v; });

Promise.reject("err99")
  .finally(() => { finReject = finReject + "F>"; })
  .catch((e) => { finReject = finReject + e; });

const slow = new Promise((res) => setTimeout(() => res("slow"), 50));
const fast = new Promise((res) => setTimeout(() => res("fast"), 5));
Promise.race([slow, fast]).then((w) => { raceWin = w; });

const id1 = requestAnimationFrame((ts) => { if (ts >= 0) { rafCalled = 1; } });
const id2 = requestAnimationFrame(() => { rafCancelled = 1; });
cancelAnimationFrame(id2);
"#)
            .expect("async apis");
        let res = vm
            .eval_ts(r#"finFulfill + "|" + finReject + "|" + raceWin + "|" + rafCalled + "|" + rafCancelled + "|" + (Date.now() > 1700000000000) + "|" + (performance.now() >= 0)"#)
            .expect("read async results");
        assert_eq!(
            vm.word_to_jsval(res),
            JsVal::Str("F>ok42|F>err99|fast|1|0|true|true".to_string())
        );

        // Counterfactual: throwing inside finally overrides fulfilled value with rejection
        let mut vm_cf = RegVm::new(JsPolicy::default());
        vm_cf.install_web_apis();
        vm_cf
            .eval_ts(r#"
let caught = "";
Promise.resolve("ok")
  .finally(() => { throw "cleanup_boom"; })
  .then(() => { caught = "wrong"; })
  .catch((e) => { caught = "caught:" + e; });
"#)
            .expect("finally throw");
        let c = vm_cf.eval_ts("caught").expect("read caught");
        assert_eq!(vm_cf.word_to_jsval(c), JsVal::Str("caught:cleanup_boom".to_string()));
        assert_ne!(vm.word_to_jsval(res), vm_cf.word_to_jsval(c));

        // Monotonicity check on performance.now()
        let mono = vm
            .eval_ts(r#"const t1 = performance.now(); const t2 = performance.now(); t2 >= t1"#)
            .expect("perf mono");
        assert_eq!(vm.word_to_jsval(mono), JsVal::Bool(true));
    }
}
