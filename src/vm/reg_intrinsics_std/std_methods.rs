use crate::constants::vm_sentinels::{KEY_ITER_DONE, KEY_KIND};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_intrinsics::reg_webapi::{
    attach_promise_finally, try_call_webapi_method, webapi_u8a_subarray,
};
use crate::reg_intrinsics::{alloc_builtin_iter, normalize_builtin_method_name};
use crate::reg_vm::{Microtask, PromHandler, RegVm};
use crate::zero_js_ast::JsTrap;

use super::collections_ht::{coll_live_pairs, ht_delete, ht_lookup, ht_upsert};
use super::elem_methods::{call_elem_std_method, is_elem_webapi_native_method};
use super::host_ctors::{call_object_proto_method, is_object_proto_method};
use super::math_prom::{format_i128_radix, format_number_locale};

pub(crate) fn call_std_obj_method(
    vm: &mut RegVm,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    call_std_obj_method_inner(vm, recv, name, args, doc, true)
}

pub(crate) fn call_std_obj_method_native(
    vm: &mut RegVm,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    call_std_obj_method_inner(vm, recv, name, args, doc, false)
}

fn call_std_obj_method_inner(
    vm: &mut RegVm,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
    allow_ce_webapi_override: bool,
) -> Result<JsWord, JsTrap> {
    let name = normalize_builtin_method_name(name);
    if let Some((is_map, id)) = recv
        .as_map_id()
        .map(|m| (true, m))
        .or_else(|| recv.as_set_id().map(|s| (false, s)))
    {
        let a0 = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        let a1 = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
        return match (is_map, name) {
            (true, "set") | (false, "add") => {
                ht_upsert(vm, is_map, id, a0, a1);
                Ok(recv)
            }
            (true, "get") => Ok(ht_lookup(vm, true, id, a0)
                .and_then(|(_, ei)| {
                    vm.maps
                        .get(id as usize)
                        .and_then(|m| m.get(ei))
                        .map(|(_, v)| *v)
                })
                .unwrap_or(JsWord::UNDEFINED)),
            (_, "has") => Ok(JsWord::from_bool(ht_lookup(vm, is_map, id, a0).is_some())),
            (_, "delete") => Ok(JsWord::from_bool(ht_delete(vm, is_map, id, a0))),
            (_, "clear") => {
                if is_map {
                    if let Some(m) = vm.maps.get_mut(id as usize) {
                        m.clear();
                    }
                    vm.map_ht.remove(&id);
                } else {
                    if let Some(s) = vm.sets.get_mut(id as usize) {
                        s.clear();
                    }
                    vm.set_ht.remove(&id);
                }
                Ok(JsWord::UNDEFINED)
            }
            (_, "keys") => {
                let items: Vec<JsWord> = coll_live_pairs(vm, is_map, id)
                    .into_iter()
                    .map(|(k, _)| k)
                    .collect();
                alloc_builtin_iter(vm, items)
            }
            (_, "values") => {
                let items: Vec<JsWord> = coll_live_pairs(vm, is_map, id)
                    .into_iter()
                    .map(|(_, v)| v)
                    .collect();
                alloc_builtin_iter(vm, items)
            }
            (_, "entries") => {
                let mut out = Vec::new();
                for (k, v) in coll_live_pairs(vm, is_map, id) {
                    out.push(vm.alloc_arr(vec![k, v])?);
                }
                alloc_builtin_iter(vm, out)
            }
            (_, "Symbol(Symbol.iterator)") => {
                let pairs = coll_live_pairs(vm, is_map, id);
                let mut out = Vec::with_capacity(pairs.len());
                for (k, v) in pairs {
                    out.push(if is_map { vm.alloc_arr(vec![k, v])? } else { k });
                }
                alloc_builtin_iter(vm, out)
            }
            (_, "forEach") => {
                for (k, v) in coll_live_pairs(vm, is_map, id) {
                    let _ = vm.call_word(a0, a1, &[v, k, recv], doc.as_deref_mut())?;
                }
                Ok(JsWord::UNDEFINED)
            }
            _ if is_object_proto_method(name) => {
                call_object_proto_method(vm, recv, name, args, doc)
            }
            _ => Err(JsTrap::TypeError(format!(
                "unknown {}.{name}",
                if is_map { "Map" } else { "Set" }
            ))),
        };
    }
    if let Some(uid) = recv.as_u8a_id() {
        let len = vm.u8arrays.get(uid as usize).map_or(0, Vec::len);
        let norm_u8_idx = |raw: JsWord, def: usize| -> usize {
            if raw == JsWord::UNDEFINED {
                return def;
            }
            let n = vm.to_num(raw);
            let i = if n.is_nan() { 0 } else { n.trunc() as isize };
            let r = if i < 0 {
                (len as isize).saturating_add(i)
            } else {
                i
            };
            if r < 0 {
                0
            } else if r as usize > len {
                len
            } else {
                r as usize
            }
        };
        return match name {
            "slice" => {
                let s = norm_u8_idx(args.first().copied().unwrap_or(JsWord::UNDEFINED), 0);
                let e = norm_u8_idx(args.get(1).copied().unwrap_or(JsWord::UNDEFINED), len);
                let out = if s < e {
                    vm.u8arrays
                        .get(uid as usize)
                        .and_then(|u| u.get(s..e))
                        .unwrap_or(&[])
                        .to_vec()
                } else {
                    Vec::new()
                };
                vm.alloc_u8a(out)
            }
            "subarray" => {
                let s = norm_u8_idx(args.first().copied().unwrap_or(JsWord::UNDEFINED), 0);
                let e = norm_u8_idx(args.get(1).copied().unwrap_or(JsWord::UNDEFINED), len);
                webapi_u8a_subarray(vm, uid, s, e)
            }
            "fill" => {
                let val = (args.first().map_or(0.0, |&w| vm.to_num(w)) as i32 & 0xFF) as u8;
                let s = norm_u8_idx(args.get(1).copied().unwrap_or(JsWord::UNDEFINED), 0);
                let e = norm_u8_idx(args.get(2).copied().unwrap_or(JsWord::UNDEFINED), len);
                if s < e {
                    if let Some(slice) = vm
                        .u8arrays
                        .get_mut(uid as usize)
                        .and_then(|u| u.get_mut(s..e))
                    {
                        slice.fill(val);
                    }
                }
                Ok(recv)
            }
            "map" | "filter" | "forEach" => {
                let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                let this_arg = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                let bytes = vm.u8arrays.get(uid as usize).cloned().unwrap_or_default();
                let mut out = Vec::new();
                for (i, &b) in bytes.iter().enumerate() {
                    let bw = JsWord::from_int(i32::from(b));
                    let res = vm.call_word(
                        cb,
                        this_arg,
                        &[bw, JsWord::from_int(i as i32), recv],
                        doc.as_deref_mut(),
                    )?;
                    if name == "map" {
                        out.push((vm.to_num(res) as i32 & 0xFF) as u8);
                    } else if name == "filter" && vm.is_truthy(res) {
                        out.push(b);
                    }
                }
                if name == "forEach" {
                    Ok(JsWord::UNDEFINED)
                } else {
                    vm.alloc_u8a(out)
                }
            }
            "reduce" => {
                let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                let bytes = vm.u8arrays.get(uid as usize).cloned().unwrap_or_default();
                let (mut acc, start) = if args.len() >= 2 {
                    (args[1], 0)
                } else if let Some(&first) = bytes.first() {
                    (JsWord::from_int(i32::from(first)), 1)
                } else {
                    return Err(JsTrap::TypeError(
                        "Reduce of empty Uint8Array with no initial value".to_string(),
                    ));
                };
                for (i, &b) in bytes.iter().enumerate().skip(start) {
                    acc = vm.call_word(
                        cb,
                        JsWord::UNDEFINED,
                        &[
                            acc,
                            JsWord::from_int(i32::from(b)),
                            JsWord::from_int(i as i32),
                            recv,
                        ],
                        doc.as_deref_mut(),
                    )?;
                }
                Ok(acc)
            }
            "set" => {
                let off = args
                    .get(1)
                    .map_or(0usize, |&w| vm.to_num(w).max(0.0) as usize);
                let src: Vec<u8> = if let Some(suid) = args.first().and_then(|w| w.as_u8a_id()) {
                    vm.u8arrays.get(suid as usize).cloned().unwrap_or_default()
                } else if let Some(aid) = args.first().and_then(|w| w.as_arr_id()) {
                    vm.arrays
                        .get(aid as usize)
                        .map(|a| {
                            a.iter()
                                .map(|&w| (vm.to_num(w) as i32 & 0xFF) as u8)
                                .collect()
                        })
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                if let Some(dst) = vm.u8arrays.get_mut(uid as usize) {
                    let end = off.saturating_add(src.len()).min(dst.len());
                    if off < end {
                        if let (Some(d), Some(s)) = (dst.get_mut(off..end), src.get(..end - off))
                        {
                            d.copy_from_slice(s);
                        }
                    }
                }
                Ok(JsWord::UNDEFINED)
            }
            "indexOf" | "includes" => {
                let needle = args
                    .first()
                    .map_or(0, |&w| (vm.to_num(w) as i32 & 0xFF) as u8);
                let from = norm_u8_idx(args.get(1).copied().unwrap_or(JsWord::UNDEFINED), 0);
                let pos = vm
                    .u8arrays
                    .get(uid as usize)
                    .and_then(|u| u.get(from..))
                    .and_then(|s| s.iter().position(|&b| b == needle))
                    .map(|p| from + p);
                Ok(if name == "includes" {
                    JsWord::from_bool(pos.is_some())
                } else {
                    JsWord::from_int(pos.map_or(-1, |p| p as i32))
                })
            }
            "join" => {
                let sep = args
                    .first()
                    .filter(|&&w| w != JsWord::UNDEFINED)
                    .map_or_else(|| ",".to_string(), |&w| vm.format_word(w));
                let joined = vm
                    .u8arrays
                    .get(uid as usize)
                    .map(|u| {
                        u.iter()
                            .map(|b| b.to_string())
                            .collect::<Vec<_>>()
                            .join(&sep)
                    })
                    .unwrap_or_default();
                Ok(vm.alloc_str(joined))
            }
            "Symbol(Symbol.iterator)" => {
                let items: Vec<JsWord> = vm
                    .u8arrays
                    .get(uid as usize)
                    .map(|u| u.iter().map(|&b| JsWord::from_int(i32::from(b))).collect())
                    .unwrap_or_default();
                alloc_builtin_iter(vm, items)
            }
            _ if is_object_proto_method(name) => {
                call_object_proto_method(vm, recv, name, args, doc)
            }
            _ => Err(JsTrap::TypeError(format!("unknown Uint8Array.{name}"))),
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
            let settled = vm
                .promises
                .get(pid as usize)
                .and_then(|p| p.settled.then_some((p.rejected, p.value)));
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
    if let Some(oid) = recv.as_obj_id() {
        if matches!(
            name,
            "setTime"
                | "setMilliseconds"
                | "setUTCMilliseconds"
                | "setSeconds"
                | "setUTCSeconds"
                | "setMinutes"
                | "setUTCMinutes"
                | "setHours"
                | "setUTCHours"
                | "setDate"
                | "setUTCDate"
                | "setMonth"
                | "setUTCMonth"
                | "setFullYear"
                | "setUTCFullYear"
                | "setYear"
        ) && (vm
            .get_obj_prop_by_name(oid, crate::constants::webapi::KEY_DATE_MS)
            .is_some()
            || vm.get_obj_prop_by_name(oid, "__date_ms").is_some())
        {
            return vm.exec_date_method(recv, name, args);
        }
    }
    let skip_ce_webapi = !allow_ce_webapi_override
        && recv.as_elem_id().is_some()
        && !is_elem_webapi_native_method(name);
    if !skip_ce_webapi {
        if let Some(res) = try_call_webapi_method(vm, recv, name, args, doc.as_deref_mut())? {
            return Ok(res);
        }
    }
    if recv.is_number() {
        let n = vm.to_num(recv);
        return match name {
            "toFixed" => {
                let d = args.first().map_or(0.0, |&w| vm.to_num(w));
                let digits = if d.is_finite() && d >= 0.0 {
                    d.trunc() as usize
                } else {
                    0
                };
                if digits > 100 {
                    return Err(JsTrap::TypeError(
                        "toFixed() digits argument out of range".to_string(),
                    ));
                }
                let out = if !n.is_finite() {
                    if n.is_nan() {
                        "NaN".to_string()
                    } else if n.is_sign_negative() {
                        "-Infinity".to_string()
                    } else {
                        "Infinity".to_string()
                    }
                } else {
                    let v = if n == 0.0 { 0.0 } else { n };
                    format!("{v:.digits$}")
                };
                Ok(vm.alloc_str(out))
            }
            "toString" => {
                let radix = args
                    .first()
                    .copied()
                    .filter(|&w| w != JsWord::UNDEFINED)
                    .map_or(10, |w| vm.to_num(w) as i32);
                if radix == 10 {
                    return Ok(vm.alloc_str(vm.format_word(recv)));
                }
                if !(2..=36).contains(&radix) {
                    return Err(JsTrap::TypeError(
                        "toString() radix must be between 2 and 36".to_string(),
                    ));
                }
                if !n.is_finite() {
                    return Ok(vm.alloc_str(vm.format_word(recv)));
                }
                let neg = n < 0.0;
                let mut val = n.abs().trunc() as u64;
                if val == 0 {
                    return Ok(vm.alloc_str("0".to_string()));
                }
                const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
                let r = radix as u64;
                let mut buf = Vec::new();
                while val > 0 {
                    if let Some(&ch) = DIGITS.get((val % r) as usize) {
                        buf.push(ch as char);
                    }
                    val /= r;
                }
                if neg {
                    buf.push('-');
                }
                buf.reverse();
                Ok(vm.alloc_str(buf.into_iter().collect()))
            }
            "toPrecision" => {
                let prec = args
                    .first()
                    .copied()
                    .filter(|&w| w != JsWord::UNDEFINED)
                    .map(|w| vm.to_num(w).max(1.0) as usize);
                let out = match prec {
                    None => vm.format_word(recv),
                    Some(_) if !n.is_finite() => vm.format_word(recv),
                    Some(p) => format!("{:.*}", p.min(21).saturating_sub(1), n),
                };
                Ok(vm.alloc_str(out))
            }
            "toExponential" => {
                let d = args
                    .first()
                    .copied()
                    .filter(|&w| w != JsWord::UNDEFINED)
                    .map_or(0usize, |w| vm.to_num(w).max(0.0).min(20.0) as usize);
                let out = if !n.is_finite() {
                    vm.format_word(recv)
                } else {
                    format!("{n:.d$e}")
                };
                Ok(vm.alloc_str(out))
            }
            "valueOf" => Ok(recv),
            "toLocaleString" => {
                let raw = vm.format_word(recv);
                Ok(vm.alloc_str(format_number_locale(raw, n)))
            }
            _ if is_object_proto_method(name) => {
                call_object_proto_method(vm, recv, name, args, doc)
            }
            _ => Err(JsTrap::TypeError(format!("unknown Number.{name}"))),
        };
    }
    if let Some(bid) = recv.as_bigint_id() {
        let v = vm.bigint_val(bid);
        return match name {
            "toString" => {
                let radix = args
                    .first()
                    .copied()
                    .filter(|&w| w != JsWord::UNDEFINED)
                    .map_or(10, |w| vm.to_num(w) as i32);
                if !(2..=36).contains(&radix) {
                    return Err(JsTrap::TypeError(
                        "toString() radix must be between 2 and 36".to_string(),
                    ));
                }
                Ok(vm.alloc_str(format_i128_radix(v, radix as u32)))
            }
            "valueOf" => Ok(recv),
            "toLocaleString" => Ok(vm.alloc_str(v.to_string())),
            _ if is_object_proto_method(name) => {
                call_object_proto_method(vm, recv, name, args, doc)
            }
            _ => Err(JsTrap::TypeError(format!("unknown BigInt.{name}"))),
        };
    }
    if recv.is_bool() {
        return match name {
            "toString" => Ok(vm.alloc_str(
                if recv == JsWord::TRUE {
                    "true"
                } else {
                    "false"
                }
                .to_string(),
            )),
            "valueOf" => Ok(recv),
            _ if is_object_proto_method(name) => {
                call_object_proto_method(vm, recv, name, args, doc)
            }
            _ => Err(JsTrap::TypeError(format!("unknown Boolean.{name}"))),
        };
    }
    if recv.as_elem_id().is_some() && is_object_proto_method(name) {
        return call_object_proto_method(vm, recv, name, args, doc);
    }
    if let Some(eid) = recv.as_elem_id() {
        return call_elem_std_method(vm, recv, eid, name, args, doc);
    }
    if name == "return" && recv.as_obj_id().is_some() {
        vm.set_obj_prop_name(recv, KEY_ITER_DONE, JsWord::TRUE)?;
        let res = vm.alloc_obj(None)?;
        vm.set_obj_prop_name(
            res,
            "value",
            args.first().copied().unwrap_or(JsWord::UNDEFINED),
        )?;
        vm.set_obj_prop_name(res, "done", JsWord::TRUE)?;
        return Ok(res);
    }
    if !recv.is_nullish()
        && (recv.as_obj_id().is_some()
            || recv.as_prom_id().is_some()
            || recv.as_class_id().is_some()
            || recv.as_func_id().is_some()
            || recv.as_nat_id().is_some())
        && is_object_proto_method(name)
    {
        return call_object_proto_method(vm, recv, name, args, doc);
    }
    let kind_or_recv = recv
        .as_obj_id()
        .and_then(|oid| vm.get_obj_prop_by_name(oid, KEY_KIND))
        .map(|w| vm.format_word(w))
        .unwrap_or_else(|| vm.format_word(recv));
    let short: String = kind_or_recv.chars().take(48).collect();
    Err(JsTrap::TypeError(format!(
        "unknown method {name} on {short}"
    )))
}
