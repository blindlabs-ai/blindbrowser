use crate::constants::vm_sentinels::{
    PREFIX_GET, PREFIX_SET, PREFIX_SYM, PREFIX_SYM_FOR, SENTINEL_CHAR, SENTINEL_PROTO,
    SLOT_HIGH_BIT, U31_MAX,
};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::{is_forbidden_global, JsTrap};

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
    mut doc: Option<&mut Document>,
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
    vm.guard_capability(
        target,
        crate::reg_mop::CapEffect::DefineDataProp {
            name: prop,
            val: has_val.then_some(val_w),
        },
    )?;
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
                    return vm.throw_catchable_type_error("Cannot perform 'defineProperty' on a proxy that has been revoked");
                }
                let trap = vm.get_prop_by_name_val(handler, "defineProperty", doc.as_deref_mut())?;
                if vm.is_callable_word(trap) {
                    let prop_w = vm.prop_name_to_key_word(prop);
                    let _ = vm.call_word(trap, handler, &[ptarget, prop_w, desc_w], doc)?;
                    return Ok(());
                }
                return apply_prop_descriptor(vm, ptarget, prop, desc_w, doc);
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
        vm.guard_capability(
            target,
            crate::reg_mop::CapEffect::DefineAccessorProp { name: prop },
        )?;
        if let Some(toid) = target_oid {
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
        let can_define_own_dunder = vm.objects.get(toid as usize).is_some_and(|o| {
            o.proto_tier == crate::nanbox::ProtoTier::UserCtor && !o.sealed_proto && !o.frozen
        });
        if prop != "__proto__" || can_define_own_dunder {
            vm.write_intrinsic_slot_if_permitted(toid, prop, sym, val_w)?;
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
    vm.set_obj_prop_name_doc(target, prop, val_w, doc)?;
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
    copy_own_enumerable_doc(vm, dst, src, None)
}

fn copy_own_enumerable_doc(
    vm: &mut RegVm,
    dst: JsWord,
    src: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    if let Some(aid) = src.as_arr_id() {
        let len = vm.arrays.get(aid as usize).map_or(0, Vec::len);
        for i in 0..len {
            if vm.is_array_hole(aid, i) {
                continue;
            }
            let v = vm.arrays.get(aid as usize).and_then(|a| a.get(i).copied()).unwrap_or(JsWord::UNDEFINED);
            vm.set_obj_prop_name_doc(dst, &i.to_string(), v, doc.as_deref_mut())?;
        }
        return Ok(());
    }
    if let Some(sid) = src.as_obj_id().or_else(|| vm.get_callable_props_oid(src)) {
        for (k, v) in read_obj_enumerable_pairs_inner(vm, src, sid, true, doc.as_deref_mut())? {
            vm.set_obj_prop_name_doc(dst, &k, v, doc.as_deref_mut())?;
        }
    }
    Ok(())
}

pub(crate) fn read_obj_enumerable_pairs(
    vm: &mut RegVm,
    target: JsWord,
    oid: u32,
    doc: Option<&mut Document>,
) -> Result<Vec<(String, JsWord)>, JsTrap> {
    read_obj_enumerable_pairs_inner(vm, target, oid, false, doc)
}

fn read_obj_enumerable_pairs_inner(
    vm: &mut RegVm,
    target: JsWord,
    oid: u32,
    include_symbols: bool,
    mut doc: Option<&mut Document>,
) -> Result<Vec<(String, JsWord)>, JsTrap> {
    if let Some(entries) = crate::webapi::webapi_cssom::dom_string_map_entries(vm, oid, doc.as_deref()) {
        return Ok(entries.into_iter().map(|(k, v)| (k, vm.alloc_str(v))).collect());
    }
    if !vm.proxy_targets.is_empty() && vm.proxy_targets.contains_key(&oid) {
        let keys_w = call_object_static(vm, "keys", &[target], doc.as_deref_mut())?;
        let key_words = keys_w
            .as_arr_id()
            .and_then(|aid| vm.arrays.get(aid as usize).cloned())
            .unwrap_or_default();
        let mut out = Vec::with_capacity(key_words.len());
        for kw in key_words {
            let k = vm.format_word(kw);
            if !k.starts_with(SENTINEL_CHAR) {
                let val = vm.get_prop_by_name_val(target, &k, doc.as_deref_mut())?;
                out.push((k, val));
            }
        }
        return Ok(out);
    }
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
                vm.get_prop_by_name_val(target, &k, doc.as_deref_mut())?
            } else {
                v
            };
            out.push((k, val));
        }
    }
    Ok(out)
}

pub(super) fn call_object_static(
    vm: &mut RegVm,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    let first_oid = args.first().and_then(|&w| w.as_obj_id().or_else(|| vm.get_callable_props_oid(w)));
    match name {
        "keys" | "getOwnPropertyNames" => {
            if !vm.proxy_targets.is_empty() {
                if let Some(oid) = target.as_obj_id() {
                    if let Some(&(ptarget, handler)) = vm.proxy_targets.get(&oid) {
                        if ptarget == JsWord::UNDEFINED {
                            return vm.throw_catchable_type_error("Proxy revoked");
                        }
                        let trap = vm.get_prop_by_name_val(handler, "ownKeys", doc.as_deref_mut())?;
                        if vm.is_callable_word(trap) {
                            let arr_w = vm.call_word(trap, handler, &[ptarget], doc.as_deref_mut())?;
                            if let Some(aid) = arr_w.as_arr_id() {
                                let raw = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
                                let mut filtered = Vec::new();
                                for kw in raw {
                                    let s = kw.as_str_id().and_then(|id| vm.strings.get(id as usize)).cloned().unwrap_or_default();
                                    if s.starts_with(SENTINEL_CHAR) || s.starts_with(PREFIX_SYM) || s.starts_with(PREFIX_SYM_FOR) {
                                        continue;
                                    }
                                    if name == "keys" {
                                        let d = vm.get_own_prop_desc_word_depth(target, &s, doc.as_deref_mut(), 0)?;
                                        let is_enum = d.as_obj_id().and_then(|o| vm.get_obj_prop_by_name(o, "enumerable")).is_some_and(|w| vm.is_truthy(w));
                                        if !is_enum {
                                            continue;
                                        }
                                    }
                                    filtered.push(kw);
                                }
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
                    if !vm.is_array_hole(aid, i) {
                        keys.push(vm.alloc_str(i.to_string()));
                    }
                }
                if name == "getOwnPropertyNames" {
                    keys.push(vm.alloc_str("length".to_string()));
                }
            }
            let mut seen = std::collections::HashSet::new();
            if name == "getOwnPropertyNames" {
                for k in crate::reg_intrinsics::builtin_mop::builtin_own_string_keys(vm, target) {
                    if seen.insert(k.to_string()) {
                        keys.push(vm.alloc_str(k.to_string()));
                    }
                }
            }
            if let Some(oid) = first_oid {
                if let Some(entries) = crate::webapi::webapi_cssom::dom_string_map_entries(vm, oid, doc.as_deref()) {
                    let out = entries.into_iter().map(|(k, _)| vm.alloc_str(k)).collect();
                    return vm.alloc_arr(out);
                }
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
            let mut out = Vec::new();
            if let Some(oid) = first_oid {
                let syms = vm.objects.get(oid as usize).map(|o| vm.shapes.prop_syms(o.shape).to_vec()).unwrap_or_default();
                for s in syms {
                    let n = vm.syms.resolve(s).to_string();
                    if n.starts_with(PREFIX_SYM) || n.starts_with(PREFIX_SYM_FOR) {
                        if let Some(&sw) = vm.sym_by_tag.get(&n) {
                            if !out.contains(&sw) {
                                out.push(sw);
                            }
                        }
                    }
                }
            }
            for sw in crate::reg_intrinsics::builtin_mop::builtin_own_symbol_words(vm, target)? {
                if !out.contains(&sw) {
                    out.push(sw);
                }
            }
            vm.alloc_arr(out)
        }
        "values" => {
            if let Some(aid) = target.as_arr_id() {
                let items = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
                let mut vals = Vec::new();
                for (i, v) in items.into_iter().enumerate() {
                    if !vm.is_array_hole(aid, i) {
                        vals.push(v);
                    }
                }
                return vm.alloc_arr(vals);
            }
            let Some(oid) = first_oid else { return vm.alloc_arr(Vec::new()); };
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let pairs = read_obj_enumerable_pairs(vm, target, oid, doc)?;
            let vals: Vec<JsWord> = pairs.into_iter().map(|(_, v)| v).collect();
            vm.alloc_arr(vals)
        }
        "entries" => {
            if let Some(aid) = target.as_arr_id() {
                let items = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
                let mut out = Vec::new();
                for (i, v) in items.into_iter().enumerate() {
                    if !vm.is_array_hole(aid, i) {
                        let kw = vm.alloc_str(i.to_string());
                        out.push(vm.alloc_arr(vec![kw, v])?);
                    }
                }
                return vm.alloc_arr(out);
            }
            let Some(oid) = first_oid else { return vm.alloc_arr(Vec::new()); };
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let pairs = read_obj_enumerable_pairs(vm, target, oid, doc)?;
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
                copy_own_enumerable_doc(vm, dst, src, doc.as_deref_mut())?;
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
                            return vm.throw_catchable_type_error("Cannot perform 'getPrototypeOf' on a proxy that has been revoked");
                        }
                        let trap = vm.get_prop_by_name_val(handler, "getPrototypeOf", doc.as_deref_mut())?;
                        if vm.is_callable_word(trap) {
                            return vm.call_word(trap, handler, &[ptarget], doc);
                        }
                        cur_target = ptarget;
                    }
                }
            }
            vm.resolve_dunder_proto_read(cur_target, doc.as_deref())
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
                    apply_prop_descriptor(vm, target, &k, desc_w, doc.as_deref_mut())?;
                }
            }
            Ok(target)
        }
        "defineProperty" => {
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let prop = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            let desc_w = args.get(2).copied().unwrap_or(JsWord::UNDEFINED);
            apply_prop_descriptor(vm, target, &prop, desc_w, doc)?;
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
                    apply_prop_descriptor(vm, out, &k, desc_w, doc.as_deref_mut())?;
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
            vm.get_own_prop_desc_word_depth(target, &prop, doc, 0)
        }
        "getOwnPropertyDescriptors" => {
            let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if target.is_nullish() {
                return Err(JsTrap::TypeError("Cannot convert undefined or null to object".to_string()));
            }
            let out = vm.alloc_obj(None)?;
            if !vm.proxy_targets.is_empty()
                && first_oid.is_some_and(|oid| vm.proxy_targets.contains_key(&oid))
            {
                let keys_w = call_object_static(vm, "getOwnPropertyNames", &[target], doc.as_deref_mut())?;
                let key_words = keys_w
                    .as_arr_id()
                    .and_then(|aid| vm.arrays.get(aid as usize).cloned())
                    .unwrap_or_default();
                for kw in key_words {
                    let k = vm.format_word(kw);
                    if !k.starts_with(SENTINEL_CHAR) && k != "__proto__" {
                        let desc = vm.get_own_prop_desc_word_depth(target, &k, doc.as_deref_mut(), 0)?;
                        if desc != JsWord::UNDEFINED {
                            vm.set_obj_prop_name(out, &k, desc)?;
                        }
                    }
                }
                return Ok(out);
            }
            if let Some(aid) = target.as_arr_id() {
                let items = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
                for (idx, val) in items.iter().enumerate() {
                    if vm.is_array_hole(aid, idx) {
                        continue;
                    }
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
            crate::reg_intrinsics::builtin_mop::append_builtin_own_descs(
                vm,
                target,
                out,
                &mut seen_descs,
            )?;
            Ok(out)
        }
        "fromEntries" => {
            let out = vm.alloc_obj(None)?;
            if !vm.proxy_targets.is_empty()
                && first_oid.is_some_and(|oid| vm.proxy_targets.contains_key(&oid))
            {
                let keys_w = call_object_static(vm, "getOwnPropertyNames", &[target], doc.as_deref_mut())?;
                let key_words = keys_w
                    .as_arr_id()
                    .and_then(|aid| vm.arrays.get(aid as usize).cloned())
                    .unwrap_or_default();
                for kw in key_words {
                    let k = vm.format_word(kw);
                    if !k.starts_with(SENTINEL_CHAR) && k != "__proto__" {
                        let desc = vm.get_own_prop_desc_word_depth(target, &k, doc.as_deref_mut(), 0)?;
                        if desc != JsWord::UNDEFINED {
                            vm.set_obj_prop_name(out, &k, desc)?;
                        }
                    }
                }
                return Ok(out);
            }
            let src = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let rows = if let Some(mid) = src.as_map_id() {
                crate::reg_intrinsics_std::coll_live_pairs(vm, true, mid)
                    .into_iter()
                    .map(|(k, v)| (vm.format_word(k), v))
                    .collect()
            } else {
                let words = vm.collect_iterable_words(src, doc.as_deref_mut())?;
                let mut pairs = Vec::with_capacity(words.len());
                for row in words {
                    if let Some(raid) = row.as_arr_id() {
                        let pair = vm.arrays.get(raid as usize).cloned().unwrap_or_default();
                        let k = pair.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                        let v = pair.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                        pairs.push((k, v));
                    } else if row.as_obj_id().is_some() {
                        let kw = vm.get_prop_by_name_val(row, "0", doc.as_deref_mut())?;
                        let vw = vm.get_prop_by_name_val(row, "1", doc.as_deref_mut())?;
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
    vm.guard_capability(
        target,
        crate::reg_mop::CapEffect::SetProto { proto, is_obj_lit: false },
    )?;
    let is_target_user_ctor = vm.user_ctor_key(target).is_some();
    if let Some(eid) = target.as_elem_id() {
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
    let target_oid = if let Some(oid) = target.as_obj_id() {
        oid
    } else if is_target_user_ctor || target.as_u8a_id().is_some() || target.as_arr_id().is_some() {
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

