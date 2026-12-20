use crate::constants::vm_sentinels::{KEY_ITER_DONE, KEY_KIND};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_intrinsics::reg_webapi::{attach_promise_finally, try_call_webapi_method};
use crate::reg_intrinsics::{alloc_builtin_iter, normalize_builtin_method_name};
use crate::reg_vm::{Microtask, NativeFn, PromHandler, RegVm};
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
                let pairs = coll_live_pairs(vm, is_map, id);
                vm.with_pinned_scope(|vm| {
                    vm.pin_slice(&[a0, a1, recv]);
                    for &(k, v) in &pairs {
                        vm.pin_gc_word(k);
                        vm.pin_gc_word(v);
                    }
                    for (k, v) in pairs {
                        let _ = vm.call_word(a0, a1, &[v, k, recv], doc.as_deref_mut())?;
                    }
                    Ok(JsWord::UNDEFINED)
                })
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
    if let Some(res) = super::typed_array_methods::try_call_typed_array_method(
        vm,
        recv,
        name,
        args,
        doc.as_deref_mut(),
    )? {
        return Ok(res);
    }
    if let Some(pid) = recv.as_prom_id() {
        if name == "finally" {
            return attach_promise_finally(vm, pid, args.first().copied());
        }
        if name == "then" || name == "catch" {
            let is_callable = |w: &JsWord| vm.is_callable_word(*w);
            let (on_fulfilled, on_rejected) = if name == "then" {
                (
                    args.first().copied().filter(is_callable),
                    args.get(1).copied().filter(is_callable),
                )
            } else {
                (None, args.first().copied().filter(is_callable))
            };
            let settled = vm
                .promises
                .get(pid as usize)
                .and_then(|p| p.settled.then_some((p.rejected, p.value)));
            if let Some(species) = resolve_promise_species(vm, recv, doc.as_deref_mut())? {
                let cap_w = vm.alloc_obj(None)?;
                let cap_oid = cap_w.as_obj_id().ok_or(JsTrap::HeapLimitExceeded)?;
                let exec_fn = vm.alloc_native(NativeFn::PromCapExecutor(cap_oid))?;
                let res_prom = vm.new_call(species, &[exec_fn], doc.as_deref_mut())?;
                let res_fn = vm
                    .get_obj_prop_by_name(cap_oid, "r")
                    .unwrap_or(JsWord::UNDEFINED);
                let rej_fn = vm
                    .get_obj_prop_by_name(cap_oid, "j")
                    .unwrap_or(JsWord::UNDEFINED);
                if !vm.is_callable_word(res_fn) || !vm.is_callable_word(rej_fn) {
                    return Err(JsTrap::TypeError(
                        "Promise resolve or reject function is not callable".to_string(),
                    ));
                }
                let ful_react = vm.alloc_native(NativeFn::PromCapReaction {
                    user_cb: on_fulfilled,
                    is_reject: false,
                    resolve: res_fn,
                    reject: rej_fn,
                })?;
                let rej_react = vm.alloc_native(NativeFn::PromCapReaction {
                    user_cb: on_rejected,
                    is_reject: true,
                    resolve: res_fn,
                    reject: rej_fn,
                })?;
                if let Some((rejected, value)) = settled {
                    let cb = if rejected { rej_react } else { ful_react };
                    vm.microtasks.push_back(Microtask {
                        cb: Some(cb),
                        arg: value,
                        is_reject: rejected,
                        target_prom: None,
                    });
                } else if let Some(p) = vm.promises.get_mut(pid as usize) {
                    p.handlers.push(PromHandler {
                        on_fulfilled: Some(ful_react),
                        on_rejected: Some(rej_react),
                        target_prom: u32::MAX,
                    });
                }
                return Ok(res_prom);
            }
            let next_id = vm.make_pending_promise()?;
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

pub(crate) fn resolve_promise_species_ctor(
    vm: &mut RegVm,
    recv: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let prom_host = JsWord::from_host(HostBuiltin::Promise);
    let ctor = vm.get_prop_by_name_val(recv, "constructor", doc.as_deref_mut())?;
    if ctor == JsWord::UNDEFINED || ctor == prom_host {
        return Ok(prom_host);
    }
    if !RegVm::is_non_prim(ctor) {
        return Err(JsTrap::TypeError(
            "Promise constructor is not an object".to_string(),
        ));
    }
    let sp_w = vm
        .get_symbol_static_prop("species")?
        .unwrap_or(JsWord::UNDEFINED);
    let sp_key = vm.format_word(sp_w);
    let species = vm.get_prop_by_name_val(ctor, &sp_key, doc)?;
    if species.is_nullish() {
        return Ok(prom_host);
    }
    if !vm.is_callable_word(species) {
        return Err(JsTrap::TypeError(
            "Promise species is not a constructor".to_string(),
        ));
    }
    Ok(species)
}

fn resolve_promise_species(
    vm: &mut RegVm,
    recv: JsWord,
    doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    if vm.get_callable_props_oid(recv).is_none() {
        return Ok(None);
    }
    let species = resolve_promise_species_ctor(vm, recv, doc)?;
    let prom_host = JsWord::from_host(HostBuiltin::Promise);
    Ok((species != prom_host).then_some(species))
}
