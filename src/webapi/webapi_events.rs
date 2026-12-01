//! `Event` / `UIEvent` constructors, property helpers, and event listener dispatchers.

use crate::constants::vm_sentinels::KEY_EV_IMM_STOP;
use crate::constants::webapi::{KEY_KIND, MODIFIER_KEYS, MOUSE_COORD_KEYS, TOUCH_LIST_KEYS, WHEEL_DELTA_KEYS};
use crate::reg_intrinsics_std::KEY_EV_PATH;
use super::webapi_custom_elements::is_callable_word;
use super::webapi_dom_nodes::collect_web_cbs;
use super::webapi_platform::{init_tagged_obj, set_obj_props};
use super::webapi_timers::performance_now_ms;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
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
        init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, "detail"))
            .unwrap_or(JsWord::NULL)
    } else {
        JsWord::UNDEFINED
    };
    let kw = vm.alloc_str("Event".to_string());
    let tw = vm.alloc_str(ev_type);
    let ts = JsWord::from_f64(performance_now_ms(vm));
    for (k, v) in [
        (KEY_KIND, kw),
        ("type", tw),
        ("bubbles", bubbles),
        ("cancelable", cancelable),
        ("composed", composed),
        ("defaultPrevented", JsWord::FALSE),
        ("cancelBubble", JsWord::FALSE),
        ("returnValue", JsWord::TRUE),
        ("eventPhase", JsWord::from_int(0)),
        ("isTrusted", JsWord::FALSE),
        ("target", JsWord::NULL),
        ("currentTarget", JsWord::NULL),
        ("timeStamp", ts),
    ] {
        vm.set_obj_prop_name(inst, k, v)?;
    }
    if is_custom {
        vm.set_obj_prop_name(inst, "detail", detail)?;
    }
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
    vm.set_obj_prop_name(inst, "detail", num_opt(vm, "detail", 0))?;
    vm.set_obj_prop_name(inst, "view", JsWord::NULL)?;
    if matches!(kind_name, "MouseEvent" | "PointerEvent" | "WheelEvent") {
        for &k in MOUSE_COORD_KEYS {
            vm.set_obj_prop_name(inst, k, num_opt(vm, k, 0))?;
        }
        for &k in MODIFIER_KEYS {
            vm.set_obj_prop_name(inst, k, bool_opt(vm, k))?;
        }
        if kind_name == "PointerEvent" {
            vm.set_obj_prop_name(inst, "pointerId", num_opt(vm, "pointerId", 1))?;
            vm.set_obj_prop_name(inst, "width", num_opt(vm, "width", 1))?;
            vm.set_obj_prop_name(inst, "height", num_opt(vm, "height", 1))?;
            vm.set_obj_prop_name(inst, "pressure", num_opt(vm, "pressure", 0))?;
            let pt = init_oid
                .and_then(|o| vm.get_obj_prop_by_name(o, "pointerType"))
                .filter(|&w| !w.is_nullish())
                .map(|w| vm.format_word(w))
                .unwrap_or_default();
            let ptw = vm.alloc_str(pt);
            vm.set_obj_prop_name(inst, "pointerType", ptw)?;
            vm.set_obj_prop_name(inst, "isPrimary", bool_opt(vm, "isPrimary"))?;
        } else if kind_name == "WheelEvent" {
            for &k in WHEEL_DELTA_KEYS {
                vm.set_obj_prop_name(inst, k, num_opt(vm, k, 0))?;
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
        vm.set_obj_prop_name(inst, "key", kw)?;
        vm.set_obj_prop_name(inst, "code", cw)?;
        vm.set_obj_prop_name(inst, "keyCode", num_opt(vm, "keyCode", 0))?;
        vm.set_obj_prop_name(inst, "which", num_opt(vm, "which", 0))?;
        for &k in MODIFIER_KEYS {
            vm.set_obj_prop_name(inst, k, bool_opt(vm, k))?;
        }
        vm.set_obj_prop_name(inst, "repeat", bool_opt(vm, "repeat"))?;
    } else if kind_name == "FocusEvent" {
        let rt = init_oid.and_then(|o| vm.get_obj_prop_by_name(o, "relatedTarget")).unwrap_or(JsWord::NULL);
        vm.set_obj_prop_name(inst, "relatedTarget", rt)?;
    } else if kind_name == "InputEvent" {
        let data = init_oid.and_then(|o| vm.get_obj_prop_by_name(o, "data")).unwrap_or(JsWord::NULL);
        let it = init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, "inputType"))
            .filter(|&w| !w.is_nullish())
            .map(|w| vm.format_word(w))
            .unwrap_or_default();
        let itw = vm.alloc_str(it);
        vm.set_obj_prop_name(inst, "data", data)?;
        vm.set_obj_prop_name(inst, "inputType", itw)?;
        vm.set_obj_prop_name(inst, "isComposing", bool_opt(vm, "isComposing"))?;
    } else if kind_name == "TouchEvent" {
        for &k in TOUCH_LIST_KEYS {
            let v = match init_oid.and_then(|o| vm.get_obj_prop_by_name(o, k)) {
                Some(w) if w != JsWord::UNDEFINED => w,
                _ => vm.alloc_arr(Vec::new())?,
            };
            vm.set_obj_prop_name(inst, k, v)?;
        }
        for &k in MODIFIER_KEYS {
            vm.set_obj_prop_name(inst, k, bool_opt(vm, k))?;
        }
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
            let cancelable = vm
                .get_obj_prop_by_name(oid, "cancelable")
                .is_some_and(|w| vm.is_truthy(w));
            if cancelable {
                vm.set_obj_prop_name(recv, "defaultPrevented", JsWord::TRUE)?;
                vm.set_obj_prop_name(recv, "returnValue", JsWord::FALSE)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "stopPropagation" => {
            vm.set_obj_prop_name(recv, "cancelBubble", JsWord::TRUE)?;
            Ok(JsWord::UNDEFINED)
        }
        "stopImmediatePropagation" => {
            vm.set_obj_prop_name(recv, "cancelBubble", JsWord::TRUE)?;
            vm.set_obj_prop_name(recv, KEY_EV_IMM_STOP, JsWord::TRUE)?;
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
            vm.set_obj_prop_name(recv, "type", ty)?;
            vm.set_obj_prop_name(recv, "bubbles", bub)?;
            vm.set_obj_prop_name(recv, "cancelable", can)?;
            if name == "initCustomEvent" {
                vm.set_obj_prop_name(recv, "detail", args.get(3).copied().unwrap_or(JsWord::NULL))?;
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
        let _ = vm.set_obj_prop_name(ev, "target", recv);
        let _ = vm.set_obj_prop_name(ev, "currentTarget", recv);
        get_obj_str_prop(vm, eoid, "type").unwrap_or_default()
    } else {
        vm.format_word(ev)
    };
    let prop = format!("on{}", ev_ty.to_ascii_lowercase());
    fire_web_event_with_prop(vm, recv, oid, &prop, ev, &ev_ty, doc)?;
    Ok(JsWord::TRUE)
}

