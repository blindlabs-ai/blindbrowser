//! WHATWG `DOMTokenList` (`classList` and `relList`) and `supports(token)` implementation.

use crate::constants::webapi::KEY_CL_ELEM;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

use super::webapi_elem::{coerce_arg_str, parse_nonneg_index};
use super::webapi_events::{alloc_web_obj, get_obj_str_prop};

const KEY_CL_ATTR: &str = "\x01cl_attr";
pub(super) const KEY_TL_LENGTH: &str = "\x01tl_length";
pub(super) const KEY_TL_VALUE: &str = "\x01tl_value";

pub(super) const METHODS_DOM_TOKEN_LIST_EXT: &[&str] = &[
    "add",
    "remove",
    "toggle",
    "contains",
    "replace",
    "supports",
    "item",
    "toString",
];

fn token_list_attr(vm: &RegVm, oid: u32) -> String {
    get_obj_str_prop(vm, oid, KEY_CL_ATTR).unwrap_or_else(|| "class".to_string())
}

fn dom_token_list_tokens(d: &Document, id: usize, attr: &str) -> Vec<String> {
    if attr == "class" {
        d.element(id).map(|e| e.classes.clone()).unwrap_or_default()
    } else {
        d.get_attr(id, attr)
            .map(|raw| raw.split_ascii_whitespace().map(str::to_string).collect())
            .unwrap_or_default()
    }
}

fn is_supported_link_rel_token(tok: &str) -> bool {
    matches!(
        tok.to_ascii_lowercase().as_str(),
        "modulepreload"
            | "preload"
            | "prefetch"
            | "preconnect"
            | "dns-prefetch"
            | "stylesheet"
            | "icon"
            | "canonical"
            | "manifest"
            | "noopener"
            | "noreferrer"
            | "nofollow"
            | "alternate"
            | "author"
            | "help"
            | "license"
            | "next"
            | "prev"
            | "search"
            | "tag"
            | "external"
            | "bookmark"
            | "pingback"
    )
}

fn is_supported_iframe_sandbox_token(tok: &str) -> bool {
    matches!(
        tok.to_ascii_lowercase().as_str(),
        "allow-downloads"
            | "allow-forms"
            | "allow-modals"
            | "allow-orientation-lock"
            | "allow-pointer-lock"
            | "allow-popups"
            | "allow-popups-to-escape-sandbox"
            | "allow-presentation"
            | "allow-same-origin"
            | "allow-scripts"
            | "allow-top-navigation"
            | "allow-top-navigation-by-user-activation"
            | "allow-top-navigation-to-custom-protocols"
    )
}

fn sync_dom_token_list_props(
    vm: &mut RegVm,
    obj: JsWord,
    doc: Option<&Document>,
    id: usize,
    attr: &str,
) -> Result<(), JsTrap> {
    let tokens = dom_token_list_tokens(doc.unwrap_or(&vm.detached_dom), id, attr);
    let old_len = obj
        .as_obj_id()
        .and_then(|oid| vm.get_obj_prop_by_name(oid, KEY_TL_LENGTH))
        .and_then(|w| w.as_int())
        .unwrap_or(0)
        .max(0) as usize;
    let vw = vm.alloc_str(tokens.join(" "));
    vm.set_own_slot_name(obj, KEY_TL_LENGTH, JsWord::from_int(tokens.len() as i32))?;
    vm.set_own_slot_name(obj, KEY_TL_VALUE, vw)?;
    for (i, c) in tokens.iter().enumerate() {
        let cw = vm.alloc_str(c.clone());
        vm.set_own_slot_name(obj, &i.to_string(), cw)?;
    }
    for i in tokens.len()..old_len {
        vm.set_own_slot_name(obj, &i.to_string(), JsWord::UNDEFINED)?;
    }
    Ok(())
}

pub(super) fn set_dom_token_list_value(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    val: JsWord,
    doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let raw = if val.is_nullish() { String::new() } else { vm.format_word(val) };
    let attr = token_list_attr(vm, oid);
    if let Some(eid) = vm.get_obj_prop_by_name(oid, KEY_CL_ELEM).and_then(|w| w.as_elem_id()) {
        let id = eid as usize;
        vm.with_doc_mut(doc, |vm, d| {
            let _ = d.set_attr(id, &attr, &raw);
            sync_dom_token_list_props(vm, recv, Some(d), id, &attr)
        })?;
        return Ok(());
    }
    let vw = vm.alloc_str(raw);
    vm.set_own_slot_name(recv, KEY_TL_VALUE, vw)
}

fn dom_token_list_items(
    vm: &mut RegVm,
    oid: u32,
    eid: u32,
    doc: Option<&Document>,
    attr: &str,
) -> Vec<JsWord> {
    if let Some(d) = doc {
        if d.element(eid as usize).is_some() {
            return dom_token_list_tokens(d, eid as usize, attr)
                .into_iter()
                .map(|c| vm.alloc_str(c))
                .collect();
        }
    }
    let len = vm
        .get_obj_prop_by_name(oid, KEY_TL_LENGTH)
        .and_then(|w| w.as_int())
        .unwrap_or(0)
        .max(0) as usize;
    (0..len)
        .filter_map(|i| {
            vm.get_obj_prop_by_name(oid, &i.to_string())
                .filter(|w| *w != JsWord::UNDEFINED)
        })
        .collect()
}

pub(crate) fn make_dom_token_list_attr(
    vm: &mut RegVm,
    eid: u32,
    attr: &str,
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let obj = alloc_web_obj(vm, "DOMTokenList", "DOMTokenList")?;
    let attr_w = vm.alloc_str(attr.to_string());
    vm.set_own_slot_name(obj, KEY_CL_ELEM, JsWord::from_elem_id(eid))?;
    vm.set_own_slot_name(obj, KEY_CL_ATTR, attr_w)?;
    sync_dom_token_list_props(vm, obj, doc, eid as usize, attr)?;
    Ok(obj)
}

pub(crate) fn make_dom_token_list(
    vm: &mut RegVm,
    eid: u32,
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    make_dom_token_list_attr(vm, eid, "class", doc)
}

fn mutate_attr_list(
    d: &mut Document,
    id: usize,
    attr: &str,
    toks: &[String],
    is_add: bool,
) {
    if attr == "class" {
        for t in toks {
            let _ = if is_add { d.class_list_add(id, t) } else { d.class_list_remove(id, t) };
        }
        return;
    }
    let mut list = dom_token_list_tokens(d, id, attr);
    for t in toks {
        let tok = t.trim();
        if tok.is_empty() || tok.bytes().any(|b| b.is_ascii_whitespace()) {
            continue;
        }
        if is_add {
            if !list.iter().any(|c| c == tok) {
                list.push(tok.to_string());
            }
        } else {
            list.retain(|c| c != tok);
        }
    }
    let _ = d.set_attr(id, attr, &list.join(" "));
}

pub(super) fn call_dom_token_list_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(eid) = vm.get_obj_prop_by_name(oid, KEY_CL_ELEM).and_then(|w| w.as_elem_id()) else {
        return Ok(JsWord::UNDEFINED);
    };
    let attr = token_list_attr(vm, oid);
    if matches!(name, "values" | "Symbol(Symbol.iterator)" | "keys" | "entries" | "forEach") {
        let items = vm.with_doc_ref(doc.as_deref(), |vm, d| {
            Ok(dom_token_list_items(vm, oid, eid, Some(d), &attr))
        })?;
        return match name {
            "values" | "Symbol(Symbol.iterator)" => {
                crate::reg_intrinsics::alloc_builtin_iter(vm, items)
            }
            "keys" => {
                let ks: Vec<JsWord> =
                    (0..items.len()).map(|i| JsWord::from_int(i as i32)).collect();
                crate::reg_intrinsics::alloc_builtin_iter(vm, ks)
            }
            "entries" => {
                let mut pairs = Vec::with_capacity(items.len());
                for (i, v) in items.into_iter().enumerate() {
                    pairs.push(vm.alloc_arr(vec![JsWord::from_int(i as i32), v])?);
                }
                crate::reg_intrinsics::alloc_builtin_iter(vm, pairs)
            }
            _ => {
                let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                let this_arg = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                for (i, v) in items.into_iter().enumerate() {
                    let _ = vm.call_word(
                        cb,
                        this_arg,
                        &[v, JsWord::from_int(i as i32), recv],
                        doc.as_deref_mut(),
                    )?;
                }
                Ok(JsWord::UNDEFINED)
            }
        };
    }
    let id = eid as usize;
    match name {
        "add" | "remove" => {
            let mut toks = Vec::with_capacity(args.len());
            for i in 0..args.len() {
                toks.push(coerce_arg_str(vm, args, i, doc.as_deref_mut())?);
            }
            vm.with_doc_mut(doc, |vm, d| {
                mutate_attr_list(d, id, &attr, &toks, name == "add");
                sync_dom_token_list_props(vm, recv, Some(d), id, &attr)?;
                Ok(JsWord::UNDEFINED)
            })
        }
        "toggle" => {
            let a0 = coerce_arg_str(vm, args, 0, doc.as_deref_mut())?;
            let force = args
                .get(1)
                .copied()
                .filter(|&w| w != JsWord::UNDEFINED)
                .map(|w| vm.is_truthy(w));
            vm.with_doc_mut(doc, |vm, d| {
                let res = if attr == "class" {
                    d.class_list_toggle(id, &a0, force)
                } else {
                    let tok = a0.trim();
                    if tok.is_empty() || tok.bytes().any(|b| b.is_ascii_whitespace()) {
                        false
                    } else {
                        let has = dom_token_list_tokens(d, id, &attr).iter().any(|c| c == tok);
                        let want = force.unwrap_or(!has);
                        mutate_attr_list(d, id, &attr, &[tok.to_string()], want);
                        want
                    }
                };
                sync_dom_token_list_props(vm, recv, Some(d), id, &attr)?;
                Ok(JsWord::from_bool(res))
            })
        }
        "replace" => {
            let old_s = coerce_arg_str(vm, args, 0, doc.as_deref_mut())?;
            let new_s = coerce_arg_str(vm, args, 1, doc.as_deref_mut())?;
            let (old_tok, new_tok) = (old_s.trim(), new_s.trim());
            if old_tok.is_empty()
                || new_tok.is_empty()
                || old_tok.bytes().any(|b| b.is_ascii_whitespace())
                || new_tok.bytes().any(|b| b.is_ascii_whitespace())
            {
                return Ok(JsWord::FALSE);
            }
            vm.with_doc_mut(doc, |vm, d| {
                if d.element(id).is_none() {
                    return Ok(JsWord::FALSE);
                }
                let mut list = dom_token_list_tokens(d, id, &attr);
                let Some(pos) = list.iter().position(|c| c == old_tok) else {
                    return Ok(JsWord::FALSE);
                };
                if old_tok != new_tok {
                    if list.iter().any(|c| c == new_tok) {
                        list.remove(pos);
                    } else if let Some(slot) = list.get_mut(pos) {
                        *slot = new_tok.to_string();
                    }
                    let _ = d.set_attr(id, &attr, &list.join(" "));
                    sync_dom_token_list_props(vm, recv, Some(d), id, &attr)?;
                }
                Ok(JsWord::TRUE)
            })
        }
        "item" => {
            let idx_opt = parse_nonneg_index(vm, args);
            vm.with_doc_ref(doc.as_deref(), |vm, d| {
                let list = dom_token_list_tokens(d, id, &attr);
                Ok(idx_opt
                    .and_then(|i| list.get(i))
                    .map_or(JsWord::NULL, |s| vm.alloc_str(s.clone())))
            })
        }
        "contains" => {
            let a0 = coerce_arg_str(vm, args, 0, doc.as_deref_mut())?;
            vm.with_doc_ref(doc.as_deref(), |_vm, d| {
                let has = if attr == "class" {
                    d.class_list_contains(id, &a0)
                } else {
                    dom_token_list_tokens(d, id, &attr).iter().any(|c| c == a0.trim())
                };
                Ok(JsWord::from_bool(has))
            })
        }
        "supports" => {
            let supported = match attr.as_str() {
                "rel" => is_supported_link_rel_token,
                "sandbox" => is_supported_iframe_sandbox_token,
                _ => {
                    return Err(JsTrap::TypeError(format!(
                        "DOMTokenList has no supported tokens for '{attr}'"
                    )));
                }
            };
            let tok = coerce_arg_str(vm, args, 0, doc.as_deref_mut())?;
            Ok(JsWord::from_bool(supported(&tok)))
        }
        "toString" => vm.with_doc_ref(doc.as_deref(), |vm, d| {
            Ok(vm.alloc_str(dom_token_list_tokens(d, id, &attr).join(" ")))
        }),
        _ => Err(JsTrap::TypeError(format!("unknown DOMTokenList.{name}"))),
    }
}
