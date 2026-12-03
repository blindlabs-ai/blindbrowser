//! `FontFaceSet`, `MediaQueryList`, `DOMStringMap`, `CSSStyleDeclaration`, and `CSSStyleSheet`.

use crate::constants::webapi::{
    CLS_CSS_STYLE_DECL, KEY_CSS_RULES, KEY_CSS_SHEET_TEXT, KEY_DOC_FONTS, KEY_ST_ELEM,
    KEY_ST_LAST_CSS, KEY_ST_SNAP,
};
use super::webapi_events::{alloc_web_obj, class_id_by_name, get_obj_str_prop};
use super::webapi_fetch::ensure_global_arr_id;
use super::webapi_platform::init_tagged_props;
use crate::html_dom::Document;
use crate::nanbox::{JsWord, SymId};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

const KEY_ST_DIRTY_ARR: &str = "\x01st_dirty";
const KEY_ST_DIRTY_FLAG: &str = "\x01st_d";
const KEY_EMPTY_STR_WORD: &str = "\x01st_empty";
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
        vm.set_obj_prop_name(obj, k, v)?;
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
        vm.set_obj_prop_name(mql, "matches", JsWord::from_bool(next_matches))?;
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
            vm.set_obj_prop_name(ev, k, v)?;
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
    let Some(oid) = obj.as_obj_id() else {
        return Ok(());
    };
    for decl in raw.split(';') {
        if let Some((k, v)) = decl.split_once(':') {
            let camel = kebab_to_camel(k);
            if !camel.is_empty() && !camel.starts_with('\x01') {
                let vw = vm.alloc_str(v.trim().to_string());
                let sym = vm.syms.intern(&camel);
                vm.write_obj_slot_sym_raw(oid, sym, vw)?;
            }
        }
    }
    Ok(())
}

fn fmt_st_key(eid: u32, buf: &mut [u8; 24]) -> &str {
    let mut n = eid;
    let mut start = 24usize;
    for _ in 0..10 {
        start = start.saturating_sub(1);
        if let Some(slot) = buf.get_mut(start) {
            *slot = b'0' + (n % 10) as u8;
        }
        n /= 10;
        if n == 0 {
            break;
        }
    }
    if start >= 4 {
        start -= 4;
        buf[start] = 0x01;
        buf[start + 1] = b's';
        buf[start + 2] = b't';
        buf[start + 3] = b':';
    }
    std::str::from_utf8(buf.get(start..).unwrap_or(&[])).unwrap_or("")
}

fn empty_str_word(vm: &mut RegVm) -> JsWord {
    let sym = vm.syms.intern(KEY_EMPTY_STR_WORD);
    if let Some(&w) = vm.globals.get(&sym) {
        return w;
    }
    let w = vm.alloc_str(String::new());
    vm.globals.insert(sym, w);
    w
}

pub(crate) fn is_css_style_obj(vm: &RegVm, oid: u32) -> bool {
    vm.objects
        .get(oid as usize)
        .and_then(|o| o.class_id)
        .and_then(|cid| vm.classes.get(cid as usize))
        .is_some_and(|c| vm.syms.resolve(c.name) == CLS_CSS_STYLE_DECL)
}

fn css_prop_from_js_name(prop: &str) -> Option<&'static str> {
    match prop {
        "color" => Some("color"),
        "backgroundColor" | "background-color" => Some("background-color"),
        _ => None,
    }
}

fn js_word_eq_fast(vm: &RegVm, a: JsWord, b: JsWord) -> bool {
    if a == b {
        return true;
    }
    if let (Some(sa), Some(sb)) = (a.as_str_id(), b.as_str_id()) {
        return vm.strings.get(sa as usize) == vm.strings.get(sb as usize);
    }
    false
}

fn clear_css_style_props(vm: &mut RegVm, oid: u32) {
    let syms = vm
        .objects
        .get(oid as usize)
        .map(|o| vm.shapes.prop_syms(o.shape).to_vec())
        .unwrap_or_default();
    for sym in syms {
        let key = vm.syms.resolve(sym);
        if key.starts_with('\x01') || key == "cssText" || key == "length" {
            continue;
        }
        let _ = vm.write_obj_slot_sym_raw(oid, sym, JsWord::UNDEFINED);
    }
}

fn mark_css_style_dirty(vm: &mut RegVm, oid: u32) -> Result<(), JsTrap> {
    let flag_sym = vm.syms.intern(KEY_ST_DIRTY_FLAG);
    if vm.get_obj_slot_sym(oid, flag_sym) == Some(JsWord::TRUE) {
        return Ok(());
    }
    vm.write_obj_slot_sym_raw(oid, flag_sym, JsWord::TRUE)?;
    let arr_id = ensure_global_arr_id(vm, KEY_ST_DIRTY_ARR)?;
    if let Some(arr) = vm.arrays.get_mut(arr_id as usize) {
        arr.push(JsWord::from_obj_id(oid));
    }
    Ok(())
}

pub(crate) fn read_css_style_text(vm: &mut RegVm, oid: u32) -> JsWord {
    let dirty_sym = vm.syms.get(KEY_ST_DIRTY_FLAG);
    let is_dirty = dirty_sym.and_then(|s| vm.get_obj_slot_sym(oid, s)) == Some(JsWord::TRUE);
    if is_dirty {
        let last_css = get_obj_str_prop(vm, oid, KEY_ST_LAST_CSS).unwrap_or_default();
        if let Some(cur_w) = vm.get_obj_prop_by_name(oid, "cssText") {
            let cur_s = cur_w
                .as_str_id()
                .and_then(|sid| vm.strings.get(sid as usize))
                .map(String::as_str)
                .unwrap_or("");
            if cur_s != last_css {
                return cur_w;
            }
        }
    }
    vm.alloc_str(collect_css_style_snap(vm, oid))
}

fn js_word_to_css_str<'a>(vm: &'a RegVm, val: JsWord, tmp: &'a mut String) -> &'a str {
    if let Some(sid) = val.as_str_id() {
        vm.strings.get(sid as usize).map_or("", String::as_str)
    } else if val == JsWord::NULL || val == JsWord::UNDEFINED {
        ""
    } else {
        *tmp = vm.format_word(val);
        tmp.as_str()
    }
}

pub(crate) fn try_set_css_style_prop(
    vm: &mut RegVm,
    oid: u32,
    sym: SymId,
    val: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<bool, JsTrap> {
    if !is_css_style_obj(vm, oid) {
        return Ok(false);
    }
    let is_sentinel = vm.syms.resolve(sym).starts_with('\x01');
    if is_sentinel {
        return Ok(false);
    }
    if let Some(o) = vm.objects.get(oid as usize) {
        if o.frozen {
            return Ok(true);
        }
        if (o.sealed || o.non_extensible) && vm.shapes.lookup(o.shape, sym).is_none() {
            return Ok(true);
        }
    }
    if !vm.prop_flags.is_empty() && !vm.is_prop_writable(oid, sym) {
        return Ok(true);
    }
    let is_pending_dirty = vm
        .syms
        .get(KEY_ST_DIRTY_FLAG)
        .and_then(|s| vm.get_obj_slot_sym(oid, s))
        == Some(JsWord::TRUE);
    let old_w = vm.get_obj_slot_sym(oid, sym);
    if !is_pending_dirty && old_w.is_some_and(|ow| js_word_eq_fast(vm, ow, val)) {
        return Ok(true);
    }
    let eid = vm
        .syms
        .get(KEY_ST_ELEM)
        .and_then(|s| vm.get_obj_slot_sym(oid, s))
        .and_then(|w| w.as_elem_id());
    if vm.syms.resolve(sym) == "cssText" {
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
    vm.write_obj_slot_sym_raw(oid, sym, val)?;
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
    if eid.is_some() && vm.syms.resolve(sym) != "length" {
        mark_css_style_dirty(vm, oid)?;
    }
    Ok(true)
}

fn sync_css_style_obj_from_doc(
    vm: &mut RegVm,
    obj: JsWord,
    oid: u32,
    eid: u32,
    doc: Option<&Document>,
    clear_dirty: bool,
) -> Result<(), JsTrap> {
    let raw_css = doc
        .and_then(|d| d.get_attr(eid as usize, "style"))
        .unwrap_or("")
        .to_string();
    let raw_w = if raw_css.is_empty() {
        empty_str_word(vm)
    } else {
        vm.alloc_str(raw_css.clone())
    };
    let css_sym = vm.syms.intern("cssText");
    vm.write_obj_slot_sym_raw(oid, css_sym, raw_w)?;
    if !raw_css.is_empty() {
        apply_css_text_props(vm, obj, &raw_css)?;
    }
    let snap_w = if raw_css.is_empty() {
        raw_w
    } else {
        vm.alloc_str(collect_css_style_snap(vm, oid))
    };
    let last_sym = vm.syms.intern(KEY_ST_LAST_CSS);
    let snap_sym = vm.syms.intern(KEY_ST_SNAP);
    vm.write_obj_slot_sym_raw(oid, last_sym, raw_w)?;
    vm.write_obj_slot_sym_raw(oid, snap_sym, snap_w)?;
    if clear_dirty {
        let dirty_sym = vm.syms.intern(KEY_ST_DIRTY_FLAG);
        vm.write_obj_slot_sym_raw(oid, dirty_sym, JsWord::FALSE)?;
    }
    Ok(())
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
    let mut buf = [0u8; 24];
    let key = fmt_st_key(eid, &mut buf);
    if let Some(&cached) = vm.syms.get(key).and_then(|sym| vm.globals.get(&sym)) {
        return Ok(cached);
    }
    let sym = vm.syms.intern(key);
    let obj = alloc_web_obj(vm, "CSSStyleDeclaration", "CSSStyleDeclaration")?;
    let oid = obj.as_obj_id().unwrap_or(0);
    let elem_sym = vm.syms.intern(KEY_ST_ELEM);
    vm.write_obj_slot_sym_raw(oid, elem_sym, JsWord::from_elem_id(eid))?;
    sync_css_style_obj_from_doc(vm, obj, oid, eid, doc, false)?;
    vm.globals.insert(sym, obj);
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
    let Some(aid) = vm
        .syms
        .get(KEY_ST_DIRTY_ARR)
        .and_then(|s| vm.globals.get(&s))
        .and_then(|w| w.as_arr_id())
    else {
        return Ok(());
    };
    let items = match vm.arrays.get_mut(aid as usize) {
        Some(arr) if !arr.is_empty() => std::mem::take(arr),
        _ => return Ok(()),
    };
    let flag_sym = vm.syms.intern(KEY_ST_DIRTY_FLAG);
    let last_sym = vm.syms.intern(KEY_ST_LAST_CSS);
    let snap_sym = vm.syms.intern(KEY_ST_SNAP);
    let css_sym = vm.syms.intern("cssText");
    for st_w in items {
        let Some(oid) = st_w.as_obj_id() else { continue };
        let _ = vm.write_obj_slot_sym_raw(oid, flag_sym, JsWord::FALSE);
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
            vm.write_obj_slot_sym_raw(oid, last_sym, css_w)?;
            vm.write_obj_slot_sym_raw(oid, snap_sym, snap_w)?;
        } else {
            let cur_snap = collect_css_style_snap(vm, oid);
            if cur_snap != last_snap {
                let _ = doc.set_attr(eid as usize, "style", &cur_snap);
                let css_w = vm.alloc_str(cur_snap);
                vm.write_obj_slot_sym_raw(oid, css_sym, css_w)?;
                vm.write_obj_slot_sym_raw(oid, last_sym, css_w)?;
                vm.write_obj_slot_sym_raw(oid, snap_sym, css_w)?;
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
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let raw_prop = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    let trimmed_prop = raw_prop.trim();
    match name {
        "setProperty" => {
            let val_w = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            let vw = if val_w.as_str_id().is_some() {
                val_w
            } else {
                vm.alloc_str(if val_w == JsWord::UNDEFINED { String::new() } else { vm.format_word(val_w) })
            };
            if let Some(css_prop) = css_prop_from_js_name(trimmed_prop) {
                let js_key = if css_prop == "color" { "color" } else { "backgroundColor" };
                let sym = vm.syms.intern(js_key);
                let _ = try_set_css_style_prop(vm, oid, sym, vw, doc)?;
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
            Ok(vm.alloc_str(found))
        }
        "removeProperty" => {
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
                let _ = try_set_css_style_prop(vm, oid, sym, empty, doc)?;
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
            vm.set_obj_prop_name(recv, KEY_CSS_SHEET_TEXT, tw)?;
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
            vm.set_obj_prop_name(recv, KEY_CSS_SHEET_TEXT, tw)?;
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

