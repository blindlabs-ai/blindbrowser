//! `CustomElementRegistry` (`define`, `get`, `whenDefined`, `upgrade`) and reaction queue.

use crate::constants::webapi::{KEY_CE_PREFIX, KEY_CE_WAITERS};
use super::webapi_events::get_obj_str_prop;
use super::webapi_fetch::ensure_global_arr_id;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

pub(super) fn is_callable_word(w: JsWord) -> bool {
    w.as_func_id().is_some() || w.as_nat_id().is_some() || w.as_class_id().is_some()
}

pub(super) fn try_invoke_ce_method(
    vm: &mut RegVm,
    ctor: JsWord,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    if let Some(cid) = ctor.as_class_id() {
        let sym = vm.syms.intern(name);
        if let Some(pid) = vm.lookup_class_method(cid, sym) {
            return Ok(Some(vm.exec_class_frame(pid, recv, args, doc)?));
        }
    }
    let mut cur = vm.resolve_proto_prop_mut(ctor)?.and_then(|w| w.as_obj_id());
    for _ in 0..32 {
        let Some(oid) = cur else { break };
        let Some(o) = vm.objects.get(oid as usize) else { break };
        if o.proto_tier == crate::nanbox::ProtoTier::PrimordialCore {
            break;
        }
        let next_proto = o.proto;
        if let Some(m) = vm.get_obj_prop_by_name(oid, name) {
            let is_tearoff = m.as_nat_id().is_some_and(|nid| {
                matches!(vm.native_fns.get(nid as usize), Some(crate::reg_vm::NativeFn::ProtoTearOff { .. }))
            });
            if !is_tearoff && is_callable_word(m) {
                return Ok(Some(vm.call_word(m, recv, args, doc.as_deref_mut())?));
            }
        }
        cur = next_proto;
    }
    Ok(None)
}

pub(crate) fn flush_ce_reactions_opt(
    vm: &mut RegVm,
    mut doc: Option<&mut Document>,
) -> Result<usize, JsTrap> {
    let mut total: usize = 0;
    for _ in 0..32 {
        let events = vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
            Ok(d.custom_elements.take_events())
        })?;
        if events.is_empty() {
            break;
        }
        for ev in events {
            let key = format!("{KEY_CE_PREFIX}{}", ev.tag);
            let Some(ctor) = vm.syms.get(&key).and_then(|s| vm.globals.get(&s)).copied() else {
                continue;
            };
            let elem_w = JsWord::from_elem_id(ev.node_id as u32);
            match ev.kind {
                crate::html_dom::dom_shadow::CustomElementEventKind::Upgraded => {
                    total = total.saturating_add(1);
                    match doc.as_deref_mut() {
                        Some(d) => {
                            let _ = vm.construct_custom_element(ctor, elem_w, d)?;
                        }
                        None => {
                            if ctor.as_class_id().is_some() {
                                let prev_len = vm.ce_construct_stack.len();
                                vm.ce_construct_stack.push(elem_w);
                                let res = vm.new_call(ctor, &[], None);
                                vm.ce_construct_stack.truncate(prev_len);
                                let _ = res?;
                            } else if is_callable_word(ctor) {
                                let _ = vm.call_word(ctor, elem_w, &[], None)?;
                            }
                        }
                    }
                    let pairs = vm.with_doc_ref(doc.as_deref(), |_vm, d| {
                        let mut out = Vec::new();
                        if let Some(obs_attrs) =
                            d.custom_elements.get(&ev.tag).map(|def| def.observed_attrs.clone())
                        {
                            for attr_name in obs_attrs {
                                if let Some(cur_val) =
                                    d.get_attr(ev.node_id, &attr_name).map(str::to_string)
                                {
                                    out.push((attr_name, cur_val));
                                }
                            }
                        }
                        Ok(out)
                    })?;
                    for (attr_name, cur_val) in pairs {
                        let aw = vm.alloc_str(attr_name);
                        let vw = vm.alloc_str(cur_val);
                        let _ = try_invoke_ce_method(
                            vm,
                            ctor,
                            elem_w,
                            "attributeChangedCallback",
                            &[aw, JsWord::NULL, vw],
                            doc.as_deref_mut(),
                        )?;
                    }
                }
                crate::html_dom::dom_shadow::CustomElementEventKind::Connected => {
                    total = total.saturating_add(1);
                    let _ = try_invoke_ce_method(
                        vm,
                        ctor,
                        elem_w,
                        "connectedCallback",
                        &[],
                        doc.as_deref_mut(),
                    )?;
                }
                crate::html_dom::dom_shadow::CustomElementEventKind::Disconnected => {
                    total = total.saturating_add(1);
                    let _ = try_invoke_ce_method(
                        vm,
                        ctor,
                        elem_w,
                        "disconnectedCallback",
                        &[],
                        doc.as_deref_mut(),
                    )?;
                }
                crate::html_dom::dom_shadow::CustomElementEventKind::AttributeChanged {
                    name,
                    old_value,
                    new_value,
                } => {
                    total = total.saturating_add(1);
                    let nw = vm.alloc_str(name);
                    let ow = old_value.map_or(JsWord::NULL, |s| vm.alloc_str(s));
                    let vw = new_value.map_or(JsWord::NULL, |s| vm.alloc_str(s));
                    let _ = try_invoke_ce_method(
                        vm,
                        ctor,
                        elem_w,
                        "attributeChangedCallback",
                        &[nw, ow, vw],
                        doc.as_deref_mut(),
                    )?;
                }
            }
        }
    }
    Ok(total)
}

pub(super) fn call_custom_elements_method(
    vm: &mut RegVm,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let raw_tag = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    let tag = raw_tag.trim().to_ascii_lowercase();
    let key = format!("{KEY_CE_PREFIX}{tag}");
    match name {
        "define" => {
            if !crate::html_dom::dom_shadow::CustomElementRegistry::is_valid_name(&tag) {
                return Err(JsTrap::TypeError(format!("invalid custom element name: {tag}")));
            }
            let ctor = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            if !is_callable_word(ctor) {
                return Err(JsTrap::TypeError("customElements.define ctor must be callable".to_string()));
            }
            let sym = vm.syms.intern(&key);
            if vm.globals.contains_key(&sym) {
                return Err(super::webapi_media::throw_dom_exception(
                    vm,
                    "NotSupportedError",
                    format!("custom element already defined: {tag}"),
                ));
            }
            if vm
                .globals
                .iter()
                .any(|(&s, &w)| w == ctor && vm.syms.resolve(s).starts_with(KEY_CE_PREFIX))
            {
                return Err(super::webapi_media::throw_dom_exception(
                    vm,
                    "NotSupportedError",
                    format!("constructor already defined for custom element: {tag}"),
                ));
            }
            let mut observed_attrs = Vec::new();
            if let Ok(oa_w) = vm.get_prop_by_name_val(ctor, "observedAttributes", doc.as_deref_mut()) {
                if let Some(aid) = oa_w.as_arr_id() {
                    if let Some(items) = vm.arrays.get(aid as usize) {
                        for &w in items {
                            observed_attrs.push(vm.format_word(w).trim().to_ascii_lowercase());
                        }
                    }
                }
            }
            vm.globals.insert(sym, ctor);
            if let Some(w_aid) = vm.syms.get(KEY_CE_WAITERS).and_then(|s| vm.globals.get(&s)).and_then(|w| w.as_arr_id()) {
                let snap = vm.arrays.get(w_aid as usize).cloned().unwrap_or_default();
                let mut remaining = Vec::with_capacity(snap.len());
                for w in snap {
                    let hit = w.as_obj_id().is_some_and(|oid| {
                        get_obj_str_prop(vm, oid, "tag").as_deref() == Some(tag.as_str())
                    });
                    if hit {
                        if let Some(pid) = w.as_obj_id().and_then(|oid| vm.get_obj_prop_by_name(oid, "pid")).and_then(|v| v.as_prom_id()) {
                            vm.settle_promise(pid, false, ctor)?;
                        }
                    } else {
                        remaining.push(w);
                    }
                }
                if let Some(arr) = vm.arrays.get_mut(w_aid as usize) {
                    *arr = remaining;
                }
            }
            vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                let _ = d.define_custom_element(crate::html_dom::dom_shadow::CustomElementDef {
                    name: tag.clone(),
                    ctor_tag: tag,
                    observed_attrs,
                    shadow_template_html: None,
                    shadow_mode: None,
                })?;
                Ok(())
            })?;
            let _ = flush_ce_reactions_opt(vm, doc)?;
            Ok(JsWord::UNDEFINED)
        }
        "get" => {
            let val = vm.syms.get(&key).and_then(|s| vm.globals.get(&s)).copied();
            Ok(val.unwrap_or(JsWord::UNDEFINED))
        }
        "whenDefined" => {
            if !crate::html_dom::dom_shadow::CustomElementRegistry::is_valid_name(&tag) {
                return Err(JsTrap::TypeError(format!("invalid custom element name: {tag}")));
            }
            if let Some(val) = vm.syms.get(&key).and_then(|s| vm.globals.get(&s)).copied() {
                return vm.make_resolved_promise(val);
            }
            vm.with_doc_mut(doc, |_vm, d| {
                let _ = d.when_custom_element_defined(&tag)?;
                Ok(())
            })?;
            let pid = vm.make_pending_promise()?;
            vm.pin_prom(pid);
            let reg_res = (|| -> Result<(), JsTrap> {
                let w_aid = ensure_global_arr_id(vm, KEY_CE_WAITERS)?;
                let entry = vm.alloc_obj(None)?;
                let tw = vm.alloc_str(tag);
                vm.set_own_slot_name(entry, "tag", tw)?;
                vm.set_own_slot_name(entry, "pid", JsWord::from_prom_id(pid))?;
                if let Some(arr) = vm.arrays.get_mut(w_aid as usize) {
                    arr.push(entry);
                }
                Ok(())
            })();
            vm.unpin_prom(pid);
            reg_res?;
            Ok(JsWord::from_prom_id(pid))
        }
        "upgrade" => {
            if let Some(eid) = args.first().and_then(|w| w.as_elem_id()) {
                vm.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                    crate::html_dom::dom_shadow::upgrade_subtree_custom_elements(d, eid as usize);
                    Ok(())
                })?;
                let _ = flush_ce_reactions_opt(vm, doc)?;
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown CustomElementRegistry.{name}"))),
    }
}

