//! `TextEncoder`, `TextDecoder`, URI percent-coding, Base64, and `crypto` PRNG/UUID.

use crate::constants::codec_util::{b64_val, encode_percent, hex_val, is_uri_reserved, is_uri_safe};
use crate::constants::webapi::{KEY_KIND, KEY_TA_ARR, KEY_TA_LEN, KEY_TA_OFFSET};
use super::webapi_events::get_obj_str_prop;
use super::webapi_platform::init_tagged_props;
use super::webapi_typed_arrays::{ta_meta, webapi_is_typed_array_kind};
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;
use std::time::{SystemTime, UNIX_EPOCH};

pub(super) fn init_text_encoder(vm: &mut RegVm, inst: JsWord) -> Result<JsWord, JsTrap> {
    let enc_w = vm.alloc_str("utf-8".to_string());
    init_tagged_props(vm, inst, "TextEncoder", &[("encoding", enc_w)])
}

pub(super) fn call_text_encoder_method(
    vm: &mut RegVm,
    name: &str,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    match name {
        "encode" => {
            let text = args
                .first()
                .copied()
                .filter(|&w| w != JsWord::UNDEFINED)
                .map(|w| vm.format_word(w))
                .unwrap_or_default();
            vm.check_heap()?;
            let id = vm.u8arrays.len() as u32;
            vm.u8arrays.push(text.into_bytes());
            Ok(JsWord::from_u8a_id(id))
        }
        "encodeInto" => {
            let text = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let dst_arg = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            let (uid, lo, hi) = if let Some(uid) = dst_arg.as_u8a_id() {
                (uid, 0usize, vm.u8arrays.get(uid as usize).map_or(0, Vec::len))
            } else if let Some(oid) = dst_arg.as_obj_id().filter(|&o| webapi_is_typed_array_kind(vm, JsWord::from_obj_id(o), "Uint8Array")) {
                obj_view_span(vm, oid).ok_or_else(|| JsTrap::TypeError("encodeInto requires Uint8Array destination".to_string()))?
            } else {
                return Err(JsTrap::TypeError("encodeInto requires Uint8Array destination".to_string()));
            };
            let mut read: usize = 0;
            let mut written: usize = 0;
            if let Some(dst) = vm.u8arrays.get_mut(uid as usize).and_then(|v| v.get_mut(lo..hi)) {
                for ch in text.chars() {
                    let mut buf = [0u8; 4];
                    let enc = ch.encode_utf8(&mut buf).as_bytes();
                    if written.saturating_add(enc.len()) > dst.len() {
                        break;
                    }
                    if let Some(slice) = dst.get_mut(written..written.saturating_add(enc.len())) {
                        slice.copy_from_slice(enc);
                    }
                    written = written.saturating_add(enc.len());
                    read = read.saturating_add(ch.len_utf16());
                }
            }
            let out = vm.alloc_obj(None)?;
            vm.set_obj_prop_name(out, "read", JsWord::from_int(read as i32))?;
            vm.set_obj_prop_name(out, "written", JsWord::from_int(written as i32))?;
            Ok(out)
        }
        _ => Err(JsTrap::TypeError(format!("unknown TextEncoder.{name}"))),
    }
}

pub(super) fn init_text_decoder(vm: &mut RegVm, inst: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let raw_label = args
        .first()
        .copied()
        .filter(|&w| w != JsWord::UNDEFINED)
        .map(|w| vm.format_word(w).trim().to_ascii_lowercase())
        .unwrap_or_else(|| "utf-8".to_string());
    let encoding = match raw_label.as_str() {
        "utf-8" | "utf8" | "unicode-1-1-utf-8" => "utf-8",
        "ascii" | "us-ascii" | "latin1" | "iso-8859-1" | "windows-1252" => "windows-1252",
        _ => return Err(JsTrap::TypeError(format!("unsupported TextDecoder encoding: {raw_label}"))),
    };
    let mut fatal = false;
    let mut ignore_bom = false;
    if let Some(opts_oid) = args.get(1).and_then(|w| w.as_obj_id()) {
        if let Some(fw) = vm.get_obj_prop_by_name(opts_oid, "fatal") {
            fatal = vm.is_truthy(fw);
        }
        if let Some(bw) = vm.get_obj_prop_by_name(opts_oid, "ignoreBOM") {
            ignore_bom = vm.is_truthy(bw);
        }
    }
    let kind_w = vm.alloc_str("TextDecoder".to_string());
    let enc_w = vm.alloc_str(encoding.to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kind_w)?;
    vm.set_obj_prop_name(inst, "encoding", enc_w)?;
    vm.set_obj_prop_name(inst, "fatal", JsWord::from_bool(fatal))?;
    vm.set_obj_prop_name(inst, "ignoreBOM", JsWord::from_bool(ignore_bom))?;
    Ok(inst)
}

pub(super) fn call_text_decoder_method(
    vm: &mut RegVm,
    oid: u32,
    name: &str,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    if name != "decode" {
        return Err(JsTrap::TypeError(format!("unknown TextDecoder.{name}")));
    }
    let Some(&input) = args.first().filter(|&&w| !w.is_nullish()) else {
        return Ok(vm.alloc_str(String::new()));
    };
    let bytes: Vec<u8> = if let Some(uid) = input.as_u8a_id() {
        vm.u8arrays.get(uid as usize).cloned().unwrap_or_default()
    } else if let Some((uid, lo, hi)) = input.as_obj_id().and_then(|o| obj_view_span(vm, o)) {
        vm.u8arrays.get(uid as usize).and_then(|v| v.get(lo..hi)).unwrap_or(&[]).to_vec()
    } else if let Some(aid) = input.as_arr_id() {
        vm.arrays
            .get(aid as usize)
            .map(|a| a.iter().map(|&w| (vm.to_num(w) as i32 & 0xFF) as u8).collect())
            .unwrap_or_default()
    } else {
        return Err(JsTrap::TypeError("TextDecoder.decode requires ArrayBufferView".to_string()));
    };

    let encoding = get_obj_str_prop(vm, oid, "encoding").unwrap_or_else(|| "utf-8".to_string());
    let fatal = vm.get_obj_prop_by_name(oid, "fatal") == Some(JsWord::TRUE);
    let ignore_bom = vm.get_obj_prop_by_name(oid, "ignoreBOM") == Some(JsWord::TRUE);

    let decoded = if encoding == "utf-8" {
        let slice = if !ignore_bom && bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            bytes.get(3..).unwrap_or(&[])
        } else {
            bytes.as_slice()
        };
        if fatal {
            String::from_utf8(slice.to_vec())
                .map_err(|_| JsTrap::TypeError("invalid UTF-8 byte sequence".to_string()))?
        } else {
            String::from_utf8_lossy(slice).into_owned()
        }
    } else {
        bytes.into_iter().map(char::from).collect()
    };
    Ok(vm.alloc_str(decoded))
}

// =========================================================================
// XMLHttpRequest
// =========================================================================


pub(super) fn decode_uri_impl(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if b == b'%' && i.saturating_add(2) < bytes.len() {
            let h1 = bytes.get(i.saturating_add(1)).copied().and_then(hex_val);
            let h2 = bytes.get(i.saturating_add(2)).copied().and_then(hex_val);
            if let (Some(hi), Some(lo)) = (h1, h2) {
                let dec = (hi << 4) | lo;
                if is_uri_reserved(dec) {
                    out.extend_from_slice(bytes.get(i..i + 3).unwrap_or(&[]));
                } else {
                    out.push(dec);
                }
                i = i.saturating_add(3);
                continue;
            }
        }
        out.push(b);
        i = i.saturating_add(1);
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(super) fn encode_uri_impl(s: &str) -> String {
    encode_percent(s, is_uri_safe, false)
}

pub(super) fn atob_impl(s: &str) -> Result<String, JsTrap> {
    let clean: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if clean.len() % 4 == 1 {
        return Err(JsTrap::TypeError("InvalidCharacterError in atob".to_string()));
    }
    let mut out = String::with_capacity(clean.len() * 3 / 4);
    let mut i = 0usize;
    while i < clean.len() {
        let b0 = clean.get(i).copied().unwrap_or(b'=');
        let b1 = clean.get(i + 1).copied().unwrap_or(b'=');
        let b2 = clean.get(i + 2).copied().unwrap_or(b'=');
        let b3 = clean.get(i + 3).copied().unwrap_or(b'=');
        let v0 = b64_val(b0).ok_or_else(|| JsTrap::TypeError("InvalidCharacterError in atob".to_string()))?;
        let v1 = b64_val(b1).ok_or_else(|| JsTrap::TypeError("InvalidCharacterError in atob".to_string()))?;
        out.push(char::from((v0 << 2) | (v1 >> 4)));
        if b2 != b'=' {
            let v2 = b64_val(b2).ok_or_else(|| JsTrap::TypeError("InvalidCharacterError in atob".to_string()))?;
            out.push(char::from((v1 << 4) | (v2 >> 2)));
            if b3 != b'=' {
                let v3 = b64_val(b3).ok_or_else(|| JsTrap::TypeError("InvalidCharacterError in atob".to_string()))?;
                out.push(char::from((v2 << 6) | v3));
            }
        }
        i = i.saturating_add(4);
    }
    Ok(out)
}

pub(super) fn btoa_impl(s: &str) -> Result<String, JsTrap> {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut bytes = Vec::with_capacity(s.len());
    for ch in s.chars() {
        let cp = ch as u32;
        if cp > 0xFF {
            return Err(JsTrap::TypeError("InvalidCharacterError in btoa".to_string()));
        }
        bytes.push(cp as u8);
    }
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    let mut i = 0usize;
    while i < bytes.len() {
        let x0 = usize::from(bytes.get(i).copied().unwrap_or(0));
        let has1 = i + 1 < bytes.len();
        let has2 = i + 2 < bytes.len();
        let x1 = usize::from(bytes.get(i + 1).copied().unwrap_or(0));
        let x2 = usize::from(bytes.get(i + 2).copied().unwrap_or(0));
        let n = (x0 << 16) | (x1 << 8) | x2;
        out.push(char::from(B64.get((n >> 18) & 0x3F).copied().unwrap_or(b'A')));
        out.push(char::from(B64.get((n >> 12) & 0x3F).copied().unwrap_or(b'A')));
        out.push(if has1 { char::from(B64.get((n >> 6) & 0x3F).copied().unwrap_or(b'A')) } else { '=' });
        out.push(if has2 { char::from(B64.get(n & 0x3F).copied().unwrap_or(b'A')) } else { '=' });
        i = i.saturating_add(3);
    }
    Ok(out)
}

fn fill_random_bytes(dst: &mut [u8]) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static SEED: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);
    if let Ok(mut f) = std::fs::File::open("/dev/urandom") {
        if std::io::Read::read_exact(&mut f, dst).is_ok() {
            return;
        }
    }
    let ns = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0u64, |d| d.as_nanos() as u64);
    let mut s = SEED.fetch_add(1, Ordering::Relaxed) ^ ns;
    let mut z = 0u64;
    for (i, slot) in dst.iter_mut().enumerate() {
        if (i & 7) == 0 {
            s = s.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut x = s;
            x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z = x ^ (x >> 31);
        }
        *slot = ((z >> ((i & 7) * 8)) & 0xFF) as u8;
    }
}

pub(crate) fn make_random_uuid() -> String {
    let mut b = [0u8; 16];
    fill_random_bytes(&mut b);
    if let Some(v) = b.get_mut(6) {
        *v = (*v & 0x0F) | 0x40;
    }
    if let Some(v) = b.get_mut(8) {
        *v = (*v & 0x3F) | 0x80;
    }
    let mut s = String::with_capacity(36);
    for (idx, byte) in b.iter().enumerate() {
        if matches!(idx, 4 | 6 | 8 | 10) {
            s.push('-');
        }
        s.push_str(&format!("{byte:02x}"));
    }
    s
}

pub(super) fn obj_view_span(vm: &RegVm, oid: u32) -> Option<(u32, usize, usize)> {
    let kind = get_obj_str_prop(vm, oid, KEY_KIND)?;
    if !matches!(kind.as_str(), "TypedArray" | "DataView" | "ArrayBuffer" | "Blob") {
        return None;
    }
    let uid = vm.get_obj_prop_by_name(oid, KEY_TA_ARR)?.as_u8a_id()?;
    let total = vm.u8arrays.get(uid as usize).map_or(0, Vec::len);
    let off = if matches!(kind.as_str(), "TypedArray" | "DataView") {
        vm.get_obj_prop_by_name(oid, KEY_TA_OFFSET)
            .map_or(0, |w| vm.to_num(w).max(0.0) as usize)
            .min(total)
    } else {
        0
    };
    let byte_len = match kind.as_str() {
        "TypedArray" => vm
            .get_obj_prop_by_name(oid, "byteLength")
            .map_or_else(|| total.saturating_sub(off), |w| vm.to_num(w).max(0.0) as usize),
        "DataView" => vm
            .get_obj_prop_by_name(oid, KEY_TA_LEN)
            .map_or_else(|| total.saturating_sub(off), |w| vm.to_num(w).max(0.0) as usize),
        _ => total,
    };
    Some((uid, off, off.saturating_add(byte_len).min(total)))
}

pub(crate) fn fill_crypto_random_values(vm: &mut RegVm, target: JsWord) -> Result<JsWord, JsTrap> {
    if let Some(uid) = target.as_u8a_id() {
        if let Some(buf) = vm.u8arrays.get_mut(uid as usize) {
            fill_random_bytes(buf);
        }
        return Ok(target);
    }
    let Some(oid) = target.as_obj_id() else {
        return Err(JsTrap::TypeError("crypto.getRandomValues expects integer TypedArray".to_string()));
    };
    let Some((uid, off, len, kind, bpe)) = ta_meta(vm, oid) else {
        return Err(JsTrap::TypeError("crypto.getRandomValues expects integer TypedArray".to_string()));
    };
    if matches!(kind.as_str(), "Float32Array" | "Float64Array") {
        return Err(JsTrap::TypeError("crypto.getRandomValues invalid TypedArray kind".to_string()));
    }
    let end = off.saturating_add(len.saturating_mul(bpe));
    if let Some(dst) = vm.u8arrays.get_mut(uid as usize).and_then(|v| v.get_mut(off..end)) {
        fill_random_bytes(dst);
    }
    Ok(target)
}

