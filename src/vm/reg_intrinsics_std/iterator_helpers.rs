//! ES2025 Iterator Helpers (`Iterator`, `%IteratorPrototype%`, `%IteratorHelper%`),
//! `Object.groupBy`, and `Map.groupBy`. All `%IteratorHelper%` state lives in
//! GC-traced JS object slots (`KEY_IH_*`); zero untraced Rust state is held.

use crate::constants::vm_sentinels::SENTINEL_CHAR;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::webapi::webapi_readable_stream::alloc_iter_result;
use crate::zero_js_ast::JsTrap;

use super::collections_ht::{ht_lookup, ht_upsert};

const KEY_IH_OP: &str = "\x01ih_op";
const KEY_IH_UPSTREAM: &str = "\x01ih_up";
const KEY_IH_IDX: &str = "\x01ih_idx";
const KEY_IH_CB: &str = "\x01ih_cb";
const KEY_IH_REM: &str = "\x01ih_rem";
const KEY_IH_INNER: &str = "\x01ih_inner";
const KEY_IH_INNER_IDX: &str = "\x01ih_iidx";
const KEY_IH_DONE: &str = "\x01ih_done";

const OP_FROM: i32 = 0;
const OP_MAP: i32 = 1;
const OP_FILTER: i32 = 2;
const OP_TAKE: i32 = 3;
const OP_DROP: i32 = 4;
const OP_FLAT_MAP: i32 = 5;

const MAX_ITER_STEPS: usize = 1_048_576;

fn is_non_sym_str(vm: &RegVm, w: JsWord) -> bool {
    w.as_str_id().is_some_and(|sid| !vm.sym_descs.contains_key(&sid))
}

fn is_fast_iter_word(vm: &RegVm, w: JsWord) -> bool {
    w.as_arr_id().is_some() || is_non_sym_str(vm, w) || w.as_u8a_id().is_some()
}

fn inherits_iterator_proto(vm: &mut RegVm, w: JsWord) -> Result<bool, JsTrap> {
    if !RegVm::is_non_prim(w) {
        return Ok(false);
    }
    let Some(target_oid) = vm.resolve_iterator_proto_oid(0)? else {
        return Ok(false);
    };
    let mut cur = w;
    for _ in 0..32 {
        let next = vm.resolve_dunder_proto_read(cur, None)?;
        if next.as_obj_id() == Some(target_oid) {
            return Ok(true);
        }
        if next.is_nullish() || next == cur {
            break;
        }
        cur = next;
    }
    Ok(false)
}

fn iterator_close_quiet(vm: &mut RegVm, iter: JsWord, doc: Option<&mut Document>) {
    if !RegVm::is_non_prim(iter) {
        return;
    }
    vm.with_pinned_scope(|vm| {
        vm.pin_gc_word(iter);
        if let Ok(ret_fn) = vm.get_prop_by_name_val(iter, "return", None) {
            if vm.is_callable_word(ret_fn) {
                let _ = vm.call_word(ret_fn, iter, &[], doc);
            }
        }
    });
}

fn pull_iter_step(
    vm: &mut RegVm,
    iter: JsWord,
    idx: i32,
    mut doc: Option<&mut Document>,
) -> Result<(bool, JsWord), JsTrap> {
    if is_fast_iter_word(vm, iter) {
        let ok = vm.eval_iter_step(iter, JsWord::from_int(idx), doc)?;
        return Ok((!ok, vm.iter_cur_val));
    }
    vm.with_pinned_scope(|vm| {
        vm.pin_gc_word(iter);
        let next_fn = vm.get_prop_by_name_val(iter, "next", doc.as_deref_mut())?;
        if !vm.is_callable_word(next_fn) {
            return Err(JsTrap::TypeError("Iterator .next is not a function".to_string()));
        }
        vm.pin_gc_word(next_fn);
        let step = vm.call_word(next_fn, iter, &[], doc.as_deref_mut())?;
        if !RegVm::is_non_prim(step) {
            return Err(JsTrap::TypeError("Iterator result is not an object".to_string()));
        }
        vm.pin_gc_word(step);
        let done_w = vm.get_prop_by_name_val(step, "done", doc.as_deref_mut())?;
        if vm.is_truthy(done_w) {
            return Ok((true, JsWord::UNDEFINED));
        }
        let val = vm.get_prop_by_name_val(step, "value", doc)?;
        Ok((false, val))
    })
}

fn alloc_iter_helper(
    vm: &mut RegVm,
    op: i32,
    upstream: JsWord,
    cb: JsWord,
    rem: f64,
) -> Result<JsWord, JsTrap> {
    let proto_oid = vm.resolve_iter_helper_proto_oid(0)?;
    let h = vm.alloc_obj_with_proto(None, proto_oid, false, false)?;
    vm.set_obj_prop_name(h, KEY_IH_OP, JsWord::from_int(op))?;
    vm.set_obj_prop_name(h, KEY_IH_UPSTREAM, upstream)?;
    vm.set_obj_prop_name(h, KEY_IH_IDX, JsWord::from_int(0))?;
    vm.set_obj_prop_name(h, KEY_IH_CB, cb)?;
    vm.set_obj_prop_name(h, KEY_IH_REM, JsWord::from_num(rem))?;
    vm.set_obj_prop_name(h, KEY_IH_INNER, JsWord::UNDEFINED)?;
    vm.set_obj_prop_name(h, KEY_IH_INNER_IDX, JsWord::from_int(0))?;
    vm.set_obj_prop_name(h, KEY_IH_DONE, JsWord::FALSE)?;
    Ok(h)
}

fn get_iterator_flattenable(
    vm: &mut RegVm,
    obj: JsWord,
    allow_strings: bool,
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if is_non_sym_str(vm, obj) {
        if !allow_strings {
            return Err(JsTrap::TypeError("Iterator value is not an object".to_string()));
        }
        return Ok(obj);
    }
    if !RegVm::is_non_prim(obj) {
        return Err(JsTrap::TypeError("Iterator value is not an object".to_string()));
    }
    let sym_w = vm
        .get_symbol_static_prop("iterator")?
        .unwrap_or(JsWord::UNDEFINED);
    let method = vm.get_index_word(obj, sym_w, false, doc.as_deref_mut())?;
    let iter = if method.is_nullish() {
        obj
    } else {
        if !vm.is_callable_word(method) {
            return Err(JsTrap::TypeError("@@iterator is not a function".to_string()));
        }
        let res = vm.with_pinned_scope(|vm| {
            vm.pin_slice(&[obj, method]);
            vm.call_word(method, obj, &[], doc)
        })?;
        if !RegVm::is_non_prim(res) {
            return Err(JsTrap::TypeError("Iterator result is not an object".to_string()));
        }
        res
    };
    Ok(iter)
}

pub(crate) fn iterator_from(
    vm: &mut RegVm,
    arg: JsWord,
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let iter = get_iterator_flattenable(vm, arg, true, doc)?;
    if !is_non_sym_str(vm, iter) && inherits_iterator_proto(vm, iter)? {
        return Ok(iter);
    }
    alloc_iter_helper(vm, OP_FROM, iter, JsWord::UNDEFINED, 0.0)
}

fn parse_nonneg_limit(vm: &mut RegVm, w: JsWord) -> Result<f64, JsTrap> {
    if w.as_bigint_id().is_some() {
        return Err(JsTrap::TypeError("Cannot convert BigInt to number".to_string()));
    }
    let n = vm.to_num(w);
    if n.is_nan() || n < 0.0 {
        return vm.throw_error_kind("RangeError", "Iterator limit must be non-negative");
    }
    if n.is_infinite() {
        Ok(f64::INFINITY)
    } else {
        Ok(n.trunc())
    }
}

pub(crate) fn exec_iter_helper_next(
    vm: &mut RegVm,
    this_val: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(oid) = this_val.as_obj_id() else {
        return Err(JsTrap::TypeError("IteratorHelper.next called on non-object".to_string()));
    };
    let Some(op_w) = vm.get_obj_prop_by_name(oid, KEY_IH_OP) else {
        return Err(JsTrap::TypeError("Method IteratorHelper.next called on incompatible receiver".to_string()));
    };
    if vm.get_obj_prop_by_name(oid, KEY_IH_DONE) == Some(JsWord::TRUE) {
        return alloc_iter_result(vm, JsWord::UNDEFINED, true);
    }
    let op = op_w.as_int().unwrap_or(-1);
    let upstream = vm.get_obj_prop_by_name(oid, KEY_IH_UPSTREAM).unwrap_or(JsWord::UNDEFINED);
    let cb = vm.get_obj_prop_by_name(oid, KEY_IH_CB).unwrap_or(JsWord::UNDEFINED);
    let mut idx = vm.get_obj_prop_by_name(oid, KEY_IH_IDX).and_then(|w| w.as_int()).unwrap_or(0);
    let mut rem = vm.get_obj_prop_by_name(oid, KEY_IH_REM).map_or(0.0, |w| vm.to_num(w));

    match op {
        OP_FROM => {
            let (done, val) = pull_iter_step(vm, upstream, idx, doc)?;
            if done {
                vm.set_obj_prop_name(this_val, KEY_IH_DONE, JsWord::TRUE)?;
                return alloc_iter_result(vm, JsWord::UNDEFINED, true);
            }
            vm.set_obj_prop_name(this_val, KEY_IH_IDX, JsWord::from_int(idx.saturating_add(1)))?;
            alloc_iter_result(vm, val, false)
        }
        OP_MAP => vm.with_pinned_scope(|vm| {
            vm.pin_slice(&[this_val, upstream, cb]);
            let (done, val) = pull_iter_step(vm, upstream, idx, doc.as_deref_mut())?;
            if done {
                vm.set_obj_prop_name(this_val, KEY_IH_DONE, JsWord::TRUE)?;
                return alloc_iter_result(vm, JsWord::UNDEFINED, true);
            }
            vm.pin_gc_word(val);
            vm.set_obj_prop_name(this_val, KEY_IH_IDX, JsWord::from_int(idx.saturating_add(1)))?;
            let mapped = match vm.call_word(cb, JsWord::UNDEFINED, &[val, JsWord::from_int(idx)], doc.as_deref_mut()) {
                Ok(v) => v,
                Err(e) => {
                    vm.set_obj_prop_name(this_val, KEY_IH_DONE, JsWord::TRUE)?;
                    iterator_close_quiet(vm, upstream, doc);
                    return Err(e);
                }
            };
            alloc_iter_result(vm, mapped, false)
        }),
        OP_FILTER => vm.with_pinned_scope(|vm| {
            vm.pin_slice(&[this_val, upstream, cb]);
            let val_slot = vm.pin_slot(JsWord::UNDEFINED);
            for _ in 0..MAX_ITER_STEPS {
                let (done, val) = pull_iter_step(vm, upstream, idx, doc.as_deref_mut())?;
                if done {
                    vm.set_obj_prop_name(this_val, KEY_IH_DONE, JsWord::TRUE)?;
                    return alloc_iter_result(vm, JsWord::UNDEFINED, true);
                }
                vm.set_pinned_slot(val_slot, val);
                let cur_idx = idx;
                idx = idx.saturating_add(1);
                vm.set_obj_prop_name(this_val, KEY_IH_IDX, JsWord::from_int(idx))?;
                let keep = match vm.call_word(cb, JsWord::UNDEFINED, &[val, JsWord::from_int(cur_idx)], doc.as_deref_mut()) {
                    Ok(v) => v,
                    Err(e) => {
                        vm.set_obj_prop_name(this_val, KEY_IH_DONE, JsWord::TRUE)?;
                        iterator_close_quiet(vm, upstream, doc);
                        return Err(e);
                    }
                };
                if vm.is_truthy(keep) {
                    return alloc_iter_result(vm, val, false);
                }
            }
            Err(JsTrap::HeapLimitExceeded)
        }),
        OP_TAKE => {
            if rem <= 0.0 {
                vm.set_obj_prop_name(this_val, KEY_IH_DONE, JsWord::TRUE)?;
                iterator_close_quiet(vm, upstream, doc);
                return alloc_iter_result(vm, JsWord::UNDEFINED, true);
            }
            let (done, val) = pull_iter_step(vm, upstream, idx, doc.as_deref_mut())?;
            if done {
                vm.set_obj_prop_name(this_val, KEY_IH_DONE, JsWord::TRUE)?;
                return alloc_iter_result(vm, JsWord::UNDEFINED, true);
            }
            if rem.is_finite() {
                rem -= 1.0;
                vm.set_obj_prop_name(this_val, KEY_IH_REM, JsWord::from_num(rem))?;
            }
            vm.set_obj_prop_name(this_val, KEY_IH_IDX, JsWord::from_int(idx.saturating_add(1)))?;
            alloc_iter_result(vm, val, false)
        }
        OP_DROP => {
            while rem > 0.0 {
                let (done, _) = pull_iter_step(vm, upstream, idx, doc.as_deref_mut())?;
                if done {
                    vm.set_obj_prop_name(this_val, KEY_IH_DONE, JsWord::TRUE)?;
                    return alloc_iter_result(vm, JsWord::UNDEFINED, true);
                }
                idx = idx.saturating_add(1);
                if rem.is_finite() {
                    rem -= 1.0;
                }
            }
            vm.set_obj_prop_name(this_val, KEY_IH_REM, JsWord::from_num(0.0))?;
            let (done, val) = pull_iter_step(vm, upstream, idx, doc)?;
            if done {
                vm.set_obj_prop_name(this_val, KEY_IH_DONE, JsWord::TRUE)?;
                return alloc_iter_result(vm, JsWord::UNDEFINED, true);
            }
            vm.set_obj_prop_name(this_val, KEY_IH_IDX, JsWord::from_int(idx.saturating_add(1)))?;
            alloc_iter_result(vm, val, false)
        }
        OP_FLAT_MAP => vm.with_pinned_scope(|vm| {
            vm.pin_slice(&[this_val, upstream, cb]);
            let val_slot = vm.pin_slot(JsWord::UNDEFINED);
            let mapped_slot = vm.pin_slot(JsWord::UNDEFINED);
            for _ in 0..MAX_ITER_STEPS {
                let inner = vm.get_obj_prop_by_name(oid, KEY_IH_INNER).unwrap_or(JsWord::UNDEFINED);
                if inner != JsWord::UNDEFINED {
                    let iidx = vm.get_obj_prop_by_name(oid, KEY_IH_INNER_IDX).and_then(|w| w.as_int()).unwrap_or(0);
                    let (idone, ival) = pull_iter_step(vm, inner, iidx, doc.as_deref_mut())?;
                    if !idone {
                        vm.set_obj_prop_name(this_val, KEY_IH_INNER_IDX, JsWord::from_int(iidx.saturating_add(1)))?;
                        return alloc_iter_result(vm, ival, false);
                    }
                    vm.set_obj_prop_name(this_val, KEY_IH_INNER, JsWord::UNDEFINED)?;
                }
                let (done, val) = pull_iter_step(vm, upstream, idx, doc.as_deref_mut())?;
                if done {
                    vm.set_obj_prop_name(this_val, KEY_IH_DONE, JsWord::TRUE)?;
                    return alloc_iter_result(vm, JsWord::UNDEFINED, true);
                }
                vm.set_pinned_slot(val_slot, val);
                let cur_idx = idx;
                idx = idx.saturating_add(1);
                vm.set_obj_prop_name(this_val, KEY_IH_IDX, JsWord::from_int(idx))?;
                let mapped = match vm.call_word(cb, JsWord::UNDEFINED, &[val, JsWord::from_int(cur_idx)], doc.as_deref_mut()) {
                    Ok(v) => v,
                    Err(e) => {
                        vm.set_obj_prop_name(this_val, KEY_IH_DONE, JsWord::TRUE)?;
                        iterator_close_quiet(vm, upstream, doc);
                        return Err(e);
                    }
                };
                vm.set_pinned_slot(mapped_slot, mapped);
                let new_inner = match get_iterator_flattenable(vm, mapped, false, doc.as_deref_mut()) {
                    Ok(it) => it,
                    Err(e) => {
                        vm.set_obj_prop_name(this_val, KEY_IH_DONE, JsWord::TRUE)?;
                        iterator_close_quiet(vm, upstream, doc);
                        return Err(e);
                    }
                };
                vm.set_obj_prop_name(this_val, KEY_IH_INNER, new_inner)?;
                vm.set_obj_prop_name(this_val, KEY_IH_INNER_IDX, JsWord::from_int(0))?;
            }
            Err(JsTrap::HeapLimitExceeded)
        }),
        _ => Err(JsTrap::TypeError("Invalid IteratorHelper state".to_string())),
    }
}

pub(crate) fn call_iterator_proto_method(
    vm: &mut RegVm,
    this_val: JsWord,
    method: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if method == "__static_from" {
        return iterator_from(vm, args.first().copied().unwrap_or(JsWord::UNDEFINED), doc);
    }
    if method == "Symbol(Symbol.iterator)" {
        return Ok(this_val);
    }
    if !RegVm::is_non_prim(this_val) {
        return Err(JsTrap::TypeError(format!(
            "Iterator.prototype.{method} called on non-object"
        )));
    }
    let a0 = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    match method {
        "map" | "filter" | "flatMap" => {
            if !vm.is_callable_word(a0) {
                return Err(JsTrap::TypeError(format!("Iterator.prototype.{method} callback is not a function")));
            }
            let op = match method {
                "map" => OP_MAP,
                "filter" => OP_FILTER,
                _ => OP_FLAT_MAP,
            };
            alloc_iter_helper(vm, op, this_val, a0, 0.0)
        }
        "take" | "drop" => {
            let lim = parse_nonneg_limit(vm, a0)?;
            let op = if method == "take" { OP_TAKE } else { OP_DROP };
            alloc_iter_helper(vm, op, this_val, JsWord::UNDEFINED, lim)
        }
        "toArray" => vm.with_pinned_scope(|vm| {
            vm.pin_gc_word(this_val);
            let mut out = Vec::new();
            for i in 0..MAX_ITER_STEPS {
                let (done, val) = pull_iter_step(vm, this_val, i as i32, doc.as_deref_mut())?;
                if done {
                    return vm.alloc_arr(out);
                }
                vm.pin_gc_word(val);
                out.push(val);
            }
            Err(JsTrap::HeapLimitExceeded)
        }),
        "forEach" => {
            if !vm.is_callable_word(a0) {
                return Err(JsTrap::TypeError("Iterator.prototype.forEach callback is not a function".to_string()));
            }
            vm.with_pinned_scope(|vm| {
                vm.pin_slice(&[this_val, a0]);
                for i in 0..MAX_ITER_STEPS {
                    let (done, val) = pull_iter_step(vm, this_val, i as i32, doc.as_deref_mut())?;
                    if done {
                        return Ok(JsWord::UNDEFINED);
                    }
                    if let Err(e) = vm.call_word(a0, JsWord::UNDEFINED, &[val, JsWord::from_int(i as i32)], doc.as_deref_mut()) {
                        iterator_close_quiet(vm, this_val, doc);
                        return Err(e);
                    }
                }
                Err(JsTrap::HeapLimitExceeded)
            })
        }
        "reduce" => {
            if !vm.is_callable_word(a0) {
                return Err(JsTrap::TypeError("Iterator.prototype.reduce callback is not a function".to_string()));
            }
            vm.with_pinned_scope(|vm| {
                vm.pin_slice(&[this_val, a0]);
                let mut acc = (args.len() >= 2).then(|| args[1]);
                let acc_slot = vm.pin_slot(acc.unwrap_or(JsWord::UNDEFINED));
                for i in 0..MAX_ITER_STEPS {
                    let (done, val) = pull_iter_step(vm, this_val, i as i32, doc.as_deref_mut())?;
                    if done {
                        return acc.ok_or_else(|| {
                            JsTrap::TypeError("Reduce of empty iterator with no initial value".to_string())
                        });
                    }
                    if let Some(prev) = acc {
                        match vm.call_word(a0, JsWord::UNDEFINED, &[prev, val, JsWord::from_int(i as i32)], doc.as_deref_mut()) {
                            Ok(next) => {
                                acc = Some(next);
                                vm.set_pinned_slot(acc_slot, next);
                            }
                            Err(e) => {
                                iterator_close_quiet(vm, this_val, doc);
                                return Err(e);
                            }
                        }
                    } else {
                        acc = Some(val);
                        vm.set_pinned_slot(acc_slot, val);
                    }
                }
                Err(JsTrap::HeapLimitExceeded)
            })
        }
        "some" | "every" | "find" => {
            if !vm.is_callable_word(a0) {
                return Err(JsTrap::TypeError(format!("Iterator.prototype.{method} callback is not a function")));
            }
            vm.with_pinned_scope(|vm| {
                vm.pin_slice(&[this_val, a0]);
                let val_slot = vm.pin_slot(JsWord::UNDEFINED);
                for i in 0..MAX_ITER_STEPS {
                    let (done, val) = pull_iter_step(vm, this_val, i as i32, doc.as_deref_mut())?;
                    if done {
                        return Ok(match method {
                            "every" => JsWord::TRUE,
                            "some" => JsWord::FALSE,
                            _ => JsWord::UNDEFINED,
                        });
                    }
                    vm.set_pinned_slot(val_slot, val);
                    let matched = match vm.call_word(a0, JsWord::UNDEFINED, &[val, JsWord::from_int(i as i32)], doc.as_deref_mut()) {
                        Ok(v) => vm.is_truthy(v),
                        Err(e) => {
                            iterator_close_quiet(vm, this_val, doc);
                            return Err(e);
                        }
                    };
                    if method == "some" && matched {
                        iterator_close_quiet(vm, this_val, doc);
                        return Ok(JsWord::TRUE);
                    }
                    if method == "every" && !matched {
                        iterator_close_quiet(vm, this_val, doc);
                        return Ok(JsWord::FALSE);
                    }
                    if method == "find" && matched {
                        iterator_close_quiet(vm, this_val, doc);
                        return Ok(val);
                    }
                }
                Err(JsTrap::HeapLimitExceeded)
            })
        }
        _ => Err(JsTrap::TypeError(format!("unknown Iterator.prototype.{method}"))),
    }
}

pub(crate) fn group_by(
    vm: &mut RegVm,
    items: JsWord,
    cb: JsWord,
    is_map: bool,
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if items.is_nullish() {
        return Err(JsTrap::TypeError("Cannot convert undefined or null to object".to_string()));
    }
    if !vm.is_callable_word(cb) {
        return Err(JsTrap::TypeError("groupBy callback is not a function".to_string()));
    }
    vm.with_pinned_scope(|vm| {
        vm.pin_slice(&[items, cb]);
        let iter = vm.eval_iter_init(items, doc.as_deref_mut())?;
        vm.pin_gc_word(iter);
        let out_obj = if is_map { JsWord::UNDEFINED } else { vm.alloc_null_proto_obj()? };
        let out_map = if is_map { vm.alloc_map()? } else { 0 };
        vm.pin_gc_word(if is_map { JsWord::from_map_id(out_map) } else { out_obj });
        let val_slot = vm.pin_slot(JsWord::UNDEFINED);
        let key_slot = vm.pin_slot(JsWord::UNDEFINED);
        for idx in 0..MAX_ITER_STEPS {
            if !vm.eval_iter_step(iter, JsWord::from_int(idx as i32), doc.as_deref_mut())? {
                return Ok(if is_map { JsWord::from_map_id(out_map) } else { out_obj });
            }
            let val = vm.iter_cur_val;
            vm.set_pinned_slot(val_slot, val);
            let key = vm.call_word(cb, JsWord::UNDEFINED, &[val, JsWord::from_int(idx as i32)], doc.as_deref_mut())?;
            vm.set_pinned_slot(key_slot, key);
            if is_map {
                let norm_key = if key.as_f64() == Some(0.0) { JsWord::from_int(0) } else { key };
                if let Some((_, ei)) = ht_lookup(vm, true, out_map, norm_key) {
                    if let Some(aid) = vm.maps.get(out_map as usize).and_then(|m| m.get(ei)).and_then(|(_, aw)| aw.as_arr_id()) {
                        if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                            arr.push(val);
                        }
                    }
                } else {
                    let aw = vm.alloc_arr(vec![val])?;
                    ht_upsert(vm, true, out_map, norm_key, aw);
                }
            } else {
                let k = if key.as_str_id().is_some_and(|sid| vm.sym_descs.contains_key(&sid)) {
                    vm.format_word(key)
                } else {
                    vm.to_string_word(key, doc.as_deref_mut())?
                };
                if k.starts_with(SENTINEL_CHAR) {
                    continue;
                }
                let existing = out_obj.as_obj_id().and_then(|oid| vm.get_obj_prop_by_name(oid, &k));
                if let Some(aid) = existing.and_then(|w| w.as_arr_id()) {
                    if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                        arr.push(val);
                    }
                } else {
                    let aw = vm.alloc_arr(vec![val])?;
                    vm.set_obj_prop_name(out_obj, &k, aw)?;
                }
            }
        }
        Err(JsTrap::HeapLimitExceeded)
    })
}
