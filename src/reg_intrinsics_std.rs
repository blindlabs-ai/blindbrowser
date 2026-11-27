//! Standard intrinsics part 2: Map, Set, Uint8Array, Math, crypto.sha256,
//! Promise microtasks, console, Zero.parseHtml, and blindFetch.

use crate::html_dom::{parse_html_sanitized, Document};
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_json::{json_parse, json_stringify};
use crate::reg_vm::{Microtask, RegPromise, RegVm};
use crate::sha256::{hex_encode, sha256};
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::check_egress_url;

pub(crate) fn new_std_ctor(vm: &mut RegVm, host: HostBuiltin, args: &[JsWord]) -> Result<JsWord, JsTrap> {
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
                    if !items.iter().any(|&x| vm.strict_eq(x, v)) { items.push(v); }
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
                if n > 1_048_576 { return Err(JsTrap::HeapLimitExceeded); }
                vec![0u8; n]
            };
            let id = vm.u8arrays.len() as u32;
            vm.u8arrays.push(buf);
            Ok(JsWord::from_u8a_id(id))
        }
        _ => Err(JsTrap::TypeError("unsupported constructor".to_string())),
    }
}

pub(crate) fn call_host_method(
    vm: &mut RegVm,
    host: HostBuiltin,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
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
            _ => Err(JsTrap::TypeError(format!("unknown Zero.{name}"))),
        },
        HostBuiltin::Promise => match name {
            "resolve" => vm.make_resolved_promise(args.first().copied().unwrap_or(JsWord::UNDEFINED)),
            "reject" => {
                vm.check_heap()?;
                let id = vm.promises.len() as u32;
                let value = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                vm.promises.push(RegPromise { settled: true, rejected: true, value, handlers: Vec::new() });
                Ok(JsWord::from_prom_id(id))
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
                } else { vm.alloc_arr(Vec::new()) }
            }
            _ => Err(JsTrap::TypeError(format!("unknown Array.{name}"))),
        },
        HostBuiltin::Document => {
            let arg = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let Some(d) = doc else { return Ok(JsWord::NULL); };
            match name {
                "getElementById" => Ok(d.get_element_by_id(&arg).map_or(JsWord::NULL, |id| JsWord::from_elem_id(id as u32))),
                "querySelector" => Ok(d.query_selector(&arg).map_or(JsWord::NULL, |id| JsWord::from_elem_id(id as u32))),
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
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if let Some(mid) = recv.as_map_id() {
        let k = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        return match name {
            "set" => {
                let v = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                let pos = vm.maps.get(mid as usize).and_then(|m| m.iter().position(|(ek, _)| vm.strict_eq(*ek, k)));
                if let Some(m) = vm.maps.get_mut(mid as usize) {
                    if let Some(i) = pos { if let Some(slot) = m.get_mut(i) { slot.1 = v; } }
                    else { m.push((k, v)); }
                }
                Ok(recv)
            }
            "get" => Ok(vm.maps.get(mid as usize).and_then(|m| m.iter().find(|(ek, _)| vm.strict_eq(*ek, k)).map(|(_, v)| *v)).unwrap_or(JsWord::UNDEFINED)),
            "has" => Ok(JsWord::from_bool(vm.maps.get(mid as usize).is_some_and(|m| m.iter().any(|(ek, _)| vm.strict_eq(*ek, k))))),
            "delete" => {
                let pos = vm.maps.get(mid as usize).and_then(|m| m.iter().position(|(ek, _)| vm.strict_eq(*ek, k)));
                if let (Some(i), Some(m)) = (pos, vm.maps.get_mut(mid as usize)) { let _ = m.remove(i); return Ok(JsWord::TRUE); }
                Ok(JsWord::FALSE)
            }
            "keys" => { let ks = vm.maps.get(mid as usize).map(|m| m.iter().map(|(k, _)| *k).collect()).unwrap_or_default(); vm.alloc_arr(ks) }
            "values" => { let vs = vm.maps.get(mid as usize).map(|m| m.iter().map(|(_, v)| *v).collect()).unwrap_or_default(); vm.alloc_arr(vs) }
            _ => Err(JsTrap::TypeError(format!("unknown Map.{name}"))),
        };
    }
    if let Some(sid) = recv.as_set_id() {
        let v = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        return match name {
            "add" => {
                let has = vm.sets.get(sid as usize).is_some_and(|s| s.iter().any(|&x| vm.strict_eq(x, v)));
                if !has { if let Some(s) = vm.sets.get_mut(sid as usize) { s.push(v); } }
                Ok(recv)
            }
            "has" => Ok(JsWord::from_bool(vm.sets.get(sid as usize).is_some_and(|s| s.iter().any(|&x| vm.strict_eq(x, v))))),
            "delete" => {
                let pos = vm.sets.get(sid as usize).and_then(|s| s.iter().position(|&x| vm.strict_eq(x, v)));
                if let (Some(i), Some(s)) = (pos, vm.sets.get_mut(sid as usize)) { let _ = s.remove(i); return Ok(JsWord::TRUE); }
                Ok(JsWord::FALSE)
            }
            "values" => { let vs = vm.sets.get(sid as usize).cloned().unwrap_or_default(); vm.alloc_arr(vs) }
            _ => Err(JsTrap::TypeError(format!("unknown Set.{name}"))),
        };
    }
    if let Some(pid) = recv.as_prom_id() {
        if name == "then" {
            let cb = args.first().and_then(|w| w.as_func_id()).ok_or_else(|| JsTrap::TypeError("then requires fn".to_string()))?;
            vm.check_heap()?;
            let next_id = vm.promises.len() as u32;
            vm.promises.push(RegPromise { settled: false, rejected: false, value: JsWord::UNDEFINED, handlers: Vec::new() });
            let settled_val = vm.promises.get(pid as usize).and_then(|p| p.settled.then_some(p.value));
            if let Some(v) = settled_val { vm.microtasks.push_back(Microtask { cb_func: cb, arg: v, target_prom: next_id }); }
            else if let Some(p) = vm.promises.get_mut(pid as usize) { p.handlers.push((cb, next_id)); }
            return Ok(JsWord::from_prom_id(next_id));
        }
    }
    if let Some(eid) = recv.as_elem_id() {
        if let Some(d) = doc {
            let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            return match name {
                "setText" => { let _ = d.set_text_content(eid as usize, &a0); Ok(JsWord::UNDEFINED) }
                "getText" => Ok(vm.alloc_str(d.text_content(eid as usize))),
                "setValue" => { let _ = d.set_value(eid as usize, &a0); Ok(JsWord::UNDEFINED) }
                "getValue" => Ok(vm.alloc_str(d.get_value(eid as usize).unwrap_or("").to_string())),
                _ => Err(JsTrap::TypeError(format!("unknown Element.{name}"))),
            };
        }
    }
    Err(JsTrap::TypeError(format!("unknown method {name}")))
}

pub(crate) fn eval_reg_fetch(vm: &mut RegVm, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let url = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    vm.egress_attempts.push(url.clone());
    let clean = check_egress_url(&url, &vm.policy.net)?;
    let body = vm.fixtures.get(&clean).cloned().unwrap_or_else(|| "OK".to_string());
    Ok(vm.alloc_str(body))
}

fn eval_math(vm: &RegVm, name: &str, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let a0 = args.first().map_or(f64::NAN, |&w| vm.to_num(w));
    let out = match name {
        "abs" => a0.abs(), "floor" => a0.floor(), "ceil" => a0.ceil(), "round" => a0.round(),
        "sqrt" => a0.sqrt(), "sin" => a0.sin(), "cos" => a0.cos(), "log" => a0.ln(),
        "trunc" => a0.trunc(), "sign" => if a0 == 0.0 || a0.is_nan() { a0 } else { a0.signum() },
        "pow" => a0.powf(args.get(1).map_or(f64::NAN, |&w| vm.to_num(w))),
        "min" => args.iter().skip(1).fold(a0, |acc, &w| acc.min(vm.to_num(w))),
        "max" => args.iter().skip(1).fold(a0, |acc, &w| acc.max(vm.to_num(w))),
        _ => return Err(JsTrap::TypeError(format!("unknown Math.{name}"))),
    };
    Ok(JsWord::from_num(out))
}
