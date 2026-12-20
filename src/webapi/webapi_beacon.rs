//! W3C Beacon API (`Navigator.prototype.sendBeacon`) and sibling `Navigator` methods.

use super::reg_webapi::{
    canonicalize_http_url, get_obj_str_prop, parse_url_components, KEY_FD_ENTRIES, KEY_KIND,
    KEY_TA_ARR,
};
use super::webapi_crypto_text::obj_view_span;
use super::webapi_headers_usp::serialize_usp_obj;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

const BEACON_QUOTA_BYTES: usize = 65_536;
const KEY_BEACON_QUEUED_BYTES: &str = "\x01beacon_queued_bytes";
const FORM_PART_OVERHEAD: usize = 71;
const FORM_CLOSE_OVERHEAD: usize = 29;

fn validate_beacon_url(vm: &mut RegVm, raw: &str) -> Result<(), JsTrap> {
    let base = if vm.page_url.trim().is_empty() {
        "https://localhost/"
    } else {
        vm.page_url.trim()
    };
    let parsed = parse_url_components(raw, Some(base))?;
    if parsed.protocol != "http:" && parsed.protocol != "https:" {
        return Err(JsTrap::TypeError(format!(
            "Navigator.sendBeacon requires http or https URL, got {}",
            parsed.protocol
        )));
    }
    let bad_host = (parsed.hostname.starts_with('[') && !parsed.hostname.ends_with(']'))
        || (!parsed.hostname.starts_with('[') && parsed.hostname.contains(':'))
        || parsed.hostname.bytes().any(|b| {
            b.is_ascii_whitespace() || matches!(b, b'\\' | b'<' | b'>' | b'"' | b'`')
        });
    if bad_host || canonicalize_http_url(&parsed.href).is_none() {
        return Err(JsTrap::TypeError(format!("Invalid sendBeacon URL: {raw}")));
    }
    Ok(())
}

fn form_data_byte_len(vm: &mut RegVm, oid: u32) -> Result<usize, JsTrap> {
    let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_FD_ENTRIES).and_then(|w| w.as_arr_id()) else {
        return Ok(0);
    };
    let pairs = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
    if pairs.is_empty() {
        return Ok(FORM_CLOSE_OVERHEAD);
    }
    let mut total = FORM_CLOSE_OVERHEAD;
    for row_w in pairs {
        let Some(row_id) = row_w.as_arr_id() else { continue };
        let (k_w, v_w) = match vm.arrays.get(row_id as usize) {
            Some(row) => (
                row.first().copied().unwrap_or(JsWord::UNDEFINED),
                row.get(1).copied().unwrap_or(JsWord::UNDEFINED),
            ),
            None => continue,
        };
        let key_len = vm.to_string_word(k_w, None)?.len();
        let val_len = body_init_byte_len(vm, v_w)?;
        total = total
            .saturating_add(FORM_PART_OVERHEAD)
            .saturating_add(key_len)
            .saturating_add(val_len);
    }
    Ok(total)
}

fn body_init_byte_len(vm: &mut RegVm, word: JsWord) -> Result<usize, JsTrap> {
    if word.is_nullish() {
        return Ok(0);
    }
    if let Some(uid) = word.as_u8a_id() {
        return Ok(vm.u8arrays.get(uid as usize).map_or(0, Vec::len));
    }
    if let Some(oid) = word.as_obj_id() {
        if let Some((_, lo, hi)) = obj_view_span(vm, oid) {
            return Ok(hi.saturating_sub(lo));
        }
        if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_TA_ARR).and_then(|v| v.as_arr_id()) {
            return Ok(vm.arrays.get(aid as usize).map_or(0, Vec::len));
        }
        match get_obj_str_prop(vm, oid, KEY_KIND).as_deref() {
            Some("URLSearchParams") => return Ok(serialize_usp_obj(vm, oid).len()),
            Some("FormData") => return form_data_byte_len(vm, oid),
            Some("ReadableStream") => {
                return Err(JsTrap::TypeError(
                    "Navigator.sendBeacon does not accept ReadableStream body".to_string(),
                ));
            }
            _ => {}
        }
    }
    Ok(vm.to_string_word(word, None)?.len())
}

fn eval_send_beacon(vm: &mut RegVm, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let Some(&url_w) = args.first() else {
        return Err(JsTrap::TypeError(
            "Navigator.sendBeacon requires at least 1 argument".to_string(),
        ));
    };
    let raw_url = vm.to_string_word(url_w, None)?;
    validate_beacon_url(vm, &raw_url)?;
    let payload_len = match args.get(1).copied() {
        Some(w) => body_init_byte_len(vm, w)?,
        None => 0,
    };
    let sym = vm.syms.intern(KEY_BEACON_QUEUED_BYTES);
    let used = vm
        .globals
        .get(&sym)
        .and_then(|w| w.as_f64())
        .map_or(0usize, |v| v.max(0.0) as usize);
    let Some(next) = used.checked_add(payload_len) else {
        return Ok(JsWord::FALSE);
    };
    if next > BEACON_QUOTA_BYTES {
        return Ok(JsWord::FALSE);
    }
    vm.globals.insert(sym, JsWord::from_f64(next as f64));
    Ok(JsWord::TRUE)
}

/// Dispatches W3C `Navigator` methods (`sendBeacon`, `vibrate`, `javaEnabled`).
pub(crate) fn call_navigator_method(
    vm: &mut RegVm,
    name: &str,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    match name {
        "sendBeacon" => eval_send_beacon(vm, args),
        "vibrate" | "javaEnabled" => Ok(JsWord::FALSE),
        _ => Err(JsTrap::TypeError(format!("unknown navigator.{name}"))),
    }
}
