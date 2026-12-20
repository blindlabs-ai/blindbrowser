use crate::constants::vm_sentinels::MAX_PROXY_DEPTH;
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_intrinsics_std::{call_object_proto_method, is_object_proto_method};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;
use super::alloc_builtin_iter;
use super::string_regex::arr_from_index;
use super::unicode_norm::norm_idx;

const MAX_CONCAT_LEN: usize = 1_048_576;

fn is_array_word(vm: &mut RegVm, mut w: JsWord) -> Result<bool, JsTrap> {
    for _ in 0..MAX_PROXY_DEPTH {
        let Some(oid) = w.as_obj_id() else {
            return Ok(w.as_arr_id().is_some());
        };
        let Some(&(target, _)) = vm.proxy_targets.get(&oid) else {
            return Ok(false);
        };
        if target == JsWord::UNDEFINED {
            return vm.throw_catchable_type_error(
                "Cannot perform 'isArray' on a proxy that has been revoked",
            );
        }
        w = target;
    }
    Ok(w.as_arr_id().is_some())
}

fn is_concat_spreadable(
    vm: &mut RegVm,
    elem: JsWord,
    spread_key: Option<&str>,
    mut doc: Option<&mut Document>,
) -> Result<bool, JsTrap> {
    if !RegVm::is_non_prim(elem) {
        return Ok(false);
    }
    if let Some(key) = spread_key {
        let spreadable = vm.get_prop_by_name_val(elem, key, doc.as_deref_mut())?;
        if spreadable != JsWord::UNDEFINED {
            return Ok(vm.is_truthy(spreadable));
        }
    }
    is_array_word(vm, elem)
}

fn append_concat_obj_like(
    vm: &mut RegVm,
    elem: JsWord,
    out: &mut Vec<JsWord>,
    hole_spans: &mut Vec<(usize, u32)>,
    hole_idxs: &mut Vec<usize>,
    record_spans: bool,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    if let Some(oaid) = elem.as_arr_id() {
        if let Some(other) = vm.arrays.get(oaid as usize).cloned() {
            let base = out.len();
            if record_spans {
                hole_spans.push((base, oaid));
                out.extend_from_slice(&other);
                return Ok(());
            }
            for (i, &v) in other.iter().enumerate() {
                if vm.is_array_hole(oaid, i) {
                    hole_idxs.push(base.saturating_add(i));
                }
                out.push(v);
            }
            return Ok(());
        }
    }
    let len_w = vm.get_prop_by_name_val(elem, "length", doc.as_deref_mut())?;
    let len_f = vm.to_num(len_w);
    let len = if len_f.is_nan() || len_f <= 0.0 {
        0usize
    } else if len_f > MAX_CONCAT_LEN as f64 {
        return Err(JsTrap::HeapLimitExceeded);
    } else {
        len_f.trunc() as usize
    };
    if out.len().saturating_add(len) > MAX_CONCAT_LEN {
        return Err(JsTrap::HeapLimitExceeded);
    }
    for k in 0..len {
        let k_str = k.to_string();
        let k_w = vm.alloc_str(k_str.clone());
        if vm.eval_in_op(k_w, elem, doc.as_deref_mut())? {
            let sub_el = vm.get_prop_by_name_val(elem, &k_str, doc.as_deref_mut())?;
            out.push(sub_el);
        } else {
            hole_idxs.push(out.len());
            out.push(JsWord::UNDEFINED);
        }
    }
    Ok(())
}

fn array_species_create(
    vm: &mut RegVm,
    recv: JsWord,
    aid: u32,
    init_len: usize,
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    if !is_array_word(vm, recv)? {
        return Ok(None);
    }
    let has_own_ctor = vm.get_callable_props_oid(recv).is_some_and(|oid| {
        vm.syms.get("constructor").is_some_and(|sym| {
            vm.get_obj_slot_sym(oid, sym).is_some() || vm.get_accessor(oid, sym).is_some()
        })
    });
    let mut ctor = vm.get_prop_by_name_val(recv, "constructor", doc.as_deref_mut())?;
    if !has_own_ctor && ctor == JsWord::from_host(HostBuiltin::Array) {
        if let Some(&cid) = vm.arr_class_id.get(&aid) {
            ctor = JsWord::from_class_id(cid);
        }
    }
    if ctor == JsWord::UNDEFINED || ctor == JsWord::from_host(HostBuiltin::Array) {
        return Ok(None);
    }
    if !RegVm::is_non_prim(ctor) {
        return vm.throw_catchable_type_error("Array constructor is not an object");
    }
    let sp_w = vm
        .get_symbol_static_prop("species")?
        .unwrap_or(JsWord::UNDEFINED);
    let sp_key = vm.format_word(sp_w);
    let species = vm.get_prop_by_name_val(ctor, &sp_key, doc.as_deref_mut())?;
    if species.is_nullish() || species == JsWord::from_host(HostBuiltin::Array) {
        return Ok(None);
    }
    let len_arg = JsWord::from_int(init_len as i32);
    match vm.new_call(species, &[len_arg], doc) {
        Ok(res) => Ok(Some(res)),
        Err(JsTrap::TypeError(msg)) => vm.throw_catchable_type_error(&msg),
        Err(e) => Err(e),
    }
}

fn finish_species_array(
    vm: &mut RegVm,
    species_res: Option<JsWord>,
    out: Vec<JsWord>,
    hole_idxs: &[usize],
    set_len: bool,
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(res) = species_res else {
        let out_w = vm.alloc_arr(out)?;
        if !hole_idxs.is_empty() {
            if let Some(dst_aid) = out_w.as_arr_id() {
                for &i in hole_idxs {
                    vm.mark_array_hole(dst_aid, i);
                }
            }
        }
        return Ok(out_w);
    };
    let out_len = out.len();
    let mut hole_pos = 0usize;
    if let Some(dst_aid) = res.as_arr_id() {
        for (i, &v) in out.iter().enumerate() {
            let is_hole = hole_idxs.get(hole_pos).is_some_and(|&h| h == i);
            if is_hole {
                hole_pos += 1;
                continue;
            }
            vm.set_index_word(res, JsWord::from_int(i as i32), v, doc.as_deref_mut())?;
        }
        if set_len {
            let cur_len = vm.arrays.get(dst_aid as usize).map_or(0, Vec::len);
            if cur_len < out_len {
                if let Some(arr) = vm.arrays.get_mut(dst_aid as usize) {
                    arr.resize(out_len, JsWord::UNDEFINED);
                }
                vm.mark_array_hole_range(dst_aid, cur_len, out_len);
            } else if cur_len > out_len {
                if let Some(arr) = vm.arrays.get_mut(dst_aid as usize) {
                    arr.truncate(out_len);
                }
                vm.truncate_array_holes(dst_aid, out_len);
            }
        }
        return Ok(res);
    }
    for (i, &v) in out.iter().enumerate() {
        let is_hole = hole_idxs.get(hole_pos).is_some_and(|&h| h == i);
        if is_hole {
            hole_pos += 1;
            continue;
        }
        vm.set_obj_prop_name_doc(res, &i.to_string(), v, doc.as_deref_mut())?;
    }
    if set_len {
        vm.set_obj_prop_name_doc(res, "length", JsWord::from_num(out_len as f64), doc)?;
    }
    Ok(res)
}

fn array_splice_params(vm: &RegVm, len: usize, args: &[JsWord]) -> (usize, usize, Vec<JsWord>) {
    let start = norm_idx(args.first().map_or(0, |&w| vm.to_num(w) as i32), len as i32);
    let del_count = match args.get(1) {
        Some(&w) if w != JsWord::UNDEFINED => {
            let c = vm.to_num(w) as i32;
            if c < 0 { 0 } else { (c as usize).min(len.saturating_sub(start)) }
        }
        _ => len.saturating_sub(start),
    };
    let ins = args.get(2..).unwrap_or(&[]).to_vec();
    (start, del_count, ins)
}

fn sort_array_items(
    vm: &mut RegVm,
    sorted: &mut [JsWord],
    cmp: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let has_cmp = cmp.as_func_id().is_some() || cmp.as_nat_id().is_some();
    if has_cmp {
        vm.with_pinned_scope(|vm| {
            vm.pin_gc_word(cmp);
            vm.pin_slice(sorted);
            let mut err: Option<JsTrap> = None;
            crate::util_sort::sort_stable_by(sorted, |&a, &b| {
                if err.is_some() {
                    return std::cmp::Ordering::Equal;
                }
                match vm.call_word(cmp, JsWord::UNDEFINED, &[a, b], doc.as_deref_mut()) {
                    Ok(r) => {
                        let n = vm.to_num(r);
                        if n < 0.0 { std::cmp::Ordering::Less }
                        else if n > 0.0 { std::cmp::Ordering::Greater }
                        else { std::cmp::Ordering::Equal }
                    }
                    Err(e) => {
                        err = Some(e);
                        std::cmp::Ordering::Equal
                    }
                }
            });
            if let Some(e) = err {
                return Err(e);
            }
            Ok(())
        })
    } else {
        crate::util_sort::sort_stable_by(sorted, |&a, &b| vm.format_word(a).cmp(&vm.format_word(b)));
        Ok(())
    }
}

fn find_last_idx(
    vm: &mut RegVm,
    items: &[JsWord],
    cb: JsWord,
    this_arg: JsWord,
    recv: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<Option<usize>, JsTrap> {
    vm.with_pinned_scope(|vm| {
        vm.pin_slice(&[cb, this_arg, recv]);
        vm.pin_slice(items);
        for (i, &v) in items.iter().enumerate().rev() {
            let args = [v, JsWord::from_int(i as i32), recv];
            let ok = vm.call_word(cb, this_arg, &args, doc.as_deref_mut())?;
            if vm.is_truthy(ok) {
                return Ok(Some(i));
            }
        }
        Ok(None)
    })
}

fn join_array_items(
    vm: &mut RegVm,
    aid: u32,
    items: &[JsWord],
    sep: &str,
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let mut joined = Vec::with_capacity(items.len());
    for (i, &w) in items.iter().enumerate() {
        if vm.is_array_hole(aid, i) || w.is_nullish() {
            joined.push(String::new());
        } else {
            joined.push(vm.to_js_string_word(w, doc.as_deref_mut())?);
        }
    }
    Ok(vm.alloc_str(joined.join(sep)))
}

pub(super) fn call_array_method(
    vm: &mut RegVm,
    aid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let items = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
    let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    let this_arg = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
    let recv = JsWord::from_arr_id(aid);
    match name {
        "push" => {
            if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                for &v in args { arr.push(v); }
                return Ok(JsWord::from_int(arr.len() as i32));
            }
            Ok(JsWord::from_int(0))
        }
        "pop" => {
            let popped = vm.arrays.get_mut(aid as usize).and_then(Vec::pop).unwrap_or(JsWord::UNDEFINED);
            let new_len = vm.arrays.get(aid as usize).map_or(0, Vec::len);
            vm.truncate_array_holes(aid, new_len);
            Ok(popped)
        }
        "join" => {
            let sep = match args.first().copied() {
                None | Some(JsWord::UNDEFINED) => ",".to_string(),
                Some(w) => vm.to_js_string_word(w, doc.as_deref_mut())?,
            };
            join_array_items(vm, aid, &items, &sep, doc)
        }
        "slice" => {
            let len = items.len() as i32;
            let s = norm_idx(args.first().map_or(0, |&w| vm.to_num(w) as i32), len);
            let e = norm_idx(args.get(1).map_or(len, |&w| vm.to_num(w) as i32), len);
            let count = e.saturating_sub(s);
            let species_res = array_species_create(vm, recv, aid, count, doc.as_deref_mut())?;
            let sub = if s <= e { items.get(s..e).unwrap_or(&[]).to_vec() } else { Vec::new() };
            if species_res.is_none() {
                let out_w = vm.alloc_arr(sub)?;
                if s < e {
                    if let Some(dst_aid) = out_w.as_arr_id() {
                        vm.copy_sliced_holes(aid, dst_aid, s, e);
                    }
                }
                return Ok(out_w);
            }
            let hole_idxs: Vec<usize> = (0..sub.len())
                .filter(|&i| vm.is_array_hole(aid, s.saturating_add(i)))
                .collect();
            finish_species_array(vm, species_res, sub, &hole_idxs, true, doc)
        }
        "includes" => {
            let start = arr_from_index(vm, args.get(1), items.len());
            let cb_nan = cb.as_f64().is_some_and(f64::is_nan);
            let hit = items.iter().skip(start).any(|&v| {
                (cb_nan && v.as_f64().is_some_and(f64::is_nan)) || vm.strict_eq(v, cb)
            });
            Ok(JsWord::from_bool(hit))
        }
        "indexOf" => {
            let start = arr_from_index(vm, args.get(1), items.len());
            let idx = items
                .iter()
                .enumerate()
                .skip(start)
                .find(|&(i, &v)| !vm.is_array_hole(aid, i) && vm.strict_eq(v, cb))
                .map_or(-1, |(i, _)| i as i32);
            Ok(JsWord::from_int(idx))
        }
        "map" => vm.with_pinned_scope(|vm| {
            vm.pin_slice(&[recv, cb, this_arg]);
            vm.pin_slice(&items);
            let species_res =
                array_species_create(vm, recv, aid, items.len(), doc.as_deref_mut())?;
            if let Some(sr) = species_res { vm.pin_gc_word(sr); }
            let mut out = Vec::with_capacity(items.len());
            let mut hole_idxs = Vec::new();
            for (i, &v) in items.iter().enumerate() {
                if vm.is_array_hole(aid, i) {
                    out.push(JsWord::UNDEFINED);
                    hole_idxs.push(i);
                    continue;
                }
                let cargs = [v, JsWord::from_int(i as i32), recv];
                let mapped = vm.call_word(cb, this_arg, &cargs, doc.as_deref_mut())?;
                vm.pin_gc_word(mapped);
                out.push(mapped);
            }
            finish_species_array(vm, species_res, out, &hole_idxs, false, doc)
        }),
        "filter" => vm.with_pinned_scope(|vm| {
            vm.pin_slice(&[recv, cb, this_arg]);
            vm.pin_slice(&items);
            let species_res = array_species_create(vm, recv, aid, 0, doc.as_deref_mut())?;
            if let Some(sr) = species_res { vm.pin_gc_word(sr); }
            let mut out = Vec::new();
            for (i, &v) in items.iter().enumerate() {
                if vm.is_array_hole(aid, i) { continue; }
                let cargs = [v, JsWord::from_int(i as i32), recv];
                let keep = vm.call_word(cb, this_arg, &cargs, doc.as_deref_mut())?;
                if vm.is_truthy(keep) { out.push(v); }
            }
            finish_species_array(vm, species_res, out, &[], false, doc)
        }),
        "reduce" => vm.with_pinned_scope(|vm| {
            vm.pin_slice(&[recv, cb]);
            vm.pin_slice(&items);
            let (mut acc, start) = if let Some(&init) = args.get(1) {
                (init, 0usize)
            } else {
                let Some((first_i, &first_v)) = items.iter().enumerate().find(|&(i, _)| !vm.is_array_hole(aid, i)) else {
                    return Err(JsTrap::TypeError("Reduce of empty array with no initial value".to_string()));
                };
                (first_v, first_i + 1)
            };
            let acc_slot = vm.pin_slot(acc);
            for (i, &v) in items.iter().enumerate().skip(start) {
                if vm.is_array_hole(aid, i) { continue; }
                let cargs = [acc, v, JsWord::from_int(i as i32), recv];
                acc = vm.call_word(cb, JsWord::UNDEFINED, &cargs, doc.as_deref_mut())?;
                vm.set_pinned_slot(acc_slot, acc);
            }
            Ok(acc)
        }),
        "reduceRight" => vm.with_pinned_scope(|vm| {
            vm.pin_slice(&[recv, cb]);
            vm.pin_slice(&items);
            let len = items.len();
            let (mut acc, start_rev) = if let Some(&init) = args.get(1) {
                (init, len)
            } else {
                let Some(last_i) = (0..len).rev().find(|&i| !vm.is_array_hole(aid, i)) else {
                    return Err(JsTrap::TypeError(
                        "Reduce of empty array with no initial value".to_string(),
                    ));
                };
                (items[last_i], last_i)
            };
            let acc_slot = vm.pin_slot(acc);
            for i in (0..start_rev).rev() {
                if vm.is_array_hole(aid, i) { continue; }
                if let Some(&v) = items.get(i) {
                    let cargs = [acc, v, JsWord::from_int(i as i32), recv];
                    acc = vm.call_word(cb, JsWord::UNDEFINED, &cargs, doc.as_deref_mut())?;
                    vm.set_pinned_slot(acc_slot, acc);
                }
            }
            Ok(acc)
        }),
        "forEach" => vm.with_pinned_scope(|vm| {
            vm.pin_slice(&[recv, cb, this_arg]);
            vm.pin_slice(&items);
            for (i, &v) in items.iter().enumerate() {
                if vm.is_array_hole(aid, i) { continue; }
                let cargs = [v, JsWord::from_int(i as i32), recv];
                let _ = vm.call_word(cb, this_arg, &cargs, doc.as_deref_mut())?;
            }
            Ok(JsWord::UNDEFINED)
        }),
        "find" => vm.with_pinned_scope(|vm| {
            vm.pin_slice(&[recv, cb, this_arg]);
            vm.pin_slice(&items);
            for (i, &v) in items.iter().enumerate() {
                let cargs = [v, JsWord::from_int(i as i32), recv];
                let ok = vm.call_word(cb, this_arg, &cargs, doc.as_deref_mut())?;
                if vm.is_truthy(ok) { return Ok(v); }
            }
            Ok(JsWord::UNDEFINED)
        }),
        "some" => vm.with_pinned_scope(|vm| {
            vm.pin_slice(&[recv, cb, this_arg]);
            vm.pin_slice(&items);
            for (i, &v) in items.iter().enumerate() {
                if vm.is_array_hole(aid, i) { continue; }
                let cargs = [v, JsWord::from_int(i as i32), recv];
                let ok = vm.call_word(cb, this_arg, &cargs, doc.as_deref_mut())?;
                if vm.is_truthy(ok) { return Ok(JsWord::TRUE); }
            }
            Ok(JsWord::FALSE)
        }),
        "every" => vm.with_pinned_scope(|vm| {
            vm.pin_slice(&[recv, cb, this_arg]);
            vm.pin_slice(&items);
            for (i, &v) in items.iter().enumerate() {
                if vm.is_array_hole(aid, i) { continue; }
                let cargs = [v, JsWord::from_int(i as i32), recv];
                let ok = vm.call_word(cb, this_arg, &cargs, doc.as_deref_mut())?;
                if !vm.is_truthy(ok) { return Ok(JsWord::FALSE); }
            }
            Ok(JsWord::TRUE)
        }),
        "shift" => {
            if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                if !arr.is_empty() {
                    let first = arr.remove(0);
                    vm.splice_array_holes(aid, 0, 1, 0);
                    return Ok(first);
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "unshift" => {
            if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                for (i, &v) in args.iter().enumerate() {
                    arr.insert(i, v);
                }
                let new_len = arr.len() as i32;
                vm.splice_array_holes(aid, 0, 0, args.len());
                return Ok(JsWord::from_int(new_len));
            }
            Ok(JsWord::from_int(0))
        }
        "splice" => {
            let (start, del_count, ins) = array_splice_params(vm, items.len(), args);
            let species_res =
                array_species_create(vm, recv, aid, del_count, doc.as_deref_mut())?;
            let ins_len = ins.len();
            let removed: Vec<JsWord> = if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                arr.splice(start..start.saturating_add(del_count), ins).collect()
            } else {
                Vec::new()
            };
            if species_res.is_none() {
                let removed_w = vm.alloc_arr(removed)?;
                if let Some(rem_aid) = removed_w.as_arr_id() {
                    vm.copy_sliced_holes(aid, rem_aid, start, start.saturating_add(del_count));
                }
                vm.splice_array_holes(aid, start, del_count, ins_len);
                return Ok(removed_w);
            }
            let hole_idxs: Vec<usize> = (0..removed.len())
                .filter(|&i| vm.is_array_hole(aid, start.saturating_add(i)))
                .collect();
            vm.splice_array_holes(aid, start, del_count, ins_len);
            finish_species_array(vm, species_res, removed, &hole_idxs, true, doc)
        }
        "toSpliced" => {
            let mut out = items;
            let (start, del_count, ins) = array_splice_params(vm, out.len(), args);
            let _ = out.splice(start..start.saturating_add(del_count), ins);
            vm.alloc_arr(out)
        }
        "concat" => {
            let species_res = array_species_create(vm, recv, aid, 0, doc.as_deref_mut())?;
            let spread_key = vm
                .get_symbol_static_prop("isConcatSpreadable")?
                .map(|w| vm.format_word(w));
            let mut out = Vec::new();
            let mut hole_spans = Vec::new();
            let mut hole_idxs = Vec::new();
            let record_spans = species_res.is_none();
            for &elem in std::iter::once(&recv).chain(args.iter()) {
                if is_concat_spreadable(vm, elem, spread_key.as_deref(), doc.as_deref_mut())? {
                    append_concat_obj_like(
                        vm,
                        elem,
                        &mut out,
                        &mut hole_spans,
                        &mut hole_idxs,
                        record_spans,
                        doc.as_deref_mut(),
                    )?;
                } else {
                    out.push(elem);
                }
            }
            if species_res.is_none() {
                let out_w = vm.alloc_arr(out)?;
                if let Some(dst_aid) = out_w.as_arr_id() {
                    for (off, src_aid) in hole_spans {
                        vm.append_array_holes(dst_aid, off, src_aid);
                    }
                    for h in hole_idxs {
                        vm.mark_array_hole(dst_aid, h);
                    }
                }
                return Ok(out_w);
            }
            finish_species_array(vm, species_res, out, &hole_idxs, true, doc)
        }
        "reverse" => {
            let len = items.len();
            if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                arr.reverse();
            }
            vm.reverse_array_holes(aid, len);
            Ok(JsWord::from_arr_id(aid))
        }
        "toReversed" => {
            let mut out = items;
            out.reverse();
            vm.alloc_arr(out)
        }
        "sort" => {
            let len = items.len();
            if vm.array_holes.get(&aid).is_none_or(crate::reg_vm_ops::SparseHoles::is_empty) {
                let mut sorted = items;
                sort_array_items(vm, &mut sorted, cb, doc)?;
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    *arr = sorted;
                }
            } else {
                let mut present: Vec<JsWord> = items
                    .iter()
                    .enumerate()
                    .filter(|&(i, _)| !vm.is_array_hole(aid, i))
                    .map(|(_, &v)| v)
                    .collect();
                let non_hole_len = present.len();
                sort_array_items(vm, &mut present, cb, doc)?;
                present.resize(len, JsWord::UNDEFINED);
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    *arr = present;
                }
                vm.clear_array_hole_range(aid, 0, non_hole_len);
                vm.mark_array_hole_range(aid, non_hole_len, len);
            }
            Ok(JsWord::from_arr_id(aid))
        }
        "toSorted" => {
            let mut sorted = items;
            sort_array_items(vm, &mut sorted, cb, doc)?;
            vm.alloc_arr(sorted)
        }
        "with" => {
            let len = items.len() as i32;
            let raw = args.first().map_or(0, |&w| vm.to_num(w) as i32);
            let idx = if raw < 0 { len.saturating_add(raw) } else { raw };
            if idx < 0 || idx >= len {
                return vm.throw_error_kind("RangeError", "Array.prototype.with index out of range");
            }
            let mut out = items;
            if let Some(slot) = out.get_mut(idx as usize) {
                *slot = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            }
            vm.alloc_arr(out)
        }
        "findLast" => Ok(
            find_last_idx(vm, &items, cb, this_arg, recv, doc)?
                .and_then(|i| items.get(i).copied())
                .unwrap_or(JsWord::UNDEFINED),
        ),
        "findLastIndex" => Ok(JsWord::from_int(
            find_last_idx(vm, &items, cb, this_arg, recv, doc)?.map_or(-1, |i| i as i32),
        )),
        "findIndex" => vm.with_pinned_scope(|vm| {
            vm.pin_slice(&[recv, cb, this_arg]);
            vm.pin_slice(&items);
            for (i, &v) in items.iter().enumerate() {
                let cargs = [v, JsWord::from_int(i as i32), recv];
                let ok = vm.call_word(cb, this_arg, &cargs, doc.as_deref_mut())?;
                if vm.is_truthy(ok) { return Ok(JsWord::from_int(i as i32)); }
            }
            Ok(JsWord::from_int(-1))
        }),
        "lastIndexOf" => {
            let len = items.len() as i32;
            let from = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map_or(len - 1, |w| vm.to_num(w) as i32);
            let start = if from < 0 { len.saturating_add(from) } else { from.min(len - 1) };
            let mut idx = start;
            while idx >= 0 {
                let u = idx as usize;
                if !vm.is_array_hole(aid, u) {
                    if let Some(&v) = items.get(u) {
                        if vm.strict_eq(v, cb) { return Ok(JsWord::from_int(idx)); }
                    }
                }
                idx -= 1;
            }
            Ok(JsWord::from_int(-1))
        }
        "fill" => {
            let len = items.len() as i32;
            let s = norm_idx(args.get(1).map_or(0, |&w| vm.to_num(w) as i32), len);
            let e = norm_idx(args.get(2).map_or(len, |&w| vm.to_num(w) as i32), len);
            if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                for slot in arr.get_mut(s..e).unwrap_or(&mut []) {
                    *slot = cb;
                }
            }
            vm.clear_array_hole_range(aid, s, e);
            Ok(JsWord::from_arr_id(aid))
        }
        "flat" => {
            let depth = args.first().copied().filter(|&w| w != JsWord::UNDEFINED).map_or(1usize, |w| vm.to_num(w).max(0.0).min(16.0) as usize);
            fn flatten_into(vm: &RegVm, aid_opt: Option<u32>, src: &[JsWord], depth: usize, out: &mut Vec<JsWord>) {
                for (i, &w) in src.iter().enumerate() {
                    if aid_opt.is_some_and(|a| vm.is_array_hole(a, i)) {
                        continue;
                    }
                    if depth > 0 {
                        if let Some(oaid) = w.as_arr_id() {
                            if let Some(sub) = vm.arrays.get(oaid as usize) {
                                flatten_into(vm, Some(oaid), sub, depth - 1, out);
                                continue;
                            }
                        }
                    }
                    out.push(w);
                }
            }
            let mut out = Vec::new();
            flatten_into(vm, Some(aid), &items, depth, &mut out);
            vm.alloc_arr(out)
        }
        "flatMap" => vm.with_pinned_scope(|vm| {
            vm.pin_slice(&[recv, cb, this_arg]);
            vm.pin_slice(&items);
            let mut out = Vec::new();
            for (i, &v) in items.iter().enumerate() {
                if vm.is_array_hole(aid, i) { continue; }
                let cargs = [v, JsWord::from_int(i as i32), recv];
                let mapped = vm.call_word(cb, this_arg, &cargs, doc.as_deref_mut())?;
                if let Some(oaid) = mapped.as_arr_id() {
                    let start = out.len();
                    let mut flattened = false;
                    if let Some(sub) = vm.arrays.get(oaid as usize) {
                        flattened = true;
                        for (j, &sv) in sub.iter().enumerate() {
                            if !vm.is_array_hole(oaid, j) {
                                out.push(sv);
                            }
                        }
                    }
                    if flattened {
                        vm.pin_slice(&out[start..]);
                        continue;
                    }
                }
                vm.pin_gc_word(mapped);
                out.push(mapped);
            }
            vm.alloc_arr(out)
        }),
        "at" => {
            let len = items.len() as i32;
            let i = args.first().map_or(0, |&w| vm.to_num(w) as i32);
            let idx = if i < 0 { len + i } else { i };
            if idx >= 0 && idx < len {
                Ok(items.get(idx as usize).copied().unwrap_or(JsWord::UNDEFINED))
            } else {
                Ok(JsWord::UNDEFINED)
            }
        }
        "toString" => join_array_items(vm, aid, &items, ",", doc),
        "copyWithin" => {
            let len = items.len() as i32;
            let to = norm_idx(args.first().map_or(0, |&w| vm.to_num(w) as i32), len);
            let from = norm_idx(args.get(1).map_or(0, |&w| vm.to_num(w) as i32), len);
            let end = norm_idx(args.get(2).copied().filter(|&w| w != JsWord::UNDEFINED).map_or(len, |w| vm.to_num(w) as i32), len);
            let count = end.saturating_sub(from).min(items.len().saturating_sub(to));
            if count > 0 {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    arr.copy_within(from..from.saturating_add(count), to);
                }
                vm.copy_within_array_holes(aid, from, to, count);
            }
            Ok(JsWord::from_arr_id(aid))
        }
        "keys" => {
            let ks: Vec<JsWord> = (0..items.len()).map(|i| JsWord::from_int(i as i32)).collect();
            alloc_builtin_iter(vm, ks)
        }
        "values" | "Symbol(Symbol.iterator)" => alloc_builtin_iter(vm, items),
        "entries" => {
            let mut pairs = Vec::with_capacity(items.len());
            for (i, &v) in items.iter().enumerate() {
                pairs.push(vm.alloc_arr(vec![JsWord::from_int(i as i32), v])?);
            }
            alloc_builtin_iter(vm, pairs)
        }
        "return" => {
            let res = vm.alloc_obj(None)?;
            vm.set_obj_prop_name(res, "value", args.first().copied().unwrap_or(JsWord::UNDEFINED))?;
            vm.set_obj_prop_name(res, "done", JsWord::TRUE)?;
            Ok(res)
        }
        _ if is_object_proto_method(name) => {
            call_object_proto_method(vm, JsWord::from_arr_id(aid), name, args, doc)
        }
        _ => Err(JsTrap::TypeError(format!("unknown Array.{name}"))),
    }
}

