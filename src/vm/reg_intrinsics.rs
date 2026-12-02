//! Standard intrinsics for ZeroJS/ZeroTS V2: Array, String, Object statics,
//! per-origin storage (`reg_storage`), and core Web Platform APIs (`reg_webapi`).

pub use crate::webapi::{reg_storage, reg_webapi};

use crate::constants::vm_sentinels::{
    KEY_ITER_DONE, KEY_ITER_IDX, KEY_ITER_ITEMS, PREFIX_GET, PREFIX_SET, PREFIX_SYM,
    PREFIX_SYM_FOR, REGEX_MAX_STEPS, SENTINEL_CHAR, SENTINEL_PROTO, SLOT_HIGH_BIT, SLOT_LEN_MASK,
    SLOT_TAG_MASK, U31_MAX,
};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_intrinsics_std::{
    call_host_fn_method, call_host_method, call_object_proto_method, call_std_obj_method,
    is_object_proto_method, new_std_ctor,
};
use crate::reg_vm::{NativeFn, RegVm};
use crate::zero_js_ast::{is_forbidden_global, JsTrap};

pub fn install_web_apis(vm: &mut RegVm) {
    reg_webapi::install_web_apis(vm);
}

pub fn set_non_obj_prop(
    vm: &mut RegVm,
    obj: JsWord,
    sym: SymId,
    val: JsWord,
    doc: Option<&mut Document>,
) -> Result<bool, JsTrap> {
    let name = vm.syms.resolve(sym).to_string();
    vm.check_prop_write_guard(obj, &name)?;
    if obj.as_host() == Some(HostBuiltin::Document) {
        if name == "cookie" {
            let raw = vm.format_word(val);
            reg_storage::set_document_cookie_str(vm, &raw, false)?;
            return Ok(true);
        }
        if name == "adoptedStyleSheets" {
            let sheets = reg_webapi::extract_adopted_sheet_texts(vm, val)?;
            let ksym = vm.syms.intern(reg_webapi::KEY_DOC_ADOPTED_SHEETS);
            vm.globals.insert(ksym, val);
            if let Some(d) = doc {
                d.set_doc_adopted_stylesheets(sheets);
            }
            return Ok(true);
        }
    }
    if let Some(pid) = obj.as_prom_id() {
        let k = SLOT_TAG_MASK | (pid & SLOT_LEN_MASK);
        let oid = match vm.fn_props.get(&k).copied() {
            Some(id) => id,
            None => {
                let ow = vm.alloc_obj(None)?;
                let id = ow.as_obj_id().ok_or(JsTrap::HeapLimitExceeded)?;
                vm.fn_props.insert(k, id);
                id
            }
        };
        vm.set_obj_prop_name(JsWord::from_obj_id(oid), &name, val)?;
        return Ok(true);
    }
    if let Some(cid) = obj.as_class_id() {
        let tag = vm.classes.get(cid as usize).map(|c| vm.syms.resolve(c.name).to_string());
        if let Some(tag_str) = tag {
            let is_storage = tag_str == reg_webapi::CLS_LOCAL_STORAGE
                || tag_str == reg_webapi::CLS_SESSION_STORAGE;
            if is_storage && name != "length" && !name.starts_with(SENTINEL_CHAR) {
                let is_local = tag_str == reg_webapi::CLS_LOCAL_STORAGE;
                let v = vm.format_word(val);
                reg_storage::storage_set_item(vm, is_local, &name, &v)?;
                return Ok(true);
            }
        }
    }
    Ok(false)
}

impl RegVm {
    pub fn install_web_apis(&mut self) {
        reg_webapi::install_web_apis(self);
    }

    pub fn set_document_cookie(&mut self, raw: &str) -> Result<(), JsTrap> {
        reg_storage::set_document_cookie_str(self, raw, false)
    }

    pub fn set_http_cookie(&mut self, raw: &str) -> Result<(), JsTrap> {
        reg_storage::set_document_cookie_str(self, raw, true)
    }

    pub fn get_document_cookie(&self) -> String {
        reg_storage::get_document_cookie_str(self)
    }

    pub fn set_stealth_mode(&mut self, enabled: bool) {
        reg_storage::set_stealth_mode_vm(self, enabled);
    }

    pub fn is_stealth_mode(&self) -> bool {
        reg_storage::is_stealth_mode_vm(self)
    }

    pub fn stealth_clear(&mut self) -> usize {
        reg_storage::stealth_clear_vm(self)
    }
}

pub(crate) fn new_builtin_ctor(
    vm: &mut RegVm,
    host: HostBuiltin,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    new_std_ctor(vm, host, args, doc)
}

pub(crate) fn normalize_builtin_method_name(name: &str) -> &str {
    if let Some(rest) = name.strip_prefix(PREFIX_SYM) {
        if let Some((_, desc)) = rest.split_once(':') {
            if desc == "Symbol.iterator" {
                return "Symbol(Symbol.iterator)";
            }
        }
    }
    name
}

pub(crate) fn alloc_builtin_iter(vm: &mut RegVm, items: Vec<JsWord>) -> Result<JsWord, JsTrap> {
    let arr = vm.alloc_arr(items)?;
    let iter = vm.alloc_obj(None)?;
    vm.set_obj_prop_name(iter, KEY_ITER_ITEMS, arr)?;
    vm.set_obj_prop_name(iter, KEY_ITER_IDX, JsWord::from_int(0))?;
    vm.set_obj_prop_name(iter, KEY_ITER_DONE, JsWord::FALSE)?;
    let next_fn = vm.alloc_native(NativeFn::IterNext)?;
    vm.set_obj_prop_name(iter, "next", next_fn)?;
    let self_fn = vm.alloc_native(NativeFn::ReturnThis)?;
    vm.set_obj_prop_name(iter, "Symbol(Symbol.iterator)", self_fn)?;
    if let Some(sym_w) = vm.get_symbol_static_prop("iterator")? {
        let key = vm.format_word(sym_w);
        vm.set_obj_prop_name(iter, &key, self_fn)?;
    }
    Ok(iter)
}

pub(crate) fn call_method_builtin(
    vm: &mut RegVm,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    call_method_builtin_inner(vm, recv, name, args, doc, true)
}

pub(crate) fn call_method_builtin_native(
    vm: &mut RegVm,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    call_method_builtin_inner(vm, recv, name, args, doc, false)
}

fn call_method_builtin_inner(
    vm: &mut RegVm,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
    allow_ce_webapi_override: bool,
) -> Result<JsWord, JsTrap> {
    let name = normalize_builtin_method_name(name);
    if let Some(aid) = recv.as_arr_id() { return call_array_method(vm, aid, name, args, doc); }
    if let Some(sid) = recv.as_str_id() { return call_string_method(vm, sid, name, args, doc); }
    if let Some(host) = recv.as_host() {
        if let Some(res) = call_host_fn_method(vm, host, name, args, doc.as_deref_mut())? {
            return Ok(res);
        }
        if host == HostBuiltin::Object {
            if is_object_proto_method(name) {
                return call_object_proto_method(vm, recv, name, args, doc);
            }
            return call_object_static(vm, name, args, doc.as_deref());
        }
        return call_host_method(vm, host, name, args, doc);
    }
    if let Some(nid) = recv.as_nat_id() {
        match vm.native_fns.get(nid as usize) {
            Some(NativeFn::DateCtor) if name == "now" => {
                let ms = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0.0, |d| d.as_secs_f64() * 1000.0);
                return Ok(JsWord::from_num(ms));
            }
            Some(NativeFn::StringCtor) if name == "fromCharCode" => {
                let mut out = String::with_capacity(args.len());
                for &w in args {
                    let code = (vm.to_num(w) as u32) & 0xFFFF;
                    if let Some(ch) = char::from_u32(code) {
                        out.push(ch);
                    }
                }
                return Ok(vm.alloc_str(out));
            }
            Some(NativeFn::StringCtor) if name == "raw" => {
                return vm.exec_proto_tearoff(
                    crate::reg_vm::BuiltInProtoKind::String,
                    "__static_raw",
                    recv,
                    args,
                    doc,
                );
            }
            Some(NativeFn::NumberCtor) => match name {
                "isNaN" => {
                    let res = args.first().and_then(|&w| w.as_f64()).is_some_and(f64::is_nan);
                    return Ok(JsWord::from_bool(res));
                }
                "isFinite" => {
                    let res = args.first().and_then(|&w| w.as_f64()).is_some_and(f64::is_finite);
                    return Ok(JsWord::from_bool(res));
                }
                "isInteger" => {
                    let res = args
                        .first()
                        .and_then(|&w| w.as_f64())
                        .is_some_and(|n| n.is_finite() && n.fract() == 0.0);
                    return Ok(JsWord::from_bool(res));
                }
                "isSafeInteger" => {
                    let res = args
                        .first()
                        .and_then(|&w| w.as_f64())
                        .is_some_and(|n| n.is_finite() && n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0);
                    return Ok(JsWord::from_bool(res));
                }
                _ => {}
            },
            _ => {}
        }
    }
    if allow_ce_webapi_override {
        call_std_obj_method(vm, recv, name, args, doc)
    } else {
        crate::reg_intrinsics_std::call_std_obj_method_native(vm, recv, name, args, doc)
    }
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

fn call_array_method(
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

fn extract_regexp(vm: &RegVm, w: JsWord) -> Option<(String, String)> {
    let oid = w.as_obj_id()?;
    Some((vm.format_word(vm.get_obj_prop_by_name(oid, "source")?), vm.format_word(vm.get_obj_prop_by_name(oid, "flags")?)))
}

fn regex_collect(pat: &str, flg: &str, text: &str, all: bool) -> Vec<crate::reg_vm_ic::ReDetailedMatch> {
    let clen = text.chars().count();
    let (mut out, mut pos, mut guard) = (Vec::new(), 0usize, 0usize);
    while pos <= clen && guard < REGEX_MAX_STEPS {
        guard = guard.saturating_add(1);
        let Some((st, en, groups, gnames)) = crate::reg_vm_ic::regex_find_detailed(pat, flg, text, pos) else { break; };
        out.push((st, en, groups, gnames));
        if !all { break; }
        pos = if en == st { en.saturating_add(1) } else { en };
    }
    out
}

fn expand_rep_tpl(tpl: &str, full: &str, groups: &[Option<String>]) -> String {
    let (mut out, mut it) = (String::with_capacity(tpl.len()), tpl.chars().peekable());
    while let Some(c) = it.next() {
        if c != '$' { out.push(c); continue; }
        match it.peek().copied() {
            Some('$') => { let _ = it.next(); out.push('$'); }
            Some('&') => { let _ = it.next(); out.push_str(full); }
            Some(d) if d.is_ascii_digit() && d != '0' => {
                let _ = it.next();
                if let Some(Some(g)) = groups.get((d as usize).saturating_sub('1' as usize)) { out.push_str(g); }
            }
            _ => out.push('$'),
        }
    }
    out
}

fn call_string_replace(
    vm: &mut RegVm, s: &str, args: &[JsWord], replace_all: bool, mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let (search, rep_w) = (args.first().copied().unwrap_or(JsWord::UNDEFINED), args.get(1).copied().unwrap_or(JsWord::UNDEFINED));
    let rep_is_fn = rep_w.as_func_id().is_some() || rep_w.as_nat_id().is_some();
    if let Some((pat, flg)) = extract_regexp(vm, search) {
        if replace_all && !flg.contains('g') { return Err(JsTrap::TypeError("replaceAll requires global RegExp".to_string())); }
        let (chars, tpl) = (s.chars().collect::<Vec<_>>(), if rep_is_fn { String::new() } else { vm.format_word(rep_w) });
        let (mut out, mut last) = (String::new(), 0usize);
        for (st, en, gs, _) in regex_collect(&pat, &flg, s, replace_all || flg.contains('g')) {
            if let Some(seg) = chars.get(last..st) { out.extend(seg); }
            let full: String = chars.get(st..en).unwrap_or(&[]).iter().collect();
            if rep_is_fn {
                let mut ca = vec![vm.alloc_str(full)];
                ca.extend(gs.into_iter().map(|g| g.map_or(JsWord::UNDEFINED, |t| vm.alloc_str(t))));
                ca.extend([JsWord::from_int(st as i32), vm.alloc_str(s.to_string())]);
                let r = vm.call_word(rep_w, JsWord::UNDEFINED, &ca, doc.as_deref_mut())?;
                out.push_str(&vm.format_word(r));
            } else { out.push_str(&expand_rep_tpl(&tpl, &full, &gs)); }
            last = en;
        }
        if let Some(tail) = chars.get(last..) { out.extend(tail); }
        return Ok(vm.alloc_str(out));
    }
    let needle = vm.format_word(search);
    if !rep_is_fn {
        let rep = vm.format_word(rep_w);
        let out = if !replace_all { s.replacen(&needle, &rep, 1) }
            else if needle.is_empty() { format!("{rep}{}", s.chars().map(|c| format!("{c}{rep}")).collect::<String>()) }
            else { s.replace(&needle, &rep) };
        return Ok(vm.alloc_str(out));
    }
    let (mut out, mut rest, mut off) = (String::new(), s, 0usize);
    while let Some(idx) = if needle.is_empty() { Some(0) } else { rest.find(&needle) } {
        out.push_str(rest.get(..idx).unwrap_or(""));
        let (mw, sw) = (vm.alloc_str(needle.clone()), vm.alloc_str(s.to_string()));
        let r = vm.call_word(rep_w, JsWord::UNDEFINED, &[mw, JsWord::from_int(off.saturating_add(idx) as i32), sw], doc.as_deref_mut())?;
        out.push_str(&vm.format_word(r));
        if !replace_all { out.push_str(rest.get(idx.saturating_add(needle.len())..).unwrap_or("")); rest = ""; break; }
        let adv = if needle.is_empty() { let Some(ch) = rest.chars().next() else { rest = ""; break; }; out.push(ch); ch.len_utf8() } else { idx.saturating_add(needle.len()) };
        rest = rest.get(adv..).unwrap_or("");
        off = off.saturating_add(adv);
    }
    out.push_str(rest);
    Ok(vm.alloc_str(out))
}

fn arr_from_index(vm: &RegVm, arg: Option<&JsWord>, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let Some(&w) = arg else { return 0; };
    let n = vm.to_num(w);
    if n.is_nan() {
        return 0;
    }
    if n >= len as f64 {
        return len;
    }
    let i = n.trunc();
    if i < 0.0 {
        let off = (len as f64) + i;
        if off <= 0.0 { 0 } else { off as usize }
    } else {
        i as usize
    }
}

fn str_char_byte_idx(s: &str, char_pos: usize) -> usize {
    if char_pos == 0 {
        return 0;
    }
    s.char_indices().nth(char_pos).map_or(s.len(), |(b, _)| b)
}

fn str_pos_arg(
    vm: &RegVm,
    arg: Option<&JsWord>,
    undef_pos: usize,
    nan_pos: usize,
    char_len: usize,
) -> usize {
    let Some(&w) = arg else { return undef_pos; };
    if w == JsWord::UNDEFINED {
        return undef_pos;
    }
    let n = vm.to_num(w);
    if n.is_nan() {
        return nan_pos;
    }
    if n <= 0.0 {
        0
    } else if n >= char_len as f64 {
        char_len
    } else {
        n as usize
    }
}

fn locale_case_convert(vm: &RegVm, s: &str, args: &[JsWord], upper: bool) -> String {
    let raw_loc = match args.first().copied().filter(|&w| w != JsWord::UNDEFINED) {
        Some(w) if w.as_arr_id().is_some() => w
            .as_arr_id()
            .and_then(|aid| vm.arrays.get(aid as usize))
            .and_then(|arr| arr.first().copied())
            .map(|item| vm.format_word(item)),
        Some(w) => Some(vm.format_word(w)),
        None => None,
    };
    let is_turkic = raw_loc.as_deref().is_some_and(|loc| {
        let low = loc.to_ascii_lowercase();
        low == "tr" || low.starts_with("tr-") || low == "az" || low.starts_with("az-")
    });
    if is_turkic {
        let mut out = String::with_capacity(s.len());
        for ch in s.chars() {
            if upper {
                match ch {
                    'i' => out.push('\u{0130}'),
                    '\u{0131}' => out.push('I'),
                    _ => out.extend(ch.to_uppercase()),
                }
            } else {
                match ch {
                    'I' => out.push('\u{0131}'),
                    '\u{0130}' => out.push('i'),
                    _ => out.extend(ch.to_lowercase()),
                }
            }
        }
        return out;
    }
    if upper {
        s.to_uppercase()
    } else {
        s.to_lowercase()
    }
}

fn call_string_method(
    vm: &mut RegVm, sid: u32, name: &str, args: &[JsWord], doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let s = vm.strings.get(sid as usize).cloned().unwrap_or_default();
    let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    let char_len = s.chars().count();
    match name {
        "trim" => Ok(vm.alloc_str(s.trim().to_string())),
        "toLowerCase" => Ok(vm.alloc_str(s.to_lowercase())),
        "toUpperCase" => Ok(vm.alloc_str(s.to_uppercase())),
        "toLocaleLowerCase" => {
            let out = locale_case_convert(vm, &s, args, false);
            Ok(vm.alloc_str(out))
        }
        "toLocaleUpperCase" => {
            let out = locale_case_convert(vm, &s, args, true);
            Ok(vm.alloc_str(out))
        }
        "includes" => {
            let pos = str_pos_arg(vm, args.get(1), 0, 0, char_len);
            let start_b = str_char_byte_idx(&s, pos);
            Ok(JsWord::from_bool(s[start_b..].contains(&a0)))
        }
        "startsWith" => {
            let pos = str_pos_arg(vm, args.get(1), 0, 0, char_len);
            let start_b = str_char_byte_idx(&s, pos);
            Ok(JsWord::from_bool(s[start_b..].starts_with(&a0)))
        }
        "endsWith" => {
            let end_pos = str_pos_arg(vm, args.get(1), char_len, 0, char_len);
            let end_b = str_char_byte_idx(&s, end_pos);
            Ok(JsWord::from_bool(s[..end_b].ends_with(&a0)))
        }
        "indexOf" => {
            let pos = str_pos_arg(vm, args.get(1), 0, 0, char_len);
            let start_b = str_char_byte_idx(&s, pos);
            let idx = s[start_b..]
                .find(&a0)
                .map_or(-1, |rel| s[..start_b + rel].chars().count() as i32);
            Ok(JsWord::from_int(idx))
        }
        "search" => {
            let (pat, flg) = match args.first().copied().filter(|&w| w != JsWord::UNDEFINED) {
                Some(w) => extract_regexp(vm, w).unwrap_or_else(|| (vm.format_word(w), String::new())),
                None => (String::new(), String::new()),
            };
            let idx = crate::reg_vm_ic::regex_find(&pat, &flg, &s, 0)
                .map_or(-1, |(st, _, _)| st as i32);
            Ok(JsWord::from_int(idx))
        }
        "replace" | "replaceAll" => call_string_replace(vm, &s, args, name == "replaceAll", doc),
        "match" | "matchAll" => {
            let is_all = name == "matchAll";
            let (pat, flg) = match args.first().and_then(|&w| extract_regexp(vm, w)) {
                Some((_, f)) if is_all && !f.contains('g') => return Err(JsTrap::TypeError("matchAll requires global RegExp".to_string())),
                Some(pf) => pf,
                None => (a0.clone(), if is_all { "g".to_string() } else { String::new() }),
            };
            let chars: Vec<char> = s.chars().collect();
            let ms = regex_collect(&pat, &flg, &s, is_all || flg.contains('g'));
            if is_all {
                let mut out = Vec::with_capacity(ms.len());
                for (st, en, gs, gnames) in ms {
                    out.push(vm.build_regex_match_array(&s, &chars, st, en, &gs, &gnames)?);
                }
                vm.alloc_arr(out)
            } else if flg.contains('g') {
                if ms.is_empty() { return Ok(JsWord::NULL); }
                let arr: Vec<JsWord> = ms.into_iter().map(|(st, en, _, _)| vm.alloc_str(chars.get(st..en).unwrap_or(&[]).iter().collect())).collect();
                vm.alloc_arr(arr)
            } else if let Some((st, en, gs, gnames)) = ms.into_iter().next() {
                vm.build_regex_match_array(&s, &chars, st, en, &gs, &gnames)
            } else { Ok(JsWord::NULL) }
        }
        "split" => {
            let limit = args
                .get(1)
                .copied()
                .filter(|&w| w != JsWord::UNDEFINED)
                .map(|w| vm.to_num(w).max(0.0) as usize);
            if limit == Some(0) {
                return vm.alloc_arr(Vec::new());
            }
            if let Some((pat, flg)) = args.first().and_then(|&w| extract_regexp(vm, w)) {
                let chars: Vec<char> = s.chars().collect();
                let ms = regex_collect(&pat, &flg, &s, true);
                if s.is_empty() {
                    let out = if ms.is_empty() { vec![vm.alloc_str(String::new())] } else { Vec::new() };
                    return vm.alloc_arr(out);
                }
                let mut out = Vec::new();
                let mut last = 0usize;
                for (st, en, gs, _) in ms {
                    if (st == en && (st == 0 || st == chars.len())) || st < last {
                        continue;
                    }
                    let seg: String = chars.get(last..st).unwrap_or(&[]).iter().collect();
                    out.push(vm.alloc_str(seg));
                    if limit.is_some_and(|l| out.len() >= l) { break; }
                    for g in gs {
                        out.push(g.map_or(JsWord::UNDEFINED, |t| vm.alloc_str(t)));
                        if limit.is_some_and(|l| out.len() >= l) { break; }
                    }
                    if limit.is_some_and(|l| out.len() >= l) { break; }
                    last = en;
                }
                if limit.is_none_or(|l| out.len() < l) {
                    let tail: String = chars.get(last..).unwrap_or(&[]).iter().collect();
                    out.push(vm.alloc_str(tail));
                }
                return vm.alloc_arr(out);
            }
            let parts: Vec<JsWord> = if args.first().is_none_or(|&w| w == JsWord::UNDEFINED) {
                vec![vm.alloc_str(s)]
            } else if a0.is_empty() {
                s.chars().map(|c| vm.alloc_str(c.to_string())).collect()
            } else {
                s.split(&a0).map(|p| vm.alloc_str(p.to_string())).collect()
            };
            let limited = match limit {
                Some(l) => parts.into_iter().take(l).collect(),
                None => parts,
            };
            vm.alloc_arr(limited)
        }
        "at" => {
            let chars: Vec<char> = s.chars().collect();
            let len = chars.len() as i32;
            let i = args.first().map_or(0, |&w| vm.to_num(w) as i32);
            let idx = if i < 0 { len.saturating_add(i) } else { i };
            if idx >= 0 && idx < len {
                Ok(chars.get(idx as usize).map_or(JsWord::UNDEFINED, |c| vm.alloc_str(c.to_string())))
            } else {
                Ok(JsWord::UNDEFINED)
            }
        }
        "slice" => {
            let chars: Vec<char> = s.chars().collect();
            let len = chars.len() as i32;
            let st = norm_idx(args.first().map_or(0, |&w| vm.to_num(w) as i32), len);
            let en = norm_idx(args.get(1).map_or(len, |&w| vm.to_num(w) as i32), len);
            let out: String = if st <= en { chars.get(st..en).unwrap_or(&[]).iter().collect() } else { String::new() };
            Ok(vm.alloc_str(out))
        }
        "charAt" => {
            let idx = args.first().map_or(0, |&w| vm.to_num(w) as usize);
            let out = s.chars().nth(idx).map_or_else(String::new, |c| c.to_string());
            Ok(vm.alloc_str(out))
        }
        "charCodeAt" | "codePointAt" => {
            let idx = args.first().map_or(0, |&w| vm.to_num(w) as usize);
            let code = s.chars().nth(idx).map(|c| c as u32 as i32);
            match (name, code) {
                ("charCodeAt", Some(v)) => Ok(JsWord::from_int(v)),
                ("charCodeAt", None) => Ok(JsWord::from_f64(f64::NAN)),
                (_, Some(v)) => Ok(JsWord::from_int(v)),
                (_, None) => Ok(JsWord::UNDEFINED),
            }
        }
        "substring" => {
            let chars: Vec<char> = s.chars().collect();
            let len = chars.len() as i32;
            let a = args.first().map_or(0, |&w| vm.to_num(w) as i32).max(0).min(len) as usize;
            let b = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map_or(len, |w| vm.to_num(w) as i32).max(0).min(len) as usize;
            let (st, en) = if a <= b { (a, b) } else { (b, a) };
            Ok(vm.alloc_str(chars.get(st..en).unwrap_or(&[]).iter().collect()))
        }
        "substr" => {
            let chars: Vec<char> = s.chars().collect();
            let len = chars.len() as i32;
            let st = norm_idx(args.first().map_or(0, |&w| vm.to_num(w) as i32), len);
            let cnt = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map_or(len, |w| vm.to_num(w) as i32).max(0) as usize;
            let en = st.saturating_add(cnt).min(chars.len());
            Ok(vm.alloc_str(chars.get(st..en).unwrap_or(&[]).iter().collect()))
        }
        "lastIndexOf" => {
            let pos = str_pos_arg(vm, args.get(1), char_len, char_len, char_len);
            if a0.is_empty() {
                return Ok(JsWord::from_int(pos as i32));
            }
            let end_chars = pos.saturating_add(a0.chars().count()).min(char_len);
            let end_b = str_char_byte_idx(&s, end_chars);
            let idx = s[..end_b]
                .rfind(&a0)
                .map_or(-1, |b| s[..b].chars().count() as i32);
            Ok(JsWord::from_int(idx))
        }
        "repeat" => {
            let n = args.first().map_or(0, |&w| vm.to_num(w).max(0.0).min(65536.0) as usize);
            Ok(vm.alloc_str(s.repeat(n)))
        }
        "padStart" | "padEnd" => {
            let target_len = args.first().map_or(0, |&w| vm.to_num(w).max(0.0).min(65536.0) as usize);
            let cur_len = s.chars().count();
            if cur_len >= target_len {
                return Ok(JsWord::from_str_id(sid));
            }
            let pad_str = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map_or_else(|| " ".to_string(), |w| vm.format_word(w));
            if pad_str.is_empty() {
                return Ok(JsWord::from_str_id(sid));
            }
            let need = target_len - cur_len;
            let pad_chars: Vec<char> = pad_str.chars().collect();
            let mut pad = String::with_capacity(need);
            for i in 0..need {
                if let Some(&c) = pad_chars.get(i % pad_chars.len()) {
                    pad.push(c);
                }
            }
            let out = if name == "padStart" { format!("{pad}{s}") } else { format!("{s}{pad}") };
            Ok(vm.alloc_str(out))
        }
        "trimStart" | "trimLeft" => Ok(vm.alloc_str(s.trim_start().to_string())),
        "trimEnd" | "trimRight" => Ok(vm.alloc_str(s.trim_end().to_string())),
        "normalize" => {
            let form = match args.first().copied() {
                None | Some(JsWord::UNDEFINED) => "NFC".to_string(),
                Some(w) => vm.format_word(w),
            };
            if !matches!(form.as_str(), "NFC" | "NFD" | "NFKC" | "NFKD") {
                let msg = vm.alloc_str(
                    "The normalization form should be one of NFC, NFD, NFKC, NFKD.".to_string(),
                );
                let err = vm.alloc_error_obj("RangeError", &[msg])?;
                vm.last_exc = err;
                return Err(JsTrap::RuntimeError(format!(
                    "RangeError: invalid normalization form {form}"
                )));
            }
            if s.is_ascii() {
                return Ok(JsWord::from_str_id(sid));
            }
            Ok(vm.alloc_str(normalize_unicode_str(&s, &form)))
        }
        "toString" | "valueOf" => Ok(JsWord::from_str_id(sid)),
        "Symbol(Symbol.iterator)" => {
            let chars: Vec<JsWord> = s.chars().map(|c| vm.alloc_str(c.to_string())).collect();
            alloc_builtin_iter(vm, chars)
        }
        "concat" => {
            let mut out = s;
            for &w in args {
                out.push_str(&vm.format_word(w));
            }
            Ok(vm.alloc_str(out))
        }
        "localeCompare" => {
            let other = args
                .first()
                .map(|&w| vm.format_word(w))
                .unwrap_or_else(|| "undefined".to_string());
            let ord = match s.cmp(&other) {
                std::cmp::Ordering::Less => -1,
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => 1,
            };
            Ok(JsWord::from_int(ord))
        }
        _ if is_object_proto_method(name) => {
            call_object_proto_method(vm, JsWord::from_str_id(sid), name, args, doc)
        }
        _ => Err(JsTrap::TypeError(format!("unknown String.{name}"))),
    }
}

fn desc_bool_flag(vm: &RegVm, desc_w: JsWord, key: &str) -> Option<bool> {
    let doid = desc_w.as_obj_id()?;
    let o = vm.objects.get(doid as usize)?;
    let sym = vm.syms.get(key)?;
    let sl = vm.shapes.lookup(o.shape, sym)?;
    let v = o.slots.get(usize::from(sl)).copied()?;
    Some(vm.is_truthy(v))
}

fn apply_prop_descriptor(
    vm: &mut RegVm,
    target: JsWord,
    prop: &str,
    desc_w: JsWord,
) -> Result<(), JsTrap> {
    if prop.starts_with(SENTINEL_CHAR) {
        return Ok(());
    }
    let val_sym = vm.syms.intern("value");
    let get_sym = vm.syms.intern("get");
    let set_sym = vm.syms.intern("set");
    let (has_val, val_w, has_get, get_w, has_set, set_w) = desc_w
        .as_obj_id()
        .and_then(|doid| vm.objects.get(doid as usize))
        .map(|o| {
            let v = vm.shapes.lookup(o.shape, val_sym).and_then(|sl| o.slots.get(usize::from(sl)).copied());
            let g = vm.shapes.lookup(o.shape, get_sym).and_then(|sl| o.slots.get(usize::from(sl)).copied());
            let s = vm.shapes.lookup(o.shape, set_sym).and_then(|sl| o.slots.get(usize::from(sl)).copied());
            (v.is_some(), v.unwrap_or(JsWord::UNDEFINED), g.is_some(), g.unwrap_or(JsWord::UNDEFINED), s.is_some(), s.unwrap_or(JsWord::UNDEFINED))
        })
        .unwrap_or((false, JsWord::UNDEFINED, false, JsWord::UNDEFINED, false, JsWord::UNDEFINED));
    if has_val {
        vm.check_prop_write_guard_val(target, prop, val_w)?;
    } else {
        vm.check_prop_write_guard(target, prop)?;
    }
    if target.as_host() == Some(HostBuiltin::Window) && is_forbidden_global(prop) {
        return Err(JsTrap::DynamicCodeForbidden);
    }
    if target.is_nullish() {
        return Err(JsTrap::TypeError("Object.defineProperty called on non-object".to_string()));
    }
    if !vm.proxy_targets.is_empty() {
        if let Some(oid) = target.as_obj_id() {
            if let Some(&(ptarget, handler)) = vm.proxy_targets.get(&oid) {
                if ptarget == JsWord::UNDEFINED {
                    return Err(JsTrap::TypeError("Cannot perform 'defineProperty' on a proxy that has been revoked".to_string()));
                }
                let trap = vm.get_prop_by_name_val(handler, "defineProperty", None)?;
                if vm.is_callable_word(trap) {
                    let prop_w = vm.alloc_str(prop.to_string());
                    let _ = vm.call_word(trap, handler, &[ptarget, prop_w, desc_w], None)?;
                    return Ok(());
                }
                return apply_prop_descriptor(vm, ptarget, prop, desc_w);
            }
        }
    }
    let wr_opt = desc_bool_flag(vm, desc_w, "writable");
    let en_opt = desc_bool_flag(vm, desc_w, "enumerable");
    let cf_opt = desc_bool_flag(vm, desc_w, "configurable");
    let compute_flags = |vm: &RegVm, toid: u32, sym: SymId| -> u8 {
        let exists = vm.objects.get(toid as usize).is_some_and(|o| vm.shapes.lookup(o.shape, sym).is_some());
        let prev = if exists { vm.get_prop_flags(toid, sym) } else { 7 };
        let w = wr_opt.unwrap_or((prev & 1) == 0);
        let e = en_opt.unwrap_or((prev & 2) == 0);
        let c = cf_opt.unwrap_or((prev & 4) == 0);
        (if w { 0 } else { 1 }) | (if e { 0 } else { 2 }) | (if c { 0 } else { 4 })
    };

    if has_get || has_set {
        if has_val {
            return Err(JsTrap::TypeError("Invalid property descriptor. Cannot both specify accessors and a value".to_string()));
        }
        if get_w != JsWord::UNDEFINED && !vm.is_callable_word(get_w) {
            return Err(JsTrap::TypeError("Getter must be a function".to_string()));
        }
        if set_w != JsWord::UNDEFINED && !vm.is_callable_word(set_w) {
            return Err(JsTrap::TypeError("Setter must be a function".to_string()));
        }
        let target_oid = if let Some(oid) = target.as_obj_id() {
            Some(oid)
        } else if let Some(eid) = target.as_elem_id() {
            Some(vm.ensure_elem_expando_oid(eid)?)
        } else {
            vm.ensure_callable_props_oid(target)?
        };
        if let Some(toid) = target_oid {
            if vm
                .objects
                .get(toid as usize)
                .is_some_and(|o| o.proto_tier == crate::nanbox::ProtoTier::PrimordialCore)
            {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            let sym = vm.syms.intern(prop);
            if let Some(o) = vm.objects.get(toid as usize) {
                if o.frozen {
                    return Ok(());
                }
                if (o.sealed || o.non_extensible) && vm.shapes.lookup(o.shape, sym).is_none() {
                    return Ok(());
                }
            }
            let next_flags = compute_flags(vm, toid, sym);
            let shape = vm.objects.get(toid as usize).map_or(vm.shapes.empty_shape(), |o| o.shape);
            if vm.shapes.lookup(shape, sym).is_none() {
                let (next_shape, slot_idx) = vm.shapes.transition(shape, sym, &vm.syms)?;
                if let Some(o) = vm.objects.get_mut(toid as usize) {
                    o.shape = next_shape;
                    let idx = usize::from(slot_idx);
                    if idx == o.slots.len() {
                        o.slots.push(JsWord::UNDEFINED);
                    } else if let Some(s) = o.slots.get_mut(idx) {
                        *s = JsWord::UNDEFINED;
                    }
                }
            } else if let Some(slot_idx) = vm.shapes.lookup(shape, sym) {
                if let Some(s) = vm.objects.get_mut(toid as usize).and_then(|o| o.slots.get_mut(usize::from(slot_idx))) {
                    *s = JsWord::UNDEFINED;
                }
            }
            let (prev_get, prev_set) = vm.get_accessor(toid, sym).unwrap_or((JsWord::UNDEFINED, JsWord::UNDEFINED));
            let next_get = if has_get { get_w } else { prev_get };
            let next_set = if has_set { set_w } else { prev_set };
            vm.set_accessor(toid, sym, next_get, next_set);
            vm.set_prop_flags(toid, sym, next_flags);
        }
        return Ok(());
    }

    let sym = vm.syms.intern(prop);
    let existing_oid = target
        .as_obj_id()
        .or_else(|| vm.get_callable_props_oid(target))
        .or_else(|| target.as_elem_id().and_then(|eid| vm.elem_expandos.get(&eid).copied()));
    if !vm.accessors.is_empty() {
        if let Some(toid) = existing_oid {
            vm.clear_accessor(toid, sym);
        }
    }
    let next_flags = existing_oid.map(|toid| compute_flags(vm, toid, sym));
    if !has_val {
        if let Some(toid) = existing_oid {
            if vm.objects.get(toid as usize).is_some_and(|o| vm.shapes.lookup(o.shape, sym).is_some()) {
                if let Some(f) = next_flags { vm.set_prop_flags(toid, sym, f); }
                return Ok(());
            }
        }
        if prop == "prototype" && vm.resolve_proto_prop_mut(target)?.is_some() {
            if let Some(toid) = vm.ensure_callable_props_oid(target)? {
                let prev = if vm.prop_flags.contains_key(&(toid, sym.0)) {
                    vm.get_prop_flags(toid, sym)
                } else {
                    6
                };
                let w = wr_opt.unwrap_or((prev & 1) == 0);
                let e = en_opt.unwrap_or((prev & 2) == 0);
                let c = cf_opt.unwrap_or((prev & 4) == 0);
                let f = (if w { 0 } else { 1 }) | (if e { 0 } else { 2 }) | (if c { 0 } else { 4 });
                vm.set_prop_flags(toid, sym, f);
            }
            return Ok(());
        }
    }
    if let Some(toid) = existing_oid {
        vm.set_prop_flags(toid, sym, 0);
    }
    if let Some(toid) = target.as_obj_id() {
        let tier = vm.objects.get(toid as usize).map(|o| o.proto_tier);
        if tier == Some(crate::nanbox::ProtoTier::WebIdlIface)
            && (prop == "__proto__" || prop == "constructor")
        {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        if prop != "__proto__" {
            vm.check_proto_write_policy(toid, prop, Some(val_w))?;
            vm.set_obj_slot_sym(toid, sym, val_w)?;
            let f = next_flags.unwrap_or_else(|| {
                let w = wr_opt.unwrap_or(false);
                let e = en_opt.unwrap_or(false);
                let c = cf_opt.unwrap_or(false);
                (if w { 0 } else { 1 }) | (if e { 0 } else { 2 }) | (if c { 0 } else { 4 })
            });
            vm.set_prop_flags(toid, sym, f);
            return Ok(());
        }
    }
    vm.set_obj_prop_name(target, prop, val_w)?;
    let final_oid = target
        .as_obj_id()
        .or_else(|| vm.get_callable_props_oid(target))
        .or_else(|| target.as_elem_id().and_then(|eid| vm.elem_expandos.get(&eid).copied()));
    if let Some(toid) = final_oid {
        let f = next_flags.unwrap_or_else(|| {
            let w = wr_opt.unwrap_or(false);
            let e = en_opt.unwrap_or(false);
            let c = cf_opt.unwrap_or(false);
            (if w { 0 } else { 1 }) | (if e { 0 } else { 2 }) | (if c { 0 } else { 4 })
        });
        vm.set_prop_flags(toid, sym, f);
    }
    Ok(())
}

pub(crate) fn copy_own_enumerable(vm: &mut RegVm, dst: JsWord, src: JsWord) -> Result<(), JsTrap> {
    if let Some(aid) = src.as_arr_id() {
        let len = vm.arrays.get(aid as usize).map_or(0, Vec::len);
        for i in 0..len {
            let v = vm.arrays.get(aid as usize).and_then(|a| a.get(i).copied()).unwrap_or(JsWord::UNDEFINED);
            vm.set_obj_prop_name(dst, &i.to_string(), v)?;
        }
        return Ok(());
    }
    if let Some(sid) = src.as_obj_id().or_else(|| vm.get_callable_props_oid(src)) {
        for (k, v) in read_obj_enumerable_pairs_inner(vm, src, sid, true)? {
            vm.set_obj_prop_name(dst, &k, v)?;
        }
    }
    Ok(())
}

pub(crate) fn read_obj_enumerable_pairs(
    vm: &mut RegVm,
    target: JsWord,
    oid: u32,
) -> Result<Vec<(String, JsWord)>, JsTrap> {
    read_obj_enumerable_pairs_inner(vm, target, oid, false)
}

fn read_obj_enumerable_pairs_inner(
    vm: &mut RegVm,
    target: JsWord,
    oid: u32,
    include_symbols: bool,
) -> Result<Vec<(String, JsWord)>, JsTrap> {
    let (syms, slots) = vm
        .objects
        .get(oid as usize)
        .map(|o| (vm.shapes.prop_syms(o.shape).to_vec(), o.slots.clone()))
        .unwrap_or_default();
    let mut out = Vec::with_capacity(syms.len());
    for (s, v) in syms.into_iter().zip(slots) {
        let k = vm.syms.resolve(s).to_string();
        let is_sym = k.starts_with(PREFIX_SYM) || k.starts_with(PREFIX_SYM_FOR);
        if !k.starts_with(SENTINEL_CHAR)
            && (include_symbols || !is_sym)
            && vm.is_prop_enumerable(oid, s)
        {
            let val = if !vm.accessors.is_empty() && vm.get_accessor(oid, s).is_some() {
                vm.get_prop_by_name_val(target, &k, None)?
            } else {
                v
            };
            out.push((k, val));
        }
    }
    Ok(out)
}

fn call_object_static(
    vm: &mut RegVm,
    name: &str,
    args: &[JsWord],
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    let first_oid = args.first().and_then(|&w| w.as_obj_id().or_else(|| vm.get_callable_props_oid(w)));
    match name {
        "keys" | "getOwnPropertyNames" => {
            if !vm.proxy_targets.is_empty() {
                if let Some(oid) = target.as_obj_id() {
                    if let Some(&(ptarget, handler)) = vm.proxy_targets.get(&oid) {
                        if ptarget == JsWord::UNDEFINED {
                            return Err(JsTrap::TypeError("Proxy revoked".to_string()));
                        }
                        let trap = vm.get_prop_by_name_val(handler, "ownKeys", None)?;
                        if vm.is_callable_word(trap) {
                            let arr_w = vm.call_word(trap, handler, &[ptarget], None)?;
                            if let Some(aid) = arr_w.as_arr_id() {
                                let raw = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
                                let filtered: Vec<JsWord> = raw.into_iter().filter(|&kw| {
                                    let s = kw.as_str_id().and_then(|id| vm.strings.get(id as usize)).map_or("", String::as_str);
                                    !s.starts_with(SENTINEL_CHAR) && !s.starts_with(PREFIX_SYM) && !s.starts_with(PREFIX_SYM_FOR)
                                }).collect();
                                return vm.alloc_arr(filtered);
                            }
                        }
                        return call_object_static(vm, name, &[ptarget], doc);
                    }
                }
            }
            let mut keys = Vec::new();
            if let Some(aid) = target.as_arr_id() {
                let len = vm.arrays.get(aid as usize).map_or(0, Vec::len);
                for i in 0..len {
                    keys.push(vm.alloc_str(i.to_string()));
                }
                if name == "getOwnPropertyNames" {
                    keys.push(vm.alloc_str("length".to_string()));
                }
            }
            let mut seen = std::collections::HashSet::new();
            if let Some(oid) = first_oid {
                let syms = vm.objects.get(oid as usize).map(|o| vm.shapes.prop_syms(o.shape).to_vec()).unwrap_or_default();
                for s in syms {
                    if name == "keys" && !vm.is_prop_enumerable(oid, s) {
                        continue;
                    }
                    let n = vm.syms.resolve(s).to_string();
                    if !n.starts_with(SENTINEL_CHAR) && !n.starts_with(PREFIX_SYM) && !n.starts_with(PREFIX_SYM_FOR)
                        && (name != "getOwnPropertyNames" || seen.insert(n.clone()))
                    {
                        keys.push(vm.alloc_str(n));
                    }
                }
                if name == "getOwnPropertyNames" {
                    if let Some(&key) = vm.user_proto_owner.get(&oid) {
                        if (key & SLOT_HIGH_BIT) != 0 {
                            for n in vm.collect_class_own_prop_names(key & U31_MAX, false, &mut seen) {
                                keys.push(vm.alloc_str(n));
                            }
                        }
                    }
                }
            }
            if name == "getOwnPropertyNames" {
                if let Some(cid) = target.as_class_id() {
                    for n in vm.collect_class_own_prop_names(cid, true, &mut seen) {
                        keys.push(vm.alloc_str(n));
                    }
                }
            }
            vm.alloc_arr(keys)
        }
        "getOwnPropertySymbols" => {
            let Some(oid) = first_oid else { return vm.alloc_arr(Vec::new()); };
            let syms = vm.objects.get(oid as usize).map(|o| vm.shapes.prop_syms(o.shape).to_vec()).unwrap_or_default();
            let mut out = Vec::new();
            for s in syms {
                let n = vm.syms.resolve(s).to_string();
                if n.starts_with(PREFIX_SYM) || n.starts_with(PREFIX_SYM_FOR) {
                    if let Some(&sw) = vm.sym_by_tag.get(&n) {
                        out.push(sw);
                    }
                }
            }
            vm.alloc_arr(out)
        }
        "values" => {
            let Some(oid) = first_oid else { return vm.alloc_arr(Vec::new()); };
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let pairs = read_obj_enumerable_pairs(vm, target, oid)?;
            let vals: Vec<JsWord> = pairs.into_iter().map(|(_, v)| v).collect();
            vm.alloc_arr(vals)
        }
        "entries" => {
            let Some(oid) = first_oid else { return vm.alloc_arr(Vec::new()); };
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let pairs = read_obj_enumerable_pairs(vm, target, oid)?;
            let mut out = Vec::with_capacity(pairs.len());
            for (kn, v) in pairs {
                let kw = vm.alloc_str(kn);
                out.push(vm.alloc_arr(vec![kw, v])?);
            }
            vm.alloc_arr(out)
        }
        "assign" => {
            let dst = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            for &src in args.iter().skip(1) {
                copy_own_enumerable(vm, dst, src)?;
            }
            Ok(dst)
        }
        "freeze" => {
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let oid = target.as_obj_id().or(vm.ensure_callable_props_oid(target)?);
            if let Some(oid) = oid {
                if let Some(o) = vm.objects.get_mut(oid as usize) {
                    o.frozen = true;
                    o.sealed = true;
                    o.non_extensible = true;
                }
            }
            Ok(target)
        }
        "isFrozen" => {
            let frozen = if let Some(oid) = first_oid {
                vm.objects.get(oid as usize).is_some_and(|o| o.frozen)
            } else {
                !vm.is_extensible_word(target)
            };
            Ok(JsWord::from_bool(frozen))
        }
        "seal" => {
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let oid = target.as_obj_id().or(vm.ensure_callable_props_oid(target)?);
            if let Some(oid) = oid {
                if let Some(o) = vm.objects.get_mut(oid as usize) {
                    o.sealed = true;
                    o.non_extensible = true;
                }
            }
            Ok(target)
        }
        "isSealed" => {
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let sealed = if let Some(oid) = first_oid {
                vm.objects.get(oid as usize).is_some_and(|o| o.sealed || o.frozen || o.sealed_proto)
            } else {
                !vm.is_extensible_word(target)
            };
            Ok(JsWord::from_bool(sealed))
        }
        "preventExtensions" => {
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let oid = target.as_obj_id().or(vm.ensure_callable_props_oid(target)?);
            if let Some(oid) = oid {
                if let Some(o) = vm.objects.get_mut(oid as usize) {
                    o.non_extensible = true;
                }
            }
            Ok(target)
        }
        "isExtensible" => {
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            Ok(JsWord::from_bool(vm.is_extensible_word(target)))
        }
        "getPrototypeOf" => {
            let mut cur_target = target;
            if !vm.proxy_targets.is_empty() {
                if let Some(oid) = cur_target.as_obj_id() {
                    if let Some(&(ptarget, handler)) = vm.proxy_targets.get(&oid) {
                        if ptarget == JsWord::UNDEFINED {
                            return Err(JsTrap::TypeError("Cannot perform 'getPrototypeOf' on a proxy that has been revoked".to_string()));
                        }
                        let trap = vm.get_prop_by_name_val(handler, "getPrototypeOf", None)?;
                        if vm.is_callable_word(trap) {
                            return vm.call_word(trap, handler, &[ptarget], None);
                        }
                        cur_target = ptarget;
                    }
                }
            }
            vm.resolve_dunder_proto_read(cur_target, doc)
        }
        "setPrototypeOf" => call_object_set_prototype_of(vm, args),
        "defineProperties" => {
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if let Some(props_oid) = args.get(1).and_then(|w| w.as_obj_id()) {
                let (syms, slots) = vm.objects.get(props_oid as usize)
                    .map(|o| (vm.shapes.prop_syms(o.shape).to_vec(), o.slots.clone()))
                    .unwrap_or_default();
                for (s, desc_w) in syms.into_iter().zip(slots) {
                    let k = vm.syms.resolve(s).to_string();
                    apply_prop_descriptor(vm, target, &k, desc_w)?;
                }
            }
            Ok(target)
        }
        "defineProperty" => {
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let prop = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            let desc_w = args.get(2).copied().unwrap_or(JsWord::UNDEFINED);
            apply_prop_descriptor(vm, target, &prop, desc_w)?;
            Ok(target)
        }
        "create" => {
            let proto_arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let proto_oid = if proto_arg == JsWord::NULL {
                None
            } else if let Some(poid) = proto_arg
                .as_obj_id()
                .or_else(|| vm.ensure_callable_props_oid(proto_arg).ok().flatten())
            {
                Some(poid)
            } else {
                return Err(JsTrap::TypeError(
                    "Object prototype may only be an Object or null".to_string(),
                ));
            };
            let out = vm.alloc_obj_with_proto(None, proto_oid, false, false)?;
            if proto_arg == JsWord::NULL || proto_arg.as_obj_id().is_none() {
                vm.set_obj_prop_name(out, SENTINEL_PROTO, proto_arg)?;
            }
            if let Some(props_oid) = args.get(1).and_then(|w| w.as_obj_id()) {
                let (syms, slots) = vm.objects.get(props_oid as usize)
                    .map(|o| (vm.shapes.prop_syms(o.shape).to_vec(), o.slots.clone()))
                    .unwrap_or_default();
                for (s, desc_w) in syms.into_iter().zip(slots) {
                    let k = vm.syms.resolve(s).to_string();
                    apply_prop_descriptor(vm, out, &k, desc_w)?;
                }
            }
            Ok(out)
        }
        "hasOwn" => {
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if target.is_nullish() {
                return Err(JsTrap::TypeError("Cannot convert undefined or null to object".to_string()));
            }
            let prop = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            let has = vm.has_own_prop_name(target, &prop)?;
            Ok(JsWord::from_bool(has))
        }
        "getOwnPropertyDescriptor" => {
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if target.is_nullish() {
                return Err(JsTrap::TypeError("Cannot convert undefined or null to object".to_string()));
            }
            let prop = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            vm.get_own_prop_desc_word(target, &prop)
        }
        "getOwnPropertyDescriptors" => {
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if target.is_nullish() {
                return Err(JsTrap::TypeError("Cannot convert undefined or null to object".to_string()));
            }
            let out = vm.alloc_obj(None)?;
            if let Some(aid) = target.as_arr_id() {
                let items = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
                for (idx, val) in items.iter().enumerate() {
                    let desc = vm.build_prop_desc_word(crate::reg_mop::PropDescKind::Data(*val, true), true, true)?;
                    vm.set_obj_prop_name(out, &idx.to_string(), desc)?;
                }
                let len_desc = vm.build_prop_desc_word(
                    crate::reg_mop::PropDescKind::Data(JsWord::from_int(items.len() as i32), true),
                    false,
                    false,
                )?;
                vm.set_obj_prop_name(out, "length", len_desc)?;
            } else if let Some(sid) = target.as_str_id() {
                let s = vm.strings.get(sid as usize).cloned().unwrap_or_default();
                let chars: Vec<char> = s.chars().collect();
                for (idx, ch) in chars.iter().enumerate() {
                    let cw = vm.alloc_str(ch.to_string());
                    let desc = vm.build_prop_desc_word(crate::reg_mop::PropDescKind::Data(cw, false), true, false)?;
                    vm.set_obj_prop_name(out, &idx.to_string(), desc)?;
                }
                let len_desc = vm.build_prop_desc_word(
                    crate::reg_mop::PropDescKind::Data(JsWord::from_int(chars.len() as i32), false),
                    false,
                    false,
                )?;
                vm.set_obj_prop_name(out, "length", len_desc)?;
            }
            let src_oid = first_oid.or_else(|| target.as_elem_id().and_then(|eid| vm.elem_expandos.get(&eid).copied()));
            let mut seen_descs = std::collections::HashSet::new();
            if let Some(oid) = src_oid {
                let (syms, slots, frozen, sealed) = vm.objects.get(oid as usize)
                    .map(|o| (vm.shapes.prop_syms(o.shape).to_vec(), o.slots.clone(), o.frozen, o.sealed))
                    .unwrap_or_default();
                let config = !frozen && !sealed;
                for (s, v) in syms.into_iter().zip(slots) {
                    let k = vm.syms.resolve(s).to_string();
                    if !k.starts_with(SENTINEL_CHAR) && k != "__proto__" {
                        let flags = vm.get_prop_flags(oid, s);
                        let enum_f = (flags & 2) == 0;
                        let conf_f = config && (flags & 4) == 0;
                        let kind = if let Some((get_w, set_w)) = vm.get_accessor(oid, s) {
                            crate::reg_mop::PropDescKind::Accessor(get_w, set_w)
                        } else {
                            crate::reg_mop::PropDescKind::Data(v, !frozen && (flags & 1) == 0)
                        };
                        let desc = vm.build_prop_desc_word(kind, enum_f, conf_f)?;
                        vm.set_obj_prop_name(out, &k, desc)?;
                        seen_descs.insert(k);
                    }
                }
                if let Some(&key) = vm.user_proto_owner.get(&oid) {
                    if (key & SLOT_HIGH_BIT) != 0 {
                        append_class_own_descs(vm, target, out, key & U31_MAX, false, &mut seen_descs)?;
                    }
                }
            }
            if let Some(cid) = target.as_class_id() {
                append_class_own_descs(vm, target, out, cid, true, &mut seen_descs)?;
            }
            Ok(out)
        }
        "fromEntries" => {
            let out = vm.alloc_obj(None)?;
            let src = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let rows = if let Some(mid) = src.as_map_id() {
                crate::reg_intrinsics_std::coll_live_pairs(vm, true, mid)
                    .into_iter()
                    .map(|(k, v)| (vm.format_word(k), v))
                    .collect()
            } else {
                let words = vm.collect_iterable_words(src, None)?;
                let mut pairs = Vec::with_capacity(words.len());
                for row in words {
                    if let Some(raid) = row.as_arr_id() {
                        let pair = vm.arrays.get(raid as usize).cloned().unwrap_or_default();
                        let k = pair.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                        let v = pair.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                        pairs.push((k, v));
                    } else if row.as_obj_id().is_some() {
                        let kw = vm.get_prop_by_name_val(row, "0", None)?;
                        let vw = vm.get_prop_by_name_val(row, "1", None)?;
                        pairs.push((vm.format_word(kw), vw));
                    } else {
                        return Err(JsTrap::TypeError("Iterator value is not an entry object".to_string()));
                    }
                }
                pairs
            };
            for (k, v) in rows {
                if !k.starts_with(SENTINEL_CHAR) {
                    vm.check_prop_write_guard(out, &k)?;
                    vm.set_obj_prop_name(out, &k, v)?;
                }
            }
            Ok(out)
        }
        "is" => {
            let a = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let b = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            let same = if a.is_number() && b.is_number() {
                let (fa, fb) = (vm.to_num(a), vm.to_num(b));
                if fa.is_nan() && fb.is_nan() {
                    true
                } else if fa == 0.0 && fb == 0.0 {
                    fa.is_sign_negative() == fb.is_sign_negative()
                } else {
                    fa == fb
                }
            } else {
                vm.strict_eq(a, b)
            };
            Ok(JsWord::from_bool(same))
        }
        _ => Err(JsTrap::TypeError(format!("unknown Object.{name}"))),
    }
}

impl RegVm {
    pub(crate) fn collect_class_own_prop_names(
        &self,
        cid: u32,
        is_static: bool,
        seen: &mut std::collections::HashSet<String>,
    ) -> Vec<String> {
        let syms: Vec<SymId> = self
            .classes
            .get(cid as usize)
            .map(|cs| {
                let entries = if is_static { &cs.static_methods } else { &cs.methods };
                entries.iter().map(|(s, _)| *s).collect()
            })
            .unwrap_or_default();
        let mut out = Vec::new();
        for ms in syms {
            let raw = self.syms.resolve(ms);
            let prop_name = raw
                .strip_prefix(PREFIX_GET)
                .or_else(|| raw.strip_prefix(PREFIX_SET))
                .unwrap_or(raw)
                .to_string();
            if !prop_name.starts_with(SENTINEL_CHAR)
                && !prop_name.starts_with(PREFIX_SYM)
                && !prop_name.starts_with(PREFIX_SYM_FOR)
                && prop_name != "__proto__"
                && seen.insert(prop_name.clone())
            {
                out.push(prop_name);
            }
        }
        out
    }
}

fn append_class_own_descs(
    vm: &mut RegVm,
    target: JsWord,
    out: JsWord,
    cid: u32,
    is_static: bool,
    seen: &mut std::collections::HashSet<String>,
) -> Result<(), JsTrap> {
    for prop_name in vm.collect_class_own_prop_names(cid, is_static, seen) {
        let desc = vm.get_own_prop_desc_word(target, &prop_name)?;
        if desc != JsWord::UNDEFINED {
            vm.set_obj_prop_name(out, &prop_name, desc)?;
        }
    }
    Ok(())
}

fn is_builtin_proto_host(h: HostBuiltin) -> bool {
    matches!(
        h,
        HostBuiltin::Object
            | HostBuiltin::Array
            | HostBuiltin::Promise
            | HostBuiltin::MapCtor
            | HostBuiltin::SetCtor
            | HostBuiltin::Uint8ArrayCtor
    )
}

fn call_object_set_prototype_of(vm: &mut RegVm, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    if target == JsWord::NULL || target == JsWord::UNDEFINED {
        return Err(JsTrap::TypeError("Object.setPrototypeOf called on null or undefined".to_string()));
    }
    let proto = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
    if proto.as_host() == Some(HostBuiltin::Window) {
        return Err(JsTrap::PrototypePollutionBlocked);
    }
    let is_target_user_ctor = vm.user_ctor_key(target).is_some();
    if let Some(eid) = target.as_elem_id() {
        let is_user_ctor_proto = proto.as_obj_id().is_some_and(|poid| {
            vm.objects
                .get(poid as usize)
                .is_some_and(|o| o.proto_tier == crate::nanbox::ProtoTier::UserCtor)
        });
        if !vm.can_write_user_proto(target, proto) || !is_user_ctor_proto {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        if let Some(exp_oid) = vm.elem_expandos.get(&eid).copied() {
            let mut cur = proto.as_obj_id();
            for _ in 0..64 {
                let Some(coid) = cur else { break; };
                if coid == exp_oid {
                    return Err(JsTrap::TypeError("Cyclic __proto__ value".to_string()));
                }
                cur = vm.objects.get(coid as usize).and_then(|o| o.proto);
            }
        }
        let sym = vm.syms.intern(SENTINEL_PROTO);
        let oid = vm.ensure_elem_expando_oid(eid)?;
        vm.write_obj_slot_sym_raw(oid, sym, proto)?;
        return Ok(target);
    }
    let is_target_forbidden = target.as_host().is_some()
        || target.as_nat_id().is_some()
        || (target.as_func_id().is_some() && !is_target_user_ctor)
        || (target.as_class_id().is_some() && !is_target_user_ctor)
        || target.as_arr_id().is_some()
        || target.as_map_id().is_some()
        || target.as_set_id().is_some()
        || target.as_u8a_id().is_some()
        || target.as_prom_id().is_some();
    if is_target_forbidden {
        return Err(JsTrap::PrototypePollutionBlocked);
    }
    let target_oid = if let Some(oid) = target.as_obj_id() {
        oid
    } else if is_target_user_ctor {
        vm.ensure_callable_props_oid(target)?
            .ok_or(JsTrap::PrototypePollutionBlocked)?
    } else {
        let valid_proto = proto == JsWord::NULL
            || proto.as_obj_id().is_some()
            || vm.user_ctor_key(proto).is_some()
            || proto.as_nat_id().is_some()
            || proto.as_host().is_some_and(is_builtin_proto_host);
        if !valid_proto {
            return Err(JsTrap::TypeError("Object prototype may only be an Object or null".to_string()));
        }
        return Ok(target);
    };
    let is_locked = vm
        .objects
        .get(target_oid as usize)
        .map_or(true, |o| o.sealed_proto || o.frozen);
    if is_locked {
        return Err(JsTrap::PrototypePollutionBlocked);
    }
    let (proto_oid, proto_word) = if proto == JsWord::NULL {
        (None, JsWord::NULL)
    } else if let Some(poid) = proto.as_obj_id() {
        (Some(poid), proto)
    } else if vm.user_ctor_key(proto).is_some() {
        (vm.ensure_callable_props_oid(proto)?, proto)
    } else if proto.as_nat_id().is_some()
        || proto.as_host().is_some_and(is_builtin_proto_host)
        || vm.is_allowed_super_ctor_proto(proto)
    {
        (vm.get_callable_props_oid(proto), proto)
    } else {
        return Err(JsTrap::TypeError("Object prototype may only be an Object or null".to_string()));
    };
    let mut cur = proto_oid;
    for _ in 0..64 {
        let Some(coid) = cur else { break; };
        if coid == target_oid {
            return Err(JsTrap::TypeError("Cyclic __proto__ value".to_string()));
        }
        cur = vm.objects.get(coid as usize).and_then(|o| o.proto);
    }
    if let Some(o) = vm.objects.get_mut(target_oid as usize) {
        o.proto = proto_oid;
    }
    let has_hidden = vm.syms.get(SENTINEL_PROTO).is_some_and(|sym| {
        vm.objects
            .get(target_oid as usize)
            .is_some_and(|o| vm.shapes.lookup(o.shape, sym).is_some())
    });
    if has_hidden || proto == JsWord::NULL || proto.as_obj_id().is_none() {
        vm.set_obj_prop_name(JsWord::from_obj_id(target_oid), SENTINEL_PROTO, proto_word)?;
    }
    Ok(target)
}

fn norm_idx(i: i32, len: i32) -> usize {
    let v = if i < 0 { len.saturating_add(i) } else { i };
    if v < 0 { 0 } else if v > len { len as usize } else { v as usize }
}

fn unicode_ccc(c: char) -> u8 {
    match c as u32 {
        0x0334..=0x0338 => 1,
        0x031B => 216,
        0x0302 | 0x030A | 0x030C | 0x0311 => 230,
        0x0300 | 0x0301 | 0x0303 | 0x0304 | 0x0306..=0x0309 | 0x030B | 0x030F => 230,
        0x0315 | 0x0323 | 0x0327 | 0x0328 => 220,
        0x0300..=0x036F => 230,
        _ => 0,
    }
}

const CANON_DECOMP: &[(char, &str)] = &[
    ('\u{00C0}', "A\u{0300}"), ('\u{00C1}', "A\u{0301}"), ('\u{00C2}', "A\u{0302}"),
    ('\u{00C3}', "A\u{0303}"), ('\u{00C4}', "A\u{0308}"), ('\u{00C5}', "A\u{030A}"),
    ('\u{00C7}', "C\u{0327}"), ('\u{00C8}', "E\u{0300}"), ('\u{00C9}', "E\u{0301}"),
    ('\u{00CA}', "E\u{0302}"), ('\u{00CB}', "E\u{0308}"), ('\u{00CC}', "I\u{0300}"),
    ('\u{00CD}', "I\u{0301}"), ('\u{00CE}', "I\u{0302}"), ('\u{00CF}', "I\u{0308}"),
    ('\u{00D1}', "N\u{0303}"), ('\u{00D2}', "O\u{0300}"), ('\u{00D3}', "O\u{0301}"),
    ('\u{00D4}', "O\u{0302}"), ('\u{00D5}', "O\u{0303}"), ('\u{00D6}', "O\u{0308}"),
    ('\u{00D9}', "U\u{0300}"), ('\u{00DA}', "U\u{0301}"), ('\u{00DB}', "U\u{0302}"),
    ('\u{00DC}', "U\u{0308}"), ('\u{00DD}', "Y\u{0301}"), ('\u{00E0}', "a\u{0300}"),
    ('\u{00E1}', "a\u{0301}"), ('\u{00E2}', "a\u{0302}"), ('\u{00E3}', "a\u{0303}"),
    ('\u{00E4}', "a\u{0308}"), ('\u{00E5}', "a\u{030A}"), ('\u{00E7}', "c\u{0327}"),
    ('\u{00E8}', "e\u{0300}"), ('\u{00E9}', "e\u{0301}"), ('\u{00EA}', "e\u{0302}"),
    ('\u{00EB}', "e\u{0308}"), ('\u{00EC}', "i\u{0300}"), ('\u{00ED}', "i\u{0301}"),
    ('\u{00EE}', "i\u{0302}"), ('\u{00EF}', "i\u{0308}"), ('\u{00F1}', "n\u{0303}"),
    ('\u{00F2}', "o\u{0300}"), ('\u{00F3}', "o\u{0301}"), ('\u{00F4}', "o\u{0302}"),
    ('\u{00F5}', "o\u{0303}"), ('\u{00F6}', "o\u{0308}"), ('\u{00F9}', "u\u{0300}"),
    ('\u{00FA}', "u\u{0301}"), ('\u{00FB}', "u\u{0302}"), ('\u{00FC}', "u\u{0308}"),
    ('\u{00FD}', "y\u{0301}"), ('\u{00FF}', "y\u{0308}"), ('\u{0100}', "A\u{0304}"),
    ('\u{0101}', "a\u{0304}"), ('\u{0102}', "A\u{0306}"), ('\u{0103}', "a\u{0306}"),
    ('\u{0104}', "A\u{0328}"), ('\u{0105}', "a\u{0328}"), ('\u{0106}', "C\u{0301}"),
    ('\u{0107}', "c\u{0301}"), ('\u{010C}', "C\u{030C}"), ('\u{010D}', "c\u{030C}"),
    ('\u{0112}', "E\u{0304}"), ('\u{0113}', "e\u{0304}"), ('\u{011A}', "E\u{030C}"),
    ('\u{011B}', "e\u{030C}"), ('\u{0143}', "N\u{0301}"), ('\u{0144}', "n\u{0301}"),
    ('\u{014C}', "O\u{0304}"), ('\u{014D}', "o\u{0304}"), ('\u{015A}', "S\u{0301}"),
    ('\u{015B}', "s\u{0301}"), ('\u{0160}', "S\u{030C}"), ('\u{0161}', "s\u{030C}"),
    ('\u{016A}', "U\u{0304}"), ('\u{016B}', "u\u{0304}"), ('\u{0178}', "Y\u{0308}"),
    ('\u{017D}', "Z\u{030C}"), ('\u{017E}', "z\u{030C}"), ('\u{1EBF}', "\u{00EA}\u{0301}"),
    ('\u{2126}', "\u{03A9}"), ('\u{212A}', "K"), ('\u{212B}', "A\u{030A}"),
];

const COMPAT_DECOMP: &[(char, &str)] = &[
    ('\u{00A0}', " "), ('\u{00AA}', "a"), ('\u{00B2}', "2"), ('\u{00B3}', "3"),
    ('\u{00B5}', "\u{03BC}"), ('\u{00B9}', "1"), ('\u{00BA}', "o"),
    ('\u{2026}', "..."), ('\u{2122}', "TM"), ('\u{3000}', " "),
    ('\u{FB00}', "ff"), ('\u{FB01}', "fi"), ('\u{FB02}', "fl"),
    ('\u{FB03}', "ffi"), ('\u{FB04}', "ffl"), ('\u{FB05}', "st"), ('\u{FB06}', "st"),
];

fn push_decomposed(c: char, compat: bool, out: &mut Vec<char>) {
    let u = c as u32;
    if (0xAC00..=0xD7A3).contains(&u) {
        let s_idx = u - 0xAC00;
        let l = 0x1100 + s_idx / 588;
        let v = 0x1161 + (s_idx % 588) / 28;
        let t = s_idx % 28;
        out.push(char::from_u32(l).unwrap_or(c));
        out.push(char::from_u32(v).unwrap_or(c));
        if t > 0 {
            out.push(char::from_u32(0x11A7 + t).unwrap_or(c));
        }
        return;
    }
    if compat {
        if (0xFF01..=0xFF5E).contains(&u) {
            if let Some(asc) = char::from_u32(u - 0xFEE0) {
                out.push(asc);
                return;
            }
        }
        if let Some(&(_, rep)) = COMPAT_DECOMP.iter().find(|&&(k, _)| k == c) {
            for rc in rep.chars() {
                push_decomposed(rc, true, out);
            }
            return;
        }
    }
    if let Some(&(_, rep)) = CANON_DECOMP.iter().find(|&&(k, _)| k == c) {
        for rc in rep.chars() {
            push_decomposed(rc, compat, out);
        }
        return;
    }
    out.push(c);
}

fn canonical_compose_pair(a: char, b: char) -> Option<char> {
    let au = a as u32;
    let bu = b as u32;
    if (0x1100..=0x1112).contains(&au) && (0x1161..=0x1175).contains(&bu) {
        let s = 0xAC00 + (au - 0x1100) * 588 + (bu - 0x1161) * 28;
        return char::from_u32(s);
    }
    if (0xAC00..=0xD7A3).contains(&au)
        && (au - 0xAC00) % 28 == 0
        && (0x11A8..=0x11C2).contains(&bu)
    {
        return char::from_u32(au + (bu - 0x11A7));
    }
    let mut buf = [0u8; 8];
    let alen = a.encode_utf8(&mut buf).len();
    let blen = b.encode_utf8(&mut buf[alen..]).len();
    let pair = std::str::from_utf8(&buf[..alen + blen]).ok()?;
    CANON_DECOMP
        .iter()
        .find(|&&(k, rep)| k != '\u{212B}' && rep == pair)
        .map(|&(k, _)| k)
}

fn normalize_unicode_str(s: &str, form: &str) -> String {
    let compat = matches!(form, "NFKC" | "NFKD");
    let compose = matches!(form, "NFC" | "NFKC");
    let mut chars = Vec::with_capacity(s.len());
    for c in s.chars() {
        push_decomposed(c, compat, &mut chars);
    }
    let mut i = 0;
    while i < chars.len() {
        if unicode_ccc(chars[i]) == 0 {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && unicode_ccc(chars[i]) != 0 {
            i += 1;
        }
        chars[start..i].sort_by_key(|&c| unicode_ccc(c));
    }
    if !compose || chars.is_empty() {
        return chars.into_iter().collect();
    }
    let mut out = Vec::with_capacity(chars.len());
    let mut starter_idx: Option<usize> = None;
    let mut last_ccc = 0u8;
    for c in chars {
        let ccc = unicode_ccc(c);
        if let Some(si) = starter_idx {
            if last_ccc == 0 || last_ccc < ccc {
                if let Some(comp) = canonical_compose_pair(out[si], c) {
                    out[si] = comp;
                    continue;
                }
            }
        }
        if ccc == 0 {
            starter_idx = Some(out.len());
        }
        last_ccc = ccc;
        out.push(c);
    }
    out.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::zero_js_dom::JsPolicy;

    #[test]
    fn string_search_and_signal2_set_prototype_of_laws() {
        let mut vm = RegVm::new(JsPolicy::default());
        let search_res = vm
            .eval_ts(
                r#"
                [
                    "hello world".search(/world/),
                    "hello world".search("wor"),
                    "abc123def".search(/\d+/),
                    "abc123def".search("\\d+"),
                    "hello".search(/xyz/),
                    "hello".search(),
                    "hello".search(undefined),
                    "AbC".search(/bc/i)
                ].join("|")
            "#,
            )
            .expect("string search");
        assert_eq!(vm.format_word(search_res), "6|6|3|3|-1|0|0|1");

        let proto_ok = vm
            .eval_ts(
                r#"
                const base = { greet: () => "hi", x: 41 };
                const child = { y: 1 };
                const ret = Object.setPrototypeOf(child, base);
                function Super() {}
                Super.prototype.fromSuper = () => "S";
                function Sub() {}
                Object.setPrototypeOf(Sub, Super);
                Object.setPrototypeOf(Sub.prototype, Super.prototype);
                const subInst = new Sub();
                const nulled = { a: 7 };
                Object.setPrototypeOf(nulled, null);
                const ro = {};
                Object.setPrototypeOf(ro, Error.prototype);
                [
                    ret === child,
                    child.greet(),
                    child.x + child.y,
                    Object.getPrototypeOf(child) === base,
                    Object.getPrototypeOf(Sub) === Super,
                    subInst.fromSuper(),
                    Object.getPrototypeOf(nulled) === null,
                    Object.getPrototypeOf(ro) === Error.prototype,
                    typeof ro.toString
                ].join("|")
            "#,
            )
            .expect("setPrototypeOf positive");
        assert_eq!(vm.format_word(proto_ok), "true|hi|42|true|true|S|true|true|function");

        for bad in [
            "Object.setPrototypeOf(Object.prototype, {});",
            "Object.setPrototypeOf(Object.prototype, null);",
            "Object.setPrototypeOf(Array.prototype, {});",
            "Object.setPrototypeOf(window, {});",
            "Object.setPrototypeOf(globalThis, {});",
            "Object.setPrototypeOf(Object, {});",
            "Object.setPrototypeOf(Array, {});",
            "const f = { a: 1 }; Object.freeze(f); Object.setPrototypeOf(f, { b: 2 });",
            "Object.setPrototypeOf({}, window);",
            "const r = {}; Object.setPrototypeOf(r, Error.prototype); Object.getPrototypeOf(r).pwn = 1;",
        ] {
            let err = vm.eval_ts(bad);
            assert_eq!(err, Err(JsTrap::PrototypePollutionBlocked), "must trap: {bad}");
        }

        assert!(matches!(
            vm.eval_ts("const c = {}; Object.setPrototypeOf(c, c);"),
            Err(JsTrap::TypeError(_))
        ));
        assert!(matches!(
            vm.eval_ts("Object.setPrototypeOf({}, 42);"),
            Err(JsTrap::TypeError(_))
        ));
    }
}
