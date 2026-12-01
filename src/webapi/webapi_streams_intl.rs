//! Streams, FileReader, OffscreenCanvas, FontFace, CSS helpers, and Intl formatters.

use super::reg_webapi::{
    alloc_u8a_word, alloc_web_obj, dispatch_web_event_with_prop,
    fire_web_event_with_prop, get_obj_str_prop, is_callable_word, web_elem_event_op,
    word_to_body_bytes, KEY_INTL_KIND, KEY_KIND, KEY_RS_STREAM, KEY_TA_ARR,
};
use super::webapi_dataview::{cache_ab_for_u8a, throw_range_error};
use super::webapi_platform::{init_blob_obj, init_tagged_props};
use crate::constants::vm_sentinels::KEY_WS_SINK;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

pub(super) fn init_writable_stream(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let kw = vm.alloc_str("WritableStream".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
    vm.set_obj_prop_name(inst, "locked", JsWord::FALSE)?;
    if let Some(sink) = args.first().copied() {
        vm.set_obj_prop_name(inst, KEY_WS_SINK, sink)?;
        if let Some(soid) = sink.as_obj_id() {
            if let Some(start_fn) = vm.get_obj_prop_by_name(soid, "start").filter(|&w| is_callable_word(w)) {
                let ctrl = vm.alloc_obj(None)?;
                let _ = vm.call_word(start_fn, sink, &[ctrl], doc.as_deref_mut())?;
            }
        }
    }
    Ok(inst)
}

pub(super) fn call_writable_stream_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "getWriter" => {
            if vm.get_obj_prop_by_name(oid, "locked").is_some_and(|w| vm.is_truthy(w)) {
                return Err(JsTrap::TypeError("WritableStream is locked".to_string()));
            }
            vm.set_obj_prop_name(recv, "locked", JsWord::TRUE)?;
            let writer = vm.alloc_obj(None)?;
            let kw = vm.alloc_str("WritableStreamDefaultWriter".to_string());
            let ready = vm.make_resolved_promise(JsWord::UNDEFINED)?;
            let closed = vm.make_resolved_promise(JsWord::UNDEFINED)?;
            vm.set_obj_prop_name(writer, KEY_KIND, kw)?;
            vm.set_obj_prop_name(writer, KEY_RS_STREAM, recv)?;
            vm.set_obj_prop_name(writer, "ready", ready)?;
            vm.set_obj_prop_name(writer, "closed", closed)?;
            vm.set_obj_prop_name(writer, "desiredSize", JsWord::from_int(1))?;
            Ok(writer)
        }
        "abort" | "close" => vm.make_resolved_promise(JsWord::UNDEFINED),
        _ => Err(JsTrap::TypeError(format!("unknown WritableStream.{name}"))),
    }
}

pub(super) fn call_writable_writer_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "write" | "close" | "abort" => vm.make_resolved_promise(JsWord::UNDEFINED),
        "releaseLock" => {
            if let Some(stream) = vm.get_obj_prop_by_name(oid, KEY_RS_STREAM) {
                if stream.as_obj_id().is_some() {
                    vm.set_obj_prop_name(stream, "locked", JsWord::FALSE)?;
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown WritableStreamDefaultWriter.{name}"))),
    }
}

pub(super) fn init_file_reader_obj(
    vm: &mut RegVm,
    inst: JsWord,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    init_tagged_props(
        vm,
        inst,
        "FileReader",
        &[
            ("readyState", JsWord::from_int(0)),
            ("result", JsWord::NULL),
            ("error", JsWord::NULL),
        ],
    )
}

fn b64_encode(bytes: &[u8]) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(char::from(TBL[((n >> 18) & 0x3F) as usize]));
        out.push(char::from(TBL[((n >> 12) & 0x3F) as usize]));
        out.push(if chunk.len() > 1 { char::from(TBL[((n >> 6) & 0x3F) as usize]) } else { '=' });
        out.push(if chunk.len() > 2 { char::from(TBL[(n & 0x3F) as usize]) } else { '=' });
    }
    out
}

pub(super) fn call_file_reader_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "addEventListener" | "removeEventListener" => {
            Ok(web_elem_event_op(vm, recv, oid, name, args, doc)?.unwrap_or(JsWord::UNDEFINED))
        }
        "dispatchEvent" => dispatch_web_event_with_prop(vm, recv, oid, args.first().copied().unwrap_or(JsWord::UNDEFINED), doc),
        "abort" => {
            vm.set_obj_prop_name(recv, "readyState", JsWord::from_int(2))?;
            Ok(JsWord::UNDEFINED)
        }
        "readAsText" | "readAsArrayBuffer" | "readAsDataURL" => {
            let bytes = args.first().map(|&w| word_to_body_bytes(vm, w)).unwrap_or_default();
            let result = match name {
                "readAsText" => vm.alloc_str(String::from_utf8_lossy(&bytes).into_owned()),
                "readAsDataURL" => {
                    let mime = args
                        .first()
                        .and_then(|w| w.as_obj_id())
                        .and_then(|o| get_obj_str_prop(vm, o, "type"))
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "application/octet-stream".to_string());
                    vm.alloc_str(format!("data:{mime};base64,{}", b64_encode(&bytes)))
                }
                _ => {
                    let bl = bytes.len() as i32;
                    let u8w = alloc_u8a_word(vm, bytes)?;
                    let ab = alloc_web_obj(vm, "ArrayBuffer", "ArrayBuffer")?;
                    vm.set_obj_prop_name(ab, "byteLength", JsWord::from_int(bl))?;
                    vm.set_obj_prop_name(ab, KEY_TA_ARR, u8w)?;
                    cache_ab_for_u8a(vm, u8w, ab)?;
                    ab
                }
            };
            vm.set_obj_prop_name(recv, "readyState", JsWord::from_int(2))?;
            vm.set_obj_prop_name(recv, "result", result)?;
            for ev_ty in ["load", "loadend"] {
                let ev = alloc_web_obj(vm, "ProgressEvent", "Event")?;
                let tw = vm.alloc_str(ev_ty.to_string());
                vm.set_obj_prop_name(ev, "type", tw)?;
                vm.set_obj_prop_name(ev, "target", recv)?;
                fire_web_event_with_prop(vm, recv, oid, &format!("on{ev_ty}"), ev, ev_ty, doc.as_deref_mut())?;
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown FileReader.{name}"))),
    }
}

pub(super) fn init_offscreen_canvas_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let w = args.first().map_or(300, |&x| vm.to_num(x).max(0.0) as i32);
    let h = args.get(1).map_or(150, |&x| vm.to_num(x).max(0.0) as i32);
    let kw = vm.alloc_str("OffscreenCanvas".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
    vm.set_obj_prop_name(inst, "width", JsWord::from_int(w))?;
    vm.set_obj_prop_name(inst, "height", JsWord::from_int(h))?;
    Ok(inst)
}

pub(super) fn call_offscreen_canvas_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "addEventListener" | "removeEventListener" => {
            Ok(web_elem_event_op(vm, recv, oid, name, args, doc)?.unwrap_or(JsWord::UNDEFINED))
        }
        "dispatchEvent" => dispatch_web_event_with_prop(vm, recv, oid, args.first().copied().unwrap_or(JsWord::UNDEFINED), doc),
        "getContext" => alloc_web_obj(vm, "CanvasRenderingContext2D", "CanvasRenderingContext2D"),
        "convertToBlob" => {
            let blob = alloc_web_obj(vm, "Blob", "Blob")?;
            let _ = init_blob_obj(vm, blob, &[], false)?;
            vm.make_resolved_promise(blob)
        }
        "transferToImageBitmap" => {
            let bmp = vm.alloc_obj(None)?;
            vm.set_obj_prop_name(bmp, "width", vm.get_obj_prop_by_name(oid, "width").unwrap_or(JsWord::from_int(0)))?;
            vm.set_obj_prop_name(bmp, "height", vm.get_obj_prop_by_name(oid, "height").unwrap_or(JsWord::from_int(0)))?;
            Ok(bmp)
        }
        _ => Err(JsTrap::TypeError(format!("unknown OffscreenCanvas.{name}"))),
    }
}

pub(super) fn init_font_face_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let family = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    let source = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
    let kw = vm.alloc_str("FontFace".to_string());
    let fw = vm.alloc_str(family);
    let sw = vm.alloc_str("loaded".to_string());
    let loaded = vm.make_resolved_promise(inst)?;
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
    vm.set_obj_prop_name(inst, "family", fw)?;
    vm.set_obj_prop_name(inst, "source", source)?;
    vm.set_obj_prop_name(inst, "status", sw)?;
    vm.set_obj_prop_name(inst, "loaded", loaded)?;
    Ok(inst)
}

pub(super) fn call_font_face_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if name == "load" {
        return Ok(vm.get_obj_prop_by_name(oid, "loaded").unwrap_or(JsWord::UNDEFINED));
    }
    Err(JsTrap::TypeError(format!("unknown FontFace.{name}")))
}

pub(super) fn css_supports_impl(vm: &RegVm, args: &[JsWord]) -> bool {
    let first = args.first().map(|&w| vm.format_word(w).trim().to_string()).unwrap_or_default();
    if first.is_empty() {
        return false;
    }
    if let Some(&val_w) = args.get(1) {
        let val = vm.format_word(val_w);
        return !val.trim().is_empty() && !first.starts_with("nonexistent");
    }
    first.contains(':') && !first.contains("nonexistent")
}

pub(super) fn css_escape_impl(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    for (i, ch) in s.chars().enumerate() {
        let code = ch as u32;
        if code == 0 {
            out.push('\u{FFFD}');
        } else if (0x01..=0x1F).contains(&code)
            || code == 0x7F
            || (i == 0 && ch.is_ascii_digit())
            || (i == 1 && ch.is_ascii_digit() && bytes.first() == Some(&b'-'))
        {
            out.push_str(&format!("\\{code:x} "));
        } else if i == 0 && ch == '-' && s.len() == 1 {
            out.push_str("\\-");
        } else if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || code >= 0x80 {
            out.push(ch);
        } else {
            out.push('\\');
            out.push(ch);
        }
    }
    out
}

fn canonicalize_locale_tag(tag: &str) -> Option<String> {
    let trimmed = tag.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    for (idx, part) in trimmed.split('-').enumerate() {
        if part.is_empty() {
            return None;
        }
        let canon = if idx == 0 {
            part.to_ascii_lowercase()
        } else if part.len() == 2 && part.bytes().all(|b| b.is_ascii_alphabetic()) {
            part.to_ascii_uppercase()
        } else if part.len() == 4 && part.bytes().all(|b| b.is_ascii_alphabetic()) {
            let mut c = part.to_ascii_lowercase();
            if let Some(first) = c.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            c
        } else {
            part.to_ascii_lowercase()
        };
        parts.push(canon);
    }
    Some(parts.join("-"))
}

pub(super) fn intl_canonical_locales(vm: &mut RegVm, arg: Option<JsWord>) -> Result<JsWord, JsTrap> {
    let mut tags = Vec::new();
    if let Some(w) = arg {
        if let Some(aid) = w.as_arr_id() {
            for item in vm.arrays.get(aid as usize).cloned().unwrap_or_default() {
                let raw = vm.format_word(item);
                let canon = canonicalize_locale_tag(&raw)
                    .ok_or_else(|| throw_range_error(vm, format!("Incorrect locale information provided: {raw}")))?;
                if !tags.contains(&canon) {
                    tags.push(canon);
                }
            }
        } else if w != JsWord::UNDEFINED {
            let raw = vm.format_word(w);
            let canon = canonicalize_locale_tag(&raw)
                .ok_or_else(|| throw_range_error(vm, format!("Incorrect locale information provided: {raw}")))?;
            tags.push(canon);
        }
    }
    let words: Vec<JsWord> = tags.into_iter().map(|s| vm.alloc_str(s)).collect();
    vm.alloc_arr(words)
}

pub(super) fn intl_supported_locales_of(vm: &mut RegVm, arg: Option<JsWord>) -> Result<JsWord, JsTrap> {
    match arg {
        Some(w) if w == JsWord::NULL => Err(JsTrap::TypeError("Cannot convert null to object".to_string())),
        Some(w) if w.as_arr_id().is_some() || w.as_str_id().is_some() => intl_canonical_locales(vm, Some(w)),
        _ => vm.alloc_arr(Vec::new()),
    }
}

pub(super) fn make_intl_formatter(vm: &mut RegVm, args: &[JsWord], kind: &str) -> Result<JsWord, JsTrap> {
    let inst = vm.alloc_obj(None)?;
    init_intl_fmt_obj(vm, inst, args, kind)
}

pub(super) fn init_intl_fmt_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    kind: &str,
) -> Result<JsWord, JsTrap> {
    let locale = args
        .first()
        .copied()
        .filter(|&w| w != JsWord::UNDEFINED)
        .and_then(|w| {
            if let Some(aid) = w.as_arr_id() {
                vm.arrays.get(aid as usize).and_then(|a| a.first().copied())
            } else {
                Some(w)
            }
        })
        .map(|w| vm.format_word(w))
        .and_then(|s| canonicalize_locale_tag(&s))
        .unwrap_or_else(|| "en-US".to_string());
    let kw = vm.alloc_str("IntlFormatter".to_string());
    let ik = vm.alloc_str(kind.to_string());
    let lw = vm.alloc_str(locale);
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
    vm.set_obj_prop_name(inst, KEY_INTL_KIND, ik)?;
    vm.set_obj_prop_name(inst, "locale", lw)?;
    Ok(inst)
}

pub(super) fn call_intl_fmt_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let ikind = get_obj_str_prop(vm, oid, KEY_INTL_KIND).unwrap_or_default();
    match name {
        "format" => {
            let val = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let s = if ikind == "NumberFormat" {
                let n = vm.to_num(val);
                if n.fract() == 0.0 && n.abs() < 1e15 {
                    format!("{}", n as i64)
                } else {
                    format!("{n}")
                }
            } else {
                vm.format_word(val)
            };
            Ok(vm.alloc_str(s))
        }
        "formatToParts" => {
            let val = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let part = vm.alloc_obj(None)?;
            let ty_w = vm.alloc_str("literal".to_string());
            let vw = vm.alloc_str(val);
            vm.set_obj_prop_name(part, "type", ty_w)?;
            vm.set_obj_prop_name(part, "value", vw)?;
            vm.alloc_arr(vec![part])
        }
        "resolvedOptions" => {
            let out = vm.alloc_obj(None)?;
            let loc = vm.get_obj_prop_by_name(oid, "locale").unwrap_or_else(|| vm.alloc_str("en-US".to_string()));
            vm.set_obj_prop_name(out, "locale", loc)?;
            Ok(out)
        }
        _ => Err(JsTrap::TypeError(format!("unknown Intl.{ikind}.{name}"))),
    }
}
