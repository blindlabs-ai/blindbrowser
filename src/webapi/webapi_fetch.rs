//! Async `fetch()` promise queue, `Request`, `Response`, and browser egress resolution.

use crate::constants::codec_util::{decode_base64_bounded, decode_percent_bounded};
use crate::constants::webapi::{
    KEY_ASYNC_FETCH_FLAG, KEY_FETCH_WAITERS, KEY_HDR_ENTRIES, KEY_KIND, KEY_PENDING_FETCH_Q,
    KEY_PENDING_FETCH_SEQ, KEY_RESP_U8A, KEY_RESP_USED, KEY_RS_CLOSED, KEY_RS_ERRORED,
    KEY_RS_ERR_VAL, KEY_RS_QUEUE, KEY_TA_ARR, KEY_XHR_RESP_HEADERS,
};
use crate::reg_intrinsics_std::resolve_page_url;
use super::webapi_abort_ws::{create_abort_signal, follow_abort_signal, KEY_REQ_SIGNAL};
use super::webapi_crypto_text::obj_view_span;
use super::webapi_events::{alloc_web_obj, get_obj_str_prop};
use super::webapi_headers_usp::{
    push_header_entry, read_headers_init, read_kv_entries, serialize_usp_obj, write_kv_entries,
};
use super::webapi_readable_stream::init_rs_state;
use super::webapi_xhr::fire_xhr_handler;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

const KEY_REQ_URL: &str = "\x01req_url";
const KEY_REQ_METHOD: &str = "\x01req_method";
const KEY_REQ_HEADERS: &str = "\x01req_headers";
const KEY_REQ_BODY: &str = "\x01req_body";
const MAX_DATA_URL_BYTES: usize = 4 * 1024 * 1024;

pub(crate) fn is_async_fetch_mode(vm: &RegVm) -> bool {
    vm.syms
        .get(KEY_ASYNC_FETCH_FLAG)
        .and_then(|s| vm.globals.get(&s))
        .copied()
        == Some(JsWord::TRUE)
}

pub(super) fn alloc_u8a_word(vm: &mut RegVm, bytes: Vec<u8>) -> Result<JsWord, JsTrap> {
    vm.check_heap()?;
    let uid = vm.u8arrays.len() as u32;
    vm.u8arrays.push(bytes);
    Ok(JsWord::from_u8a_id(uid))
}

pub(super) fn word_to_body_bytes(vm: &RegVm, w: JsWord) -> Vec<u8> {
    if w.is_nullish() {
        return Vec::new();
    }
    if let Some(uid) = w.as_u8a_id() {
        return vm.u8arrays.get(uid as usize).cloned().unwrap_or_default();
    }
    if let Some(oid) = w.as_obj_id() {
        if let Some((uid, lo, hi)) = obj_view_span(vm, oid) {
            return vm
                .u8arrays
                .get(uid as usize)
                .and_then(|v| v.get(lo..hi))
                .unwrap_or(&[])
                .to_vec();
        }
        if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_TA_ARR).and_then(|v| v.as_arr_id()) {
            if let Some(arr) = vm.arrays.get(aid as usize) {
                return arr.iter().map(|&x| (vm.to_num(x) as i64 & 0xFF) as u8).collect();
            }
        }
        if get_obj_str_prop(vm, oid, KEY_KIND).as_deref() == Some("URLSearchParams") {
            return serialize_usp_obj(vm, oid).into_bytes();
        }
        return Vec::new();
    }
    vm.format_word(w).into_bytes()
}

pub(super) fn ensure_global_arr_id(vm: &mut RegVm, key: &str) -> Result<u32, JsTrap> {
    let sym = vm.syms.intern(key);
    if let Some(aid) = vm.globals.get(&sym).and_then(|w| w.as_arr_id()) {
        return Ok(aid);
    }
    let arr_w = vm.alloc_arr(Vec::new())?;
    vm.globals.insert(sym, arr_w);
    arr_w.as_arr_id().ok_or_else(|| JsTrap::RuntimeError("global array alloc".to_string()))
}

pub(super) fn enqueue_fetch_request(
    vm: &mut RegVm,
    url: &str,
    method: &str,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    prom_id: Option<u32>,
    xhr_recv: Option<JsWord>,
) -> Result<u64, JsTrap> {
    let seq_sym = vm.syms.intern(KEY_PENDING_FETCH_SEQ);
    let next_id = vm
        .globals
        .get(&seq_sym)
        .and_then(|w| w.as_f64())
        .map_or(1u64, |v| (v as u64).saturating_add(1));
    vm.globals.insert(seq_sym, JsWord::from_f64(next_id as f64));

    let req_obj = vm.alloc_obj(None)?;
    let url_w = vm.alloc_str(url.to_string());
    let meth_w = vm.alloc_str(method.to_string());
    let mut flat_hdrs = Vec::with_capacity(headers.len().saturating_mul(2));
    for (k, v) in headers {
        flat_hdrs.push(vm.alloc_str(k));
        flat_hdrs.push(vm.alloc_str(v));
    }
    let hdr_arr = vm.alloc_arr(flat_hdrs)?;
    let body_u8a = alloc_u8a_word(vm, body)?;
    vm.set_own_slot_name(req_obj, "id", JsWord::from_f64(next_id as f64))?;
    vm.set_own_slot_name(req_obj, "url", url_w)?;
    vm.set_own_slot_name(req_obj, "method", meth_w)?;
    vm.set_own_slot_name(req_obj, "headers", hdr_arr)?;
    vm.set_own_slot_name(req_obj, "body", body_u8a)?;

    let q_aid = ensure_global_arr_id(vm, KEY_PENDING_FETCH_Q)?;
    if let Some(q) = vm.arrays.get_mut(q_aid as usize) {
        q.push(req_obj);
    }

    let waiter = vm.alloc_obj(None)?;
    vm.set_own_slot_name(waiter, "id", JsWord::from_f64(next_id as f64))?;
    vm.set_own_slot_name(waiter, "url", url_w)?;
    if let Some(pid) = prom_id {
        vm.set_own_slot_name(waiter, "prom", JsWord::from_prom_id(pid))?;
    }
    if let Some(xhr) = xhr_recv {
        vm.set_own_slot_name(waiter, "xhr", xhr)?;
    }
    let w_aid = ensure_global_arr_id(vm, KEY_FETCH_WAITERS)?;
    if let Some(wlist) = vm.arrays.get_mut(w_aid as usize) {
        wlist.push(waiter);
    }
    Ok(next_id)
}

fn extract_request_fields(
    vm: &RegVm,
    oid: u32,
) -> (Option<String>, String, Vec<(String, String)>, Vec<u8>) {
    let url = get_obj_str_prop(vm, oid, KEY_REQ_URL);
    let method = get_obj_str_prop(vm, oid, KEY_REQ_METHOD)
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "GET".to_string());
    let headers = vm
        .get_obj_prop_by_name(oid, KEY_REQ_HEADERS)
        .and_then(|w| w.as_obj_id().map(|ho| (w, ho)))
        .map_or_else(Vec::new, |(hw, ho)| {
            let entries = read_kv_entries(vm, ho, KEY_HDR_ENTRIES);
            if entries.is_empty() { read_headers_init(vm, hw) } else { entries }
        });
    let body = vm
        .get_obj_prop_by_name(oid, KEY_REQ_BODY)
        .and_then(|w| w.as_u8a_id())
        .and_then(|uid| vm.u8arrays.get(uid as usize))
        .cloned()
        .unwrap_or_default();
    (url, method, headers, body)
}

pub(crate) fn extract_fetch_request_url(
    vm: &mut RegVm,
    input: JsWord,
    _doc: Option<&mut Document>,
) -> Result<Option<String>, JsTrap> {
    let Some(oid) = input.as_obj_id() else {
        return Ok(None);
    };
    if get_obj_str_prop(vm, oid, KEY_KIND).as_deref() != Some("Request") {
        return Ok(None);
    }
    Ok(get_obj_str_prop(vm, oid, KEY_REQ_URL))
}

pub(crate) fn try_eval_data_url_fetch(
    vm: &mut RegVm,
    raw_url: &str,
) -> Result<Option<JsWord>, JsTrap> {
    let trimmed = raw_url.trim();
    if !trimmed.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
        return Ok(None);
    }
    let rest = trimmed.get(5..).unwrap_or("");
    let without_frag = rest.split('#').next().unwrap_or(rest);
    let Some((meta_raw, data_raw)) = without_frag.split_once(',') else {
        let ew = vm.alloc_str("TypeError: malformed data URL".to_string());
        return Ok(Some(vm.make_rejected_promise(ew)?));
    };
    let meta_trimmed = meta_raw.trim();
    let mut parts: Vec<&str> = if meta_trimmed.is_empty() {
        Vec::new()
    } else {
        meta_trimmed.split(';').map(str::trim).collect()
    };
    let is_base64 = parts
        .last()
        .is_some_and(|last| last.eq_ignore_ascii_case("base64"));
    if is_base64 {
        parts.pop();
    }
    let mime = if parts.is_empty() {
        "text/plain;charset=US-ASCII".to_string()
    } else if parts.first().copied() == Some("") {
        let mut out = String::from("text/plain");
        for p in parts.into_iter().skip(1) {
            if !p.is_empty() {
                out.push(';');
                out.push_str(p);
            }
        }
        out
    } else {
        let joined: Vec<&str> = parts.into_iter().filter(|p| !p.is_empty()).collect();
        if joined.is_empty() { "text/plain;charset=US-ASCII".to_string() } else { joined.join(";") }
    };
    let pct_decoded = match decode_percent_bounded(data_raw, MAX_DATA_URL_BYTES) {
        Ok(b) => b,
        Err(e) => {
            let ew = vm.trap_err_word(&e);
            return Ok(Some(vm.make_rejected_promise(ew)?));
        }
    };
    let body = if is_base64 {
        let s = String::from_utf8_lossy(&pct_decoded);
        match decode_base64_bounded(&s, MAX_DATA_URL_BYTES) {
            Ok(b) => b,
            Err(e) => {
                let ew = vm.trap_err_word(&e);
                return Ok(Some(vm.make_rejected_promise(ew)?));
            }
        }
    } else {
        pct_decoded
    };
    let headers = [("content-type".to_string(), mime)];
    let resp = make_response_obj(vm, trimmed, 200, &headers, body)?;
    Ok(Some(vm.make_resolved_promise(resp)?))
}

pub(crate) fn queue_async_fetch_promise(
    vm: &mut RegVm,
    url: &str,
    input: Option<JsWord>,
    init: Option<JsWord>,
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let (mut method, mut headers, mut body) = match input.and_then(|w| w.as_obj_id()) {
        Some(in_oid) if get_obj_str_prop(vm, in_oid, KEY_KIND).as_deref() == Some("Request") => {
            let (_, m, h, b) = extract_request_fields(vm, in_oid);
            (m, h, b)
        }
        _ => ("GET".to_string(), Vec::new(), Vec::new()),
    };
    if let Some(init_oid) = init.and_then(|w| w.as_obj_id()) {
        if let Some(mw) = vm.get_obj_prop_by_name(init_oid, "method").filter(|&w| !w.is_nullish()) {
            method = vm.format_word(mw).trim().to_ascii_uppercase();
        }
        if let Some(hw) = vm.get_obj_prop_by_name(init_oid, "headers").filter(|&w| !w.is_nullish()) {
            headers = read_headers_init(vm, hw);
        }
        if let Some(bw) = vm.get_obj_prop_by_name(init_oid, "body").filter(|&w| !w.is_nullish()) {
            body = word_to_body_bytes(vm, bw);
        }
    }
    let pid = vm.make_pending_promise()?;
    vm.pin_prom(pid);
    let enq_res = enqueue_fetch_request(vm, url, &method, headers, body, Some(pid), None);
    vm.unpin_prom(pid);
    let _id = enq_res?;
    Ok(JsWord::from_prom_id(pid))
}

pub(crate) fn enqueue_image_fetch_vm(vm: &mut RegVm, url: &str) -> Result<u64, JsTrap> {
    enqueue_fetch_request(vm, url, "GET", Vec::new(), Vec::new(), None, None)
}

pub(crate) fn take_pending_fetches_vm(vm: &mut RegVm) -> Vec<crate::agent_types::PendingFetchReq> {
    let Some(q_aid) = vm.syms.get(KEY_PENDING_FETCH_Q).and_then(|s| vm.globals.get(&s)).and_then(|w| w.as_arr_id()) else {
        return Vec::new();
    };
    let queued = vm.arrays.get_mut(q_aid as usize).map(std::mem::take).unwrap_or_default();
    let mut out = Vec::with_capacity(queued.len());
    for item in queued {
        let Some(oid) = item.as_obj_id() else { continue };
        let id = vm.get_obj_prop_by_name(oid, "id").and_then(|w| w.as_f64()).unwrap_or(0.0) as u64;
        let url = get_obj_str_prop(vm, oid, "url").unwrap_or_default();
        let method = get_obj_str_prop(vm, oid, "method").unwrap_or_else(|| "GET".to_string());
        let mut headers = Vec::new();
        if let Some(h_aid) = vm.get_obj_prop_by_name(oid, "headers").and_then(|w| w.as_arr_id()) {
            if let Some(h_items) = vm.arrays.get(h_aid as usize) {
                let mut i = 0usize;
                while i.saturating_add(1) < h_items.len() {
                    let k = h_items.get(i).map(|&w| vm.format_word(w)).unwrap_or_default();
                    let v = h_items.get(i.saturating_add(1)).map(|&w| vm.format_word(w)).unwrap_or_default();
                    headers.push((k, v));
                    i = i.saturating_add(2);
                }
            }
        }
        let body = vm
            .get_obj_prop_by_name(oid, "body")
            .and_then(|w| w.as_u8a_id())
            .and_then(|uid| vm.u8arrays.get(uid as usize))
            .cloned()
            .unwrap_or_default();
        out.push(crate::agent_types::PendingFetchReq { id, url, method, headers, body });
    }
    out
}

struct ResponseInitSpec<'a> {
    url: &'a str,
    status: u16,
    status_text: String,
    headers: &'a [(String, String)],
    body: Vec<u8>,
    body_word: Option<JsWord>,
    has_body: bool,
}

fn make_body_stream_word(vm: &mut RegVm, body: &[u8]) -> Result<JsWord, JsTrap> {
    let rs = alloc_web_obj(vm, "ReadableStream", "ReadableStream")?;
    let items = if body.is_empty() {
        Vec::new()
    } else {
        vec![alloc_u8a_word(vm, body.to_vec())?]
    };
    let ctrl = init_rs_state(vm, rs, items)?;
    vm.set_own_slot_name(rs, KEY_RS_CLOSED, JsWord::TRUE)?;
    vm.set_own_slot_name(ctrl, "desiredSize", JsWord::from_int(0))?;
    Ok(rs)
}

fn set_response_fields(
    vm: &mut RegVm,
    resp: JsWord,
    spec: ResponseInitSpec<'_>,
) -> Result<JsWord, JsTrap> {
    let headers_w = alloc_web_obj(vm, "Headers", "Headers")?;
    if let Some(h_oid) = headers_w.as_obj_id() {
        write_kv_entries(vm, headers_w, h_oid, KEY_HDR_ENTRIES, spec.headers, true)?;
    }
    let body_w = match spec.body_word {
        Some(w) => w,
        None if spec.has_body => make_body_stream_word(vm, &spec.body)?,
        None => JsWord::NULL,
    };
    let u8a_w = alloc_u8a_word(vm, spec.body)?;
    let kw = vm.alloc_str("Response".to_string());
    let url_w = vm.alloc_str(spec.url.to_string());
    let st_w = vm.alloc_str(spec.status_text);
    for (k, v) in [
        (KEY_KIND, kw),
        ("ok", JsWord::from_bool((200..300).contains(&spec.status))),
        ("status", JsWord::from_int(i32::from(spec.status))),
        ("statusText", st_w),
        ("url", url_w),
        ("headers", headers_w),
        ("body", body_w),
        ("bodyUsed", JsWord::FALSE),
        (KEY_RESP_U8A, u8a_w),
        (KEY_RESP_USED, JsWord::FALSE),
    ] {
        vm.set_own_slot_name(resp, k, v)?;
    }
    Ok(resp)
}

pub(crate) fn make_response_obj(
    vm: &mut RegVm,
    url: &str,
    status: u16,
    headers: &[(String, String)],
    body: Vec<u8>,
) -> Result<JsWord, JsTrap> {
    let resp = alloc_web_obj(vm, "Response", "Response")?;
    let mut hdr_entries = Vec::with_capacity(headers.len());
    for (k, v) in headers {
        push_header_entry(&mut hdr_entries, k, v);
    }
    if hdr_entries.is_empty() {
        let txt_preview = String::from_utf8_lossy(&body[..body.len().min(64)]);
        let trimmed = txt_preview.trim_start();
        let ct = if trimmed.starts_with('{') || trimmed.starts_with('[') {
            "application/json"
        } else {
            "text/plain;charset=UTF-8"
        };
        push_header_entry(&mut hdr_entries, "content-type", ct);
    }
    let status_text = if status == 200 { "OK".to_string() } else { format!("HTTP {status}") };
    let has_body = !matches!(status, 204 | 205 | 304);
    set_response_fields(
        vm,
        resp,
        ResponseInitSpec {
            url,
            status,
            status_text,
            headers: &hdr_entries,
            body,
            body_word: None,
            has_body,
        },
    )
}

pub(super) fn init_response_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let body_arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    let existing_stream = body_arg
        .as_obj_id()
        .filter(|&o| get_obj_str_prop(vm, o, KEY_KIND).as_deref() == Some("ReadableStream"))
        .map(|_| body_arg);
    let has_body = !body_arg.is_nullish();
    let body = if let Some(soid) = existing_stream.and_then(|w| w.as_obj_id()) {
        vm.get_obj_prop_by_name(soid, KEY_RS_QUEUE)
            .and_then(|w| w.as_arr_id())
            .and_then(|aid| vm.arrays.get(aid as usize))
            .map(|arr| arr.iter().flat_map(|&c| word_to_body_bytes(vm, c)).collect())
            .unwrap_or_default()
    } else if has_body {
        word_to_body_bytes(vm, body_arg)
    } else {
        Vec::new()
    };
    let init_oid = args.get(1).and_then(|w| w.as_obj_id());
    let status = init_oid
        .and_then(|o| vm.get_obj_prop_by_name(o, "status"))
        .map_or(200u16, |w| (vm.to_num(w) as i64).clamp_u16_status());
    let status_text = init_oid
        .and_then(|o| vm.get_obj_prop_by_name(o, "statusText"))
        .filter(|&w| !w.is_nullish())
        .map_or_else(|| if status == 200 { "OK".to_string() } else { String::new() }, |w| vm.format_word(w));
    let headers = init_oid
        .and_then(|o| vm.get_obj_prop_by_name(o, "headers"))
        .filter(|&w| !w.is_nullish())
        .map_or_else(Vec::new, |w| read_headers_init(vm, w));
    set_response_fields(
        vm,
        inst,
        ResponseInitSpec {
            url: "",
            status,
            status_text,
            headers: &headers,
            body,
            body_word: existing_stream,
            has_body,
        },
    )
}

trait StatusClampExt {
    fn clamp_u16_status(self) -> u16;
}
impl StatusClampExt for i64 {
    fn clamp_u16_status(self) -> u16 {
        if self < 100 { 200 } else if self > 599 { 599 } else { self as u16 }
    }
}

pub(super) fn consume_body_method(vm: &mut RegVm, recv: JsWord, bytes: Vec<u8>, name: &str) -> Result<JsWord, JsTrap> {
    vm.set_own_slot_name(recv, "bodyUsed", JsWord::TRUE)?;
    vm.set_own_slot_name(recv, KEY_RESP_USED, JsWord::TRUE)?;
    match name {
        "text" => {
            let s = String::from_utf8_lossy(&bytes).into_owned();
            let sw = vm.alloc_str(s);
            vm.make_resolved_promise(sw)
        }
        "json" => {
            let s = String::from_utf8_lossy(&bytes).into_owned();
            match crate::reg_json::json_parse(vm, &s) {
                Ok(val) => vm.make_resolved_promise(val),
                Err(e) => {
                    let ew = vm.trap_err_word(&e);
                    vm.make_rejected_promise(ew)
                }
            }
        }
        "bytes" => {
            let u8w = alloc_u8a_word(vm, bytes)?;
            vm.make_resolved_promise(u8w)
        }
        "arrayBuffer" | "blob" => {
            let ab = alloc_web_obj(vm, "ArrayBuffer", "ArrayBuffer")?;
            let bl = bytes.len() as i32;
            let u8w = alloc_u8a_word(vm, bytes)?;
            vm.set_own_slot_name(ab, "byteLength", JsWord::from_int(bl))?;
            vm.set_own_slot_name(ab, KEY_TA_ARR, u8w)?;
            vm.make_resolved_promise(ab)
        }
        _ => Err(JsTrap::TypeError(format!("unknown body method {name}"))),
    }
}

fn consume_body_or_stream_err(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    bytes: Vec<u8>,
    name: &str,
) -> Result<JsWord, JsTrap> {
    if let Some(reason) = vm
        .get_obj_prop_by_name(oid, "body")
        .and_then(|w| w.as_obj_id())
        .filter(|&soid| vm.get_obj_prop_by_name(soid, KEY_RS_ERRORED) == Some(JsWord::TRUE))
        .map(|soid| {
            vm.get_obj_prop_by_name(soid, KEY_RS_ERR_VAL)
                .unwrap_or(JsWord::UNDEFINED)
        })
    {
        vm.set_own_slot_name(recv, "bodyUsed", JsWord::TRUE)?;
        vm.set_own_slot_name(recv, KEY_RESP_USED, JsWord::TRUE)?;
        return vm.make_rejected_promise(reason);
    }
    consume_body_method(vm, recv, bytes, name)
}

pub(super) fn call_response_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let bytes = vm
        .get_obj_prop_by_name(oid, KEY_RESP_U8A)
        .and_then(|w| w.as_u8a_id())
        .and_then(|uid| vm.u8arrays.get(uid as usize))
        .cloned()
        .unwrap_or_default();
    match name {
        "clone" => {
            let status = vm.get_obj_prop_by_name(oid, "status").map_or(200, |w| vm.to_num(w) as u16);
            let status_text = get_obj_str_prop(vm, oid, "statusText")
                .unwrap_or_else(|| if status == 200 { "OK".to_string() } else { String::new() });
            let url = get_obj_str_prop(vm, oid, "url").unwrap_or_default();
            let headers = vm
                .get_obj_prop_by_name(oid, "headers")
                .and_then(|w| w.as_obj_id())
                .map_or_else(Vec::new, |h| read_kv_entries(vm, h, KEY_HDR_ENTRIES));
            let has_body = vm.get_obj_prop_by_name(oid, "body").is_some_and(|w| !w.is_nullish());
            let cloned = alloc_web_obj(vm, "Response", "Response")?;
            set_response_fields(
                vm,
                cloned,
                ResponseInitSpec {
                    url: &url,
                    status,
                    status_text,
                    headers: &headers,
                    body: bytes,
                    body_word: None,
                    has_body,
                },
            )
        }
        "text" | "json" | "arrayBuffer" | "bytes" | "blob" => {
            consume_body_or_stream_err(vm, recv, oid, bytes, name)
        }
        _ => Err(JsTrap::TypeError(format!("unknown Response.{name}"))),
    }
}

fn resolve_request_signal(
    vm: &mut RegVm,
    input: JsWord,
    init_opt: Option<JsWord>,
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let base_sig = input
        .as_obj_id()
        .filter(|&o| get_obj_str_prop(vm, o, KEY_KIND).as_deref() == Some("Request"))
        .and_then(|o| {
            vm.get_obj_prop_by_name(o, KEY_REQ_SIGNAL)
                .or_else(|| vm.get_obj_prop_by_name(o, "signal"))
        })
        .filter(|&w| !w.is_nullish());
    let init_sig = match init_opt.filter(|w| w.as_obj_id().is_some()) {
        Some(iw) => Some(vm.get_prop_by_name_val(iw, "signal", doc.as_deref_mut())?),
        None => None,
    };
    let chosen = match init_sig {
        Some(w) if w == JsWord::NULL => None,
        Some(w) if w == JsWord::UNDEFINED => base_sig,
        Some(w) => Some(w),
        None => base_sig,
    };
    let Some(sig_w) = chosen else {
        return create_abort_signal(vm);
    };
    let Some(soid) = sig_w.as_obj_id() else {
        return Err(JsTrap::TypeError(
            "RequestInit.signal must be an AbortSignal".to_string(),
        ));
    };
    if get_obj_str_prop(vm, soid, KEY_KIND).as_deref() == Some("AbortSignal") {
        return follow_abort_signal(vm, sig_w);
    }
    if vm.get_obj_prop_by_name(soid, "aborted").is_some()
        || vm.get_obj_prop_by_name(soid, "addEventListener").is_some()
    {
        return Ok(sig_w);
    }
    Err(JsTrap::TypeError(
        "RequestInit.signal must be an AbortSignal".to_string(),
    ))
}

pub(super) fn init_request_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let input = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    let init_w = args.get(1).copied();
    let init_oid = init_w.and_then(|w| w.as_obj_id());
    let (raw_url, base_method, base_headers, base_body) = if let Some(in_oid) = input.as_obj_id() {
        if get_obj_str_prop(vm, in_oid, KEY_KIND).as_deref() == Some("Request") {
            let (u, m, h, b) = extract_request_fields(vm, in_oid);
            let url_s = match u {
                Some(s) => s,
                None => vm.to_string_word(input, doc.as_deref_mut())?,
            };
            (url_s, m, h, b)
        } else {
            (vm.to_string_word(input, doc.as_deref_mut())?, "GET".to_string(), Vec::new(), Vec::new())
        }
    } else {
        (vm.to_string_word(input, doc.as_deref_mut())?, "GET".to_string(), Vec::new(), Vec::new())
    };
    let resolved = resolve_page_url(&vm.page_url, &raw_url);
    let method = init_oid
        .and_then(|o| vm.get_obj_prop_by_name(o, "method"))
        .filter(|&w| !w.is_nullish())
        .map_or(base_method, |w| vm.format_word(w).to_ascii_uppercase());
    let headers = init_oid
        .and_then(|o| vm.get_obj_prop_by_name(o, "headers"))
        .filter(|&w| !w.is_nullish())
        .map_or(base_headers, |w| read_headers_init(vm, w));
    let body = init_oid
        .and_then(|o| vm.get_obj_prop_by_name(o, "body"))
        .filter(|&w| !w.is_nullish())
        .map_or(base_body, |w| word_to_body_bytes(vm, w));
    let signal = resolve_request_signal(vm, input, init_w, doc)?;
    let headers_w = alloc_web_obj(vm, "Headers", "Headers")?;
    if let Some(h_oid) = headers_w.as_obj_id() {
        write_kv_entries(vm, headers_w, h_oid, KEY_HDR_ENTRIES, &headers, true)?;
    }
    let kw = vm.alloc_str("Request".to_string());
    let uw = vm.alloc_str(resolved);
    let mw = vm.alloc_str(method);
    let req_body_w = if body.is_empty() { JsWord::NULL } else { make_body_stream_word(vm, &body)? };
    let u8w = alloc_u8a_word(vm, body)?;
    for (k, v) in [
        (KEY_KIND, kw),
        (KEY_REQ_URL, uw),
        (KEY_REQ_METHOD, mw),
        (KEY_REQ_HEADERS, headers_w),
        (KEY_REQ_BODY, u8w),
        (KEY_REQ_SIGNAL, signal),
        ("url", uw),
        ("method", mw),
        ("headers", headers_w),
        ("signal", signal),
        ("body", req_body_w),
        ("bodyUsed", JsWord::FALSE),
        (KEY_RESP_U8A, u8w),
        (KEY_RESP_USED, JsWord::FALSE),
    ] {
        vm.set_own_slot_name(inst, k, v)?;
    }
    Ok(inst)
}

pub(super) fn call_request_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let (_, _, _, bytes) = extract_request_fields(vm, oid);
    match name {
        "clone" => {
            let cloned = alloc_web_obj(vm, "Request", "Request")?;
            let (url_opt, method, headers, body_bytes) = extract_request_fields(vm, oid);
            let url = url_opt.unwrap_or_default();
            let orig_sig = vm
                .get_obj_prop_by_name(oid, KEY_REQ_SIGNAL)
                .or_else(|| vm.get_obj_prop_by_name(oid, "signal"))
                .filter(|&w| !w.is_nullish());
            let cloned_sig = match orig_sig {
                Some(sw)
                    if sw
                        .as_obj_id()
                        .and_then(|so| get_obj_str_prop(vm, so, KEY_KIND))
                        .as_deref()
                        == Some("AbortSignal") =>
                {
                    follow_abort_signal(vm, sw)?
                }
                Some(sw) => sw,
                None => create_abort_signal(vm)?,
            };
            let headers_w = alloc_web_obj(vm, "Headers", "Headers")?;
            if let Some(h_oid) = headers_w.as_obj_id() {
                write_kv_entries(vm, headers_w, h_oid, KEY_HDR_ENTRIES, &headers, true)?;
            }
            let uw = vm.alloc_str(url);
            let mw = vm.alloc_str(method);
            let has_body = vm.get_obj_prop_by_name(oid, "body").is_some_and(|w| !w.is_nullish());
            let req_body_w = if has_body { make_body_stream_word(vm, &body_bytes)? } else { JsWord::NULL };
            let u8w = alloc_u8a_word(vm, body_bytes)?;
            for (k, v) in [
                (KEY_REQ_URL, uw),
                (KEY_REQ_METHOD, mw),
                (KEY_REQ_HEADERS, headers_w),
                (KEY_REQ_BODY, u8w),
                (KEY_REQ_SIGNAL, cloned_sig),
                ("url", uw),
                ("method", mw),
                ("headers", headers_w),
                ("signal", cloned_sig),
                ("body", req_body_w),
                ("bodyUsed", JsWord::FALSE),
                (KEY_RESP_U8A, u8w),
                (KEY_RESP_USED, JsWord::FALSE),
            ] {
                vm.set_own_slot_name(cloned, k, v)?;
            }
            Ok(cloned)
        }
        "text" | "json" | "arrayBuffer" | "bytes" | "blob" => {
            consume_body_or_stream_err(vm, recv, oid, bytes, name)
        }
        _ => Err(JsTrap::TypeError(format!("unknown Request.{name}"))),
    }
}


pub(crate) fn resolve_fetch_vm(
    vm: &mut RegVm,
    id: u64,
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let Some(w_aid) = vm.syms.get(KEY_FETCH_WAITERS).and_then(|s| vm.globals.get(&s)).and_then(|w| w.as_arr_id()) else {
        return Ok(());
    };
    let waiters_snap = vm.arrays.get(w_aid as usize).cloned().unwrap_or_default();
    let mut found: Option<(usize, String, Option<u32>, Option<JsWord>)> = None;
    for (i, w) in waiters_snap.into_iter().enumerate() {
        if let Some(oid) = w.as_obj_id() {
            let wid = vm.get_obj_prop_by_name(oid, "id").and_then(|v| v.as_f64()).unwrap_or(0.0) as u64;
            if wid == id {
                let url = get_obj_str_prop(vm, oid, "url").unwrap_or_default();
                let prom = vm.get_obj_prop_by_name(oid, "prom").and_then(|v| v.as_prom_id());
                let xhr = vm.get_obj_prop_by_name(oid, "xhr").filter(|&v| v != JsWord::UNDEFINED);
                found = Some((i, url, prom, xhr));
                break;
            }
        }
    }
    let Some((idx, url, prom_opt, xhr_opt)) = found else {
        return Ok(());
    };
    if let Some(xhr) = xhr_opt {
        vm.pin_word(xhr);
    }
    if let Some(wlist) = vm.arrays.get_mut(w_aid as usize) {
        if idx < wlist.len() {
            wlist.remove(idx);
        }
    }
    let out = (|| -> Result<(), JsTrap> {
        if let Some(pid) = prom_opt {
            vm.pin_prom(pid);
            let settle_res = if status == 0 {
                let ew = vm.alloc_str(format!("TypeError: network error fetching {url}"));
                vm.settle_promise(pid, true, ew)
            } else {
                make_response_obj(vm, &url, status, &headers, body.clone())
                    .and_then(|resp| vm.settle_promise(pid, false, resp))
            };
            vm.unpin_prom(pid);
            settle_res?;
        }
        if let Some(xhr) = xhr_opt {
            if let Some(oid) = xhr.as_obj_id() {
                let hdr_w = alloc_web_obj(vm, "Headers", "Headers")?;
                if let Some(h_oid) = hdr_w.as_obj_id() {
                    let mut norm = Vec::with_capacity(headers.len());
                    for (k, v) in &headers {
                        push_header_entry(&mut norm, k, v);
                    }
                    write_kv_entries(vm, hdr_w, h_oid, KEY_HDR_ENTRIES, &norm, true)?;
                }
                vm.set_own_slot_name(xhr, KEY_XHR_RESP_HEADERS, hdr_w)?;
                if status == 0 {
                    let empty = vm.alloc_str(String::new());
                    let ew = vm.alloc_str("NetworkError".to_string());
                    vm.set_own_slot_name(xhr, "status", JsWord::from_int(0))?;
                    vm.set_own_slot_name(xhr, "statusText", ew)?;
                    vm.set_own_slot_name(xhr, "responseText", empty)?;
                    vm.set_own_slot_name(xhr, "response", empty)?;
                    vm.set_own_slot_name(xhr, "readyState", JsWord::from_int(4))?;
                    fire_xhr_handler(vm, xhr, oid, "onreadystatechange", "readystatechange", doc.as_deref_mut())?;
                    fire_xhr_handler(vm, xhr, oid, "onerror", "error", doc)?;
                } else {
                    let text = String::from_utf8_lossy(&body).into_owned();
                    let tw = vm.alloc_str(text);
                    let resp_ty = get_obj_str_prop(vm, oid, "responseType").unwrap_or_default();
                    let resp_val = if resp_ty == "arraybuffer" {
                        let ab = alloc_web_obj(vm, "ArrayBuffer", "ArrayBuffer")?;
                        let bl = body.len() as i32;
                        let u8w = alloc_u8a_word(vm, body)?;
                        vm.set_own_slot_name(ab, "byteLength", JsWord::from_int(bl))?;
                        vm.set_own_slot_name(ab, KEY_TA_ARR, u8w)?;
                        ab
                    } else {
                        tw
                    };
                    let st_txt = vm.alloc_str(if status == 200 { "OK".to_string() } else { format!("HTTP {status}") });
                    let url_w = vm.alloc_str(url);
                    vm.set_own_slot_name(xhr, "status", JsWord::from_int(i32::from(status)))?;
                    vm.set_own_slot_name(xhr, "statusText", st_txt)?;
                    vm.set_own_slot_name(xhr, "responseText", tw)?;
                    vm.set_own_slot_name(xhr, "response", resp_val)?;
                    vm.set_own_slot_name(xhr, "responseURL", url_w)?;
                    vm.set_own_slot_name(xhr, "readyState", JsWord::from_int(4))?;
                    fire_xhr_handler(vm, xhr, oid, "onreadystatechange", "readystatechange", doc.as_deref_mut())?;
                    fire_xhr_handler(vm, xhr, oid, "onload", "load", doc)?;
                }
            }
        }
        Ok(())
    })();
    if let Some(xhr) = xhr_opt {
        vm.unpin_word(xhr);
    }
    out
}

