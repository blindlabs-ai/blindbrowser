//! `WeakMap`, `WeakRef`, and `WeakSet` WebAPI-backed collection wrappers.

use crate::constants::webapi::{KEY_KIND, KEY_WEAK_MAP_ID, KEY_WEAK_REF_TARGET, KEY_WEAK_SET_ID};
use crate::reg_intrinsics_std::{coll_live_pairs, ht_delete, ht_lookup, ht_upsert};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

fn is_weak_key(vm: &RegVm, w: JsWord) -> bool {
    if w.is_nullish() {
        return false;
    }
    w.as_obj_id().is_some()
        || w.as_arr_id().is_some()
        || w.as_func_id().is_some()
        || w.as_map_id().is_some()
        || w.as_set_id().is_some()
        || w.as_u8a_id().is_some()
        || w.as_prom_id().is_some()
        || w.as_elem_id().is_some()
        || w.as_class_id().is_some()
        || w.as_nat_id().is_some()
        || w.as_host().is_some()
        || w.as_str_id()
            .is_some_and(|sid| vm.sym_descs.contains_key(&sid) && !vm.sym_global_rev.contains_key(&sid))
}

fn insert_weak_entry(
    vm: &mut RegVm,
    is_map: bool,
    id: u32,
    k: JsWord,
    v: JsWord,
) -> Result<(), JsTrap> {
    if !is_weak_key(vm, k) {
        let msg = if is_map {
            "Invalid value used as weak map key"
        } else {
            "Invalid value used as weak set value"
        };
        return Err(JsTrap::TypeError(msg.to_string()));
    }
    ht_upsert(vm, is_map, id, k, v);
    Ok(())
}

pub(super) fn init_weak_collection(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    is_map: bool,
) -> Result<JsWord, JsTrap> {
    vm.check_heap()?;
    let (id, kind_name, id_key, id_word) = if is_map {
        let mid = vm.maps.len() as u32;
        vm.maps.push(Vec::new());
        (mid, "WeakMap", KEY_WEAK_MAP_ID, JsWord::from_map_id(mid))
    } else {
        let sid = vm.sets.len() as u32;
        vm.sets.push(Vec::new());
        (sid, "WeakSet", KEY_WEAK_SET_ID, JsWord::from_set_id(sid))
    };
    let kw = vm.alloc_str(kind_name.to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
    vm.set_obj_prop_name(inst, id_key, id_word)?;
    if let Some(&init) = args.first() {
        if let Some(aid) = init.as_arr_id() {
            for item in vm.arrays.get(aid as usize).cloned().unwrap_or_default() {
                if is_map {
                    let Some(r) = item.as_arr_id() else {
                        return Err(JsTrap::TypeError("Iterator value is not an entry object".to_string()));
                    };
                    let pair = vm.arrays.get(r as usize).cloned().unwrap_or_default();
                    let k = pair.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let v = pair.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                    insert_weak_entry(vm, true, id, k, v)?;
                } else {
                    insert_weak_entry(vm, false, id, item, JsWord::UNDEFINED)?;
                }
            }
        } else if is_map {
            if let Some(src_mid) = init.as_map_id() {
                for (k, v) in coll_live_pairs(vm, true, src_mid) {
                    insert_weak_entry(vm, true, id, k, v)?;
                }
            }
        } else if let Some(src_sid) = init.as_set_id() {
            for (v, _) in coll_live_pairs(vm, false, src_sid) {
                insert_weak_entry(vm, false, id, v, JsWord::UNDEFINED)?;
            }
        }
    }
    Ok(inst)
}

pub(super) fn call_weak_map_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(mid) = vm
        .get_obj_prop_by_name(oid, KEY_WEAK_MAP_ID)
        .and_then(|w| w.as_map_id())
    else {
        return Err(JsTrap::TypeError("invalid WeakMap receiver".to_string()));
    };
    let k = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    match name {
        "set" => {
            if !is_weak_key(vm, k) {
                return Err(JsTrap::TypeError("Invalid value used as weak map key".to_string()));
            }
            let v = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            ht_upsert(vm, true, mid, k, v);
            Ok(recv)
        }
        "get" => {
            if !is_weak_key(vm, k) {
                return Ok(JsWord::UNDEFINED);
            }
            Ok(ht_lookup(vm, true, mid, k)
                .and_then(|(_, ei)| vm.maps.get(mid as usize).and_then(|m| m.get(ei)).map(|(_, v)| *v))
                .unwrap_or(JsWord::UNDEFINED))
        }
        "has" => Ok(JsWord::from_bool(is_weak_key(vm, k) && ht_lookup(vm, true, mid, k).is_some())),
        "delete" => Ok(JsWord::from_bool(is_weak_key(vm, k) && ht_delete(vm, true, mid, k))),
        _ => Err(JsTrap::TypeError(format!("unknown WeakMap.{name}"))),
    }
}

pub(super) fn init_weak_ref(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    if !is_weak_key(vm, target) {
        return Err(JsTrap::TypeError(
            "WeakRef: target must be an object or non-registered symbol".to_string(),
        ));
    }
    let kw = vm.alloc_str("WeakRef".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
    vm.set_obj_prop_name(inst, KEY_WEAK_REF_TARGET, target)?;
    Ok(inst)
}

pub(super) fn call_weak_ref_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "deref" => Ok(vm
            .get_obj_prop_by_name(oid, KEY_WEAK_REF_TARGET)
            .unwrap_or(JsWord::UNDEFINED)),
        _ => Err(JsTrap::TypeError(format!("unknown WeakRef.{name}"))),
    }
}

pub(super) fn call_weak_set_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(sid) = vm
        .get_obj_prop_by_name(oid, KEY_WEAK_SET_ID)
        .and_then(|w| w.as_set_id())
    else {
        return Err(JsTrap::TypeError("invalid WeakSet receiver".to_string()));
    };
    let v = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    match name {
        "add" => {
            if !is_weak_key(vm, v) {
                return Err(JsTrap::TypeError("Invalid value used as weak set value".to_string()));
            }
            ht_upsert(vm, false, sid, v, JsWord::UNDEFINED);
            Ok(recv)
        }
        "has" => Ok(JsWord::from_bool(is_weak_key(vm, v) && ht_lookup(vm, false, sid, v).is_some())),
        "delete" => Ok(JsWord::from_bool(is_weak_key(vm, v) && ht_delete(vm, false, sid, v))),
        _ => Err(JsTrap::TypeError(format!("unknown WeakSet.{name}"))),
    }
}

