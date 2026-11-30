//! Element DOM method dispatch, Shadow DOM, classList/dataset/innerHTML, and event binding helpers for ZeroJS.

use crate::html_dom::{
    composed_event_path, event_prop_to_type, DirtyMask, Document, DomEventPhase,
    EventDispatchResult, EventTraceEntry, NodeId, SelectorPred, ShadowMode,
};
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::JsVal;
use crate::zero_js_vm::{EventBinding, ListenerTarget, ZeroJsVm};

impl ZeroJsVm {
    pub fn dispatch_event(
        &mut self,
        node_id: NodeId,
        event: &str,
        doc: &mut Document,
    ) -> Result<usize, JsTrap> {
        let low_ev = event.to_ascii_lowercase();
        let targets: Vec<ListenerTarget> = self
            .listeners
            .iter()
            .filter(|b| b.node_id == node_id && b.event == low_ev)
            .map(|b| b.handler.clone())
            .collect();
        let mut fired: usize = 0;
        for target in targets {
            let func_id = match target {
                ListenerTarget::Func(fid) => Some(fid),
                ListenerTarget::Named(ref name) => match self.load_var(name) {
                    Ok(JsVal::Func(fid)) => Some(fid),
                    _ => None,
                },
            };
            if let Some(fid) = func_id {
                if let Err(trap) = self.invoke_closure(fid, &[JsVal::Element(node_id)], doc) {
                    self.blocked_traps.push(trap.clone());
                    return Err(trap);
                }
                fired = fired.saturating_add(1);
            }
        }
        Ok(fired)
    }

    /// Dispatches an event along the Shadow-DOM-composed path (Target -> Bubble)
    /// for React/Meta synthetic root event delegation.
    pub fn dispatch_event_composed(
        &mut self,
        target: NodeId,
        event: &str,
        bubbles: bool,
        composed: bool,
        doc: &mut Document,
    ) -> Result<EventDispatchResult, JsTrap> {
        let path = composed_event_path(doc, target, composed);
        let mut result = EventDispatchResult::default();
        for (idx, &(nid, retarget)) in path.iter().enumerate() {
            if idx > 0 && !bubbles {
                break;
            }
            let phase = if idx == 0 {
                DomEventPhase::AtTarget
            } else {
                DomEventPhase::Bubbling
            };
            let fired_here = self.dispatch_event(nid, event, doc)?;
            if fired_here > 0 {
                result.fired = result.fired.saturating_add(fired_here);
                result.trace.push(EventTraceEntry {
                    node_id: nid,
                    phase,
                    retargeted_target: retarget,
                    handler_tag: event.to_ascii_lowercase(),
                });
            }
        }
        Ok(result)
    }

    pub(crate) fn call_element_method(
        &mut self,
        nid: NodeId,
        name: &str,
        args: &[JsVal],
        doc: &mut Document,
    ) -> Result<JsVal, JsTrap> {
        match name {
            "setText" => {
                let s = args.first().map(JsVal::to_display_string).unwrap_or_default();
                Ok(JsVal::Bool(doc.set_text_content(nid, &s)))
            }
            "getText" => Ok(JsVal::Str(doc.text_content(nid))),
            "setValue" => {
                let s = args.first().map(JsVal::to_display_string).unwrap_or_default();
                Ok(JsVal::Bool(doc.set_value(nid, &s)))
            }
            "getValue" => Ok(JsVal::Str(doc.get_value(nid).unwrap_or("").to_string())),
            "setStyle" => {
                let k = args.first().map(JsVal::to_display_string).unwrap_or_default();
                let v = args.get(1).map(JsVal::to_display_string).unwrap_or_default();
                let ok = doc.set_inline_style(nid, &k, &v);
                if ok { doc.mark_dirty(DirtyMask::STYLE.union(DirtyMask::LAYOUT)); }
                Ok(JsVal::Bool(ok))
            }
            "setAttribute" => {
                let k = args.first().map(JsVal::to_display_string).unwrap_or_default();
                let v = args.get(1).map(JsVal::to_display_string).unwrap_or_default();
                Ok(JsVal::Bool(doc.set_attr(nid, &k, &v)))
            }
            "getAttribute" => {
                let k = args.first().map(JsVal::to_display_string).unwrap_or_default();
                Ok(doc.get_attr(nid, &k).map_or(JsVal::Null, |s| JsVal::Str(s.to_string())))
            }
            "removeAttribute" => {
                let k = args.first().map(JsVal::to_display_string).unwrap_or_default();
                Ok(JsVal::Bool(doc.remove_attr(nid, &k)))
            }
            "hasAttribute" => {
                let k = args.first().map(JsVal::to_display_string).unwrap_or_default();
                Ok(JsVal::Bool(doc.has_attr(nid, &k)))
            }
            "classListAdd" => {
                let tok = args.first().map(JsVal::to_display_string).unwrap_or_default();
                Ok(JsVal::Bool(doc.class_list_add(nid, &tok)))
            }
            "classListRemove" => {
                let tok = args.first().map(JsVal::to_display_string).unwrap_or_default();
                Ok(JsVal::Bool(doc.class_list_remove(nid, &tok)))
            }
            "classListToggle" => {
                let tok = args.first().map(JsVal::to_display_string).unwrap_or_default();
                let force = args.get(1).map(JsVal::is_truthy);
                Ok(JsVal::Bool(doc.class_list_toggle(nid, &tok, force)))
            }
            "classListContains" => {
                let tok = args.first().map(JsVal::to_display_string).unwrap_or_default();
                Ok(JsVal::Bool(doc.class_list_contains(nid, &tok)))
            }
            "setDataset" => {
                let k = args.first().map(JsVal::to_display_string).unwrap_or_default();
                let v = args.get(1).map(JsVal::to_display_string).unwrap_or_default();
                Ok(JsVal::Bool(doc.dataset_set(nid, &k, &v)))
            }
            "getDataset" => {
                let k = args.first().map(JsVal::to_display_string).unwrap_or_default();
                Ok(doc
                    .dataset_get(nid, &k)
                    .map_or(JsVal::Null, |s| JsVal::Str(s.to_string())))
            }
            "deleteDataset" => {
                let k = args.first().map(JsVal::to_display_string).unwrap_or_default();
                Ok(JsVal::Bool(doc.dataset_delete(nid, &k)))
            }
            "setInnerHTML" => {
                let html = args.first().map(JsVal::to_display_string).unwrap_or_default();
                let mask = doc.set_inner_html(nid, &html)?;
                Ok(JsVal::Bool(!mask.is_empty()))
            }
            "getInnerHTML" => Ok(JsVal::Str(doc.get_inner_html(nid))),
            "attachShadow" => {
                let mode = self.parse_shadow_mode(args.first());
                let sr = doc.attach_shadow(nid, mode)?;
                Ok(JsVal::Element(sr))
            }
            "shadowRoot" => Ok(doc
                .shadow_root_of(nid)
                .map_or(JsVal::Null, JsVal::Element)),
            "assignedNodes" => {
                let items: Vec<JsVal> = doc
                    .assigned_nodes(nid)
                    .into_iter()
                    .map(JsVal::Element)
                    .collect();
                self.alloc_array(items)
            }
            "appendChild" => {
                let Some(&JsVal::Element(cid)) = args.first() else {
                    return Err(JsTrap::TypeError("appendChild requires DOM element".to_string()));
                };
                let _ = doc.insert_before(nid, cid, None)?;
                Ok(JsVal::Element(cid))
            }
            "insertBefore" => {
                let Some(&JsVal::Element(cid)) = args.first() else {
                    return Err(JsTrap::TypeError("insertBefore requires DOM element".to_string()));
                };
                let ref_child = match args.get(1) {
                    Some(&JsVal::Element(rid)) => Some(rid),
                    Some(JsVal::Null) | None => None,
                    _ => {
                        return Err(JsTrap::TypeError(
                            "insertBefore reference must be element or null".to_string(),
                        ));
                    }
                };
                let _ = doc.insert_before(nid, cid, ref_child)?;
                Ok(JsVal::Element(cid))
            }
            "removeChild" => {
                let Some(&JsVal::Element(cid)) = args.first() else {
                    return Err(JsTrap::TypeError("removeChild requires DOM element".to_string()));
                };
                let _ = doc.remove_child(nid, cid)?;
                Ok(JsVal::Element(cid))
            }
            "replaceChild" => {
                let (Some(&JsVal::Element(new_id)), Some(&JsVal::Element(old_id))) =
                    (args.first(), args.get(1))
                else {
                    return Err(JsTrap::TypeError(
                        "replaceChild requires (newChild, oldChild) elements".to_string(),
                    ));
                };
                let _ = doc.replace_child(nid, new_id, old_id)?;
                Ok(JsVal::Element(old_id))
            }
            "cloneNode" => {
                let deep = args.first().is_some_and(JsVal::is_truthy);
                let cloned = doc.clone_node(nid, deep)?;
                Ok(JsVal::Element(cloned))
            }
            "addEventListener" => {
                let ev = args
                    .first()
                    .map(JsVal::to_display_string)
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                let handler = match args.get(1) {
                    Some(JsVal::Func(fid)) => ListenerTarget::Func(*fid),
                    Some(JsVal::Str(fname)) => ListenerTarget::Named(fname.clone()),
                    _ => {
                        return Err(JsTrap::TypeError(
                            "addEventListener requires closure or function name".to_string(),
                        ));
                    }
                };
                self.listeners.push(EventBinding { node_id: nid, event: ev, handler });
                Ok(JsVal::Bool(true))
            }
            "querySelector" => {
                let s = args.first().map(JsVal::to_display_string).unwrap_or_default();
                Ok(doc.query_selector_in(nid, &s).map_or(JsVal::Null, JsVal::Element))
            }
            "querySelectorAll" | "getElementsByTagName" | "getElementsByClassName" => {
                let q = args.first().map(JsVal::to_display_string).unwrap_or_default();
                let pred = match name { "querySelectorAll" => SelectorPred::Css(&q), "getElementsByTagName" => SelectorPred::Tag(&q), _ => SelectorPred::Class(&q) };
                self.alloc_array(doc.match_subtree(nid, pred, false).into_iter().map(JsVal::Element).collect())
            }
            "onload" | "onerror" | "onclick" | "oninput" => Ok(JsVal::Bool(self.set_element_event_handler(nid, name, args.first().unwrap_or(&JsVal::Null), doc)?)),
            _ => Err(JsTrap::TypeError(format!("unknown element method: {name}"))),
        }
    }

    pub fn set_element_event_handler(&mut self, nid: NodeId, prop: &str, val: &JsVal, doc: &mut Document) -> Result<bool, JsTrap> {
        let Some(ev) = event_prop_to_type(prop) else { return Ok(false); };
        self.listeners.retain(|b| !(b.node_id == nid && b.event == ev));
        let (bind, tag) = match val {
            JsVal::Null => (None, None),
            JsVal::Func(fid) => (Some(ListenerTarget::Func(*fid)), Some("fn")),
            JsVal::Str(s) => (Some(ListenerTarget::Named(s.clone())), Some(s.as_str())),
            _ => return Err(JsTrap::TypeError(format!("{prop} requires closure, function name, or null"))),
        };
        if let Some(handler) = bind { self.listeners.push(EventBinding { node_id: nid, event: ev.to_string(), handler }); }
        let _ = doc.set_inline_event_handler(nid, prop, tag);
        Ok(true)
    }

    fn parse_shadow_mode(&self, arg: Option<&JsVal>) -> ShadowMode {
        match arg {
            Some(JsVal::Str(s)) if s.trim().eq_ignore_ascii_case("closed") => ShadowMode::Closed,
            Some(JsVal::Obj(oid)) => {
                let mode_str = self
                    .objects
                    .get(*oid)
                    .and_then(|m| m.get("mode"))
                    .map(JsVal::to_display_string)
                    .unwrap_or_default();
                if mode_str.trim().eq_ignore_ascii_case("closed") {
                    ShadowMode::Closed
                } else {
                    ShadowMode::Open
                }
            }
            _ => ShadowMode::Open,
        }
    }

    pub(crate) fn alloc_array(&mut self, items: Vec<JsVal>) -> Result<JsVal, JsTrap> {
        self.check_heap()?;
        let id = self.arrays.len();
        self.arrays.push(items);
        Ok(JsVal::Array(id))
    }

    pub(crate) fn alloc_object(
        &mut self,
        keys: &[String],
        vals: Vec<JsVal>,
    ) -> Result<JsVal, JsTrap> {
        use crate::zero_js_ast::is_forbidden_prop;
        use std::collections::BTreeMap;
        self.check_heap()?;
        let mut map = BTreeMap::new();
        for (k, v) in keys.iter().zip(vals.into_iter()) {
            if is_forbidden_prop(k) {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            map.insert(k.clone(), v);
        }
        let id = self.objects.len();
        self.objects.push(map);
        Ok(JsVal::Obj(id))
    }

    pub(crate) fn alloc_closure(&mut self, pid: usize) -> Result<JsVal, JsTrap> {
        use crate::zero_js_vm::Closure;
        self.check_heap()?;
        let proto = self
            .protos
            .get(pid)
            .cloned()
            .ok_or_else(|| JsTrap::RuntimeError("invalid func proto".to_string()))?;
        let id = self.closures.len();
        let captured = self.envs.iter().skip(1).cloned().collect();
        self.closures.push(Closure { proto, captured });
        Ok(JsVal::Func(id))
    }
}
