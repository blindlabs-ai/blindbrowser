//! DOM Node/Element/SubDocument method dispatch extracted from std_methods.

use crate::constants::vm_sentinels::MAX_DOM_NODES;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

use super::dom_events_fetch::{
    apply_char_data_method, coerce_child_args, dispatch_dom_event,
    doc_create_and_upgrade_element_opt, doc_create_xml_element_checked, doc_root_node_opts,
    elem_append_prepend_coerced, elem_sibling_mutate_coerced, elems_to_arr, register_listener,
    remove_listener,
};

pub(super) fn is_elem_webapi_native_method(name: &str) -> bool {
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

fn coerce_opt_str(
    vm: &mut RegVm,
    w: Option<JsWord>,
    doc: Option<&mut Document>,
) -> Result<String, JsTrap> {
    match w {
        Some(val) => vm.to_string_word(val, doc),
        None => Ok(String::new()),
    }
}

fn try_call_subdoc_method(
    vm: &mut RegVm,
    eid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    match name {
        "createElement" => {
            let arg = coerce_opt_str(vm, args.first().copied(), doc.as_deref_mut())?;
            let is_xml = doc.as_deref().unwrap_or(&vm.detached_dom).is_xml_node(eid as usize);
            if is_xml {
                let w = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                    doc_create_xml_element_checked(d, &arg, true)
                })?;
                let _ = crate::reg_intrinsics::reg_webapi::flush_ce_reactions_opt(vm, doc)?;
                Ok(Some(w))
            } else {
                Ok(Some(doc_create_and_upgrade_element_opt(vm, doc, &arg, false, true)?))
            }
        }
        "createElementNS" => {
            let qname = coerce_opt_str(vm, args.get(1).copied(), doc.as_deref_mut())?;
            Ok(Some(doc_create_and_upgrade_element_opt(vm, doc, &qname, true, false)?))
        }
        "createTextNode" | "createComment" => {
            let arg = coerce_opt_str(vm, args.first().copied(), doc.as_deref_mut())?;
            let w = vm.with_doc_mut(doc, |_vm, d| {
                if d.nodes.len() >= MAX_DOM_NODES {
                    return Err(JsTrap::HeapLimitExceeded);
                }
                let nid = if name == "createTextNode" {
                    d.create_text(&arg)
                } else {
                    d.create_comment(&arg)
                };
                Ok(JsWord::from_elem_id(nid as u32))
            })?;
            Ok(Some(w))
        }
        "createDocumentFragment" => {
            let w = vm.with_doc_mut(doc, |_vm, d| {
                if d.nodes.len() >= MAX_DOM_NODES {
                    return Err(JsTrap::HeapLimitExceeded);
                }
                Ok(JsWord::from_elem_id(d.create_document_fragment() as u32))
            })?;
            Ok(Some(w))
        }
        "importNode" => {
            let deep = args.get(1).is_some_and(|&w| vm.is_truthy(w));
            if let Some(src_id) = args.first().and_then(|&w| w.as_elem_id()) {
                return Ok(Some(crate::reg_intrinsics::reg_webapi::clone_node_and_upgrade_opt(
                    vm,
                    doc,
                    src_id as usize,
                    deep,
                )?));
            }
            Ok(Some(args.first().copied().unwrap_or(JsWord::NULL)))
        }
        "adoptNode" => Ok(Some(args.first().copied().unwrap_or(JsWord::NULL))),
        "createTreeWalker" => Ok(Some(crate::reg_intrinsics::reg_webapi::make_tree_walker(
            vm,
            args,
            doc.as_deref(),
        )?)),
        "createRange" => Ok(Some(crate::reg_intrinsics::reg_webapi::make_document_range(vm, doc)?)),
        "createEvent" => {
            let ty = coerce_opt_str(vm, args.first().copied(), doc)?;
            Ok(Some(crate::reg_intrinsics::reg_webapi::make_created_event(vm, &ty)?))
        }
        "getElementById" => {
            let arg = coerce_opt_str(vm, args.first().copied(), doc.as_deref_mut())?;
            let w = vm.with_doc_ref(doc.as_deref(), |_vm, d| {
                Ok(d.get_element_by_id_in(eid as usize, &arg)
                    .map_or(JsWord::NULL, |id| JsWord::from_elem_id(id as u32)))
            })?;
            Ok(Some(w))
        }
        "getElementsByName" => {
            let arg = coerce_opt_str(vm, args.first().copied(), doc.as_deref_mut())?;
            let w = vm.with_doc_ref(doc.as_deref(), |vm, d| {
                elems_to_arr(
                    vm,
                    crate::reg_intrinsics::reg_webapi::collect_elements_by_name(
                        d,
                        eid as usize,
                        &arg,
                    ),
                )
            })?;
            Ok(Some(w))
        }
        "hasFocus" => Ok(Some(JsWord::FALSE)),
        "getSelection" | "elementFromPoint" => Ok(Some(JsWord::NULL)),
        "elementsFromPoint" | "getAnimations" => Ok(Some(vm.alloc_arr(Vec::new())?)),
        "write" | "writeln" => {
            vm.record_usecounter_host_stub_noop();
            Ok(Some(JsWord::UNDEFINED))
        }
        _ => Ok(None),
    }
}

pub(super) fn call_elem_std_method(
    vm: &mut RegVm,
    recv: JsWord,
    eid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if let Some(res) = crate::webapi::webapi_elem::elem_dispatch_attr_method(
        vm,
        doc.as_deref_mut(),
        eid,
        name,
        args,
    )? {
        return Ok(res);
    }
    let is_subdoc = doc.as_deref().unwrap_or(&vm.detached_dom).is_document_node(eid as usize);
    if is_subdoc {
        if let Some(res) = try_call_subdoc_method(vm, eid, name, args, doc.as_deref_mut())? {
            return Ok(res);
        }
    }
    let id = eid as usize;
    match name {
        "setText" => {
            let a0 = coerce_opt_str(vm, args.first().copied(), doc.as_deref_mut())?;
            vm.with_doc_mut(doc, |_vm, d| Ok(JsWord::from_bool(d.set_text_content(id, &a0))))
        }
        "getText" => vm.with_doc_ref(doc.as_deref(), |vm, d| {
            Ok(vm.alloc_str(
                d.comment_data(id)
                    .map_or_else(|| d.text_content(id), str::to_string),
            ))
        }),
        "appendData" | "deleteData" | "insertData" | "replaceData" | "substringData" => {
            let cur = vm.with_doc_ref(doc.as_deref(), |_vm, d| {
                if let Some(c) = d.comment_data(id) {
                    Ok(c.to_string())
                } else if matches!(
                    d.node(id).map(|n| &n.kind),
                    Some(crate::html_dom::NodeKind::Text(_))
                ) {
                    Ok(d.text_content(id))
                } else {
                    Err(JsTrap::TypeError(format!("unknown Element.{name}")))
                }
            })?;
            let (new_s, ret_s) = apply_char_data_method(vm, &cur, name, args)?;
            if let Some(s) = new_s {
                vm.with_doc_mut(doc, |_vm, d| {
                    let _ = d.set_text_content(id, &s);
                    Ok(())
                })?;
            }
            Ok(ret_s.map_or(JsWord::UNDEFINED, |s| vm.alloc_str(s)))
        }
        "setValue" => {
            let a0 = coerce_opt_str(vm, args.first().copied(), doc.as_deref_mut())?;
            vm.with_doc_mut(doc, |_vm, d| Ok(JsWord::from_bool(d.set_value(id, &a0))))
        }
        "getValue" => vm.with_doc_ref(doc.as_deref(), |vm, d| {
            Ok(vm.alloc_str(d.get_value(id).unwrap_or("").to_string()))
        }),
        "setStyle" => {
            let a0 = coerce_opt_str(vm, args.first().copied(), doc.as_deref_mut())?;
            vm.with_doc_mut(doc, |_vm, d| Ok(JsWord::from_bool(d.set_attr(id, "style", &a0))))
        }
        "getAttributeNames" => vm.with_doc_ref(doc.as_deref(), |vm, d| {
            let names: Vec<JsWord> = d.element(id).map_or_else(Vec::new, |e| {
                e.attrs.iter().map(|a| vm.alloc_str(a.name.clone())).collect()
            });
            vm.alloc_arr(names)
        }),
        "hasAttributes" => vm.with_doc_ref(doc.as_deref(), |_vm, d| {
            Ok(JsWord::from_bool(d.element(id).is_some_and(|e| !e.attrs.is_empty())))
        }),
        "isSameNode" | "isEqualNode" => Ok(JsWord::from_bool(args.first().copied() == Some(recv))),
        "hasChildNodes" => vm.with_doc_ref(doc.as_deref(), |_vm, d| {
            Ok(JsWord::from_bool(d.node(id).is_some_and(|n| !n.children.is_empty())))
        }),
        "getRootNode" => {
            let composed = args
                .first()
                .and_then(|w| w.as_obj_id())
                .and_then(|o| vm.get_obj_prop_by_name(o, "composed"))
                .is_some_and(|w| vm.is_truthy(w));
            vm.with_doc_ref(doc.as_deref(), |_vm, d| Ok(doc_root_node_opts(d, id, composed)))
        }
        "append" | "prepend" => {
            let coerced = coerce_child_args(vm, args, doc.as_deref_mut())?;
            let need_ce = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                elem_append_prepend_coerced(d, id, &coerced, name == "prepend");
                Ok(!d.custom_elements.is_empty())
            })?;
            if need_ce {
                let _ = crate::reg_intrinsics::reg_webapi::flush_ce_reactions_opt(vm, doc)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "before" | "after" | "replaceWith" => {
            let coerced = coerce_child_args(vm, args, doc.as_deref_mut())?;
            let need_ce = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                elem_sibling_mutate_coerced(d, id, &coerced, name);
                Ok(!d.custom_elements.is_empty())
            })?;
            if need_ce {
                let _ = crate::reg_intrinsics::reg_webapi::flush_ce_reactions_opt(vm, doc)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        "insertAdjacentHTML" | "insertAdjacentText" => Ok(JsWord::UNDEFINED),
        "insertAdjacentElement" => Ok(args.get(1).copied().unwrap_or(JsWord::NULL)),
        "getClientRects" => vm.alloc_arr(Vec::new()),
        "remove" => vm.with_doc_mut(doc, |_vm, d| {
            if let Some(pid) = d.node(id).and_then(|n| n.parent) {
                let _ = d.remove_child(pid, id);
            }
            Ok(JsWord::UNDEFINED)
        }),
        "removeChild" => {
            let cid = args.first().and_then(|w| w.as_elem_id()).ok_or_else(|| {
                JsTrap::TypeError("removeChild requires Element".to_string())
            })? as usize;
            vm.with_doc_mut(doc, |_vm, d| {
                let _ = d.remove_child(id, cid)?;
                Ok(JsWord::from_elem_id(cid as u32))
            })
        }
        "insertBefore" => {
            let new_id = args.first().and_then(|w| w.as_elem_id()).ok_or_else(|| {
                JsTrap::TypeError("insertBefore requires Element".to_string())
            })? as usize;
            let ref_id = args.get(1).and_then(|w| w.as_elem_id()).map(|x| x as usize);
            vm.with_doc_mut(doc, |_vm, d| {
                let _ = d.insert_before(id, new_id, ref_id)?;
                Ok(JsWord::from_elem_id(new_id as u32))
            })
        }
        "replaceChild" => {
            let new_id = args.first().and_then(|w| w.as_elem_id()).ok_or_else(|| {
                JsTrap::TypeError("replaceChild requires Element".to_string())
            })? as usize;
            let old_id = args.get(1).and_then(|w| w.as_elem_id()).ok_or_else(|| {
                JsTrap::TypeError("replaceChild requires old Element".to_string())
            })? as usize;
            vm.with_doc_mut(doc, |_vm, d| {
                let _ = d.replace_child(id, new_id, old_id)?;
                Ok(JsWord::from_elem_id(old_id as u32))
            })
        }
        "cloneNode" => {
            let deep = args.first().is_some_and(|&w| vm.is_truthy(w));
            crate::reg_intrinsics::reg_webapi::clone_node_and_upgrade_opt(vm, doc, id, deep)
        }
        "contains" => {
            let Some(target) = args
                .first()
                .and_then(|w| w.as_elem_id())
                .map(|x| x as usize)
            else {
                return Ok(JsWord::FALSE);
            };
            vm.with_doc_ref(doc.as_deref(), |_vm, d| {
                let mut cur = Some(target);
                let mut hops: usize = 0;
                while let Some(nid) = cur {
                    if nid == id {
                        return Ok(JsWord::TRUE);
                    }
                    hops = hops.saturating_add(1);
                    if hops >= 512 {
                        break;
                    }
                    cur = d.node(nid).and_then(|n| n.parent);
                }
                Ok(JsWord::FALSE)
            })
        }
        "matches"
        | "closest"
        | "querySelector"
        | "querySelectorAll"
        | "getElementsByTagName"
        | "getElementsByClassName" => {
            let a0 = coerce_opt_str(vm, args.first().copied(), doc.as_deref_mut())?;
            vm.with_doc_ref(doc.as_deref(), |vm, d| match name {
                "matches" => Ok(JsWord::from_bool(d.matches_selector(id, &a0))),
                "closest" => Ok(d
                    .closest_selector(id, &a0)
                    .map_or(JsWord::NULL, |nid| JsWord::from_elem_id(nid as u32))),
                "querySelector" => Ok(d
                    .query_selector_in(id, &a0)
                    .map_or(JsWord::NULL, |nid| JsWord::from_elem_id(nid as u32))),
                "querySelectorAll" => elems_to_arr(vm, d.query_selector_all_in(id, &a0)),
                "getElementsByTagName" => {
                    elems_to_arr(vm, d.get_elements_by_tag_name_in(id, &a0))
                }
                "getElementsByClassName" => {
                    elems_to_arr(vm, d.get_elements_by_class_name_in(id, &a0))
                }
                _ => unreachable!(),
            })
        }
        "pause" => {
            vm.set_elem_expando_by_name(eid, "paused", JsWord::TRUE)?;
            Ok(JsWord::UNDEFINED)
        }
        "load" | "focus" | "blur" | "scrollIntoView" | "scrollTo" | "scroll" => {
            Ok(JsWord::UNDEFINED)
        }
        "click" => {
            let ev = crate::reg_intrinsics::reg_webapi::make_created_event(vm, "MouseEvent")?;
            let ty = vm.alloc_str("click".to_string());
            vm.set_obj_prop_name(ev, "type", ty)?;
            vm.set_obj_prop_name(ev, "bubbles", JsWord::TRUE)?;
            vm.set_obj_prop_name(ev, "cancelable", JsWord::TRUE)?;
            let _ = dispatch_dom_event(vm, id, JsWord::from_elem_id(eid), ev, doc)?;
            Ok(JsWord::UNDEFINED)
        }
        "play" => {
            vm.set_elem_expando_by_name(eid, "paused", JsWord::FALSE)?;
            vm.make_resolved_promise(JsWord::UNDEFINED)
        }
        "getBoundingClientRect" => vm.with_doc_ref(doc.as_deref(), |vm, d| {
            let (x, y, w, h) = vm.elem_layout_rect(d, id);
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
        }),
        "canPlayType" => {
            let a0 = coerce_opt_str(vm, args.first().copied(), doc)?;
            let r = vm.host_env.decoder_caps.can_play_type(&a0);
            Ok(vm.alloc_str(r.to_string()))
        }
        "appendChild" => {
            let cid = args.first().and_then(|w| w.as_elem_id()).ok_or_else(|| {
                JsTrap::TypeError("appendChild requires Element".to_string())
            })? as usize;
            vm.with_doc_mut(doc, |_vm, d| {
                let mut cur = Some(id);
                let mut hops: usize = 0;
                while let Some(nid) = cur {
                    if nid == cid {
                        return Err(JsTrap::TypeError("appendChild cycle detected".to_string()));
                    }
                    hops = hops.saturating_add(1);
                    if hops >= 512 {
                        return Err(JsTrap::TypeError(
                            "appendChild ancestor depth exceeded".to_string(),
                        ));
                    }
                    cur = d.node(nid).and_then(|n| n.parent);
                }
                if !d.append_child(id, cid) {
                    return Err(JsTrap::TypeError("appendChild failed".to_string()));
                }
                Ok(JsWord::from_elem_id(cid as u32))
            })
        }
        "addEventListener" => {
            let a0 = coerce_opt_str(vm, args.first().copied(), doc)?;
            let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            register_listener(vm, id, &a0, handler, args.get(2).copied());
            Ok(JsWord::UNDEFINED)
        }
        "removeEventListener" => {
            let a0 = coerce_opt_str(vm, args.first().copied(), doc)?;
            let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            remove_listener(vm, id, &a0, handler, args.get(2).copied());
            Ok(JsWord::UNDEFINED)
        }
        "dispatchEvent" => {
            let ev = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let ok = dispatch_dom_event(vm, id, recv, ev, doc)?;
            Ok(JsWord::from_bool(ok))
        }
        _ => Err(JsTrap::TypeError(format!("unknown Element.{name}"))),
    }
}
