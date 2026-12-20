//! `Event` / `UIEvent` constructors, property helpers, and event listener dispatchers.

use crate::constants::vm_sentinels::KEY_EV_IMM_STOP;
use crate::constants::webapi::{KEY_KIND, MODIFIER_KEYS, MOUSE_COORD_KEYS, TOUCH_LIST_KEYS, WHEEL_DELTA_KEYS};
use crate::reg_intrinsics_std::KEY_EV_PATH;
use super::webapi_custom_elements::is_callable_word;
use super::webapi_dom_nodes::collect_web_cbs;
use super::webapi_platform::{init_tagged_obj, set_obj_props, set_own_prop_slot};
use super::webapi_timers::performance_now_ms;
use crate::html5_forms::find_enclosing_form;
use crate::html_dom::{composed_event_path, Document, NodeId};
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

pub(super) fn get_obj_str_prop(vm: &RegVm, oid: u32, prop: &str) -> Option<String> {
    let sid = vm.get_obj_prop_by_name(oid, prop)?.as_str_id()?;
    vm.strings.get(sid as usize).cloned()
}

// =========================================================================
// Web Platform APIs: Event, ReadableStream, FontFaceSet, Observers,
// DOMStringMap, CSSStyleDeclaration, HTMLScriptElement, ArrayBuffer, TypedArray
// =========================================================================

pub(super) fn class_id_by_name(vm: &RegVm, global_name: &str) -> Option<u32> {
    vm.syms
        .get(global_name)
        .and_then(|s| vm.globals.get(&s))
        .and_then(|w| w.as_class_id())
}

pub(super) fn alloc_web_obj(vm: &mut RegVm, global_name: &str, kind: &str) -> Result<JsWord, JsTrap> {
    let cid = class_id_by_name(vm, global_name);
    let mut proto_oid = None;
    if let Some(c) = cid {
        proto_oid = vm
            .resolve_proto_prop_mut(JsWord::from_class_id(c))?
            .and_then(|w| w.as_obj_id());
        if let Some(poid) = proto_oid {
            super::webidl_nonnode_proto::ensure_webidl_iface_proto(vm, c, poid)?;
        }
    }
    let obj = vm.alloc_obj_with_proto(cid, proto_oid, false, false)?;
    init_tagged_obj(vm, obj, kind)
}

pub(super) fn alloc_web_obj_props(
    vm: &mut RegVm,
    global_name: &str,
    kind: &str,
    props: &[(&str, JsWord)],
) -> Result<JsWord, JsTrap> {
    let obj = alloc_web_obj(vm, global_name, kind)?;
    set_obj_props(vm, obj, props)
}

pub(super) fn ev_slot_key(prop: &str) -> Option<&'static str> {
    match prop {
        "type" => Some("\x01ev_type"),
        "bubbles" => Some("\x01ev_bubbles"),
        "cancelable" => Some("\x01ev_cancelable"),
        "composed" => Some("\x01ev_composed"),
        "defaultPrevented" => Some("\x01ev_defaultPrevented"),
        "cancelBubble" => Some("\x01ev_cancelBubble"),
        "returnValue" => Some("\x01ev_returnValue"),
        "eventPhase" => Some("\x01ev_eventPhase"),
        "target" | "srcElement" => Some("\x01ev_target"),
        "currentTarget" => Some("\x01ev_currentTarget"),
        "timeStamp" => Some("\x01ev_timeStamp"),
        "isTrusted" => Some("\x01ev_isTrusted"),
        "detail" => Some("\x01ev_detail"),
        _ => None,
    }
}

pub(super) fn get_ev_slot(vm: &RegVm, oid: u32, prop: &str) -> Option<JsWord> {
    ev_slot_key(prop)
        .and_then(|k| vm.get_obj_prop_by_name(oid, k))
        .or_else(|| vm.get_obj_prop_by_name(oid, prop))
}

pub(super) fn set_ev_slot(
    vm: &mut RegVm,
    ev: JsWord,
    prop: &str,
    val: JsWord,
) -> Result<(), JsTrap> {
    let key = ev_slot_key(prop).unwrap_or(prop);
    vm.set_own_slot_name(ev, key, val)
}

fn cached_ev_is_trusted_getter(vm: &mut RegVm) -> Result<JsWord, JsTrap> {
    let key_sym = vm.syms.intern("\x01fn_ev_is_trusted");
    if let Some(&g) = vm.globals.get(&key_sym) {
        return Ok(g);
    }
    let g = super::webidl_nonnode_proto::alloc_proto_accessor_fn(
        vm,
        format!("{}Event:isTrusted", super::webidl_nonnode_proto::WEBIDL_GET_PREFIX),
        false,
    )?;
    vm.globals.insert(key_sym, g);
    Ok(g)
}

pub(super) fn init_event_slots(
    vm: &mut RegVm,
    inst: JsWord,
    ev_type: JsWord,
    bubbles: JsWord,
    cancelable: JsWord,
    composed: JsWord,
    trusted: bool,
    detail: Option<JsWord>,
) -> Result<(), JsTrap> {
    let kw = vm.alloc_str("Event".to_string());
    let ts = JsWord::from_f64(performance_now_ms(vm));
    for (k, v) in [
        (KEY_KIND, kw),
        ("\x01ev_type", ev_type),
        ("\x01ev_bubbles", bubbles),
        ("\x01ev_cancelable", cancelable),
        ("\x01ev_composed", composed),
        ("\x01ev_defaultPrevented", JsWord::FALSE),
        ("\x01ev_cancelBubble", JsWord::FALSE),
        ("\x01ev_returnValue", JsWord::TRUE),
        ("\x01ev_eventPhase", JsWord::from_int(0)),
        ("\x01ev_isTrusted", JsWord::from_bool(trusted)),
        ("\x01ev_target", JsWord::NULL),
        ("\x01ev_currentTarget", JsWord::NULL),
        ("\x01ev_timeStamp", ts),
    ] {
        set_own_prop_slot(vm, inst, k, v)?;
    }
    if let Some(dw) = detail {
        set_own_prop_slot(vm, inst, "\x01ev_detail", dw)?;
    }
    if let Some(oid) = inst.as_obj_id() {
        let sym = vm.syms.intern("isTrusted");
        vm.set_own_slot_name(inst, "isTrusted", JsWord::UNDEFINED)?;
        let getter = cached_ev_is_trusted_getter(vm)?;
        vm.set_accessor(oid, sym, getter, JsWord::UNDEFINED);
        vm.set_prop_flags(oid, sym, 1 | 4);
    }
    Ok(())
}

pub(super) fn init_event_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    is_custom: bool,
) -> Result<JsWord, JsTrap> {
    let ev_type = args
        .first()
        .copied()
        .filter(|&w| w != JsWord::UNDEFINED)
        .map(|w| vm.format_word(w))
        .unwrap_or_default();
    let init_oid = args.get(1).and_then(|w| w.as_obj_id());
    let get_init_bool = |vm: &RegVm, prop: &str| -> bool {
        init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, prop))
            .is_some_and(|w| vm.is_truthy(w))
    };
    let bubbles = JsWord::from_bool(get_init_bool(vm, "bubbles"));
    let cancelable = JsWord::from_bool(get_init_bool(vm, "cancelable"));
    let composed = JsWord::from_bool(get_init_bool(vm, "composed"));
    let detail = if is_custom {
        Some(
            init_oid
                .and_then(|o| vm.get_obj_prop_by_name(o, "detail"))
                .unwrap_or(JsWord::NULL),
        )
    } else {
        None
    };
    let tw = vm.alloc_str(ev_type);
    init_event_slots(vm, inst, tw, bubbles, cancelable, composed, false, detail)?;
    Ok(inst)
}

pub(super) fn init_ui_event_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    kind_name: &str,
) -> Result<JsWord, JsTrap> {
    let _ = init_event_obj(vm, inst, args, false)?;
    let init_oid = args.get(1).and_then(|w| w.as_obj_id());
    let num_opt = |vm: &RegVm, k: &str, def: i32| -> JsWord {
        init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, k))
            .filter(|&w| !w.is_nullish())
            .map_or(JsWord::from_int(def), |w| JsWord::from_num(vm.to_num(w)))
    };
    let bool_opt = |vm: &RegVm, k: &str| -> JsWord {
        JsWord::from_bool(
            init_oid
                .and_then(|o| vm.get_obj_prop_by_name(o, k))
                .is_some_and(|w| vm.is_truthy(w)),
        )
    };
    set_ev_slot(vm, inst, "detail", num_opt(vm, "detail", 0))?;
    vm.set_own_slot_name(inst, "view", JsWord::NULL)?;
    if matches!(kind_name, "MouseEvent" | "PointerEvent" | "WheelEvent") {
        for &k in MOUSE_COORD_KEYS {
            vm.set_own_slot_name(inst, k, num_opt(vm, k, 0))?;
        }
        for &k in MODIFIER_KEYS {
            vm.set_own_slot_name(inst, k, bool_opt(vm, k))?;
        }
        if kind_name == "PointerEvent" {
            vm.set_own_slot_name(inst, "pointerId", num_opt(vm, "pointerId", 1))?;
            vm.set_own_slot_name(inst, "width", num_opt(vm, "width", 1))?;
            vm.set_own_slot_name(inst, "height", num_opt(vm, "height", 1))?;
            vm.set_own_slot_name(inst, "pressure", num_opt(vm, "pressure", 0))?;
            let pt = init_oid
                .and_then(|o| vm.get_obj_prop_by_name(o, "pointerType"))
                .filter(|&w| !w.is_nullish())
                .map(|w| vm.format_word(w))
                .unwrap_or_default();
            let ptw = vm.alloc_str(pt);
            vm.set_own_slot_name(inst, "pointerType", ptw)?;
            vm.set_own_slot_name(inst, "isPrimary", bool_opt(vm, "isPrimary"))?;
        } else if kind_name == "WheelEvent" {
            for &k in WHEEL_DELTA_KEYS {
                vm.set_own_slot_name(inst, k, num_opt(vm, k, 0))?;
            }
        }
    } else if kind_name == "KeyboardEvent" {
        let key_s = init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, "key"))
            .filter(|&w| !w.is_nullish())
            .map(|w| vm.format_word(w))
            .unwrap_or_default();
        let code_s = init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, "code"))
            .filter(|&w| !w.is_nullish())
            .map(|w| vm.format_word(w))
            .unwrap_or_default();
        let kw = vm.alloc_str(key_s);
        let cw = vm.alloc_str(code_s);
        for (k, v) in [
            ("key", kw),
            ("code", cw),
            ("keyCode", num_opt(vm, "keyCode", 0)),
            ("which", num_opt(vm, "which", 0)),
            ("repeat", bool_opt(vm, "repeat")),
        ] {
            vm.set_own_slot_name(inst, k, v)?;
            if let Some(oid) = inst.as_obj_id() {
                let sym = vm.syms.intern(k);
                vm.set_prop_flags(oid, sym, 1);
            }
        }
        for &k in MODIFIER_KEYS {
            vm.set_own_slot_name(inst, k, bool_opt(vm, k))?;
        }
    } else if kind_name == "FocusEvent" {
        let rt = init_oid.and_then(|o| vm.get_obj_prop_by_name(o, "relatedTarget")).unwrap_or(JsWord::NULL);
        vm.set_own_slot_name(inst, "relatedTarget", rt)?;
    } else if kind_name == "InputEvent" {
        let data = init_oid.and_then(|o| vm.get_obj_prop_by_name(o, "data")).unwrap_or(JsWord::NULL);
        let it = init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, "inputType"))
            .filter(|&w| !w.is_nullish())
            .map(|w| vm.format_word(w))
            .unwrap_or_default();
        let itw = vm.alloc_str(it);
        vm.set_own_slot_name(inst, "data", data)?;
        vm.set_own_slot_name(inst, "inputType", itw)?;
        vm.set_own_slot_name(inst, "isComposing", bool_opt(vm, "isComposing"))?;
    } else if kind_name == "TouchEvent" {
        for &k in TOUCH_LIST_KEYS {
            let v = match init_oid.and_then(|o| vm.get_obj_prop_by_name(o, k)) {
                Some(w) if w != JsWord::UNDEFINED => w,
                _ => vm.alloc_arr(Vec::new())?,
            };
            vm.set_own_slot_name(inst, k, v)?;
        }
        for &k in MODIFIER_KEYS {
            vm.set_own_slot_name(inst, k, bool_opt(vm, k))?;
        }
    }
    Ok(inst)
}

/// Initializes a W3C CSP3 `SecurityPolicyViolationEvent` instance inheriting `Event`.
pub(super) fn init_csp_violation_event(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    const CSP_STR_DEFAULTS: &[(&str, &str)] = &[
        ("documentURI", ""),
        ("referrer", ""),
        ("blockedURI", ""),
        ("effectiveDirective", ""),
        ("violatedDirective", ""),
        ("originalPolicy", ""),
        ("sourceFile", ""),
        ("sample", ""),
        ("disposition", "enforce"),
    ];
    const CSP_NUM_KEYS: &[&str] = &["statusCode", "lineNumber", "columnNumber"];
    let _ = init_event_obj(vm, inst, args, false)?;
    let init_oid = args.get(1).and_then(|w| w.as_obj_id());
    for &(k, def) in CSP_STR_DEFAULTS {
        let s = init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, k))
            .filter(|&w| !w.is_nullish())
            .map_or_else(|| def.to_string(), |w| vm.format_word(w));
        let sw = vm.alloc_str(s);
        vm.set_own_slot_name(inst, k, sw)?;
    }
    for &k in CSP_NUM_KEYS {
        let v = init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, k))
            .filter(|&w| !w.is_nullish())
            .map_or(JsWord::from_int(0), |w| JsWord::from_num(vm.to_num(w)));
        vm.set_own_slot_name(inst, k, v)?;
    }
    Ok(inst)
}

pub(super) fn call_event_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "preventDefault" => {
            let cancelable = get_ev_slot(vm, oid, "cancelable")
                .is_some_and(|w| vm.is_truthy(w));
            if cancelable {
                set_ev_slot(vm, recv, "defaultPrevented", JsWord::TRUE)?;
                set_ev_slot(vm, recv, "returnValue", JsWord::FALSE)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "stopPropagation" => {
            set_ev_slot(vm, recv, "cancelBubble", JsWord::TRUE)?;
            Ok(JsWord::UNDEFINED)
        }
        "stopImmediatePropagation" => {
            set_ev_slot(vm, recv, "cancelBubble", JsWord::TRUE)?;
            set_own_prop_slot(vm, recv, KEY_EV_IMM_STOP, JsWord::TRUE)?;
            Ok(JsWord::UNDEFINED)
        }
        "composedPath" => {
            let items = vm
                .get_obj_prop_by_name(oid, KEY_EV_PATH)
                .and_then(|w| w.as_arr_id())
                .and_then(|aid| vm.arrays.get(aid as usize))
                .cloned()
                .unwrap_or_default();
            vm.alloc_arr(items)
        }
        "initEvent" | "initCustomEvent" => {
            let ty = vm.alloc_str(args.first().map(|&w| vm.format_word(w)).unwrap_or_default());
            let bub = JsWord::from_bool(args.get(1).is_some_and(|&w| vm.is_truthy(w)));
            let can = JsWord::from_bool(args.get(2).is_some_and(|&w| vm.is_truthy(w)));
            set_ev_slot(vm, recv, "type", ty)?;
            set_ev_slot(vm, recv, "bubbles", bub)?;
            set_ev_slot(vm, recv, "cancelable", can)?;
            if name == "initCustomEvent" {
                set_ev_slot(vm, recv, "detail", args.get(3).copied().unwrap_or(JsWord::NULL))?;
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown Event.{name}"))),
    }
}


pub(super) fn has_web_event_handlers(vm: &RegVm, target_oid: u32, prop: &str, ev_ty: &str) -> bool {
    let has_on = vm.get_obj_prop_by_name(target_oid, prop).is_some_and(is_callable_word);
    has_on || !collect_web_cbs(vm, target_oid, &ev_ty.to_ascii_lowercase()).is_empty()
}

pub(super) fn fire_web_event_with_prop(
    vm: &mut RegVm,
    target: JsWord,
    target_oid: u32,
    prop: &str,
    ev: JsWord,
    ev_ty: &str,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    if let Some(h) = vm.get_obj_prop_by_name(target_oid, prop).filter(|&w| is_callable_word(w)) {
        let _ = vm.call_word(h, target, &[ev], doc.as_deref_mut())?;
    }
    let cbs = collect_web_cbs(vm, target_oid, &ev_ty.to_ascii_lowercase());
    for cb in cbs {
        let _ = vm.call_word(cb, target, &[ev], doc.as_deref_mut())?;
    }
    Ok(())
}

pub(super) fn dispatch_web_event_with_prop(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    ev: JsWord,
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let ev_ty = if let Some(eoid) = ev.as_obj_id() {
        let _ = set_ev_slot(vm, ev, "target", recv);
        let _ = set_ev_slot(vm, ev, "currentTarget", recv);
        get_ev_slot(vm, eoid, "type")
            .and_then(|w| w.as_str_id())
            .and_then(|sid| vm.strings.get(sid as usize).cloned())
            .unwrap_or_default()
    } else {
        vm.format_word(ev)
    };
    let prop = format!("on{}", ev_ty.to_ascii_lowercase());
    fire_web_event_with_prop(vm, recv, oid, &prop, ev, &ev_ty, doc)?;
    Ok(JsWord::TRUE)
}

fn make_dom_event_instance(
    vm: &mut RegVm,
    iface_name: &str,
    ev_type: &str,
    bubbles: bool,
    cancelable: bool,
    composed: bool,
    trusted: bool,
    submitter: Option<JsWord>,
) -> Result<JsWord, JsTrap> {
    let tw = vm.alloc_str(ev_type.to_string());
    let empty_w = vm.alloc_str(String::new());
    let ev = alloc_web_obj(vm, iface_name, "Event")?;
    init_event_slots(
        vm,
        ev,
        tw,
        JsWord::from_bool(bubbles),
        JsWord::from_bool(cancelable),
        JsWord::from_bool(composed),
        trusted,
        None,
    )?;
    set_own_prop_slot(vm, ev, "key", empty_w)?;
    if let Some(sub_w) = submitter {
        set_own_prop_slot(vm, ev, "submitter", sub_w)?;
    }
    Ok(ev)
}

fn is_ev_flag(vm: &RegVm, ev: JsWord, prop: &str) -> bool {
    ev.as_obj_id()
        .and_then(|oid| get_ev_slot(vm, oid, prop))
        .is_some_and(|w| vm.is_truthy(w))
}

pub(crate) const WINDOW_EVENT_NODE_ID: NodeId = usize::MAX;

pub(crate) fn event_dispatch_path(
    doc: &Document,
    node_id: NodeId,
    composed: bool,
    ev_lower: &str,
) -> Vec<(NodeId, NodeId)> {
    if node_id == WINDOW_EVENT_NODE_ID {
        return vec![(WINDOW_EVENT_NODE_ID, WINDOW_EVENT_NODE_ID)];
    }
    let mut path = composed_event_path(doc, node_id, composed);
    if path.is_empty() {
        path.push((node_id, node_id));
    }
    if ev_lower != "load" {
        if let Some(&(last_nid, retarget)) = path.last() {
            if last_nid == doc.root {
                path.push((WINDOW_EVENT_NODE_ID, retarget));
            }
        }
    }
    path
}

fn hop_word(nid: NodeId, target_id: NodeId, root_id: NodeId, target_w: JsWord) -> JsWord {
    if nid == WINDOW_EVENT_NODE_ID {
        JsWord::from_host(HostBuiltin::Window)
    } else if nid == target_id {
        target_w
    } else if nid == root_id {
        JsWord::from_host(HostBuiltin::Document)
    } else {
        JsWord::from_elem_id(nid as u32)
    }
}

fn resolve_listener_callable(vm: &mut RegVm, h: JsWord) -> Option<JsWord> {
    if let Some(sid) = h.as_str_id() {
        let name = vm.strings.get(sid as usize)?.clone();
        let sym = vm.syms.intern(&name);
        vm.globals.get(&sym).copied()
    } else {
        Some(h)
    }
}

fn run_event_hop(
    vm: &mut RegVm,
    hop_id: NodeId,
    target_id: NodeId,
    retarget_id: NodeId,
    root_id: NodeId,
    target_w: JsWord,
    ev: JsWord,
    ev_lower: &str,
    phase: i32,
    want_capture: Option<bool>,
    mut doc: Option<&mut Document>,
    fired: &mut usize,
) -> Result<bool, JsTrap> {
    let hop_target = hop_word(retarget_id, target_id, root_id, target_w);
    let hop_current = hop_word(hop_id, target_id, root_id, target_w);
    if ev.as_obj_id().is_some() {
        let _ = set_ev_slot(vm, ev, "target", hop_target);
        let _ = set_ev_slot(vm, ev, "currentTarget", hop_current);
        let _ = set_ev_slot(vm, ev, "eventPhase", JsWord::from_int(phase));
    }
    let bindings: Vec<(JsWord, bool, bool)> = vm
        .listeners
        .iter()
        .filter(|b| {
            b.node_id == hop_id
                && b.event == ev_lower
                && want_capture.is_none_or(|c| b.capture == c)
        })
        .map(|b| (b.handler, b.capture, b.once))
        .collect();
    for (h, cap, once) in bindings {
        if is_ev_flag(vm, ev, KEY_EV_IMM_STOP) {
            return Ok(false);
        }
        if once {
            let _ = vm.remove_listener_exact(hop_id, ev_lower, h, cap);
        }
        if h.as_obj_id().is_some() {
            let m = vm.get_prop_by_name_val(h, "handleEvent", doc.as_deref_mut())?;
            if m != JsWord::UNDEFINED {
                let _ = vm.call_word(m, h, &[ev], doc.as_deref_mut())?;
                *fired = fired.saturating_add(1);
            }
        } else if let Some(fn_w) = resolve_listener_callable(vm, h) {
            let _ = vm.call_word(fn_w, hop_current, &[ev], doc.as_deref_mut())?;
            *fired = fired.saturating_add(1);
        }
        if is_ev_flag(vm, ev, KEY_EV_IMM_STOP) {
            return Ok(false);
        }
    }
    Ok(!is_ev_flag(vm, ev, "cancelBubble"))
}

pub(crate) fn dispatch_live_dom_event(
    vm: &mut RegVm,
    node_id: NodeId,
    target_w: JsWord,
    iface_name: &str,
    ev_type: &str,
    bubbles: bool,
    cancelable: bool,
    composed: bool,
    trusted: bool,
    submitter: Option<JsWord>,
    mut doc: Option<&mut Document>,
) -> Result<(usize, bool), JsTrap> {
    let ev_lower = ev_type.trim().to_ascii_lowercase();
    let (root_id, path) = {
        let d = doc.as_deref().unwrap_or(&vm.detached_dom);
        (d.root, event_dispatch_path(d, node_id, composed, &ev_lower))
    };
    let has_listener = vm.listeners.iter().any(|b| {
        b.event == ev_lower && path.iter().any(|&(nid, _)| nid == b.node_id)
    });
    if !has_listener {
        return Ok((0, false));
    }
    let ev = make_dom_event_instance(
        vm,
        iface_name,
        &ev_lower,
        bubbles,
        cancelable,
        composed,
        trusted,
        submitter,
    )?;
    let path_words: Vec<JsWord> = path
        .iter()
        .map(|&(nid, _)| hop_word(nid, node_id, root_id, target_w))
        .collect();
    if let Ok(pw) = vm.alloc_arr(path_words) {
        let _ = vm.set_own_slot_name(ev, KEY_EV_PATH, pw);
    }
    let mut fired: usize = 0;
    let mut run = || -> Result<(), JsTrap> {
        let mut keep_going = true;
        for &(hop_id, retarget_id) in path.iter().skip(1).rev() {
            if !keep_going {
                break;
            }
            keep_going = run_event_hop(
                vm,
                hop_id,
                node_id,
                retarget_id,
                root_id,
                target_w,
                ev,
                &ev_lower,
                1,
                Some(true),
                doc.as_deref_mut(),
                &mut fired,
            )?;
        }
        if keep_going {
            let (t_id, t_retarget) = path[0];
            keep_going = run_event_hop(
                vm,
                t_id,
                node_id,
                t_retarget,
                root_id,
                target_w,
                ev,
                &ev_lower,
                2,
                None,
                doc.as_deref_mut(),
                &mut fired,
            )?;
        }
        if bubbles && keep_going {
            for &(hop_id, retarget_id) in path.iter().skip(1) {
                if !keep_going {
                    break;
                }
                keep_going = run_event_hop(
                    vm,
                    hop_id,
                    node_id,
                    retarget_id,
                    root_id,
                    target_w,
                    ev,
                    &ev_lower,
                    3,
                    Some(false),
                    doc.as_deref_mut(),
                    &mut fired,
                )?;
            }
        }
        Ok(())
    };
    let res = run();
    let _ = set_ev_slot(vm, ev, "currentTarget", JsWord::NULL);
    let _ = set_ev_slot(vm, ev, "eventPhase", JsWord::from_int(0));
    if let Ok(empty_path) = vm.alloc_arr(Vec::new()) {
        let _ = vm.set_own_slot_name(ev, KEY_EV_PATH, empty_path);
    }
    res?;
    Ok((fired, is_ev_flag(vm, ev, "defaultPrevented")))
}

/// Dispatches an existing `Event` object across the composed DOM path (used by `ElemId`/host
/// `dispatchEvent` so `Event` internal slots stay hidden from `Object.hasOwn`).
pub(crate) fn dispatch_dom_event_obj(
    vm: &mut RegVm,
    node_id: NodeId,
    target_w: JsWord,
    ev: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<bool, JsTrap> {
    let (ev_type, bubbles, composed) = if let Some(oid) = ev.as_obj_id() {
        let ty = get_ev_slot(vm, oid, "type")
            .map(|w| vm.format_word(w))
            .unwrap_or_default();
        let b = get_ev_slot(vm, oid, "bubbles").is_some_and(|w| vm.is_truthy(w));
        let c = get_ev_slot(vm, oid, "composed").is_some_and(|w| vm.is_truthy(w));
        (ty, b, c)
    } else {
        (vm.format_word(ev), false, false)
    };
    let ev_lower = ev_type.trim().to_ascii_lowercase();
    let (root_id, path) = {
        let d = doc.as_deref().unwrap_or(&vm.detached_dom);
        (d.root, event_dispatch_path(d, node_id, composed, &ev_lower))
    };
    if ev.as_obj_id().is_some() {
        let path_words: Vec<JsWord> = path
            .iter()
            .map(|&(nid, _)| hop_word(nid, node_id, root_id, target_w))
            .collect();
        if let Ok(pw) = vm.alloc_arr(path_words) {
            let _ = vm.set_own_slot_name(ev, KEY_EV_PATH, pw);
        }
    }
    let mut fired: usize = 0;
    let mut run = || -> Result<(), JsTrap> {
        let mut keep_going = !is_ev_flag(vm, ev, "cancelBubble")
            && !is_ev_flag(vm, ev, KEY_EV_IMM_STOP);
        for &(hop_id, retarget_id) in path.iter().skip(1).rev() {
            if !keep_going {
                break;
            }
            keep_going = run_event_hop(
                vm,
                hop_id,
                node_id,
                retarget_id,
                root_id,
                target_w,
                ev,
                &ev_lower,
                1,
                Some(true),
                doc.as_deref_mut(),
                &mut fired,
            )?;
        }
        if keep_going {
            let (t_id, t_retarget) = path[0];
            keep_going = run_event_hop(
                vm,
                t_id,
                node_id,
                t_retarget,
                root_id,
                target_w,
                ev,
                &ev_lower,
                2,
                None,
                doc.as_deref_mut(),
                &mut fired,
            )?;
        }
        if bubbles && keep_going {
            for &(hop_id, retarget_id) in path.iter().skip(1) {
                if !keep_going {
                    break;
                }
                keep_going = run_event_hop(
                    vm,
                    hop_id,
                    node_id,
                    retarget_id,
                    root_id,
                    target_w,
                    ev,
                    &ev_lower,
                    3,
                    Some(false),
                    doc.as_deref_mut(),
                    &mut fired,
                )?;
            }
        }
        Ok(())
    };
    let res = run();
    if ev.as_obj_id().is_some() {
        let _ = set_ev_slot(vm, ev, "currentTarget", JsWord::NULL);
        let _ = set_ev_slot(vm, ev, "eventPhase", JsWord::from_int(0));
        if let Ok(empty_path) = vm.alloc_arr(Vec::new()) {
            let _ = vm.set_own_slot_name(ev, KEY_EV_PATH, empty_path);
        }
    }
    res?;
    Ok(!is_ev_flag(vm, ev, "defaultPrevented"))
}

enum ClickActivation {
    Submit { form_id: NodeId, activator_id: NodeId },
    ToggleCheckbox { input_id: NodeId },
    SelectRadio { input_id: NodeId, form_id: Option<NodeId>, name: String },
}

fn find_owning_form(d: &Document, nid: NodeId) -> Option<NodeId> {
    if let Some(fid_attr) = d.get_attr(nid, "form") {
        let trimmed = fid_attr.trim();
        if !trimmed.is_empty() {
            return d
                .get_element_by_id(trimmed)
                .filter(|&id| d.element(id).is_some_and(|e| e.tag == "form"));
        }
    }
    find_enclosing_form(d, nid)
}

fn find_click_activator(d: &Document, target_nid: NodeId) -> Option<ClickActivation> {
    let mut cur = Some(target_nid);
    for _ in 0..48 {
        let nid = cur?;
        if let Some(el) = d.element(nid) {
            if el.tag == "button" {
                if el.attrs.iter().any(|a| a.name == "disabled") {
                    return None;
                }
                let ty = d.get_attr(nid, "type").unwrap_or("").trim().to_ascii_lowercase();
                if ty != "button" && ty != "reset" {
                    return find_owning_form(d, nid)
                        .map(|form_id| ClickActivation::Submit { form_id, activator_id: nid });
                }
                return None;
            }
            if el.tag == "input" {
                if el.attrs.iter().any(|a| a.name == "disabled") {
                    return None;
                }
                let ty = d.get_attr(nid, "type").unwrap_or("text").trim().to_ascii_lowercase();
                return match ty.as_str() {
                    "submit" | "image" => find_owning_form(d, nid)
                        .map(|form_id| ClickActivation::Submit { form_id, activator_id: nid }),
                    "checkbox" => Some(ClickActivation::ToggleCheckbox { input_id: nid }),
                    "radio" => Some(ClickActivation::SelectRadio {
                        input_id: nid,
                        form_id: find_owning_form(d, nid),
                        name: d.get_attr(nid, "name").unwrap_or("").to_string(),
                    }),
                    _ => None,
                };
            }
            if el.tag == "form" {
                return None;
            }
        }
        cur = d.node(nid).and_then(|n| n.parent);
    }
    None
}

fn select_radio_in_group(
    d: &mut Document,
    input_id: NodeId,
    form_id: Option<NodeId>,
    name: &str,
) -> bool {
    let was_checked = d
        .element(input_id)
        .is_some_and(|e| e.attrs.iter().any(|a| a.name == "checked"));
    if !name.is_empty() {
        let mut to_uncheck = Vec::new();
        for node in &d.nodes {
            let Some(el) = d.element(node.id) else { continue };
            if node.id == input_id || el.tag != "input" {
                continue;
            }
            let ty = d.get_attr(node.id, "type").unwrap_or("").trim().to_ascii_lowercase();
            let same_name = d.get_attr(node.id, "name").is_some_and(|n| n == name);
            if ty == "radio"
                && same_name
                && find_owning_form(d, node.id) == form_id
                && el.attrs.iter().any(|a| a.name == "checked")
            {
                to_uncheck.push(node.id);
            }
        }
        for oid in to_uncheck {
            let _ = d.remove_attr(oid, "checked");
        }
    }
    let _ = d.set_attr(input_id, "checked", "");
    !was_checked
}

pub(crate) fn run_click_default_activation(
    vm: &mut RegVm,
    target_nid: NodeId,
    trusted: bool,
    mut doc: Option<&mut Document>,
) -> Result<usize, JsTrap> {
    let act = {
        let d = doc.as_deref().unwrap_or(&vm.detached_dom);
        find_click_activator(d, target_nid)
    };
    let Some(act) = act else {
        return Ok(0);
    };
    match act {
        ClickActivation::Submit { form_id, activator_id } => {
            let form_w = JsWord::from_elem_id(form_id as u32);
            let sub_w = JsWord::from_elem_id(activator_id as u32);
            let (fired, _) = dispatch_live_dom_event(
                vm,
                form_id,
                form_w,
                "SubmitEvent",
                "submit",
                true,
                true,
                false,
                trusted,
                Some(sub_w),
                doc,
            )?;
            Ok(fired)
        }
        ClickActivation::ToggleCheckbox { input_id } => {
            let _ = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                let checked = d
                    .element(input_id)
                    .is_some_and(|e| e.attrs.iter().any(|a| a.name == "checked"));
                if checked {
                    let _ = d.remove_attr(input_id, "checked");
                } else {
                    let _ = d.set_attr(input_id, "checked", "");
                }
                Ok(())
            })?;
            let inp_w = JsWord::from_elem_id(input_id as u32);
            let (f1, _) = dispatch_live_dom_event(
                vm,
                input_id,
                inp_w,
                "Event",
                "input",
                true,
                false,
                true,
                trusted,
                None,
                doc.as_deref_mut(),
            )?;
            let (f2, _) = dispatch_live_dom_event(
                vm,
                input_id,
                inp_w,
                "Event",
                "change",
                true,
                false,
                false,
                trusted,
                None,
                doc,
            )?;
            Ok(f1.saturating_add(f2))
        }
        ClickActivation::SelectRadio { input_id, form_id, name } => {
            let changed = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                Ok(select_radio_in_group(d, input_id, form_id, &name))
            })?;
            if !changed {
                return Ok(0);
            }
            let inp_w = JsWord::from_elem_id(input_id as u32);
            let (f1, _) = dispatch_live_dom_event(
                vm,
                input_id,
                inp_w,
                "Event",
                "input",
                true,
                false,
                true,
                trusted,
                None,
                doc.as_deref_mut(),
            )?;
            let (f2, _) = dispatch_live_dom_event(
                vm,
                input_id,
                inp_w,
                "Event",
                "change",
                true,
                false,
                false,
                trusted,
                None,
                doc,
            )?;
            Ok(f1.saturating_add(f2))
        }
    }
}

pub(crate) fn click_element_two_phase(
    vm: &mut RegVm,
    recv: JsWord,
    node_id: NodeId,
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let (_, default_prevented) = dispatch_live_dom_event(
        vm,
        node_id,
        recv,
        "MouseEvent",
        "click",
        true,
        true,
        true,
        false,
        None,
        doc.as_deref_mut(),
    )?;
    if !default_prevented {
        let _ = run_click_default_activation(vm, node_id, false, doc)?;
    }
    Ok(JsWord::UNDEFINED)
}

