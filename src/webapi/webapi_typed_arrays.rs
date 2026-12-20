//! Unified 11-kind `TypedArray` views and `webapi_u8a_*` backing-store seam.

use super::webapi_dataview::{
    ensure_ab_for_u8a, js_to_i64_wrap, parse_view_bounds, word_to_bigint_i128,
};
use super::webapi_platform::init_tagged_props;
use super::reg_webapi::{
    alloc_u8a_word, alloc_web_obj, get_obj_str_prop, KEY_KIND, KEY_TA_ARR, KEY_TA_KIND,
    KEY_TA_LEN, KEY_TA_OFFSET,
};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

pub(super) fn webapi_ta_name_from_tag(tag: &str) -> Option<&'static str> {
    match tag {
        crate::constants::webapi::CLS_F32_ARR => Some("Float32Array"),
        crate::constants::webapi::CLS_F64_ARR => Some("Float64Array"),
        crate::constants::webapi::CLS_I32_ARR => Some("Int32Array"),
        crate::constants::webapi::CLS_U32_ARR => Some("Uint32Array"),
        crate::constants::webapi::CLS_I16_ARR => Some("Int16Array"),
        crate::constants::webapi::CLS_U16_ARR => Some("Uint16Array"),
        crate::constants::webapi::CLS_I8_ARR => Some("Int8Array"),
        crate::constants::webapi::CLS_U8C_ARR => Some("Uint8ClampedArray"),
        crate::constants::webapi::CLS_BI64_ARR => Some("BigInt64Array"),
        crate::constants::webapi::CLS_BU64_ARR => Some("BigUint64Array"),
        _ => None,
    }
}

pub(super) fn ta_bpe(kind: &str) -> usize {
    match kind {
        "Float64Array" | "BigInt64Array" | "BigUint64Array" => 8,
        "Float32Array" | "Int32Array" | "Uint32Array" => 4,
        "Int16Array" | "Uint16Array" => 2,
        _ => 1,
    }
}

pub(crate) fn webapi_clamp_u8(n: f64) -> u8 {
    if n.is_nan() || n <= 0.0 {
        0
    } else if n >= 255.0 {
        255
    } else {
        let f = n.floor();
        let diff = n - f;
        let rounded = if diff < 0.5 {
            f
        } else if diff > 0.5 {
            f + 1.0
        } else if (f as u64) % 2 == 0 {
            f
        } else {
            f + 1.0
        };
        rounded as u8
    }
}

fn ta_read_word(vm: &mut RegVm, uid: u32, off: usize, kind: &str) -> Result<JsWord, JsTrap> {
    let bpe = ta_bpe(kind);
    let mut b = [0u8; 8];
    if let Some(slice) = vm
        .u8arrays
        .get(uid as usize)
        .and_then(|v| v.get(off..off.saturating_add(bpe)))
    {
        b[..bpe].copy_from_slice(slice);
    }
    match kind {
        "Int8Array" => Ok(JsWord::from_int(i32::from(b[0] as i8))),
        "Uint8Array" | "Uint8ClampedArray" => Ok(JsWord::from_int(i32::from(b[0]))),
        "Int16Array" => Ok(JsWord::from_int(i32::from(i16::from_le_bytes([b[0], b[1]])))),
        "Uint16Array" => Ok(JsWord::from_int(i32::from(u16::from_le_bytes([b[0], b[1]])))),
        "Int32Array" => Ok(JsWord::from_int(i32::from_le_bytes([
            b[0], b[1], b[2], b[3],
        ]))),
        "Uint32Array" => Ok(JsWord::from_num(f64::from(u32::from_le_bytes([
            b[0], b[1], b[2], b[3],
        ])))),
        "Float32Array" => Ok(JsWord::from_num(f64::from(f32::from_le_bytes([
            b[0], b[1], b[2], b[3],
        ])))),
        "Float64Array" => Ok(JsWord::from_num(f64::from_le_bytes(b))),
        "BigInt64Array" => vm.alloc_bigint(i128::from(i64::from_le_bytes(b))),
        "BigUint64Array" => vm.alloc_bigint(i128::from(u64::from_le_bytes(b))),
        _ => Ok(JsWord::from_int(0)),
    }
}

fn ta_write_word(
    vm: &mut RegVm,
    uid: u32,
    off: usize,
    kind: &str,
    val: JsWord,
) -> Result<(), JsTrap> {
    let bpe = ta_bpe(kind);
    let mut b = [0u8; 8];
    match kind {
        "Int8Array" => b[0] = (js_to_i64_wrap(vm.to_num(val)) as i8) as u8,
        "Uint8Array" => b[0] = js_to_i64_wrap(vm.to_num(val)) as u8,
        "Uint8ClampedArray" => b[0] = webapi_clamp_u8(vm.to_num(val)),
        "Int16Array" => {
            b[..2].copy_from_slice(&(js_to_i64_wrap(vm.to_num(val)) as i16).to_le_bytes());
        }
        "Uint16Array" => {
            b[..2].copy_from_slice(&(js_to_i64_wrap(vm.to_num(val)) as u16).to_le_bytes());
        }
        "Int32Array" => {
            b[..4].copy_from_slice(&(js_to_i64_wrap(vm.to_num(val)) as i32).to_le_bytes());
        }
        "Uint32Array" => {
            b[..4].copy_from_slice(&(js_to_i64_wrap(vm.to_num(val)) as u32).to_le_bytes());
        }
        "Float32Array" => b[..4].copy_from_slice(&(vm.to_num(val) as f32).to_le_bytes()),
        "Float64Array" => b[..8].copy_from_slice(&vm.to_num(val).to_le_bytes()),
        "BigInt64Array" => {
            b[..8].copy_from_slice(&(word_to_bigint_i128(vm, val)? as i64).to_le_bytes());
        }
        "BigUint64Array" => {
            b[..8].copy_from_slice(&(word_to_bigint_i128(vm, val)? as u64).to_le_bytes());
        }
        _ => {}
    }
    if let Some(slot) = vm
        .u8arrays
        .get_mut(uid as usize)
        .and_then(|v| v.get_mut(off..off.saturating_add(bpe)))
    {
        slot.copy_from_slice(&b[..bpe]);
    }
    Ok(())
}

pub(super) fn ta_meta(vm: &RegVm, oid: u32) -> Option<(u32, usize, usize, String, usize)> {
    if get_obj_str_prop(vm, oid, KEY_KIND).as_deref() != Some("TypedArray") {
        return None;
    }
    let uid = vm.get_obj_prop_by_name(oid, KEY_TA_ARR)?.as_u8a_id()?;
    let kind = get_obj_str_prop(vm, oid, KEY_TA_KIND)?;
    let bpe = ta_bpe(&kind);
    let off = vm
        .get_obj_prop_by_name(oid, KEY_TA_OFFSET)
        .map_or(0, |w| vm.to_num(w).max(0.0) as usize);
    let len = vm
        .get_obj_prop_by_name(oid, KEY_TA_LEN)
        .map_or(0, |w| vm.to_num(w).max(0.0) as usize);
    Some((uid, off, len, kind, bpe))
}

fn alloc_ta_view_obj(
    vm: &mut RegVm,
    kind: &str,
    uid: u32,
    buf_obj: JsWord,
    off: usize,
    len: usize,
) -> Result<JsWord, JsTrap> {
    let inst = if kind == "Uint8Array" {
        let proto_oid = vm
            .resolve_proto_prop_mut(JsWord::from_host(HostBuiltin::Uint8ArrayCtor))?
            .and_then(|w| w.as_obj_id());
        vm.alloc_obj_with_proto(None, proto_oid, false, false)?
    } else {
        alloc_web_obj(vm, kind, "TypedArray")?
    };
    init_ta_view_props(vm, inst, kind, uid, buf_obj, off, len)?;
    Ok(inst)
}

fn init_ta_view_props(
    vm: &mut RegVm,
    inst: JsWord,
    kind: &str,
    uid: u32,
    buf_obj: JsWord,
    off: usize,
    len: usize,
) -> Result<(), JsTrap> {
    let bpe = ta_bpe(kind);
    let tk = vm.alloc_str(kind.to_string());
    init_tagged_props(
        vm,
        inst,
        "TypedArray",
        &[
            (KEY_TA_ARR, JsWord::from_u8a_id(uid)),
            (KEY_TA_KIND, tk),
            (KEY_TA_OFFSET, JsWord::from_int(off as i32)),
            (KEY_TA_LEN, JsWord::from_int(len as i32)),
            ("buffer", buf_obj),
            ("length", JsWord::from_int(len as i32)),
            ("byteLength", JsWord::from_int(len.saturating_mul(bpe) as i32)),
            ("BYTES_PER_ELEMENT", JsWord::from_int(bpe as i32)),
            ("byteOffset", JsWord::from_int(off as i32)),
        ],
    )?;
    Ok(())
}

fn read_source_words(vm: &mut RegVm, src: JsWord) -> Result<Option<Vec<JsWord>>, JsTrap> {
    if let Some(aid) = src.as_arr_id() {
        return Ok(Some(vm.arrays.get(aid as usize).cloned().unwrap_or_default()));
    }
    if let Some(uid) = src.as_u8a_id() {
        let items = vm
            .u8arrays
            .get(uid as usize)
            .map(|b| b.iter().map(|&x| JsWord::from_int(i32::from(x))).collect())
            .unwrap_or_default();
        return Ok(Some(items));
    }
    if let Some(src_oid) = src.as_obj_id() {
        if let Some((uid, off, len, skind, bpe)) = ta_meta(vm, src_oid) {
            return Ok(Some(collect_ta_words(vm, uid, off, len, &skind, bpe)?));
        }
    }
    Ok(None)
}

pub(super) fn init_typed_array(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    kind_str: &str,
    bpe: usize,
) -> Result<JsWord, JsTrap> {
    if let Some(src_oid) = args.first().and_then(|w| w.as_obj_id()) {
        if get_obj_str_prop(vm, src_oid, KEY_KIND).as_deref() == Some("ArrayBuffer") {
            let uid = vm
                .get_obj_prop_by_name(src_oid, KEY_TA_ARR)
                .and_then(|w| w.as_u8a_id())
                .ok_or_else(|| JsTrap::TypeError("Invalid ArrayBuffer".to_string()))?;
            let ab_len = vm.u8arrays.get(uid as usize).map_or(0, Vec::len);
            let (off, len) =
                parse_view_bounds(vm, ab_len, args.get(1).copied(), args.get(2).copied(), bpe)?;
            init_ta_view_props(vm, inst, kind_str, uid, args[0], off, len)?;
            return Ok(inst);
        }
    }
    let (uid, len) = if let Some(src) = args.first().copied() {
        if let Some(items) = read_source_words(vm, src)? {
            let len = items.len();
            if len > 1_048_576 {
                return Err(JsTrap::HeapLimitExceeded);
            }
            let u8w = alloc_u8a_word(vm, vec![0u8; len.saturating_mul(bpe)])?;
            let uid = u8w.as_u8a_id().unwrap_or(0);
            for (i, w) in items.into_iter().enumerate() {
                ta_write_word(vm, uid, i.saturating_mul(bpe), kind_str, w)?;
            }
            (uid, len)
        } else {
            let raw_len = vm.to_num(src);
            let len = if raw_len.is_finite() && raw_len > 0.0 {
                raw_len as usize
            } else {
                0
            };
            if len > 1_048_576 {
                return Err(JsTrap::HeapLimitExceeded);
            }
            let u8w = alloc_u8a_word(vm, vec![0u8; len.saturating_mul(bpe)])?;
            (u8w.as_u8a_id().unwrap_or(0), len)
        }
    } else {
        let u8w = alloc_u8a_word(vm, Vec::new())?;
        (u8w.as_u8a_id().unwrap_or(0), 0)
    };
    let buf_obj = ensure_ab_for_u8a(vm, uid)?;
    init_ta_view_props(vm, inst, kind_str, uid, buf_obj, 0, len)?;
    Ok(inst)
}

pub(crate) fn webapi_u8a_prop(
    vm: &mut RegVm,
    uid: u32,
    name: &str,
) -> Result<Option<JsWord>, JsTrap> {
    let len = vm.u8arrays.get(uid as usize).map_or(0, Vec::len);
    match name {
        "buffer" => Ok(Some(ensure_ab_for_u8a(vm, uid)?)),
        "byteOffset" => Ok(Some(JsWord::from_int(0))),
        "byteLength" | "length" => Ok(Some(JsWord::from_int(len as i32))),
        "BYTES_PER_ELEMENT" => Ok(Some(JsWord::from_int(1))),
        _ => Ok(None),
    }
}

pub(crate) fn webapi_u8a_ctor_prop(name: &str) -> Option<JsWord> {
    (name == "BYTES_PER_ELEMENT").then(|| JsWord::from_int(1))
}

pub(crate) fn webapi_construct_u8a_view(
    vm: &mut RegVm,
    args: &[JsWord],
) -> Result<Option<JsWord>, JsTrap> {
    let Some(first) = args.first().copied() else {
        return Ok(None);
    };
    if let Some(src_oid) = first.as_obj_id() {
        if get_obj_str_prop(vm, src_oid, KEY_KIND).as_deref() == Some("ArrayBuffer") {
            let uid = vm
                .get_obj_prop_by_name(src_oid, KEY_TA_ARR)
                .and_then(|w| w.as_u8a_id())
                .ok_or_else(|| JsTrap::TypeError("Invalid ArrayBuffer".to_string()))?;
            let ab_len = vm.u8arrays.get(uid as usize).map_or(0, Vec::len);
            let (off, len) =
                parse_view_bounds(vm, ab_len, args.get(1).copied(), args.get(2).copied(), 1)?;
            let view = alloc_ta_view_obj(vm, "Uint8Array", uid, first, off, len)?;
            return Ok(Some(view));
        }
        if let Some(items) = read_source_words(vm, first)? {
            let bytes: Vec<u8> = items
                .into_iter()
                .map(|w| js_to_i64_wrap(vm.to_num(w)) as u8)
                .collect();
            return Ok(Some(alloc_u8a_word(vm, bytes)?));
        }
    }
    if let Some(uid) = first.as_u8a_id() {
        let bytes = vm.u8arrays.get(uid as usize).cloned().unwrap_or_default();
        return Ok(Some(alloc_u8a_word(vm, bytes)?));
    }
    Ok(None)
}

pub(crate) fn webapi_is_typed_array_kind(vm: &RegVm, lhs: JsWord, kind: &str) -> bool {
    if kind == "Uint8Array" && lhs.as_u8a_id().is_some() {
        return true;
    }
    lhs.as_obj_id()
        .and_then(|oid| ta_meta(vm, oid))
        .is_some_and(|(_, _, _, k, _)| k == kind)
}

pub(crate) fn webapi_u8a_subarray(
    vm: &mut RegVm,
    uid: u32,
    start: usize,
    end: usize,
) -> Result<JsWord, JsTrap> {
    let total = vm.u8arrays.get(uid as usize).map_or(0, Vec::len);
    let s = start.min(total);
    let e = end.min(total).max(s);
    let buf_obj = ensure_ab_for_u8a(vm, uid)?;
    alloc_ta_view_obj(vm, "Uint8Array", uid, buf_obj, s, e.saturating_sub(s))
}

pub(crate) fn get_typed_array_index(vm: &mut RegVm, oid: u32, idx: usize) -> Option<JsWord> {
    let (uid, off, len, kind, bpe) = ta_meta(vm, oid)?;
    if idx >= len {
        return Some(JsWord::UNDEFINED);
    }
    let byte_off = off.checked_add(idx.checked_mul(bpe)?)?;
    ta_read_word(vm, uid, byte_off, &kind).ok()
}

pub(crate) fn set_typed_array_index(
    vm: &mut RegVm,
    oid: u32,
    idx: usize,
    val: JsWord,
) -> Result<bool, JsTrap> {
    let Some((uid, off, len, kind, bpe)) = ta_meta(vm, oid) else {
        return Ok(false);
    };
    if idx < len {
        if let Some(byte_off) = off.checked_add(idx.saturating_mul(bpe)) {
            ta_write_word(vm, uid, byte_off, &kind, val)?;
        }
    }
    Ok(true)
}

fn collect_ta_words(
    vm: &mut RegVm,
    uid: u32,
    off: usize,
    len: usize,
    kind: &str,
    bpe: usize,
) -> Result<Vec<JsWord>, JsTrap> {
    let mut items = Vec::with_capacity(len);
    for i in 0..len {
        items.push(ta_read_word(
            vm,
            uid,
            off.saturating_add(i.saturating_mul(bpe)),
            kind,
        )?);
    }
    Ok(items)
}

pub(super) fn format_typed_array_str(vm: &RegVm, oid: u32) -> Option<String> {
    let (uid, off, len, kind, bpe) = ta_meta(vm, oid)?;
    let buf = vm.u8arrays.get(uid as usize)?;
    let mut parts = Vec::with_capacity(len);
    for i in 0..len {
        let s = off.saturating_add(i.saturating_mul(bpe));
        let mut b = [0u8; 8];
        if let Some(sl) = buf.get(s..s.saturating_add(bpe)) {
            b[..bpe].copy_from_slice(sl);
        }
        let item = match kind.as_str() {
            "Int8Array" => (b[0] as i8).to_string(),
            "Uint8Array" | "Uint8ClampedArray" => b[0].to_string(),
            "Int16Array" => i16::from_le_bytes([b[0], b[1]]).to_string(),
            "Uint16Array" => u16::from_le_bytes([b[0], b[1]]).to_string(),
            "Int32Array" => i32::from_le_bytes([b[0], b[1], b[2], b[3]]).to_string(),
            "Uint32Array" => u32::from_le_bytes([b[0], b[1], b[2], b[3]]).to_string(),
            "Float32Array" => {
                vm.format_word(JsWord::from_num(f64::from(f32::from_le_bytes([
                    b[0], b[1], b[2], b[3],
                ]))))
            }
            "Float64Array" => vm.format_word(JsWord::from_num(f64::from_le_bytes(b))),
            "BigInt64Array" => i64::from_le_bytes(b).to_string(),
            "BigUint64Array" => u64::from_le_bytes(b).to_string(),
            _ => "0".to_string(),
        };
        parts.push(item);
    }
    Some(parts.join(","))
}

pub(super) fn call_typed_array_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some((uid, off, len, kind, bpe)) = ta_meta(vm, oid) else {
        return Ok(JsWord::UNDEFINED);
    };
    let len_i32 = len as i32;
    let norm = |i: i32| -> usize {
        let v = if i < 0 { len_i32.saturating_add(i) } else { i };
        if v < 0 { 0 } else if v > len_i32 { len } else { v as usize }
    };
    match name {
        "fill" => {
            let v = args.first().copied().unwrap_or(JsWord::from_int(0));
            let s = norm(args.get(1).map_or(0, |&w| vm.to_num(w) as i32));
            let e = norm(args.get(2).map_or(len_i32, |&w| vm.to_num(w) as i32));
            for i in s..e {
                ta_write_word(vm, uid, off.saturating_add(i.saturating_mul(bpe)), &kind, v)?;
            }
            Ok(recv)
        }
        "set" => {
            let dst_idx = args.get(1).map_or(0, |&w| vm.to_num(w).max(0.0) as usize);
            let src_items = args
                .first()
                .copied()
                .map(|w| read_source_words(vm, w))
                .transpose()?
                .flatten()
                .unwrap_or_default();
            for (i, w) in src_items.into_iter().enumerate() {
                let idx = dst_idx.saturating_add(i);
                if idx < len {
                    ta_write_word(
                        vm,
                        uid,
                        off.saturating_add(idx.saturating_mul(bpe)),
                        &kind,
                        w,
                    )?;
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "subarray" => {
            let s = norm(args.first().map_or(0, |&w| vm.to_num(w) as i32));
            let e = norm(args.get(1).map_or(len_i32, |&w| vm.to_num(w) as i32)).max(s);
            let buf_obj = vm
                .get_obj_prop_by_name(oid, "buffer")
                .unwrap_or(JsWord::UNDEFINED);
            let sub_off = off.saturating_add(s.saturating_mul(bpe));
            alloc_ta_view_obj(vm, &kind, uid, buf_obj, sub_off, e.saturating_sub(s))
        }
        "slice" => {
            let s = norm(args.first().map_or(0, |&w| vm.to_num(w) as i32));
            let e = norm(args.get(1).map_or(len_i32, |&w| vm.to_num(w) as i32)).max(s);
            let sub_len = e.saturating_sub(s);
            let lo = off.saturating_add(s.saturating_mul(bpe));
            let hi = off.saturating_add(e.saturating_mul(bpe));
            let copied = vm
                .u8arrays
                .get(uid as usize)
                .and_then(|b| b.get(lo..hi))
                .unwrap_or(&[])
                .to_vec();
            let new_u8w = alloc_u8a_word(vm, copied)?;
            let new_uid = new_u8w.as_u8a_id().unwrap_or(0);
            let buf_obj = ensure_ab_for_u8a(vm, new_uid)?;
            alloc_ta_view_obj(vm, &kind, new_uid, buf_obj, 0, sub_len)
        }
        "map" | "filter" => {
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let items = collect_ta_words(vm, uid, off, len, &kind, bpe)?;
            let mut out_items = Vec::new();
            for (i, &v) in items.iter().enumerate() {
                let r = vm.call_word(
                    cb,
                    JsWord::UNDEFINED,
                    &[v, JsWord::from_int(i as i32), recv],
                    doc.as_deref_mut(),
                )?;
                if name == "map" {
                    out_items.push(r);
                } else if vm.is_truthy(r) {
                    out_items.push(v);
                }
            }
            let out_len = out_items.len();
            let new_u8w = alloc_u8a_word(vm, vec![0u8; out_len.saturating_mul(bpe)])?;
            let new_uid = new_u8w.as_u8a_id().unwrap_or(0);
            for (i, w) in out_items.into_iter().enumerate() {
                ta_write_word(vm, new_uid, i.saturating_mul(bpe), &kind, w)?;
            }
            let buf_obj = ensure_ab_for_u8a(vm, new_uid)?;
            alloc_ta_view_obj(vm, &kind, new_uid, buf_obj, 0, out_len)
        }
        "reduce" => {
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let items = collect_ta_words(vm, uid, off, len, &kind, bpe)?;
            let (mut acc, start) = if let Some(&init) = args.get(1) {
                (init, 0usize)
            } else if !items.is_empty() {
                (items[0], 1usize)
            } else {
                return Err(JsTrap::TypeError(
                    "Reduce of empty TypedArray with no initial value".to_string(),
                ));
            };
            for i in start..items.len() {
                acc = vm.call_word(
                    cb,
                    JsWord::UNDEFINED,
                    &[acc, items[i], JsWord::from_int(i as i32), recv],
                    doc.as_deref_mut(),
                )?;
            }
            Ok(acc)
        }
        "forEach" => {
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let items = collect_ta_words(vm, uid, off, len, &kind, bpe)?;
            for (i, &v) in items.iter().enumerate() {
                let _ = vm.call_word(
                    cb,
                    JsWord::UNDEFINED,
                    &[v, JsWord::from_int(i as i32), recv],
                    doc.as_deref_mut(),
                )?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "at" => {
            let idx = args.first().map_or(0, |&w| vm.to_num(w) as i32);
            let pos = if idx < 0 { len_i32.saturating_add(idx) } else { idx };
            if pos < 0 || pos >= len_i32 {
                return Ok(JsWord::UNDEFINED);
            }
            ta_read_word(
                vm,
                uid,
                off.saturating_add((pos as usize).saturating_mul(bpe)),
                &kind,
            )
        }
        "Symbol(Symbol.iterator)" => {
            let items = collect_ta_words(vm, uid, off, len, &kind, bpe)?;
            crate::reg_intrinsics::alloc_builtin_iter(vm, items)
        }
        "indexOf" => {
            let needle = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let items = collect_ta_words(vm, uid, off, len, &kind, bpe)?;
            Ok(JsWord::from_int(
                items
                    .iter()
                    .position(|&v| vm.strict_eq(v, needle))
                    .map_or(-1, |i| i as i32),
            ))
        }
        "includes" => {
            let needle = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let items = collect_ta_words(vm, uid, off, len, &kind, bpe)?;
            Ok(JsWord::from_bool(
                items.iter().any(|&v| vm.strict_eq(v, needle)),
            ))
        }
        "join" | "toString" => {
            let sep = if name == "join" {
                args.first()
                    .map_or_else(|| ",".to_string(), |&w| vm.format_word(w))
            } else {
                ",".to_string()
            };
            let items = collect_ta_words(vm, uid, off, len, &kind, bpe)?;
            let joined: Vec<String> = items.iter().map(|&w| vm.format_word(w)).collect();
            Ok(vm.alloc_str(joined.join(&sep)))
        }
        _ => Err(JsTrap::TypeError(format!("unknown {kind}.{name}"))),
    }
}
