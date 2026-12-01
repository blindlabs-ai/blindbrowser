//! Element DOM WebAPI method dispatch and `DOMTokenList` (`classList`) adapter.

use crate::constants::webapi::{KEY_CE_PREFIX, KEY_CL_ELEM};
use super::webapi_custom_elements::{flush_ce_reactions, try_invoke_ce_method};
use super::webapi_events::{alloc_web_obj, get_obj_str_prop};
use super::webapi_media::make_animation_obj;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

fn collect_assigned_nodes_flat(
    doc: &Document,
    slot_id: usize,
    flatten: bool,
    out: &mut Vec<usize>,
) {
    let mut stack: Vec<(usize, usize)> = vec![(slot_id, 0)];
    let mut steps: usize = 0;
    while let Some((nid, depth)) = stack.pop() {
        if steps >= 4096 {
            break;
        }
        steps = steps.saturating_add(1);
        let should_expand =
            depth == 0 || (flatten && crate::html_dom::dom_shadow::is_slot_element(doc, nid));
        if should_expand {
            if depth < 32 {
                for child in doc.slot_assigned_nodes(nid).into_iter().rev() {
                    stack.push((child, depth.saturating_add(1)));
                }
            }
        } else {
            out.push(nid);
        }
    }
}

pub(super) fn try_call_elem_webapi_method(
    vm: &mut RegVm,
    recv: JsWord,
    eid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    if matches!(
        name,
        "\x01ctor_html_element" | "\x01ctor_element" | "\x01ctor_node" | "\x01ctor_event_target"
    ) {
        return Ok(Some(recv));
    }
    if name == "getContext" {
        return Ok(Some(JsWord::NULL));
    }
    if name == "animate" {
        return Ok(Some(make_animation_obj(vm, args)?));
    }
    let Some(d) = doc.as_deref_mut() else {
        return Ok(None);
    };
    let id = eid as usize;
    match name {
        "attachShadow" => {
            let mode_str = args
                .first()
                .and_then(|w| w.as_obj_id())
                .and_then(|o| get_obj_str_prop(vm, o, "mode"))
                .unwrap_or_default();
            let mode = match mode_str.as_str() {
                "open" => crate::html_dom::dom_shadow::ShadowMode::Open,
                "closed" => crate::html_dom::dom_shadow::ShadowMode::Closed,
                _ => return Err(JsTrap::TypeError("attachShadow requires mode 'open' or 'closed'".to_string())),
            };
            let sr = d.attach_shadow(id, mode)?;
            return Ok(Some(JsWord::from_elem_id(sr as u32)));
        }
        "assignedNodes" | "assignedElements" => {
            let flatten = args
                .first()
                .and_then(|w| w.as_obj_id())
                .and_then(|o| vm.get_obj_prop_by_name(o, "flatten"))
                .is_some_and(|w| vm.is_truthy(w));
            let mut nodes = Vec::new();
            collect_assigned_nodes_flat(d, id, flatten, &mut nodes);
            if name == "assignedElements" {
                nodes.retain(|&nid| d.element(nid).is_some());
            }
            let words: Vec<JsWord> = nodes.into_iter().map(|nid| JsWord::from_elem_id(nid as u32)).collect();
            return Ok(Some(vm.alloc_arr(words)?));
        }
        "getElementById" => {
            let target_id = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            if target_id.is_empty() {
                return Ok(Some(JsWord::NULL));
            }
            let mut stack = vec![id];
            let mut visited: usize = 0;
            while let Some(nid) = stack.pop() {
                if visited >= 65_536 {
                    break;
                }
                visited = visited.saturating_add(1);
                if nid != id && d.element(nid).is_some_and(|e| e.id == target_id) {
                    return Ok(Some(JsWord::from_elem_id(nid as u32)));
                }
                if let Some(node) = d.node(nid) {
                    for &cid in node.children.iter().rev() {
                        stack.push(cid);
                    }
                }
            }
            return Ok(Some(JsWord::NULL));
        }
        "cloneNode" => {
            let deep = args.first().is_some_and(|&w| vm.is_truthy(w));
            let cloned = d.clone_node(id, deep)?;
            if !d.custom_elements.is_empty() {
                crate::html_dom::dom_shadow::upgrade_subtree_custom_elements(d, cloned);
                let _ = flush_ce_reactions(vm, d)?;
            }
            return Ok(Some(JsWord::from_elem_id(cloned as u32)));
        }
        _ => {}
    }
    if !d.custom_elements.is_empty() {
        if !d.custom_elements.events().is_empty() {
            let _ = flush_ce_reactions(vm, d)?;
        }
        let ce_res = match name {
            "appendChild" => {
                let cid = args
                    .first()
                    .and_then(|w| w.as_elem_id())
                    .ok_or_else(|| JsTrap::TypeError("appendChild requires Element".to_string()))?
                    as usize;
                let mut cur = Some(id);
                let mut hops: usize = 0;
                while let Some(nid) = cur {
                    if nid == cid {
                        return Err(JsTrap::TypeError("appendChild cycle detected".to_string()));
                    }
                    hops = hops.saturating_add(1);
                    if hops >= 512 {
                        break;
                    }
                    cur = d.node(nid).and_then(|n| n.parent);
                }
                let _ = d.append_child(id, cid);
                Some(JsWord::from_elem_id(cid as u32))
            }
            "insertBefore" => {
                let new_id = args
                    .first()
                    .and_then(|w| w.as_elem_id())
                    .ok_or_else(|| JsTrap::TypeError("insertBefore requires Element".to_string()))?
                    as usize;
                let ref_id = args.get(1).and_then(|w| w.as_elem_id()).map(|x| x as usize);
                let _ = d.insert_before(id, new_id, ref_id)?;
                Some(JsWord::from_elem_id(new_id as u32))
            }
            "removeChild" => {
                let cid = args
                    .first()
                    .and_then(|w| w.as_elem_id())
                    .ok_or_else(|| JsTrap::TypeError("removeChild requires Element".to_string()))?
                    as usize;
                let _ = d.remove_child(id, cid)?;
                Some(JsWord::from_elem_id(cid as u32))
            }
            "replaceChild" => {
                let new_id = args
                    .first()
                    .and_then(|w| w.as_elem_id())
                    .ok_or_else(|| JsTrap::TypeError("replaceChild requires Element".to_string()))?
                    as usize;
                let old_id = args
                    .get(1)
                    .and_then(|w| w.as_elem_id())
                    .ok_or_else(|| JsTrap::TypeError("replaceChild requires old Element".to_string()))?
                    as usize;
                let _ = d.replace_child(id, new_id, old_id)?;
                Some(JsWord::from_elem_id(old_id as u32))
            }
            "setAttribute" => {
                let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                let a1 = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
                let changed = d.set_attr(id, &a0, &a1);
                if a0.eq_ignore_ascii_case("style") {
                    let _ = super::webapi_cssom::invalidate_css_style_cache(vm, eid, Some(d));
                }
                Some(JsWord::from_bool(changed))
            }
            "removeAttribute" => {
                let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                let _ = d.remove_attr(id, &a0);
                if a0.eq_ignore_ascii_case("style") {
                    let _ = super::webapi_cssom::invalidate_css_style_cache(vm, eid, Some(d));
                }
                Some(JsWord::UNDEFINED)
            }
            "toggleAttribute" => {
                let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
                let exists = d.has_attr(id, &a0);
                let force = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map(|w| vm.is_truthy(w));
                let want = force.unwrap_or(!exists);
                if want && !exists {
                    let _ = d.set_attr(id, &a0, "");
                } else if !want && exists {
                    let _ = d.remove_attr(id, &a0);
                }
                Some(JsWord::from_bool(want))
            }
            "remove" => {
                if let Some(pid) = d.node(id).and_then(|n| n.parent) {
                    let _ = d.remove_child(pid, id);
                }
                Some(JsWord::UNDEFINED)
            }
            "setText" => {
                let w0 = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                let ok = if w0 == JsWord::UNDEFINED {
                    d.set_text_content_fast(id, "")
                } else if let Some(sid) = w0.as_str_id() {
                    let s = vm.strings.get(sid as usize).map_or("", String::as_str);
                    d.set_text_content_fast(id, s)
                } else {
                    let a0 = vm.format_word(w0);
                    d.set_text_content_fast(id, &a0)
                };
                Some(JsWord::from_bool(ok))
            }
            _ => None,
        };
        if let Some(res) = ce_res {
            let _ = flush_ce_reactions(vm, d)?;
            return Ok(Some(res));
        }
        if let Some(tag) = d.element(id).map(|e| e.tag.clone()) {
            let ce_key = format!("{KEY_CE_PREFIX}{tag}");
            if let Some(ctor) = vm.syms.get(&ce_key).and_then(|s| vm.globals.get(&s)).copied() {
                if let Some(res) = try_invoke_ce_method(vm, ctor, recv, name, args, d)? {
                    return Ok(Some(res));
                }
            }
        }
    }
    Ok(None)
}

fn sync_dom_token_list_props(
    vm: &mut RegVm,
    obj: JsWord,
    doc: Option<&Document>,
    id: usize,
) -> Result<(), JsTrap> {
    let (len, val_str) = doc
        .and_then(|d| d.element(id))
        .map_or((0i32, String::new()), |e| (e.classes.len() as i32, e.classes.join(" ")));
    let vw = vm.alloc_str(val_str);
    vm.set_obj_prop_name(obj, "length", JsWord::from_int(len))?;
    vm.set_obj_prop_name(obj, "value", vw)?;
    Ok(())
}

pub(crate) fn make_dom_token_list(
    vm: &mut RegVm,
    eid: u32,
    doc: Option<&Document>,
) -> Result<JsWord, JsTrap> {
    let obj = alloc_web_obj(vm, "DOMTokenList", "DOMTokenList")?;
    vm.set_obj_prop_name(obj, KEY_CL_ELEM, JsWord::from_elem_id(eid))?;
    sync_dom_token_list_props(vm, obj, doc, eid as usize)?;
    Ok(obj)
}

pub(super) fn call_dom_token_list_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(eid) = vm.get_obj_prop_by_name(oid, KEY_CL_ELEM).and_then(|w| w.as_elem_id()) else { return Ok(JsWord::UNDEFINED); };
    let Some(d) = doc else {
        return Ok(match name {
            "contains" | "toggle" | "replace" => JsWord::FALSE,
            "item" => JsWord::NULL,
            _ => JsWord::UNDEFINED,
        });
    };
    let (id, a0) = (eid as usize, args.first().map(|&w| vm.format_word(w)).unwrap_or_default());
    match name {
        "add" | "remove" => {
            for &a in args {
                let t = vm.format_word(a);
                let _ = if name == "add" { d.class_list_add(id, &t) } else { d.class_list_remove(id, &t) };
            }
            sync_dom_token_list_props(vm, recv, Some(d), id)?;
            Ok(JsWord::UNDEFINED)
        }
        "toggle" => {
            let force = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map(|w| vm.is_truthy(w));
            let res = d.class_list_toggle(id, &a0, force);
            sync_dom_token_list_props(vm, recv, Some(d), id)?;
            Ok(JsWord::from_bool(res))
        }
        "replace" => {
            let old_tok = a0.trim();
            let new_raw = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
            let new_tok = new_raw.trim();
            if old_tok.is_empty()
                || new_tok.is_empty()
                || old_tok.bytes().any(|b| b.is_ascii_whitespace())
                || new_tok.bytes().any(|b| b.is_ascii_whitespace())
            {
                return Ok(JsWord::FALSE);
            }
            let Some(mut list) = d.element(id).map(|el| el.classes.clone()) else {
                return Ok(JsWord::FALSE);
            };
            let Some(pos) = list.iter().position(|c| c == old_tok) else {
                return Ok(JsWord::FALSE);
            };
            if old_tok != new_tok {
                if list.iter().any(|c| c == new_tok) {
                    list.remove(pos);
                } else if let Some(slot) = list.get_mut(pos) {
                    *slot = new_tok.to_string();
                }
                let _ = d.set_attr(id, "class", &list.join(" "));
                sync_dom_token_list_props(vm, recv, Some(d), id)?;
            }
            Ok(JsWord::TRUE)
        }
        "item" => {
            let raw_idx = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let idx_n = vm.to_num(raw_idx);
            let idx_opt = if idx_n.is_nan() || !idx_n.is_finite() {
                Some(0usize)
            } else if idx_n >= 0.0 && idx_n <= u32::MAX as f64 {
                Some(idx_n.trunc() as usize)
            } else {
                None
            };
            let out = idx_opt
                .and_then(|i| d.element(id).and_then(|el| el.classes.get(i)))
                .map_or(JsWord::NULL, |s| vm.alloc_str(s.clone()));
            Ok(out)
        }
        "contains" => Ok(JsWord::from_bool(d.class_list_contains(id, &a0))),
        "toString" => Ok(vm.alloc_str(d.element(id).map_or_else(String::new, |e| e.classes.join(" ")))),
        _ => Err(JsTrap::TypeError(format!("unknown DOMTokenList.{name}"))),
    }
}

