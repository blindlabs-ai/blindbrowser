//! `FontFaceSet`, `MediaQueryList`, `DOMStringMap`, `CSSStyleDeclaration`, and `CSSStyleSheet`.

use crate::constants::webapi::{KEY_CSS_RULES, KEY_CSS_SHEET_TEXT, KEY_DOC_FONTS, KEY_ST_ELEM, KEY_ST_INSTANCES, KEY_ST_LAST_CSS, KEY_ST_SNAP};
use super::webapi_events::{alloc_web_obj, class_id_by_name, get_obj_str_prop};
use super::webapi_fetch::ensure_global_arr_id;
use super::webapi_platform::init_tagged_props;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

pub(crate) fn make_or_get_font_face_set(vm: &mut RegVm) -> Result<JsWord, JsTrap> {
    let sym = vm.syms.intern(KEY_DOC_FONTS);
    if let Some(&cached) = vm.globals.get(&sym) {
        return Ok(cached);
    }
    let obj = alloc_web_obj(vm, "FontFaceSet", "FontFaceSet")?;
    let loaded = vm.alloc_str("loaded".to_string());
    let ready = vm.make_resolved_promise(obj)?;
    for (k, v) in [
        ("status", loaded),
        ("size", JsWord::from_int(0)),
        ("ready", ready),
        ("onloading", JsWord::NULL),
        ("onloadingdone", JsWord::NULL),
        ("onloadingerror", JsWord::NULL),
    ] {
        vm.set_obj_prop_name(obj, k, v)?;
    }
    vm.globals.insert(sym, obj);
    Ok(obj)
}

pub(super) fn call_font_face_set_method(
    vm: &mut RegVm,
    recv: JsWord,
    _oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "load" => {
            let arr = vm.alloc_arr(Vec::new())?;
            vm.make_resolved_promise(arr)
        }
        "check" | "dispatchEvent" => Ok(JsWord::TRUE),
        "add" => Ok(recv),
        "delete" | "has" => Ok(JsWord::FALSE),
        "clear" | "forEach" | "addEventListener" | "removeEventListener" => Ok(JsWord::UNDEFINED),
        "keys" | "values" | "entries" => vm.alloc_arr(Vec::new()),
        _ => Err(JsTrap::TypeError(format!("unknown FontFaceSet.{name}"))),
    }
}


pub(crate) fn make_media_query_list(vm: &mut RegVm, q_arg: Option<JsWord>) -> Result<JsWord, JsTrap> {
    let q = q_arg.map(|w| vm.format_word(w)).unwrap_or_default();
    let obj = alloc_web_obj(vm, "MediaQueryList", "MediaQueryList")?;
    let mw = vm.alloc_str(q);
    for (k, v) in [
        ("matches", JsWord::FALSE),
        ("media", mw),
        ("onchange", JsWord::NULL),
    ] {
        vm.set_obj_prop_name(obj, k, v)?;
    }
    Ok(obj)
}

pub(super) fn call_inert_event_target_method(
    _vm: &mut RegVm,
    _recv: JsWord,
    _oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "addEventListener" | "removeEventListener" | "addListener" | "removeListener" => {
            Ok(JsWord::UNDEFINED)
        }
        "dispatchEvent" => Ok(JsWord::TRUE),
        _ => Err(JsTrap::TypeError(format!("unknown MediaQueryList.{name}"))),
    }
}

pub(crate) fn make_or_get_dom_string_map(
    vm: &mut RegVm,
    eid: u32,
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let key = format!("\x01ds:{eid}");
    let sym = vm.syms.intern(&key);
    let (obj, freshly_created) = if let Some(&cached) = vm.globals.get(&sym) {
        (cached, false)
    } else {
        let cid = class_id_by_name(vm, "DOMStringMap");
        let poid = cid
            .and_then(|c| vm.resolve_proto_prop_mut(JsWord::from_class_id(c)).ok().flatten())
            .and_then(|w| w.as_obj_id());
        let o = vm.alloc_obj_with_proto(cid, poid, false, false)?;
        vm.globals.insert(sym, o);
        (o, true)
    };
    if freshly_created {
        if let Some(d) = doc {
            for (k, v) in d.dataset_entries(eid as usize) {
                let vw = vm.alloc_str(v);
                vm.set_obj_prop_name(obj, &k, vw)?;
            }
        }
    }
    Ok(obj)
}

fn kebab_to_camel(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut upper = false;
    for ch in s.trim().chars() {
        if ch == '-' {
            upper = !out.is_empty();
        } else if upper {
            out.push(ch.to_ascii_uppercase());
            upper = false;
        } else {
            out.push(ch);
        }
    }
    out
}

fn camel_to_kebab(s: &str) -> String {
    let mut out = String::with_capacity(s.len().saturating_add(4));
    for ch in s.trim().chars() {
        if ch.is_ascii_uppercase() {
            out.push('-');
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

fn collect_css_style_snap(vm: &RegVm, oid: u32) -> String {
    let Some(o) = vm.objects.get(oid as usize) else {
        return String::new();
    };
    let syms = vm.shapes.prop_syms(o.shape);
    let mut parts = Vec::new();
    for (idx, &sym) in syms.iter().enumerate() {
        let key = vm.syms.resolve(sym);
        if key.starts_with('\x01') || key == "cssText" || key == "length" {
            continue;
        }
        let Some(&val_w) = o.slots.get(idx) else { continue };
        if val_w == JsWord::UNDEFINED || val_w == JsWord::NULL {
            continue;
        }
        let val = vm.format_word(val_w);
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            parts.push(format!("{}: {};", camel_to_kebab(key), trimmed));
        }
    }
    parts.join(" ")
}

fn apply_css_text_props(vm: &mut RegVm, obj: JsWord, raw: &str) -> Result<(), JsTrap> {
    for decl in raw.split(';') {
        if let Some((k, v)) = decl.split_once(':') {
            let camel = kebab_to_camel(k);
            if !camel.is_empty() && !camel.starts_with('\x01') {
                let vw = vm.alloc_str(v.trim().to_string());
                vm.set_obj_prop_name(obj, &camel, vw)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn make_or_get_css_style(
    vm: &mut RegVm,
    eid: u32,
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let key = format!("\x01st:{eid}");
    let sym = vm.syms.intern(&key);
    if let Some(&cached) = vm.globals.get(&sym) {
        return Ok(cached);
    }
    let obj = alloc_web_obj(vm, "CSSStyleDeclaration", "CSSStyleDeclaration")?;
    vm.set_obj_prop_name(obj, KEY_ST_ELEM, JsWord::from_elem_id(eid))?;
    let raw_css = doc
        .and_then(|d| d.get_attr(eid as usize, "style"))
        .unwrap_or("")
        .to_string();
    let raw_w = vm.alloc_str(raw_css.clone());
    vm.set_obj_prop_name(obj, "cssText", raw_w)?;
    if !raw_css.is_empty() {
        apply_css_text_props(vm, obj, &raw_css)?;
    }
    let snap = obj.as_obj_id().map_or_else(String::new, |oid| collect_css_style_snap(vm, oid));
    let snap_w = vm.alloc_str(snap);
    vm.set_obj_prop_name(obj, KEY_ST_LAST_CSS, raw_w)?;
    vm.set_obj_prop_name(obj, KEY_ST_SNAP, snap_w)?;
    let arr_id = ensure_global_arr_id(vm, KEY_ST_INSTANCES)?;
    if let Some(arr) = vm.arrays.get_mut(arr_id as usize) {
        arr.push(obj);
    }
    vm.globals.insert(sym, obj);
    Ok(obj)
}

pub(crate) fn sync_dirty_css_styles(vm: &mut RegVm, doc: &mut Document) -> Result<(), JsTrap> {
    let items = vm
        .syms
        .get(KEY_ST_INSTANCES)
        .and_then(|s| vm.globals.get(&s))
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get(aid as usize).cloned())
        .unwrap_or_default();
    for st_w in items {
        let Some(oid) = st_w.as_obj_id() else { continue };
        let Some(eid) = vm.get_obj_prop_by_name(oid, KEY_ST_ELEM).and_then(|w| w.as_elem_id()) else {
            continue;
        };
        let last_css = get_obj_str_prop(vm, oid, KEY_ST_LAST_CSS).unwrap_or_default();
        let last_snap = get_obj_str_prop(vm, oid, KEY_ST_SNAP).unwrap_or_default();
        let cur_css = get_obj_str_prop(vm, oid, "cssText").unwrap_or_default();
        if cur_css != last_css {
            let _ = doc.set_attr(eid as usize, "style", &cur_css);
            apply_css_text_props(vm, st_w, &cur_css)?;
            let next_snap = collect_css_style_snap(vm, oid);
            let css_w = vm.alloc_str(cur_css);
            let snap_w = vm.alloc_str(next_snap);
            vm.set_obj_prop_name(st_w, KEY_ST_LAST_CSS, css_w)?;
            vm.set_obj_prop_name(st_w, KEY_ST_SNAP, snap_w)?;
        } else {
            let cur_snap = collect_css_style_snap(vm, oid);
            if cur_snap != last_snap {
                let _ = doc.set_attr(eid as usize, "style", &cur_snap);
                let css_w = vm.alloc_str(cur_snap);
                vm.set_obj_prop_name(st_w, "cssText", css_w)?;
                vm.set_obj_prop_name(st_w, KEY_ST_LAST_CSS, css_w)?;
                vm.set_obj_prop_name(st_w, KEY_ST_SNAP, css_w)?;
            }
        }
    }
    Ok(())
}

pub(super) fn call_css_style_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let raw_prop = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    let camel = kebab_to_camel(&raw_prop);
    match name {
        "setProperty" => {
            let val = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            let vw = vm.alloc_str(val);
            if !raw_prop.is_empty() && !raw_prop.starts_with('\x01') {
                vm.set_obj_prop_name(recv, &raw_prop, vw)?;
            }
            if !camel.is_empty() && !camel.starts_with('\x01') {
                vm.set_obj_prop_name(recv, &camel, vw)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "getPropertyValue" => {
            let found = vm
                .get_obj_prop_by_name(oid, &raw_prop)
                .or_else(|| vm.get_obj_prop_by_name(oid, &camel))
                .map(|w| vm.format_word(w))
                .unwrap_or_default();
            Ok(vm.alloc_str(found))
        }
        "removeProperty" => {
            let prev = vm
                .get_obj_prop_by_name(oid, &raw_prop)
                .or_else(|| vm.get_obj_prop_by_name(oid, &camel))
                .map(|w| vm.format_word(w))
                .unwrap_or_default();
            let empty = vm.alloc_str(String::new());
            if !raw_prop.is_empty() && !raw_prop.starts_with('\x01') {
                vm.set_obj_prop_name(recv, &raw_prop, empty)?;
            }
            if !camel.is_empty() && !camel.starts_with('\x01') {
                vm.set_obj_prop_name(recv, &camel, empty)?;
            }
            Ok(vm.alloc_str(prev))
        }
        "item" => Ok(vm.alloc_str(String::new())),
        _ => Err(JsTrap::TypeError(format!("unknown CSSStyleDeclaration.{name}"))),
    }
}


pub(super) fn init_css_style_sheet_obj(
    vm: &mut RegVm,
    inst: JsWord,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let empty_s = vm.alloc_str(String::new());
    let rules = vm.alloc_arr(Vec::new())?;
    init_tagged_props(
        vm,
        inst,
        "CSSStyleSheet",
        &[(KEY_CSS_SHEET_TEXT, empty_s), ("cssRules", rules), (KEY_CSS_RULES, rules)],
    )
}

pub(super) fn call_css_style_sheet_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "replaceSync" => {
            let text = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let tw = vm.alloc_str(text);
            vm.set_obj_prop_name(recv, KEY_CSS_SHEET_TEXT, tw)?;
            Ok(JsWord::UNDEFINED)
        }
        "replace" => {
            let text = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let tw = vm.alloc_str(text);
            vm.set_obj_prop_name(recv, KEY_CSS_SHEET_TEXT, tw)?;
            vm.make_resolved_promise(recv)
        }
        "insertRule" => {
            let rule_str = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let rw = vm.alloc_str(rule_str);
            let rule_obj = vm.alloc_obj(None)?;
            vm.set_obj_prop_name(rule_obj, "cssText", rw)?;
            let aid = vm.get_obj_prop_by_name(oid, KEY_CSS_RULES).and_then(|w| w.as_arr_id());
            let idx = args.get(1).map_or(0usize, |&w| vm.to_num(w).max(0.0) as usize);
            let inserted = if let Some(aid) = aid {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    let pos = idx.min(arr.len());
                    arr.insert(pos, rule_obj);
                    pos as i32
                } else {
                    0
                }
            } else {
                0
            };
            Ok(JsWord::from_int(inserted))
        }
        "deleteRule" => {
            let idx = args.first().map_or(0usize, |&w| vm.to_num(w).max(0.0) as usize);
            if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_CSS_RULES).and_then(|w| w.as_arr_id()) {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    if idx < arr.len() {
                        arr.remove(idx);
                    }
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown CSSStyleSheet.{name}"))),
    }
}

