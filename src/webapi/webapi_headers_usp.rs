//! `URLSearchParams` and `Headers` key/value pair list implementations.

use crate::constants::webapi::{KEY_HDR_ENTRIES, KEY_KIND, KEY_USP_ENTRIES, KEY_USP_OWNER};
use super::webapi_events::{alloc_web_obj, get_obj_str_prop};
use super::webapi_url::{build_href, parse_search_params, serialize_search_params};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

pub(super) fn init_usp_obj(
    vm: &mut RegVm,
    inst: JsWord,
    init: Option<JsWord>,
    owner_url: Option<JsWord>,
) -> Result<JsWord, JsTrap> {
    let mut pairs: Vec<(String, String)> = Vec::new();
    if let Some(arg) = init {
        if let Some(sid) = arg.as_str_id() {
            let s = vm.strings.get(sid as usize).cloned().unwrap_or_default();
            pairs = parse_search_params(&s);
        } else if let Some(aid) = arg.as_arr_id() {
            let rows = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
            for row in rows {
                if let Some(rid) = row.as_arr_id() {
                    let pair = vm.arrays.get(rid as usize).cloned().unwrap_or_default();
                    let k = pair.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                    let v = pair.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
                    pairs.push((k, v));
                }
            }
        } else if let Some(mid) = arg.as_map_id() {
            let src = vm.maps.get(mid as usize).cloned().unwrap_or_default();
            for (k, v) in src {
                if k != crate::reg_vm::COLL_TOMB {
                    pairs.push((vm.format_word(k), vm.format_word(v)));
                }
            }
        } else if let Some(oid) = arg.as_obj_id() {
            if get_obj_str_prop(vm, oid, KEY_KIND).as_deref() == Some("URLSearchParams") {
                pairs = read_kv_entries(vm, oid, KEY_USP_ENTRIES);
            } else {
                let (syms, slots) = vm
                    .objects
                    .get(oid as usize)
                    .map(|o| (vm.shapes.prop_syms(o.shape).to_vec(), o.slots.clone()))
                    .unwrap_or_default();
                for (s, v) in syms.into_iter().zip(slots) {
                    let k = vm.syms.resolve(s).to_string();
                    if !k.starts_with('\x01') {
                        pairs.push((k, vm.format_word(v)));
                    }
                }
            }
        }
    }

    let kind_w = vm.alloc_str("URLSearchParams".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kind_w)?;
    if let Some(oid) = inst.as_obj_id() {
        write_kv_entries(vm, inst, oid, KEY_USP_ENTRIES, &pairs, true)?;
    }
    vm.set_obj_prop_name(inst, "size", JsWord::from_int(pairs.len() as i32))?;
    if let Some(owner) = owner_url {
        vm.set_obj_prop_name(inst, KEY_USP_OWNER, owner)?;
    }
    Ok(inst)
}

pub(super) fn read_kv_entries(vm: &RegVm, oid: u32, key_name: &str) -> Vec<(String, String)> {
    let Some(aid) = vm.get_obj_prop_by_name(oid, key_name).and_then(|w| w.as_arr_id()) else {
        return Vec::new();
    };
    let Some(items) = vm.arrays.get(aid as usize) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len() / 2);
    let mut i: usize = 0;
    while i.saturating_add(1) < items.len() {
        let k = items.get(i).map(|&w| vm.format_word(w)).unwrap_or_default();
        let v = items.get(i.saturating_add(1)).map(|&w| vm.format_word(w)).unwrap_or_default();
        out.push((k, v));
        i = i.saturating_add(2);
    }
    out
}

pub(super) fn write_kv_entries(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    key_name: &str,
    entries: &[(String, String)],
    insert_if_absent: bool,
) -> Result<(), JsTrap> {
    let mut flat = Vec::with_capacity(entries.len().saturating_mul(2));
    for (k, v) in entries {
        flat.push(vm.alloc_str(k.clone()));
        flat.push(vm.alloc_str(v.clone()));
    }
    if let Some(aid) = vm.get_obj_prop_by_name(oid, key_name).and_then(|w| w.as_arr_id()) {
        if let Some(arr) = vm.arrays.get_mut(aid as usize) {
            *arr = flat;
            return Ok(());
        }
    }
    if insert_if_absent {
        let arr_w = vm.alloc_arr(flat)?;
        vm.set_obj_prop_name(recv, key_name, arr_w)?;
    }
    Ok(())
}

fn write_usp_entries(vm: &mut RegVm, oid: u32, entries: &[(String, String)]) -> Result<(), JsTrap> {
    write_kv_entries(vm, JsWord::from_obj_id(oid), oid, KEY_USP_ENTRIES, entries, false)?;
    vm.set_obj_prop_name(JsWord::from_obj_id(oid), "size", JsWord::from_int(entries.len() as i32))?;
    if let Some(owner) = vm.get_obj_prop_by_name(oid, KEY_USP_OWNER).filter(|w| w.as_obj_id().is_some()) {
        let owner_oid = owner.as_obj_id().unwrap_or(0);
        let serialized = serialize_search_params(entries);
        let search_str = if serialized.is_empty() {
            String::new()
        } else {
            format!("?{serialized}")
        };
        let protocol = get_obj_str_prop(vm, owner_oid, "protocol").unwrap_or_default();
        let username = get_obj_str_prop(vm, owner_oid, "username").unwrap_or_default();
        let password = get_obj_str_prop(vm, owner_oid, "password").unwrap_or_default();
        let host = get_obj_str_prop(vm, owner_oid, "host").unwrap_or_default();
        let pathname = get_obj_str_prop(vm, owner_oid, "pathname").unwrap_or_default();
        let hash = get_obj_str_prop(vm, owner_oid, "hash").unwrap_or_default();
        let href = build_href(&protocol, &username, &password, &host, &pathname, &search_str, &hash);
        let sw = vm.alloc_str(search_str);
        let hw = vm.alloc_str(href);
        vm.set_obj_prop_name(owner, "search", sw)?;
        vm.set_obj_prop_name(owner, "href", hw)?;
    }
    Ok(())
}

pub(super) fn serialize_usp_obj(vm: &RegVm, oid: u32) -> String {
    serialize_search_params(&read_kv_entries(vm, oid, KEY_USP_ENTRIES))
}

pub(super) fn sync_kv_pair_list(
    vm: &mut RegVm,
    oid: u32,
    is_headers: bool,
    entries: &[(String, String)],
) -> Result<(), JsTrap> {
    if is_headers {
        write_kv_entries(vm, JsWord::from_obj_id(oid), oid, KEY_HDR_ENTRIES, entries, true)
    } else {
        write_usp_entries(vm, oid, entries)
    }
}

pub(super) fn call_kv_pair_list_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
    is_headers: bool,
) -> Result<JsWord, JsTrap> {
    let (key_prop, iface) = if is_headers {
        (KEY_HDR_ENTRIES, "Headers")
    } else {
        (KEY_USP_ENTRIES, "URLSearchParams")
    };
    let mut entries = read_kv_entries(vm, oid, key_prop);
    let raw_key = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    let key = if is_headers { raw_key.trim().to_ascii_lowercase() } else { raw_key };
    match name {
        "get" => {
            if is_headers {
                let matched: Vec<String> = entries.into_iter().filter(|(k, _)| k == &key).map(|(_, v)| v).collect();
                if matched.is_empty() { Ok(JsWord::NULL) } else { Ok(vm.alloc_str(matched.join(", "))) }
            } else {
                Ok(entries
                    .iter()
                    .find(|(k, _)| k == &key)
                    .map_or(JsWord::NULL, |(_, v)| vm.alloc_str(v.clone())))
            }
        }
        "getAll" if !is_headers => {
            let vals: Vec<JsWord> = entries
                .iter()
                .filter(|(k, _)| k == &key)
                .map(|(_, v)| vm.alloc_str(v.clone()))
                .collect();
            vm.alloc_arr(vals)
        }
        "has" => Ok(JsWord::from_bool(entries.iter().any(|(k, _)| k == &key))),
        "set" => {
            let val = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            if is_headers {
                entries.retain(|(k, _)| k != &key);
                if !key.is_empty() {
                    entries.push((key, val.trim().to_string()));
                }
            } else {
                let mut found = false;
                entries.retain_mut(|(k, v)| {
                    if k == &key {
                        if !found {
                            *v = val.clone();
                            found = true;
                            true
                        } else {
                            false
                        }
                    } else {
                        true
                    }
                });
                if !found {
                    entries.push((key, val));
                }
            }
            sync_kv_pair_list(vm, oid, is_headers, &entries)?;
            Ok(JsWord::UNDEFINED)
        }
        "append" => {
            let val = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            if is_headers {
                push_header_entry(&mut entries, &key, &val);
            } else {
                entries.push((key, val));
            }
            sync_kv_pair_list(vm, oid, is_headers, &entries)?;
            Ok(JsWord::UNDEFINED)
        }
        "delete" => {
            entries.retain(|(k, _)| k != &key);
            sync_kv_pair_list(vm, oid, is_headers, &entries)?;
            Ok(JsWord::UNDEFINED)
        }
        "sort" if !is_headers => {
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            sync_kv_pair_list(vm, oid, false, &entries)?;
            Ok(JsWord::UNDEFINED)
        }
        "toString" if !is_headers => Ok(vm.alloc_str(serialize_search_params(&entries))),
        "getSetCookie" if is_headers => {
            let sc: Vec<JsWord> = entries.into_iter().filter(|(k, _)| k == "set-cookie").map(|(_, v)| vm.alloc_str(v)).collect();
            vm.alloc_arr(sc)
        }
        "keys" => {
            let ks: Vec<JsWord> = entries.into_iter().map(|(k, _)| vm.alloc_str(k)).collect();
            vm.alloc_arr(ks)
        }
        "values" => {
            let vs: Vec<JsWord> = entries.into_iter().map(|(_, v)| vm.alloc_str(v)).collect();
            vm.alloc_arr(vs)
        }
        "entries" | "Symbol(Symbol.iterator)" => {
            let mut out = Vec::with_capacity(entries.len());
            for (k, v) in entries {
                let kw = vm.alloc_str(k);
                let vw = vm.alloc_str(v);
                out.push(vm.alloc_arr(vec![kw, vw])?);
            }
            if name == "Symbol(Symbol.iterator)" {
                crate::reg_intrinsics::alloc_builtin_iter(vm, out)
            } else {
                vm.alloc_arr(out)
            }
        }
        "forEach" => {
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let this_arg = if is_headers { args.get(1).copied().unwrap_or(JsWord::UNDEFINED) } else { JsWord::UNDEFINED };
            let self_w = if is_headers { recv } else { JsWord::from_obj_id(oid) };
            for (k, v) in entries {
                let kw = vm.alloc_str(k);
                let vw = vm.alloc_str(v);
                let _ = vm.call_word(cb, this_arg, &[vw, kw, self_w], doc.as_deref_mut())?;
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown {iface}.{name}"))),
    }
}

// =========================================================================
// AbortController & AbortSignal
// =========================================================================


pub(super) fn push_header_entry(entries: &mut Vec<(String, String)>, raw_k: &str, raw_v: &str) {
    let k = raw_k.trim().to_ascii_lowercase();
    let v = raw_v.trim().to_string();
    if k.is_empty() {
        return;
    }
    if k != "set-cookie" {
        if let Some((_, existing)) = entries.iter_mut().find(|(ek, _)| ek == &k) {
            if existing.is_empty() {
                *existing = v;
            } else {
                existing.push_str(", ");
                existing.push_str(&v);
            }
            return;
        }
    }
    entries.push((k, v));
}

pub(super) fn read_headers_init(vm: &RegVm, init: JsWord) -> Vec<(String, String)> {
    let mut entries = Vec::new();
    if let Some(soid) = init.as_obj_id() {
        let existing = read_kv_entries(vm, soid, KEY_HDR_ENTRIES);
        if !existing.is_empty() || vm.get_obj_prop_by_name(soid, KEY_HDR_ENTRIES).is_some() {
            for (k, v) in existing {
                push_header_entry(&mut entries, &k, &v);
            }
            return entries;
        }
        if let Some(o) = vm.objects.get(soid as usize) {
            let syms = vm.shapes.prop_syms(o.shape).to_vec();
            let slots = o.slots.clone();
            for (s, v) in syms.into_iter().zip(slots) {
                let k = vm.syms.resolve(s);
                if !k.starts_with('\x01') {
                    push_header_entry(&mut entries, k, &vm.format_word(v));
                }
            }
        }
        return entries;
    }
    if let Some(aid) = init.as_arr_id() {
        let rows = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
        for row in rows {
            if let Some(pair) = row.as_arr_id().and_then(|p| vm.arrays.get(p as usize)) {
                let k = pair.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                let v = pair.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
                push_header_entry(&mut entries, &k, &v);
            }
        }
    }
    entries
}

pub(super) fn init_headers_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let entries = args.first().copied().filter(|&w| !w.is_nullish()).map_or_else(Vec::new, |w| read_headers_init(vm, w));
    let kw = vm.alloc_str("Headers".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
    if let Some(oid) = inst.as_obj_id() {
        write_kv_entries(vm, inst, oid, KEY_HDR_ENTRIES, &entries, true)?;
    }
    Ok(inst)
}

pub(crate) fn make_headers_obj(vm: &mut RegVm, pairs: &[(&str, &str)]) -> Result<JsWord, JsTrap> {
    let obj = alloc_web_obj(vm, "Headers", "Headers")?;
    let mut entries = Vec::with_capacity(pairs.len());
    for &(k, v) in pairs {
        push_header_entry(&mut entries, k, v);
    }
    if let Some(oid) = obj.as_obj_id() {
        write_kv_entries(vm, obj, oid, KEY_HDR_ENTRIES, &entries, true)?;
    }
    Ok(obj)
}

