//! Core Web Platform APIs facade: registration, class/object dispatch, and shared re-exports.

use super::webapi_ctors_ext::{call_ext_kind_method, EXT_CTORS, EXT_KIND_NAMES};
use super::webapi_dispatch::{try_call_webapi_class, unwrap_webapi_obj_proto};
use super::webapi_elem::try_call_elem_webapi_method;
use super::webapi_events::class_id_by_name;
use super::webapi_headers_usp::serialize_usp_obj;
use super::webapi_registry::WEBAPI_CTORS;
use super::webapi_registry_kinds::{GLOBAL_FN_DESCS, WEBAPI_KINDS};
use super::webapi_streams::STREAM_CTORS;
use super::webapi_streams_intl::init_intl_fmt_obj;
use super::webapi_timers::call_date_ms_method;
use super::webapi_typed_arrays::format_typed_array_str;
use super::webidl_table;

pub(crate) use super::webapi_abort_ws::check_fetch_signal_aborted;
pub(crate) use super::webapi_beacon::call_navigator_method;
pub(crate) use super::webapi_crypto_text::{fill_crypto_random_values, make_random_uuid};
pub(crate) use super::webapi_cssom::{
    extract_adopted_sheet_texts, has_dirty_css_styles, make_media_query_list, make_or_get_css_style,
    make_or_get_dom_string_map, make_or_get_font_face_set, sync_dirty_css_styles,
    update_media_query_lists, KEY_DOC_ADOPTED_SHEETS, KEY_MEDIA_VIEWPORT_READY, KEY_PREFERS_DARK,
};
pub(crate) use super::webapi_custom_elements::flush_ce_reactions_opt;
pub(crate) use super::webapi_dispatch::{dispatch_sys_call_pub, get_class_singleton_prop};
pub(crate) use super::webapi_doc::{
    collect_elements_by_name, doc_create_cdata_section, doc_create_processing_instruction,
    get_elements_by_tag_name_ns_arr, make_created_event, make_or_get_current_script_stub,
    make_or_get_dom_implementation,
};
pub(super) use super::webapi_dom_nodes::web_elem_event_op;
pub(crate) use super::webapi_elem::{clone_node_and_upgrade_opt, make_named_node_map};
pub(crate) use super::webapi_token_list::{make_dom_token_list, make_dom_token_list_attr};
pub(super) use super::webapi_events::{
    alloc_web_obj, alloc_web_obj_props, dispatch_web_event_with_prop,
    fire_web_event_with_prop, get_obj_str_prop, has_web_event_handlers, init_event_obj,
};
pub(crate) use super::webapi_fetch::{
    enqueue_image_fetch_vm, extract_fetch_request_url, is_async_fetch_mode,
    queue_async_fetch_promise, resolve_fetch_vm, take_pending_fetches_vm,
    try_eval_data_url_fetch,
};
pub(super) use super::webapi_fetch::{
    alloc_u8a_word, consume_body_method, ensure_global_arr_id, word_to_body_bytes,
};
pub(crate) use super::webapi_geom::make_document_range;
pub(crate) use super::webapi_headers_usp::make_headers_obj;
pub(crate) use super::webapi_media::take_media_chunks_vm;
pub use super::webapi_observers::deliver_intersection_observers;
pub(crate) use super::webapi_observers::{
    evaluate_viewport_observers, flush_microtask_observers, flush_microtask_observers_counted,
};
pub(super) use super::webapi_readable_stream::init_rs_state;
pub(crate) use super::webapi_timers::{attach_promise_finally, is_raf_timer, unix_epoch_ms};
pub(crate) use super::webapi_tree_walker::make_tree_walker;
pub(crate) use super::webapi_typed_arrays::{
    get_typed_array_index, set_typed_array_index, webapi_clamp_u8, webapi_construct_u8a_view,
    webapi_is_typed_array_kind, webapi_u8a_ctor_prop, webapi_u8a_prop, webapi_u8a_subarray,
};
pub use super::webapi_url::{
    canonicalize_http_url, decode_form_component, encode_form_component, parse_search_params,
    parse_url_components, rfc3986_remove_dot_segments, serialize_search_params, ParsedUrl,
};
pub(crate) use super::webapi_window::{make_or_get_history, make_or_get_trusted_types};

use crate::constants::vm_sentinels::{
    HOOK_ILLEGAL_CTOR, KEY_WEBAPIS_INSTALLED, SLOT_HIGH_BIT, SLOT_LEN_MASK,
};
pub(super) use crate::constants::webapi::*;
pub(crate) use crate::constants::webapi::{
    CLS_LOCAL_STORAGE, CLS_SESSION_STORAGE, KEY_COOP_LOOP_FLAG,
};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_bytecode::{CallSite, ClassSpec, Inst, RegOp, RegProto, RegProtoCode};
use crate::reg_vm::{RegClosure, RegVm};
use crate::zero_js_ast::JsTrap;
use std::sync::Arc;

pub(super) const HOOK_FINALLY_FULFILL: &str = "\x01finally_fulfill";
pub(super) const HOOK_FINALLY_REJECT: &str = "\x01finally_reject";
pub(super) const HOOK_URL_CREATE_OBJ: &str = "\x01url_create_object_url";
pub(super) const HOOK_URL_REVOKE_OBJ: &str = "\x01url_revoke_object_url";
pub(super) const HOOK_MS_IS_TYPE: &str = "\x01ms_is_type_supported";
pub(super) const HOOK_AB_IS_VIEW: &str = "\x01ab_is_view";
pub(super) const HOOK_CSS_SUPPORTS: &str = "\x01css_supports";
pub(super) const HOOK_CSS_ESCAPE: &str = "\x01css_escape";
pub(super) const HOOK_INTL_GCL: &str = "\x01intl_gcl";
pub(super) const HOOK_INTL_SLO: &str = "\x01intl_slo";
pub(super) const HOOK_CTOR_INTL_DTF: &str = "\x01ctor_intl_dtf";
pub(super) const HOOK_CTOR_INTL_NF: &str = "\x01ctor_intl_nf";
const HOOK_TA_STATIC_FROM: &str = "\x01ta_static_from";
const HOOK_TA_STATIC_OF: &str = "\x01ta_static_of";
pub(super) const KEY_OBS_KIND: &str = "\x01obs_kind";
pub(super) const KEY_OBS_CB: &str = "\x01obs_cb";
pub(super) const KEY_OBS_QUEUE: &str = "\x01obs_queue";
pub(super) const KEY_OBS_TARGETS: &str = "\x01obs_targets";
pub(super) const KEY_OBS_DOC_ID: &str = "\x01obs_doc_id";


pub(crate) fn install_web_apis(vm: &mut RegVm) {
    let marker = vm.syms.intern(KEY_WEBAPIS_INSTALLED);
    if vm.globals.contains_key(&marker) {
        return;
    }
    vm.globals.insert(marker, JsWord::TRUE);

    let now = unix_epoch_ms();
    let epoch_sym = vm.syms.intern(KEY_PERF_EPOCH);
    let last_sym = vm.syms.intern(KEY_PERF_LAST);
    vm.globals.insert(epoch_sym, JsWord::from_f64(now));
    vm.globals.insert(last_sym, JsWord::from_f64(0.0));
    let _ = super::webidl_nonnode_proto::ensure_unscopables_sym_mut(vm);

    let sys_cid = ensure_sys_dispatch_class(vm);
    let illegal_pid = push_ctor_proto(vm, HOOK_ILLEGAL_CTOR, 0);
    let ta_from_pid = push_ctor_proto(vm, HOOK_TA_STATIC_FROM, 1);
    let ta_of_pid = push_ctor_proto(vm, HOOK_TA_STATIC_OF, 0);
    let from_sym = vm.syms.intern("from");
    let of_sym = vm.syms.intern("of");

    for desc in WEBAPI_CTORS.iter().chain(STREAM_CTORS.iter()).chain(EXT_CTORS.iter()) {
        if desc.check_absent {
            let gsym = vm.syms.intern(desc.global_name);
            if vm.globals.contains_key(&gsym) {
                continue;
            }
        }
        let argc = super::webidl_meta::webidl_ctor_min_arity(desc.global_name).unwrap_or(desc.argc);
        let pid = if desc.hook_name == HOOK_ILLEGAL_CTOR {
            illegal_pid
        } else {
            push_ctor_proto(vm, desc.hook_name, argc)
        };
        let parent = desc.parent_global.or_else(|| webidl_table::dag_parent(desc.global_name));
        register_class_global(vm, desc.global_name, desc.internal_tag, parent, Some(pid));
        if super::webapi_typed_arrays::webapi_ta_name_from_tag(desc.internal_tag).is_some() {
            if let Some(cid) = class_id_by_name(vm, desc.global_name) {
                if let Some(cls) = vm.classes.get_mut(cid as usize) {
                    cls.static_methods.push((from_sym, ta_from_pid));
                    cls.static_methods.push((of_sym, ta_of_pid));
                }
            }
        }
    }

    const UNIMPLEMENTED_WEBIDL_GLOBALS: &[&str] = &[
        "OffscreenCanvas",
        "OffscreenCanvasRenderingContext2D",
        "EventSource",
        "CloseWatcher",
        "Origin",
        "Sanitizer",
        "Path2D",
        "XSLTProcessor",
        "FileReaderSync",
        "ReadableStreamBYOBReader",
    ];
    for &(iface, parent) in webidl_table::WEBIDL_DAG {
        if UNIMPLEMENTED_WEBIDL_GLOBALS.contains(&iface) {
            continue;
        }
        if vm.syms.get(iface).is_some_and(|s| vm.globals.contains_key(&s)) {
            continue;
        }
        let tag = format!("\x01{iface}");
        register_class_global(vm, iface, &tag, parent, Some(illegal_pid));
    }
    super::webidl_meta::install_legacy_window_aliases(vm);

    for fdesc in GLOBAL_FN_DESCS {
        if vm.syms.get(fdesc.global_name).is_some_and(|s| vm.globals.contains_key(&s)) {
            continue;
        }
        let pid = push_global_fn_proto(vm, sys_cid, fdesc.hook_name, fdesc.argc);
        install_closure_global(vm, fdesc.global_name, pid);
    }
}

pub(super) enum GlobalHookKind<'a> {
    Class {
        tag: &'a str,
        parent: Option<&'a str>,
        ctor: Option<(&'a str, u8)>,
        fixed_pid: Option<u32>,
    },
    SysFn {
        hook: &'a str,
        argc: u8,
    },
}

pub(super) fn ensure_global_hook(vm: &mut RegVm, global_key: &str, kind: GlobalHookKind<'_>) -> JsWord {
    let sym = vm.syms.intern(global_key);
    if let Some(&w) = vm.globals.get(&sym) {
        return w;
    }
    let val = match kind {
        GlobalHookKind::Class { tag, parent, ctor, fixed_pid } => {
            let ctor_proto = fixed_pid.or_else(|| ctor.map(|(h, argc)| push_ctor_proto(vm, h, argc)));
            let tag_sym = vm.syms.intern(tag);
            let parent_name = parent.map(|p| vm.syms.intern(p));
            let cid = vm.classes.len() as u32;
            vm.classes.push(ClassSpec {
                name: tag_sym,
                parent_name,
                ctor_proto,
                methods: Vec::new(),
                static_methods: Vec::new(),
                static_fields_init: None,
            });
            JsWord::from_class_id(cid)
        }
        GlobalHookKind::SysFn { hook, argc } => {
            let sys_cid = ensure_sys_dispatch_class(vm);
            let pid = push_global_fn_proto(vm, sys_cid, hook, argc);
            let fid = vm.closures.len() as u32;
            vm.closures.push(RegClosure { proto_id: pid, upvals: Vec::new(), props_obj: None });
            JsWord::from_func_id(fid)
        }
    };
    vm.globals.insert(sym, val);
    val
}

pub(super) fn ensure_sys_dispatch_class(vm: &mut RegVm) -> u32 {
    ensure_global_hook(
        vm,
        CLS_SYS_DISPATCH,
        GlobalHookKind::Class { tag: CLS_SYS_DISPATCH, parent: None, ctor: None, fixed_pid: None },
    )
    .as_class_id()
    .unwrap_or(0)
}

fn register_class_global(
    vm: &mut RegVm,
    global_name: &str,
    internal_tag: &str,
    parent_global: Option<&str>,
    ctor_proto: Option<u32>,
) {
    let _ = ensure_global_hook(
        vm,
        global_name,
        GlobalHookKind::Class { tag: internal_tag, parent: parent_global, ctor: None, fixed_pid: ctor_proto },
    );
}

fn push_hook_proto(vm: &mut RegVm, sys_cid: Option<u32>, hook_name: &str, param_count: u8) -> u32 {
    let sym = vm.syms.intern(hook_name);
    let (ops, consts, reg_count) = match sys_cid {
        Some(cid) => (
            vec![
                Inst::abx(RegOp::LoadConst, 1, 0),
                Inst::abc(RegOp::LoadArgs, 2, 0, 0),
                Inst::abc(RegOp::CallMethodSpread, 3, 1, 2),
                Inst(0),
                Inst::abc(RegOp::Return, 3, 0, 0),
            ],
            vec![JsWord::from_class_id(cid)],
            u16::from(param_count).max(3).saturating_add(1),
        ),
        None => (
            vec![
                Inst::abc(RegOp::LoadArgs, 1, 0, 0),
                Inst::abc(RegOp::CallMethodSpread, 2, 0, 1),
                Inst(0),
                Inst::abc(RegOp::Return, 2, 0, 0),
            ],
            Vec::new(),
            u16::from(param_count).max(2).saturating_add(1),
        ),
    };
    let mut code = RegProtoCode::empty(param_count, false, false, None);
    code.reg_count = reg_count;
    code.ops = ops;
    code.consts = consts;
    code.call_sites = vec![CallSite { sym, argc: param_count, optional: false }];
    let pid = vm.protos.len() as u32;
    vm.protos.push(RegProto { code: Arc::new(code), prop_sites: Vec::new() });
    pid
}

fn push_ctor_proto(vm: &mut RegVm, hook_name: &str, param_count: u8) -> u32 {
    push_hook_proto(vm, None, hook_name, param_count)
}

fn push_global_fn_proto(vm: &mut RegVm, sys_cid: u32, hook_name: &str, param_count: u8) -> u32 {
    push_hook_proto(vm, Some(sys_cid), hook_name, param_count)
}

fn install_closure_global(vm: &mut RegVm, name: &str, proto_id: u32) {
    let sym = vm.syms.intern(name);
    if vm.globals.contains_key(&sym) {
        return;
    }
    let fid = vm.closures.len() as u32;
    vm.closures.push(RegClosure { proto_id, upvals: Vec::new(), props_obj: None });
    vm.globals.insert(sym, JsWord::from_func_id(fid));
}

pub(crate) fn is_singleton_class(vm: &RegVm, cid: u32) -> bool {
    let Some(cls) = vm.classes.get(cid as usize) else {
        return false;
    };
    matches!(
        vm.syms.resolve(cls.name),
        CLS_LOCAL_STORAGE
            | CLS_SESSION_STORAGE
            | CLS_PERFORMANCE
            | CLS_SYS_DISPATCH
            | CLS_NODE_FILTER
            | CLS_CUSTOM_ELEMENTS
            | CLS_CSS
            | CLS_INTL
    )
}

pub(crate) fn webapi_singleton_method_name(
    vm: &RegVm,
    cid: u32,
    name: &str,
) -> Option<&'static str> {
    super::webapi_dispatch::webapi_singleton_method_name(vm, cid, name)
        .or_else(|| webapi_class_method_name(vm, cid, name))
}

pub(crate) fn webapi_class_method_name(vm: &RegVm, cid: u32, name: &str) -> Option<&'static str> {
    let norm = crate::reg_intrinsics::normalize_builtin_method_name(name);
    if let Some(m) = super::webidl_nonnode_proto::lookup_webidl_own_method(vm, cid, norm) {
        return Some(m);
    }
    let tag = vm.classes.get(cid as usize).map(|c| vm.syms.resolve(c.name))?;
    if tag == "\x01Navigator" {
        return crate::reg_intrinsics::builtin_mop::static_host_method_table(
            HostBuiltin::Navigator,
        )
        .iter()
        .copied()
        .find(|&m| m == norm);
    }
    if matches!(tag, CLS_INTL_DTF | CLS_INTL_NF) {
        return METHODS_INTL_FMT.iter().find(|&&m| m == norm).copied();
    }
    let desc = WEBAPI_CTORS
        .iter()
        .chain(STREAM_CTORS.iter())
        .chain(EXT_CTORS.iter())
        .find(|d| d.internal_tag == tag)?;
    desc.proto_methods.iter().find(|&&m| m == norm).copied()
}

/// Resolves the WebIDL interface name for an arena `ElemId` using `doc` or `vm.detached_dom`.
pub(crate) fn webapi_elem_iface_name(
    vm: &RegVm,
    eid: u32,
    doc: Option<&Document>,
) -> &'static str {
    let d = doc.unwrap_or(&vm.detached_dom);
    let id = eid as usize;
    if d.is_shadow_root(id) {
        return "ShadowRoot";
    }
    if d.is_document_fragment(id) {
        return "DocumentFragment";
    }
    if d.is_document_node(id) {
        return if d.is_xml_node(id) { "XMLDocument" } else { "HTMLDocument" };
    }
    if let Some(el) = d.element(id) {
        if d.is_xml_node(id) {
            return "Element";
        }
        return match el.tag.as_str() {
            "html" => "HTMLHtmlElement",
            "head" => "HTMLHeadElement",
            "title" => "HTMLTitleElement",
            "base" => "HTMLBaseElement",
            "link" => "HTMLLinkElement",
            "meta" => "HTMLMetaElement",
            "style" => "HTMLStyleElement",
            "body" => "HTMLBodyElement",
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => "HTMLHeadingElement",
            "p" => "HTMLParagraphElement",
            "hr" => "HTMLHRElement",
            "pre" => "HTMLPreElement",
            "blockquote" | "q" => "HTMLQuoteElement",
            "ol" => "HTMLOListElement",
            "ul" => "HTMLUListElement",
            "menu" => "HTMLMenuElement",
            "li" => "HTMLLIElement",
            "dl" => "HTMLDListElement",
            "div" => "HTMLDivElement",
            "a" => "HTMLAnchorElement",
            "area" => "HTMLAreaElement",
            "data" => "HTMLDataElement",
            "time" => "HTMLTimeElement",
            "span" => "HTMLSpanElement",
            "br" => "HTMLBRElement",
            "ins" | "del" => "HTMLModElement",
            "picture" => "HTMLPictureElement",
            "source" => "HTMLSourceElement",
            "img" => "HTMLImageElement",
            "iframe" => "HTMLIFrameElement",
            "embed" => "HTMLEmbedElement",
            "object" => "HTMLObjectElement",
            "video" => "HTMLVideoElement",
            "audio" => "HTMLAudioElement",
            "track" => "HTMLTrackElement",
            "table" => "HTMLTableElement",
            "caption" => "HTMLTableCaptionElement",
            "col" | "colgroup" => "HTMLTableColElement",
            "thead" | "tbody" | "tfoot" => "HTMLTableSectionElement",
            "tr" => "HTMLTableRowElement",
            "td" | "th" => "HTMLTableCellElement",
            "form" => "HTMLFormElement",
            "label" => "HTMLLabelElement",
            "input" => "HTMLInputElement",
            "button" => "HTMLButtonElement",
            "select" => "HTMLSelectElement",
            "datalist" => "HTMLDataListElement",
            "optgroup" => "HTMLOptGroupElement",
            "option" => "HTMLOptionElement",
            "textarea" => "HTMLTextAreaElement",
            "output" => "HTMLOutputElement",
            "progress" => "HTMLProgressElement",
            "meter" => "HTMLMeterElement",
            "fieldset" => "HTMLFieldSetElement",
            "legend" => "HTMLLegendElement",
            "details" => "HTMLDetailsElement",
            "dialog" => "HTMLDialogElement",
            "script" => "HTMLScriptElement",
            "template" => "HTMLTemplateElement",
            "slot" => "HTMLSlotElement",
            "canvas" => "HTMLCanvasElement",
            "svg" => "SVGSVGElement",
            "path" => "SVGPathElement",
            "g" => "SVGGElement",
            "text" => "SVGTextElement",
            "rect" => "SVGRectElement",
            "circle" => "SVGCircleElement",
            "line" => "SVGLineElement",
            _ => "HTMLElement",
        };
    }
    if d.is_comment(id) {
        return "Comment";
    }
    if matches!(d.node(id).map(|n| &n.kind), Some(crate::html_dom::NodeKind::Text(_))) {
        return "Text";
    }
    "Node"
}

pub(crate) fn webapi_instanceof(vm: &RegVm, lhs: JsWord, target_cid: u32, doc: Option<&Document>) -> bool {
    let Some(target_tag) = vm.classes.get(target_cid as usize).map(|c| vm.syms.resolve(c.name)) else {
        return false;
    };
    let target_name = target_tag.strip_prefix('\x01').unwrap_or(target_tag);
    if let Some(eid) = lhs.as_elem_id() {
        return webidl_table::dag_inherits(webapi_elem_iface_name(vm, eid, doc), target_name);
    }
    if lhs.as_host() == Some(HostBuiltin::Document) {
        return webidl_table::dag_inherits("HTMLDocument", target_name);
    }
    if lhs.as_host() == Some(HostBuiltin::Window) {
        return webidl_table::dag_inherits("Window", target_name);
    }
    false
}

pub(crate) fn webapi_proto_for_non_obj(
    vm: &mut RegVm,
    target: JsWord,
    doc: Option<&Document>,
) -> Result<Option<JsWord>, JsTrap> {
    let gname = if let Some(eid) = target.as_elem_id() {
        Some(webapi_elem_iface_name(vm, eid, doc))
    } else if target.as_host() == Some(HostBuiltin::Document) {
        Some("HTMLDocument")
    } else if target.as_host() == Some(HostBuiltin::Window) {
        Some("Window")
    } else {
        None
    };
    if let Some(name) = gname {
        if let Some(cid) = class_id_by_name(vm, name) {
            let p = vm.resolve_proto_prop_mut(JsWord::from_class_id(cid))?;
            if let Some(poid) = p.and_then(|w| w.as_obj_id()) {
                super::webidl_nonnode_proto::ensure_webidl_iface_proto(vm, cid, poid)?;
            }
            super::webapi_dom_proto::ensure_dom_proto_accessors(vm)?;
            return Ok(p);
        }
    }
    if let Some(cid) = target.as_class_id() {
        if let Some(pw) = vm.resolve_parent_word(cid) {
            return Ok(Some(pw));
        }
    }
    if let Some(nid) = target.as_nat_id() {
        if let Some(crate::reg_vm::NativeFn::ErrorCtor(kind)) = vm.native_fns.get(nid as usize) {
            if *kind != "Error" {
                if let Some(err_w) = vm.syms.get("Error").and_then(|s| vm.globals.get(&s).copied()) {
                    return Ok(Some(err_w));
                }
            }
        }
    }
    Ok(None)
}

pub(crate) fn webidl_const_to_word(val: i64) -> JsWord {
    if let Ok(n) = i32::try_from(val) {
        JsWord::from_int(n)
    } else {
        JsWord::from_f64(val as f64)
    }
}

pub(crate) fn webidl_const(iface: &str, name: &str) -> Option<JsWord> {
    webidl_table::lookup_constant(iface, name).map(webidl_const_to_word)
}

pub(crate) fn node_type_const(name: &str) -> Option<JsWord> {
    webidl_const("Node", name)
}

pub(crate) fn class_webidl_iface(vm: &RegVm, cid: u32) -> Option<&'static str> {
    let mut cur = Some(cid);
    for _ in 0..16 {
        let Some(c) = cur else { break };
        let Some(spec) = vm.classes.get(c as usize) else { break };
        let raw = vm.syms.resolve(spec.name);
        let iface = raw.strip_prefix('\x01').unwrap_or(raw);
        if let Some(&(canon, _)) = webidl_table::WEBIDL_DAG.iter().find(|&&(k, _)| k == iface) {
            return Some(canon);
        }
        cur = vm.resolve_parent_class(c);
    }
    None
}

pub(crate) fn is_node_class(vm: &RegVm, cid: u32) -> bool {
    class_webidl_iface(vm, cid).is_some_and(|iface| webidl_table::dag_inherits(iface, "Node"))
}

pub(crate) fn class_webidl_const(vm: &RegVm, cid: u32, name: &str) -> Option<JsWord> {
    let iface = class_webidl_iface(vm, cid)?;
    webidl_const(iface, name)
}

pub(crate) fn populate_iface_proto_consts(
    vm: &mut RegVm,
    cid: u32,
    poid: u32,
) -> Result<(), JsTrap> {
    super::webidl_nonnode_proto::ensure_webidl_iface_proto(vm, cid, poid)?;
    let Some(iface) = class_webidl_iface(vm, cid) else {
        return Ok(());
    };
    if webidl_table::dag_inherits(iface, "Node") {
        super::webapi_dom_proto::ensure_dom_proto_accessors(vm)?;
    }
    let mut cur = Some(iface);
    for _ in 0..16 {
        let Some(name) = cur else { break };
        if let Some(&(_, list)) = webidl_table::WEBIDL_CONSTANTS.iter().find(|&&(k, _)| k == name) {
            let already = list.first().is_some_and(|&(first_k, _)| {
                vm.syms.get(first_k).is_some_and(|sym| {
                    vm.objects
                        .get(poid as usize)
                        .is_some_and(|o| vm.shapes.lookup(o.shape, sym).is_some())
                })
            });
            if !already {
                for &(k, v) in list {
                    let sym = vm.syms.intern(k);
                    vm.set_sealed_proto_slot(poid, sym, webidl_const_to_word(v))?;
                    vm.set_prop_flags(poid, sym, 1 | 4);
                }
            }
        }
        cur = webidl_table::dag_parent(name);
    }
    Ok(())
}

pub(crate) fn sync_node_proto_consts_if_materialized(vm: &mut RegVm) -> bool {
    let Some(node_cid) = class_id_by_name(vm, "Node") else {
        return false;
    };
    let key = SLOT_HIGH_BIT | (node_cid & SLOT_LEN_MASK);
    let Some(&poid) = vm.builtin_protos.get(&key) else {
        return false;
    };
    let _ = populate_iface_proto_consts(vm, node_cid, poid);
    true
}


pub(super) fn get_or_install_intl_ctor(
    vm: &mut RegVm,
    cache_key: &str,
    tag: &str,
    hook_name: &str,
) -> JsWord {
    ensure_global_hook(
        vm,
        cache_key,
        GlobalHookKind::Class { tag, parent: None, ctor: Some((hook_name, 2)), fixed_pid: None },
    )
}

pub(super) fn get_or_install_sys_fn(vm: &mut RegVm, cache_key: &str, hook_name: &str, argc: u8) -> JsWord {
    ensure_global_hook(vm, cache_key, GlobalHookKind::SysFn { hook: hook_name, argc })
}

pub(crate) fn format_webapi_obj(vm: &RegVm, oid: u32) -> Option<String> {
    let kind = get_obj_str_prop(vm, oid, KEY_KIND)?;
    match kind.as_str() {
        "URL" => get_obj_str_prop(vm, oid, super::webapi_url::KEY_URL_HREF)
            .or_else(|| get_obj_str_prop(vm, oid, "href")),
        "URLSearchParams" => Some(serialize_usp_obj(vm, oid)),
        "TypedArray" => format_typed_array_str(vm, oid),
        "DOMException" => {
            let n = get_obj_str_prop(vm, oid, "name").unwrap_or_else(|| "Error".to_string());
            let m = get_obj_str_prop(vm, oid, "message").unwrap_or_default();
            Some(if m.is_empty() { n } else { format!("{n}: {m}") })
        }
        "TrustedHTML" | "TrustedScript" | "TrustedScriptURL" => {
            get_obj_str_prop(vm, oid, KEY_TT_VAL)
        }
        "DOMTokenList" => get_obj_str_prop(vm, oid, super::webapi_token_list::KEY_TL_VALUE)
            .or_else(|| get_obj_str_prop(vm, oid, "value")),
        "IntlLocale" => get_obj_str_prop(vm, oid, super::webapi_intl_extra::KEY_LOCALE_TAG),
        _ => None,
    }
}


pub(crate) fn try_call_document_webapi_method(
    vm: &mut RegVm,
    recv: JsWord,
    root_id: usize,
    is_host_doc: bool,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    match name {
        "dispatchEvent" => {
            let ev = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let ok = super::webapi_events::dispatch_dom_event_obj(vm, root_id, recv, ev, doc)?;
            Ok(Some(JsWord::from_bool(ok)))
        }
        "write" | "writeln" => {
            vm.record_usecounter_host_stub_noop();
            Ok(Some(JsWord::UNDEFINED))
        }
        "createCDATASection" => {
            let is_xml = !is_host_doc
                && doc.as_deref().unwrap_or(&vm.detached_dom).is_xml_node(root_id);
            Ok(Some(doc_create_cdata_section(vm, is_xml, args, doc)?))
        }
        "createProcessingInstruction" => {
            Ok(Some(doc_create_processing_instruction(vm, args, doc)?))
        }
        "getElementsByTagNameNS" => {
            Ok(Some(get_elements_by_tag_name_ns_arr(vm, root_id, false, args, doc)?))
        }
        "querySelectorAll"
        | "getElementsByTagName"
        | "getElementsByClassName"
        | "getElementsByName" => {
            let arg = match args.first().copied() {
                Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                None => String::new(),
            };
            Ok(Some(vm.with_doc_ref(doc.as_deref(), |vm, d| {
                let (is_col, ids) = match name {
                    "querySelectorAll" => (false, d.query_selector_all_in(root_id, &arg)),
                    "getElementsByTagName" => (true, d.get_elements_by_tag_name_in(root_id, &arg)),
                    "getElementsByClassName" => {
                        (true, d.get_elements_by_class_name_in(root_id, &arg))
                    }
                    _ => (false, super::webapi_doc::collect_elements_by_name(d, root_id, &arg)),
                };
                super::webapi_dom_idl_ext::elems_to_collection(vm, is_col, ids)
            })?))
        }
        "createAttribute" => Ok(Some(super::webapi_dom_idl_ext::doc_create_attribute(
            vm, false, args, doc,
        )?)),
        "createAttributeNS" => Ok(Some(super::webapi_dom_idl_ext::doc_create_attribute(
            vm, true, args, doc,
        )?)),
        "createNodeIterator" => {
            Ok(Some(super::webapi_dom_idl_ext::doc_create_node_iterator(vm, args)?))
        }
        "createNSResolver" => {
            Ok(Some(super::webapi_dom_idl_ext::doc_create_ns_resolver(vm, args)?))
        }
        "normalize"
        | "lookupPrefix"
        | "lookupNamespaceURI"
        | "isDefaultNamespace"
        | "moveBefore" => super::webapi_dom_idl_ext::try_call_live_node_idl_ext(
            vm,
            root_id,
            name,
            args,
            doc.as_deref_mut(),
        ),
        "compareDocumentPosition" => {
            let res = if is_host_doc {
                super::webapi_dom_parser::compare_host_doc_pos(vm, args, doc.as_deref())?
            } else {
                let other = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                super::webapi_dom_parser::compare_live_doc_pos_ids(
                    vm,
                    root_id,
                    other,
                    doc.as_deref(),
                )?
            };
            Ok(Some(res))
        }
        "execCommand"
        | "queryCommandEnabled"
        | "queryCommandIndeterm"
        | "queryCommandState"
        | "queryCommandSupported"
        | "queryCommandValue" => Ok(Some(super::webapi_dom_idl_ext::call_doc_editing_op(
            vm, name, args,
        )?)),
        _ => Ok(None),
    }
}

pub(crate) fn try_call_webapi_method(
    vm: &mut RegVm,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    if name == "now" {
        let is_date = vm.syms.get("Date").is_some_and(|s| vm.globals.get(&s).copied() == Some(recv));
        if is_date {
            return Ok(Some(JsWord::from_f64(unix_epoch_ms().floor())));
        }
    }
    if let Some(cid) = recv.as_class_id() {
        if matches!(name, "from" | "of" | HOOK_TA_STATIC_FROM | HOOK_TA_STATIC_OF) {
            let mut cur = Some(cid);
            for _ in 0..16 {
                let Some(c) = cur else { break };
                let ta_kind = vm
                    .classes
                    .get(c as usize)
                    .map(|cls| vm.syms.resolve(cls.name))
                    .and_then(super::webapi_typed_arrays::webapi_ta_name_from_tag);
                if let Some(kind) = ta_kind {
                    let op = if name == "of" || name == HOOK_TA_STATIC_OF { "of" } else { "from" };
                    let dispatch_name = format!("\x01{kind}:{op}");
                    let res = crate::reg_intrinsics_std::call_host_method(
                        vm,
                        HostBuiltin::Uint8ArrayCtor,
                        &dispatch_name,
                        args,
                        doc,
                    )?;
                    return Ok(Some(res));
                }
                cur = vm.resolve_parent_class(c);
            }
        }
        if let Some(res) = try_call_webapi_class(vm, cid, name, args, doc)? {
            return Ok(Some(res));
        }
        return Ok(None);
    }
    if recv.as_host() == Some(HostBuiltin::Window) && name == "dispatchEvent" {
        let ev = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        let ok = super::webapi_events::dispatch_dom_event_obj(
            vm,
            super::webapi_events::WINDOW_EVENT_NODE_ID,
            recv,
            ev,
            doc,
        )?;
        return Ok(Some(JsWord::from_bool(ok)));
    }
    if recv.as_host() == Some(HostBuiltin::Document) {
        if !name.starts_with('\x01') {
            super::webidl_nonnode_proto::webidl_validate_live_call(
                vm,
                "Document",
                name,
                args,
                doc.as_deref_mut(),
            )?;
        }
        let root_id = doc.as_deref().unwrap_or(&vm.detached_dom).root;
        if let Some(res) = try_call_document_webapi_method(vm, recv, root_id, true, name, args, doc.as_deref_mut())? {
            return Ok(Some(res));
        }
    }
    if let Some(eid) = recv.as_elem_id() {
        let is_subdoc = doc
            .as_deref()
            .unwrap_or(&vm.detached_dom)
            .is_document_node(eid as usize);
        if is_subdoc {
            match try_call_document_webapi_method(vm, recv, eid as usize, false, name, args, doc.as_deref_mut()) {
                Ok(Some(res)) => return Ok(Some(res)),
                Ok(None) => {}
                Err(JsTrap::TypeError(msg)) => {
                    return super::webidl_nonnode_proto::throw_webidl_type_error(vm, msg);
                }
                Err(other) => return Err(other),
            }
        }
        return match try_call_elem_webapi_method(vm, recv, eid, name, args, doc) {
            Err(JsTrap::TypeError(msg)) => {
                super::webidl_nonnode_proto::throw_webidl_type_error(vm, msg)
            }
            other => other,
        };
    }
    let Some(oid) = recv.as_obj_id() else {
        return Ok(None);
    };
    if name.starts_with('\x01') {
        return match dispatch_ctor_hook(vm, recv, name, args, doc) {
            Ok(w) => Ok(Some(w)),
            Err(JsTrap::TypeError(msg)) => {
                super::webidl_nonnode_proto::throw_webidl_type_error(vm, msg)
            }
            Err(other) => Err(other),
        };
    }
    if let Some(kind) = get_obj_str_prop(vm, oid, KEY_KIND) {
        let iface = vm
            .objects
            .get(oid as usize)
            .and_then(|o| o.class_id)
            .and_then(|c| class_webidl_iface(vm, c))
            .unwrap_or(kind.as_str())
            .to_string();
        super::webidl_nonnode_proto::webidl_validate_live_call(
            vm,
            &iface,
            name,
            args,
            doc.as_deref_mut(),
        )?;
        let kind_res = if let Some(desc) = WEBAPI_KINDS.iter().find(|d| d.kind == kind) {
            Some((desc.call)(vm, recv, oid, name, args, doc))
        } else if EXT_KIND_NAMES.contains(&kind.as_str()) {
            Some(call_ext_kind_method(vm, recv, oid, &kind, name, args, doc))
        } else {
            None
        };
        if let Some(res) = kind_res {
            return match unwrap_webapi_obj_proto(res, name) {
                Err(JsTrap::TypeError(msg)) => {
                    super::webidl_nonnode_proto::throw_webidl_type_error(vm, msg)
                }
                other => other,
            };
        }
        return Ok(None);
    }
    if vm.get_obj_prop_by_name(oid, "__date_ms").is_some() {
        return unwrap_webapi_obj_proto(call_date_ms_method(vm, recv, oid, name, args, doc), name);
    }
    Ok(None)
}


fn ensure_inst_proto(vm: &mut RegVm, inst: JsWord) -> Result<(), JsTrap> {
    let Some(oid) = inst.as_obj_id() else {
        return Ok(());
    };
    let need = vm.objects.get(oid as usize).and_then(|o| {
        if o.proto.is_none() { o.class_id } else { None }
    });
    let Some(cid) = need else {
        return Ok(());
    };
    if let Some(poid) = vm
        .resolve_proto_prop_mut(JsWord::from_class_id(cid))?
        .and_then(|w| w.as_obj_id())
    {
        if let Some(o) = vm.objects.get_mut(oid as usize) {
            o.proto = Some(poid);
        }
        populate_iface_proto_consts(vm, cid, poid)?;
        if is_node_class(vm, cid) {
            if let Some(node_cid) = class_id_by_name(vm, "Node") {
                if let Some(npoid) = vm
                    .resolve_proto_prop_mut(JsWord::from_class_id(node_cid))?
                    .and_then(|w| w.as_obj_id())
                {
                    populate_iface_proto_consts(vm, node_cid, npoid)?;
                }
            }
        }
    }
    Ok(())
}

fn dispatch_ctor_hook(
    vm: &mut RegVm,
    inst: JsWord,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if name == HOOK_ILLEGAL_CTOR {
        return Err(JsTrap::TypeError("Illegal constructor".to_string()));
    }
    if name == HOOK_CTOR_INTL_DTF {
        ensure_inst_proto(vm, inst)?;
        return init_intl_fmt_obj(vm, inst, args, "DateTimeFormat");
    }
    if name == HOOK_CTOR_INTL_NF {
        ensure_inst_proto(vm, inst)?;
        return init_intl_fmt_obj(vm, inst, args, "NumberFormat");
    }
    if name == super::webapi_intl_extra::HOOK_CTOR_INTL_COL {
        ensure_inst_proto(vm, inst)?;
        return super::webapi_intl_extra::init_intl_collator_obj(vm, inst, args);
    }
    if name == super::webapi_intl_extra::HOOK_CTOR_INTL_RTF {
        ensure_inst_proto(vm, inst)?;
        return super::webapi_intl_extra::init_intl_rtf_obj(vm, inst, args);
    }
    if name == super::webapi_intl_extra::HOOK_CTOR_INTL_LOC {
        ensure_inst_proto(vm, inst)?;
        return super::webapi_intl_extra::init_intl_locale_obj(vm, inst, args);
    }
    for desc in WEBAPI_CTORS.iter().chain(STREAM_CTORS.iter()).chain(EXT_CTORS.iter()) {
        if desc.hook_name == name {
            if desc.subclass_only {
                let inst_cid = inst
                    .as_obj_id()
                    .and_then(|oid| vm.objects.get(oid as usize))
                    .and_then(|o| o.class_id);
                let own_cid = class_id_by_name(vm, desc.global_name);
                if inst_cid == own_cid {
                    return Err(JsTrap::TypeError("Illegal constructor".to_string()));
                }
            }
            ensure_inst_proto(vm, inst)?;
            if let Some(init) = desc.init {
                return init(vm, inst, args, doc);
            }
        }
    }
    Err(JsTrap::TypeError(format!("unknown constructor hook {name}")))
}

