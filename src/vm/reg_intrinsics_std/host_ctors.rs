use crate::constants::vm_sentinels::{
    KEY_CANCEL_RAF, KEY_RIC, KEY_SET_INTERVAL, KEY_TA_ARR, MAX_DOM_NODES, SENTINEL_CHAR,
};
use crate::html_dom::{parse_html_sanitized, Document};
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_intrinsics::reg_storage::stealth_clear_vm;
use crate::reg_intrinsics::reg_webapi::{
    collect_elements_by_name, dispatch_sys_call_pub, fill_crypto_random_values,
    make_created_event, make_media_query_list, make_or_get_css_style, make_random_uuid,
    make_tree_walker, webapi_construct_u8a_view,
};
use crate::reg_json::{json_parse, json_stringify};
use crate::reg_vm::{
    is_catchable, BuiltInProtoKind, NativeFn, PromCombKind, PromHandler, RegVm,
};
use crate::sha256::{hex_encode, sha256};
use crate::zero_js_ast::JsTrap;

use super::collections_ht::{coll_live_pairs, ht_upsert};
use super::dom_events_fetch::{
    dispatch_dom_event, doc_create_and_upgrade_element_opt, elems_to_arr, register_listener,
    remove_listener,
};
use super::math_prom::{eval_math, parse_scroll_args, run_promise_combinator};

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
                        if let Some(pair) = row
                            .as_arr_id()
                            .and_then(|r| vm.arrays.get(r as usize).cloned())
                        {
                            ht_upsert(
                                vm,
                                true,
                                id,
                                pair.first().copied().unwrap_or(JsWord::UNDEFINED),
                                pair.get(1).copied().unwrap_or(JsWord::UNDEFINED),
                            );
                        }
                    }
                } else if let Some(mid) = init.as_map_id() {
                    for (k, v) in coll_live_pairs(vm, true, mid) {
                        ht_upsert(vm, true, id, k, v);
                    }
                } else if !init.is_nullish() {
                    for row in vm.collect_iterable_words(init, doc)? {
                        let Some(r) = row.as_arr_id() else {
                            return Err(JsTrap::TypeError(
                                "Iterator value is not an entry object".to_string(),
                            ));
                        };
                        let pair = vm.arrays.get(r as usize).cloned().unwrap_or_default();
                        ht_upsert(
                            vm,
                            true,
                            id,
                            pair.first().copied().unwrap_or(JsWord::UNDEFINED),
                            pair.get(1).copied().unwrap_or(JsWord::UNDEFINED),
                        );
                    }
                }
            }
            Ok(JsWord::from_map_id(id))
        }
        HostBuiltin::SetCtor => {
            let id = vm.alloc_set()?;
            if let Some(&init) = args.first() {
                if let Some(aid) = init.as_arr_id() {
                    for v in vm.arrays.get(aid as usize).cloned().unwrap_or_default() {
                        ht_upsert(vm, false, id, v, JsWord::UNDEFINED);
                    }
                } else if let Some(sid) = init.as_set_id() {
                    for (v, _) in coll_live_pairs(vm, false, sid) {
                        ht_upsert(vm, false, id, v, JsWord::UNDEFINED);
                    }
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
                src.into_iter()
                    .map(|w| (vm.to_num(w) as i32 & 0xFF) as u8)
                    .collect()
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
                return Err(JsTrap::TypeError(
                    "Promise resolver is not a function".to_string(),
                ));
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
                if !raw.is_finite()
                    || raw < 0.0
                    || raw.fract() != 0.0
                    || raw > f64::from(u32::MAX)
                {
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
    if matches!(
        host,
        HostBuiltin::Math | HostBuiltin::Json | HostBuiltin::Crypto | HostBuiltin::Zero
    ) && is_object_proto_method(name)
    {
        return call_object_proto_method(vm, JsWord::from_host(host), name, args, doc);
    }
    match host {
        HostBuiltin::Console => {
            let line = args
                .iter()
                .map(|&w| vm.format_word(w))
                .collect::<Vec<_>>()
                .join(" ");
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
                    args.first()
                        .map(|&w| vm.format_word(w))
                        .unwrap_or_default()
                        .into_bytes()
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
                vm.set_obj_prop_name(
                    obj,
                    "nodeCount",
                    JsWord::from_int(parsed.nodes.len() as i32),
                )?;
                vm.set_obj_prop_name(
                    obj,
                    "strippedTags",
                    JsWord::from_int(parsed.stats.stripped_tags as i32),
                )?;
                vm.set_obj_prop_name(
                    obj,
                    "strippedUrls",
                    JsWord::from_int(parsed.stats.stripped_urls as i32),
                )?;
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
            "reject" => {
                vm.make_rejected_promise(args.first().copied().unwrap_or(JsWord::UNDEFINED))
            }
            "all" => run_promise_combinator(
                vm,
                PromCombKind::All,
                args.first().copied().unwrap_or(JsWord::UNDEFINED),
                doc,
            ),
            "allSettled" => run_promise_combinator(
                vm,
                PromCombKind::AllSettled,
                args.first().copied().unwrap_or(JsWord::UNDEFINED),
                doc,
            ),
            "any" => run_promise_combinator(
                vm,
                PromCombKind::Any,
                args.first().copied().unwrap_or(JsWord::UNDEFINED),
                doc,
            ),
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
            "isArray" => Ok(JsWord::from_bool(
                args.first().and_then(|w| w.as_arr_id()).is_some(),
            )),
            "of" => vm.alloc_arr(args.to_vec()),
            "from" => {
                let src = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                if src.is_nullish() {
                    return Err(JsTrap::TypeError(
                        "Cannot convert undefined or null to object".to_string(),
                    ));
                }
                let mut items = if let Some(sid) = src.as_set_id() {
                    coll_live_pairs(vm, false, sid)
                        .into_iter()
                        .map(|(x, _)| x)
                        .collect()
                } else if let Some(mid) = src.as_map_id() {
                    let mut out = Vec::new();
                    for (k, v) in coll_live_pairs(vm, true, mid) {
                        out.push(vm.alloc_arr(vec![k, v])?);
                    }
                    out
                } else if let Some(aid) = src.as_arr_id() {
                    vm.arrays.get(aid as usize).cloned().unwrap_or_default()
                } else if let Some(oid) = src.as_obj_id() {
                    if let Some(aid) = vm
                        .get_obj_prop_by_name(oid, KEY_TA_ARR)
                        .and_then(|w| w.as_arr_id())
                    {
                        vm.arrays.get(aid as usize).cloned().unwrap_or_default()
                    } else {
                        let sym_w = vm
                            .get_symbol_static_prop("iterator")?
                            .unwrap_or(JsWord::UNDEFINED);
                        let has_iter = vm
                            .get_index_word(src, sym_w, false, doc.as_deref_mut())
                            .is_ok_and(|f| vm.is_callable_word(f));
                        if has_iter {
                            vm.collect_iterable_words(src, doc.as_deref_mut())?
                        } else {
                            let len_w =
                                vm.get_prop_by_name_val(src, "length", doc.as_deref_mut())?;
                            let len = (vm.to_num(len_w).max(0.0) as usize).min(1_048_576);
                            let mut out = Vec::with_capacity(len);
                            for idx in 0..len {
                                out.push(vm.get_index_word(
                                    src,
                                    JsWord::from_int(idx as i32),
                                    false,
                                    doc.as_deref_mut(),
                                )?);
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
                            return Err(JsTrap::TypeError(
                                "Array.from mapFn is not a function".to_string(),
                            ));
                        }
                        let this_arg = args.get(2).copied().unwrap_or(JsWord::UNDEFINED);
                        for (idx, item) in items.iter_mut().enumerate() {
                            *item = vm.call_word(
                                map_fn,
                                this_arg,
                                &[*item, JsWord::from_int(idx as i32)],
                                doc.as_deref_mut(),
                            )?;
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
                    let ok = dispatch_dom_event(
                        vm,
                        root,
                        JsWord::from_host(HostBuiltin::Window),
                        ev,
                        doc,
                    )?;
                    Ok(JsWord::from_bool(ok))
                }
                "matchMedia" => make_media_query_list(vm, args.first().copied()),
                "getComputedStyle" => {
                    let eid = args.first().and_then(|w| w.as_elem_id()).unwrap_or(0);
                    make_or_get_css_style(vm, eid, doc.as_deref())
                }
                "scrollTo" | "scroll" => {
                    let (nx, ny) =
                        parse_scroll_args(vm, args, vm.host_env.scroll_x, vm.host_env.scroll_y);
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
                "focus" | "blur" | "postMessage" => Ok(JsWord::UNDEFINED),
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
            let mut doc = doc;
            if let Some(res) = crate::webapi::webapi_xpath::try_document_xpath_method(
                vm,
                name,
                args,
                doc.as_deref_mut(),
            )? {
                return Ok(res);
            }
            if name == "createRange" {
                return crate::reg_intrinsics::reg_webapi::make_document_range(vm, doc);
            }
            if name == "elementFromPoint" {
                let hits = vm.with_doc_ref(doc.as_deref(), |vm, d| {
                    Ok(crate::webapi::webapi_doc::hit_test_elements_at_point(
                        vm,
                        Some(d),
                        None,
                        args,
                    ))
                })?;
                return Ok(hits.first().copied().unwrap_or(JsWord::NULL));
            }
            if name == "elementsFromPoint" {
                let hits = vm.with_doc_ref(doc.as_deref(), |vm, d| {
                    Ok(crate::webapi::webapi_doc::hit_test_elements_at_point(
                        vm,
                        Some(d),
                        None,
                        args,
                    ))
                })?;
                return vm.alloc_arr(hits);
            }
            if name == "getAnimations" {
                return vm.alloc_arr(Vec::new());
            }
            if name == "createTreeWalker" {
                return make_tree_walker(vm, args, doc.as_deref());
            }
            if name == "createEvent" {
                let ty = match args.first().copied() {
                    Some(w) => vm.to_string_word(w, doc)?,
                    None => String::new(),
                };
                return make_created_event(vm, &ty);
            }
            if name == "createElementNS" {
                let qname = match args.get(1).copied() {
                    Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                    None => String::new(),
                };
                return doc_create_and_upgrade_element_opt(vm, doc, &qname, true, false);
            }
            if is_object_proto_method(name) {
                return call_object_proto_method(vm, JsWord::from_host(host), name, args, doc);
            }
            match name {
                "addEventListener" | "removeEventListener" => {
                    let ev_name = match args.first().copied() {
                        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                        None => String::new(),
                    };
                    let root = doc.as_deref().unwrap_or(&vm.detached_dom).root;
                    let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                    if name == "addEventListener" {
                        register_listener(vm, root, &ev_name, handler, args.get(2).copied());
                    } else {
                        remove_listener(vm, root, &ev_name, handler, args.get(2).copied());
                    }
                    Ok(JsWord::UNDEFINED)
                }
                "dispatchEvent" => {
                    let root = doc.as_deref().unwrap_or(&vm.detached_dom).root;
                    let ev = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let ok = dispatch_dom_event(
                        vm,
                        root,
                        JsWord::from_host(HostBuiltin::Document),
                        ev,
                        doc,
                    )?;
                    Ok(JsWord::from_bool(ok))
                }
                "getElementById"
                | "querySelector"
                | "querySelectorAll"
                | "getElementsByTagName"
                | "getElementsByClassName"
                | "getElementsByName" => {
                    let arg = match args.first().copied() {
                        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                        None => String::new(),
                    };
                    vm.with_doc_ref(doc.as_deref(), |vm, d| match name {
                        "getElementById" => Ok(d
                            .get_element_by_id(&arg)
                            .map_or(JsWord::NULL, |id| JsWord::from_elem_id(id as u32))),
                        "querySelector" => Ok(d
                            .query_selector(&arg)
                            .map_or(JsWord::NULL, |id| JsWord::from_elem_id(id as u32))),
                        "querySelectorAll" => elems_to_arr(vm, d.query_selector_all(&arg)),
                        "getElementsByTagName" => {
                            elems_to_arr(vm, d.get_elements_by_tag_name(&arg))
                        }
                        "getElementsByClassName" => {
                            elems_to_arr(vm, d.get_elements_by_class_name(&arg))
                        }
                        "getElementsByName" => {
                            elems_to_arr(vm, collect_elements_by_name(d, d.root, &arg))
                        }
                        _ => unreachable!(),
                    })
                }
                "importNode" => {
                    let deep = args.get(1).is_some_and(|&w| vm.is_truthy(w));
                    if let Some(eid) = args.first().and_then(|&w| w.as_elem_id()) {
                        return crate::reg_intrinsics::reg_webapi::clone_node_and_upgrade_opt(
                            vm,
                            doc,
                            eid as usize,
                            deep,
                        );
                    }
                    Ok(args.first().copied().unwrap_or(JsWord::NULL))
                }
                "adoptNode" => Ok(args.first().copied().unwrap_or(JsWord::NULL)),
                "createElement" => {
                    let arg = match args.first().copied() {
                        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                        None => String::new(),
                    };
                    doc_create_and_upgrade_element_opt(vm, doc, &arg, false, false)
                }
                "createTextNode" | "createComment" => {
                    let arg = match args.first().copied() {
                        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                        None => String::new(),
                    };
                    vm.with_doc_mut(doc, |_vm, d| {
                        if d.nodes.len() >= MAX_DOM_NODES {
                            return Err(JsTrap::HeapLimitExceeded);
                        }
                        let nid = if name == "createTextNode" {
                            d.create_text(&arg)
                        } else {
                            d.create_comment(&arg)
                        };
                        Ok(JsWord::from_elem_id(nid as u32))
                    })
                }
                "createDocumentFragment" => vm.with_doc_mut(doc, |_vm, d| {
                    if d.nodes.len() >= MAX_DOM_NODES {
                        return Err(JsTrap::HeapLimitExceeded);
                    }
                    Ok(JsWord::from_elem_id(d.create_document_fragment() as u32))
                }),
                "hasFocus" => Ok(JsWord::TRUE),
                "getSelection" => Ok(JsWord::NULL),
                "write" | "writeln" => {
                    vm.record_usecounter_host_stub_noop();
                    Ok(JsWord::UNDEFINED)
                }
                _ => Err(JsTrap::TypeError(format!("unknown document.{name}"))),
            }
        }
        _ if is_object_proto_method(name) => {
            call_object_proto_method(vm, JsWord::from_host(host), name, args, doc)
        }
        _ => Err(JsTrap::TypeError(format!("unknown host method {name}"))),
    }
}
