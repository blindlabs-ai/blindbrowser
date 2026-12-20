//! WHATWG `WritableStream`, `TransformStream`, `TextEncoderStream`, `TextDecoderStream`,
//! and `ReadableStream.prototype.pipeThrough` / `pipeTo` with real UTF-8 streaming.

use crate::constants::vm_sentinels::HOOK_ILLEGAL_CTOR;
use crate::constants::webapi::{
    CLS_DECOMPRESSION_STREAM, CLS_TEXT_DEC_STREAM, CLS_TEXT_ENC_STREAM, CLS_TRANSFORM_STREAM,
    CLS_WRITABLE_STREAM, KEY_KIND, KEY_RS_CLOSED, KEY_RS_ERRORED, KEY_RS_ERR_VAL, KEY_RS_QUEUE,
    KEY_TA_ARR, KEY_TA_LEN, KEY_TA_OFFSET, METHODS_WRITABLE_STREAM,
};
use super::webapi_compress::{
    decompress_stream_bytes, parse_decompress_format, MAX_COMPRESS_IN_BYTES,
};
use super::webapi_custom_elements::is_callable_word;
use super::webapi_events::{alloc_web_obj, get_obj_str_prop};
use super::webapi_fetch::alloc_u8a_word;
use super::webapi_platform::set_obj_props;
use super::webapi_readable_stream::{
    call_readable_stream_method, close_rs_stream, deliver_rs_chunk, error_rs_stream,
    init_rs_state, KEY_RS_PIPE_DEST, KEY_RS_PIPE_PREVENT_CLOSE, KEY_RS_PIPE_PROM,
};
use super::webapi_registry::WebApiCtorDesc;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

const KEY_WS_SINK: &str = "\x01ws_sink";
const KEY_WS_CHUNKS: &str = "\x01ws_chunks";
const KEY_WS_CLOSED: &str = "\x01ws_closed";
const KEY_WS_ERRORED: &str = "\x01ws_errored";
const KEY_WS_ERR_VAL: &str = "\x01ws_err_val";
const KEY_WS_STREAM: &str = "\x01ws_stream";
const KEY_WS_TF: &str = "\x01ws_tf";
const KEY_TF_READABLE: &str = "\x01tf_readable";
const KEY_TF_CTRL: &str = "\x01tf_ctrl";
const KEY_TF_XFORMER: &str = "\x01tf_xformer";
const KEY_TF_MODE: &str = "\x01tf_mode";
const KEY_TD_BUF: &str = "\x01td_buf";
const KEY_TD_BOM_SEEN: &str = "\x01td_bom_seen";
const KEY_DS_FMT: &str = "\x01ds_fmt";
const KEY_DS_BUF: &str = "\x01ds_buf";

fn extract_chunk_bytes(vm: &RegVm, chunk: JsWord) -> Result<Vec<u8>, JsTrap> {
    if let Some(uid) = chunk.as_u8a_id() {
        return Ok(vm.u8arrays.get(uid as usize).cloned().unwrap_or_default());
    }
    if let Some(oid) = chunk.as_obj_id() {
        if let Some(uid) = vm.get_obj_prop_by_name(oid, KEY_TA_ARR).and_then(|w| w.as_u8a_id()) {
            let off = vm
                .get_obj_prop_by_name(oid, KEY_TA_OFFSET)
                .and_then(|w| w.as_int())
                .unwrap_or(0)
                .max(0) as usize;
            let raw_len = vm.u8arrays.get(uid as usize).map_or(0, Vec::len);
            let len = vm
                .get_obj_prop_by_name(oid, KEY_TA_LEN)
                .and_then(|w| w.as_int())
                .map_or_else(|| raw_len.saturating_sub(off), |n| n.max(0) as usize);
            let slice = vm
                .u8arrays
                .get(uid as usize)
                .and_then(|v| v.get(off..off.saturating_add(len).min(v.len())))
                .unwrap_or(&[]);
            return Ok(slice.to_vec());
        }
    }
    if let Some(aid) = chunk.as_arr_id() {
        let out = vm
            .arrays
            .get(aid as usize)
            .map(|a| a.iter().map(|&w| (vm.to_num(w) as i32 & 0xFF) as u8).collect())
            .unwrap_or_default();
        return Ok(out);
    }
    Err(JsTrap::TypeError(
        "stream chunk must be a BufferSource".to_string(),
    ))
}

fn fail_readable_type_error(
    vm: &mut RegVm,
    readable: JsWord,
    msg: String,
) -> Result<(), JsTrap> {
    let err_w = vm.alloc_str(msg.clone());
    mark_readable_errored(vm, readable, err_w)?;
    Err(JsTrap::TypeError(msg))
}

fn push_to_readable(vm: &mut RegVm, readable_w: JsWord, chunk: JsWord) {
    if let Some(roid) = readable_w.as_obj_id() {
        let _ = deliver_rs_chunk(vm, roid, chunk, None);
    }
}

fn mark_readable_closed(vm: &mut RegVm, readable_w: JsWord) -> Result<(), JsTrap> {
    if let Some(roid) = readable_w.as_obj_id() {
        close_rs_stream(vm, readable_w, roid, None)?;
    }
    Ok(())
}

fn mark_readable_errored(
    vm: &mut RegVm,
    readable_w: JsWord,
    reason: JsWord,
) -> Result<(), JsTrap> {
    if let Some(roid) = readable_w.as_obj_id() {
        error_rs_stream(vm, readable_w, roid, reason, None)?;
    }
    Ok(())
}

fn init_ws_state(
    vm: &mut RegVm,
    inst: JsWord,
    sink: JsWord,
    tf_owner: Option<JsWord>,
) -> Result<JsWord, JsTrap> {
    let kw = vm.alloc_str("WritableStream".to_string());
    let chunks = vm.alloc_arr(Vec::new())?;
    set_obj_props(
        vm,
        inst,
        &[
            (KEY_KIND, kw),
            (KEY_WS_SINK, sink),
            (KEY_WS_CHUNKS, chunks),
            (KEY_WS_CLOSED, JsWord::FALSE),
            (KEY_WS_ERRORED, JsWord::FALSE),
            (KEY_WS_ERR_VAL, JsWord::UNDEFINED),
            ("locked", JsWord::FALSE),
            (KEY_WS_TF, tf_owner.unwrap_or(JsWord::UNDEFINED)),
        ],
    )
}

pub(super) fn init_writable_stream(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let sink = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    init_ws_state(vm, inst, sink, None)?;
    if let Some(soid) = sink.as_obj_id() {
        if let Some(start_fn) = vm.get_obj_prop_by_name(soid, "start") {
            if is_callable_word(start_fn) {
                let ctrl = vm.alloc_obj(None)?;
                let _ = vm.call_word(start_fn, sink, &[ctrl], doc.as_deref_mut())?;
            }
        }
    }
    Ok(inst)
}

fn make_tf_pair(
    vm: &mut RegVm,
    tf_inst: JsWord,
    mode: &str,
    xformer: JsWord,
) -> Result<(JsWord, JsWord, JsWord), JsTrap> {
    let readable = alloc_web_obj(vm, "ReadableStream", "ReadableStream")?;
    let _ = init_rs_state(vm, readable, Vec::new())?;
    let writable = alloc_web_obj(vm, "WritableStream", "WritableStream")?;
    let _ = init_ws_state(vm, writable, JsWord::UNDEFINED, Some(tf_inst))?;
    let ctrl = alloc_web_obj(
        vm,
        "TransformStreamDefaultController",
        "TransformStreamDefaultController",
    )?;
    set_obj_props(
        vm,
        ctrl,
        &[
            (KEY_TF_READABLE, readable),
            ("desiredSize", JsWord::from_int(1)),
        ],
    )?;
    let mode_w = vm.alloc_str(mode.to_string());
    set_obj_props(
        vm,
        tf_inst,
        &[
            ("readable", readable),
            ("writable", writable),
            (KEY_TF_CTRL, ctrl),
            (KEY_TF_XFORMER, xformer),
            (KEY_TF_MODE, mode_w),
        ],
    )?;
    Ok((readable, writable, ctrl))
}

pub(super) fn init_transform_stream(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let xformer = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    let kw = vm.alloc_str("TransformStream".to_string());
    vm.set_own_slot_name(inst, KEY_KIND, kw)?;
    let (_, _, ctrl) = make_tf_pair(vm, inst, "js", xformer)?;
    if let Some(xoid) = xformer.as_obj_id() {
        if let Some(start_fn) = vm.get_obj_prop_by_name(xoid, "start") {
            if is_callable_word(start_fn) {
                let _ = vm.call_word(start_fn, xformer, &[ctrl], doc.as_deref_mut())?;
            }
        }
    }
    Ok(inst)
}

pub(super) fn init_text_enc_stream(
    vm: &mut RegVm,
    inst: JsWord,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let kw = vm.alloc_str("TextEncoderStream".to_string());
    let enc_w = vm.alloc_str("utf-8".to_string());
    set_obj_props(vm, inst, &[(KEY_KIND, kw), ("encoding", enc_w)])?;
    let _ = make_tf_pair(vm, inst, "encode", JsWord::UNDEFINED)?;
    Ok(inst)
}

pub(super) fn init_text_dec_stream(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let raw_label = match args.first().copied().filter(|&w| w != JsWord::UNDEFINED) {
        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?.trim().to_ascii_lowercase(),
        None => "utf-8".to_string(),
    };
    let encoding = match raw_label.as_str() {
        "utf-8" | "utf8" | "unicode-1-1-utf-8" => "utf-8",
        "ascii" | "us-ascii" | "latin1" | "iso-8859-1" | "windows-1252" => "windows-1252",
        _ => {
            return Err(JsTrap::TypeError(format!(
                "unsupported TextDecoderStream encoding: {raw_label}"
            )))
        }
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
    let kw = vm.alloc_str("TextDecoderStream".to_string());
    let enc_w = vm.alloc_str(encoding.to_string());
    let buf_w = alloc_u8a_word(vm, Vec::new())?;
    set_obj_props(
        vm,
        inst,
        &[
            (KEY_KIND, kw),
            ("encoding", enc_w),
            ("fatal", JsWord::from_bool(fatal)),
            ("ignoreBOM", JsWord::from_bool(ignore_bom)),
            (KEY_TD_BUF, buf_w),
            (KEY_TD_BOM_SEEN, JsWord::FALSE),
        ],
    )?;
    let _ = make_tf_pair(vm, inst, "decode", JsWord::UNDEFINED)?;
    Ok(inst)
}

pub(super) fn init_decompression_stream(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let raw_fmt = match args.first().copied().filter(|&w| w != JsWord::UNDEFINED) {
        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
        None => {
            return Err(JsTrap::TypeError(
                "DecompressionStream requires a format argument".to_string(),
            ))
        }
    };
    let Some(fmt) = parse_decompress_format(&raw_fmt) else {
        return Err(JsTrap::TypeError(format!(
            "Unsupported decompression format: {raw_fmt}"
        )));
    };
    let kw = vm.alloc_str("DecompressionStream".to_string());
    let fmt_w = vm.alloc_str(fmt.to_string());
    let buf_w = alloc_u8a_word(vm, Vec::new())?;
    set_obj_props(
        vm,
        inst,
        &[(KEY_KIND, kw), (KEY_DS_FMT, fmt_w), (KEY_DS_BUF, buf_w)],
    )?;
    let _ = make_tf_pair(vm, inst, "decompress", JsWord::UNDEFINED)?;
    Ok(inst)
}

fn utf8_complete_prefix_len(bytes: &[u8]) -> usize {
    let n = bytes.len();
    if n == 0 {
        return 0;
    }
    let mut i = n;
    let floor = n.saturating_sub(4);
    while i > floor {
        i -= 1;
        let b = bytes[i];
        if b < 0x80 {
            return n;
        }
        if (b & 0xC0) != 0x80 {
            let expected = if (b & 0xE0) == 0xC0 {
                2
            } else if (b & 0xF0) == 0xE0 {
                3
            } else if (b & 0xF8) == 0xF0 {
                4
            } else {
                return n;
            };
            return if n - i < expected { i } else { n };
        }
    }
    n
}

fn decode_stream_bytes(
    vm: &mut RegVm,
    toid: u32,
    incoming: &[u8],
    flush: bool,
) -> Result<String, JsTrap> {
    let encoding = get_obj_str_prop(vm, toid, "encoding").unwrap_or_else(|| "utf-8".to_string());
    if encoding != "utf-8" {
        return Ok(incoming.iter().copied().map(char::from).collect());
    }
    let fatal = vm.get_obj_prop_by_name(toid, "fatal") == Some(JsWord::TRUE);
    let ignore_bom = vm.get_obj_prop_by_name(toid, "ignoreBOM") == Some(JsWord::TRUE);
    let bom_seen = vm.get_obj_prop_by_name(toid, KEY_TD_BOM_SEEN) == Some(JsWord::TRUE);
    let buf_uid = vm
        .get_obj_prop_by_name(toid, KEY_TD_BUF)
        .and_then(|w| w.as_u8a_id());
    let mut combined = buf_uid
        .and_then(|id| vm.u8arrays.get(id as usize).cloned())
        .unwrap_or_default();
    combined.extend_from_slice(incoming);
    let mut start = 0usize;
    if !bom_seen {
        if !ignore_bom && combined.starts_with(&[0xEF, 0xBB, 0xBF]) {
            start = 3;
            vm.set_own_slot_name(JsWord::from_obj_id(toid), KEY_TD_BOM_SEEN, JsWord::TRUE)?;
        } else if combined.len() >= 3 || (flush && !combined.is_empty()) {
            vm.set_own_slot_name(JsWord::from_obj_id(toid), KEY_TD_BOM_SEEN, JsWord::TRUE)?;
        }
    }
    let active = &combined[start..];
    let split = if flush { active.len() } else { utf8_complete_prefix_len(active) };
    let (ready, rest) = active.split_at(split);
    if let Some(id) = buf_uid {
        if let Some(slot) = vm.u8arrays.get_mut(id as usize) {
            *slot = rest.to_vec();
        }
    }
    if ready.is_empty() {
        return Ok(String::new());
    }
    if fatal {
        String::from_utf8(ready.to_vec())
            .map_err(|_| JsTrap::TypeError("invalid UTF-8 byte sequence".to_string()))
    } else {
        Ok(String::from_utf8_lossy(ready).into_owned())
    }
}

fn transform_push_chunk(
    vm: &mut RegVm,
    tf_w: JsWord,
    chunk: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let Some(toid) = tf_w.as_obj_id() else {
        return Ok(());
    };
    let readable = vm.get_obj_prop_by_name(toid, "readable").unwrap_or(JsWord::UNDEFINED);
    let mode = get_obj_str_prop(vm, toid, KEY_TF_MODE).unwrap_or_else(|| "js".to_string());
    match mode.as_str() {
        "encode" => {
            if chunk == JsWord::UNDEFINED {
                return Ok(());
            }
            let text = vm.to_string_word(chunk, doc.as_deref_mut())?;
            if !text.is_empty() {
                let u8w = alloc_u8a_word(vm, text.into_bytes())?;
                push_to_readable(vm, readable, u8w);
            }
            Ok(())
        }
        "decode" => {
            let raw = extract_chunk_bytes(vm, chunk)?;
            match decode_stream_bytes(vm, toid, &raw, false) {
                Ok(out) => {
                    if !out.is_empty() {
                        let sw = vm.alloc_str(out);
                        push_to_readable(vm, readable, sw);
                    }
                    Ok(())
                }
                Err(JsTrap::TypeError(msg)) => fail_readable_type_error(vm, readable, msg),
                Err(e) => Err(e),
            }
        }
        "decompress" => {
            let raw = extract_chunk_bytes(vm, chunk)?;
            let Some(buf_uid) = vm
                .get_obj_prop_by_name(toid, KEY_DS_BUF)
                .and_then(|w| w.as_u8a_id())
            else {
                return fail_readable_type_error(
                    vm,
                    readable,
                    "DecompressionStream buffer missing".to_string(),
                );
            };
            let cur_len = vm.u8arrays.get(buf_uid as usize).map_or(0, Vec::len);
            if cur_len
                .checked_add(raw.len())
                .is_none_or(|n| n > MAX_COMPRESS_IN_BYTES)
            {
                return fail_readable_type_error(
                    vm,
                    readable,
                    "decompression input exceeds size limit".to_string(),
                );
            }
            if let Some(slot) = vm.u8arrays.get_mut(buf_uid as usize) {
                slot.extend_from_slice(&raw);
            }
            Ok(())
        }
        _ => {
            let xformer = vm
                .get_obj_prop_by_name(toid, KEY_TF_XFORMER)
                .unwrap_or(JsWord::UNDEFINED);
            let ctrl = vm.get_obj_prop_by_name(toid, KEY_TF_CTRL).unwrap_or(JsWord::UNDEFINED);
            if let Some(xoid) = xformer.as_obj_id() {
                if let Some(tf_fn) = vm.get_obj_prop_by_name(xoid, "transform") {
                    if is_callable_word(tf_fn) {
                        let _ = vm.call_word(tf_fn, xformer, &[chunk, ctrl], doc)?;
                        return Ok(());
                    }
                }
            }
            push_to_readable(vm, readable, chunk);
            Ok(())
        }
    }
}

fn transform_flush_close(
    vm: &mut RegVm,
    tf_w: JsWord,
    doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let Some(toid) = tf_w.as_obj_id() else {
        return Ok(());
    };
    let readable = vm.get_obj_prop_by_name(toid, "readable").unwrap_or(JsWord::UNDEFINED);
    let mode = get_obj_str_prop(vm, toid, KEY_TF_MODE).unwrap_or_else(|| "js".to_string());
    if mode == "decode" {
        match decode_stream_bytes(vm, toid, &[], true) {
            Ok(tail) => {
                if !tail.is_empty() {
                    let sw = vm.alloc_str(tail);
                    push_to_readable(vm, readable, sw);
                }
            }
            Err(JsTrap::TypeError(msg)) => return fail_readable_type_error(vm, readable, msg),
            Err(e) => return Err(e),
        }
    } else if mode == "decompress" {
        let fmt = get_obj_str_prop(vm, toid, KEY_DS_FMT).unwrap_or_default();
        let input = vm
            .get_obj_prop_by_name(toid, KEY_DS_BUF)
            .and_then(|w| w.as_u8a_id())
            .and_then(|uid| vm.u8arrays.get_mut(uid as usize).map(std::mem::take))
            .unwrap_or_default();
        match decompress_stream_bytes(&fmt, &input) {
            Ok(out) => {
                if !out.is_empty() {
                    let u8w = alloc_u8a_word(vm, out)?;
                    push_to_readable(vm, readable, u8w);
                }
            }
            Err(msg) => return fail_readable_type_error(vm, readable, msg.to_string()),
        }
    } else if mode == "js" {
        let xformer = vm.get_obj_prop_by_name(toid, KEY_TF_XFORMER).unwrap_or(JsWord::UNDEFINED);
        let ctrl = vm.get_obj_prop_by_name(toid, KEY_TF_CTRL).unwrap_or(JsWord::UNDEFINED);
        if let Some(xoid) = xformer.as_obj_id() {
            if let Some(flush_fn) = vm.get_obj_prop_by_name(xoid, "flush") {
                if is_callable_word(flush_fn) {
                    let _ = vm.call_word(flush_fn, xformer, &[ctrl], doc)?;
                }
            }
        }
    }
    mark_readable_closed(vm, readable)
}

pub(super) fn write_chunk_to_ws(
    vm: &mut RegVm,
    ws_w: JsWord,
    chunk: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let Some(woid) = ws_w.as_obj_id() else {
        return Err(JsTrap::TypeError("invalid WritableStream".to_string()));
    };
    if vm.get_obj_prop_by_name(woid, KEY_WS_ERRORED) == Some(JsWord::TRUE) {
        return Err(JsTrap::TypeError("WritableStream is errored".to_string()));
    }
    if vm.get_obj_prop_by_name(woid, KEY_WS_CLOSED) == Some(JsWord::TRUE) {
        return Err(JsTrap::TypeError("WritableStream is closed".to_string()));
    }
    let tf_w = vm.get_obj_prop_by_name(woid, KEY_WS_TF).unwrap_or(JsWord::UNDEFINED);
    if tf_w.as_obj_id().is_some() {
        return transform_push_chunk(vm, tf_w, chunk, doc);
    }
    if let Some(aid) = vm.get_obj_prop_by_name(woid, KEY_WS_CHUNKS).and_then(|w| w.as_arr_id()) {
        if let Some(arr) = vm.arrays.get_mut(aid as usize) {
            arr.push(chunk);
        }
    }
    let sink = vm.get_obj_prop_by_name(woid, KEY_WS_SINK).unwrap_or(JsWord::UNDEFINED);
    if let Some(soid) = sink.as_obj_id() {
        if let Some(write_fn) = vm.get_obj_prop_by_name(soid, "write") {
            if is_callable_word(write_fn) {
                let ctrl = vm.alloc_obj(None)?;
                let _ = vm.call_word(write_fn, sink, &[chunk, ctrl], doc.as_deref_mut())?;
            }
        }
    }
    Ok(())
}

pub(super) fn close_ws(
    vm: &mut RegVm,
    ws_w: JsWord,
    doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let Some(woid) = ws_w.as_obj_id() else {
        return Ok(());
    };
    if vm.get_obj_prop_by_name(woid, KEY_WS_CLOSED) == Some(JsWord::TRUE) {
        return Ok(());
    }
    vm.set_own_slot_name(ws_w, KEY_WS_CLOSED, JsWord::TRUE)?;
    let tf_w = vm.get_obj_prop_by_name(woid, KEY_WS_TF).unwrap_or(JsWord::UNDEFINED);
    if tf_w.as_obj_id().is_some() {
        return transform_flush_close(vm, tf_w, doc);
    }
    let sink = vm.get_obj_prop_by_name(woid, KEY_WS_SINK).unwrap_or(JsWord::UNDEFINED);
    if let Some(soid) = sink.as_obj_id() {
        if let Some(close_fn) = vm.get_obj_prop_by_name(soid, "close") {
            if is_callable_word(close_fn) {
                let _ = vm.call_word(close_fn, sink, &[], doc)?;
            }
        }
    }
    Ok(())
}

pub(super) fn abort_ws(
    vm: &mut RegVm,
    ws_w: JsWord,
    reason: JsWord,
    doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let Some(woid) = ws_w.as_obj_id() else {
        return Ok(());
    };
    vm.set_own_slot_name(ws_w, KEY_WS_CLOSED, JsWord::TRUE)?;
    vm.set_own_slot_name(ws_w, KEY_WS_ERRORED, JsWord::TRUE)?;
    vm.set_own_slot_name(ws_w, KEY_WS_ERR_VAL, reason)?;
    let sink = vm.get_obj_prop_by_name(woid, KEY_WS_SINK).unwrap_or(JsWord::UNDEFINED);
    if let Some(soid) = sink.as_obj_id() {
        if let Some(abort_fn) = vm.get_obj_prop_by_name(soid, "abort") {
            if is_callable_word(abort_fn) {
                let _ = vm.call_word(abort_fn, sink, &[reason], doc)?;
            }
        }
    }
    Ok(())
}

pub(super) fn call_writable_stream_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "getWriter" => {
            if vm.get_obj_prop_by_name(oid, "locked").is_some_and(|w| vm.is_truthy(w)) {
                return Err(JsTrap::TypeError("WritableStream is locked".to_string()));
            }
            vm.set_own_slot_name(recv, "locked", JsWord::TRUE)?;
            let writer = alloc_web_obj(
                vm,
                "WritableStreamDefaultWriter",
                "WritableStreamDefaultWriter",
            )?;
            let closed = vm.make_resolved_promise(JsWord::UNDEFINED)?;
            let ready = vm.make_resolved_promise(JsWord::UNDEFINED)?;
            set_obj_props(
                vm,
                writer,
                &[
                    (KEY_WS_STREAM, recv),
                    ("closed", closed),
                    ("ready", ready),
                    ("desiredSize", JsWord::from_int(1)),
                ],
            )
        }
        "close" => {
            if vm.get_obj_prop_by_name(oid, "locked").is_some_and(|w| vm.is_truthy(w)) {
                let err_w = vm.alloc_str("WritableStream is locked".to_string());
                return vm.make_rejected_promise(err_w);
            }
            match close_ws(vm, recv, doc) {
                Ok(()) => vm.make_resolved_promise(JsWord::UNDEFINED),
                Err(JsTrap::TypeError(msg)) => {
                    let err_w = vm.alloc_str(msg);
                    vm.make_rejected_promise(err_w)
                }
                Err(e) => Err(e),
            }
        }
        "abort" => {
            let reason = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            abort_ws(vm, recv, reason, doc)?;
            vm.make_resolved_promise(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown WritableStream.{name}"))),
    }
}

pub(super) fn call_ws_writer_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(ws_w) = vm.get_obj_prop_by_name(oid, KEY_WS_STREAM) else {
        return Err(JsTrap::TypeError("writer is released".to_string()));
    };
    match name {
        "write" => {
            let chunk = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            match write_chunk_to_ws(vm, ws_w, chunk, doc) {
                Ok(()) => vm.make_resolved_promise(JsWord::UNDEFINED),
                Err(JsTrap::TypeError(msg)) => {
                    let err_w = vm.alloc_str(msg);
                    vm.make_rejected_promise(err_w)
                }
                Err(e) => Err(e),
            }
        }
        "close" => match close_ws(vm, ws_w, doc) {
            Ok(()) => vm.make_resolved_promise(JsWord::UNDEFINED),
            Err(JsTrap::TypeError(msg)) => {
                let err_w = vm.alloc_str(msg);
                vm.make_rejected_promise(err_w)
            }
            Err(e) => Err(e),
        },
        "abort" => {
            let reason = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            abort_ws(vm, ws_w, reason, doc)?;
            vm.make_resolved_promise(JsWord::UNDEFINED)
        }
        "releaseLock" => {
            vm.set_own_slot_name(ws_w, "locked", JsWord::FALSE)?;
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!(
            "unknown WritableStreamDefaultWriter.{name}"
        ))),
    }
}

pub(super) fn call_tf_controller_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let readable = vm
        .get_obj_prop_by_name(oid, KEY_TF_READABLE)
        .unwrap_or(JsWord::UNDEFINED);
    match name {
        "enqueue" => {
            let chunk = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            push_to_readable(vm, readable, chunk);
            Ok(JsWord::UNDEFINED)
        }
        "terminate" => {
            mark_readable_closed(vm, readable)?;
            vm.set_own_slot_name(recv, "desiredSize", JsWord::from_int(0))?;
            Ok(JsWord::UNDEFINED)
        }
        "error" => {
            let reason = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            mark_readable_errored(vm, readable, reason)?;
            vm.set_own_slot_name(recv, "desiredSize", JsWord::NULL)?;
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!(
            "unknown TransformStreamDefaultController.{name}"
        ))),
    }
}

pub(super) fn call_transform_stream_method(
    _vm: &mut RegVm,
    _recv: JsWord,
    _oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    Err(JsTrap::TypeError(format!("unknown TransformStream.{name}")))
}

fn pump_readable_to_writable(
    vm: &mut RegVm,
    src: JsWord,
    src_oid: u32,
    dest: JsWord,
    prevent_close: bool,
    mut doc: Option<&mut Document>,
) -> Result<bool, JsTrap> {
    if vm.get_obj_prop_by_name(src_oid, "locked").is_some_and(|w| vm.is_truthy(w)) {
        return Err(JsTrap::TypeError("ReadableStream is locked".to_string()));
    }
    let Some(doid) = dest.as_obj_id() else {
        return Err(JsTrap::TypeError("pipe target must be a WritableStream".to_string()));
    };
    if vm.get_obj_prop_by_name(doid, "locked").is_some_and(|w| vm.is_truthy(w)) {
        return Err(JsTrap::TypeError("WritableStream is locked".to_string()));
    }
    let chunks = vm
        .get_obj_prop_by_name(src_oid, KEY_RS_QUEUE)
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get_mut(aid as usize).map(std::mem::take))
        .unwrap_or_default();
    let is_closed = vm.get_obj_prop_by_name(src_oid, KEY_RS_CLOSED) == Some(JsWord::TRUE);
    let is_errored = vm.get_obj_prop_by_name(src_oid, KEY_RS_ERRORED) == Some(JsWord::TRUE);
    vm.set_own_slot_name(src, "locked", JsWord::TRUE)?;
    vm.set_own_slot_name(dest, "locked", JsWord::TRUE)?;
    let mut pump_res = Ok(());
    for chunk in chunks {
        if let Err(e) = write_chunk_to_ws(vm, dest, chunk, doc.as_deref_mut()) {
            pump_res = Err(e);
            break;
        }
    }
    if pump_res.is_ok() && is_errored {
        let reason = vm
            .get_obj_prop_by_name(src_oid, KEY_RS_ERR_VAL)
            .unwrap_or(JsWord::UNDEFINED);
        let _ = abort_ws(vm, dest, reason, doc);
        vm.set_own_slot_name(dest, "locked", JsWord::FALSE)?;
        vm.set_own_slot_name(src, "locked", JsWord::FALSE)?;
        return Ok(false);
    }
    if pump_res.is_ok() && is_closed {
        if !prevent_close {
            pump_res = close_ws(vm, dest, doc);
        }
        vm.set_own_slot_name(dest, "locked", JsWord::FALSE)?;
        vm.set_own_slot_name(src, "locked", JsWord::FALSE)?;
        return pump_res.map(|()| false);
    }
    if let Err(e) = pump_res {
        vm.set_own_slot_name(dest, "locked", JsWord::FALSE)?;
        vm.set_own_slot_name(src, "locked", JsWord::FALSE)?;
        return Err(e);
    }
    vm.set_own_slot_name(src, KEY_RS_PIPE_DEST, dest)?;
    vm.set_own_slot_name(src, KEY_RS_PIPE_PREVENT_CLOSE, JsWord::from_bool(prevent_close))?;
    Ok(true)
}

pub(super) fn call_readable_stream_method_ext(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "pipeThrough" => {
            let Some(toid) = args.first().and_then(|w| w.as_obj_id()) else {
                return Err(JsTrap::TypeError(
                    "pipeThrough requires a transform object".to_string(),
                ));
            };
            let writable = vm
                .get_obj_prop_by_name(toid, "writable")
                .unwrap_or(JsWord::UNDEFINED);
            let readable = vm
                .get_obj_prop_by_name(toid, "readable")
                .unwrap_or(JsWord::UNDEFINED);
            if writable.as_obj_id().is_none() || readable.as_obj_id().is_none() {
                return Err(JsTrap::TypeError(
                    "pipeThrough transform requires readable and writable".to_string(),
                ));
            }
            let prevent_close = args
                .get(1)
                .and_then(|w| w.as_obj_id())
                .and_then(|o| vm.get_obj_prop_by_name(o, "preventClose"))
                .is_some_and(|w| vm.is_truthy(w));
            match pump_readable_to_writable(vm, recv, oid, writable, prevent_close, doc) {
                Ok(_) => Ok(readable),
                Err(JsTrap::TypeError(_))
                    if readable
                        .as_obj_id()
                        .and_then(|roid| vm.get_obj_prop_by_name(roid, KEY_RS_ERRORED))
                        == Some(JsWord::TRUE) =>
                {
                    Ok(readable)
                }
                Err(e) => Err(e),
            }
        }
        "pipeTo" => {
            let dest = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let prevent_close = args
                .get(1)
                .and_then(|w| w.as_obj_id())
                .and_then(|o| vm.get_obj_prop_by_name(o, "preventClose"))
                .is_some_and(|w| vm.is_truthy(w));
            match pump_readable_to_writable(vm, recv, oid, dest, prevent_close, doc) {
                Ok(false) => vm.make_resolved_promise(JsWord::UNDEFINED),
                Ok(true) => {
                    let pid = vm.make_pending_promise()?;
                    let pw = JsWord::from_prom_id(pid);
                    vm.set_own_slot_name(recv, KEY_RS_PIPE_PROM, pw)?;
                    Ok(pw)
                }
                Err(JsTrap::TypeError(msg)) => {
                    let err_w = vm.alloc_str(msg);
                    vm.make_rejected_promise(err_w)
                }
                Err(e) => Err(e),
            }
        }
        _ => call_readable_stream_method(vm, recv, oid, name, args, doc),
    }
}

const METHODS_TF_CTRL: &[&str] = &["enqueue", "terminate", "error"];

pub(super) const STREAM_CTORS: &[WebApiCtorDesc] = &[
    WebApiCtorDesc {
        global_name: "WritableStream",
        internal_tag: CLS_WRITABLE_STREAM,
        parent_global: None,
        hook_name: "\x01ctor_ws",
        argc: 2,
        check_absent: true,
        subclass_only: false,
        init: Some(init_writable_stream),
        proto_methods: METHODS_WRITABLE_STREAM,
    },
    WebApiCtorDesc {
        global_name: "TransformStream",
        internal_tag: CLS_TRANSFORM_STREAM,
        parent_global: None,
        hook_name: "\x01ctor_tf",
        argc: 3,
        check_absent: true,
        subclass_only: false,
        init: Some(init_transform_stream),
        proto_methods: &[],
    },
    WebApiCtorDesc {
        global_name: "TransformStreamDefaultController",
        internal_tag: "\x01TransformStreamDefaultController",
        parent_global: None,
        hook_name: HOOK_ILLEGAL_CTOR,
        argc: 0,
        check_absent: true,
        subclass_only: false,
        init: None,
        proto_methods: METHODS_TF_CTRL,
    },
    WebApiCtorDesc {
        global_name: "TextEncoderStream",
        internal_tag: CLS_TEXT_ENC_STREAM,
        parent_global: None,
        hook_name: "\x01ctor_tes",
        argc: 0,
        check_absent: true,
        subclass_only: false,
        init: Some(init_text_enc_stream),
        proto_methods: &[],
    },
    WebApiCtorDesc {
        global_name: "TextDecoderStream",
        internal_tag: CLS_TEXT_DEC_STREAM,
        parent_global: None,
        hook_name: "\x01ctor_tds",
        argc: 2,
        check_absent: true,
        subclass_only: false,
        init: Some(init_text_dec_stream),
        proto_methods: &[],
    },
    WebApiCtorDesc {
        global_name: "DecompressionStream",
        internal_tag: CLS_DECOMPRESSION_STREAM,
        parent_global: None,
        hook_name: "\x01ctor_decompression_stream",
        argc: 1,
        check_absent: true,
        subclass_only: false,
        init: Some(init_decompression_stream),
        proto_methods: &[],
    },
];
