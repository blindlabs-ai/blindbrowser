//! `ArrayBuffer` and `DataView` backing-store primitives for `reg_webapi`.

use super::reg_webapi::{
    alloc_u8a_word, alloc_web_obj, get_obj_str_prop, KEY_KIND, KEY_TA_ARR, KEY_TA_LEN,
    KEY_TA_OFFSET,
};
use crate::constants::webapi::{CLS_ARRAY_BUFFER, CLS_DATA_VIEW};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

/// Installs ES2022 `Symbol.toStringTag` (`{ writable: false, enumerable: false, configurable: true }`)
/// on `ArrayBuffer.prototype` and `DataView.prototype` once at prototype creation time.
pub(crate) fn ensure_es_buffer_to_string_tag(
    vm: &mut RegVm,
    cid: u32,
    poid: u32,
) -> Result<(), JsTrap> {
    let tag = match vm.classes.get(cid as usize).map(|c| vm.syms.resolve(c.name)) {
        Some(CLS_ARRAY_BUFFER) => "ArrayBuffer",
        Some(CLS_DATA_VIEW) => "DataView",
        _ => return Ok(()),
    };
    let Some(kw) = vm.get_symbol_static_prop("toStringTag")? else {
        return Ok(());
    };
    let key = vm.format_word(kw);
    let tag_sym = vm.syms.intern(&key);
    let has_tag = vm
        .objects
        .get(poid as usize)
        .is_some_and(|o| vm.shapes.lookup(o.shape, tag_sym).is_some());
    if !has_tag {
        let tag_val = vm.alloc_str(tag.to_string());
        vm.set_sealed_proto_slot(poid, tag_sym, tag_val)?;
        // Flags bit 0 = non-writable, bit 1 = non-enumerable; configurable remains true.
        vm.set_prop_flags(poid, tag_sym, 1 | 2);
    }
    Ok(())
}

pub(super) fn cache_ab_for_u8a(vm: &mut RegVm, u8w: JsWord, ab: JsWord) -> Result<(), JsTrap> {
    if let Some(poid) = vm.ensure_callable_props_oid(u8w)? {
        vm.set_own_slot_name(JsWord::from_obj_id(poid), "buffer", ab)?;
    }
    Ok(())
}

pub(super) fn ensure_ab_for_u8a(vm: &mut RegVm, uid: u32) -> Result<JsWord, JsTrap> {
    let u8w = JsWord::from_u8a_id(uid);
    if let Some(poid) = vm.get_callable_props_oid(u8w) {
        if let Some(existing) = vm.get_obj_prop_by_name(poid, "buffer") {
            if existing.as_obj_id().is_some() {
                return Ok(existing);
            }
        }
    }
    let byte_len = vm.u8arrays.get(uid as usize).map_or(0, Vec::len);
    let ab = alloc_web_obj(vm, "ArrayBuffer", "ArrayBuffer")?;
    vm.set_own_slot_name(ab, "byteLength", JsWord::from_int(byte_len as i32))?;
    vm.set_own_slot_name(ab, KEY_TA_ARR, u8w)?;
    cache_ab_for_u8a(vm, u8w, ab)?;
    Ok(ab)
}

pub(super) fn init_array_buffer(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let raw_len = args.first().map_or(0.0, |&w| vm.to_num(w));
    let byte_len = if raw_len.is_finite() && raw_len > 0.0 {
        raw_len as usize
    } else {
        0
    };
    if byte_len > 4_194_304 {
        return Err(JsTrap::HeapLimitExceeded);
    }
    let u8w = alloc_u8a_word(vm, vec![0u8; byte_len])?;
    let kw = vm.alloc_str("ArrayBuffer".to_string());
    vm.set_own_slot_name(inst, KEY_KIND, kw)?;
    vm.set_own_slot_name(inst, "byteLength", JsWord::from_int(byte_len as i32))?;
    vm.set_own_slot_name(inst, KEY_TA_ARR, u8w)?;
    cache_ab_for_u8a(vm, u8w, inst)?;
    Ok(inst)
}

pub(super) fn call_array_buffer_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "slice" => {
            let src_bytes = vm
                .get_obj_prop_by_name(oid, KEY_TA_ARR)
                .and_then(|w| w.as_u8a_id())
                .and_then(|uid| vm.u8arrays.get(uid as usize))
                .cloned();
            let bl = src_bytes.as_ref().map_or_else(
                || vm.get_obj_prop_by_name(oid, "byteLength").map_or(0, |w| vm.to_num(w) as i32),
                |b| b.len() as i32,
            );
            let s = args.first().map_or(0, |&w| vm.to_num(w) as i32);
            let e = args.get(1).map_or(bl, |&w| vm.to_num(w) as i32);
            let s_idx = if s < 0 { (bl + s).max(0) } else { s.min(bl) };
            let e_idx = if e < 0 { (bl + e).max(0) } else { e.min(bl) };
            let lo = s_idx.max(0) as usize;
            let hi = e_idx.max(s_idx).max(0) as usize;
            let sliced = if let Some(buf) = src_bytes {
                buf.get(lo..hi.min(buf.len())).unwrap_or(&[]).to_vec()
            } else {
                vec![0u8; hi.saturating_sub(lo)]
            };
            let new_len = sliced.len() as i32;
            let u8w = alloc_u8a_word(vm, sliced)?;
            let out = alloc_web_obj(vm, "ArrayBuffer", "ArrayBuffer")?;
            vm.set_own_slot_name(out, "byteLength", JsWord::from_int(new_len))?;
            vm.set_own_slot_name(out, KEY_TA_ARR, u8w)?;
            Ok(out)
        }
        "isView" => Ok(JsWord::from_bool(is_array_buffer_view(vm, args.first().copied()))),
        _ => Err(JsTrap::TypeError(format!("unknown ArrayBuffer.{name}"))),
    }
}

pub(super) fn is_array_buffer_view(vm: &RegVm, w: Option<JsWord>) -> bool {
    let Some(val) = w else { return false };
    if val.as_u8a_id().is_some() {
        return true;
    }
    val.as_obj_id()
        .and_then(|oid| get_obj_str_prop(vm, oid, KEY_KIND))
        .is_some_and(|k| matches!(k.as_str(), "TypedArray" | "DataView"))
}

pub(super) fn js_to_i64_wrap(n: f64) -> i64 {
    if !n.is_finite() || n == 0.0 {
        return 0;
    }
    let t = n.trunc();
    if t.abs() < 9_223_372_036_854_775_808.0 {
        t as i64
    } else {
        t.rem_euclid(4_294_967_296.0) as i64
    }
}

pub(super) fn word_to_bigint_i128(vm: &RegVm, w: JsWord) -> Result<i128, JsTrap> {
    if let Some(bid) = w.as_bigint_id() {
        Ok(vm.bigint_val(bid))
    } else {
        Err(JsTrap::TypeError(
            "Cannot convert non-BigInt to BigInt64/BigUint64".to_string(),
        ))
    }
}

pub(super) fn throw_range_error(vm: &mut RegVm, msg: String) -> JsTrap {
    if let Ok(err) = vm.alloc_obj(None) {
        let nw = vm.alloc_str("RangeError".to_string());
        let mw = vm.alloc_str(msg.clone());
        let _ = vm.set_own_slot_name(err, "name", nw);
        let _ = vm.set_own_slot_name(err, "message", mw);
        vm.last_exc = err;
    }
    JsTrap::RuntimeError(msg)
}

pub(super) fn parse_view_bounds(
    vm: &mut RegVm,
    ab_len: usize,
    off_arg: Option<JsWord>,
    len_arg: Option<JsWord>,
    bpe: usize,
) -> Result<(usize, usize), JsTrap> {
    let raw_off = off_arg
        .filter(|&w| w != JsWord::UNDEFINED)
        .map_or(0.0, |w| vm.to_num(w));
    if !raw_off.is_finite() || raw_off < 0.0 || raw_off > (ab_len as f64) {
        return Err(throw_range_error(
            vm,
            "Invalid TypedArray/DataView byteOffset".to_string(),
        ));
    }
    let off = raw_off.trunc() as usize;
    if bpe > 1 && off % bpe != 0 {
        return Err(throw_range_error(
            vm,
            "Start offset must be a multiple of element size".to_string(),
        ));
    }
    let len = match len_arg.filter(|&w| w != JsWord::UNDEFINED) {
        Some(w) => {
            let n = vm.to_num(w);
            if !n.is_finite() || n < 0.0 {
                return Err(throw_range_error(
                    vm,
                    "Invalid TypedArray/DataView length".to_string(),
                ));
            }
            let cnt = n.trunc() as usize;
            let bytes = cnt.checked_mul(bpe).ok_or_else(|| {
                throw_range_error(vm, "TypedArray/DataView length overflow".to_string())
            })?;
            if off.checked_add(bytes).is_none_or(|e| e > ab_len) {
                return Err(throw_range_error(
                    vm,
                    "TypedArray/DataView length out of bounds".to_string(),
                ));
            }
            cnt
        }
        None => {
            let rem = ab_len.saturating_sub(off);
            if bpe > 1 && rem % bpe != 0 {
                return Err(throw_range_error(
                    vm,
                    "ArrayBuffer byteLength not a multiple of element size".to_string(),
                ));
            }
            rem / bpe.max(1)
        }
    };
    Ok((off, len))
}

pub(super) fn init_data_view(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(ab_w) = args.first().copied() else {
        return Err(JsTrap::TypeError(
            "DataView requires an ArrayBuffer".to_string(),
        ));
    };
    let Some(ab_oid) = ab_w
        .as_obj_id()
        .filter(|&o| get_obj_str_prop(vm, o, KEY_KIND).as_deref() == Some("ArrayBuffer"))
    else {
        return Err(JsTrap::TypeError(
            "First argument to DataView constructor must be an ArrayBuffer".to_string(),
        ));
    };
    let uid = vm
        .get_obj_prop_by_name(ab_oid, KEY_TA_ARR)
        .and_then(|w| w.as_u8a_id())
        .ok_or_else(|| JsTrap::TypeError("Invalid ArrayBuffer".to_string()))?;
    let ab_len = vm.u8arrays.get(uid as usize).map_or(0, Vec::len);
    let (off, byte_len) =
        parse_view_bounds(vm, ab_len, args.get(1).copied(), args.get(2).copied(), 1)?;
    let kw = vm.alloc_str("DataView".to_string());
    for (k, v) in [
        (KEY_KIND, kw),
        (KEY_TA_ARR, JsWord::from_u8a_id(uid)),
        (KEY_TA_OFFSET, JsWord::from_int(off as i32)),
        (KEY_TA_LEN, JsWord::from_int(byte_len as i32)),
        ("buffer", ab_w),
        ("byteOffset", JsWord::from_int(off as i32)),
        ("byteLength", JsWord::from_int(byte_len as i32)),
    ] {
        vm.set_own_slot_name(inst, k, v)?;
    }
    Ok(inst)
}

fn dv_slice_bounds(
    vm: &mut RegVm,
    oid: u32,
    byte_off_w: Option<JsWord>,
    width: usize,
) -> Result<(u32, usize), JsTrap> {
    let uid = vm
        .get_obj_prop_by_name(oid, KEY_TA_ARR)
        .and_then(|w| w.as_u8a_id())
        .ok_or_else(|| JsTrap::TypeError("Invalid DataView".to_string()))?;
    let dv_off = vm
        .get_obj_prop_by_name(oid, KEY_TA_OFFSET)
        .map_or(0, |w| vm.to_num(w).max(0.0) as usize);
    let dv_len = vm
        .get_obj_prop_by_name(oid, KEY_TA_LEN)
        .map_or(0, |w| vm.to_num(w).max(0.0) as usize);
    let raw_off = byte_off_w
        .filter(|&w| w != JsWord::UNDEFINED)
        .map_or(0.0, |w| vm.to_num(w));
    let rel = if raw_off.is_nan() || raw_off == 0.0 {
        0usize
    } else if !raw_off.is_finite() || raw_off <= -1.0 || raw_off > (usize::MAX as f64) {
        return Err(throw_range_error(
            vm,
            "Offset is outside the bounds of the DataView".to_string(),
        ));
    } else {
        raw_off.trunc() as usize
    };
    if rel.checked_add(width).is_none_or(|e| e > dv_len) {
        return Err(throw_range_error(
            vm,
            "Offset is outside the bounds of the DataView".to_string(),
        ));
    }
    let abs_off = dv_off.checked_add(rel).ok_or_else(|| {
        throw_range_error(
            vm,
            "Offset is outside the bounds of the DataView".to_string(),
        )
    })?;
    let buf_len = vm.u8arrays.get(uid as usize).map_or(0, Vec::len);
    if abs_off.checked_add(width).is_none_or(|e| e > buf_len) {
        return Err(throw_range_error(
            vm,
            "Offset is outside the bounds of the DataView".to_string(),
        ));
    }
    Ok((uid, abs_off))
}

fn dv_width(kind: &str) -> Option<usize> {
    match kind {
        "Int8" | "Uint8" => Some(1),
        "Int16" | "Uint16" => Some(2),
        "Int32" | "Uint32" | "Float32" => Some(4),
        "Float64" | "BigInt64" | "BigUint64" => Some(8),
        _ => None,
    }
}

pub(super) fn call_data_view_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if let Some(kind) = name.strip_prefix("get") {
        let width = dv_width(kind)
            .ok_or_else(|| JsTrap::TypeError(format!("unknown DataView.{name}")))?;
        let (uid, abs_off) = dv_slice_bounds(vm, oid, args.first().copied(), width)?;
        let le = args.get(1).is_some_and(|&w| vm.is_truthy(w));
        let mut b = [0u8; 8];
        if let Some(sl) = vm
            .u8arrays
            .get(uid as usize)
            .and_then(|v| v.get(abs_off..abs_off + width))
        {
            b[..width].copy_from_slice(sl);
        }
        if !le && width > 1 {
            b[..width].reverse();
        }
        return match kind {
            "Int8" => Ok(JsWord::from_int(i32::from(b[0] as i8))),
            "Uint8" => Ok(JsWord::from_int(i32::from(b[0]))),
            "Int16" => Ok(JsWord::from_int(i32::from(i16::from_le_bytes([b[0], b[1]])))),
            "Uint16" => Ok(JsWord::from_int(i32::from(u16::from_le_bytes([b[0], b[1]])))),
            "Int32" => Ok(JsWord::from_int(i32::from_le_bytes([
                b[0], b[1], b[2], b[3],
            ]))),
            "Uint32" => Ok(JsWord::from_num(f64::from(u32::from_le_bytes([
                b[0], b[1], b[2], b[3],
            ])))),
            "Float32" => Ok(JsWord::from_num(f64::from(f32::from_le_bytes([
                b[0], b[1], b[2], b[3],
            ])))),
            "Float64" => Ok(JsWord::from_num(f64::from_le_bytes(b))),
            "BigInt64" => vm.alloc_bigint(i128::from(i64::from_le_bytes(b))),
            "BigUint64" => vm.alloc_bigint(i128::from(u64::from_le_bytes(b))),
            _ => Err(JsTrap::TypeError(format!("unknown DataView.{name}"))),
        };
    }
    if let Some(kind) = name.strip_prefix("set") {
        let width = dv_width(kind)
            .ok_or_else(|| JsTrap::TypeError(format!("unknown DataView.{name}")))?;
        let (uid, abs_off) = dv_slice_bounds(vm, oid, args.first().copied(), width)?;
        let val = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
        let le = args.get(2).is_some_and(|&w| vm.is_truthy(w));
        let mut b = [0u8; 8];
        match kind {
            "Int8" => b[0] = (js_to_i64_wrap(vm.to_num(val)) as i8) as u8,
            "Uint8" => b[0] = js_to_i64_wrap(vm.to_num(val)) as u8,
            "Int16" => {
                b[..2].copy_from_slice(&(js_to_i64_wrap(vm.to_num(val)) as i16).to_le_bytes());
            }
            "Uint16" => {
                b[..2].copy_from_slice(&(js_to_i64_wrap(vm.to_num(val)) as u16).to_le_bytes());
            }
            "Int32" => {
                b[..4].copy_from_slice(&(js_to_i64_wrap(vm.to_num(val)) as i32).to_le_bytes());
            }
            "Uint32" => {
                b[..4].copy_from_slice(&(js_to_i64_wrap(vm.to_num(val)) as u32).to_le_bytes());
            }
            "Float32" => b[..4].copy_from_slice(&(vm.to_num(val) as f32).to_le_bytes()),
            "Float64" => b[..8].copy_from_slice(&vm.to_num(val).to_le_bytes()),
            "BigInt64" => {
                b[..8].copy_from_slice(&(word_to_bigint_i128(vm, val)? as i64).to_le_bytes());
            }
            "BigUint64" => {
                b[..8].copy_from_slice(&(word_to_bigint_i128(vm, val)? as u64).to_le_bytes());
            }
            _ => return Err(JsTrap::TypeError(format!("unknown DataView.{name}"))),
        }
        if !le && width > 1 {
            b[..width].reverse();
        }
        if let Some(dst) = vm
            .u8arrays
            .get_mut(uid as usize)
            .and_then(|v| v.get_mut(abs_off..abs_off + width))
        {
            dst.copy_from_slice(&b[..width]);
        }
        return Ok(JsWord::UNDEFINED);
    }
    Err(JsTrap::TypeError(format!("unknown DataView.{name}")))
}
