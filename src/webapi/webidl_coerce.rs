//! Pure WebIDL type coercion helpers (`DOMString`, `USVString`, `boolean`, `long`, `ulong`).

use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

/// Replaces unpaired UTF-16 surrogates with U+FFFD per WebIDL `USVString` semantics.
pub fn sanitize_usv_utf16(units: &[u16]) -> String {
    let mut out = String::with_capacity(units.len());
    let mut i = 0usize;
    while i < units.len() {
        let u = units[i];
        if (0xD800..=0xDBFF).contains(&u) {
            if let Some(&low) = units.get(i + 1) {
                if (0xDC00..=0xDFFF).contains(&low) {
                    let cp = 0x10000
                        + ((u32::from(u) - 0xD800) << 10)
                        + (u32::from(low) - 0xDC00);
                    if let Some(ch) = char::from_u32(cp) {
                        out.push(ch);
                        i += 2;
                        continue;
                    }
                }
            }
            out.push('\u{FFFD}');
            i += 1;
            continue;
        }
        if (0xDC00..=0xDFFF).contains(&u) {
            out.push('\u{FFFD}');
            i += 1;
            continue;
        }
        if let Some(ch) = char::from_u32(u32::from(u)) {
            out.push(ch);
        }
        i += 1;
    }
    out
}

/// Converts a `DOMString` into a `USVString`.
pub fn dom_string_to_usv(s: &str) -> String {
    let units: Vec<u16> = s.encode_utf16().collect();
    sanitize_usv_utf16(&units)
}

/// Coerces a JS value to WebIDL `DOMString`.
pub fn to_dom_string(
    vm: &mut RegVm,
    val: JsWord,
    doc: Option<&mut Document>,
) -> Result<String, JsTrap> {
    vm.to_string_word(val, doc)
}

/// Coerces a JS value to WebIDL `USVString` (replacing lone surrogates with U+FFFD).
pub fn to_usv_string(
    vm: &mut RegVm,
    val: JsWord,
    doc: Option<&mut Document>,
) -> Result<String, JsTrap> {
    let s = vm.to_string_word(val, doc)?;
    Ok(dom_string_to_usv(&s))
}

/// Coerces a JS value to WebIDL `boolean`.
pub fn to_webidl_boolean(vm: &RegVm, val: JsWord) -> bool {
    vm.is_truthy(val)
}

/// Coerces an IEEE-754 `f64` to WebIDL `long` (`ToInt32` modular wrap).
pub fn f64_to_webidl_long(n: f64) -> i32 {
    if !n.is_finite() || n == 0.0 {
        return 0;
    }
    let wrapped = n.trunc().rem_euclid(4_294_967_296.0);
    (wrapped as u32) as i32
}

/// Coerces an IEEE-754 `f64` to WebIDL `unsigned long` (`ToUint32` modular wrap).
pub fn f64_to_webidl_ulong(n: f64) -> u32 {
    if !n.is_finite() || n == 0.0 {
        return 0;
    }
    n.trunc().rem_euclid(4_294_967_296.0) as u32
}

fn word_to_webidl_number(vm: &RegVm, val: JsWord) -> Result<f64, JsTrap> {
    if val.as_bigint_id().is_some() {
        return Err(JsTrap::TypeError(
            "Cannot convert a BigInt value to a number".to_string(),
        ));
    }
    if let Some(sid) = val.as_str_id() {
        if vm.sym_descs.contains_key(&sid) {
            return Err(JsTrap::TypeError(
                "Cannot convert a Symbol value to a number".to_string(),
            ));
        }
        let s = vm.strings.get(sid as usize).map(String::as_str).unwrap_or("").trim();
        if s.is_empty() {
            return Ok(0.0);
        }
        return Ok(s.parse::<f64>().unwrap_or(f64::NAN));
    }
    Ok(vm.to_num(val))
}

/// Coerces a JS value to WebIDL `long` (`ToInt32`).
pub fn to_webidl_long(vm: &RegVm, val: JsWord) -> Result<i32, JsTrap> {
    Ok(f64_to_webidl_long(word_to_webidl_number(vm, val)?))
}

/// Coerces a JS value to WebIDL `unsigned long` (`ToUint32`).
pub fn to_webidl_ulong(vm: &RegVm, val: JsWord) -> Result<u32, JsTrap> {
    Ok(f64_to_webidl_ulong(word_to_webidl_number(vm, val)?))
}

/// Coerces a JS value to WebIDL `double`/`unrestricted double`.
pub fn to_webidl_double(vm: &RegVm, val: JsWord) -> Result<f64, JsTrap> {
    word_to_webidl_number(vm, val)
}

/// Coerces a JS value to WebIDL `ByteString` (rejecting scalar values > 0xFF).
pub fn to_byte_string(
    vm: &mut RegVm,
    val: JsWord,
    doc: Option<&mut Document>,
) -> Result<String, JsTrap> {
    let s = vm.to_string_word(val, doc)?;
    if s.chars().any(|c| (c as u32) > 0xFF) {
        return Err(JsTrap::TypeError(
            "Cannot convert string to ByteString: code point > 255".to_string(),
        ));
    }
    Ok(s)
}
