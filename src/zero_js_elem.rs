//! Element DOM method dispatch and event binding helpers for ZeroJS.

use crate::html_dom::{Document, NodeId};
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
                Ok(JsVal::Bool(doc.set_inline_style(nid, &k, &v)))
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
            "appendChild" => {
                let Some(&JsVal::Element(cid)) = args.first() else {
                    return Err(JsTrap::TypeError("appendChild requires DOM element".to_string()));
                };
                let mut cur = Some(nid);
                for _ in 0..512 {
                    let Some(anc) = cur else { break };
                    if anc == cid {
                        return Err(JsTrap::TypeError("appendChild cycle rejected".to_string()));
                    }
                    cur = doc.node(anc).and_then(|n| n.parent);
                }
                if !doc.append_child(nid, cid) {
                    return Err(JsTrap::TypeError("appendChild failed".to_string()));
                }
                Ok(JsVal::Element(cid))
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
            _ => Err(JsTrap::TypeError(format!("unknown element method: {name}"))),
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
