//! Singleton class static property lookup, static method dispatch, and global system calls.

use crate::constants::vm_sentinels::{HOOK_ANIM_FINISH_CB, HOOK_ATOB, HOOK_BTOA, HOOK_DECODE_URI, HOOK_ENCODE_URI, HOOK_GET_COMPUTED_STYLE, HOOK_MATCH_MEDIA, HOOK_MC_DELIVER, HOOK_RAF, KEY_CANCEL_RAF, KEY_RIC, KEY_SET_INTERVAL};
use crate::constants::webapi::{
    CLS_ABORT_SIGNAL, CLS_ANIMATION, CLS_ARRAY_BUFFER, CLS_BI64_ARR, CLS_BU64_ARR, CLS_CSS,
    CLS_CUSTOM_ELEMENTS, CLS_DATE, CLS_DOM_MATRIX, CLS_DOM_MATRIX_RO, CLS_DOM_RECT,
    CLS_DOM_RECT_RO, CLS_F32_ARR, CLS_F64_ARR, CLS_HTML_MEDIA_ELEMENT, CLS_I16_ARR, CLS_I32_ARR,
    CLS_I8_ARR, CLS_INTL, CLS_INTL_DTF, CLS_INTL_NF, CLS_LOCAL_STORAGE, CLS_MEDIA_SOURCE,
    CLS_MESSAGE_CHANNEL, CLS_MESSAGE_PORT, CLS_NODE, CLS_NODE_FILTER, CLS_PERFORMANCE,
    CLS_PERF_OBSERVER, CLS_SESSION_STORAGE, CLS_STORAGE, CLS_SYS_DISPATCH, CLS_U16_ARR,
    CLS_U32_ARR, CLS_U8C_ARR, CLS_URL, KEY_AB_IS_VIEW_FN, KEY_CSS_ESCAPE_FN, KEY_CSS_SUPPORTS_FN,
    KEY_INTL_DTF_CTOR, KEY_INTL_GCL_FN, KEY_INTL_NF_CTOR, KEY_INTL_SLO_FN, KEY_MS_IS_TYPE_FN,
    KEY_PO_TYPES_ARR, KEY_URL_CREATE_OBJ_FN, KEY_URL_REVOKE_OBJ_FN, PERF_ENTRY_TYPES,
};
use crate::reg_intrinsics_std::is_object_proto_method;
use super::reg_storage::{call_storage_method, storage_get_item_opt, storage_length};
use super::reg_webapi::{HOOK_AB_IS_VIEW, HOOK_CSS_ESCAPE, HOOK_CSS_SUPPORTS, HOOK_CTOR_INTL_DTF, HOOK_CTOR_INTL_NF, HOOK_FINALLY_FULFILL, HOOK_FINALLY_REJECT, HOOK_INTL_GCL, HOOK_INTL_SLO, HOOK_MS_IS_TYPE, HOOK_URL_CREATE_OBJ, HOOK_URL_REVOKE_OBJ, get_or_install_intl_ctor, get_or_install_sys_fn, node_type_const};
use super::webapi_abort_ws::{create_abort_signal, fire_abort_on_signal};
use super::webapi_crypto_text::{atob_impl, btoa_impl, decode_uri_impl, encode_uri_impl};
use super::webapi_cssom::{make_media_query_list, make_or_get_css_style};
use super::webapi_custom_elements::call_custom_elements_method;
use super::webapi_dataview::is_array_buffer_view;
use super::webapi_geom::{make_dom_matrix_from_arg, make_dom_rect_from_obj};
use super::webapi_media::{deliver_message_port_msg, finish_animation_microtask, is_mse_type_supported};
use super::webapi_file_css::{css_escape_impl, css_supports_impl};
use super::webapi_intl_extra::{
    call_collator_cmp_hook, init_intl_collator_obj, CLS_INTL_COLLATOR, CLS_INTL_LOCALE,
    CLS_INTL_RTF, HOOK_CTOR_INTL_COL, HOOK_CTOR_INTL_LOC, HOOK_CTOR_INTL_RTF, HOOK_INTL_COL_CMP,
    KEY_INTL_COL_CTOR, KEY_INTL_LOC_CTOR, KEY_INTL_RTF_CTOR,
};
use super::webapi_streams_intl::{
    init_intl_fmt_obj, intl_canonical_locales, intl_supported_locales_of, make_intl_formatter,
};
use super::webapi_timers::{attach_then_simple, call_performance_method, make_const_return_closure, make_raf_wrapper, performance_now_ms, unix_epoch_ms};
use super::webapi_url::{url_create_object_url, url_revoke_object_url};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_bytecode::{CallSite, ClassSpec, Inst, RegOp, RegProto, RegProtoCode};
use crate::reg_vm::{RegVm, TimerEntry};
use crate::zero_js_ast::JsTrap;
use std::sync::Arc;

const CLS_INTL_LF: &str = "\x01IntlListFormat";
const KEY_INTL_LF_CTOR: &str = "\x01intl_lf_ctor";
const HOOK_INIT_INTL_LF: &str = "\x01init_intl_lf";

fn get_or_install_intl_lf_ctor(vm: &mut RegVm) -> JsWord {
    let key_sym = vm.syms.intern(KEY_INTL_LF_CTOR);
    if let Some(&w) = vm.globals.get(&key_sym) {
        return w;
    }
    let sys_w = vm
        .syms
        .get(CLS_SYS_DISPATCH)
        .and_then(|s| vm.globals.get(&s).copied())
        .unwrap_or_else(|| JsWord::from_class_id(0));
    let hook_sym = vm.syms.intern(HOOK_INIT_INTL_LF);
    let mut code = RegProtoCode::empty(2, false, false, None);
    code.ops = vec![
        Inst::abc(RegOp::Move, 4, 0, 0),
        Inst::abc(RegOp::Move, 5, 1, 0),
        Inst::abc(RegOp::Move, 6, 2, 0),
        Inst::abx(RegOp::LoadConst, 3, 0),
        Inst::abc(RegOp::CallMethod, 7, 3, 0),
        Inst::abc(RegOp::Return, 7, 0, 0),
    ];
    code.consts = vec![sys_w];
    code.call_sites = vec![CallSite { sym: hook_sym, argc: 3, optional: false }];
    let pid = vm.protos.len() as u32;
    vm.protos.push(RegProto { code: Arc::new(code), prop_sites: Vec::new() });
    let tag_sym = vm.syms.intern(CLS_INTL_LF);
    let cid = vm.classes.len() as u32;
    vm.classes.push(ClassSpec {
        name: tag_sym,
        parent_name: None,
        ctor_proto: Some(pid),
        methods: Vec::new(),
        static_methods: Vec::new(),
        static_fields_init: None,
    });
    let w = JsWord::from_class_id(cid);
    vm.globals.insert(key_sym, w);
    w
}

pub(crate) fn webapi_singleton_method_name(vm: &RegVm, cid: u32, name: &str) -> Option<&'static str> {
    let tag = vm.classes.get(cid as usize).map(|c| vm.syms.resolve(c.name))?;
    match tag {
        CLS_CUSTOM_ELEMENTS => crate::constants::webapi::METHODS_CUSTOM_ELEM_REG
            .iter()
            .find(|&&m| m == name)
            .copied(),
        _ => None,
    }
}

pub(crate) fn get_class_singleton_prop(vm: &mut RegVm, cid: u32, name: &str) -> Option<JsWord> {
    let tag = vm.classes.get(cid as usize).map(|c| vm.syms.resolve(c.name).to_string())?;
    match tag.as_str() {
        CLS_NODE => node_type_const(name),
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
        CLS_NODE_FILTER => match name {
            "SHOW_ALL" => Some(JsWord::from_int(-1)),
            "SHOW_ELEMENT" => Some(JsWord::from_int(1)),
            "SHOW_ATTRIBUTE" => Some(JsWord::from_int(2)),
            "SHOW_TEXT" => Some(JsWord::from_int(4)),
            "SHOW_CDATA_SECTION" => Some(JsWord::from_int(8)),
            "SHOW_ENTITY_REFERENCE" => Some(JsWord::from_int(16)),
            "SHOW_ENTITY" => Some(JsWord::from_int(32)),
            "SHOW_PROCESSING_INSTRUCTION" => Some(JsWord::from_int(64)),
            "SHOW_COMMENT" => Some(JsWord::from_int(128)),
            "SHOW_DOCUMENT" => Some(JsWord::from_int(256)),
            "SHOW_DOCUMENT_TYPE" => Some(JsWord::from_int(512)),
            "SHOW_DOCUMENT_FRAGMENT" => Some(JsWord::from_int(1024)),
            "SHOW_NOTATION" => Some(JsWord::from_int(2048)),
            "FILTER_ACCEPT" => Some(JsWord::from_int(1)),
            "FILTER_REJECT" => Some(JsWord::from_int(2)),
            "FILTER_SKIP" => Some(JsWord::from_int(3)),
            _ => None,
        },
        CLS_URL => match name {
            "createObjectURL" => Some(get_or_install_sys_fn(vm, KEY_URL_CREATE_OBJ_FN, HOOK_URL_CREATE_OBJ, 1)),
            "revokeObjectURL" => Some(get_or_install_sys_fn(vm, KEY_URL_REVOKE_OBJ_FN, HOOK_URL_REVOKE_OBJ, 1)),
            _ => None,
        },
        CLS_MEDIA_SOURCE => match name {
            "isTypeSupported" => Some(get_or_install_sys_fn(vm, KEY_MS_IS_TYPE_FN, HOOK_MS_IS_TYPE, 1)),
            _ => None,
        },
        CLS_ARRAY_BUFFER => match name {
            "isView" => Some(get_or_install_sys_fn(vm, KEY_AB_IS_VIEW_FN, HOOK_AB_IS_VIEW, 1)),
            _ => None,
        },
        CLS_F32_ARR | CLS_I32_ARR | CLS_U32_ARR => (name == "BYTES_PER_ELEMENT").then(|| JsWord::from_int(4)),
        CLS_F64_ARR | CLS_BI64_ARR | CLS_BU64_ARR => (name == "BYTES_PER_ELEMENT").then(|| JsWord::from_int(8)),
        CLS_I16_ARR | CLS_U16_ARR => (name == "BYTES_PER_ELEMENT").then(|| JsWord::from_int(2)),
        CLS_I8_ARR | CLS_U8C_ARR => (name == "BYTES_PER_ELEMENT").then(|| JsWord::from_int(1)),
        CLS_CSS => match name {
            "supports" => Some(get_or_install_sys_fn(vm, KEY_CSS_SUPPORTS_FN, HOOK_CSS_SUPPORTS, 2)),
            "escape" => Some(get_or_install_sys_fn(vm, KEY_CSS_ESCAPE_FN, HOOK_CSS_ESCAPE, 1)),
            _ => None,
        },
        CLS_INTL => match name {
            "DateTimeFormat" => Some(get_or_install_intl_ctor(vm, KEY_INTL_DTF_CTOR, CLS_INTL_DTF, HOOK_CTOR_INTL_DTF)),
            "NumberFormat" => Some(get_or_install_intl_ctor(
                vm,
                KEY_INTL_NF_CTOR,
                CLS_INTL_NF,
                HOOK_CTOR_INTL_NF,
            )),
            "ListFormat" => Some(get_or_install_intl_lf_ctor(vm)),
            "Collator" => Some(get_or_install_intl_ctor(
                vm,
                KEY_INTL_COL_CTOR,
                CLS_INTL_COLLATOR,
                HOOK_CTOR_INTL_COL,
            )),
            "RelativeTimeFormat" => Some(get_or_install_intl_ctor(
                vm,
                KEY_INTL_RTF_CTOR,
                CLS_INTL_RTF,
                HOOK_CTOR_INTL_RTF,
            )),
            "Locale" => Some(get_or_install_intl_ctor(
                vm,
                KEY_INTL_LOC_CTOR,
                CLS_INTL_LOCALE,
                HOOK_CTOR_INTL_LOC,
            )),
            "getCanonicalLocales" => Some(get_or_install_sys_fn(vm, KEY_INTL_GCL_FN, HOOK_INTL_GCL, 1)),
            _ => None,
        },
        CLS_INTL_DTF | CLS_INTL_NF | CLS_INTL_LF | CLS_INTL_COLLATOR | CLS_INTL_RTF => match name {
            "supportedLocalesOf" => Some(get_or_install_sys_fn(vm, KEY_INTL_SLO_FN, HOOK_INTL_SLO, 1)),
            _ => None,
        },
        CLS_PERF_OBSERVER => match name {
            "supportedEntryTypes" => {
                let sym = vm.syms.intern(KEY_PO_TYPES_ARR);
                if let Some(&w) = vm.globals.get(&sym) {
                    Some(w)
                } else {
                    let items: Vec<JsWord> = PERF_ENTRY_TYPES
                        .iter()
                        .map(|s| vm.alloc_str((*s).to_string()))
                        .collect();
                    let arr = vm.alloc_arr(items).ok()?;
                    vm.globals.insert(sym, arr);
                    Some(arr)
                }
            }
            _ => None,
        },
        _ => None,
    }
}


pub(super) fn unwrap_webapi_obj_proto(res: Result<JsWord, JsTrap>, name: &str) -> Result<Option<JsWord>, JsTrap> {
    match res {
        Ok(val) => Ok(Some(val)),
        Err(JsTrap::TypeError(msg))
            if is_object_proto_method(name) && msg.starts_with("unknown ") =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

pub(super) fn try_call_webapi_class(
    vm: &mut RegVm,
    cid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    let Some(tag_str) = vm.classes.get(cid as usize).map(|c| vm.syms.resolve(c.name).to_string()) else {
        return Ok(None);
    };
    let class_res = match tag_str.as_str() {
        CLS_LOCAL_STORAGE | CLS_STORAGE => Some(call_storage_method(vm, true, name, args)),
        CLS_SESSION_STORAGE => Some(call_storage_method(vm, false, name, args)),
        CLS_PERFORMANCE => Some(call_performance_method(vm, name, args)),
        CLS_HTML_MEDIA_ELEMENT => match name {
            "load" | "pause" => Some(Ok(JsWord::UNDEFINED)),
            "play" => Some(vm.make_resolved_promise(JsWord::UNDEFINED)),
            _ => None,
        },
        CLS_DATE => Some(if name == "now" {
            Ok(JsWord::from_f64(unix_epoch_ms().floor()))
        } else {
            Err(JsTrap::TypeError(format!("unknown Date.{name}")))
        }),
        CLS_ABORT_SIGNAL => Some(if name == "abort" {
            let reason = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let sig = create_abort_signal(vm)?;
            fire_abort_on_signal(vm, sig, reason, doc.as_deref_mut())?;
            Ok(sig)
        } else {
            Err(JsTrap::TypeError(format!("unknown AbortSignal.{name}")))
        }),
        CLS_CUSTOM_ELEMENTS => Some(call_custom_elements_method(vm, name, args, doc.as_deref_mut())),
        CLS_URL => match name {
            "createObjectURL" => Some(url_create_object_url(vm, args)),
            "revokeObjectURL" => Some(url_revoke_object_url(vm, args)),
            _ => None,
        },
        CLS_MEDIA_SOURCE => match name {
            "isTypeSupported" => Some(Ok(JsWord::from_bool(is_mse_type_supported(vm, args.first().copied())))),
            _ => None,
        },
        CLS_ARRAY_BUFFER => match name {
            "isView" => Some(Ok(JsWord::from_bool(is_array_buffer_view(vm, args.first().copied())))),
            _ => None,
        },
        CLS_CSS => match name {
            "supports" => Some(Ok(JsWord::from_bool(css_supports_impl(vm, args)))),
            "escape" => Some(Ok(vm.alloc_str(css_escape_impl(
                &args.first().map(|&w| vm.format_word(w)).unwrap_or_default(),
            )))),
            _ => None,
        },
        CLS_INTL => match name {
            "getCanonicalLocales" => Some(intl_canonical_locales(vm, args.first().copied())),
            "DateTimeFormat" | "NumberFormat" | "ListFormat" => {
                Some(make_intl_formatter(vm, args, name))
            }
            "Collator" => Some((|| -> Result<JsWord, JsTrap> {
                let inst = vm.alloc_obj(None)?;
                init_intl_collator_obj(vm, inst, args)
            })()),
            _ => None,
        },
        CLS_INTL_DTF | CLS_INTL_NF | CLS_INTL_LF | CLS_INTL_COLLATOR | CLS_INTL_RTF => match name {
            "supportedLocalesOf" => Some(intl_supported_locales_of(vm, args.first().copied())),
            _ => None,
        },
        CLS_DOM_RECT | CLS_DOM_RECT_RO => match name {
            "fromRect" => Some(make_dom_rect_from_obj(vm, args.first().copied())),
            _ => None,
        },
        CLS_DOM_MATRIX | CLS_DOM_MATRIX_RO => match name {
            "fromMatrix" | "fromFloat32Array" | "fromFloat64Array" => {
                Some(make_dom_matrix_from_arg(vm, args.first().copied()))
            }
            _ => None,
        },
        CLS_MESSAGE_CHANNEL | CLS_MESSAGE_PORT | CLS_ANIMATION => None,
        CLS_SYS_DISPATCH => Some(dispatch_sys_call(vm, name, args, doc.as_deref_mut())),
        _ => None,
    };
    match class_res {
        Some(res) => unwrap_webapi_obj_proto(res, name),
        None => Ok(None),
    }
}


pub(super) fn dispatch_sys_call(
    vm: &mut RegVm,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        HOOK_RAF => {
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
        KEY_CANCEL_RAF => {
            let id = args.first().map_or(0u64, |&w| vm.to_num(w).max(0.0) as u64);
            vm.timers.retain(|t| t.seq != id);
            Ok(JsWord::UNDEFINED)
        }
        HOOK_FINALLY_FULFILL => {
            let on_finally = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let orig_val = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            let res = vm.call_word(on_finally, JsWord::UNDEFINED, &[], doc)?;
            if let Some(rpid) = res.as_prom_id() {
                let ret_fn = make_const_return_closure(vm, orig_val)?;
                return attach_then_simple(vm, rpid, Some(ret_fn), None);
            }
            Ok(orig_val)
        }
        HOOK_FINALLY_REJECT => {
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
        KEY_RIC => {
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if cb.as_func_id().is_none() && cb.as_nat_id().is_none() {
                return Err(JsTrap::TypeError("requestIdleCallback callback must be callable".to_string()));
            }
            let seq = vm.next_timer_seq.saturating_add(1);
            vm.next_timer_seq = seq;
            vm.timers.push(TimerEntry { delay_ms: 1, seq, cb });
            Ok(JsWord::from_int(seq as i32))
        }
        KEY_SET_INTERVAL => {
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if cb.as_str_id().is_some() {
                return Err(JsTrap::DynamicCodeForbidden);
            }
            let delay_ms = args.get(1).map_or(0u64, |&w| vm.to_num(w).max(0.0) as u64);
            let seq = vm.next_timer_seq.saturating_add(1);
            vm.next_timer_seq = seq;
            if cb.as_func_id().is_some() || cb.as_nat_id().is_some() {
                vm.timers.push(TimerEntry { delay_ms, seq, cb });
            }
            Ok(JsWord::from_int(seq as i32))
        }
        HOOK_DECODE_URI => {
            let s = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            Ok(vm.alloc_str(decode_uri_impl(&s)))
        }
        HOOK_ENCODE_URI => {
            let s = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            Ok(vm.alloc_str(encode_uri_impl(&s)))
        }
        HOOK_ATOB => {
            let s = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            Ok(vm.alloc_str(atob_impl(&s)?))
        }
        HOOK_BTOA => {
            let s = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            Ok(vm.alloc_str(btoa_impl(&s)?))
        }
        HOOK_MATCH_MEDIA => make_media_query_list(vm, args.first().copied()),
        HOOK_GET_COMPUTED_STYLE => {
            let eid = args.first().and_then(|w| w.as_elem_id()).unwrap_or(0);
            make_or_get_css_style(vm, eid, doc.as_deref())
        }
        HOOK_URL_CREATE_OBJ => url_create_object_url(vm, args),
        HOOK_URL_REVOKE_OBJ => url_revoke_object_url(vm, args),
        HOOK_MS_IS_TYPE => Ok(JsWord::from_bool(is_mse_type_supported(vm, args.first().copied()))),
        HOOK_AB_IS_VIEW => Ok(JsWord::from_bool(is_array_buffer_view(vm, args.first().copied()))),
        HOOK_CSS_SUPPORTS => Ok(JsWord::from_bool(css_supports_impl(vm, args))),
        HOOK_CSS_ESCAPE => Ok(vm.alloc_str(css_escape_impl(
            &args.first().map(|&w| vm.format_word(w)).unwrap_or_default(),
        ))),
        HOOK_INTL_GCL => intl_canonical_locales(vm, args.first().copied()),
        HOOK_INTL_SLO => intl_supported_locales_of(vm, args.first().copied()),
        HOOK_INIT_INTL_LF => init_intl_fmt_obj(
            vm,
            args.first().copied().unwrap_or(JsWord::UNDEFINED),
            args.get(1..).unwrap_or(&[]),
            "ListFormat",
        ),
        HOOK_INTL_COL_CMP => call_collator_cmp_hook(vm, args),
        HOOK_MC_DELIVER => deliver_message_port_msg(vm, args, doc),
        HOOK_ANIM_FINISH_CB => finish_animation_microtask(vm, args, doc),
        _ if name.starts_with(super::webapi_dom_proto::DOM_GET_PREFIX) => {
            let prop = &name[super::webapi_dom_proto::DOM_GET_PREFIX.len()..];
            super::webapi_dom_proto::dispatch_dom_proto_get(vm, prop, args, doc.as_deref())
        }
        _ if name.starts_with(super::webapi_dom_proto::DOM_SET_PREFIX) => {
            let prop = &name[super::webapi_dom_proto::DOM_SET_PREFIX.len()..];
            super::webapi_dom_proto::dispatch_dom_proto_set(vm, prop, args, doc)
        }
        _ => Err(JsTrap::TypeError(format!("unknown sys dispatch {name}"))),
    }
}

pub(crate) fn dispatch_sys_call_pub(
    vm: &mut RegVm,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    dispatch_sys_call(vm, name, args, doc)
}

