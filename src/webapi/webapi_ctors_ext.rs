//! Extended constructible WebIDL interfaces (`BroadcastChannel`, `Document`, `Animation`,
//! `CustomElementRegistry`, `DOMPoint`/`DOMQuad`, `Event` subclasses, `StaticRange`, etc.).

use crate::constants::webapi::{
    CLS_ANIMATION, CLS_CUSTOM_ELEMENT_REGISTRY, CLS_DOCUMENT, CLS_PROC_INSTR, CLS_RS_READER,
    KEY_KIND, KEY_RS_STREAM, METHODS_ANIMATION, METHODS_CUSTOM_ELEM_REG, METHODS_RS_READER,
};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

use super::webapi_custom_elements::call_custom_elements_method;
use super::webapi_doc::make_or_get_dom_implementation;
use super::webapi_dom_nodes::{init_char_data_common, web_elem_event_op};
use super::webapi_elem::coerce_arg_str;
use super::webapi_events::{alloc_web_obj, get_obj_str_prop, init_event_obj, init_ui_event_obj};
use super::webapi_media::{init_animation_obj, throw_dom_exception};
use super::webapi_platform::{
    init_dom_exception_obj, init_tagged_obj, init_tagged_props, set_obj_props, set_own_prop_slot,
};
use super::webapi_registry::WebApiCtorDesc;
use super::webidl_table::METHODS_DOCUMENT_FULL;

const KEY_BC_CLOSED: &str = "\x01bc_closed";
const METHODS_WRITER: &[&str] = &["write", "close", "abort", "releaseLock"];

fn arg_or_undef(args: &[JsWord], idx: usize) -> JsWord {
    args.get(idx).copied().unwrap_or(JsWord::UNDEFINED)
}

fn opt_str(vm: &RegVm, oid: Option<u32>, k: &str, def: &str) -> String {
    oid.and_then(|o| vm.get_obj_prop_by_name(o, k))
        .filter(|&w| !w.is_nullish())
        .map_or_else(|| def.to_string(), |w| vm.format_word(w))
}

fn opt_word(vm: &RegVm, oid: Option<u32>, k: &str, def: JsWord) -> JsWord {
    oid.and_then(|o| vm.get_obj_prop_by_name(o, k))
        .filter(|&w| w != JsWord::UNDEFINED)
        .unwrap_or(def)
}

fn opt_bool(vm: &RegVm, oid: Option<u32>, k: &str) -> JsWord {
    JsWord::from_bool(
        oid.and_then(|o| vm.get_obj_prop_by_name(o, k))
            .is_some_and(|w| vm.is_truthy(w)),
    )
}

fn opt_num(vm: &RegVm, w: Option<JsWord>, def: f64) -> f64 {
    w.filter(|&x| x != JsWord::UNDEFINED).map_or(def, |x| vm.to_num(x))
}

fn require_obj_arg(args: &[JsWord], ctx: &str) -> Result<u32, JsTrap> {
    args.first()
        .and_then(|w| w.as_obj_id())
        .ok_or_else(|| JsTrap::TypeError(format!("{ctx} requires an object argument")))
}

fn init_broadcast_channel(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if args.first().is_none_or(|&w| w == JsWord::UNDEFINED) {
        return Err(JsTrap::TypeError(
            "BroadcastChannel requires 1 argument (name)".to_string(),
        ));
    }
    let name = coerce_arg_str(vm, args, 0, doc)?;
    let nw = vm.alloc_str(name);
    init_tagged_props(
        vm,
        inst,
        "BroadcastChannel",
        &[
            ("name", nw),
            ("onmessage", JsWord::NULL),
            ("onmessageerror", JsWord::NULL),
            (KEY_BC_CLOSED, JsWord::FALSE),
        ],
    )
}

fn init_new_document(
    vm: &mut RegVm,
    inst: JsWord,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let imp = make_or_get_dom_implementation(vm)?;
    let children = super::webapi_dom_idl_ext::make_html_collection(vm, Vec::new())?;
    let child_nodes = super::webapi_dom_idl_ext::make_node_list(vm, Vec::new())?;
    let name_w = vm.alloc_str("#document".to_string());
    let compat_w = vm.alloc_str("CSS1Compat".to_string());
    let charset_w = vm.alloc_str("UTF-8".to_string());
    let ct_w = vm.alloc_str("application/xml".to_string());
    let url_w = vm.alloc_str("about:blank".to_string());
    let ready_w = vm.alloc_str("complete".to_string());
    init_tagged_props(
        vm,
        inst,
        "Document",
        &[
            ("nodeType", JsWord::from_int(9)),
            ("nodeName", name_w),
            ("ownerDocument", JsWord::NULL),
            ("documentElement", JsWord::NULL),
            ("head", JsWord::NULL),
            ("body", JsWord::NULL),
            ("implementation", imp),
            ("compatMode", compat_w),
            ("characterSet", charset_w),
            ("charset", charset_w),
            ("inputEncoding", charset_w),
            ("contentType", ct_w),
            ("URL", url_w),
            ("documentURI", url_w),
            ("readyState", ready_w),
            ("children", children),
            ("childNodes", child_nodes),
            ("\x01subdoc_id", JsWord::from_int(-1)),
        ],
    )
}

fn init_proc_instr(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if args.first().is_none_or(|&w| w == JsWord::UNDEFINED) {
        return Err(JsTrap::TypeError(
            "ProcessingInstruction requires at least 1 argument".to_string(),
        ));
    }
    let target = coerce_arg_str(vm, args, 0, doc.as_deref_mut())?;
    let target_w = vm.alloc_str(target.clone());
    let data_arg = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
    init_char_data_common(vm, inst, "ProcessingInstruction", &target, 7, &[data_arg])?;
    set_own_prop_slot(vm, inst, "target", target_w)?;
    Ok(inst)
}

fn init_event_ext(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    kind: &str,
) -> Result<JsWord, JsTrap> {
    if kind == "DragEvent" {
        let _ = init_ui_event_obj(vm, inst, args, "MouseEvent")?;
    } else if kind == "CompositionEvent" {
        let _ = init_ui_event_obj(vm, inst, args, "CompositionEvent")?;
    } else {
        let _ = init_event_obj(vm, inst, args, false)?;
    }
    let oid = args.get(1).and_then(|w| w.as_obj_id());
    let str_slot = |vm: &mut RegVm, k: &str, def: &str| -> Result<(), JsTrap> {
        let sw = vm.alloc_str(opt_str(vm, oid, k, def));
        set_own_prop_slot(vm, inst, k, sw)
    };
    match kind {
        "SubmitEvent" => set_own_prop_slot(vm, inst, "submitter", opt_word(vm, oid, "submitter", JsWord::NULL))?,
        "ToggleEvent" => {
            str_slot(vm, "oldState", "")?;
            str_slot(vm, "newState", "")?;
        }
        "FormDataEvent" => set_own_prop_slot(vm, inst, "formData", opt_word(vm, oid, "formData", JsWord::NULL))?,
        "CommandEvent" => {
            set_own_prop_slot(vm, inst, "source", opt_word(vm, oid, "source", JsWord::NULL))?;
            str_slot(vm, "command", "")?;
        }
        "MediaQueryListEvent" => {
            str_slot(vm, "media", "")?;
            set_own_prop_slot(vm, inst, "matches", opt_bool(vm, oid, "matches"))?;
        }
        "PageTransitionEvent" => set_own_prop_slot(vm, inst, "persisted", opt_bool(vm, oid, "persisted"))?,
        "PageRevealEvent" => set_own_prop_slot(vm, inst, "viewTransition", opt_word(vm, oid, "viewTransition", JsWord::NULL))?,
        "PageSwapEvent" => {
            set_own_prop_slot(vm, inst, "activation", opt_word(vm, oid, "activation", JsWord::NULL))?;
            set_own_prop_slot(vm, inst, "viewTransition", opt_word(vm, oid, "viewTransition", JsWord::NULL))?;
        }
        "TrackEvent" => set_own_prop_slot(vm, inst, "track", opt_word(vm, oid, "track", JsWord::NULL))?,
        "AnimationPlaybackEvent" => {
            set_own_prop_slot(vm, inst, "currentTime", opt_word(vm, oid, "currentTime", JsWord::NULL))?;
            set_own_prop_slot(vm, inst, "timelineTime", opt_word(vm, oid, "timelineTime", JsWord::NULL))?;
        }
        "NavigateEvent" => {
            str_slot(vm, "navigationType", "push")?;
            for k in ["destination", "signal", "formData", "downloadRequest"] {
                set_own_prop_slot(vm, inst, k, opt_word(vm, oid, k, JsWord::NULL))?;
            }
            for k in ["canIntercept", "userInitiated", "hashChange", "hasUAVisualTransition"] {
                set_own_prop_slot(vm, inst, k, opt_bool(vm, oid, k))?;
            }
            set_own_prop_slot(vm, inst, "info", opt_word(vm, oid, "info", JsWord::UNDEFINED))?;
        }
        "NavigationCurrentEntryChangeEvent" => {
            set_own_prop_slot(vm, inst, "navigationType", opt_word(vm, oid, "navigationType", JsWord::NULL))?;
            set_own_prop_slot(vm, inst, "from", opt_word(vm, oid, "from", JsWord::NULL))?;
        }
        "CompositionEvent" => str_slot(vm, "data", "")?,
        "DragEvent" => set_own_prop_slot(vm, inst, "dataTransfer", opt_word(vm, oid, "dataTransfer", JsWord::NULL))?,
        _ => {}
    }
    Ok(inst)
}

fn init_dom_point(vm: &mut RegVm, inst: JsWord, args: &[JsWord], tag: &str) -> Result<JsWord, JsTrap> {
    init_tagged_props(
        vm,
        inst,
        tag,
        &[
            ("x", JsWord::from_f64(opt_num(vm, args.first().copied(), 0.0))),
            ("y", JsWord::from_f64(opt_num(vm, args.get(1).copied(), 0.0))),
            ("z", JsWord::from_f64(opt_num(vm, args.get(2).copied(), 0.0))),
            ("w", JsWord::from_f64(opt_num(vm, args.get(3).copied(), 1.0))),
        ],
    )
}

fn make_dom_point_from_init(vm: &mut RegVm, arg: Option<JsWord>) -> Result<JsWord, JsTrap> {
    let oid = arg.and_then(|w| w.as_obj_id());
    let coords: Vec<JsWord> = [("x", 0.0), ("y", 0.0), ("z", 0.0), ("w", 1.0)]
        .into_iter()
        .map(|(k, d)| JsWord::from_f64(opt_num(vm, oid.and_then(|o| vm.get_obj_prop_by_name(o, k)), d)))
        .collect();
    let pt = alloc_web_obj(vm, "DOMPoint", "DOMPoint")?;
    init_dom_point(vm, pt, &coords, "DOMPoint")
}

fn init_dom_quad(vm: &mut RegVm, inst: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let p1 = make_dom_point_from_init(vm, args.first().copied())?;
    let p2 = make_dom_point_from_init(vm, args.get(1).copied())?;
    let p3 = make_dom_point_from_init(vm, args.get(2).copied())?;
    let p4 = make_dom_point_from_init(vm, args.get(3).copied())?;
    init_tagged_props(vm, inst, "DOMQuad", &[("p1", p1), ("p2", p2), ("p3", p3), ("p4", p4)])
}

fn init_data_transfer(vm: &mut RegVm, inst: JsWord) -> Result<JsWord, JsTrap> {
    let none_w = vm.alloc_str("none".to_string());
    let items = vm.alloc_arr(Vec::new())?;
    let types = vm.alloc_arr(Vec::new())?;
    let files = vm.alloc_arr(Vec::new())?;
    let kv = vm.alloc_obj(None)?;
    init_tagged_props(
        vm,
        inst,
        "DataTransfer",
        &[
            ("dropEffect", none_w),
            ("effectAllowed", none_w),
            ("items", items),
            ("types", types),
            ("files", files),
            ("\x01dt_map", kv),
        ],
    )
}

fn init_static_range(vm: &mut RegVm, inst: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let oid = require_obj_arg(args, "StaticRange")?;
    let sc = opt_word(vm, Some(oid), "startContainer", JsWord::NULL);
    let ec = opt_word(vm, Some(oid), "endContainer", JsWord::NULL);
    let so = opt_num(vm, vm.get_obj_prop_by_name(oid, "startOffset"), 0.0) as i32;
    let eo = opt_num(vm, vm.get_obj_prop_by_name(oid, "endOffset"), 0.0) as i32;
    init_tagged_props(
        vm,
        inst,
        "StaticRange",
        &[
            ("startContainer", sc),
            ("startOffset", JsWord::from_int(so)),
            ("endContainer", ec),
            ("endOffset", JsWord::from_int(eo)),
            ("collapsed", JsWord::from_bool(sc == ec && so == eo)),
        ],
    )
}

fn init_rs_reader_ctor(vm: &mut RegVm, inst: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let oid = require_obj_arg(args, "ReadableStreamDefaultReader")?;
    if get_obj_str_prop(vm, oid, KEY_KIND).as_deref() != Some("ReadableStream") {
        return Err(JsTrap::TypeError("ReadableStreamDefaultReader requires ReadableStream".to_string()));
    }
    if vm.get_obj_prop_by_name(oid, "locked").is_some_and(|w| vm.is_truthy(w)) {
        return Err(JsTrap::TypeError("ReadableStream is locked".to_string()));
    }
    let stream = args[0];
    vm.set_own_slot_name(stream, "locked", JsWord::TRUE)?;
    let closed = vm.make_resolved_promise(JsWord::UNDEFINED)?;
    init_tagged_props(vm, inst, "ReadableStreamDefaultReader", &[(KEY_RS_STREAM, stream), ("closed", closed)])
}

fn init_ws_writer_ctor(vm: &mut RegVm, inst: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let oid = require_obj_arg(args, "WritableStreamDefaultWriter")?;
    if get_obj_str_prop(vm, oid, KEY_KIND).as_deref() != Some("WritableStream") {
        return Err(JsTrap::TypeError("WritableStreamDefaultWriter requires WritableStream".to_string()));
    }
    if vm.get_obj_prop_by_name(oid, "locked").is_some_and(|w| vm.is_truthy(w)) {
        return Err(JsTrap::TypeError("WritableStream is locked".to_string()));
    }
    let stream = args[0];
    vm.set_own_slot_name(stream, "locked", JsWord::TRUE)?;
    let closed = vm.make_resolved_promise(JsWord::UNDEFINED)?;
    let ready = vm.make_resolved_promise(JsWord::UNDEFINED)?;
    init_tagged_props(
        vm,
        inst,
        "WritableStreamDefaultWriter",
        &[("\x01ws_stream", stream), ("closed", closed), ("ready", ready), ("desiredSize", JsWord::from_int(1))],
    )
}

fn init_queuing_strategy(vm: &mut RegVm, inst: JsWord, args: &[JsWord], tag: &str) -> Result<JsWord, JsTrap> {
    let oid = require_obj_arg(args, tag)?;
    let hwm = opt_num(vm, vm.get_obj_prop_by_name(oid, "highWaterMark"), 0.0);
    init_tagged_props(vm, inst, tag, &[("highWaterMark", JsWord::from_f64(hwm))])
}

fn init_keyframe_effect(vm: &mut RegVm, inst: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let comp = vm.alloc_str("replace".to_string());
    init_tagged_props(
        vm,
        inst,
        "KeyframeEffect",
        &[("target", arg_or_undef(args, 0)), ("pseudoElement", JsWord::NULL), ("composite", comp)],
    )
}

fn init_image_data(vm: &mut RegVm, inst: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    if args.get(1).is_none_or(|&w| w == JsWord::UNDEFINED) {
        return Err(JsTrap::TypeError("ImageData requires at least 2 arguments".to_string()));
    }
    let (data_w, w, h) = if args[0].as_obj_id().is_some() {
        let w = vm.to_num(args[1]).max(0.0) as u32;
        let h = args.get(2).map_or(w, |&x| vm.to_num(x).max(0.0) as u32);
        (args[0], w, h)
    } else {
        let w = vm.to_num(args[0]).max(0.0) as u32;
        let h = vm.to_num(args[1]).max(0.0) as u32;
        let arr = vm.alloc_arr(Vec::new())?;
        (arr, w, h)
    };
    let cs = vm.alloc_str("srgb".to_string());
    init_tagged_props(
        vm,
        inst,
        "ImageData",
        &[("data", data_w), ("width", JsWord::from_f64(f64::from(w))), ("height", JsWord::from_f64(f64::from(h))), ("colorSpace", cs)],
    )
}

fn init_io_entry(vm: &mut RegVm, inst: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let oid = require_obj_arg(args, "IntersectionObserverEntry")?;
    init_tagged_props(
        vm,
        inst,
        "IntersectionObserverEntry",
        &[
            ("time", opt_word(vm, Some(oid), "time", JsWord::from_int(0))),
            ("target", opt_word(vm, Some(oid), "target", JsWord::NULL)),
            ("isIntersecting", opt_bool(vm, Some(oid), "isIntersecting")),
            ("intersectionRatio", opt_word(vm, Some(oid), "intersectionRatio", JsWord::from_int(0))),
        ],
    )
}

fn init_quota_error(vm: &mut RegVm, inst: JsWord, args: &[JsWord], doc: Option<&mut Document>) -> Result<JsWord, JsTrap> {
    let _ = init_dom_exception_obj(vm, inst, args, doc)?;
    let kw = vm.alloc_str("QuotaExceededError".to_string());
    set_obj_props(vm, inst, &[(KEY_KIND, kw), ("quota", JsWord::NULL), ("requested", JsWord::NULL)])
}

pub(super) fn call_ext_kind_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    kind: &str,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match kind {
        "BroadcastChannel" => {
            if let Some(res) = web_elem_event_op(vm, recv, oid, name, args, doc)? {
                return Ok(res);
            }
            match name {
                "postMessage" => {
                    if vm.get_obj_prop_by_name(oid, KEY_BC_CLOSED) == Some(JsWord::TRUE) {
                        return Err(throw_dom_exception(vm, "InvalidStateError", "BroadcastChannel is closed".to_string()));
                    }
                    if args.is_empty() {
                        return Err(JsTrap::TypeError("BroadcastChannel.postMessage requires 1 argument".to_string()));
                    }
                    Ok(JsWord::UNDEFINED)
                }
                "close" => {
                    vm.set_own_slot_name(recv, KEY_BC_CLOSED, JsWord::TRUE)?;
                    Ok(JsWord::UNDEFINED)
                }
                _ => Err(JsTrap::TypeError(format!("unknown BroadcastChannel.{name}"))),
            }
        }
        "CustomElementRegistry" => call_custom_elements_method(vm, name, args, doc),
        "DOMPoint" | "DOMPointReadOnly" => match name {
            "toJSON" => {
                let obj = vm.alloc_obj(None)?;
                for k in ["x", "y", "z", "w"] {
                    let v = vm.get_obj_prop_by_name(oid, k).unwrap_or(JsWord::from_int(0));
                    vm.set_own_slot_name(obj, k, v)?;
                }
                Ok(obj)
            }
            "matrixTransform" => Ok(recv),
            _ => Err(JsTrap::TypeError(format!("unknown {kind}.{name}"))),
        },
        "DOMQuad" => match name {
            "getBounds" => Ok(alloc_web_obj(vm, "DOMRect", "DOMRect")?),
            "toJSON" => {
                let obj = vm.alloc_obj(None)?;
                for k in ["p1", "p2", "p3", "p4"] {
                    let v = vm.get_obj_prop_by_name(oid, k).unwrap_or(JsWord::NULL);
                    vm.set_own_slot_name(obj, k, v)?;
                }
                Ok(obj)
            }
            _ => Err(JsTrap::TypeError(format!("unknown DOMQuad.{name}"))),
        },
        "DataTransfer" => match name {
            "setDragImage" | "clearData" => Ok(JsWord::UNDEFINED),
            "setData" => {
                if let (Some(k), Some(v)) = (args.first(), args.get(1)) {
                    let key = vm.format_word(*k);
                    if let Some(map) = vm.get_obj_prop_by_name(oid, "\x01dt_map") {
                        vm.set_own_slot_name(map, &key, *v)?;
                    }
                }
                Ok(JsWord::UNDEFINED)
            }
            "getData" => {
                let key = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                let val = vm
                    .get_obj_prop_by_name(oid, "\x01dt_map")
                    .and_then(|w| w.as_obj_id())
                    .and_then(|mo| vm.get_obj_prop_by_name(mo, &key))
                    .unwrap_or_else(|| vm.alloc_str(String::new()));
                Ok(val)
            }
            _ => Err(JsTrap::TypeError(format!("unknown DataTransfer.{name}"))),
        },
        "ByteLengthQueuingStrategy" => match name {
            "size" => Ok(args.first().and_then(|w| w.as_obj_id()).and_then(|o| vm.get_obj_prop_by_name(o, "byteLength")).unwrap_or(JsWord::UNDEFINED)),
            _ => Err(JsTrap::TypeError(format!("unknown ByteLengthQueuingStrategy.{name}"))),
        },
        "CountQueuingStrategy" => match name {
            "size" => Ok(JsWord::from_int(1)),
            _ => Err(JsTrap::TypeError(format!("unknown CountQueuingStrategy.{name}"))),
        },
        _ => Ok(JsWord::UNDEFINED),
    }
}

pub(super) const EXT_KIND_NAMES: &[&str] = &[
    "BroadcastChannel",
    "CustomElementRegistry",
    "DOMPoint",
    "DOMPointReadOnly",
    "DOMQuad",
    "DataTransfer",
    "ByteLengthQueuingStrategy",
    "CountQueuingStrategy",
    "KeyframeEffect",
    "DocumentTimeline",
    "StaticRange",
    "ImageData",
    "IntersectionObserverEntry",
    "QuotaExceededError",
];

pub(super) const EXT_CTORS: &[WebApiCtorDesc] = &[
    WebApiCtorDesc { global_name: "BroadcastChannel", internal_tag: "\x01BroadcastChannel", parent_global: Some("EventTarget"), hook_name: "\x01ctor_broadcast_channel", argc: 1, check_absent: true, subclass_only: false, init: Some(init_broadcast_channel), proto_methods: &["postMessage", "close"] },
    WebApiCtorDesc { global_name: "Document", internal_tag: CLS_DOCUMENT, parent_global: Some("Node"), hook_name: "\x01ctor_document", argc: 0, check_absent: false, subclass_only: false, init: Some(init_new_document), proto_methods: METHODS_DOCUMENT_FULL },
    WebApiCtorDesc { global_name: "CustomElementRegistry", internal_tag: CLS_CUSTOM_ELEMENT_REGISTRY, parent_global: None, hook_name: "\x01ctor_custom_element_registry", argc: 0, check_absent: false, subclass_only: false, init: Some(|vm, i, _, _| init_tagged_obj(vm, i, "CustomElementRegistry")), proto_methods: METHODS_CUSTOM_ELEM_REG },
    WebApiCtorDesc { global_name: "ProcessingInstruction", internal_tag: CLS_PROC_INSTR, parent_global: Some("CharacterData"), hook_name: "\x01ctor_proc_instr", argc: 2, check_absent: true, subclass_only: false, init: Some(init_proc_instr), proto_methods: &[] },
    WebApiCtorDesc { global_name: "Animation", internal_tag: CLS_ANIMATION, parent_global: Some("EventTarget"), hook_name: "\x01ctor_animation", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_animation_obj(vm, i, a)), proto_methods: METHODS_ANIMATION },
    WebApiCtorDesc { global_name: "ShadowAnimation", internal_tag: "\x01ShadowAnimation", parent_global: Some("Animation"), hook_name: "\x01ctor_shadow_animation", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_animation_obj(vm, i, a)), proto_methods: &[] },
    WebApiCtorDesc { global_name: "DocumentTimeline", internal_tag: "\x01DocumentTimeline", parent_global: Some("AnimationTimeline"), hook_name: "\x01ctor_doc_timeline", argc: 1, check_absent: true, subclass_only: false, init: Some(|vm, i, _, _| init_tagged_props(vm, i, "DocumentTimeline", &[("currentTime", JsWord::from_int(0))])), proto_methods: &[] },
    WebApiCtorDesc { global_name: "KeyframeEffect", internal_tag: "\x01KeyframeEffect", parent_global: Some("AnimationEffect"), hook_name: "\x01ctor_keyframe_effect", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_keyframe_effect(vm, i, a)), proto_methods: &["getKeyframes", "setKeyframes"] },
    WebApiCtorDesc { global_name: "SubmitEvent", internal_tag: "\x01SubmitEvent", parent_global: Some("Event"), hook_name: "\x01ctor_submit_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_ext(vm, i, a, "SubmitEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "ToggleEvent", internal_tag: "\x01ToggleEvent", parent_global: Some("Event"), hook_name: "\x01ctor_toggle_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_ext(vm, i, a, "ToggleEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "FormDataEvent", internal_tag: "\x01FormDataEvent", parent_global: Some("Event"), hook_name: "\x01ctor_form_data_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_ext(vm, i, a, "FormDataEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "CommandEvent", internal_tag: "\x01CommandEvent", parent_global: Some("Event"), hook_name: "\x01ctor_command_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_ext(vm, i, a, "CommandEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "MediaQueryListEvent", internal_tag: "\x01MediaQueryListEvent", parent_global: Some("Event"), hook_name: "\x01ctor_mql_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_ext(vm, i, a, "MediaQueryListEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "PageTransitionEvent", internal_tag: "\x01PageTransitionEvent", parent_global: Some("Event"), hook_name: "\x01ctor_page_transition_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_ext(vm, i, a, "PageTransitionEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "PageRevealEvent", internal_tag: "\x01PageRevealEvent", parent_global: Some("Event"), hook_name: "\x01ctor_page_reveal_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_ext(vm, i, a, "PageRevealEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "PageSwapEvent", internal_tag: "\x01PageSwapEvent", parent_global: Some("Event"), hook_name: "\x01ctor_page_swap_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_ext(vm, i, a, "PageSwapEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "TrackEvent", internal_tag: "\x01TrackEvent", parent_global: Some("Event"), hook_name: "\x01ctor_track_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_ext(vm, i, a, "TrackEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "AnimationPlaybackEvent", internal_tag: "\x01AnimationPlaybackEvent", parent_global: Some("Event"), hook_name: "\x01ctor_anim_playback_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_ext(vm, i, a, "AnimationPlaybackEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "NavigateEvent", internal_tag: "\x01NavigateEvent", parent_global: Some("Event"), hook_name: "\x01ctor_navigate_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_ext(vm, i, a, "NavigateEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "NavigationCurrentEntryChangeEvent", internal_tag: "\x01NavigationCurrentEntryChangeEvent", parent_global: Some("Event"), hook_name: "\x01ctor_nav_entry_change_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_ext(vm, i, a, "NavigationCurrentEntryChangeEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "CompositionEvent", internal_tag: "\x01CompositionEvent", parent_global: Some("UIEvent"), hook_name: "\x01ctor_composition_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_ext(vm, i, a, "CompositionEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "DragEvent", internal_tag: "\x01DragEvent", parent_global: Some("MouseEvent"), hook_name: "\x01ctor_drag_event", argc: 2, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_event_ext(vm, i, a, "DragEvent")), proto_methods: &[] },
    WebApiCtorDesc { global_name: "DOMPointReadOnly", internal_tag: "\x01DOMPointReadOnly", parent_global: None, hook_name: "\x01ctor_dom_point_ro", argc: 4, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_dom_point(vm, i, a, "DOMPointReadOnly")), proto_methods: &["matrixTransform", "toJSON"] },
    WebApiCtorDesc { global_name: "DOMPoint", internal_tag: "\x01DOMPoint", parent_global: Some("DOMPointReadOnly"), hook_name: "\x01ctor_dom_point", argc: 4, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_dom_point(vm, i, a, "DOMPoint")), proto_methods: &["matrixTransform", "toJSON"] },
    WebApiCtorDesc { global_name: "DOMQuad", internal_tag: "\x01DOMQuad", parent_global: None, hook_name: "\x01ctor_dom_quad", argc: 4, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_dom_quad(vm, i, a)), proto_methods: &["getBounds", "toJSON"] },
    WebApiCtorDesc { global_name: "DataTransfer", internal_tag: "\x01DataTransfer", parent_global: None, hook_name: "\x01ctor_data_transfer", argc: 0, check_absent: true, subclass_only: false, init: Some(|vm, i, _, _| init_data_transfer(vm, i)), proto_methods: &["setDragImage", "getData", "setData", "clearData"] },
    WebApiCtorDesc { global_name: "StaticRange", internal_tag: "\x01StaticRange", parent_global: None, hook_name: "\x01ctor_static_range", argc: 1, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_static_range(vm, i, a)), proto_methods: &[] },
    WebApiCtorDesc { global_name: "QuotaExceededError", internal_tag: "\x01QuotaExceededError", parent_global: Some("DOMException"), hook_name: "\x01ctor_quota_error", argc: 2, check_absent: true, subclass_only: false, init: Some(init_quota_error), proto_methods: &[] },
    WebApiCtorDesc { global_name: "IntersectionObserverEntry", internal_tag: "\x01IntersectionObserverEntry", parent_global: None, hook_name: "\x01ctor_io_entry", argc: 1, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_io_entry(vm, i, a)), proto_methods: &[] },
    WebApiCtorDesc { global_name: "ReadableStreamDefaultReader", internal_tag: CLS_RS_READER, parent_global: None, hook_name: "\x01ctor_rs_reader", argc: 1, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_rs_reader_ctor(vm, i, a)), proto_methods: METHODS_RS_READER },
    WebApiCtorDesc { global_name: "WritableStreamDefaultWriter", internal_tag: "\x01WritableStreamDefaultWriter", parent_global: None, hook_name: "\x01ctor_ws_writer", argc: 1, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_ws_writer_ctor(vm, i, a)), proto_methods: METHODS_WRITER },
    WebApiCtorDesc { global_name: "ByteLengthQueuingStrategy", internal_tag: "\x01ByteLengthQueuingStrategy", parent_global: None, hook_name: "\x01ctor_bl_qs", argc: 1, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_queuing_strategy(vm, i, a, "ByteLengthQueuingStrategy")), proto_methods: &["size"] },
    WebApiCtorDesc { global_name: "CountQueuingStrategy", internal_tag: "\x01CountQueuingStrategy", parent_global: None, hook_name: "\x01ctor_cnt_qs", argc: 1, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_queuing_strategy(vm, i, a, "CountQueuingStrategy")), proto_methods: &["size"] },
    WebApiCtorDesc { global_name: "ImageData", internal_tag: "\x01ImageData", parent_global: None, hook_name: "\x01ctor_image_data", argc: 3, check_absent: true, subclass_only: false, init: Some(|vm, i, a, _| init_image_data(vm, i, a)), proto_methods: &[] },
];
