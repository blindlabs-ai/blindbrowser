//! Standard intrinsics for ZeroJS/ZeroTS V2: Array, String, Object statics,
//! per-origin storage (`reg_storage`), and core Web Platform APIs (`reg_webapi`).

#[path = "reg_storage.rs"]
pub mod reg_storage;
#[path = "reg_webapi.rs"]
pub mod reg_webapi;

use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_intrinsics_std::{call_host_method, call_std_obj_method, new_std_ctor};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::{is_forbidden_global, is_forbidden_prop, JsTrap};

pub fn install_web_apis(vm: &mut RegVm) {
    reg_webapi::install_web_apis(vm);
}

pub fn set_non_obj_prop(
    vm: &mut RegVm,
    obj: JsWord,
    sym: SymId,
    val: JsWord,
) -> Result<bool, JsTrap> {
    let name = vm.syms.resolve(sym).to_string();
    if is_forbidden_prop(&name) {
        return Err(JsTrap::PrototypePollutionBlocked);
    }
    if obj.as_host() == Some(HostBuiltin::Document) && name == "cookie" {
        let raw = vm.format_word(val);
        reg_storage::set_document_cookie_str(vm, &raw, false)?;
        return Ok(true);
    }
    if let Some(cid) = obj.as_class_id() {
        let tag = vm.classes.get(cid as usize).map(|c| vm.syms.resolve(c.name).to_string());
        if let Some(tag_str) = tag {
            let is_storage = tag_str == reg_webapi::CLS_LOCAL_STORAGE
                || tag_str == reg_webapi::CLS_SESSION_STORAGE;
            if is_storage && name != "length" && !name.starts_with('\x01') {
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

pub(crate) fn call_method_builtin(
    vm: &mut RegVm,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if let Some(aid) = recv.as_arr_id() { return call_array_method(vm, aid, name, args, doc); }
    if let Some(sid) = recv.as_str_id() { return call_string_method(vm, sid, name, args); }
    if let Some(host) = recv.as_host() {
        if host == HostBuiltin::Object { return call_object_static(vm, name, args); }
        return call_host_method(vm, host, name, args, doc);
    }
    call_std_obj_method(vm, recv, name, args, doc)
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
        "includes" => Ok(JsWord::from_bool(items.iter().any(|&v| vm.strict_eq(v, cb)))),
        "indexOf" => Ok(JsWord::from_int(items.iter().position(|&v| vm.strict_eq(v, cb)).map_or(-1, |i| i as i32))),
        "map" => {
            let mut out = Vec::with_capacity(items.len());
            for (i, &v) in items.iter().enumerate() {
                out.push(vm.call_word(cb, JsWord::UNDEFINED, &[v, JsWord::from_int(i as i32)], doc.as_deref_mut())?);
            }
            vm.alloc_arr(out)
        }
        "filter" => {
            let mut out = Vec::new();
            for (i, &v) in items.iter().enumerate() {
                let keep = vm.call_word(cb, JsWord::UNDEFINED, &[v, JsWord::from_int(i as i32)], doc.as_deref_mut())?;
                if vm.is_truthy(keep) { out.push(v); }
            }
            vm.alloc_arr(out)
        }
        "reduce" => {
            let (mut acc, start) = if let Some(&init) = args.get(1) { (init, 0usize) }
            else { (items.first().copied().unwrap_or(JsWord::UNDEFINED), 1usize) };
            for (i, &v) in items.iter().enumerate().skip(start) {
                acc = vm.call_word(cb, JsWord::UNDEFINED, &[acc, v, JsWord::from_int(i as i32)], doc.as_deref_mut())?;
            }
            Ok(acc)
        }
        "forEach" => {
            for (i, &v) in items.iter().enumerate() {
                let _ = vm.call_word(cb, JsWord::UNDEFINED, &[v, JsWord::from_int(i as i32)], doc.as_deref_mut())?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "find" => {
            for (i, &v) in items.iter().enumerate() {
                let ok = vm.call_word(cb, JsWord::UNDEFINED, &[v, JsWord::from_int(i as i32)], doc.as_deref_mut())?;
                if vm.is_truthy(ok) { return Ok(v); }
            }
            Ok(JsWord::UNDEFINED)
        }
        "some" => {
            for (i, &v) in items.iter().enumerate() {
                let ok = vm.call_word(cb, JsWord::UNDEFINED, &[v, JsWord::from_int(i as i32)], doc.as_deref_mut())?;
                if vm.is_truthy(ok) { return Ok(JsWord::TRUE); }
            }
            Ok(JsWord::FALSE)
        }
        "every" => {
            for (i, &v) in items.iter().enumerate() {
                let ok = vm.call_word(cb, JsWord::UNDEFINED, &[v, JsWord::from_int(i as i32)], doc.as_deref_mut())?;
                if !vm.is_truthy(ok) { return Ok(JsWord::FALSE); }
            }
            Ok(JsWord::TRUE)
        }
        _ => Err(JsTrap::TypeError(format!("unknown Array.{name}"))),
    }
}

fn call_string_method(vm: &mut RegVm, sid: u32, name: &str, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let s = vm.strings.get(sid as usize).cloned().unwrap_or_default();
    let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    match name {
        "trim" => Ok(vm.alloc_str(s.trim().to_string())),
        "toLowerCase" => Ok(vm.alloc_str(s.to_ascii_lowercase())),
        "toUpperCase" => Ok(vm.alloc_str(s.to_ascii_uppercase())),
        "includes" => Ok(JsWord::from_bool(s.contains(&a0))),
        "startsWith" => Ok(JsWord::from_bool(s.starts_with(&a0))),
        "endsWith" => Ok(JsWord::from_bool(s.ends_with(&a0))),
        "indexOf" => Ok(JsWord::from_int(s.find(&a0).map_or(-1, |i| i as i32))),
        "replace" => {
            let rep = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            Ok(vm.alloc_str(s.replacen(&a0, &rep, 1)))
        }
        "split" => {
            let parts: Vec<JsWord> = if a0.is_empty() {
                s.chars().map(|c| vm.alloc_str(c.to_string())).collect()
            } else {
                s.split(&a0).map(|p| vm.alloc_str(p.to_string())).collect()
            };
            vm.alloc_arr(parts)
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
        _ => Err(JsTrap::TypeError(format!("unknown String.{name}"))),
    }
}

fn call_object_static(vm: &mut RegVm, name: &str, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    match name {
        "keys" => {
            let Some(oid) = args.first().and_then(|w| w.as_obj_id()) else { return vm.alloc_arr(Vec::new()); };
            let syms = vm.objects.get(oid as usize).map(|o| vm.shapes.prop_syms(o.shape).to_vec()).unwrap_or_default();
            let mut keys = Vec::new();
            for s in syms {
                let n = vm.syms.resolve(s).to_string();
                if !n.starts_with('\x01') {
                    keys.push(vm.alloc_str(n));
                }
            }
            vm.alloc_arr(keys)
        }
        "values" => {
            let Some(oid) = args.first().and_then(|w| w.as_obj_id()) else { return vm.alloc_arr(Vec::new()); };
            let (syms, slots) = vm.objects.get(oid as usize)
                .map(|o| (vm.shapes.prop_syms(o.shape).to_vec(), o.slots.clone()))
                .unwrap_or_default();
            let vals: Vec<JsWord> = syms
                .into_iter()
                .zip(slots)
                .filter(|(s, _)| !vm.syms.resolve(*s).starts_with('\x01'))
                .map(|(_, v)| v)
                .collect();
            vm.alloc_arr(vals)
        }
        "entries" => {
            let Some(oid) = args.first().and_then(|w| w.as_obj_id()) else { return vm.alloc_arr(Vec::new()); };
            let (syms, slots) = vm.objects.get(oid as usize)
                .map(|o| (vm.shapes.prop_syms(o.shape).to_vec(), o.slots.clone()))
                .unwrap_or_default();
            let mut out = Vec::with_capacity(syms.len());
            for (s, v) in syms.into_iter().zip(slots) {
                let kn = vm.syms.resolve(s).to_string();
                if !kn.starts_with('\x01') {
                    let kw = vm.alloc_str(kn);
                    out.push(vm.alloc_arr(vec![kw, v])?);
                }
            }
            vm.alloc_arr(out)
        }
        "assign" => {
            let dst = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            for &src in args.iter().skip(1) {
                if let Some(sid) = src.as_obj_id() {
                    let (syms, slots) = vm.objects.get(sid as usize)
                        .map(|o| (vm.shapes.prop_syms(o.shape).to_vec(), o.slots.clone()))
                        .unwrap_or_default();
                    for (s, v) in syms.into_iter().zip(slots) {
                        let k = vm.syms.resolve(s).to_string();
                        if !k.starts_with('\x01') {
                            vm.set_obj_prop_name(dst, &k, v)?;
                        }
                    }
                }
            }
            Ok(dst)
        }
        "freeze" => {
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if let Some(oid) = target.as_obj_id() {
                if let Some(o) = vm.objects.get_mut(oid as usize) { o.frozen = true; }
            }
            Ok(target)
        }
        "defineProperty" => {
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let prop = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            if is_forbidden_prop(&prop) {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            if target.as_host() == Some(HostBuiltin::Window) && is_forbidden_global(&prop) {
                return Err(JsTrap::DynamicCodeForbidden);
            }
            let val = if let Some(did) = args.get(2).and_then(|w| w.as_obj_id()) {
                let sym = vm.syms.intern("value");
                vm.objects
                    .get(did as usize)
                    .and_then(|o| {
                        vm.shapes
                            .lookup(o.shape, sym)
                            .and_then(|slot| o.slots.get(usize::from(slot)).copied())
                    })
                    .unwrap_or(JsWord::UNDEFINED)
            } else {
                JsWord::UNDEFINED
            };
            vm.set_obj_prop_name(target, &prop, val)?;
            Ok(target)
        }
        _ => Err(JsTrap::TypeError(format!("unknown Object.{name}"))),
    }
}

fn norm_idx(i: i32, len: i32) -> usize {
    let v = if i < 0 { len.saturating_add(i) } else { i };
    if v < 0 { 0 } else if v > len { len as usize } else { v as usize }
}
