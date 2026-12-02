//! Detached/inert DOM `Node`, `Element`, `Text`, and `Comment` WebAPI instances.

use crate::constants::webapi::{KEY_ABORT_LISTENERS, KEY_KIND, KEY_WEB_ATTRS, RECT_KEYS};
use crate::reg_intrinsics_std::apply_char_data_method;
use super::webapi_events::{alloc_web_obj, class_id_by_name, get_obj_str_prop};
use super::webapi_headers_usp::{read_kv_entries, write_kv_entries};
use super::webapi_platform::{
    init_tagged_obj, init_tagged_props, set_obj_props, set_own_prop_slot, set_uniform_prop,
};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

fn init_dom_node_fields(vm: &mut RegVm, inst: JsWord, kind: &str) -> Result<(), JsTrap> {
    let child_nodes = vm.alloc_arr(Vec::new())?;
    init_tagged_props(
        vm,
        inst,
        kind,
        &[
            ("parentNode", JsWord::NULL),
            ("parentElement", JsWord::NULL),
            ("previousSibling", JsWord::NULL),
            ("nextSibling", JsWord::NULL),
            ("firstChild", JsWord::NULL),
            ("lastChild", JsWord::NULL),
            ("ownerDocument", JsWord::from_host(HostBuiltin::Document)),
            ("isConnected", JsWord::FALSE),
            ("childNodes", child_nodes),
        ],
    )?;
    Ok(())
}

pub(super) fn init_web_kind(vm: &mut RegVm, inst: JsWord, kind: &str) -> Result<JsWord, JsTrap> {
    if matches!(kind, "EventTarget") {
        return init_tagged_obj(vm, inst, kind);
    }
    init_dom_node_fields(vm, inst, kind)?;
    let children = vm.alloc_arr(Vec::new())?;
    let empty_w = vm.alloc_str(String::new());
    set_own_prop_slot(vm, inst, "textContent", empty_w)?;
    if matches!(kind, "DocumentFragment") {
        let frag_name = vm.alloc_str("#document-fragment".to_string());
        return set_obj_props(
            vm,
            inst,
            &[
                ("nodeName", frag_name),
                ("nodeType", JsWord::from_int(11)),
                ("children", children),
            ],
        );
    }
    if matches!(kind, "Element" | "HTMLElement") {
        let div_w = vm.alloc_str("DIV".to_string());
        let st = alloc_web_obj(vm, "CSSStyleDeclaration", "CSSStyleDeclaration")?;
        let ds = vm.alloc_obj(class_id_by_name(vm, "DOMStringMap"))?;
        set_obj_props(
            vm,
            inst,
            &[
                ("nodeType", JsWord::from_int(1)),
                ("tagName", div_w),
                ("nodeName", div_w),
                ("children", children),
                ("innerHTML", empty_w),
                ("id", empty_w),
                ("className", empty_w),
                ("style", st),
                ("dataset", ds),
            ],
        )
    } else {
        set_obj_props(vm, inst, &[("nodeType", JsWord::from_int(1))])
    }
}

fn init_char_data_common(
    vm: &mut RegVm,
    inst: JsWord,
    kind: &str,
    node_name: &str,
    node_type: i32,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    let data = args
        .first()
        .copied()
        .filter(|&w| w != JsWord::UNDEFINED)
        .map(|w| vm.format_word(w))
        .unwrap_or_default();
    let len = data.encode_utf16().count() as i32;
    let dw = vm.alloc_str(data);
    let nm = vm.alloc_str(node_name.to_string());
    init_dom_node_fields(vm, inst, kind)?;
    set_obj_props(
        vm,
        inst,
        &[
            ("nodeType", JsWord::from_int(node_type)),
            ("nodeName", nm),
            ("data", dw),
            ("nodeValue", dw),
            ("textContent", dw),
            ("length", JsWord::from_int(len)),
        ],
    )
}

pub(super) fn init_audio_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let _ = init_web_kind(vm, inst, "HTMLElement")?;
    let raw_src = args
        .first()
        .copied()
        .filter(|&w| !w.is_nullish())
        .map(|w| vm.format_word(w))
        .unwrap_or_default();
    let trimmed_src = raw_src.trim();
    let resolved_src = if trimmed_src.is_empty() {
        String::new()
    } else if trimmed_src.starts_with("blob:") {
        trimmed_src.to_string()
    } else {
        crate::reg_intrinsics_std::resolve_page_url(&vm.page_url, trimmed_src)
    };
    let audio_tag = vm.alloc_str("AUDIO".to_string());
    let src_w = vm.alloc_str(resolved_src.clone());
    let auto_w = vm.alloc_str("auto".to_string());
    let out = init_tagged_props(
        vm,
        inst,
        "HTMLAudioElement",
        &[
            ("tagName", audio_tag),
            ("nodeName", audio_tag),
            ("src", src_w),
            ("currentSrc", src_w),
            ("paused", JsWord::TRUE),
            ("ended", JsWord::FALSE),
            ("currentTime", JsWord::from_int(0)),
            ("duration", JsWord::from_f64(f64::NAN)),
            ("readyState", JsWord::from_int(0)),
            ("volume", JsWord::from_int(1)),
            ("muted", JsWord::FALSE),
            ("loop", JsWord::FALSE),
            ("autoplay", JsWord::FALSE),
            ("preload", auto_w),
        ],
    )?;
    super::webapi_media::attach_media_source_to_url(vm, &resolved_src, doc)?;
    Ok(out)
}

pub(super) fn init_char_data_text(vm: &mut RegVm, inst: JsWord, args: &[JsWord], _doc: Option<&mut Document>) -> Result<JsWord, JsTrap> {
    init_char_data_common(vm, inst, "Text", "#text", 3, args)
}

pub(super) fn init_char_data_comment(vm: &mut RegVm, inst: JsWord, args: &[JsWord], _doc: Option<&mut Document>) -> Result<JsWord, JsTrap> {
    init_char_data_common(vm, inst, "Comment", "#comment", 8, args)
}


fn ensure_web_listeners_arr(vm: &mut RegVm, recv: JsWord, oid: u32) -> Result<u32, JsTrap> {
    if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_ABORT_LISTENERS).and_then(|w| w.as_arr_id()) {
        return Ok(aid);
    }
    let arr = vm.alloc_arr(Vec::new())?;
    vm.set_obj_prop_name(recv, KEY_ABORT_LISTENERS, arr)?;
    Ok(arr.as_arr_id().unwrap_or(0))
}

fn web_elem_attr_op(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
) -> Result<Option<JsWord>, JsTrap> {
    let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default().to_ascii_lowercase();
    let mut attrs = read_kv_entries(vm, oid, KEY_WEB_ATTRS);
    match name {
        "getAttribute" => {
            let found = attrs.into_iter().find(|(k, _)| k == &a0).map(|(_, v)| v);
            Ok(Some(found.map_or(JsWord::NULL, |v| vm.alloc_str(v))))
        }
        "setAttribute" => {
            let val = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            if let Some((_, slot)) = attrs.iter_mut().find(|(k, _)| k == &a0) {
                *slot = val;
            } else if !a0.is_empty() {
                attrs.push((a0, val));
            }
            write_kv_entries(vm, recv, oid, KEY_WEB_ATTRS, &attrs, true)?;
            Ok(Some(JsWord::UNDEFINED))
        }
        "hasAttribute" => Ok(Some(JsWord::from_bool(attrs.iter().any(|(k, _)| k == &a0)))),
        "removeAttribute" => {
            attrs.retain(|(k, _)| k != &a0);
            write_kv_entries(vm, recv, oid, KEY_WEB_ATTRS, &attrs, true)?;
            Ok(Some(JsWord::UNDEFINED))
        }
        "toggleAttribute" => {
            let exists = attrs.iter().any(|(k, _)| k == &a0);
            let force = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map(|w| vm.is_truthy(w));
            let want = force.unwrap_or(!exists);
            if want && !exists && !a0.is_empty() {
                attrs.push((a0, String::new()));
            } else if !want && exists {
                attrs.retain(|(k, _)| k != &a0);
            }
            write_kv_entries(vm, recv, oid, KEY_WEB_ATTRS, &attrs, true)?;
            Ok(Some(JsWord::from_bool(want)))
        }
        "getAttributeNames" => {
            let mut names = Vec::with_capacity(attrs.len());
            for (k, _) in attrs {
                names.push(vm.alloc_str(k));
            }
            Ok(Some(vm.alloc_arr(names)?))
        }
        "hasAttributes" => Ok(Some(JsWord::from_bool(!attrs.is_empty()))),
        _ => Ok(None),
    }
}

pub(super) fn collect_web_cbs(vm: &RegVm, oid: u32, ev_ty: &str) -> Vec<JsWord> {
    let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_ABORT_LISTENERS).and_then(|w| w.as_arr_id()) else {
        return Vec::new();
    };
    let rows = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
    let mut cbs = Vec::new();
    for r in rows {
        let Some(items) = r.as_arr_id().and_then(|p| vm.arrays.get(p as usize)) else {
            continue;
        };
        if items.first().is_some_and(|&w| vm.format_word(w) == ev_ty) {
            if let Some(&cb) = items.get(1) {
                cbs.push(cb);
            }
        }
    }
    cbs
}

pub(super) fn web_elem_event_op(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default().to_ascii_lowercase();
    match name {
        "addEventListener" => {
            let cb = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            if cb.as_func_id().is_some() || cb.as_nat_id().is_some() {
                let aid = ensure_web_listeners_arr(vm, recv, oid)?;
                let tw = vm.alloc_str(a0);
                let pair = vm.alloc_arr(vec![tw, cb])?;
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    arr.push(pair);
                }
            }
            Ok(Some(JsWord::UNDEFINED))
        }
        "removeEventListener" => {
            let cb = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_ABORT_LISTENERS).and_then(|w| w.as_arr_id()) {
                let rows = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
                let mut kept = Vec::with_capacity(rows.len());
                for r in rows {
                    let match_pair = r.as_arr_id().and_then(|p| vm.arrays.get(p as usize)).is_some_and(|items| {
                        let same_ty = items.first().is_some_and(|&w| vm.format_word(w) == a0);
                        let same_cb = items.get(1).copied() == Some(cb);
                        same_ty && same_cb
                    });
                    if !match_pair {
                        kept.push(r);
                    }
                }
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    *arr = kept;
                }
            }
            Ok(Some(JsWord::UNDEFINED))
        }
        "dispatchEvent" => {
            let ev = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let ev_ty = if let Some(eoid) = ev.as_obj_id() {
                let _ = vm.set_obj_prop_name(ev, "target", recv);
                let _ = vm.set_obj_prop_name(ev, "currentTarget", recv);
                vm.get_obj_prop_by_name(eoid, "type").map(|w| vm.format_word(w)).unwrap_or_default()
            } else {
                vm.format_word(ev)
            }.to_ascii_lowercase();
            let cbs = collect_web_cbs(vm, oid, &ev_ty);
            for cb in cbs {
                let _ = vm.call_word(cb, recv, &[ev], doc.as_deref_mut())?;
            }
            Ok(Some(JsWord::TRUE))
        }
        _ => Ok(None),
    }
}

pub(super) fn call_web_node_elem_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if let Some(res) = web_elem_attr_op(vm, recv, oid, name, args)? {
        return Ok(res);
    }
    if let Some(res) = web_elem_event_op(vm, recv, oid, name, args, doc)? {
        return Ok(res);
    }
    if let Some(res) = super::webapi_dom_parser::try_js_dom_query_method(vm, recv, name, args)? {
        return Ok(res);
    }
    match name {
        "appendChild" => {
            let child = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if let Some(aid) = vm.get_obj_prop_by_name(oid, "childNodes").and_then(|w| w.as_arr_id()) {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    arr.push(child);
                }
            }
            if let Some(aid) = vm.get_obj_prop_by_name(oid, "children").and_then(|w| w.as_arr_id()) {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    arr.push(child);
                }
            }
            if child.as_obj_id().is_some() {
                let _ = set_own_prop_slot(vm, child, "parentNode", recv);
                let _ = set_own_prop_slot(vm, child, "parentElement", recv);
            }
            Ok(child)
        }
        "removeChild" => {
            let child = args.first().copied().unwrap_or(JsWord::NULL);
            for k in ["childNodes", "children"] {
                if let Some(aid) = vm.get_obj_prop_by_name(oid, k).and_then(|w| w.as_arr_id()) {
                    if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                        arr.retain(|&w| w != child);
                    }
                }
            }
            Ok(child)
        }
        "insertBefore" | "replaceChild" => Ok(args.first().copied().unwrap_or(JsWord::NULL)),
        "appendData" | "deleteData" | "insertData" | "replaceData" | "substringData" => {
            let kind = get_obj_str_prop(vm, oid, KEY_KIND).unwrap_or_default();
            if kind != "Text" && kind != "Comment" {
                return Err(JsTrap::TypeError(format!("unknown WebElement.{name}")));
            }
            let cur = get_obj_str_prop(vm, oid, "data").unwrap_or_default();
            let (new_s, ret_s) = apply_char_data_method(vm, &cur, name, args)?;
            if let Some(s) = new_s {
                let len = s.encode_utf16().count() as i32;
                let sw = vm.alloc_str(s);
                set_own_prop_slot(vm, recv, "data", sw)?;
                set_own_prop_slot(vm, recv, "nodeValue", sw)?;
                set_own_prop_slot(vm, recv, "textContent", sw)?;
                set_own_prop_slot(vm, recv, "length", JsWord::from_int(len))?;
            }
            Ok(ret_s.map_or(JsWord::UNDEFINED, |s| vm.alloc_str(s)))
        }
        "cloneNode" => {
            let deep = args.first().is_some_and(|&w| vm.is_truthy(w));
            super::webapi_dom_proto::clone_detached_dom_node(vm, oid, deep, 0)
        }
        "hasChildNodes" => {
            let has = vm
                .get_obj_prop_by_name(oid, "childNodes")
                .and_then(|w| w.as_arr_id())
                .and_then(|aid| vm.arrays.get(aid as usize))
                .is_some_and(|a| !a.is_empty());
            Ok(JsWord::from_bool(has))
        }
        "isSameNode" | "isEqualNode" => Ok(JsWord::from_bool(args.first().copied() == Some(recv))),
        "contains" => {
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let found = target == recv
                || vm
                    .get_obj_prop_by_name(oid, "childNodes")
                    .and_then(|w| w.as_arr_id())
                    .and_then(|aid| vm.arrays.get(aid as usize))
                    .is_some_and(|a| a.contains(&target));
            Ok(JsWord::from_bool(found))
        }
        "getRootNode" => Ok(recv),
        "attachInternals" => {
            if vm.get_obj_prop_by_name(oid, "\x01elem_internals").is_some_and(|w| !w.is_nullish()) {
                return Err(super::webapi_media::throw_dom_exception(
                    vm,
                    "NotSupportedError",
                    "ElementInternals already attached to this element".to_string(),
                ));
            }
            let ei = super::webapi_elem::alloc_element_internals(vm, JsWord::NULL, JsWord::NULL)?;
            vm.set_obj_prop_name(recv, "\x01elem_internals", ei)?;
            Ok(ei)
        }
        "replaceChildren" => {
            let mut next_nodes = Vec::with_capacity(args.len());
            let mut next_elems = Vec::with_capacity(args.len());
            for &arg in args {
                if arg.as_obj_id().is_some() || arg.as_elem_id().is_some() {
                    next_nodes.push(arg);
                    next_elems.push(arg);
                } else if !arg.is_nullish() {
                    let txt = alloc_web_obj(vm, "Text", "Text")?;
                    let _ = init_char_data_text(vm, txt, &[arg], None)?;
                    next_nodes.push(txt);
                }
            }
            let cn_aid = vm.get_obj_prop_by_name(oid, "childNodes").and_then(|w| w.as_arr_id());
            if let Some(aid) = cn_aid {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    *arr = next_nodes;
                }
            }
            let ch_aid = vm.get_obj_prop_by_name(oid, "children").and_then(|w| w.as_arr_id());
            if let Some(aid) = ch_aid {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    *arr = next_elems;
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "remove" | "prepend" | "append" | "before" | "after" | "replaceWith"
        | "insertAdjacentHTML" | "insertAdjacentElement" | "insertAdjacentText"
        | "scrollIntoView" | "scrollTo" | "scroll" | "focus" | "blur" | "click"
        | "load" | "setText" | "setValue" | "setStyle" => Ok(JsWord::UNDEFINED),
        "pause" => {
            if get_obj_str_prop(vm, oid, KEY_KIND).as_deref() == Some("HTMLAudioElement") {
                vm.set_obj_prop_name(recv, "paused", JsWord::TRUE)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "play" => {
            if get_obj_str_prop(vm, oid, KEY_KIND).as_deref() == Some("HTMLAudioElement") {
                vm.set_obj_prop_name(recv, "paused", JsWord::FALSE)?;
            }
            vm.make_resolved_promise(JsWord::UNDEFINED)
        }
        "getClientRects" => vm.alloc_arr(Vec::new()),
        "getText" | "getValue" => Ok(vm.alloc_str(String::new())),
        "canPlayType" => {
            let m = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let r = crate::host_env::DecoderCaps::default().can_play_type(&m);
            Ok(vm.alloc_str(r.to_string()))
        }
        "getBoundingClientRect" => {
            let r = vm.alloc_obj(None)?;
            set_uniform_prop(vm, r, RECT_KEYS, JsWord::from_int(0))?;
            Ok(r)
        }
        _ => Err(JsTrap::TypeError(format!("unknown WebElement.{name}"))),
    }
}

