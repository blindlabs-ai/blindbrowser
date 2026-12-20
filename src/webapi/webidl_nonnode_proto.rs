//! Lazy WebIDL prototype materialization, brand checks, and runtime arity/coercion guards
//! across all 289 interfaces in `WEBIDL_ALL_IFACE_ACCESSORS` and `WEBIDL_METHODS`.

use super::reg_webapi::{class_webidl_iface, ensure_sys_dispatch_class, webapi_elem_iface_name};
use super::webapi_abort_ws::{get_abort_signal_slot, set_abort_signal_slot, KEY_CTRL_SIGNAL};
use super::webapi_dom_proto::{dispatch_dom_proto_get, dispatch_dom_proto_set, is_detached_dom_kind};
use super::webapi_events::{get_ev_slot, get_obj_str_prop, set_ev_slot};
use super::webapi_geom::get_range_slot;
use super::webapi_headers_usp::read_kv_entries;
use super::webapi_token_list::{set_dom_token_list_value, KEY_TL_LENGTH, KEY_TL_VALUE};
use super::webapi_tree_walker::{get_tw_slot, tw_slot_key};
use super::webapi_url::{get_url_prop, set_url_prop};
use super::webidl_meta::{
    is_webidl_member_for_iface, unscopable_spans_for_iface, webidl_check_receiver, ReceiverCheck,
};
use super::webidl_table::{
    find_iface_idx, pool_str, webidl_call_arity_and_coerce, webidl_op_sig,
    WEBIDL_ALL_IFACE_ACCESSORS, WEBIDL_CONSTANTS, WEBIDL_DAG_ROWS, WEBIDL_METHODS,
    WEBIDL_PUT_FORWARDS, WEBIDL_VALUE_ITERABLES,
};
use crate::constants::vm_sentinels::SENTINEL_PROTO;
use crate::constants::webapi::{
    CLS_CUSTOM_ELEMENTS, CLS_LOCAL_STORAGE, CLS_PERFORMANCE, CLS_SESSION_STORAGE,
    KEY_HDR_ENTRIES, KEY_KIND, KEY_NNM_ELEM, KEY_USP_ENTRIES,
};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_bytecode::{CallSite, Inst, RegOp, RegProto, RegProtoCode};
use crate::reg_vm::{BuiltInProtoKind, RegClosure, RegVm};
use crate::zero_js_ast::JsTrap;
use std::sync::Arc;

pub(crate) const WEBIDL_GET_PREFIX: &str = "\x01widl_get:";
pub(crate) const WEBIDL_SET_PREFIX: &str = "\x01widl_set:";

/// Throws a real JS `TypeError` object when `catch_depth > 0` (preserving `JsTrap::TypeError`
/// when uncaught so Rust trap assertions stay intact). Never used for primordial tamper traps.
pub(crate) fn throw_webidl_type_error<T>(vm: &mut RegVm, msg: String) -> Result<T, JsTrap> {
    if vm.catch_depth > 0 {
        let mw = vm.alloc_str(msg.clone());
        let err = vm.alloc_error_obj("TypeError", &[mw])?;
        vm.last_exc = err;
        return Err(JsTrap::RuntimeError(format!("TypeError: {msg}")));
    }
    Err(JsTrap::TypeError(msg))
}

/// Returns the WebIDL interface name declared directly on `cid` (NOT walking parent classes),
/// so subclasses such as `HTMLDocument` stay clean and inherit `Document.prototype` accessors.
pub(crate) fn own_webidl_iface(vm: &RegVm, cid: u32) -> Option<&'static str> {
    let spec = vm.classes.get(cid as usize)?;
    let raw = vm.syms.resolve(spec.name);
    let own = raw.strip_prefix('\x01').unwrap_or(raw);
    find_iface_idx(own).map(|idx| pool_str(WEBIDL_DAG_ROWS[idx].0))
}

/// Returns the interned `SymId` for `Symbol.toStringTag` if already materialized.
pub(crate) fn to_string_tag_sym_opt(vm: &RegVm) -> Option<SymId> {
    let kw = *vm.well_known_syms.get("toStringTag")?;
    let key = vm.format_word(kw);
    vm.syms.get(&key)
}

fn to_string_tag_sym_mut(vm: &mut RegVm) -> Result<Option<SymId>, JsTrap> {
    let Some(kw) = vm.get_symbol_static_prop("toStringTag")? else {
        return Ok(None);
    };
    let key = vm.format_word(kw);
    Ok(Some(vm.syms.intern(&key)))
}

pub(super) fn ensure_unscopables_sym_mut(vm: &mut RegVm) -> Result<SymId, JsTrap> {
    let kw = if let Some(&w) = vm.well_known_syms.get("unscopables") {
        w
    } else {
        let w = vm.alloc_symbol(Some("Symbol.unscopables".to_string()))?;
        vm.well_known_syms.insert("unscopables".to_string(), w);
        w
    };
    let key = vm.format_word(kw);
    Ok(vm.syms.intern(&key))
}

fn unscopables_sym_opt(vm: &RegVm) -> Option<SymId> {
    let kw = *vm.well_known_syms.get("unscopables")?;
    let key = vm.format_word(kw);
    vm.syms.get(&key)
}

fn install_iterable_on_proto(vm: &mut RegVm, oid: u32, iface: &str) -> Result<(), JsTrap> {
    let is_val_iter = find_iface_idx(iface)
        .is_some_and(|idx| WEBIDL_VALUE_ITERABLES.contains(&(idx as u16)));
    let is_indexed_col = iface == "HTMLCollection";
    if !is_val_iter && !is_indexed_col {
        return Ok(());
    }
    let iter_kw = vm.get_symbol_static_prop("iterator")?;
    let iter_sym = iter_kw.map(|kw| {
        let key = vm.format_word(kw);
        vm.syms.intern(&key)
    });
    let already = iter_sym.is_some_and(|sym| {
        vm.objects
            .get(oid as usize)
            .is_some_and(|o| vm.shapes.lookup(o.shape, sym).is_some())
    });
    if already {
        return Ok(());
    }
    let Some(arr_poid) = vm
        .resolve_proto_prop_mut(JsWord::from_host(HostBuiltin::Array))?
        .and_then(|w| w.as_obj_id())
    else {
        return Ok(());
    };
    if is_val_iter {
        for m in ["entries", "keys", "values", "forEach"] {
            let sym = vm.syms.intern(m);
            let has = vm
                .objects
                .get(oid as usize)
                .is_some_and(|o| vm.shapes.lookup(o.shape, sym).is_some());
            if !has {
                if let Some(fn_w) = vm.get_builtin_proto_method_mut(arr_poid, m)? {
                    vm.set_sealed_proto_slot(oid, sym, fn_w)?;
                    vm.set_prop_flags(oid, sym, 0);
                }
            }
        }
    }
    if let Some(sym) = iter_sym {
        if let Some(val_w) = vm.get_builtin_proto_method_mut(arr_poid, "values")? {
            vm.set_sealed_proto_slot(oid, sym, val_w)?;
            vm.set_prop_flags(oid, sym, 1 | 2);
        }
    }
    Ok(())
}

fn install_unscopables_on_proto(vm: &mut RegVm, oid: u32, iface: &str) -> Result<(), JsTrap> {
    let spans = unscopable_spans_for_iface(iface);
    if spans.is_empty() {
        return Ok(());
    }
    let sym = ensure_unscopables_sym_mut(vm)?;
    let has = vm
        .objects
        .get(oid as usize)
        .is_some_and(|o| vm.shapes.lookup(o.shape, sym).is_some());
    if has {
        return Ok(());
    }
    let obj = vm.alloc_obj_with_proto(None, None, false, false)?;
    vm.set_obj_prop_name(obj, SENTINEL_PROTO, JsWord::NULL)?;
    for &sp in spans {
        vm.set_own_slot_name(obj, pool_str(sp), JsWord::TRUE)?;
    }
    vm.set_sealed_proto_slot(oid, sym, obj)?;
    vm.set_prop_flags(oid, sym, 1 | 2);
    Ok(())
}

/// Allocates a getter/setter host-hook closure targeting `hook_name` on the system dispatch class.
pub(super) fn alloc_proto_accessor_fn(
    vm: &mut RegVm,
    hook_name: String,
    is_setter: bool,
) -> Result<JsWord, JsTrap> {
    let hook_sym = vm.syms.intern(&hook_name);
    let sys_cid = ensure_sys_dispatch_class(vm);
    let sys_w = JsWord::from_class_id(sys_cid);
    let param_count = u8::from(is_setter);
    let mut code = RegProtoCode::empty(param_count, false, false, None);
    code.reg_count = 8;
    if is_setter {
        code.ops = vec![
            Inst::abc(RegOp::Move, 3, 0, 0),
            Inst::abc(RegOp::Move, 4, 1, 0),
            Inst::abx(RegOp::LoadConst, 2, 0),
            Inst::abc(RegOp::CallMethod, 5, 2, 0),
            Inst::abc(RegOp::Return, 5, 0, 0),
        ];
        code.call_sites = vec![CallSite { sym: hook_sym, argc: 2, optional: false }];
    } else {
        code.ops = vec![
            Inst::abc(RegOp::Move, 2, 0, 0),
            Inst::abx(RegOp::LoadConst, 1, 0),
            Inst::abc(RegOp::CallMethod, 3, 1, 0),
            Inst::abc(RegOp::Return, 3, 0, 0),
        ];
        code.call_sites = vec![CallSite { sym: hook_sym, argc: 1, optional: false }];
    }
    code.consts = vec![sys_w];
    let pid = vm.protos.len() as u32;
    vm.protos.push(RegProto { code: Arc::new(code), prop_sites: Vec::new() });
    let fid = vm.closures.len() as u32;
    vm.closures.push(RegClosure { proto_id: pid, upvals: Vec::new(), props_obj: None });
    Ok(JsWord::from_func_id(fid))
}

/// Lazily populates `poid` (`Interface.prototype`) with `Symbol.toStringTag` and all own
/// `WEBIDL_ALL_IFACE_ACCESSORS` entries for `cid`, plus any parent `WebClass` prototypes.
/// Never called during `BrowserTab::new` / `install_web_apis` so startup IC paths stay cold.
pub(crate) fn ensure_webidl_iface_proto(
    vm: &mut RegVm,
    cid: u32,
    poid: u32,
) -> Result<(), JsTrap> {
    let mut cur_poid = Some(poid);
    let mut cur_cid = Some(cid);
    for _ in 0..16 {
        let (Some(oid), Some(c)) = (cur_poid, cur_cid) else {
            break;
        };
        if let Some(iface) = own_webidl_iface(vm, c) {
            let already = to_string_tag_sym_opt(vm).is_some_and(|tag_sym| {
                vm.objects
                    .get(oid as usize)
                    .is_some_and(|o| vm.shapes.lookup(o.shape, tag_sym).is_some())
            });
            if !already {
                if let Some(tag_sym) = to_string_tag_sym_mut(vm)? {
                    let has_tag = vm
                        .objects
                        .get(oid as usize)
                        .is_some_and(|o| vm.shapes.lookup(o.shape, tag_sym).is_some());
                    if !has_tag {
                        let tag_val = vm.alloc_str(iface.to_string());
                        vm.set_sealed_proto_slot(oid, tag_sym, tag_val)?;
                        vm.set_prop_flags(oid, tag_sym, 1 | 2);
                    }
                }
                if let Some(idx) = find_iface_idx(iface) {
                    let start = WEBIDL_ALL_IFACE_ACCESSORS
                        .partition_point(|&(i, _, _)| usize::from(i) < idx);
                    for &(i, span, has_setter) in &WEBIDL_ALL_IFACE_ACCESSORS[start..] {
                        if usize::from(i) != idx {
                            break;
                        }
                        let prop = pool_str(span);
                        let sym = vm.syms.intern(prop);
                        if vm.get_accessor(oid, sym).is_none() {
                            vm.set_sealed_proto_slot(oid, sym, JsWord::UNDEFINED)?;
                            let getter = alloc_proto_accessor_fn(
                                vm,
                                format!("{WEBIDL_GET_PREFIX}{iface}:{prop}"),
                                false,
                            )?;
                            let setter = if has_setter {
                                alloc_proto_accessor_fn(
                                    vm,
                                    format!("{WEBIDL_SET_PREFIX}{iface}:{prop}"),
                                    true,
                                )?
                            } else {
                                JsWord::UNDEFINED
                            };
                            vm.set_accessor(oid, sym, getter, setter);
                        }
                    }
                }
            }
            install_unscopables_on_proto(vm, oid, iface)?;
            install_iterable_on_proto(vm, oid, iface)?;
        }
        let next_oid = vm.objects.get(oid as usize).and_then(|o| o.proto);
        cur_poid = next_oid;
        cur_cid = next_oid.and_then(|noid| match vm.builtin_proto_kinds.get(&noid) {
            Some(&BuiltInProtoKind::WebClass(pcid)) => Some(pcid),
            _ => None,
        });
    }
    Ok(())
}

/// Scans `WEBIDL_METHODS` + `WEBIDL_STR_POOL` for an own method declared on `cid`.
pub(crate) fn lookup_webidl_own_method(vm: &RegVm, cid: u32, name: &str) -> Option<&'static str> {
    let iface = own_webidl_iface(vm, cid)?;
    let idx = find_iface_idx(iface)?;
    let start = WEBIDL_METHODS.partition_point(|&(i, _)| usize::from(i) < idx);
    for &(i, span) in &WEBIDL_METHODS[start..] {
        if usize::from(i) != idx {
            break;
        }
        let s = pool_str(span);
        if s == name {
            return Some(s);
        }
    }
    None
}

/// Checks whether `cid`'s own `Interface.prototype` owns `prop` via WebIDL accessors, methods,
/// constants, or `Symbol.toStringTag`.
pub(crate) fn webidl_proto_has_own_prop(vm: &RegVm, cid: u32, prop: &str) -> bool {
    let Some(iface) = own_webidl_iface(vm, cid) else {
        return false;
    };
    if let Some(tag_sym) = to_string_tag_sym_opt(vm) {
        if vm.syms.resolve(tag_sym) == prop {
            return true;
        }
    }
    if !unscopable_spans_for_iface(iface).is_empty() {
        if let Some(u_sym) = unscopables_sym_opt(vm) {
            if vm.syms.resolve(u_sym) == prop {
                return true;
            }
        }
    }
    if find_iface_idx(iface).is_some_and(|idx| WEBIDL_VALUE_ITERABLES.contains(&(idx as u16)))
        && matches!(prop, "entries" | "keys" | "values" | "forEach")
    {
        return true;
    }
    is_webidl_member_for_iface(iface, prop)
}

/// Returns a constant value declared directly on `cid`'s own WebIDL interface.
pub(crate) fn webidl_own_const(vm: &RegVm, cid: u32, name: &str) -> Option<JsWord> {
    let iface = own_webidl_iface(vm, cid)?;
    WEBIDL_CONSTANTS
        .iter()
        .find(|&&(k, _)| k == iface)
        .and_then(|&(_, list)| list.iter().find(|&&(k, _)| k == name))
        .map(|&(_, v)| super::reg_webapi::webidl_const_to_word(v))
}

/// Resolves the runtime WebIDL interface name of `recv` for brand checks and live dispatch.
pub(crate) fn recv_webidl_iface(vm: &RegVm, recv: JsWord, doc: Option<&Document>) -> String {
    if let Some(eid) = recv.as_elem_id() {
        return webapi_elem_iface_name(vm, eid, doc).to_string();
    }
    if let Some(h) = recv.as_host() {
        return match h {
            HostBuiltin::Document => "HTMLDocument",
            HostBuiltin::Window => "Window",
            HostBuiltin::Location => "Location",
            HostBuiltin::Navigator => "Navigator",
            HostBuiltin::Crypto => "Crypto",
            _ => "",
        }
        .to_string();
    }
    if let Some(cid) = recv.as_class_id() {
        if let Some(spec) = vm.classes.get(cid as usize) {
            return match vm.syms.resolve(spec.name) {
                CLS_PERFORMANCE => "Performance",
                CLS_LOCAL_STORAGE | CLS_SESSION_STORAGE => "Storage",
                CLS_CUSTOM_ELEMENTS => "CustomElementRegistry",
                _ => "",
            }
            .to_string();
        }
    }
    if let Some(oid) = recv.as_obj_id() {
        if let Some(cid) = vm.objects.get(oid as usize).and_then(|o| o.class_id) {
            if let Some(iface) = class_webidl_iface(vm, cid) {
                return iface.to_string();
            }
        }
        if let Some(kind) = get_obj_str_prop(vm, oid, KEY_KIND) {
            if kind == "HTMLDocument" || find_iface_idx(&kind).is_some() {
                return kind;
            }
        }
    }
    String::new()
}

/// Dispatches `{WEBIDL_GET_PREFIX}{expected_iface}:{prop}` with genuine WebIDL brand check.
pub(crate) fn dispatch_webidl_proto_get(
    vm: &mut RegVm,
    spec: &str,
    args: &[JsWord],
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let Some((expected_iface, prop)) = spec.split_once(':') else {
        return throw_webidl_type_error(vm, "Illegal invocation".to_string());
    };
    let raw_recv = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    let recv = match webidl_check_receiver(vm, expected_iface, raw_recv, doc) {
        ReceiverCheck::Ok(w) => w,
        ReceiverCheck::TypeError(msg) => return throw_webidl_type_error(vm, msg),
    };
    if recv.as_elem_id().is_some() || recv.as_host() == Some(HostBuiltin::Document) {
        return dispatch_dom_proto_get(vm, prop, args, doc);
    }
    if recv.as_host() == Some(HostBuiltin::Window) {
        return get_window_proto_accessor(vm, recv, prop);
    }
    if let Some(oid) = recv.as_obj_id() {
        if let Some(kind) = get_obj_str_prop(vm, oid, KEY_KIND) {
            if kind == "URL" {
                return get_url_prop(vm, oid, prop);
            }
            if is_detached_dom_kind(&kind) {
                return dispatch_dom_proto_get(vm, prop, args, doc);
            }
            if kind == "URLSearchParams" && prop == "size" {
                let len = read_kv_entries(vm, oid, KEY_USP_ENTRIES).len();
                return Ok(JsWord::from_int(len as i32));
            }
            if kind == "Headers" && prop == "size" {
                let len = read_kv_entries(vm, oid, KEY_HDR_ENTRIES).len();
                return Ok(JsWord::from_int(len as i32));
            }
            if kind == "Event" {
                return Ok(get_ev_slot(vm, oid, prop).unwrap_or(JsWord::UNDEFINED));
            }
            if kind == "TreeWalker" {
                return Ok(get_tw_slot(vm, oid, prop).unwrap_or(JsWord::UNDEFINED));
            }
            if kind == "Range" {
                return Ok(get_range_slot(vm, oid, prop).unwrap_or(JsWord::UNDEFINED));
            }
            if kind == "AbortSignal" {
                if let Some(v) = get_abort_signal_slot(vm, oid, prop) {
                    return Ok(v);
                }
            }
            if kind == "AbortController" && prop == "signal" {
                return Ok(vm
                    .get_obj_prop_by_name(oid, KEY_CTRL_SIGNAL)
                    .or_else(|| vm.get_obj_prop_by_name(oid, "signal"))
                    .unwrap_or(JsWord::UNDEFINED));
            }
            if kind == "NamedNodeMap" && prop == "length" {
                let live_len = vm
                    .get_obj_prop_by_name(oid, KEY_NNM_ELEM)
                    .and_then(|w| w.as_elem_id())
                    .and_then(|eid| doc.unwrap_or(&vm.detached_dom).element(eid as usize))
                    .map(|el| el.attrs.len() as i32)
                    .unwrap_or(0);
                return Ok(JsWord::from_int(live_len));
            }
            if matches!(kind.as_str(), "NodeList" | "HTMLCollection") && prop == "length" {
                return Ok(vm
                    .get_obj_prop_by_name(oid, "\x01col_len")
                    .unwrap_or(JsWord::from_int(0)));
            }
            if kind == "NodeIterator" {
                let slot = match prop {
                    "root" => Some("\x01ni_root"),
                    "referenceNode" => Some("\x01ni_ref"),
                    "pointerBeforeReferenceNode" => Some("\x01ni_before"),
                    "whatToShow" => Some("\x01ni_what"),
                    "filter" => Some("\x01ni_filter"),
                    _ => None,
                };
                if let Some(k) = slot {
                    return Ok(vm.get_obj_prop_by_name(oid, k).unwrap_or(JsWord::UNDEFINED));
                }
            }
            if kind == "DOMTokenList" {
                let slot = match prop {
                    "length" => Some(KEY_TL_LENGTH),
                    "value" => Some(KEY_TL_VALUE),
                    _ => None,
                };
                if let Some(k) = slot {
                    return Ok(vm
                        .get_obj_prop_by_name(oid, k)
                        .or_else(|| vm.get_obj_prop_by_name(oid, prop))
                        .unwrap_or(JsWord::UNDEFINED));
                }
            }
        }
        return Ok(vm.get_obj_prop_by_name(oid, prop).unwrap_or(JsWord::UNDEFINED));
    }
    Ok(JsWord::UNDEFINED)
}

/// Dispatches `{WEBIDL_SET_PREFIX}{expected_iface}:{prop}` with genuine WebIDL brand check.
pub(crate) fn dispatch_webidl_proto_set(
    vm: &mut RegVm,
    spec: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some((expected_iface, prop)) = spec.split_once(':') else {
        return throw_webidl_type_error(vm, "Illegal invocation".to_string());
    };
    let raw_recv = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    let val = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
    let recv = match webidl_check_receiver(vm, expected_iface, raw_recv, doc.as_deref()) {
        ReceiverCheck::Ok(w) => w,
        ReceiverCheck::TypeError(msg) => return throw_webidl_type_error(vm, msg),
    };
    if let Some(idx) = find_iface_idx(expected_iface) {
        for &(p_idx, p_span, t_span) in WEBIDL_PUT_FORWARDS {
            if usize::from(p_idx) == idx && pool_str(p_span) == prop {
                let target_prop = pool_str(t_span);
                let target = dispatch_webidl_proto_get(vm, spec, &[raw_recv], doc.as_deref())?;
                if let Some(toid) = target.as_obj_id() {
                    if target_prop == "value"
                        && get_obj_str_prop(vm, toid, KEY_KIND).as_deref() == Some("DOMTokenList")
                    {
                        set_dom_token_list_value(vm, target, toid, val, doc)?;
                    } else {
                        let tsym = vm.syms.intern(target_prop);
                        vm.set_obj_slot_sym(toid, tsym, val)?;
                    }
                }
                return Ok(JsWord::UNDEFINED);
            }
        }
    }
    if recv.as_elem_id().is_some() || recv.as_host() == Some(HostBuiltin::Document) {
        return dispatch_dom_proto_set(vm, prop, args, doc);
    }
    if let Some(oid) = recv.as_obj_id() {
        if let Some(kind) = get_obj_str_prop(vm, oid, KEY_KIND) {
            if kind == "URL" {
                set_url_prop(vm, recv, oid, prop, val, doc)?;
                return Ok(JsWord::UNDEFINED);
            }
            if is_detached_dom_kind(&kind) {
                return dispatch_dom_proto_set(vm, prop, args, doc);
            }
            if kind == "Event" {
                if prop == "cancelBubble" {
                    if vm.is_truthy(val) {
                        set_ev_slot(vm, recv, "cancelBubble", JsWord::TRUE)?;
                    }
                    return Ok(JsWord::UNDEFINED);
                }
                if prop == "returnValue" {
                    if !vm.is_truthy(val) {
                        let can = get_ev_slot(vm, oid, "cancelable")
                            .is_some_and(|w| vm.is_truthy(w));
                        if can {
                            set_ev_slot(vm, recv, "defaultPrevented", JsWord::TRUE)?;
                            set_ev_slot(vm, recv, "returnValue", JsWord::FALSE)?;
                        }
                    }
                    return Ok(JsWord::UNDEFINED);
                }
                set_ev_slot(vm, recv, prop, val)?;
                return Ok(JsWord::UNDEFINED);
            }
            if kind == "TreeWalker" {
                if let Some(k) = tw_slot_key(prop) {
                    vm.set_own_slot_name(recv, k, val)?;
                    return Ok(JsWord::UNDEFINED);
                }
            }
            if kind == "AbortSignal" && set_abort_signal_slot(vm, recv, prop, val)? {
                return Ok(JsWord::UNDEFINED);
            }
            if kind == "DOMTokenList" && prop == "value" {
                set_dom_token_list_value(vm, recv, oid, val, doc)?;
                return Ok(JsWord::UNDEFINED);
            }
        }
        let sym = vm.syms.intern(prop);
        vm.set_obj_slot_sym(oid, sym, val)?;
    }
    Ok(JsWord::UNDEFINED)
}

fn get_window_proto_accessor(
    vm: &mut RegVm,
    recv: JsWord,
    prop: &str,
) -> Result<JsWord, JsTrap> {
    if let Some(v) = vm.syms.get(prop).and_then(|s| vm.globals.get(&s).copied()) {
        return Ok(v);
    }
    Ok(match prop {
        "self" | "window" | "top" | "parent" | "frames" => recv,
        "document" => JsWord::from_host(HostBuiltin::Document),
        "navigator" => JsWord::from_host(HostBuiltin::Navigator),
        "location" => JsWord::from_host(HostBuiltin::Location),
        "crypto" => JsWord::from_host(HostBuiltin::Crypto),
        "innerWidth" | "outerWidth" => JsWord::from_int(vm.viewport_w as i32),
        "innerHeight" | "outerHeight" => JsWord::from_int(vm.viewport_h as i32),
        "devicePixelRatio" => JsWord::from_num(vm.host_env.device_pixel_ratio),
        "scrollX" | "pageXOffset" => JsWord::from_num(vm.host_env.scroll_x),
        "scrollY" | "pageYOffset" => JsWord::from_num(vm.host_env.scroll_y),
        "screenX" | "screenY" | "screenLeft" | "screenTop" | "length" => JsWord::from_int(0),
        "closed" => JsWord::FALSE,
        "history" => super::reg_webapi::make_or_get_history(vm)?,
        "trustedTypes" => super::reg_webapi::make_or_get_trusted_types(vm)?,
        _ => JsWord::UNDEFINED,
    })
}

/// Validates live WebAPI method call arity & argument coercion against generated
/// `WEBIDL_OP_SIGS` (`$OUT_DIR/webidl_gen.rs`), wrapping `TypeError` as catchable JS `TypeError`.
pub(crate) fn webidl_validate_live_call(
    vm: &mut RegVm,
    iface: &str,
    method: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let norm = if iface == "HTMLDocument" { "Document" } else { iface };
    if webidl_op_sig(norm, method).is_none() {
        return Ok(());
    }
    match webidl_call_arity_and_coerce(norm, method, args, vm, doc) {
        Ok(_) => Ok(()),
        Err(JsTrap::TypeError(msg)) => throw_webidl_type_error(vm, msg),
        Err(other) => Err(other),
    }
}

/// Counts exposed interfaces in `WEBIDL_ALL_IFACE_ACCESSORS` and verifies 100% (`unwired == 0`)
/// materialize `Interface.prototype` and every declared accessor after lazy materialization.
pub fn audit_webidl_accessor_wiring(vm: &mut RegVm) -> (usize, Vec<&'static str>) {
    let mut unwired = Vec::new();
    let mut exposed_ifaces = 0usize;
    let mut last_idx: Option<u16> = None;
    let mut cur_poid: Option<u32> = None;
    let mut cur_exposed = false;
    let mut cur_failed = false;
    for &(idx, span, _) in WEBIDL_ALL_IFACE_ACCESSORS {
        if last_idx != Some(idx) {
            last_idx = Some(idx);
            cur_failed = false;
            let iface = pool_str(WEBIDL_DAG_ROWS[usize::from(idx)].0);
            let cid_opt = super::webapi_events::class_id_by_name(vm, iface);
            cur_exposed = cid_opt.is_some();
            if let Some(cid) = cid_opt {
                exposed_ifaces += 1;
                cur_poid = vm
                    .resolve_proto_prop_mut(JsWord::from_class_id(cid))
                    .ok()
                    .flatten()
                    .and_then(|pw| {
                        let poid = pw.as_obj_id()?;
                        ensure_webidl_iface_proto(vm, cid, poid).ok()?;
                        Some(poid)
                    });
                if cur_poid.is_none() {
                    cur_failed = true;
                    unwired.push(iface);
                }
            } else {
                cur_poid = None;
            }
        }
        if cur_exposed && !cur_failed {
            if let Some(poid) = cur_poid {
                let prop = pool_str(span);
                let sym = vm.syms.intern(prop);
                if vm.get_accessor(poid, sym).is_none() {
                    cur_failed = true;
                    unwired.push(pool_str(WEBIDL_DAG_ROWS[usize::from(idx)].0));
                }
            }
        }
    }
    (exposed_ifaces, unwired)
}
