//! Standard intrinsics part 2: Map, Set, Uint8Array, Math, crypto.sha256,
//! Promise microtasks, console, Zero.parseHtml, DOM, and fetch/blindFetch.

use crate::constants::vm_sentinels::{
    BIGINT_HASH_SEED, KEY_CANCEL_RAF, KEY_EV_IMM_STOP, KEY_ITER_DONE, KEY_KIND, KEY_PRNG_STATE,
    KEY_RIC, KEY_SET_INTERVAL, KEY_TA_ARR, MAX_DOM_NODES, SENTINEL_CHAR, SPLITMIX_GAMMA,
    SPLITMIX_MUL1, SPLITMIX_MUL2, STR_HASH_SEED,
};
use crate::html_dom::{parse_html_sanitized, Document, NodeId};
use crate::html_sanitize::is_blocked_tag;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_intrinsics::{alloc_builtin_iter, normalize_builtin_method_name};
use crate::reg_intrinsics::reg_storage::stealth_clear_vm;
use crate::reg_intrinsics::reg_webapi::{
    attach_promise_finally, check_fetch_signal_aborted, collect_elements_by_name,
    dispatch_sys_call_pub, fill_crypto_random_values, make_created_event, make_headers_obj,
    make_media_query_list, make_or_get_css_style, make_random_uuid, make_tree_walker,
    try_call_webapi_method, webapi_construct_u8a_view, webapi_u8a_subarray,
};
use crate::reg_json::{json_parse, json_stringify};
use crate::reg_vm::{
    is_catchable, BuiltInProtoKind, Microtask, NativeFn, OpenHashIndex, PromCombKind,
    PromCombinator, PromHandler, RegEventBinding, RegVm, COLL_TOMB,
};
use crate::sha256::{hex_encode, sha256};
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::check_egress_url;

const HT_EMPTY: u32 = u32::MAX;
const HT_TOMB: u32 = u32::MAX - 1;

fn canon_svz_word(w: JsWord) -> JsWord {
    if w.is_int() { return w; }
    match w.as_f64() {
        Some(n) if n.is_nan() => JsWord::from_f64(f64::NAN),
        Some(0.0) => JsWord::from_int(0),
        Some(n) => JsWord::from_num(n),
        None => w,
    }
}

fn svz_eq(strings: &[String], bigints: &[i128], a: JsWord, b: JsWord) -> bool {
    let (ca, cb) = (canon_svz_word(a), canon_svz_word(b));
    ca == cb
        || matches!((ca.as_str_id(), cb.as_str_id()), (Some(sa), Some(sb)) if strings.get(sa as usize) == strings.get(sb as usize))
        || matches!((ca.as_bigint_id(), cb.as_bigint_id()), (Some(ba), Some(bb)) if bigints.get(ba as usize) == bigints.get(bb as usize))
}

fn hash_svz(strings: &[String], bigints: &[i128], w: JsWord) -> u64 {
    let c = canon_svz_word(w);
    if let Some(sid) = c.as_str_id() {
        let mut h: u64 = 0xCBF2_9CE4_8422_2325;
        for &b in strings.get(sid as usize).map_or(&[][..], String::as_bytes) {
            h = (h ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3);
        }
        return h ^ STR_HASH_SEED;
    }
    if let Some(bid) = c.as_bigint_id() {
        let v = bigints.get(bid as usize).copied().unwrap_or(0);
        let lo = (v as u64).wrapping_add(BIGINT_HASH_SEED);
        let hi = (((v >> 32) >> 32) as u64).wrapping_mul(SPLITMIX_GAMMA);
        let mut z = lo ^ hi ^ 0x4249_474E_5431_0001;
        z = (z ^ (z >> 30)).wrapping_mul(SPLITMIX_MUL1);
        z = (z ^ (z >> 27)).wrapping_mul(SPLITMIX_MUL2);
        return z ^ (z >> 31);
    }
    let mut z = c.0.wrapping_add(SPLITMIX_GAMMA);
    z = (z ^ (z >> 30)).wrapping_mul(SPLITMIX_MUL1);
    z = (z ^ (z >> 27)).wrapping_mul(SPLITMIX_MUL2);
    z ^ (z >> 31)
}

fn coll_len(vm: &RegVm, is_map: bool, id: u32) -> usize {
    if is_map { vm.maps.get(id as usize).map_or(0, Vec::len) }
    else { vm.sets.get(id as usize).map_or(0, Vec::len) }
}

fn coll_key_at(vm: &RegVm, is_map: bool, id: u32, idx: usize) -> JsWord {
    if is_map { vm.maps.get(id as usize).and_then(|m| m.get(idx)).map_or(COLL_TOMB, |p| p.0) }
    else { vm.sets.get(id as usize).and_then(|s| s.get(idx)).copied().unwrap_or(COLL_TOMB) }
}

pub(crate) fn coll_live_pairs(vm: &RegVm, is_map: bool, id: u32) -> Vec<(JsWord, JsWord)> {
    if is_map {
        vm.maps.get(id as usize).map_or_else(Vec::new, |m| m.iter().copied().filter(|&(k, _)| k != COLL_TOMB).collect())
    } else {
        vm.sets.get(id as usize).map_or_else(Vec::new, |s| s.iter().copied().filter(|&x| x != COLL_TOMB).map(|x| (x, x)).collect())
    }
}

fn ht_rehash(vm: &RegVm, ht: &mut OpenHashIndex, is_map: bool, id: u32, len: usize) {
    let cap = ht.live.saturating_mul(2).max(8).next_power_of_two();
    ht.slots = vec![HT_EMPTY; cap];
    ht.used = 0;
    ht.live = 0;
    let mask = cap.saturating_sub(1);
    for i in 0..len {
        let k = coll_key_at(vm, is_map, id, i);
        if k == COLL_TOMB { continue; }
        let mut idx = (hash_svz(&vm.strings, &vm.bigints, k) as usize) & mask;
        for _ in 0..cap {
            if let Some(s) = ht.slots.get_mut(idx) {
                if *s == HT_EMPTY {
                    *s = i as u32;
                    ht.used = ht.used.saturating_add(1);
                    ht.live = ht.live.saturating_add(1);
                    break;
                }
            }
            idx = idx.saturating_add(1) & mask;
        }
    }
}

fn ht_probe_core(vm: &RegVm, ht: &mut OpenHashIndex, is_map: bool, id: u32, len: usize, key: JsWord, grow: bool) -> (Option<usize>, Option<usize>) {
    if ht.slots.is_empty() && len > 0 { ht.live = len; ht_rehash(vm, ht, is_map, id, len); }
    if grow && (ht.slots.is_empty() || ht.used.saturating_add(1).saturating_mul(10) >= ht.slots.len().saturating_mul(7)) {
        ht_rehash(vm, ht, is_map, id, len);
    }
    let cap = ht.slots.len();
    if cap == 0 { return (None, None); }
    let mask = cap.saturating_sub(1);
    let (mut idx, mut tomb) = ((hash_svz(&vm.strings, &vm.bigints, key) as usize) & mask, None);
    for _ in 0..cap {
        let slot = ht.slots.get(idx).copied().unwrap_or(HT_EMPTY);
        if slot == HT_EMPTY { return (None, tomb.or(Some(idx))); }
        if slot == HT_TOMB { if tomb.is_none() { tomb = Some(idx); } }
        else if svz_eq(&vm.strings, &vm.bigints, coll_key_at(vm, is_map, id, slot as usize), key) { return (Some(idx), None); }
        idx = idx.saturating_add(1) & mask;
    }
    (None, tomb)
}

pub(crate) fn ht_upsert(vm: &mut RegVm, is_map: bool, id: u32, raw_k: JsWord, val: JsWord) {
    let k = canon_svz_word(raw_k);
    let len = coll_len(vm, is_map, id);
    let mut ht = (if is_map { vm.map_ht.remove(&id) } else { vm.set_ht.remove(&id) }).unwrap_or_default();
    let (found, ins) = ht_probe_core(vm, &mut ht, is_map, id, len, k, true);
    if let Some(si) = found {
        if is_map {
            let ei = ht.slots.get(si).copied().unwrap_or(0) as usize;
            if let Some(slot) = vm.maps.get_mut(id as usize).and_then(|m| m.get_mut(ei)) { slot.1 = val; }
        }
    } else if let Some(ins_i) = ins {
        let ei = if is_map {
            let Some(m) = vm.maps.get_mut(id as usize) else { return; };
            let i = m.len() as u32; m.push((k, val)); i
        } else {
            let Some(s) = vm.sets.get_mut(id as usize) else { return; };
            let i = s.len() as u32; s.push(k); i
        };
        if let Some(s) = ht.slots.get_mut(ins_i) {
            if *s == HT_EMPTY { ht.used = ht.used.saturating_add(1); }
            *s = ei;
            ht.live = ht.live.saturating_add(1);
        }
    }
    if is_map { vm.map_ht.insert(id, ht); } else { vm.set_ht.insert(id, ht); }
}

pub(crate) fn ht_lookup(vm: &mut RegVm, is_map: bool, id: u32, raw_k: JsWord) -> Option<(usize, usize)> {
    let len = coll_len(vm, is_map, id);
    if len == 0 { return None; }
    let mut ht = (if is_map { vm.map_ht.remove(&id) } else { vm.set_ht.remove(&id) }).unwrap_or_default();
    let (found, _) = ht_probe_core(vm, &mut ht, is_map, id, len, canon_svz_word(raw_k), false);
    let res = found.and_then(|si| ht.slots.get(si).copied().map(|ei| (si, ei as usize)));
    if is_map { vm.map_ht.insert(id, ht); } else { vm.set_ht.insert(id, ht); }
    res
}

pub(crate) fn ht_delete(vm: &mut RegVm, is_map: bool, id: u32, raw_k: JsWord) -> bool {
    let Some((si, ei)) = ht_lookup(vm, is_map, id, raw_k) else { return false; };
    if is_map {
        if let Some(s) = vm.maps.get_mut(id as usize).and_then(|m| m.get_mut(ei)) { *s = (COLL_TOMB, JsWord::UNDEFINED); }
    } else if let Some(s) = vm.sets.get_mut(id as usize).and_then(|v| v.get_mut(ei)) { *s = COLL_TOMB; }
    let htm = if is_map { &mut vm.map_ht } else { &mut vm.set_ht };
    if let Some(ht) = htm.get_mut(&id) {
        if let Some(s) = ht.slots.get_mut(si) { *s = HT_TOMB; }
        ht.live = ht.live.saturating_sub(1);
    }
    true
}

pub(crate) fn elems_to_arr(vm: &mut RegVm, ids: Vec<usize>) -> Result<JsWord, JsTrap> {
    vm.alloc_arr(ids.into_iter().map(|id| JsWord::from_elem_id(id as u32)).collect())
}

pub(crate) fn doc_create_and_upgrade_element(
    vm: &mut RegVm,
    d: &mut Document,
    raw: &str,
    strip_ns_prefix: bool,
    allow_base: bool,
) -> Result<JsWord, JsTrap> {
    let elem_w = doc_create_element_checked_opts(d, raw, strip_ns_prefix, allow_base)?;
    let _ = crate::reg_intrinsics::reg_webapi::flush_ce_reactions(vm, d)?;
    Ok(elem_w)
}

fn doc_create_element_checked_opts(
    d: &mut Document,
    raw: &str,
    strip_ns_prefix: bool,
    allow_base: bool,
) -> Result<JsWord, JsTrap> {
    let tag = validate_create_tag_with_policy(
        raw,
        strip_ns_prefix,
        allow_base,
        d.allow_dynamic_style,
        d.allow_airlocked_script_src,
    )?;
    if d.nodes.len() >= crate::html_dom::dom_shadow::MAX_DOM_NODES {
        return Err(JsTrap::HeapLimitExceeded);
    }
    let id = d.create_element(&tag);
    if tag == "template" {
        let _ = d.ensure_template_content(id);
    }
    if tag == "script" {
        d.mark_js_created_script(id);
    }
    crate::html_dom::dom_shadow::upgrade_single_custom_element(d, id);
    Ok(JsWord::from_elem_id(id as u32))
}

pub(crate) fn validate_create_tag(raw: &str, strip_ns_prefix: bool) -> Result<String, JsTrap> {
    validate_create_tag_opts(raw, strip_ns_prefix, false)
}

pub(crate) fn validate_create_tag_opts(
    raw: &str,
    strip_ns_prefix: bool,
    allow_base: bool,
) -> Result<String, JsTrap> {
    validate_create_tag_with_policy(raw, strip_ns_prefix, allow_base, false, false)
}

pub(crate) fn validate_create_tag_with_policy(
    raw: &str,
    strip_ns_prefix: bool,
    allow_base: bool,
    allow_style: bool,
    allow_script: bool,
) -> Result<String, JsTrap> {
    let local = if strip_ns_prefix {
        if let Some((pfx, l)) = raw.split_once(':') {
            if pfx.trim().is_empty() {
                return Err(JsTrap::TypeError(format!("disallowed element tag: {raw}")));
            }
            l
        } else {
            raw
        }
    } else {
        raw
    };
    let tag = local.trim().to_ascii_lowercase();
    let blocked = is_blocked_tag(&tag) && tag != "iframe" && !(allow_base && tag == "base");
    if tag.is_empty()
        || tag.len() > 128
        || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || blocked
        || (tag == "script" && !allow_script)
        || (tag == "style" && !allow_style)
    {
        return Err(JsTrap::TypeError(format!("disallowed element tag: {tag}")));
    }
    Ok(tag)
}

pub(crate) fn apply_char_data_method(
    vm: &RegVm,
    orig: &str,
    name: &str,
    args: &[JsWord],
) -> Result<(Option<String>, Option<String>), JsTrap> {
    let mut units: Vec<u16> = orig.encode_utf16().collect();
    let len = units.len();
    let check_off = |i: usize| -> Result<usize, JsTrap> {
        let n = args.get(i).map_or(0.0, |&w| vm.to_num(w));
        let u = if n.is_finite() && n >= 0.0 { n as usize } else { 0 };
        if u > len {
            return Err(JsTrap::TypeError("IndexSizeError".to_string()));
        }
        Ok(u)
    };
    let count_arg = |i: usize| -> usize {
        let n = args.get(i).map_or(0.0, |&w| vm.to_num(w));
        if n.is_finite() && n >= 0.0 { (n as usize).min(len) } else { 0 }
    };
    match name {
        "substringData" => {
            let off = check_off(0)?;
            let cnt = count_arg(1);
            let end = off.saturating_add(cnt).min(len);
            let sub = String::from_utf16_lossy(units.get(off..end).unwrap_or(&[]));
            Ok((None, Some(sub)))
        }
        "appendData" => {
            let add = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            Ok((Some(format!("{orig}{add}")), None))
        }
        "insertData" => {
            let off = check_off(0)?;
            let add = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            units.splice(off..off, add.encode_utf16());
            Ok((Some(String::from_utf16_lossy(&units)), None))
        }
        "deleteData" => {
            let off = check_off(0)?;
            let cnt = count_arg(1);
            let end = off.saturating_add(cnt).min(len);
            units.splice(off..end, std::iter::empty());
            Ok((Some(String::from_utf16_lossy(&units)), None))
        }
        "replaceData" => {
            let off = check_off(0)?;
            let cnt = count_arg(1);
            let end = off.saturating_add(cnt).min(len);
            let rep = args.get(2).map(|&w| vm.format_word(w)).unwrap_or_default();
            units.splice(off..end, rep.encode_utf16());
            Ok((Some(String::from_utf16_lossy(&units)), None))
        }
        _ => Err(JsTrap::TypeError(format!("unknown CharacterData.{name}"))),
    }
}

pub(crate) fn new_std_ctor(
    vm: &mut RegVm,
    host: HostBuiltin,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if vm.heap_len() >= vm.gc.effective_threshold(vm.policy.max_heap_objects) {
        vm.maybe_collect_garbage_in_frame();
    }
    vm.check_heap()?;
    match host {
        HostBuiltin::MapCtor => {
            let id = vm.alloc_map()?;
            if let Some(&init) = args.first() {
                if let Some(aid) = init.as_arr_id() {
                    for row in vm.arrays.get(aid as usize).cloned().unwrap_or_default() {
                        if let Some(pair) = row.as_arr_id().and_then(|r| vm.arrays.get(r as usize).cloned()) {
                            ht_upsert(vm, true, id, pair.first().copied().unwrap_or(JsWord::UNDEFINED), pair.get(1).copied().unwrap_or(JsWord::UNDEFINED));
                        }
                    }
                } else if let Some(mid) = init.as_map_id() {
                    for (k, v) in coll_live_pairs(vm, true, mid) { ht_upsert(vm, true, id, k, v); }
                } else if !init.is_nullish() {
                    for row in vm.collect_iterable_words(init, doc)? {
                        let Some(r) = row.as_arr_id() else {
                            return Err(JsTrap::TypeError("Iterator value is not an entry object".to_string()));
                        };
                        let pair = vm.arrays.get(r as usize).cloned().unwrap_or_default();
                        ht_upsert(vm, true, id, pair.first().copied().unwrap_or(JsWord::UNDEFINED), pair.get(1).copied().unwrap_or(JsWord::UNDEFINED));
                    }
                }
            }
            Ok(JsWord::from_map_id(id))
        }
        HostBuiltin::SetCtor => {
            let id = vm.alloc_set()?;
            if let Some(&init) = args.first() {
                if let Some(aid) = init.as_arr_id() {
                    for v in vm.arrays.get(aid as usize).cloned().unwrap_or_default() { ht_upsert(vm, false, id, v, JsWord::UNDEFINED); }
                } else if let Some(sid) = init.as_set_id() {
                    for (v, _) in coll_live_pairs(vm, false, sid) { ht_upsert(vm, false, id, v, JsWord::UNDEFINED); }
                } else if !init.is_nullish() {
                    for v in vm.collect_iterable_words(init, doc)? {
                        ht_upsert(vm, false, id, v, JsWord::UNDEFINED);
                    }
                }
            }
            Ok(JsWord::from_set_id(id))
        }
        HostBuiltin::Uint8ArrayCtor => {
            if let Some(view) = webapi_construct_u8a_view(vm, args)? {
                return Ok(view);
            }
            let buf = if let Some(aid) = args.first().and_then(|w| w.as_arr_id()) {
                let src = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
                src.into_iter().map(|w| (vm.to_num(w) as i32 & 0xFF) as u8).collect()
            } else {
                let n = args.first().map_or(0, |&w| vm.to_num(w).max(0.0) as usize);
                if n > 1_048_576 {
                    return Err(JsTrap::HeapLimitExceeded);
                }
                vec![0u8; n]
            };
            vm.alloc_u8a(buf)
        }
        HostBuiltin::Promise => {
            let exec = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if exec.as_func_id().is_none() && exec.as_nat_id().is_none() {
                return Err(JsTrap::TypeError("Promise resolver is not a function".to_string()));
            }
            let pid = vm.make_pending_promise()?;
            let res_fn = vm.alloc_native(NativeFn::PromiseResolve(pid))?;
            let rej_fn = vm.alloc_native(NativeFn::PromiseReject(pid))?;
            if let Err(trap) = vm.call_word(exec, JsWord::UNDEFINED, &[res_fn, rej_fn], doc) {
                if is_catchable(&trap) {
                    let err_val = if vm.last_exc != JsWord::UNDEFINED {
                        let v = vm.last_exc;
                        vm.last_exc = JsWord::UNDEFINED;
                        v
                    } else {
                        vm.alloc_str(format!("{trap:?}"))
                    };
                    vm.settle_promise(pid, true, err_val)?;
                } else {
                    return Err(trap);
                }
            }
            Ok(JsWord::from_prom_id(pid))
        }
        HostBuiltin::Array => {
            if args.len() == 1 && args[0].is_number() {
                let raw = vm.to_num(args[0]);
                if !raw.is_finite() || raw < 0.0 || raw.fract() != 0.0 {
                    return Err(JsTrap::TypeError("Invalid array length".to_string()));
                }
                let n = raw as usize;
                if n > 1_048_576 {
                    return Err(JsTrap::HeapLimitExceeded);
                }
                vm.alloc_arr(vec![JsWord::UNDEFINED; n])
            } else {
                vm.alloc_arr(args.to_vec())
            }
        }
        HostBuiltin::Object => {
            if let Some(&arg) = args.first() {
                if !arg.is_nullish()
                    && (arg.as_obj_id().is_some()
                        || arg.as_arr_id().is_some()
                        || arg.as_func_id().is_some())
                {
                    return Ok(arg);
                }
            }
            vm.alloc_obj(None)
        }
        _ => Err(JsTrap::TypeError("unsupported constructor".to_string())),
    }
}

pub(crate) fn call_host_fn_method(
    vm: &mut RegVm,
    host: HostBuiltin,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    let callable = matches!(
        host,
        HostBuiltin::Fetch
            | HostBuiltin::BlindFetch
            | HostBuiltin::SetTimeout
            | HostBuiltin::QueueMicrotask
            | HostBuiltin::Object
            | HostBuiltin::Array
            | HostBuiltin::Promise
            | HostBuiltin::MapCtor
            | HostBuiltin::SetCtor
            | HostBuiltin::Uint8ArrayCtor
    );
    if !callable {
        return Ok(None);
    }
    let this_w = JsWord::from_host(host);
    match name {
        "call" => {
            let this_arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let rest = args.get(1..).unwrap_or(&[]);
            Ok(Some(vm.call_word(this_w, this_arg, rest, doc)?))
        }
        "apply" => {
            let this_arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let arr_args = if let Some(&a_w) = args.get(1) {
                if let Some(aid) = a_w.as_arr_id() {
                    vm.arrays.get(aid as usize).cloned().unwrap_or_default()
                } else if let Some(oid) = a_w.as_obj_id() {
                    let len = vm
                        .get_obj_prop_by_name(oid, "length")
                        .map_or(0, |w| (vm.to_num(w).max(0.0) as usize).min(4096));
                    (0..len)
                        .map(|i| {
                            vm.get_obj_prop_by_name(oid, &i.to_string())
                                .unwrap_or(JsWord::UNDEFINED)
                        })
                        .collect()
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            Ok(Some(vm.call_word(this_w, this_arg, &arr_args, doc)?))
        }
        "bind" => {
            let this_arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let bound_args = args.get(1..).unwrap_or(&[]).to_vec();
            Ok(Some(vm.alloc_native(NativeFn::BoundFn {
                func: this_w,
                this_val: this_arg,
                bound_args,
            })?))
        }
        "toString" => Ok(Some(vm.alloc_str(vm.format_fn_to_string(this_w)))),
        _ => Ok(None),
    }
}

pub(crate) fn is_object_proto_method(name: &str) -> bool {
    matches!(
        name,
        "hasOwnProperty" | "toString" | "valueOf" | "isPrototypeOf" | "propertyIsEnumerable"
    )
}

pub(crate) fn call_object_proto_method(
    vm: &mut RegVm,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if matches!(name, "hasOwnProperty" | "propertyIsEnumerable") {
        if let Some(&first) = args.first() {
            let key = vm.format_word(first);
            if key.starts_with(SENTINEL_CHAR) {
                return Ok(JsWord::FALSE);
            }
        }
    }
    let method = match name {
        "hasOwnProperty" => "hasOwnProperty",
        "toString" => "toString",
        "valueOf" => "valueOf",
        "isPrototypeOf" => "isPrototypeOf",
        "propertyIsEnumerable" => "propertyIsEnumerable",
        _ => return Err(JsTrap::TypeError(format!("unknown method {name}"))),
    };
    let tear = vm.alloc_native(NativeFn::ProtoTearOff {
        kind: BuiltInProtoKind::Object,
        method,
    })?;
    vm.call_word(tear, recv, args, doc)
}

fn format_number_locale(mut raw: String, n: f64) -> String {
    if !n.is_finite() || raw.contains('e') || raw.contains('E') {
        return raw;
    }
    let (neg, rest) = match raw.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, raw.as_str()),
    };
    let (int_part, frac_part) = match rest.split_once('.') {
        Some((i, f)) => (i, Some(f)),
        None => (rest, None),
    };
    let need_neg = neg && n != 0.0;
    let commas = int_part.len().saturating_sub(1) / 3;
    let need = usize::from(need_neg)
        + int_part.len()
        + commas
        + frac_part.map_or(0, |f| f.len() + 1);
    if (int_part.len() <= 3 && !need_neg) || need > 512 {
        return raw;
    }
    let mut buf = [0u8; 512];
    let mut pos = 0usize;
    if need_neg {
        buf[pos] = b'-';
        pos += 1;
    }
    let len = int_part.len();
    for (idx, ch) in int_part.bytes().enumerate() {
        if idx > 0 && (len - idx) % 3 == 0 {
            buf[pos] = b',';
            pos += 1;
        }
        buf[pos] = ch;
        pos += 1;
    }
    if let Some(f) = frac_part {
        buf[pos] = b'.';
        pos += 1;
        buf[pos..pos + f.len()].copy_from_slice(f.as_bytes());
        pos += f.len();
    }
    if let Ok(s) = std::str::from_utf8(&buf[..pos]) {
        if raw.capacity() < pos {
            raw.reserve(pos - raw.len());
        }
        raw.clear();
        raw.push_str(s);
    }
    raw
}

pub(crate) fn call_host_method(
    vm: &mut RegVm,
    host: HostBuiltin,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if let Some(res) = call_host_fn_method(vm, host, name, args, doc.as_deref_mut())? {
        return Ok(res);
    }
    if matches!(host, HostBuiltin::Math | HostBuiltin::Json | HostBuiltin::Crypto | HostBuiltin::Zero)
        && is_object_proto_method(name)
    {
        return call_object_proto_method(vm, JsWord::from_host(host), name, args, doc);
    }
    match host {
        HostBuiltin::Console => {
            let line = args.iter().map(|&w| vm.format_word(w)).collect::<Vec<_>>().join(" ");
            vm.console_logs.push(line);
            Ok(JsWord::UNDEFINED)
        }
        HostBuiltin::Math => eval_math(vm, name, args),
        HostBuiltin::Json => match name {
            "parse" => {
                let s = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                json_parse(vm, &s)
            }
            "stringify" => {
                let w = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                let out = json_stringify(vm, w, 0)?;
                Ok(vm.alloc_str(out))
            }
            _ => Err(JsTrap::TypeError(format!("unknown JSON.{name}"))),
        },
        HostBuiltin::Crypto => match name {
            "sha256" => {
                let data: Vec<u8> = if let Some(uid) = args.first().and_then(|w| w.as_u8a_id()) {
                    vm.u8arrays.get(uid as usize).cloned().unwrap_or_default()
                } else {
                    args.first().map(|&w| vm.format_word(w)).unwrap_or_default().into_bytes()
                };
                Ok(vm.alloc_str(hex_encode(&sha256(&data))))
            }
            "getRandomValues" => {
                fill_crypto_random_values(vm, args.first().copied().unwrap_or(JsWord::UNDEFINED))
            }
            "randomUUID" => Ok(vm.alloc_str(make_random_uuid())),
            _ => Err(JsTrap::TypeError(format!("unknown crypto.{name}"))),
        },
        HostBuiltin::Location => match name {
            "toString" => Ok(vm.alloc_str(vm.page_url.clone())),
            "assign" | "replace" | "reload" => Ok(JsWord::UNDEFINED),
            _ if is_object_proto_method(name) => {
                call_object_proto_method(vm, JsWord::from_host(host), name, args, doc)
            }
            _ => Err(JsTrap::TypeError(format!("unknown location.{name}"))),
        },
        HostBuiltin::Zero => match name {
            "parseHtml" => {
                let html = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                let parsed = parse_html_sanitized(&html);
                let obj = vm.alloc_obj(None)?;
                let text = parsed.text_content(0);
                let text_w = vm.alloc_str(text);
                vm.set_obj_prop_name(obj, "nodeCount", JsWord::from_int(parsed.nodes.len() as i32))?;
                vm.set_obj_prop_name(obj, "strippedTags", JsWord::from_int(parsed.stats.stripped_tags as i32))?;
                vm.set_obj_prop_name(obj, "strippedUrls", JsWord::from_int(parsed.stats.stripped_urls as i32))?;
                vm.set_obj_prop_name(obj, "text", text_w)?;
                Ok(obj)
            }
            "stealthClear" => Ok(JsWord::from_int(stealth_clear_vm(vm) as i32)),
            _ => Err(JsTrap::TypeError(format!("unknown Zero.{name}"))),
        },
        HostBuiltin::Promise => match name {
            "resolve" => {
                let arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                if arg.as_prom_id().is_some() {
                    Ok(arg)
                } else {
                    vm.make_resolved_promise(arg)
                }
            }
            "reject" => vm.make_rejected_promise(args.first().copied().unwrap_or(JsWord::UNDEFINED)),
            "all" => run_promise_combinator(vm, PromCombKind::All, args.first().copied().unwrap_or(JsWord::UNDEFINED), doc),
            "allSettled" => run_promise_combinator(vm, PromCombKind::AllSettled, args.first().copied().unwrap_or(JsWord::UNDEFINED), doc),
            "any" => run_promise_combinator(vm, PromCombKind::Any, args.first().copied().unwrap_or(JsWord::UNDEFINED), doc),
            "withResolvers" => {
                let pid = vm.make_pending_promise()?;
                let res_fn = vm.alloc_native(NativeFn::PromiseResolve(pid))?;
                let rej_fn = vm.alloc_native(NativeFn::PromiseReject(pid))?;
                let obj = vm.alloc_obj(None)?;
                vm.set_obj_prop_name(obj, "promise", JsWord::from_prom_id(pid))?;
                vm.set_obj_prop_name(obj, "resolve", res_fn)?;
                vm.set_obj_prop_name(obj, "reject", rej_fn)?;
                Ok(obj)
            }
            "race" => {
                let items = args
                    .first()
                    .and_then(|w| w.as_arr_id())
                    .and_then(|aid| vm.arrays.get(aid as usize).cloned())
                    .unwrap_or_default();
                let mut pending_pids = Vec::new();
                for w in items {
                    if let Some(pid) = w.as_prom_id() {
                        if let Some(p) = vm.promises.get(pid as usize) {
                            if p.settled {
                                let val = p.value;
                                return if p.rejected {
                                    vm.make_rejected_promise(val)
                                } else {
                                    vm.make_resolved_promise(val)
                                };
                            }
                            pending_pids.push(pid);
                        }
                    } else {
                        return vm.make_resolved_promise(w);
                    }
                }
                let race_pid = vm.make_pending_promise()?;
                for pid in pending_pids {
                    if let Some(p) = vm.promises.get_mut(pid as usize) {
                        p.handlers.push(PromHandler {
                            on_fulfilled: None,
                            on_rejected: None,
                            target_prom: race_pid,
                        });
                    }
                }
                Ok(JsWord::from_prom_id(race_pid))
            }
            _ => Err(JsTrap::TypeError(format!("unknown Promise.{name}"))),
        },
        HostBuiltin::Array => match name {
            "isArray" => Ok(JsWord::from_bool(args.first().and_then(|w| w.as_arr_id()).is_some())),
            "of" => vm.alloc_arr(args.to_vec()),
            "from" => {
                let src = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                if src.is_nullish() {
                    return Err(JsTrap::TypeError("Cannot convert undefined or null to object".to_string()));
                }
                let mut items = if let Some(sid) = src.as_set_id() {
                    coll_live_pairs(vm, false, sid).into_iter().map(|(x, _)| x).collect()
                } else if let Some(mid) = src.as_map_id() {
                    let mut out = Vec::new();
                    for (k, v) in coll_live_pairs(vm, true, mid) { out.push(vm.alloc_arr(vec![k, v])?); }
                    out
                } else if let Some(aid) = src.as_arr_id() {
                    vm.arrays.get(aid as usize).cloned().unwrap_or_default()
                } else if let Some(oid) = src.as_obj_id() {
                    if let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_TA_ARR).and_then(|w| w.as_arr_id()) {
                        vm.arrays.get(aid as usize).cloned().unwrap_or_default()
                    } else {
                        let sym_w = vm.get_symbol_static_prop("iterator")?.unwrap_or(JsWord::UNDEFINED);
                        let has_iter = vm.get_index_word(src, sym_w, false, doc.as_deref_mut())
                            .is_ok_and(|f| vm.is_callable_word(f));
                        if has_iter {
                            vm.collect_iterable_words(src, doc.as_deref_mut())?
                        } else {
                            let len_w = vm.get_prop_by_name_val(src, "length", doc.as_deref_mut())?;
                            let len = (vm.to_num(len_w).max(0.0) as usize).min(1_048_576);
                            let mut out = Vec::with_capacity(len);
                            for idx in 0..len {
                                out.push(vm.get_index_word(src, JsWord::from_int(idx as i32), false, doc.as_deref_mut())?);
                            }
                            out
                        }
                    }
                } else if let Some(str_id) = src.as_str_id() {
                    let s = vm.strings.get(str_id as usize).cloned().unwrap_or_default();
                    s.chars().map(|c| vm.alloc_str(c.to_string())).collect()
                } else if let Some(uid) = src.as_u8a_id() {
                    vm.u8arrays.get(uid as usize).map_or_else(Vec::new, |u| {
                        u.iter().map(|&b| JsWord::from_int(i32::from(b))).collect()
                    })
                } else {
                    Vec::new()
                };
                if let Some(&map_fn) = args.get(1) {
                    if map_fn != JsWord::UNDEFINED {
                        if !vm.is_callable_word(map_fn) {
                            return Err(JsTrap::TypeError("Array.from mapFn is not a function".to_string()));
                        }
                        let this_arg = args.get(2).copied().unwrap_or(JsWord::UNDEFINED);
                        for (idx, item) in items.iter_mut().enumerate() {
                            *item = vm.call_word(map_fn, this_arg, &[*item, JsWord::from_int(idx as i32)], doc.as_deref_mut())?;
                        }
                    }
                }
                vm.alloc_arr(items)
            }
            _ => Err(JsTrap::TypeError(format!("unknown Array.{name}"))),
        },
        HostBuiltin::Window => {
            let arg = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let root = doc.as_deref().map_or(0, |d| d.root);
            match name {
                "addEventListener" => {
                    let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                    register_listener(vm, root, &arg, handler, args.get(2).copied());
                    Ok(JsWord::UNDEFINED)
                }
                "removeEventListener" => {
                    let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                    remove_listener(vm, root, &arg, handler, args.get(2).copied());
                    Ok(JsWord::UNDEFINED)
                }
                "dispatchEvent" => {
                    let ev = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let ok = dispatch_dom_event(vm, root, JsWord::from_host(HostBuiltin::Window), ev, doc)?;
                    Ok(JsWord::from_bool(ok))
                }
                "matchMedia" => make_media_query_list(vm, args.first().copied()),
                "getComputedStyle" => {
                    let eid = args.first().and_then(|w| w.as_elem_id()).unwrap_or(0);
                    make_or_get_css_style(vm, eid, doc.as_deref())
                }
                "scrollTo" | "scroll" => {
                    let (nx, ny) = parse_scroll_args(
                        vm,
                        args,
                        vm.host_env.scroll_x,
                        vm.host_env.scroll_y,
                    );
                    vm.host_env.scroll_x = nx.max(0.0);
                    vm.host_env.scroll_y = ny.max(0.0);
                    Ok(JsWord::UNDEFINED)
                }
                "scrollBy" => {
                    let (dx, dy) = parse_scroll_args(vm, args, 0.0, 0.0);
                    vm.host_env.scroll_x = (vm.host_env.scroll_x + dx).max(0.0);
                    vm.host_env.scroll_y = (vm.host_env.scroll_y + dy).max(0.0);
                    Ok(JsWord::UNDEFINED)
                }
                "focus" | "blur" | "postMessage" => {
                    Ok(JsWord::UNDEFINED)
                }
                "getSelection" => Ok(JsWord::NULL),
                "requestIdleCallback" => dispatch_sys_call_pub(vm, KEY_RIC, args, doc),
                "cancelIdleCallback" => dispatch_sys_call_pub(vm, KEY_CANCEL_RAF, args, doc),
                "setInterval" => dispatch_sys_call_pub(vm, KEY_SET_INTERVAL, args, doc),
                "import" | "eval" | "Function" => Err(JsTrap::DynamicCodeForbidden),
                _ if is_object_proto_method(name) => {
                    call_object_proto_method(vm, JsWord::from_host(host), name, args, doc)
                }
                _ => Err(JsTrap::TypeError(format!("unknown window.{name}"))),
            }
        }
        HostBuiltin::Document => {
            if name == "createRange" {
                return crate::reg_intrinsics::reg_webapi::make_document_range(vm, doc);
            }
            if name == "elementFromPoint" {
                let hits = crate::webapi::webapi_doc::hit_test_elements_at_point(
                    vm, doc.as_deref(), None, args,
                );
                return Ok(hits.first().copied().unwrap_or(JsWord::NULL));
            }
            if name == "elementsFromPoint" {
                let hits = crate::webapi::webapi_doc::hit_test_elements_at_point(
                    vm, doc.as_deref(), None, args,
                );
                return vm.alloc_arr(hits);
            }
            if name == "getAnimations" {
                return vm.alloc_arr(Vec::new());
            }
            if name == "createTreeWalker" {
                return make_tree_walker(vm, args, doc.as_deref());
            }
            if name == "createEvent" {
                let ty = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                return make_created_event(vm, &ty);
            }
            if name == "createElementNS" {
                let qname = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
                let Some(d) = doc else {
                    let _ = validate_create_tag(&qname, true)?;
                    return Ok(JsWord::NULL);
                };
                return doc_create_and_upgrade_element(vm, d, &qname, true, false);
            }
            if is_object_proto_method(name) {
                return call_object_proto_method(vm, JsWord::from_host(host), name, args, doc);
            }
            let arg = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            match name {
                "addEventListener" => {
                    let root = doc.as_deref().map_or(0, |d| d.root);
                    let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                    register_listener(vm, root, &arg, handler, args.get(2).copied());
                    return Ok(JsWord::UNDEFINED);
                }
                "removeEventListener" => {
                    let root = doc.as_deref().map_or(0, |d| d.root);
                    let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                    remove_listener(vm, root, &arg, handler, args.get(2).copied());
                    return Ok(JsWord::UNDEFINED);
                }
                "dispatchEvent" => {
                    let root = doc.as_deref().map_or(0, |d| d.root);
                    let ev = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let ok = dispatch_dom_event(vm, root, JsWord::from_host(HostBuiltin::Document), ev, doc)?;
                    return Ok(JsWord::from_bool(ok));
                }
                _ => {}
            }
            let Some(d) = doc else {
                if name == "createElement" {
                    let _ = validate_create_tag(&arg, false)?;
                }
                return match name {
                    "hasFocus" => Ok(JsWord::TRUE),
                    "getSelection" => Ok(JsWord::NULL),
                    "getElementsByName" => vm.alloc_arr(Vec::new()),
                    "importNode" | "adoptNode" => Ok(args.first().copied().unwrap_or(JsWord::NULL)),
                    "write" | "writeln" => Ok(JsWord::UNDEFINED),
                    _ => Ok(JsWord::NULL),
                };
            };
            match name {
                "getElementById" | "querySelector" | "querySelectorAll" | "getElementsByTagName" | "getElementsByClassName" | "getElementsByName" => {
                    match name {
                        "getElementById" => Ok(d.get_element_by_id(&arg).map_or(JsWord::NULL, |id| JsWord::from_elem_id(id as u32))),
                        "querySelector" => Ok(d.query_selector(&arg).map_or(JsWord::NULL, |id| JsWord::from_elem_id(id as u32))),
                        "querySelectorAll" => elems_to_arr(vm, d.query_selector_all(&arg)),
                        "getElementsByTagName" => elems_to_arr(vm, d.get_elements_by_tag_name(&arg)),
                        "getElementsByClassName" => elems_to_arr(vm, d.get_elements_by_class_name(&arg)),
                        "getElementsByName" => elems_to_arr(vm, collect_elements_by_name(d, d.root, &arg)),
                        _ => unreachable!(),
                    }
                }
                "importNode" => {
                    let deep = args.get(1).is_some_and(|&w| vm.is_truthy(w));
                    if let Some(eid) = args.first().and_then(|&w| w.as_elem_id()) {
                        return crate::reg_intrinsics::reg_webapi::clone_node_and_upgrade(vm, d, eid as usize, deep);
                    }
                    Ok(args.first().copied().unwrap_or(JsWord::NULL))
                }
                "adoptNode" => Ok(args.first().copied().unwrap_or(JsWord::NULL)),
                "createElement" => doc_create_and_upgrade_element(vm, d, &arg, false, false),
                "createTextNode" => {
                    if d.nodes.len() >= MAX_DOM_NODES {
                        return Err(JsTrap::HeapLimitExceeded);
                    }
                    Ok(JsWord::from_elem_id(d.create_text(&arg) as u32))
                }
                "createDocumentFragment" => {
                    if d.nodes.len() >= MAX_DOM_NODES {
                        return Err(JsTrap::HeapLimitExceeded);
                    }
                    Ok(JsWord::from_elem_id(d.create_document_fragment() as u32))
                }
                "createComment" => {
                    if d.nodes.len() >= MAX_DOM_NODES {
                        return Err(JsTrap::HeapLimitExceeded);
                    }
                    Ok(JsWord::from_elem_id(d.create_comment(&arg) as u32))
                }
                "hasFocus" => Ok(JsWord::TRUE),
                "getSelection" => Ok(JsWord::NULL),
                "write" | "writeln" => Ok(JsWord::UNDEFINED),
                _ => Err(JsTrap::TypeError(format!("unknown document.{name}"))),
            }
        }
        _ if is_object_proto_method(name) => {
            call_object_proto_method(vm, JsWord::from_host(host), name, args, doc)
        }
        _ => Err(JsTrap::TypeError(format!("unknown host method {name}"))),
    }
}

fn is_elem_webapi_native_method(name: &str) -> bool {
    matches!(
        name,
        "getContext"
            | "animate"
            | "attachShadow"
            | "assignedNodes"
            | "assignedElements"
            | "getElementById"
            | "cloneNode"
            | "attachInternals"
            | "replaceChildren"
            | "appendChild"
            | "insertBefore"
            | "removeChild"
            | "replaceChild"
            | "remove"
            | "setText"
            | "setAttribute"
            | "setAttributeNS"
            | "getAttribute"
            | "getAttributeNS"
            | "hasAttribute"
            | "hasAttributeNS"
            | "removeAttribute"
            | "removeAttributeNS"
            | "toggleAttribute"
            | "toString"
            | "elementFromPoint"
            | "elementsFromPoint"
            | "getSelection"
            | "getAnimations"
    )
}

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
    if let Some((is_map, id)) = recv.as_map_id().map(|m| (true, m)).or_else(|| recv.as_set_id().map(|s| (false, s))) {
        let a0 = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        let a1 = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
        return match (is_map, name) {
            (true, "set") | (false, "add") => { ht_upsert(vm, is_map, id, a0, a1); Ok(recv) }
            (true, "get") => Ok(ht_lookup(vm, true, id, a0)
                .and_then(|(_, ei)| vm.maps.get(id as usize).and_then(|m| m.get(ei)).map(|(_, v)| *v))
                .unwrap_or(JsWord::UNDEFINED)),
            (_, "has") => Ok(JsWord::from_bool(ht_lookup(vm, is_map, id, a0).is_some())),
            (_, "delete") => Ok(JsWord::from_bool(ht_delete(vm, is_map, id, a0))),
            (_, "clear") => {
                if is_map { if let Some(m) = vm.maps.get_mut(id as usize) { m.clear(); } vm.map_ht.remove(&id); }
                else { if let Some(s) = vm.sets.get_mut(id as usize) { s.clear(); } vm.set_ht.remove(&id); }
                Ok(JsWord::UNDEFINED)
            }
            (_, "keys") => {
                let items: Vec<JsWord> = coll_live_pairs(vm, is_map, id).into_iter().map(|(k, _)| k).collect();
                alloc_builtin_iter(vm, items)
            }
            (_, "values") => {
                let items: Vec<JsWord> = coll_live_pairs(vm, is_map, id).into_iter().map(|(_, v)| v).collect();
                alloc_builtin_iter(vm, items)
            }
            (_, "entries") => {
                let mut out = Vec::new();
                for (k, v) in coll_live_pairs(vm, is_map, id) { out.push(vm.alloc_arr(vec![k, v])?); }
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
            _ => Err(JsTrap::TypeError(format!("unknown {}.{name}", if is_map { "Map" } else { "Set" }))),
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
            let r = if i < 0 { (len as isize).saturating_add(i) } else { i };
            if r < 0 { 0 } else if r as usize > len { len } else { r as usize }
        };
        return match name {
            "slice" => {
                let s = norm_u8_idx(args.first().copied().unwrap_or(JsWord::UNDEFINED), 0);
                let e = norm_u8_idx(args.get(1).copied().unwrap_or(JsWord::UNDEFINED), len);
                let out = if s < e {
                    vm.u8arrays.get(uid as usize).and_then(|u| u.get(s..e)).unwrap_or(&[]).to_vec()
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
                    if let Some(slice) = vm.u8arrays.get_mut(uid as usize).and_then(|u| u.get_mut(s..e)) {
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
                    let res = vm.call_word(cb, this_arg, &[bw, JsWord::from_int(i as i32), recv], doc.as_deref_mut())?;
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
                    return Err(JsTrap::TypeError("Reduce of empty Uint8Array with no initial value".to_string()));
                };
                for (i, &b) in bytes.iter().enumerate().skip(start) {
                    acc = vm.call_word(cb, JsWord::UNDEFINED, &[acc, JsWord::from_int(i32::from(b)), JsWord::from_int(i as i32), recv], doc.as_deref_mut())?;
                }
                Ok(acc)
            }
            "set" => {
                let off = args.get(1).map_or(0usize, |&w| vm.to_num(w).max(0.0) as usize);
                let src: Vec<u8> = if let Some(suid) = args.first().and_then(|w| w.as_u8a_id()) {
                    vm.u8arrays.get(suid as usize).cloned().unwrap_or_default()
                } else if let Some(aid) = args.first().and_then(|w| w.as_arr_id()) {
                    vm.arrays
                        .get(aid as usize)
                        .map(|a| a.iter().map(|&w| (vm.to_num(w) as i32 & 0xFF) as u8).collect())
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                if let Some(dst) = vm.u8arrays.get_mut(uid as usize) {
                    let end = off.saturating_add(src.len()).min(dst.len());
                    if off < end {
                        if let (Some(d), Some(s)) = (dst.get_mut(off..end), src.get(..end - off)) {
                            d.copy_from_slice(s);
                        }
                    }
                }
                Ok(JsWord::UNDEFINED)
            }
            "indexOf" | "includes" => {
                let needle = args.first().map_or(0, |&w| (vm.to_num(w) as i32 & 0xFF) as u8);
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
                let sep = args.first().filter(|&&w| w != JsWord::UNDEFINED).map_or_else(|| ",".to_string(), |&w| vm.format_word(w));
                let joined = vm
                    .u8arrays
                    .get(uid as usize)
                    .map(|u| u.iter().map(|b| b.to_string()).collect::<Vec<_>>().join(&sep))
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
            let settled = vm.promises.get(pid as usize).and_then(|p| p.settled.then_some((p.rejected, p.value)));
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
        ) && (vm.get_obj_prop_by_name(oid, crate::constants::webapi::KEY_DATE_MS).is_some()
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
                let digits = if d.is_finite() && d >= 0.0 { d.trunc() as usize } else { 0 };
                if digits > 100 {
                    return Err(JsTrap::TypeError("toFixed() digits argument out of range".to_string()));
                }
                let out = if !n.is_finite() {
                    if n.is_nan() { "NaN".to_string() } else if n.is_sign_negative() { "-Infinity".to_string() } else { "Infinity".to_string() }
                } else {
                    let v = if n == 0.0 { 0.0 } else { n };
                    format!("{v:.digits$}")
                };
                Ok(vm.alloc_str(out))
            }
            "toString" => {
                let radix = args.first().copied().filter(|&w| w != JsWord::UNDEFINED).map_or(10, |w| vm.to_num(w) as i32);
                if radix == 10 {
                    return Ok(vm.alloc_str(vm.format_word(recv)));
                }
                if !(2..=36).contains(&radix) {
                    return Err(JsTrap::TypeError("toString() radix must be between 2 and 36".to_string()));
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
                if neg { buf.push('-'); }
                buf.reverse();
                Ok(vm.alloc_str(buf.into_iter().collect()))
            }
            "toPrecision" => {
                let prec = args.first().copied().filter(|&w| w != JsWord::UNDEFINED).map(|w| vm.to_num(w).max(1.0) as usize);
                let out = match prec {
                    None => vm.format_word(recv),
                    Some(_) if !n.is_finite() => vm.format_word(recv),
                    Some(p) => format!("{:.*}", p.min(21).saturating_sub(1), n),
                };
                Ok(vm.alloc_str(out))
            }
            "toExponential" => {
                let d = args.first().copied().filter(|&w| w != JsWord::UNDEFINED).map_or(0usize, |w| vm.to_num(w).max(0.0).min(20.0) as usize);
                let out = if !n.is_finite() { vm.format_word(recv) } else { format!("{n:.d$e}") };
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
                let radix = args.first().copied().filter(|&w| w != JsWord::UNDEFINED).map_or(10, |w| vm.to_num(w) as i32);
                if !(2..=36).contains(&radix) {
                    return Err(JsTrap::TypeError("toString() radix must be between 2 and 36".to_string()));
                }
                Ok(vm.alloc_str(format_i128_radix(v, radix as u32)))
            }
            "valueOf" => Ok(recv),
            "toLocaleString" => Ok(vm.alloc_str(v.to_string())),
            _ if is_object_proto_method(name) => call_object_proto_method(vm, recv, name, args, doc),
            _ => Err(JsTrap::TypeError(format!("unknown BigInt.{name}"))),
        };
    }
    if recv.is_bool() {
        return match name {
            "toString" => Ok(vm.alloc_str(if recv == JsWord::TRUE { "true" } else { "false" }.to_string())),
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
        if let Some(d) = doc {
            if let Some(res) = crate::webapi::webapi_elem::elem_dispatch_attr_method(
                vm, d, eid, name, args,
            )? {
                return Ok(res);
            }
            let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            return match name {
                "setText" => Ok(JsWord::from_bool(d.set_text_content(eid as usize, &a0))),
                "getText" => Ok(vm.alloc_str(
                    d.comment_data(eid as usize)
                        .map_or_else(|| d.text_content(eid as usize), str::to_string),
                )),
                "appendData" | "deleteData" | "insertData" | "replaceData" | "substringData" => {
                    let cur = if let Some(c) = d.comment_data(eid as usize) {
                        c.to_string()
                    } else if matches!(
                        d.node(eid as usize).map(|n| &n.kind),
                        Some(crate::html_dom::NodeKind::Text(_))
                    ) {
                        d.text_content(eid as usize)
                    } else {
                        return Err(JsTrap::TypeError(format!("unknown Element.{name}")));
                    };
                    let (new_s, ret_s) = apply_char_data_method(vm, &cur, name, args)?;
                    if let Some(s) = new_s {
                        let _ = d.set_text_content(eid as usize, &s);
                    }
                    Ok(ret_s.map_or(JsWord::UNDEFINED, |s| vm.alloc_str(s)))
                }
                "setValue" => Ok(JsWord::from_bool(d.set_value(eid as usize, &a0))),
                "getValue" => Ok(vm.alloc_str(d.get_value(eid as usize).unwrap_or("").to_string())),
                "setStyle" => Ok(JsWord::from_bool(d.set_attr(eid as usize, "style", &a0))),
                "getAttributeNames" => {
                    let names: Vec<JsWord> = d
                        .element(eid as usize)
                        .map_or_else(Vec::new, |e| e.attrs.iter().map(|a| vm.alloc_str(a.name.clone())).collect());
                    vm.alloc_arr(names)
                }
                "hasAttributes" => {
                    Ok(JsWord::from_bool(d.element(eid as usize).is_some_and(|e| !e.attrs.is_empty())))
                }
                "isSameNode" | "isEqualNode" => Ok(JsWord::from_bool(args.first().copied() == Some(recv))),
                "hasChildNodes" => Ok(JsWord::from_bool(d.node(eid as usize).is_some_and(|n| !n.children.is_empty()))),
                "getRootNode" => Ok(doc_root_node(d, eid as usize)),
                "append" | "prepend" => {
                    elem_append_prepend(vm, d, eid as usize, args, name == "prepend");
                    if !d.custom_elements.is_empty() {
                        let _ = crate::reg_intrinsics::reg_webapi::flush_ce_reactions(vm, d)?;
                    }
                    Ok(JsWord::UNDEFINED)
                }
                "before" | "after" | "replaceWith" => {
                    elem_sibling_mutate(vm, d, eid as usize, args, name);
                    if !d.custom_elements.is_empty() {
                        let _ = crate::reg_intrinsics::reg_webapi::flush_ce_reactions(vm, d)?;
                    }
                    Ok(JsWord::UNDEFINED)
                }
                "insertAdjacentHTML" | "insertAdjacentText" => Ok(JsWord::UNDEFINED),
                "insertAdjacentElement" => Ok(args.get(1).copied().unwrap_or(JsWord::NULL)),
                "getClientRects" => vm.alloc_arr(Vec::new()),
                "remove" => {
                    if let Some(pid) = d.node(eid as usize).and_then(|n| n.parent) { let _ = d.remove_child(pid, eid as usize); }
                    Ok(JsWord::UNDEFINED)
                }
                "removeChild" => {
                    let cid = args.first().and_then(|w| w.as_elem_id())
                        .ok_or_else(|| JsTrap::TypeError("removeChild requires Element".to_string()))? as usize;
                    let _ = d.remove_child(eid as usize, cid)?;
                    Ok(JsWord::from_elem_id(cid as u32))
                }
                "insertBefore" => {
                    let new_id = args.first().and_then(|w| w.as_elem_id())
                        .ok_or_else(|| JsTrap::TypeError("insertBefore requires Element".to_string()))? as usize;
                    let ref_id = args.get(1).and_then(|w| w.as_elem_id()).map(|x| x as usize);
                    let _ = d.insert_before(eid as usize, new_id, ref_id)?;
                    Ok(JsWord::from_elem_id(new_id as u32))
                }
                "replaceChild" => {
                    let new_id = args.first().and_then(|w| w.as_elem_id())
                        .ok_or_else(|| JsTrap::TypeError("replaceChild requires Element".to_string()))? as usize;
                    let old_id = args.get(1).and_then(|w| w.as_elem_id())
                        .ok_or_else(|| JsTrap::TypeError("replaceChild requires old Element".to_string()))? as usize;
                    let _ = d.replace_child(eid as usize, new_id, old_id)?;
                    Ok(JsWord::from_elem_id(old_id as u32))
                }
                "cloneNode" => {
                    let deep = args.first().is_some_and(|&w| vm.is_truthy(w));
                    crate::reg_intrinsics::reg_webapi::clone_node_and_upgrade(vm, d, eid as usize, deep)
                }
                "contains" => {
                    let Some(target) = args.first().and_then(|w| w.as_elem_id()).map(|x| x as usize) else {
                        return Ok(JsWord::FALSE);
                    };
                    let mut cur = Some(target);
                    let mut hops: usize = 0;
                    while let Some(nid) = cur {
                        if nid == eid as usize {
                            return Ok(JsWord::TRUE);
                        }
                        hops = hops.saturating_add(1);
                        if hops >= 512 { break; }
                        cur = d.node(nid).and_then(|n| n.parent);
                    }
                    Ok(JsWord::FALSE)
                }
                "matches" | "closest" | "querySelector" | "querySelectorAll" | "getElementsByTagName" | "getElementsByClassName" => {
                    match name {
                        "matches" => {
                            let parent = d.node(eid as usize).and_then(|n| n.parent).unwrap_or(d.root);
                            Ok(JsWord::from_bool(d.query_selector_all_in(parent, &a0).contains(&(eid as usize))))
                        }
                        "closest" => {
                            let mut cur = Some(eid as usize);
                            let mut hops: usize = 0;
                            let mut found = JsWord::NULL;
                            while let Some(nid) = cur {
                                let parent = d.node(nid).and_then(|n| n.parent).unwrap_or(d.root);
                                if d.query_selector_all_in(parent, &a0).contains(&nid) {
                                    found = JsWord::from_elem_id(nid as u32);
                                    break;
                                }
                                hops = hops.saturating_add(1);
                                if hops >= 512 { break; }
                                cur = d.node(nid).and_then(|n| n.parent);
                            }
                            Ok(found)
                        }
                        "querySelector" => Ok(d.query_selector_in(eid as usize, &a0).map_or(JsWord::NULL, |id| JsWord::from_elem_id(id as u32))),
                        "querySelectorAll" => elems_to_arr(vm, d.query_selector_all_in(eid as usize, &a0)),
                        "getElementsByTagName" => elems_to_arr(vm, d.get_elements_by_tag_name_in(eid as usize, &a0)),
                        "getElementsByClassName" => elems_to_arr(vm, d.get_elements_by_class_name_in(eid as usize, &a0)),
                        _ => unreachable!(),
                    }
                }
                "load" | "pause" | "focus" | "blur" | "scrollIntoView" | "scrollTo" | "scroll" => {
                    Ok(JsWord::UNDEFINED)
                }
                "click" => {
                    let ev = crate::reg_intrinsics::reg_webapi::make_created_event(
                        vm,
                        "MouseEvent",
                    )?;
                    let ty = vm.alloc_str("click".to_string());
                    vm.set_obj_prop_name(ev, "type", ty)?;
                    vm.set_obj_prop_name(ev, "bubbles", JsWord::TRUE)?;
                    vm.set_obj_prop_name(ev, "cancelable", JsWord::TRUE)?;
                    let _ = dispatch_dom_event(
                        vm,
                        eid as usize,
                        JsWord::from_elem_id(eid),
                        ev,
                        Some(d),
                    )?;
                    Ok(JsWord::UNDEFINED)
                }
                "play" => vm.make_resolved_promise(JsWord::UNDEFINED),
                "getBoundingClientRect" => {
                    let (x, y, w, h) = vm.elem_layout_rect(d, eid as usize);
                    let r = vm.alloc_obj(None)?;
                    let right = x.saturating_add(w);
                    let bottom = y.saturating_add(h);
                    for (k, v) in [
                        ("top", y),
                        ("left", x),
                        ("right", right),
                        ("bottom", bottom),
                        ("width", w),
                        ("height", h),
                        ("x", x),
                        ("y", y),
                    ] {
                        vm.set_obj_prop_name(r, k, JsWord::from_int(v as i32))?;
                    }
                    Ok(r)
                }
                "canPlayType" => {
                    let r = vm.host_env.decoder_caps.can_play_type(&a0);
                    Ok(vm.alloc_str(r.to_string()))
                }
                "appendChild" => {
                    let cid = args
                        .first()
                        .and_then(|w| w.as_elem_id())
                        .ok_or_else(|| JsTrap::TypeError("appendChild requires Element".to_string()))?
                        as usize;
                    let mut cur = Some(eid as usize);
                    let mut hops: usize = 0;
                    while let Some(nid) = cur {
                        if nid == cid {
                            return Err(JsTrap::TypeError("appendChild cycle detected".to_string()));
                        }
                        hops = hops.saturating_add(1);
                        if hops >= 512 {
                            return Err(JsTrap::TypeError("appendChild ancestor depth exceeded".to_string()));
                        }
                        cur = d.node(nid).and_then(|n| n.parent);
                    }
                    if !d.append_child(eid as usize, cid) {
                        return Err(JsTrap::TypeError("appendChild failed".to_string()));
                    }
                    Ok(JsWord::from_elem_id(cid as u32))
                }
                "addEventListener" => {
                    let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                    register_listener(vm, eid as usize, &a0, handler, args.get(2).copied());
                    Ok(JsWord::UNDEFINED)
                }
                "removeEventListener" => {
                    let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                    remove_listener(vm, eid as usize, &a0, handler, args.get(2).copied());
                    Ok(JsWord::UNDEFINED)
                }
                "dispatchEvent" => {
                    let ev = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let ok = dispatch_dom_event(vm, eid as usize, recv, ev, Some(d))?;
                    Ok(JsWord::from_bool(ok))
                }
                _ => Err(JsTrap::TypeError(format!("unknown Element.{name}"))),
            };
        }
    }
    if name == "return" && recv.as_obj_id().is_some() {
        vm.set_obj_prop_name(recv, KEY_ITER_DONE, JsWord::TRUE)?;
        let res = vm.alloc_obj(None)?;
        vm.set_obj_prop_name(res, "value", args.first().copied().unwrap_or(JsWord::UNDEFINED))?;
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
    Err(JsTrap::TypeError(format!("unknown method {name} on {short}")))
}

pub(crate) const KEY_EV_PATH: &str = "\x01ev_path";

fn parse_listener_opts(vm: &RegVm, opts: Option<JsWord>) -> (bool, bool) {
    let Some(w) = opts else {
        return (false, false);
    };
    if let Some(oid) = w.as_obj_id() {
        let capture = vm
            .get_obj_prop_by_name(oid, "capture")
            .is_some_and(|v| vm.is_truthy(v));
        let once = vm
            .get_obj_prop_by_name(oid, "once")
            .is_some_and(|v| vm.is_truthy(v));
        (capture, once)
    } else {
        (vm.is_truthy(w), false)
    }
}

fn register_listener(
    vm: &mut RegVm,
    node_id: usize,
    event: &str,
    handler: JsWord,
    opts: Option<JsWord>,
) {
    let ev = event.trim().to_ascii_lowercase();
    if ev.is_empty() {
        return;
    }
    let resolved = if handler.as_func_id().is_some()
        || handler.as_nat_id().is_some()
        || handler.as_obj_id().is_some()
    {
        Some(handler)
    } else if let Some(sid) = handler.as_str_id() {
        let name = vm.strings.get(sid as usize).cloned().unwrap_or_default();
        let sym = vm.syms.intern(&name);
        vm.globals
            .get(&sym)
            .copied()
            .filter(|w| w.as_func_id().is_some() || w.as_nat_id().is_some())
    } else {
        None
    };
    let Some(fn_word) = resolved else {
        return;
    };
    let (capture, once) = parse_listener_opts(vm, opts);
    if !vm.listeners.iter().any(|b| {
        b.node_id == node_id && b.event == ev && b.handler == fn_word && b.capture == capture
    }) {
        vm.listeners.push(RegEventBinding {
            node_id,
            event: ev,
            handler: fn_word,
            capture,
            once,
        });
    }
}

fn remove_listener(
    vm: &mut RegVm,
    node_id: usize,
    event: &str,
    handler: JsWord,
    opts: Option<JsWord>,
) {
    let ev = event.trim().to_ascii_lowercase();
    let (capture, _) = parse_listener_opts(vm, opts);
    vm.listeners.retain(|b| {
        !(b.node_id == node_id && b.event == ev && b.handler == handler && b.capture == capture)
    });
}

pub(crate) fn build_dom_event_path(
    doc: Option<&Document>,
    node_id: NodeId,
    composed: bool,
) -> Vec<(NodeId, NodeId)> {
    let Some(d) = doc else {
        return vec![(node_id, node_id)];
    };
    let mut path = Vec::new();
    let mut cur = Some(node_id);
    let mut retarget = node_id;
    let mut hops: usize = 0;
    while let Some(nid) = cur {
        if hops >= 512 || path.iter().any(|&(seen, _)| seen == nid) {
            break;
        }
        let Some(node) = d.node(nid) else {
            break;
        };
        path.push((nid, retarget));
        hops = hops.saturating_add(1);
        if let Some(parent) = node.parent {
            cur = Some(parent);
        } else if d.is_shadow_root(nid) {
            if composed {
                if let Some(host) = crate::html_dom::dom_shadow::shadow_host_of_node(d, nid) {
                    retarget = host;
                    cur = Some(host);
                } else {
                    cur = None;
                }
            } else {
                cur = None;
            }
        } else {
            cur = None;
        }
    }
    if path.is_empty() {
        path.push((node_id, node_id));
    }
    path
}

fn is_ev_prop_truthy(vm: &RegVm, ev: JsWord, prop: &str) -> bool {
    ev.as_obj_id()
        .and_then(|oid| vm.get_obj_prop_by_name(oid, prop))
        .is_some_and(|w| vm.is_truthy(w))
}

fn hop_event_word(nid: NodeId, target_id: NodeId, root_id: NodeId, target_w: JsWord) -> JsWord {
    if nid == target_id {
        target_w
    } else if nid == root_id {
        JsWord::from_host(HostBuiltin::Document)
    } else {
        JsWord::from_elem_id(nid as u32)
    }
}

fn invoke_event_hop(
    vm: &mut RegVm,
    hop_id: NodeId,
    target_id: NodeId,
    retarget_id: NodeId,
    root_id: NodeId,
    target_w: JsWord,
    ev: JsWord,
    ev_lower: &str,
    phase: i32,
    want_capture: Option<bool>,
    mut doc: Option<&mut Document>,
) -> Result<bool, JsTrap> {
    if ev.as_obj_id().is_some() {
        let hop_target = hop_event_word(retarget_id, target_id, root_id, target_w);
        let hop_current = hop_event_word(hop_id, target_id, root_id, target_w);
        let _ = vm.set_obj_prop_name(ev, "target", hop_target);
        let _ = vm.set_obj_prop_name(ev, "currentTarget", hop_current);
        let _ = vm.set_obj_prop_name(ev, "eventPhase", JsWord::from_int(phase));
    }
    let hop_current = hop_event_word(hop_id, target_id, root_id, target_w);
    let bindings: Vec<(JsWord, bool, bool)> = vm
        .listeners
        .iter()
        .filter(|b| {
            b.node_id == hop_id
                && b.event == ev_lower
                && want_capture.is_none_or(|c| b.capture == c)
        })
        .map(|b| (b.handler, b.capture, b.once))
        .collect();
    for (h, cap, once) in bindings {
        if is_ev_prop_truthy(vm, ev, KEY_EV_IMM_STOP) {
            return Ok(false);
        }
        if once {
            if let Some(pos) = vm.listeners.iter().position(|b| {
                b.node_id == hop_id && b.event == ev_lower && b.handler == h && b.capture == cap
            }) {
                vm.listeners.remove(pos);
            }
        }
        if h.as_obj_id().is_some() {
            let m = vm.get_prop_by_name_val(h, "handleEvent", doc.as_deref_mut())?;
            if m != JsWord::UNDEFINED {
                let _ = vm.call_word(m, h, &[ev], doc.as_deref_mut())?;
            }
        } else {
            let _ = vm.call_word(h, hop_current, &[ev], doc.as_deref_mut())?;
        }
        if is_ev_prop_truthy(vm, ev, KEY_EV_IMM_STOP) {
            return Ok(false);
        }
    }
    Ok(!is_ev_prop_truthy(vm, ev, "cancelBubble"))
}

fn dispatch_dom_event(
    vm: &mut RegVm,
    node_id: usize,
    target: JsWord,
    ev: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<bool, JsTrap> {
    let (ev_type, bubbles, composed) = if let Some(oid) = ev.as_obj_id() {
        let ty = vm
            .get_obj_prop_by_name(oid, "type")
            .map(|w| vm.format_word(w))
            .unwrap_or_default();
        let b = vm
            .get_obj_prop_by_name(oid, "bubbles")
            .is_some_and(|w| vm.is_truthy(w));
        let c = vm
            .get_obj_prop_by_name(oid, "composed")
            .is_some_and(|w| vm.is_truthy(w));
        (ty, b, c)
    } else {
        (vm.format_word(ev), false, false)
    };
    let ev_lower = ev_type.trim().to_ascii_lowercase();
    let root_id = doc.as_deref().map_or(0, |d| d.root);
    let path = build_dom_event_path(doc.as_deref(), node_id, composed);
    if ev.as_obj_id().is_some() {
        let path_words: Vec<JsWord> = path
            .iter()
            .map(|&(nid, _)| hop_event_word(nid, node_id, root_id, target))
            .collect();
        if let Ok(pw) = vm.alloc_arr(path_words) {
            let _ = vm.set_obj_prop_name(ev, KEY_EV_PATH, pw);
        }
    }
    let mut run = || -> Result<(), JsTrap> {
        let mut keep_going = !is_ev_prop_truthy(vm, ev, "cancelBubble")
            && !is_ev_prop_truthy(vm, ev, KEY_EV_IMM_STOP);
        for &(hop_id, retarget_id) in path.iter().skip(1).rev() {
            if !keep_going {
                break;
            }
            keep_going = invoke_event_hop(
                vm,
                hop_id,
                node_id,
                retarget_id,
                root_id,
                target,
                ev,
                &ev_lower,
                1,
                Some(true),
                doc.as_deref_mut(),
            )?;
        }
        if keep_going {
            let (t_id, t_retarget) = path[0];
            keep_going = invoke_event_hop(
                vm,
                t_id,
                node_id,
                t_retarget,
                root_id,
                target,
                ev,
                &ev_lower,
                2,
                None,
                doc.as_deref_mut(),
            )?;
        }
        if bubbles && keep_going {
            for &(hop_id, retarget_id) in path.iter().skip(1) {
                if !keep_going {
                    break;
                }
                keep_going = invoke_event_hop(
                    vm,
                    hop_id,
                    node_id,
                    retarget_id,
                    root_id,
                    target,
                    ev,
                    &ev_lower,
                    3,
                    Some(false),
                    doc.as_deref_mut(),
                )?;
            }
        }
        Ok(())
    };
    let res = run();
    if ev.as_obj_id().is_some() {
        let _ = vm.set_obj_prop_name(ev, "currentTarget", JsWord::NULL);
        let _ = vm.set_obj_prop_name(ev, "eventPhase", JsWord::from_int(0));
        if let Ok(empty_path) = vm.alloc_arr(Vec::new()) {
            let _ = vm.set_obj_prop_name(ev, KEY_EV_PATH, empty_path);
        }
    }
    res?;
    Ok(!is_ev_prop_truthy(vm, ev, "defaultPrevented"))
}

pub(crate) fn check_url_hygiene(url: &str) -> Result<String, JsTrap> {
    let trimmed = url.trim();
    if trimmed.contains("tok_") || trimmed.to_ascii_lowercase().contains("tok_") {
        return Err(JsTrap::EgressBlocked(format!("secret_prefix:{trimmed}")));
    }
    if crate::zero_js_dom::url_has_path_smuggling(trimmed) {
        return Err(JsTrap::EgressBlocked(format!("path_smuggling:{trimmed}")));
    }
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err(JsTrap::EgressBlocked(format!("scheme_denied:{trimmed}")));
    }
    let clean = crate::webapi::webapi_url::canonicalize_http_url(trimmed)
        .unwrap_or_else(|| trimmed.to_string());
    Ok(clean)
}

pub(crate) fn url_origin(url: &str) -> Option<&str> {
    let trimmed = url.trim();
    let scheme_pos = trimmed.find("://")?;
    let after = trimmed.get(scheme_pos.saturating_add(3)..)?;
    let auth_len = after.find(['/', '?', '#']).unwrap_or(after.len());
    trimmed.get(..scheme_pos.saturating_add(3).saturating_add(auth_len))
}

pub(crate) fn resolve_page_url(base: &str, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return base.to_string();
    }
    if trimmed.starts_with("http://")
        || trimmed.starts_with("https://")
        || trimmed.starts_with("javascript:")
        || trimmed.starts_with("vbscript:")
        || trimmed.starts_with("data:")
        || trimmed.starts_with("file:")
        || trimmed.starts_with("about:")
    {
        return trimmed.to_string();
    }
    if let Some(rest) = trimmed.strip_prefix("//") {
        let scheme = if base.trim().starts_with("http://") { "http:" } else { "https:" };
        return format!("{scheme}//{rest}");
    }
    let Some(origin) = url_origin(base) else {
        return trimmed.to_string();
    };
    if trimmed.starts_with('/') {
        return format!("{origin}{trimmed}");
    }
    let base_rest = base.trim().get(origin.len()..).unwrap_or("/");
    let path_only = base_rest.split(['?', '#']).next().unwrap_or("/");
    let dir = match path_only.rfind('/') {
        Some(pos) => path_only.get(..=pos).unwrap_or("/"),
        None => "/",
    };
    format!("{origin}{dir}{trimmed}")
}

pub(crate) fn eval_reg_fetch(vm: &mut RegVm, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let url = match args.first().copied() {
        Some(w) => vm.to_string_word(w, None)?,
        None => String::new(),
    };
    vm.egress_attempts.push(url.clone());
    let clean = check_egress_url(&url, &vm.policy.net)?;
    let body = vm.fixtures.get(&clean).cloned().unwrap_or_else(|| "OK".to_string());
    Ok(vm.alloc_str(body))
}

pub(crate) fn eval_reg_fetch_async(
    vm: &mut RegVm,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let has_init_sig = args
        .get(1)
        .and_then(|w| w.as_obj_id())
        .and_then(|o| vm.get_obj_prop_by_name(o, "signal"))
        .is_some_and(|w| !w.is_nullish());
    let sig_holder = if has_init_sig { args.get(1).copied() } else { args.first().copied() };
    if let Some(reason) = check_fetch_signal_aborted(vm, sig_holder) {
        let rej = if reason == JsWord::UNDEFINED {
            vm.alloc_str("AbortError".to_string())
        } else {
            reason
        };
        return vm.make_rejected_promise(rej);
    }
    let raw = match args.first().copied() {
        Some(w) => match crate::reg_intrinsics::reg_webapi::extract_fetch_request_url(vm, w, doc.as_deref_mut())? {
            Some(u) => u,
            None => vm.to_string_word(w, doc.as_deref_mut())?,
        },
        None => String::new(),
    };
    if let Some(prom) = crate::reg_intrinsics::reg_webapi::try_eval_data_url_fetch(vm, &raw)? {
        return Ok(prom);
    }
    let clean = match crate::browser::canonical_url::CanonicalHttpUrl::resolve(&vm.page_url, &raw) {
        Ok(u) => {
            let s = u.into_string();
            vm.egress_attempts.push(s.clone());
            s
        }
        Err(trap) => {
            vm.egress_attempts.push(resolve_page_url(&vm.page_url, &raw));
            return Err(trap);
        }
    };
    let is_same_origin_fixture = (vm.fixtures.contains_key(&clean) || vm.fixtures.contains_key(&raw))
        && url_origin(&vm.page_url).is_some_and(|orig| url_origin(&clean) == Some(orig));
    if !vm.policy.net.allowed_hosts.is_empty()
        || (vm.fetch_hook.is_none()
            && !crate::reg_intrinsics::reg_webapi::is_async_fetch_mode(vm)
            && !is_same_origin_fixture)
    {
        let _ = check_egress_url(&clean, &vm.policy.net)?;
    }
    let body = if let Some(fix) = vm.fixtures.get(&clean).or_else(|| vm.fixtures.get(&raw)).cloned() {
        fix
    } else if let Some(hook) = vm.fetch_hook.clone() {
        match (hook.0)(&clean) {
            Ok(b) => b,
            Err(err) => {
                let err_w = vm.alloc_str(err);
                return vm.make_rejected_promise(err_w);
            }
        }
    } else if crate::reg_intrinsics::reg_webapi::is_async_fetch_mode(vm) {
        return crate::reg_intrinsics::reg_webapi::queue_async_fetch_promise(
            vm,
            &clean,
            args.first().copied(),
            args.get(1).copied(),
            doc,
        );
    } else {
        let ew = vm.alloc_str("TypeError: Failed to fetch".to_string());
        return vm.make_rejected_promise(ew);
    };
    let ct = if body.trim_start().starts_with('{') || body.trim_start().starts_with('[') {
        "application/json"
    } else {
        "text/plain;charset=UTF-8"
    };
    let headers_w = make_headers_obj(vm, &[("content-type", ct)])?;
    let body_word = vm.alloc_str(body);
    let body_sid = body_word.as_str_id().unwrap_or(0);
    let text_fn = vm.alloc_native(NativeFn::RespText(body_sid))?;
    let json_fn = vm.alloc_native(NativeFn::RespJson(body_sid))?;
    let url_w = vm.alloc_str(clean);
    let resp = vm.alloc_obj(None)?;
    vm.set_obj_prop_name(resp, "ok", JsWord::TRUE)?;
    vm.set_obj_prop_name(resp, "status", JsWord::from_int(200))?;
    vm.set_obj_prop_name(resp, "url", url_w)?;
    vm.set_obj_prop_name(resp, "headers", headers_w)?;
    vm.set_obj_prop_name(resp, "text", text_fn)?;
    vm.set_obj_prop_name(resp, "json", json_fn)?;
    vm.make_resolved_promise(resp)
}

fn to_i32_js(x: f64) -> i32 {
    if !x.is_finite() || x == 0.0 {
        0
    } else {
        (x.trunc().rem_euclid(4_294_967_296.0) as u32) as i32
    }
}

fn run_promise_combinator(
    vm: &mut RegVm,
    kind: PromCombKind,
    iterable: JsWord,
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let items = vm.collect_iterable_words(iterable, doc)?;
    if items.is_empty() {
        return match kind {
            PromCombKind::All | PromCombKind::AllSettled => {
                let arr = vm.alloc_arr(Vec::new())?;
                vm.make_resolved_promise(arr)
            }
            PromCombKind::Any => {
                let msg = vm.alloc_str("All promises were rejected".to_string());
                let agg = vm.alloc_error_obj("AggregateError", &[msg])?;
                let arr = vm.alloc_arr(Vec::new())?;
                vm.set_obj_prop_name(agg, "errors", arr)?;
                vm.make_rejected_promise(agg)
            }
        };
    }
    let n = items.len();
    let target_pid = vm.make_pending_promise()?;
    let comb_id = vm.prom_combinators.len() as u32;
    vm.prom_combinators.push(PromCombinator {
        kind,
        target_pid,
        remaining: n,
        settled_out: false,
        results: vec![JsWord::UNDEFINED; n],
    });
    for (idx, item) in items.into_iter().enumerate() {
        let on_ful = vm.alloc_native(NativeFn::PromCombStep { comb_id, idx, is_reject: false })?;
        let on_rej = vm.alloc_native(NativeFn::PromCombStep { comb_id, idx, is_reject: true })?;
        if let Some(pid) = item.as_prom_id() {
            let settled = vm
                .promises
                .get(pid as usize)
                .and_then(|p| p.settled.then_some((p.rejected, p.value)));
            if let Some((rejected, value)) = settled {
                let cb = if rejected { on_rej } else { on_ful };
                vm.microtasks.push_back(Microtask {
                    cb: Some(cb),
                    arg: value,
                    is_reject: rejected,
                    target_prom: None,
                });
            } else if let Some(p) = vm.promises.get_mut(pid as usize) {
                p.handlers.push(PromHandler {
                    on_fulfilled: Some(on_ful),
                    on_rejected: Some(on_rej),
                    target_prom: u32::MAX,
                });
            }
        } else {
            vm.microtasks.push_back(Microtask {
                cb: Some(on_ful),
                arg: item,
                is_reject: false,
                target_prom: None,
            });
        }
    }
    Ok(JsWord::from_prom_id(target_pid))
}

fn eval_math(vm: &mut RegVm, name: &str, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let a0 = args.first().map_or(f64::NAN, |&w| vm.to_num(w));
    let a1 = args.get(1).map_or(f64::NAN, |&w| vm.to_num(w));
    let out = match name {
        "abs" => a0.abs(),
        "floor" => a0.floor(),
        "ceil" => a0.ceil(),
        "round" => a0.round(),
        "sqrt" => a0.sqrt(),
        "cbrt" => a0.cbrt(),
        "sin" => a0.sin(),
        "cos" => a0.cos(),
        "tan" => a0.tan(),
        "asin" => a0.asin(),
        "acos" => a0.acos(),
        "atan" => a0.atan(),
        "atan2" => a0.atan2(a1),
        "exp" => a0.exp(),
        "log" => a0.ln(),
        "log2" => a0.log2(),
        "log10" => a0.log10(),
        "trunc" => a0.trunc(),
        "sign" => if a0 == 0.0 || a0.is_nan() { a0 } else { a0.signum() },
        "pow" => a0.powf(a1),
        "hypot" => args
            .iter()
            .fold(0.0_f64, |acc, &w| {
                let v = vm.to_num(w);
                acc + v * v
            })
            .sqrt(),
        "imul" => f64::from(to_i32_js(a0).wrapping_mul(to_i32_js(a1))),
        "clz32" => f64::from((to_i32_js(a0) as u32).leading_zeros() as i32),
        "fround" => f64::from(a0 as f32),
        "random" => {
            let sym = vm.syms.intern(KEY_PRNG_STATE);
            let mut s = vm.globals.get(&sym).and_then(|w| w.as_int()).unwrap_or(0x1234_5679) as u32;
            if s == 0 {
                s = 0x1234_5679;
            }
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            vm.globals.insert(sym, JsWord::from_int(s as i32));
            f64::from(s) / 4_294_967_296.0
        }
        "min" => {
            if args.is_empty() {
                f64::INFINITY
            } else {
                args.iter().skip(1).fold(a0, |acc, &w| acc.min(vm.to_num(w)))
            }
        }
        "max" => {
            if args.is_empty() {
                f64::NEG_INFINITY
            } else {
                args.iter().skip(1).fold(a0, |acc, &w| acc.max(vm.to_num(w)))
            }
        }
        _ => return Err(JsTrap::TypeError(format!("unknown Math.{name}"))),
    };
    Ok(JsWord::from_num(out))
}

fn doc_root_node(d: &Document, id: usize) -> JsWord {
    let mut cur = id;
    for _ in 0..512 {
        let Some(pid) = d.node(cur).and_then(|n| n.parent) else {
            break;
        };
        cur = pid;
    }
    if cur == d.root {
        JsWord::from_host(HostBuiltin::Document)
    } else {
        JsWord::from_elem_id(cur as u32)
    }
}

fn arg_to_node_id(vm: &RegVm, d: &mut Document, w: JsWord) -> Option<usize> {
    if let Some(eid) = w.as_elem_id() {
        return Some(eid as usize);
    }
    if d.nodes.len() >= MAX_DOM_NODES || w.is_nullish() {
        return None;
    }
    let s = vm.format_word(w);
    Some(d.create_text(&s))
}

fn elem_append_prepend(vm: &RegVm, d: &mut Document, eid: usize, args: &[JsWord], prepend: bool) {
    let ref_id = if prepend {
        d.node(eid).and_then(|n| n.children.first().copied())
    } else {
        None
    };
    for &arg in args {
        let Some(cid) = arg_to_node_id(vm, d, arg) else {
            continue;
        };
        if let Some(r) = ref_id {
            let _ = d.insert_before(eid, cid, Some(r));
        } else {
            let _ = d.append_child(eid, cid);
        }
    }
}

fn elem_sibling_mutate(vm: &RegVm, d: &mut Document, eid: usize, args: &[JsWord], op: &str) {
    let Some(pid) = d.node(eid).and_then(|n| n.parent) else {
        return;
    };
    let after_ref = d
        .node(pid)
        .and_then(|p| p.children.iter().position(|&c| c == eid).and_then(|i| p.children.get(i + 1).copied()));
    let ref_id = if op == "before" { Some(eid) } else { after_ref };
    for &arg in args {
        let Some(cid) = arg_to_node_id(vm, d, arg) else {
            continue;
        };
        let _ = d.insert_before(pid, cid, ref_id);
    }
    if op == "replaceWith" {
        let _ = d.remove_child(pid, eid);
    }
}

fn format_i128_radix(v: i128, radix: u32) -> String {
    if radix == 10 {
        return v.to_string();
    }
    if v == 0 {
        return "0".to_string();
    }
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let neg = v < 0;
    let mut mag = v.unsigned_abs();
    let r = u128::from(radix);
    let mut buf = Vec::new();
    while mag > 0 {
        if let Some(&ch) = DIGITS.get((mag % r) as usize) {
            buf.push(ch as char);
        }
        mag /= r;
    }
    if neg {
        buf.push('-');
    }
    buf.reverse();
    buf.into_iter().collect()
}

fn parse_scroll_args(vm: &RegVm, args: &[JsWord], def_x: f64, def_y: f64) -> (f64, f64) {
    if let Some(oid) = args.first().and_then(|w| w.as_obj_id()) {
        let x = vm
            .get_obj_prop_by_name(oid, "left")
            .filter(|w| !w.is_nullish())
            .map(|w| vm.to_num(w))
            .filter(|v| v.is_finite())
            .unwrap_or(def_x);
        let y = vm
            .get_obj_prop_by_name(oid, "top")
            .filter(|w| !w.is_nullish())
            .map(|w| vm.to_num(w))
            .filter(|v| v.is_finite())
            .unwrap_or(def_y);
        return (x, y);
    }
    let x = args
        .first()
        .copied()
        .filter(|w| !w.is_nullish())
        .map(|w| vm.to_num(w))
        .filter(|v| v.is_finite())
        .unwrap_or(def_x);
    let y = args
        .get(1)
        .copied()
        .filter(|w| !w.is_nullish())
        .map(|w| vm.to_num(w))
        .filter(|v| v.is_finite())
        .unwrap_or(def_y);
    (x, y)
}
