use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_intrinsics_std::{call_object_proto_method, is_object_proto_method};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;
use super::alloc_builtin_iter;
use super::string_regex::arr_from_index;
use super::unicode_norm::norm_idx;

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
        let mut err: Option<JsTrap> = None;
        sorted.sort_by(|&a, &b| {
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
    } else {
        sorted.sort_by(|&a, &b| vm.format_word(a).cmp(&vm.format_word(b)));
    }
    Ok(())
}

fn find_last_idx(
    vm: &mut RegVm,
    items: &[JsWord],
    cb: JsWord,
    this_arg: JsWord,
    recv: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<Option<usize>, JsTrap> {
    for (i, &v) in items.iter().enumerate().rev() {
        let args = [v, JsWord::from_int(i as i32), recv];
        let ok = vm.call_word(cb, this_arg, &args, doc.as_deref_mut())?;
        if vm.is_truthy(ok) {
            return Ok(Some(i));
        }
    }
    Ok(None)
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
        "pop" => Ok(vm.arrays.get_mut(aid as usize).and_then(Vec::pop).unwrap_or(JsWord::UNDEFINED)),
        "join" => {
            let sep = args.first().map_or_else(|| ",".to_string(), |&w| vm.format_word(w));
            let joined: Vec<String> = items.iter().map(|&w| vm.format_word(w)).collect();
            Ok(vm.alloc_str(joined.join(&sep)))
        }
        "slice" => {
            let len = items.len() as i32;
            let s = norm_idx(args.first().map_or(0, |&w| vm.to_num(w) as i32), len);
            let e = norm_idx(args.get(1).map_or(len, |&w| vm.to_num(w) as i32), len);
            let sub = if s <= e { items.get(s..e).unwrap_or(&[]).to_vec() } else { Vec::new() };
            vm.alloc_arr(sub)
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
                .find(|(_, &v)| vm.strict_eq(v, cb))
                .map_or(-1, |(i, _)| i as i32);
            Ok(JsWord::from_int(idx))
        }
        "map" => {
            let mut out = Vec::with_capacity(items.len());
            for (i, &v) in items.iter().enumerate() {
                let cargs = [v, JsWord::from_int(i as i32), recv];
                out.push(vm.call_word(cb, this_arg, &cargs, doc.as_deref_mut())?);
            }
            vm.alloc_arr(out)
        }
        "filter" => {
            let mut out = Vec::new();
            for (i, &v) in items.iter().enumerate() {
                let cargs = [v, JsWord::from_int(i as i32), recv];
                let keep = vm.call_word(cb, this_arg, &cargs, doc.as_deref_mut())?;
                if vm.is_truthy(keep) { out.push(v); }
            }
            vm.alloc_arr(out)
        }
        "reduce" => {
            let (mut acc, start) = if let Some(&init) = args.get(1) { (init, 0usize) }
            else { (items.first().copied().unwrap_or(JsWord::UNDEFINED), 1usize) };
            for (i, &v) in items.iter().enumerate().skip(start) {
                let cargs = [acc, v, JsWord::from_int(i as i32), recv];
                acc = vm.call_word(cb, JsWord::UNDEFINED, &cargs, doc.as_deref_mut())?;
            }
            Ok(acc)
        }
        "reduceRight" => {
            let len = items.len();
            let (mut acc, start_rev) = if let Some(&init) = args.get(1) {
                (init, len)
            } else {
                if len == 0 {
                    return Err(JsTrap::TypeError(
                        "Reduce of empty array with no initial value".to_string(),
                    ));
                }
                (items.last().copied().unwrap_or(JsWord::UNDEFINED), len - 1)
            };
            for i in (0..start_rev).rev() {
                if let Some(&v) = items.get(i) {
                    let cargs = [acc, v, JsWord::from_int(i as i32), recv];
                    acc = vm.call_word(cb, JsWord::UNDEFINED, &cargs, doc.as_deref_mut())?;
                }
            }
            Ok(acc)
        }
        "forEach" => {
            for (i, &v) in items.iter().enumerate() {
                let cargs = [v, JsWord::from_int(i as i32), recv];
                let _ = vm.call_word(cb, this_arg, &cargs, doc.as_deref_mut())?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "find" => {
            for (i, &v) in items.iter().enumerate() {
                let cargs = [v, JsWord::from_int(i as i32), recv];
                let ok = vm.call_word(cb, this_arg, &cargs, doc.as_deref_mut())?;
                if vm.is_truthy(ok) { return Ok(v); }
            }
            Ok(JsWord::UNDEFINED)
        }
        "some" => {
            for (i, &v) in items.iter().enumerate() {
                let cargs = [v, JsWord::from_int(i as i32), recv];
                let ok = vm.call_word(cb, this_arg, &cargs, doc.as_deref_mut())?;
                if vm.is_truthy(ok) { return Ok(JsWord::TRUE); }
            }
            Ok(JsWord::FALSE)
        }
        "every" => {
            for (i, &v) in items.iter().enumerate() {
                let cargs = [v, JsWord::from_int(i as i32), recv];
                let ok = vm.call_word(cb, this_arg, &cargs, doc.as_deref_mut())?;
                if !vm.is_truthy(ok) { return Ok(JsWord::FALSE); }
            }
            Ok(JsWord::TRUE)
        }
        "shift" => {
            if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                if !arr.is_empty() {
                    return Ok(arr.remove(0));
                }
            }
            Ok(JsWord::UNDEFINED)
        }
        "unshift" => {
            if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                for (i, &v) in args.iter().enumerate() {
                    arr.insert(i, v);
                }
                return Ok(JsWord::from_int(arr.len() as i32));
            }
            Ok(JsWord::from_int(0))
        }
        "splice" => {
            let (start, del_count, ins) = array_splice_params(vm, items.len(), args);
            let removed = if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                arr.splice(start..start.saturating_add(del_count), ins).collect()
            } else {
                Vec::new()
            };
            vm.alloc_arr(removed)
        }
        "toSpliced" => {
            let mut out = items;
            let (start, del_count, ins) = array_splice_params(vm, out.len(), args);
            let _ = out.splice(start..start.saturating_add(del_count), ins);
            vm.alloc_arr(out)
        }
        "concat" => {
            let mut out = items;
            for &arg in args {
                if let Some(oaid) = arg.as_arr_id() {
                    if let Some(other) = vm.arrays.get(oaid as usize) {
                        out.extend_from_slice(other);
                    }
                } else {
                    out.push(arg);
                }
            }
            vm.alloc_arr(out)
        }
        "reverse" => {
            if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                arr.reverse();
            }
            Ok(JsWord::from_arr_id(aid))
        }
        "toReversed" => {
            let mut out = items;
            out.reverse();
            vm.alloc_arr(out)
        }
        "sort" => {
            let mut sorted = items;
            sort_array_items(vm, &mut sorted, cb, doc)?;
            if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                *arr = sorted;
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
                return Err(JsTrap::TypeError("RangeError: Array.prototype.with index out of range".to_string()));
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
        "findIndex" => {
            for (i, &v) in items.iter().enumerate() {
                let cargs = [v, JsWord::from_int(i as i32), recv];
                let ok = vm.call_word(cb, this_arg, &cargs, doc.as_deref_mut())?;
                if vm.is_truthy(ok) { return Ok(JsWord::from_int(i as i32)); }
            }
            Ok(JsWord::from_int(-1))
        }
        "lastIndexOf" => {
            let len = items.len() as i32;
            let from = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map_or(len - 1, |w| vm.to_num(w) as i32);
            let start = if from < 0 { len.saturating_add(from) } else { from.min(len - 1) };
            let mut idx = start;
            while idx >= 0 {
                if let Some(&v) = items.get(idx as usize) {
                    if vm.strict_eq(v, cb) { return Ok(JsWord::from_int(idx)); }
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
            Ok(JsWord::from_arr_id(aid))
        }
        "flat" => {
            let depth = args.first().copied().filter(|&w| w != JsWord::UNDEFINED).map_or(1usize, |w| vm.to_num(w).max(0.0).min(16.0) as usize);
            fn flatten_into(vm: &RegVm, src: &[JsWord], depth: usize, out: &mut Vec<JsWord>) {
                for &w in src {
                    if depth > 0 {
                        if let Some(oaid) = w.as_arr_id() {
                            if let Some(sub) = vm.arrays.get(oaid as usize) {
                                flatten_into(vm, sub, depth - 1, out);
                                continue;
                            }
                        }
                    }
                    out.push(w);
                }
            }
            let mut out = Vec::new();
            flatten_into(vm, &items, depth, &mut out);
            vm.alloc_arr(out)
        }
        "flatMap" => {
            let mut out = Vec::new();
            for (i, &v) in items.iter().enumerate() {
                let cargs = [v, JsWord::from_int(i as i32), recv];
                let mapped = vm.call_word(cb, this_arg, &cargs, doc.as_deref_mut())?;
                if let Some(oaid) = mapped.as_arr_id() {
                    if let Some(sub) = vm.arrays.get(oaid as usize) {
                        out.extend_from_slice(sub);
                        continue;
                    }
                }
                out.push(mapped);
            }
            vm.alloc_arr(out)
        }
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
        "toString" => {
            let joined: Vec<String> = items.iter().map(|&w| vm.format_word(w)).collect();
            Ok(vm.alloc_str(joined.join(",")))
        }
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

