//! `FontFaceSet`, `MediaQueryList`, `DOMStringMap`, `CSSStyleDeclaration`, and `CSSStyleSheet`.

use crate::constants::webapi::{
    CLS_CSS_STYLE_DECL, CLS_DOM_STRING_MAP, KEY_CSS_RULES, KEY_CSS_SHEET_TEXT, KEY_DOC_FONTS,
    KEY_ST_LAST_CSS, KEY_ST_SNAP,
};
use super::webapi_cssom_defaults::{
    apply_css_text_props, clear_css_style_props, collect_css_style_snap, computed_initial_value,
    css_prop_from_js_name, default_display_for_tag, empty_str_word,
    ensure_css_style_proto_defaults, fmt_cs_key, fmt_st_key,
    is_computed_css_style_obj, js_word_eq_fast, js_word_to_css_str, kebab_to_camel,
    mark_css_style_dirty, populate_computed_style_obj, read_css_style_text_inner,
    sync_css_style_obj_from_doc, sync_dirty_css_styles_inner,
    KEY_ST_DIRTY_ARR, KEY_ST_DIRTY_FLAG,
};
use super::webapi_events::{alloc_web_obj, class_id_by_name, get_obj_str_prop};
use super::webapi_fetch::ensure_global_arr_id;
use super::webapi_platform::init_tagged_props;
use crate::html_dom::Document;
use crate::nanbox::{JsWord, SymId};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

const KEY_DS_ELEM: &str = "\x01ds_elem";
pub(crate) const KEY_DOC_ADOPTED_SHEETS: &str = "\x01doc_adopted_sheets";
pub(crate) const KEY_MEDIA_VIEWPORT_READY: &str = "\x01media_vp_ready";
pub(crate) const KEY_PREFERS_DARK: &str = "\x01prefers_dark";
const KEY_MQL_INSTANCES: &str = "\x01mql_instances";
const KEY_MQL_LISTENERS: &str = "\x01mql_listeners";

fn extract_css_sheet_text(vm: &RegVm, sheet: JsWord) -> Option<String> {
    let oid = sheet.as_obj_id()?;
    if get_obj_str_prop(vm, oid, crate::constants::webapi::KEY_KIND).as_deref() != Some("CSSStyleSheet") {
        return None;
    }
    let base = get_obj_str_prop(vm, oid, KEY_CSS_SHEET_TEXT).unwrap_or_default();
    let mut parts: Vec<String> = Vec::new();
    if !base.trim().is_empty() {
        parts.push(base);
    }
    if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_CSS_RULES).and_then(|w| w.as_arr_id()) {
        if let Some(arr) = vm.arrays.get(aid as usize) {
            for &rule in arr {
                if let Some(roid) = rule.as_obj_id() {
                    if let Some(txt) = get_obj_str_prop(vm, roid, "cssText") {
                        if !txt.trim().is_empty() {
                            parts.push(txt);
                        }
                    }
                }
            }
        }
    }
    Some(parts.join("\n"))
}

pub(crate) fn extract_adopted_sheet_texts(vm: &RegVm, val: JsWord) -> Result<Vec<String>, JsTrap> {
    let Some(aid) = val.as_arr_id() else {
        return Err(JsTrap::TypeError("adoptedStyleSheets must be an Array of CSSStyleSheet".to_string()));
    };
    let items = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Some(text) = extract_css_sheet_text(vm, item) else {
            return Err(JsTrap::TypeError("adoptedStyleSheets entry must be CSSStyleSheet".to_string()));
        };
        out.push(text);
    }
    Ok(out)
}

fn resync_adopted_stylesheets(vm: &RegVm, doc: Option<&mut Document>) {
    let Some(d) = doc else {
        return;
    };
    if let Some(arr_w) = vm
        .syms
        .get(KEY_DOC_ADOPTED_SHEETS)
        .and_then(|s| vm.globals.get(&s))
        .copied()
    {
        if let Ok(texts) = extract_adopted_sheet_texts(vm, arr_w) {
            d.set_doc_adopted_stylesheets(texts);
        }
    }
    if let Some(adopted_sym) = vm.syms.get("adoptedStyleSheets") {
        let sr_ids: Vec<usize> = d.shadow_adopted_stylesheets.keys().copied().collect();
        for sr_id in sr_ids {
            if let Some(arr_w) = vm.get_elem_expando(sr_id as u32, adopted_sym) {
                if let Ok(texts) = extract_adopted_sheet_texts(vm, arr_w) {
                    d.set_shadow_adopted_stylesheets(sr_id, texts);
                }
            }
        }
    }
}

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
        vm.set_own_slot_name(obj, k, v)?;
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
        "check" => {
            vm.record_usecounter_host_stub_noop();
            Ok(JsWord::FALSE)
        }
        "dispatchEvent" => {
            vm.record_usecounter_host_stub_noop();
            Ok(JsWord::TRUE)
        }
        "add" => Ok(recv),
        "delete" | "has" => Ok(JsWord::FALSE),
        "clear" | "forEach" | "addEventListener" | "removeEventListener" => {
            vm.record_usecounter_host_stub_noop();
            Ok(JsWord::UNDEFINED)
        }
        "keys" | "values" | "entries" => vm.alloc_arr(Vec::new()),
        _ => Err(JsTrap::TypeError(format!("unknown FontFaceSet.{name}"))),
    }
}


fn parse_media_px(raw: &str, vw: u32, vh: u32) -> Option<f64> {
    let s = raw.trim().to_ascii_lowercase();
    if let Some(v) = s.strip_suffix("px") {
        return v.trim().parse::<f64>().ok().filter(|n| n.is_finite());
    }
    if let Some(v) = s.strip_suffix("rem").or_else(|| s.strip_suffix("em")) {
        return v.trim().parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| n * 16.0);
    }
    if let Some(v) = s.strip_suffix("vw") {
        return v.trim().parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| n * 0.01 * f64::from(vw));
    }
    if let Some(v) = s.strip_suffix("vh") {
        return v.trim().parse::<f64>().ok().filter(|n| n.is_finite()).map(|n| n * 0.01 * f64::from(vh));
    }
    s.parse::<f64>().ok().filter(|n| n.is_finite())
}

fn eval_single_media_query(query: &str, vw: u32, vh: u32, vp_ready: bool, prefers_dark: bool) -> bool {
    let mut q = query.trim();
    if q.is_empty() {
        return true;
    }
    let mut negate = false;
    if let Some(rest) = q.strip_prefix("not ").or_else(|| q.strip_prefix("NOT ")) {
        negate = true;
        q = rest.trim_start();
    } else if let Some(rest) = q.strip_prefix("only ").or_else(|| q.strip_prefix("ONLY ")) {
        q = rest.trim_start();
    }
    let mut matched = true;
    let mut idx = 0usize;
    let bytes = q.as_bytes();
    while idx < bytes.len() {
        while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
            idx = idx.saturating_add(1);
        }
        if idx >= bytes.len() {
            break;
        }
        if bytes[idx] == b'(' {
            let start = idx.saturating_add(1);
            let mut depth = 1usize;
            idx = start;
            while idx < bytes.len() && depth > 0 {
                if bytes[idx] == b'(' {
                    depth = depth.saturating_add(1);
                } else if bytes[idx] == b')' {
                    depth = depth.saturating_sub(1);
                }
                idx = idx.saturating_add(1);
            }
            let end = if depth == 0 { idx.saturating_sub(1) } else { idx };
            let inner = q.get(start..end).unwrap_or("").trim();
            let ok = if let Some((k, v)) = inner.split_once(':') {
                let key = k.trim().to_ascii_lowercase();
                let val = v.trim().to_ascii_lowercase();
                match key.as_str() {
                    "min-width" => vp_ready
                        && parse_media_px(&val, vw, vh).is_some_and(|px| f64::from(vw) + 1e-6 >= px),
                    "max-width" => vp_ready
                        && parse_media_px(&val, vw, vh).is_some_and(|px| f64::from(vw) - 1e-6 <= px),
                    "width" => vp_ready
                        && parse_media_px(&val, vw, vh).is_some_and(|px| (f64::from(vw) - px).abs() <= 0.5),
                    "min-height" => vp_ready
                        && parse_media_px(&val, vw, vh).is_some_and(|px| f64::from(vh) + 1e-6 >= px),
                    "max-height" => vp_ready
                        && parse_media_px(&val, vw, vh).is_some_and(|px| f64::from(vh) - 1e-6 <= px),
                    "height" => vp_ready
                        && parse_media_px(&val, vw, vh).is_some_and(|px| (f64::from(vh) - px).abs() <= 0.5),
                    "prefers-color-scheme" => {
                        if val == "dark" {
                            prefers_dark
                        } else if val == "light" {
                            !prefers_dark
                        } else {
                            false
                        }
                    }
                    _ => false,
                }
            } else {
                false
            };
            if !ok {
                matched = false;
                break;
            }
        } else {
            let start = idx;
            while idx < bytes.len() && !bytes[idx].is_ascii_whitespace() && bytes[idx] != b'(' {
                idx = idx.saturating_add(1);
            }
            let tok = q.get(start..idx).unwrap_or("").trim().to_ascii_lowercase();
            if tok == "and" || tok.is_empty() {
                continue;
            }
            if !matches!(tok.as_str(), "all" | "screen") {
                matched = false;
                break;
            }
        }
    }
    if negate { !matched } else { matched }
}

pub(crate) fn eval_media_query(vm: &RegVm, query: &str) -> bool {
    let vp_ready = vm
        .syms
        .get(KEY_MEDIA_VIEWPORT_READY)
        .and_then(|s| vm.globals.get(&s))
        .copied()
        == Some(JsWord::TRUE);
    let prefers_dark = vm
        .syms
        .get(KEY_PREFERS_DARK)
        .and_then(|s| vm.globals.get(&s))
        .copied()
        == Some(JsWord::TRUE);
    let vw = vm.viewport_w.max(1);
    let vh = vm.viewport_h.max(1);
    query
        .split(',')
        .any(|part| eval_single_media_query(part, vw, vh, vp_ready, prefers_dark))
}

pub(crate) fn make_media_query_list(vm: &mut RegVm, q_arg: Option<JsWord>) -> Result<JsWord, JsTrap> {
    let q = q_arg.map(|w| vm.format_word(w)).unwrap_or_default();
    let matches = eval_media_query(vm, &q);
    let obj = alloc_web_obj(vm, "MediaQueryList", "MediaQueryList")?;
    let mw = vm.alloc_str(q);
    let listeners = vm.alloc_arr(Vec::new())?;
    for (k, v) in [
        ("matches", JsWord::from_bool(matches)),
        ("media", mw),
        ("onchange", JsWord::NULL),
        (KEY_MQL_LISTENERS, listeners),
    ] {
        vm.set_own_slot_name(obj, k, v)?;
    }
    let mql_aid = ensure_global_arr_id(vm, KEY_MQL_INSTANCES)?;
    if let Some(arr) = vm.arrays.get_mut(mql_aid as usize) {
        arr.push(obj);
    }
    Ok(obj)
}

pub(crate) fn update_media_query_lists(
    vm: &mut RegVm,
    mut doc: Option<&mut Document>,
) -> Result<usize, JsTrap> {
    let mqls = vm
        .syms
        .get(KEY_MQL_INSTANCES)
        .and_then(|s| vm.globals.get(&s))
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get(aid as usize).cloned())
        .unwrap_or_default();
    let mut fired = 0usize;
    for mql in mqls {
        let Some(oid) = mql.as_obj_id() else { continue };
        let media = get_obj_str_prop(vm, oid, "media").unwrap_or_default();
        let next_matches = eval_media_query(vm, &media);
        let prev_matches = vm
            .get_obj_prop_by_name(oid, "matches")
            .is_some_and(|w| w == JsWord::TRUE);
        if next_matches == prev_matches {
            continue;
        }
        vm.set_own_slot_name(mql, "matches", JsWord::from_bool(next_matches))?;
        let mut cbs = Vec::new();
        if let Some(onch) = vm
            .get_obj_prop_by_name(oid, "onchange")
            .filter(|&w| super::webapi_custom_elements::is_callable_word(w))
        {
            cbs.push(onch);
        }
        if let Some(l_aid) = vm.get_obj_prop_by_name(oid, KEY_MQL_LISTENERS).and_then(|w| w.as_arr_id()) {
            if let Some(arr) = vm.arrays.get(l_aid as usize) {
                for &cb in arr {
                    if super::webapi_custom_elements::is_callable_word(cb) && !cbs.contains(&cb) {
                        cbs.push(cb);
                    }
                }
            }
        }
        if cbs.is_empty() {
            continue;
        }
        let ev = vm.alloc_obj(None)?;
        let ty_w = vm.alloc_str("change".to_string());
        let media_w = vm.alloc_str(media);
        for (k, v) in [
            ("type", ty_w),
            ("matches", JsWord::from_bool(next_matches)),
            ("media", media_w),
            ("target", mql),
            ("currentTarget", mql),
        ] {
            vm.set_own_slot_name(ev, k, v)?;
        }
        for cb in cbs {
            fired = fired.saturating_add(1);
            let _ = vm.call_word(cb, mql, &[ev], doc.as_deref_mut())?;
        }
    }
    Ok(fired)
}

pub(super) fn call_inert_event_target_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "addEventListener" | "addListener" => {
            let (is_change, cb) = if name == "addListener" {
                (true, args.first().copied().unwrap_or(JsWord::UNDEFINED))
            } else {
                let ty = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                (ty == "change", args.get(1).copied().unwrap_or(JsWord::UNDEFINED))
            };
            if is_change && super::webapi_custom_elements::is_callable_word(cb) {
                if let Some(l_aid) = vm.get_obj_prop_by_name(oid, KEY_MQL_LISTENERS).and_then(|w| w.as_arr_id()) {
                    if let Some(arr) = vm.arrays.get_mut(l_aid as usize) {
                        if !arr.contains(&cb) {
                            arr.push(cb);
                        }
                    }
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "removeEventListener" | "removeListener" => {
            let (is_change, cb) = if name == "removeListener" {
                (true, args.first().copied().unwrap_or(JsWord::UNDEFINED))
            } else {
                let ty = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                (ty == "change", args.get(1).copied().unwrap_or(JsWord::UNDEFINED))
            };
            if is_change {
                if let Some(l_aid) = vm.get_obj_prop_by_name(oid, KEY_MQL_LISTENERS).and_then(|w| w.as_arr_id()) {
                    if let Some(arr) = vm.arrays.get_mut(l_aid as usize) {
                        arr.retain(|&w| w != cb);
                    }
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "dispatchEvent" => {
            let ev = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let ev_ty = ev
                .as_obj_id()
                .and_then(|eoid| get_obj_str_prop(vm, eoid, "type"))
                .unwrap_or_default();
            if ev_ty == "change" {
                if let Some(onch) = vm
                    .get_obj_prop_by_name(oid, "onchange")
                    .filter(|&w| super::webapi_custom_elements::is_callable_word(w))
                {
                    let _ = vm.call_word(onch, recv, &[ev], doc.as_deref_mut())?;
                }
                let list = vm
                    .get_obj_prop_by_name(oid, KEY_MQL_LISTENERS)
                    .and_then(|w| w.as_arr_id())
                    .and_then(|aid| vm.arrays.get(aid as usize).cloned())
                    .unwrap_or_default();
                for cb in list {
                    if super::webapi_custom_elements::is_callable_word(cb) {
                        let _ = vm.call_word(cb, recv, &[ev], doc.as_deref_mut())?;
                    }
                }
            }
            Ok(JsWord::TRUE)
        }
        _ => Err(JsTrap::TypeError(format!("unknown MediaQueryList.{name}"))),
    }
}

fn is_obj_of_cached_class(vm: &RegVm, oid: u32, cached_cid: Option<u32>, cls_name: &str) -> bool {
    match cached_cid {
        Some(cid) => vm.objects.get(oid as usize).and_then(|o| o.class_id) == Some(cid),
        None => vm
            .objects
            .get(oid as usize)
            .and_then(|o| o.class_id)
            .and_then(|cid| vm.classes.get(cid as usize))
            .is_some_and(|c| vm.syms.resolve(c.name) == cls_name),
    }
}

pub(crate) fn is_dom_string_map_obj(vm: &RegVm, oid: u32) -> bool {
    is_obj_of_cached_class(vm, oid, vm.dom_string_map_class_id, CLS_DOM_STRING_MAP)
}

fn dom_string_map_elem(vm: &RegVm, oid: u32) -> Option<u32> {
    vm.syms
        .get(KEY_DS_ELEM)
        .and_then(|s| vm.get_obj_slot_sym(oid, s))
        .and_then(|w| w.as_elem_id())
}

pub(crate) fn make_or_get_dom_string_map(
    vm: &mut RegVm,
    eid: u32,
    _doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let key = format!("\x01ds:{eid}");
    let sym = vm.syms.intern(&key);
    if let Some(&cached) = vm.globals.get(&sym) {
        return Ok(cached);
    }
    let cid = vm.dom_string_map_class_id.or_else(|| class_id_by_name(vm, "DOMStringMap"));
    let poid = cid
        .and_then(|c| vm.resolve_proto_prop_mut(JsWord::from_class_id(c)).ok().flatten())
        .and_then(|w| w.as_obj_id());
    let obj = vm.alloc_obj_with_proto(cid, poid, false, false)?;
    if let Some(oid) = obj.as_obj_id() {
        let elem_sym = vm.syms.intern(KEY_DS_ELEM);
        vm.write_obj_slot_sym_raw(oid, elem_sym, JsWord::from_elem_id(eid))?;
    }
    vm.globals.insert(sym, obj);
    Ok(obj)
}

pub(crate) fn try_get_dom_string_map_prop(
    vm: &mut RegVm,
    oid: u32,
    name: &str,
    doc: Option<&Document>,
) -> Option<JsWord> {
    if name.starts_with('\x01') || !is_dom_string_map_obj(vm, oid) {
        return None;
    }
    let eid = dom_string_map_elem(vm, oid)?;
    let val = doc.and_then(|d| d.dataset_get(eid as usize, name)).map(str::to_string)?;
    Some(vm.alloc_str(val))
}

pub(crate) fn try_set_dom_string_map_prop(
    vm: &mut RegVm,
    oid: u32,
    sym: SymId,
    val: JsWord,
    doc: Option<&mut Document>,
) -> Result<bool, JsTrap> {
    if !is_dom_string_map_obj(vm, oid) {
        return Ok(false);
    }
    let name = vm.syms.resolve(sym);
    if name.starts_with('\x01') {
        return Ok(false);
    }
    let Some(eid) = dom_string_map_elem(vm, oid) else {
        return Ok(false);
    };
    if vm.objects.get(oid as usize).is_some_and(|o| o.frozen) {
        return Ok(true);
    }
    if let Some(d) = doc {
        let val_s = vm.format_word(val);
        let key_s = vm.syms.resolve(sym).to_string();
        let _ = d.dataset_set(eid as usize, &key_s, &val_s);
    }
    Ok(true)
}

pub(crate) fn try_delete_dom_string_map_prop(
    vm: &RegVm,
    oid: u32,
    name: &str,
    doc: Option<&mut Document>,
) -> Option<bool> {
    if !is_dom_string_map_obj(vm, oid) {
        return None;
    }
    if name.starts_with('\x01') {
        return Some(false);
    }
    let eid = dom_string_map_elem(vm, oid)?;
    if vm.objects.get(oid as usize).is_some_and(|o| o.frozen || o.sealed) {
        return Some(false);
    }
    if let Some(d) = doc {
        let _ = d.dataset_delete(eid as usize, name);
    }
    Some(true)
}

pub(crate) fn try_has_dom_string_map_prop(
    vm: &RegVm,
    oid: u32,
    name: &str,
    doc: Option<&Document>,
) -> Option<bool> {
    if name.starts_with('\x01') || !is_dom_string_map_obj(vm, oid) {
        return None;
    }
    let eid = dom_string_map_elem(vm, oid)?;
    if doc.and_then(|d| d.dataset_get(eid as usize, name)).is_some() {
        Some(true)
    } else {
        None
    }
}

pub(crate) fn dom_string_map_entries(
    vm: &RegVm,
    oid: u32,
    doc: Option<&Document>,
) -> Option<Vec<(String, String)>> {
    if !is_dom_string_map_obj(vm, oid) {
        return None;
    }
    let eid = dom_string_map_elem(vm, oid)?;
    Some(doc.map(|d| d.dataset_entries(eid as usize)).unwrap_or_default())
}

pub(crate) fn is_css_style_obj(vm: &RegVm, oid: u32) -> bool {
    is_obj_of_cached_class(vm, oid, vm.css_style_class_id, CLS_CSS_STYLE_DECL)
}

pub(crate) fn read_css_style_text(vm: &mut RegVm, oid: u32) -> JsWord {
    read_css_style_text_inner(vm, oid)
}

fn cache_elem_style_oid(vm: &mut RegVm, eid: u32, oid: u32) {
    let idx = eid as usize;
    if idx < 65_536 {
        if vm.elem_style_cache.len() <= idx {
            vm.elem_style_cache.resize(idx + 1, u32::MAX);
        }
        if let Some(slot) = vm.elem_style_cache.get_mut(idx) {
            *slot = oid;
        }
    }
}

pub(crate) fn try_set_css_style_prop(
    vm: &mut RegVm,
    oid: u32,
    sym: SymId,
    val: JsWord,
    mut doc: Option<&mut Document>,
    skip_nw_check: bool,
) -> Result<bool, JsTrap> {
    if !skip_nw_check && !is_css_style_obj(vm, oid) {
        return Ok(false);
    }
    if is_computed_css_style_obj(vm, oid) {
        return Ok(true);
    }
    let sym_name = vm.syms.resolve(sym);
    if sym_name.starts_with('\x01') {
        return Ok(false);
    }
    let Some(shape_id) = vm.objects.get(oid as usize).map(|o| {
        if o.frozen { (u32::MAX, true, false) } else { (o.shape.0, false, o.sealed || o.non_extensible) }
    }) else {
        return Ok(true);
    };
    if shape_id.1 {
        return Ok(true);
    }
    let (dirty_slot, val_slot, elem_slot) = if vm.css_slot_cache.0 == shape_id.0 && vm.css_slot_cache.1 == sym.0 {
        (vm.css_slot_cache.2, vm.css_slot_cache.3, vm.css_slot_cache.4)
    } else {
        let sh = crate::nanbox::ShapeId(shape_id.0);
        let ds = vm.shapes.lookup(sh, vm.sym_st_dirty).unwrap_or(u16::MAX);
        let vs = vm.shapes.lookup(sh, sym).unwrap_or(u16::MAX);
        let es = vm.shapes.lookup(sh, vm.sym_st_elem).unwrap_or(u16::MAX);
        vm.css_slot_cache = (shape_id.0, sym.0, ds, vs, es);
        (ds, vs, es)
    };
    if shape_id.2 && val_slot == u16::MAX {
        return Ok(true);
    }
    if !skip_nw_check
        && !vm.non_writable_oids.is_empty()
        && vm.non_writable_oids.contains(&oid)
        && !vm.is_prop_writable(oid, sym)
    {
        return Ok(true);
    }
    let (is_pending_dirty, old_w, eid) = match vm.objects.get(oid as usize) {
        Some(o) => {
            let dirty = dirty_slot != u16::MAX
                && o.slots.get(usize::from(dirty_slot)).copied() == Some(JsWord::TRUE);
            let ow = if val_slot != u16::MAX {
                o.slots.get(usize::from(val_slot)).copied()
            } else {
                None
            };
            let el = if elem_slot != u16::MAX {
                o.slots.get(usize::from(elem_slot)).copied().and_then(|w| w.as_elem_id())
            } else {
                None
            };
            (dirty, ow, el)
        }
        None => (false, None, None),
    };
    if !is_pending_dirty && old_w.is_some_and(|ow| js_word_eq_fast(vm, ow, val)) {
        return Ok(true);
    }
    if sym == vm.sym_css_text {
        let mut tmp = String::new();
        let raw_css = js_word_to_css_str(vm, val, &mut tmp).to_string();
        let raw_w = if raw_css.is_empty() {
            empty_str_word(vm)
        } else if val.as_str_id().is_some() {
            val
        } else {
            vm.alloc_str(raw_css.clone())
        };
        clear_css_style_props(vm, oid);
        vm.write_obj_slot_sym_raw(oid, sym, raw_w)?;
        if !raw_css.is_empty() {
            apply_css_text_props(vm, JsWord::from_obj_id(oid), &raw_css)?;
        }
        if let (Some(eid), Some(d)) = (eid, doc.as_deref_mut()) {
            let _ = d.set_attr(eid as usize, "style", &raw_css);
            let snap_w = if raw_css.is_empty() {
                raw_w
            } else {
                vm.alloc_str(collect_css_style_snap(vm, oid))
            };
            let last_sym = vm.syms.intern(KEY_ST_LAST_CSS);
            let snap_sym = vm.syms.intern(KEY_ST_SNAP);
            let dirty_flag_sym = vm.syms.intern(KEY_ST_DIRTY_FLAG);
            vm.write_obj_slot_sym_raw(oid, last_sym, raw_w)?;
            vm.write_obj_slot_sym_raw(oid, snap_sym, snap_w)?;
            vm.write_obj_slot_sym_raw(oid, dirty_flag_sym, JsWord::FALSE)?;
        } else if eid.is_some() {
            mark_css_style_dirty(vm, oid)?;
        }
        return Ok(true);
    }
    if val_slot != u16::MAX {
        if let Some(s) = vm.objects.get_mut(oid as usize).and_then(|o| o.slots.get_mut(usize::from(val_slot))) {
            *s = val;
        }
    } else {
        vm.write_obj_slot_sym_raw(oid, sym, val)?;
    }
    let css_color = css_prop_from_js_name(vm.syms.resolve(sym));
    if let Some(css_prop) = css_color {
        if let (Some(eid), Some(d)) = (eid, doc.as_deref_mut()) {
            let mut tmp = String::new();
            let val_str = js_word_to_css_str(vm, val, &mut tmp);
            let _ = d.set_inline_color_fast(eid as usize, css_prop, val_str);
            if val_str.is_empty() && d.get_attr(eid as usize, "style").is_some() {
                mark_css_style_dirty(vm, oid)?;
            }
            return Ok(true);
        }
    }
    if eid.is_some() && sym != vm.sym_length {
        mark_css_style_dirty(vm, oid)?;
    }
    Ok(true)
}

pub(crate) fn invalidate_css_style_cache(vm: &mut RegVm, eid: u32, doc: Option<&Document>) -> Result<(), JsTrap> {
    let mut buf = [0u8; 24];
    let key = fmt_st_key(eid, &mut buf);
    let Some(cached) = vm.syms.get(key).and_then(|sym| vm.globals.get(&sym)).copied() else {
        return Ok(());
    };
    let Some(oid) = cached.as_obj_id() else {
        return Ok(());
    };
    clear_css_style_props(vm, oid);
    sync_css_style_obj_from_doc(vm, cached, oid, eid, doc, true)
}

pub(crate) fn make_or_get_css_style(
    vm: &mut RegVm,
    eid: u32,
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    if let Some(&oid) = vm.elem_style_cache.get(eid as usize) {
        if oid != u32::MAX {
            return Ok(JsWord::from_obj_id(oid));
        }
    }
    let mut buf = [0u8; 24];
    let key = fmt_st_key(eid, &mut buf);
    if let Some(&cached) = vm.syms.get(key).and_then(|sym| vm.globals.get(&sym)) {
        if let Some(oid) = cached.as_obj_id() {
            cache_elem_style_oid(vm, eid, oid);
        }
        return Ok(cached);
    }
    let sym = vm.syms.intern(key);
    let obj = alloc_web_obj(vm, "CSSStyleDeclaration", "CSSStyleDeclaration")?;
    let oid = obj.as_obj_id().unwrap_or(0);
    let elem_sym = vm.sym_st_elem;
    vm.write_obj_slot_sym_raw(oid, elem_sym, JsWord::from_elem_id(eid))?;
    ensure_css_style_proto_defaults(vm, oid)?;
    sync_css_style_obj_from_doc(vm, obj, oid, eid, doc, false)?;
    vm.globals.insert(sym, obj);
    cache_elem_style_oid(vm, eid, oid);
    Ok(obj)
}

pub(crate) fn make_computed_css_style(
    vm: &mut RegVm,
    eid: u32,
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let mut buf = [0u8; 24];
    let key = fmt_cs_key(eid, &mut buf);
    let obj = if let Some(&cached) = vm.syms.get(key).and_then(|sym| vm.globals.get(&sym)) {
        cached
    } else {
        let sym = vm.syms.intern(key);
        let fresh = alloc_web_obj(vm, "CSSStyleDeclaration", "CSSStyleDeclaration")?;
        vm.globals.insert(sym, fresh);
        fresh
    };
    let oid = obj.as_obj_id().unwrap_or(0);
    populate_computed_style_obj(vm, obj, oid, eid, doc)?;
    Ok(obj)
}

pub(crate) fn has_dirty_css_styles(vm: &RegVm) -> bool {
    vm.syms
        .get(KEY_ST_DIRTY_ARR)
        .and_then(|s| vm.globals.get(&s))
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get(aid as usize))
        .is_some_and(|arr| !arr.is_empty())
}

pub(crate) fn sync_dirty_css_styles(vm: &mut RegVm, doc: &mut Document) -> Result<(), JsTrap> {
    sync_dirty_css_styles_inner(vm, doc)
}

pub(super) fn call_css_style_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let raw_prop = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    let trimmed_prop = raw_prop.trim();
    let is_computed = is_computed_css_style_obj(vm, oid);
    match name {
        "setProperty" => {
            if is_computed {
                return Ok(JsWord::UNDEFINED);
            }
            let val_w = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            let vw = if val_w.as_str_id().is_some() {
                val_w
            } else {
                vm.alloc_str(if val_w == JsWord::UNDEFINED { String::new() } else { vm.format_word(val_w) })
            };
            if let Some(css_prop) = css_prop_from_js_name(trimmed_prop) {
                let js_key = if css_prop == "color" { "color" } else { "backgroundColor" };
                let sym = vm.syms.intern(js_key);
                let _ = try_set_css_style_prop(vm, oid, sym, vw, doc, false)?;
                return Ok(JsWord::UNDEFINED);
            }
            let camel = if trimmed_prop.contains('-') {
                kebab_to_camel(trimmed_prop)
            } else {
                trimmed_prop.to_string()
            };
            if !trimmed_prop.is_empty() && !trimmed_prop.starts_with('\x01') {
                vm.set_obj_prop_name_doc(recv, trimmed_prop, vw, doc.as_deref_mut())?;
            }
            if !camel.is_empty() && camel != trimmed_prop && !camel.starts_with('\x01') {
                vm.set_obj_prop_name_doc(recv, &camel, vw, doc)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "getPropertyValue" => {
            let found = vm
                .get_obj_prop_by_name(oid, trimmed_prop)
                .or_else(|| {
                    if trimmed_prop.contains('-') {
                        let camel = kebab_to_camel(trimmed_prop);
                        vm.get_obj_prop_by_name(oid, &camel)
                    } else {
                        None
                    }
                })
                .filter(|&w| w != JsWord::UNDEFINED && w != JsWord::NULL)
                .map(|w| vm.format_word(w))
                .unwrap_or_default();
            if found.is_empty() && is_computed {
                if let Some(init) = computed_initial_value(trimmed_prop) {
                    let resolved = if trimmed_prop == "display" {
                        vm.get_obj_slot_sym(oid, vm.sym_st_elem)
                            .and_then(|w| w.as_elem_id())
                            .and_then(|eid| doc.as_deref().and_then(|d| d.element(eid as usize)))
                            .map_or(init, |e| default_display_for_tag(&e.tag))
                    } else {
                        init
                    };
                    return Ok(vm.alloc_str(resolved.to_string()));
                }
            }
            Ok(vm.alloc_str(found))
        }
        "removeProperty" => {
            if is_computed {
                return Ok(empty_str_word(vm));
            }
            let camel = if trimmed_prop.contains('-') {
                kebab_to_camel(trimmed_prop)
            } else {
                trimmed_prop.to_string()
            };
            let prev = vm
                .get_obj_prop_by_name(oid, trimmed_prop)
                .or_else(|| vm.get_obj_prop_by_name(oid, &camel))
                .filter(|&w| w != JsWord::UNDEFINED && w != JsWord::NULL)
                .map(|w| vm.format_word(w))
                .unwrap_or_default();
            let empty = empty_str_word(vm);
            if let Some(css_prop) = css_prop_from_js_name(trimmed_prop) {
                let js_key = if css_prop == "color" { "color" } else { "backgroundColor" };
                let sym = vm.syms.intern(js_key);
                let _ = try_set_css_style_prop(vm, oid, sym, empty, doc, false)?;
                return Ok(vm.alloc_str(prev));
            }
            if !trimmed_prop.is_empty() && !trimmed_prop.starts_with('\x01') {
                vm.set_obj_prop_name_doc(recv, trimmed_prop, empty, doc.as_deref_mut())?;
            }
            if !camel.is_empty() && camel != trimmed_prop && !camel.starts_with('\x01') {
                vm.set_obj_prop_name_doc(recv, &camel, empty, doc)?;
            }
            Ok(vm.alloc_str(prev))
        }
        "item" => Ok(empty_str_word(vm)),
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
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "replaceSync" => {
            let text = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let tw = vm.alloc_str(text);
            vm.set_own_slot_name(recv, KEY_CSS_SHEET_TEXT, tw)?;
            if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_CSS_RULES).and_then(|w| w.as_arr_id()) {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    arr.clear();
                }
            }
            resync_adopted_stylesheets(vm, doc);
            Ok(JsWord::UNDEFINED)
        }
        "replace" => {
            let text = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let tw = vm.alloc_str(text);
            vm.set_own_slot_name(recv, KEY_CSS_SHEET_TEXT, tw)?;
            if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_CSS_RULES).and_then(|w| w.as_arr_id()) {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    arr.clear();
                }
            }
            resync_adopted_stylesheets(vm, doc);
            vm.make_resolved_promise(recv)
        }
        "insertRule" => {
            let rule_str = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let rw = vm.alloc_str(rule_str);
            let rule_obj = vm.alloc_obj(None)?;
            vm.set_own_slot_name(rule_obj, "cssText", rw)?;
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
            resync_adopted_stylesheets(vm, doc);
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
            resync_adopted_stylesheets(vm, doc);
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown CSSStyleSheet.{name}"))),
    }
}

