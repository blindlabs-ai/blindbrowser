//! MediaSource Extensions, SourceBuffer, MessageChannel/MessagePort, and Web Animations.

use super::reg_webapi::{
    alloc_u8a_word, alloc_web_obj, alloc_web_obj_props, dispatch_web_event_with_prop,
    ensure_global_arr_id, fire_web_event_with_prop, get_obj_str_prop, get_or_install_sys_fn,
    has_web_event_handlers, web_elem_event_op, word_to_body_bytes, KEY_ANIM_FINISH_FIRED,
    KEY_ANIM_FINISH_FN, KEY_MC_CLOSED, KEY_MC_DELIVER_FN, KEY_MC_PEER, KEY_MC_STARTED,
    KEY_MEDIA_CHUNK_Q, KEY_MS_BUFFERS, KEY_MS_OWNER, KEY_SB_MIME, KEY_SB_TS_OFFSET,
};
use super::webapi_platform::{init_tagged_props, set_uniform_prop};
use crate::constants::vm_sentinels::{HOOK_ANIM_FINISH_CB, HOOK_MC_DELIVER};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::{Microtask, RegVm, TimerEntry};
use crate::zero_js_ast::JsTrap;

pub(super) fn is_mse_type_supported(vm: &RegVm, arg: Option<JsWord>) -> bool {
    let raw = arg.map(|w| vm.format_word(w)).unwrap_or_default();
    crate::host_env::DecoderCaps::default().can_decode_mime(&raw)
}

pub(super) fn throw_dom_exception(vm: &mut RegVm, name: &str, msg: String) -> JsTrap {
    let code = match name {
        "NotSupportedError" => 9,
        "InvalidStateError" => 11,
        _ => 0,
    };
    if let Ok(err) = alloc_web_obj(vm, "DOMException", "DOMException") {
        let nw = vm.alloc_str(name.to_string());
        let mw = vm.alloc_str(msg.clone());
        let _ = vm.set_own_slot_name(err, "name", nw);
        let _ = vm.set_own_slot_name(err, "message", mw);
        let _ = vm.set_own_slot_name(err, "code", JsWord::from_int(code));
        vm.last_exc = err;
    }
    JsTrap::RuntimeError(format!("{name}: {msg}"))
}

pub(super) fn init_media_source_obj(
    vm: &mut RegVm,
    inst: JsWord,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let rs = vm.alloc_str("closed".to_string());
    let bufs = vm.alloc_arr(Vec::new())?;
    set_uniform_prop(vm, inst, &["sourceBuffers", "activeSourceBuffers", KEY_MS_BUFFERS], bufs)?;
    init_tagged_props(
        vm,
        inst,
        "MediaSource",
        &[
            ("readyState", rs),
            ("duration", JsWord::from_f64(f64::NAN)),
            ("onsourceopen", JsWord::NULL),
            ("onsourceended", JsWord::NULL),
            ("onsourceclose", JsWord::NULL),
        ],
    )
}

pub(crate) fn attach_media_source_to_url(
    vm: &mut RegVm,
    src: &str,
    doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let trimmed = src.trim();
    if !trimmed.starts_with("blob:") {
        return Ok(());
    }
    let Some(ms) = super::webapi_url::lookup_object_url_target(vm, trimmed) else {
        return Ok(());
    };
    let Some(ms_oid) = ms.as_obj_id() else {
        return Ok(());
    };
    if get_obj_str_prop(vm, ms_oid, crate::constants::webapi::KEY_KIND).as_deref()
        != Some("MediaSource")
    {
        return Ok(());
    }
    if get_obj_str_prop(vm, ms_oid, "readyState").as_deref() != Some("closed") {
        return Ok(());
    }
    let open_w = vm.alloc_str("open".to_string());
    vm.set_own_slot_name(ms, "readyState", open_w)?;
    let ev = alloc_web_obj(vm, "Event", "Event")?;
    let ty_w = vm.alloc_str("sourceopen".to_string());
    vm.set_own_slot_name(ev, "type", ty_w)?;
    vm.set_own_slot_name(ev, "target", ms)?;
    vm.set_own_slot_name(ev, "currentTarget", ms)?;
    fire_web_event_with_prop(vm, ms, ms_oid, "onsourceopen", ev, "sourceopen", doc)
}

pub(crate) fn on_media_src_assigned(
    vm: &mut RegVm,
    eid: usize,
    src: &str,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let is_media = doc
        .as_deref()
        .unwrap_or(&vm.detached_dom)
        .element(eid)
        .is_some_and(|e| matches!(e.tag.as_str(), "video" | "audio"));
    if !is_media {
        return Ok(());
    }
    attach_media_source_to_url(vm, src, doc.as_deref_mut())
}

fn enqueue_media_chunk(
    vm: &mut RegVm,
    track_id: u32,
    mime: String,
    bytes: Vec<u8>,
    ts_off_ms: i64,
    eos: bool,
) -> Result<(), JsTrap> {
    let q_aid = ensure_global_arr_id(vm, KEY_MEDIA_CHUNK_Q)?;
    let entry = vm.alloc_obj(None)?;
    let mw = vm.alloc_str(mime);
    let u8w = alloc_u8a_word(vm, bytes)?;
    vm.set_own_slot_name(entry, "track_id", JsWord::from_int(track_id as i32))?;
    vm.set_own_slot_name(entry, "mime", mw)?;
    vm.set_own_slot_name(entry, "u8a", u8w)?;
    vm.set_own_slot_name(entry, "ts_off_ms", JsWord::from_f64(ts_off_ms as f64))?;
    vm.set_own_slot_name(entry, "eos", JsWord::from_bool(eos))?;
    if let Some(arr) = vm.arrays.get_mut(q_aid as usize) {
        arr.push(entry);
    }
    Ok(())
}

pub(super) fn call_media_source_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if let Some(res) = web_elem_event_op(vm, recv, oid, name, args, doc.as_deref_mut())? {
        return Ok(res);
    }
    match name {
        "addSourceBuffer" => {
            if get_obj_str_prop(vm, oid, "readyState").as_deref() != Some("open") {
                return Err(throw_dom_exception(
                    vm,
                    "InvalidStateError",
                    "MediaSource readyState is not 'open'".to_string(),
                ));
            }
            let mime = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            if !is_mse_type_supported(vm, args.first().copied()) {
                return Err(throw_dom_exception(
                    vm,
                    "NotSupportedError",
                    format!("unsupported MediaSource mime: {mime}"),
                ));
            }
            let sb = alloc_web_obj(vm, "SourceBuffer", "SourceBuffer")?;
            let mw = vm.alloc_str(mime);
            let mode_w = vm.alloc_str("segments".to_string());
            let track_id = vm
                .get_obj_prop_by_name(oid, KEY_MS_BUFFERS)
                .and_then(|w| w.as_arr_id())
                .and_then(|aid| vm.arrays.get(aid as usize))
                .map_or(0, Vec::len) as i32;
            for (k, v) in [
                (KEY_MS_OWNER, recv),
                (KEY_SB_MIME, mw),
                ("mode", mode_w),
                ("updating", JsWord::FALSE),
                ("timestampOffset", JsWord::from_int(0)),
                (KEY_SB_TS_OFFSET, JsWord::from_int(0)),
                ("track_id", JsWord::from_int(track_id)),
            ] {
                vm.set_own_slot_name(sb, k, v)?;
            }
            if let Some(aid) = vm
                .get_obj_prop_by_name(oid, KEY_MS_BUFFERS)
                .and_then(|w| w.as_arr_id())
            {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    arr.push(sb);
                }
            }
            Ok(sb)
        }
        "removeSourceBuffer" => {
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if let Some(aid) = vm
                .get_obj_prop_by_name(oid, KEY_MS_BUFFERS)
                .and_then(|w| w.as_arr_id())
            {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    arr.retain(|&w| w != target);
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "endOfStream" => {
            if get_obj_str_prop(vm, oid, "readyState").as_deref() != Some("open") {
                return Err(throw_dom_exception(
                    vm,
                    "InvalidStateError",
                    "MediaSource readyState is not 'open'".to_string(),
                ));
            }
            let ended = vm.alloc_str("ended".to_string());
            vm.set_own_slot_name(recv, "readyState", ended)?;
            enqueue_media_chunk(vm, 0, String::new(), Vec::new(), 0, true)?;
            let ev = alloc_web_obj(vm, "Event", "Event")?;
            let ty_w = vm.alloc_str("sourceended".to_string());
            vm.set_own_slot_name(ev, "type", ty_w)?;
            vm.set_own_slot_name(ev, "target", recv)?;
            fire_web_event_with_prop(vm, recv, oid, "onsourceended", ev, "sourceended", doc)?;
            Ok(JsWord::UNDEFINED)
        }
        "setLiveSeekableRange" | "clearLiveSeekableRange" => Ok(JsWord::UNDEFINED),
        _ => Err(JsTrap::TypeError(format!("unknown MediaSource.{name}"))),
    }
}

pub(super) fn call_source_buffer_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if let Some(res) = web_elem_event_op(vm, recv, oid, name, args, doc.as_deref_mut())? {
        return Ok(res);
    }
    match name {
        "appendBuffer" => {
            let bytes = args
                .first()
                .copied()
                .map(|w| word_to_body_bytes(vm, w))
                .unwrap_or_default();
            let mime = get_obj_str_prop(vm, oid, KEY_SB_MIME).unwrap_or_default();
            let track_id = vm
                .get_obj_prop_by_name(oid, "track_id")
                .map_or(0, |w| vm.to_num(w).max(0.0) as u32);
            let ts_off_sec = vm
                .get_obj_prop_by_name(oid, "timestampOffset")
                .map_or(0.0, |w| vm.to_num(w));
            let ts_off_ms = if ts_off_sec.is_finite() {
                (ts_off_sec * 1000.0).round() as i64
            } else {
                0
            };
            enqueue_media_chunk(vm, track_id, mime, bytes, ts_off_ms, false)?;
            vm.set_own_slot_name(recv, "updating", JsWord::FALSE)?;
            let ev = alloc_web_obj(vm, "Event", "Event")?;
            let update_end = vm.alloc_str("updateend".to_string());
            vm.set_own_slot_name(ev, "type", update_end)?;
            let _ = web_elem_event_op(vm, recv, oid, "dispatchEvent", &[ev], doc)?;
            Ok(JsWord::UNDEFINED)
        }
        "abort" | "remove" => {
            vm.set_own_slot_name(recv, "updating", JsWord::FALSE)?;
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown SourceBuffer.{name}"))),
    }
}

pub(crate) fn take_media_chunks_vm(vm: &mut RegVm) -> Vec<crate::agent_types::MediaChunk> {
    let Some(aid) = vm
        .syms
        .get(KEY_MEDIA_CHUNK_Q)
        .and_then(|s| vm.globals.get(&s))
        .and_then(|w| w.as_arr_id())
    else {
        return Vec::new();
    };
    let queued = vm
        .arrays
        .get_mut(aid as usize)
        .map(std::mem::take)
        .unwrap_or_default();
    let mut out = Vec::with_capacity(queued.len());
    for item in queued {
        let Some(oid) = item.as_obj_id() else {
            continue;
        };
        let track_id = vm
            .get_obj_prop_by_name(oid, "track_id")
            .map_or(0, |w| vm.to_num(w).max(0.0) as u32);
        let mime = get_obj_str_prop(vm, oid, "mime").unwrap_or_default();
        let bytes = vm
            .get_obj_prop_by_name(oid, "u8a")
            .and_then(|w| w.as_u8a_id())
            .and_then(|uid| vm.u8arrays.get(uid as usize))
            .cloned()
            .unwrap_or_default();
        let timestamp_offset_ms = vm
            .get_obj_prop_by_name(oid, "ts_off_ms")
            .and_then(|w| w.as_f64())
            .map_or(0i64, |v| v as i64);
        let end_of_stream = vm.get_obj_prop_by_name(oid, "eos") == Some(JsWord::TRUE);
        out.push(crate::agent_types::MediaChunk {
            track_id,
            mime,
            bytes,
            timestamp_offset_ms,
            end_of_stream,
        });
    }
    out
}

fn is_port_closed(vm: &RegVm, oid: u32) -> bool {
    vm.get_obj_prop_by_name(oid, KEY_MC_CLOSED)
        .is_some_and(|w| vm.is_truthy(w))
}

fn init_message_port_obj(vm: &mut RegVm) -> Result<JsWord, JsTrap> {
    alloc_web_obj_props(
        vm,
        "MessagePort",
        "MessagePort",
        &[
            (KEY_MC_CLOSED, JsWord::FALSE),
            (KEY_MC_STARTED, JsWord::FALSE),
            ("onmessage", JsWord::NULL),
            ("onmessageerror", JsWord::NULL),
        ],
    )
}

pub(super) fn init_message_channel(vm: &mut RegVm, inst: JsWord) -> Result<JsWord, JsTrap> {
    let port1 = init_message_port_obj(vm)?;
    let port2 = init_message_port_obj(vm)?;
    vm.set_own_slot_name(port1, KEY_MC_PEER, port2)?;
    vm.set_own_slot_name(port2, KEY_MC_PEER, port1)?;
    init_tagged_props(vm, inst, "MessageChannel", &[("port1", port1), ("port2", port2)])
}

pub(super) fn call_message_channel_method(
    _vm: &mut RegVm,
    _recv: JsWord,
    _oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    Err(JsTrap::TypeError(format!("unknown MessageChannel.{name}")))
}

pub(super) fn call_message_port_method(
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
        "dispatchEvent" => {
            let ev = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            dispatch_web_event_with_prop(vm, recv, oid, ev, doc)
        }
        "postMessage" => {
            if is_port_closed(vm, oid) {
                return Ok(JsWord::UNDEFINED);
            }
            let Some(peer) = vm.get_obj_prop_by_name(oid, KEY_MC_PEER) else {
                return Ok(JsWord::UNDEFINED);
            };
            let Some(peer_oid) = peer.as_obj_id() else {
                return Ok(JsWord::UNDEFINED);
            };
            if is_port_closed(vm, peer_oid) {
                return Ok(JsWord::UNDEFINED);
            }
            vm.check_heap()?;
            let data = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let cb = get_or_install_sys_fn(vm, KEY_MC_DELIVER_FN, HOOK_MC_DELIVER, 2);
            let seq = vm.next_timer_seq.saturating_add(1);
            vm.next_timer_seq = seq;
            vm.timer_args.insert(seq, vec![peer, data]);
            vm.timers.push(TimerEntry {
                delay_ms: 0,
                seq,
                cb,
            });
            Ok(JsWord::UNDEFINED)
        }
        "start" => {
            vm.set_own_slot_name(recv, KEY_MC_STARTED, JsWord::TRUE)?;
            Ok(JsWord::UNDEFINED)
        }
        "close" => {
            vm.set_own_slot_name(recv, KEY_MC_CLOSED, JsWord::TRUE)?;
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown MessagePort.{name}"))),
    }
}

pub(super) fn deliver_message_port_msg(
    vm: &mut RegVm,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let peer = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    let data = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
    let Some(peer_oid) = peer.as_obj_id() else {
        return Ok(JsWord::UNDEFINED);
    };
    if is_port_closed(vm, peer_oid)
        || !has_web_event_handlers(vm, peer_oid, "onmessage", "message")
    {
        return Ok(JsWord::UNDEFINED);
    }
    let ev = alloc_web_obj(vm, "Event", "Event")?;
    let msg_ty = vm.alloc_str("message".to_string());
    let empty_s = vm.alloc_str(String::new());
    let empty_arr = vm.alloc_arr(Vec::new())?;
    for (k, v) in [
        ("type", msg_ty),
        ("data", data),
        ("origin", empty_s),
        ("lastEventId", empty_s),
        ("source", JsWord::NULL),
        ("ports", empty_arr),
        ("target", peer),
        ("currentTarget", peer),
        ("bubbles", JsWord::FALSE),
        ("cancelable", JsWord::FALSE),
        ("composed", JsWord::FALSE),
    ] {
        vm.set_own_slot_name(ev, k, v)?;
    }
    fire_web_event_with_prop(vm, peer, peer_oid, "onmessage", ev, "message", doc)?;
    Ok(JsWord::UNDEFINED)
}

fn make_animation_event(
    vm: &mut RegVm,
    target: JsWord,
    ev_type: &str,
) -> Result<JsWord, JsTrap> {
    let ty_w = vm.alloc_str(ev_type.to_string());
    let ev = alloc_web_obj_props(vm, "Event", "Event", &[("type", ty_w)])?;
    set_uniform_prop(vm, ev, &["target", "currentTarget"], target)?;
    set_uniform_prop(vm, ev, &["currentTime", "timelineTime"], JsWord::from_int(0))?;
    Ok(ev)
}

pub(super) fn init_animation_obj(
    vm: &mut RegVm,
    anim: JsWord,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    let kw = vm.alloc_str("Animation".to_string());
    let finished_str = vm.alloc_str("finished".to_string());
    let none_str = vm.alloc_str("none".to_string());
    let opt_id = args
        .get(1)
        .and_then(|w| w.as_obj_id())
        .and_then(|o| get_obj_str_prop(vm, o, "id"))
        .unwrap_or_default();
    let id_w = vm.alloc_str(opt_id);
    let finished_prom = vm.make_resolved_promise(anim)?;
    let ready_prom = vm.make_resolved_promise(anim)?;
    for (k, v) in [
        (crate::constants::webapi::KEY_KIND, kw),
        ("playState", finished_str),
        ("replaceState", none_str),
        ("pending", JsWord::FALSE),
        ("finished", finished_prom),
        ("ready", ready_prom),
        ("onfinish", JsWord::NULL),
        ("oncancel", JsWord::NULL),
        ("onremove", JsWord::NULL),
        ("playbackRate", JsWord::from_int(1)),
        ("startTime", JsWord::from_int(0)),
        ("currentTime", JsWord::from_int(0)),
        ("id", id_w),
        (KEY_ANIM_FINISH_FIRED, JsWord::FALSE),
    ] {
        vm.set_own_slot_name(anim, k, v)?;
    }
    let cb = get_or_install_sys_fn(vm, KEY_ANIM_FINISH_FN, HOOK_ANIM_FINISH_CB, 1);
    vm.microtasks.push_back(Microtask {
        cb: Some(cb),
        arg: anim,
        is_reject: false,
        target_prom: None,
    });
    Ok(anim)
}

pub(super) fn make_animation_obj(vm: &mut RegVm, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let anim = alloc_web_obj(vm, "Animation", "Animation")?;
    init_animation_obj(vm, anim, args)
}

pub(super) fn finish_animation_microtask(
    vm: &mut RegVm,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let anim = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    let Some(oid) = anim.as_obj_id() else {
        return Ok(JsWord::UNDEFINED);
    };
    let already = vm
        .get_obj_prop_by_name(oid, KEY_ANIM_FINISH_FIRED)
        .is_some_and(|w| vm.is_truthy(w));
    if already || get_obj_str_prop(vm, oid, "playState").as_deref() != Some("finished") {
        return Ok(JsWord::UNDEFINED);
    }
    vm.set_own_slot_name(anim, KEY_ANIM_FINISH_FIRED, JsWord::TRUE)?;
    if has_web_event_handlers(vm, oid, "onfinish", "finish") {
        let ev = make_animation_event(vm, anim, "finish")?;
        fire_web_event_with_prop(vm, anim, oid, "onfinish", ev, "finish", doc)?;
    }
    Ok(JsWord::UNDEFINED)
}

pub(super) fn call_animation_method(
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
        "dispatchEvent" => {
            let ev = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            dispatch_web_event_with_prop(vm, recv, oid, ev, doc)
        }
        "finish" => {
            let st = vm.alloc_str("finished".to_string());
            vm.set_own_slot_name(recv, "playState", st)?;
            vm.set_own_slot_name(recv, KEY_ANIM_FINISH_FIRED, JsWord::TRUE)?;
            if has_web_event_handlers(vm, oid, "onfinish", "finish") {
                let ev = make_animation_event(vm, recv, "finish")?;
                fire_web_event_with_prop(vm, recv, oid, "onfinish", ev, "finish", doc)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "cancel" => {
            let st = vm.alloc_str("idle".to_string());
            vm.set_own_slot_name(recv, "playState", st)?;
            vm.set_own_slot_name(recv, KEY_ANIM_FINISH_FIRED, JsWord::FALSE)?;
            if has_web_event_handlers(vm, oid, "oncancel", "cancel") {
                let ev = make_animation_event(vm, recv, "cancel")?;
                fire_web_event_with_prop(vm, recv, oid, "oncancel", ev, "cancel", doc)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "pause" | "play" => {
            let state = if name == "pause" { "paused" } else { "running" };
            let st = vm.alloc_str(state.to_string());
            vm.set_own_slot_name(recv, "playState", st)?;
            vm.set_own_slot_name(recv, KEY_ANIM_FINISH_FIRED, JsWord::FALSE)?;
            Ok(JsWord::UNDEFINED)
        }
        "reverse" | "updatePlaybackRate" | "persist" | "commitStyles" => Ok(JsWord::UNDEFINED),
        _ => Err(JsTrap::TypeError(format!("unknown Animation.{name}"))),
    }
}
