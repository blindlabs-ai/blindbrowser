//! Standard intrinsics part 2: Map, Set, Uint8Array, Math, crypto.sha256,
//! Promise microtasks, console, Zero.parseHtml, DOM, and fetch/blindFetch.

use crate::html_dom::{parse_html_sanitized, Document};
use crate::html_sanitize::is_blocked_tag;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_intrinsics::reg_storage::stealth_clear_vm;
use crate::reg_intrinsics::reg_webapi::{
    attach_promise_finally, check_fetch_signal_aborted, try_call_webapi_method,
};
use crate::reg_json::{json_parse, json_stringify};
use crate::reg_vm::{is_catchable, Microtask, NativeFn, PromHandler, RegEventBinding, RegVm};
use crate::sha256::{hex_encode, sha256};
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::check_egress_url;

pub(crate) fn new_std_ctor(
    vm: &mut RegVm,
    host: HostBuiltin,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    vm.check_heap()?;
    match host {
        HostBuiltin::MapCtor => {
            let id = vm.maps.len() as u32;
            vm.maps.push(Vec::new());
            Ok(JsWord::from_map_id(id))
        }
        HostBuiltin::SetCtor => {
            let mut items = Vec::new();
            if let Some(aid) = args.first().and_then(|w| w.as_arr_id()) {
                let src = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
                for v in src {
                    if !items.iter().any(|&x| vm.strict_eq(x, v)) {
                        items.push(v);
                    }
                }
            }
            let id = vm.sets.len() as u32;
            vm.sets.push(items);
            Ok(JsWord::from_set_id(id))
        }
        HostBuiltin::Uint8ArrayCtor => {
            let buf = if let Some(aid) = args.first().and_then(|w| w.as_arr_id()) {
                let src = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
                src.into_iter().map(|w| (vm.to_num(w) as i32 & 0xFF) as u8).collect()
            } else {
                let n = args.first().map_or(0, |&w| vm.to_num(w).max(0.0) as usize);
                if n > 1_048_576 {
                    return Err(JsTrap::HeapLimitExceeded);
                }
                vec![0u8; n]
            };
            let id = vm.u8arrays.len() as u32;
            vm.u8arrays.push(buf);
            Ok(JsWord::from_u8a_id(id))
        }
        HostBuiltin::Promise => {
            let exec = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if exec.as_func_id().is_none() && exec.as_nat_id().is_none() {
                return Err(JsTrap::TypeError("Promise resolver is not a function".to_string()));
            }
            let pid = vm.make_pending_promise()?;
            let res_fn = vm.alloc_native(NativeFn::PromiseResolve(pid))?;
            let rej_fn = vm.alloc_native(NativeFn::PromiseReject(pid))?;
            if let Err(trap) = vm.call_word(exec, JsWord::UNDEFINED, &[res_fn, rej_fn], doc) {
                if is_catchable(&trap) {
                    let err_val = if vm.last_exc != JsWord::UNDEFINED {
                        let v = vm.last_exc;
                        vm.last_exc = JsWord::UNDEFINED;
                        v
                    } else {
                        vm.alloc_str(format!("{trap:?}"))
                    };
                    vm.settle_promise(pid, true, err_val)?;
                } else {
                    return Err(trap);
                }
            }
            Ok(JsWord::from_prom_id(pid))
        }
        _ => Err(JsTrap::TypeError("unsupported constructor".to_string())),
    }
}

pub(crate) fn call_host_method(
    vm: &mut RegVm,
    host: HostBuiltin,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match host {
        HostBuiltin::Console => {
            let line = args.iter().map(|&w| vm.format_word(w)).collect::<Vec<_>>().join(" ");
            vm.console_logs.push(line);
            Ok(JsWord::UNDEFINED)
        }
        HostBuiltin::Math => eval_math(vm, name, args),
        HostBuiltin::Json => match name {
            "parse" => {
                let s = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                json_parse(vm, &s)
            }
            "stringify" => {
                let w = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                let out = json_stringify(vm, w, 0)?;
                Ok(vm.alloc_str(out))
            }
            _ => Err(JsTrap::TypeError(format!("unknown JSON.{name}"))),
        },
        HostBuiltin::Crypto => match name {
            "sha256" => {
                let data: Vec<u8> = if let Some(uid) = args.first().and_then(|w| w.as_u8a_id()) {
                    vm.u8arrays.get(uid as usize).cloned().unwrap_or_default()
                } else {
                    args.first().map(|&w| vm.format_word(w)).unwrap_or_default().into_bytes()
                };
                Ok(vm.alloc_str(hex_encode(&sha256(&data))))
            }
            _ => Err(JsTrap::TypeError(format!("unknown crypto.{name}"))),
        },
        HostBuiltin::Zero => match name {
            "parseHtml" => {
                let html = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                let parsed = parse_html_sanitized(&html);
                let obj = vm.alloc_obj(None)?;
                let text = parsed.text_content(0);
                let text_w = vm.alloc_str(text);
                vm.set_obj_prop_name(obj, "nodeCount", JsWord::from_int(parsed.nodes.len() as i32))?;
                vm.set_obj_prop_name(obj, "strippedTags", JsWord::from_int(parsed.stats.stripped_tags as i32))?;
                vm.set_obj_prop_name(obj, "strippedUrls", JsWord::from_int(parsed.stats.stripped_urls as i32))?;
                vm.set_obj_prop_name(obj, "text", text_w)?;
                Ok(obj)
            }
            "stealthClear" => Ok(JsWord::from_int(stealth_clear_vm(vm) as i32)),
            _ => Err(JsTrap::TypeError(format!("unknown Zero.{name}"))),
        },
        HostBuiltin::Promise => match name {
            "resolve" => {
                let arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                if arg.as_prom_id().is_some() {
                    Ok(arg)
                } else {
                    vm.make_resolved_promise(arg)
                }
            }
            "reject" => vm.make_rejected_promise(args.first().copied().unwrap_or(JsWord::UNDEFINED)),
            "all" => {
                vm.drain_microtasks(doc.as_deref_mut())?;
                let items = args
                    .first()
                    .and_then(|w| w.as_arr_id())
                    .and_then(|aid| vm.arrays.get(aid as usize).cloned())
                    .unwrap_or_default();
                let mut out = Vec::with_capacity(items.len());
                for w in items {
                    if let Some(pid) = w.as_prom_id() {
                        if let Some(p) = vm.promises.get(pid as usize) {
                            if p.settled && p.rejected {
                                let reason = p.value;
                                return vm.make_rejected_promise(reason);
                            }
                            out.push(if p.settled { p.value } else { JsWord::UNDEFINED });
                        } else {
                            out.push(JsWord::UNDEFINED);
                        }
                    } else {
                        out.push(w);
                    }
                }
                let arr = vm.alloc_arr(out)?;
                vm.make_resolved_promise(arr)
            }
            "race" => {
                let items = args
                    .first()
                    .and_then(|w| w.as_arr_id())
                    .and_then(|aid| vm.arrays.get(aid as usize).cloned())
                    .unwrap_or_default();
                let mut pending_pids = Vec::new();
                for w in items {
                    if let Some(pid) = w.as_prom_id() {
                        if let Some(p) = vm.promises.get(pid as usize) {
                            if p.settled {
                                let val = p.value;
                                return if p.rejected {
                                    vm.make_rejected_promise(val)
                                } else {
                                    vm.make_resolved_promise(val)
                                };
                            }
                            pending_pids.push(pid);
                        }
                    } else {
                        return vm.make_resolved_promise(w);
                    }
                }
                let race_pid = vm.make_pending_promise()?;
                for pid in pending_pids {
                    if let Some(p) = vm.promises.get_mut(pid as usize) {
                        p.handlers.push(PromHandler {
                            on_fulfilled: None,
                            on_rejected: None,
                            target_prom: race_pid,
                        });
                    }
                }
                Ok(JsWord::from_prom_id(race_pid))
            }
            _ => Err(JsTrap::TypeError(format!("unknown Promise.{name}"))),
        },
        HostBuiltin::Array => match name {
            "isArray" => Ok(JsWord::from_bool(args.first().and_then(|w| w.as_arr_id()).is_some())),
            "from" => {
                if let Some(sid) = args.first().and_then(|w| w.as_set_id()) {
                    let v = vm.sets.get(sid as usize).cloned().unwrap_or_default();
                    vm.alloc_arr(v)
                } else if let Some(aid) = args.first().and_then(|w| w.as_arr_id()) {
                    let v = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
                    vm.alloc_arr(v)
                } else {
                    vm.alloc_arr(Vec::new())
                }
            }
            _ => Err(JsTrap::TypeError(format!("unknown Array.{name}"))),
        },
        HostBuiltin::Document => {
            let arg = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let Some(d) = doc else {
                return Ok(JsWord::NULL);
            };
            match name {
                "getElementById" => Ok(d.get_element_by_id(&arg).map_or(JsWord::NULL, |id| JsWord::from_elem_id(id as u32))),
                "querySelector" => Ok(d.query_selector(&arg).map_or(JsWord::NULL, |id| JsWord::from_elem_id(id as u32))),
                "querySelectorAll" => {
                    let ids: Vec<JsWord> = d
                        .query_selector_all(&arg)
                        .into_iter()
                        .map(|id| JsWord::from_elem_id(id as u32))
                        .collect();
                    vm.alloc_arr(ids)
                }
                "createElement" => {
                    let tag = arg.trim().to_ascii_lowercase();
                    if tag.is_empty()
                        || tag.len() > 32
                        || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                        || is_blocked_tag(&tag)
                        || tag == "script"
                        || tag == "style"
                    {
                        return Err(JsTrap::TypeError(format!("disallowed element tag: {tag}")));
                    }
                    if d.nodes.len() >= 8_192 {
                        return Err(JsTrap::HeapLimitExceeded);
                    }
                    Ok(JsWord::from_elem_id(d.create_element(&tag) as u32))
                }
                "createTextNode" => {
                    if d.nodes.len() >= 8_192 {
                        return Err(JsTrap::HeapLimitExceeded);
                    }
                    Ok(JsWord::from_elem_id(d.create_text(&arg) as u32))
                }
                "addEventListener" => {
                    let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                    register_listener(vm, d.root, &arg, handler);
                    Ok(JsWord::TRUE)
                }
                _ => Err(JsTrap::TypeError(format!("unknown document.{name}"))),
            }
        }
        _ => Err(JsTrap::TypeError(format!("unknown host method {name}"))),
    }
}

pub(crate) fn call_std_obj_method(
    vm: &mut RegVm,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if let Some(mid) = recv.as_map_id() {
        let k = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        return match name {
            "set" => {
                let v = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                let pos = vm.maps.get(mid as usize).and_then(|m| m.iter().position(|(ek, _)| vm.strict_eq(*ek, k)));
                if let Some(m) = vm.maps.get_mut(mid as usize) {
                    if let Some(i) = pos {
                        if let Some(slot) = m.get_mut(i) {
                            slot.1 = v;
                        }
                    } else {
                        m.push((k, v));
                    }
                }
                Ok(recv)
            }
            "get" => Ok(vm
                .maps
                .get(mid as usize)
                .and_then(|m| m.iter().find(|(ek, _)| vm.strict_eq(*ek, k)).map(|(_, v)| *v))
                .unwrap_or(JsWord::UNDEFINED)),
            "has" => Ok(JsWord::from_bool(
                vm.maps.get(mid as usize).is_some_and(|m| m.iter().any(|(ek, _)| vm.strict_eq(*ek, k))),
            )),
            "delete" => {
                let pos = vm.maps.get(mid as usize).and_then(|m| m.iter().position(|(ek, _)| vm.strict_eq(*ek, k)));
                if let (Some(i), Some(m)) = (pos, vm.maps.get_mut(mid as usize)) {
                    let _ = m.remove(i);
                    return Ok(JsWord::TRUE);
                }
                Ok(JsWord::FALSE)
            }
            "keys" => {
                let ks = vm.maps.get(mid as usize).map(|m| m.iter().map(|(k, _)| *k).collect()).unwrap_or_default();
                vm.alloc_arr(ks)
            }
            "values" => {
                let vs = vm.maps.get(mid as usize).map(|m| m.iter().map(|(_, v)| *v).collect()).unwrap_or_default();
                vm.alloc_arr(vs)
            }
            _ => Err(JsTrap::TypeError(format!("unknown Map.{name}"))),
        };
    }
    if let Some(sid) = recv.as_set_id() {
        let v = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        return match name {
            "add" => {
                let has = vm.sets.get(sid as usize).is_some_and(|s| s.iter().any(|&x| vm.strict_eq(x, v)));
                if !has {
                    if let Some(s) = vm.sets.get_mut(sid as usize) {
                        s.push(v);
                    }
                }
                Ok(recv)
            }
            "has" => Ok(JsWord::from_bool(
                vm.sets.get(sid as usize).is_some_and(|s| s.iter().any(|&x| vm.strict_eq(x, v))),
            )),
            "delete" => {
                let pos = vm.sets.get(sid as usize).and_then(|s| s.iter().position(|&x| vm.strict_eq(x, v)));
                if let (Some(i), Some(s)) = (pos, vm.sets.get_mut(sid as usize)) {
                    let _ = s.remove(i);
                    return Ok(JsWord::TRUE);
                }
                Ok(JsWord::FALSE)
            }
            "values" => {
                let vs = vm.sets.get(sid as usize).cloned().unwrap_or_default();
                vm.alloc_arr(vs)
            }
            _ => Err(JsTrap::TypeError(format!("unknown Set.{name}"))),
        };
    }
    if let Some(pid) = recv.as_prom_id() {
        if name == "finally" {
            return attach_promise_finally(vm, pid, args.first().copied());
        }
        if name == "then" || name == "catch" {
            let is_callable = |w: &JsWord| w.as_func_id().is_some() || w.as_nat_id().is_some();
            let (on_fulfilled, on_rejected) = if name == "then" {
                (
                    args.first().copied().filter(is_callable),
                    args.get(1).copied().filter(is_callable),
                )
            } else {
                (None, args.first().copied().filter(is_callable))
            };
            let next_id = vm.make_pending_promise()?;
            let settled = vm.promises.get(pid as usize).and_then(|p| p.settled.then_some((p.rejected, p.value)));
            if let Some((rejected, value)) = settled {
                let cb = if rejected { on_rejected } else { on_fulfilled };
                vm.microtasks.push_back(Microtask {
                    cb,
                    arg: value,
                    is_reject: rejected,
                    target_prom: Some(next_id),
                });
            } else if let Some(p) = vm.promises.get_mut(pid as usize) {
                p.handlers.push(PromHandler {
                    on_fulfilled,
                    on_rejected,
                    target_prom: next_id,
                });
            }
            return Ok(JsWord::from_prom_id(next_id));
        }
    }
    if let Some(res) = try_call_webapi_method(vm, recv, name, args, doc.as_deref_mut())? {
        return Ok(res);
    }
    if let Some(eid) = recv.as_elem_id() {
        if let Some(d) = doc {
            let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            return match name {
                "setText" => Ok(JsWord::from_bool(d.set_text_content(eid as usize, &a0))),
                "getText" => Ok(vm.alloc_str(d.text_content(eid as usize))),
                "setValue" => Ok(JsWord::from_bool(d.set_value(eid as usize, &a0))),
                "getValue" => Ok(vm.alloc_str(d.get_value(eid as usize).unwrap_or("").to_string())),
                "setStyle" => Ok(JsWord::from_bool(d.set_attr(eid as usize, "style", &a0))),
                "setAttribute" => {
                    let a1 = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
                    Ok(JsWord::from_bool(d.set_attr(eid as usize, &a0, &a1)))
                }
                "getAttribute" => Ok(d
                    .get_attr(eid as usize, &a0)
                    .map_or(JsWord::NULL, |v| vm.alloc_str(v.to_string()))),
                "appendChild" => {
                    let cid = args
                        .first()
                        .and_then(|w| w.as_elem_id())
                        .ok_or_else(|| JsTrap::TypeError("appendChild requires Element".to_string()))?
                        as usize;
                    let mut cur = Some(eid as usize);
                    let mut hops: usize = 0;
                    while let Some(nid) = cur {
                        if nid == cid {
                            return Err(JsTrap::TypeError("appendChild cycle detected".to_string()));
                        }
                        hops = hops.saturating_add(1);
                        if hops >= 512 {
                            return Err(JsTrap::TypeError("appendChild ancestor depth exceeded".to_string()));
                        }
                        cur = d.node(nid).and_then(|n| n.parent);
                    }
                    if !d.append_child(eid as usize, cid) {
                        return Err(JsTrap::TypeError("appendChild failed".to_string()));
                    }
                    Ok(JsWord::from_elem_id(cid as u32))
                }
                "addEventListener" => {
                    let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                    register_listener(vm, eid as usize, &a0, handler);
                    Ok(JsWord::TRUE)
                }
                _ => Err(JsTrap::TypeError(format!("unknown Element.{name}"))),
            };
        }
    }
    Err(JsTrap::TypeError(format!("unknown method {name}")))
}

fn register_listener(vm: &mut RegVm, node_id: usize, event: &str, handler: JsWord) {
    let ev = event.trim().to_ascii_lowercase();
    if ev.is_empty() {
        return;
    }
    if handler.as_func_id().is_some() || handler.as_nat_id().is_some() {
        vm.listeners.push(RegEventBinding {
            node_id,
            event: ev,
            handler,
        });
    } else if let Some(sid) = handler.as_str_id() {
        let name = vm.strings.get(sid as usize).cloned().unwrap_or_default();
        let sym = vm.syms.intern(&name);
        if let Some(&fn_word) = vm.globals.get(&sym) {
            if fn_word.as_func_id().is_some() || fn_word.as_nat_id().is_some() {
                vm.listeners.push(RegEventBinding {
                    node_id,
                    event: ev,
                    handler: fn_word,
                });
            }
        }
    }
}

pub(crate) fn check_url_hygiene(url: &str) -> Result<String, JsTrap> {
    let trimmed = url.trim();
    if trimmed.contains("tok_") || trimmed.to_ascii_lowercase().contains("tok_") {
        return Err(JsTrap::EgressBlocked(format!("secret_prefix:{trimmed}")));
    }
    if trimmed.contains("..") || trimmed.to_ascii_lowercase().contains("%2e%2e") {
        return Err(JsTrap::EgressBlocked(format!("path_smuggling:{trimmed}")));
    }
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err(JsTrap::EgressBlocked(format!("scheme_denied:{trimmed}")));
    }
    Ok(trimmed.to_string())
}

pub(crate) fn url_origin(url: &str) -> Option<&str> {
    let trimmed = url.trim();
    let scheme_pos = trimmed.find("://")?;
    let after = trimmed.get(scheme_pos.saturating_add(3)..)?;
    let auth_len = after.find(['/', '?', '#']).unwrap_or(after.len());
    trimmed.get(..scheme_pos.saturating_add(3).saturating_add(auth_len))
}

pub(crate) fn resolve_page_url(base: &str, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return base.to_string();
    }
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("javascript:")
        || trimmed.starts_with("vbscript:")
        || trimmed.starts_with("data:")
        || trimmed.starts_with("file:")
        || trimmed.starts_with("about:")
    {
        return trimmed.to_string();
    }
    if let Some(rest) = trimmed.strip_prefix("//") {
        let scheme = if base.trim().starts_with("http://") { "http:" } else { "https:" };
        return format!("{scheme}//{rest}");
    }
    let Some(origin) = url_origin(base) else {
        return trimmed.to_string();
    };
    if trimmed.starts_with('/') {
        return format!("{origin}{trimmed}");
    }
    let base_rest = base.trim().get(origin.len()..).unwrap_or("/");
    let path_only = base_rest.split(['?', '#']).next().unwrap_or("/");
    let dir = match path_only.rfind('/') {
        Some(pos) => path_only.get(..=pos).unwrap_or("/"),
        None => "/",
    };
    format!("{origin}{dir}{trimmed}")
}

pub(crate) fn eval_reg_fetch(vm: &mut RegVm, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let url = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    vm.egress_attempts.push(url.clone());
    let clean = check_egress_url(&url, &vm.policy.net)?;
    let body = vm.fixtures.get(&clean).cloned().unwrap_or_else(|| "OK".to_string());
    Ok(vm.alloc_str(body))
}

pub(crate) fn eval_reg_fetch_async(vm: &mut RegVm, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    if let Some(reason) = check_fetch_signal_aborted(vm, args.get(1).copied()) {
        let rej = if reason == JsWord::UNDEFINED {
            vm.alloc_str("AbortError".to_string())
        } else {
            reason
        };
        return vm.make_rejected_promise(rej);
    }
    let raw = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    let resolved = resolve_page_url(&vm.page_url, &raw);
    vm.egress_attempts.push(resolved.clone());
    if raw.contains("..") || raw.to_ascii_lowercase().contains("%2e%2e") {
        return Err(JsTrap::EgressBlocked(format!("path_smuggling:{raw}")));
    }
    if raw.to_ascii_lowercase().contains("tok_") {
        return Err(JsTrap::EgressBlocked(format!("secret_prefix:{raw}")));
    }
    let clean = check_url_hygiene(&resolved)?;
    let is_same_origin_fixture = (vm.fixtures.contains_key(&clean) || vm.fixtures.contains_key(&raw))
        && url_origin(&vm.page_url).is_some_and(|orig| url_origin(&clean) == Some(orig));
    if !vm.policy.net.allowed_hosts.is_empty() || (vm.fetch_hook.is_none() && !is_same_origin_fixture) {
        let _ = check_egress_url(&clean, &vm.policy.net)?;
    }
    let body = if let Some(fix) = vm.fixtures.get(&clean).or_else(|| vm.fixtures.get(&raw)).cloned() {
        fix
    } else if let Some(hook) = vm.fetch_hook.clone() {
        match (hook.0)(&clean) {
            Ok(b) => b,
            Err(err) => {
                let err_w = vm.alloc_str(err);
                return vm.make_rejected_promise(err_w);
            }
        }
    } else {
        "OK".to_string()
    };
    let body_word = vm.alloc_str(body);
    let body_sid = body_word.as_str_id().unwrap_or(0);
    let text_fn = vm.alloc_native(NativeFn::RespText(body_sid))?;
    let json_fn = vm.alloc_native(NativeFn::RespJson(body_sid))?;
    let url_w = vm.alloc_str(clean);
    let resp = vm.alloc_obj(None)?;
    vm.set_obj_prop_name(resp, "ok", JsWord::TRUE)?;
    vm.set_obj_prop_name(resp, "status", JsWord::from_int(200))?;
    vm.set_obj_prop_name(resp, "url", url_w)?;
    vm.set_obj_prop_name(resp, "text", text_fn)?;
    vm.set_obj_prop_name(resp, "json", json_fn)?;
    vm.make_resolved_promise(resp)
}

fn eval_math(vm: &RegVm, name: &str, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let a0 = args.first().map_or(f64::NAN, |&w| vm.to_num(w));
    let out = match name {
        "abs" => a0.abs(),
        "floor" => a0.floor(),
        "ceil" => a0.ceil(),
        "round" => a0.round(),
        "sqrt" => a0.sqrt(),
        "sin" => a0.sin(),
        "cos" => a0.cos(),
        "log" => a0.ln(),
        "trunc" => a0.trunc(),
        "sign" => if a0 == 0.0 || a0.is_nan() { a0 } else { a0.signum() },
        "pow" => a0.powf(args.get(1).map_or(f64::NAN, |&w| vm.to_num(w))),
        "min" => args.iter().skip(1).fold(a0, |acc, &w| acc.min(vm.to_num(w))),
        "max" => args.iter().skip(1).fold(a0, |acc, &w| acc.max(vm.to_num(w))),
        _ => return Err(JsTrap::TypeError(format!("unknown Math.{name}"))),
    };
    Ok(JsWord::from_num(out))
}
