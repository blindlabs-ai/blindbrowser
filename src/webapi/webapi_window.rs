//! `History` session state and `TrustedTypes` policy/value WebAPIs.

use crate::constants::webapi::{KEY_HISTORY_ENTRIES, KEY_HISTORY_INDEX, KEY_HISTORY_SINGLETON, KEY_KIND, KEY_TRUSTED_TYPES_SINGLETON, KEY_TT_POLICY_RULES, KEY_TT_VAL};
use crate::reg_intrinsics_std::{check_url_hygiene, resolve_page_url, url_origin};
use super::webapi_custom_elements::is_callable_word;
use super::webapi_events::{alloc_web_obj, get_obj_str_prop};
use super::webapi_url::call_str_prop_method;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::url_has_path_smuggling;

pub(crate) fn make_or_get_history(vm: &mut RegVm) -> Result<JsWord, JsTrap> {
    let sym = vm.syms.intern(KEY_HISTORY_SINGLETON);
    if let Some(&h) = vm.globals.get(&sym) {
        return Ok(h);
    }
    let h = alloc_web_obj(vm, "History", "History")?;
    let init_url = vm.alloc_str(vm.page_url.clone());
    let entry = vm.alloc_obj(None)?;
    vm.set_obj_prop_name(entry, "url", init_url)?;
    vm.set_obj_prop_name(entry, "state", JsWord::NULL)?;
    let entries = vm.alloc_arr(vec![entry])?;
    let scroll_rest = vm.alloc_str("auto".to_string());
    vm.set_obj_prop_name(h, KEY_HISTORY_ENTRIES, entries)?;
    vm.set_obj_prop_name(h, KEY_HISTORY_INDEX, JsWord::from_int(0))?;
    vm.set_obj_prop_name(h, "length", JsWord::from_int(1))?;
    vm.set_obj_prop_name(h, "state", JsWord::NULL)?;
    vm.set_obj_prop_name(h, "scrollRestoration", scroll_rest)?;
    vm.globals.insert(sym, h);
    Ok(h)
}

pub(super) fn call_history_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_HISTORY_ENTRIES).and_then(|w| w.as_arr_id()) else {
        return Ok(JsWord::UNDEFINED);
    };
    let cur_idx = vm.get_obj_prop_by_name(oid, KEY_HISTORY_INDEX).and_then(|w| w.as_int()).unwrap_or(0).max(0) as usize;
    match name {
        "pushState" | "replaceState" => {
            let state = args.first().copied().unwrap_or(JsWord::NULL);
            let raw_url = args.get(2).copied().filter(|&w| !w.is_nullish()).map(|w| vm.format_word(w));
            let next_url = if let Some(raw) = raw_url {
                if url_has_path_smuggling(&raw) {
                    return Err(JsTrap::EgressBlocked(format!("path_smuggling:{raw}")));
                }
                let resolved = resolve_page_url(&vm.page_url, &raw);
                let clean = check_url_hygiene(&resolved)?;
                if let (Some(o1), Some(o2)) = (url_origin(&vm.page_url), url_origin(&clean)) {
                    if o1 != o2 {
                        return Err(JsTrap::TypeError(format!("history.{name} cross-origin URL blocked")));
                    }
                }
                vm.page_url = clean.clone();
                clean
            } else {
                vm.page_url.clone()
            };
            let url_w = vm.alloc_str(next_url);
            let entry = vm.alloc_obj(None)?;
            vm.set_obj_prop_name(entry, "url", url_w)?;
            vm.set_obj_prop_name(entry, "state", state)?;
            let new_idx = if name == "pushState" {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    arr.truncate(cur_idx.saturating_add(1));
                    arr.push(entry);
                    arr.len().saturating_sub(1)
                } else {
                    0
                }
            } else {
                if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                    if let Some(slot) = arr.get_mut(cur_idx) {
                        *slot = entry;
                    } else {
                        arr.push(entry);
                    }
                }
                cur_idx
            };
            let len = vm.arrays.get(aid as usize).map_or(1, Vec::len);
            vm.set_obj_prop_name(recv, KEY_HISTORY_INDEX, JsWord::from_int(new_idx as i32))?;
            vm.set_obj_prop_name(recv, "length", JsWord::from_int(len as i32))?;
            vm.set_obj_prop_name(recv, "state", state)?;
            Ok(JsWord::UNDEFINED)
        }
        "back" | "forward" | "go" => {
            let delta = match name {
                "back" => -1isize,
                "forward" => 1isize,
                _ => args.first().map_or(0isize, |&w| vm.to_num(w) as isize),
            };
            let len = vm.arrays.get(aid as usize).map_or(1, Vec::len);
            let target = (cur_idx as isize).saturating_add(delta);
            if target >= 0 && (target as usize) < len {
                let tidx = target as usize;
                let entry_oid = vm.arrays.get(aid as usize).and_then(|a| a.get(tidx)).and_then(|w| w.as_obj_id());
                if let Some(eoid) = entry_oid {
                    if let Some(u) = get_obj_str_prop(vm, eoid, "url") {
                        vm.page_url = u;
                    }
                    let st = vm.get_obj_prop_by_name(eoid, "state").unwrap_or(JsWord::NULL);
                    vm.set_obj_prop_name(recv, "state", st)?;
                }
                vm.set_obj_prop_name(recv, KEY_HISTORY_INDEX, JsWord::from_int(tidx as i32))?;
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown History.{name}"))),
    }
}

pub(crate) fn make_or_get_trusted_types(vm: &mut RegVm) -> Result<JsWord, JsTrap> {
    let sym = vm.syms.intern(KEY_TRUSTED_TYPES_SINGLETON);
    if let Some(&tt) = vm.globals.get(&sym) {
        return Ok(tt);
    }
    let tt = alloc_web_obj(vm, "TrustedTypePolicyFactory", "TrustedTypePolicyFactory")?;
    let empty_html = make_trusted_value(vm, "TrustedHTML", String::new())?;
    let empty_script = make_trusted_value(vm, "TrustedScript", String::new())?;
    vm.set_obj_prop_name(tt, "emptyHTML", empty_html)?;
    vm.set_obj_prop_name(tt, "emptyScript", empty_script)?;
    vm.globals.insert(sym, tt);
    Ok(tt)
}

fn make_trusted_value(vm: &mut RegVm, kind: &str, val: String) -> Result<JsWord, JsTrap> {
    let obj = alloc_web_obj(vm, kind, kind)?;
    let vw = vm.alloc_str(val);
    vm.set_obj_prop_name(obj, KEY_TT_VAL, vw)?;
    Ok(obj)
}

pub(super) fn call_trusted_types_method(
    vm: &mut RegVm,
    _recv: JsWord,
    _oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "createPolicy" => {
            let pname = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let rules = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            let pol = alloc_web_obj(vm, "TrustedTypePolicy", "TrustedTypePolicy")?;
            let pw = vm.alloc_str(pname);
            vm.set_obj_prop_name(pol, "name", pw)?;
            vm.set_obj_prop_name(pol, KEY_TT_POLICY_RULES, rules)?;
            Ok(pol)
        }
        "isHTML" | "isScript" | "isScriptURL" => {
            let expected = match name {
                "isHTML" => "TrustedHTML",
                "isScript" => "TrustedScript",
                _ => "TrustedScriptURL",
            };
            let hit = args
                .first()
                .and_then(|w| w.as_obj_id())
                .and_then(|o| get_obj_str_prop(vm, o, KEY_KIND))
                .is_some_and(|k| k == expected);
            Ok(JsWord::from_bool(hit))
        }
        "getAttributeType" | "getPropertyType" => Ok(JsWord::NULL),
        _ => Err(JsTrap::TypeError(format!("unknown TrustedTypePolicyFactory.{name}"))),
    }
}

pub(super) fn call_trusted_policy_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let kind = match name {
        "createHTML" => "TrustedHTML",
        "createScript" => "TrustedScript",
        "createScriptURL" => "TrustedScriptURL",
        _ => return Err(JsTrap::TypeError(format!("unknown TrustedTypePolicy.{name}"))),
    };
    let raw = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    let cb = vm
        .get_obj_prop_by_name(oid, KEY_TT_POLICY_RULES)
        .and_then(|w| w.as_obj_id())
        .and_then(|r| vm.get_obj_prop_by_name(r, name))
        .filter(|&w| is_callable_word(w));
    let out_str = if let Some(fn_w) = cb {
        let res = vm.call_word(fn_w, recv, args, doc.as_deref_mut())?;
        vm.format_word(res)
    } else {
        vm.format_word(raw)
    };
    make_trusted_value(vm, kind, out_str)
}

pub(super) fn call_trusted_value_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    call_str_prop_method(vm, oid, KEY_TT_VAL, name, true, "TrustedValue")
}

