//! Environment, object/array access, closure invocation, and host method dispatch.

use crate::html_dom::Document;
use crate::zero_js_ast::{is_forbidden_global, is_forbidden_prop, JsTrap};
use crate::zero_js_dom::{
    eval_document_method, eval_fetch_call, eval_math_method, HostTag, JsVal,
};
use crate::zero_js_vm::{Binding, EnvFrame, ZeroJsVm};
use std::collections::BTreeMap;

impl ZeroJsVm {
    pub(crate) fn load_var(&self, name: &str) -> Result<JsVal, JsTrap> {
        if is_forbidden_global(name) {
            return Err(JsTrap::DynamicCodeForbidden);
        }
        for frame in self.envs.iter().rev() {
            if let Some(b) = frame.vars.get(name) {
                return Ok(b.val.clone());
            }
        }
        Err(JsTrap::RuntimeError(format!("undefined variable: {name}")))
    }

    pub(crate) fn store_var(&mut self, name: &str, val: JsVal) -> Result<(), JsTrap> {
        for frame in self.envs.iter_mut().rev() {
            if let Some(b) = frame.vars.get_mut(name) {
                if b.is_const {
                    return Err(JsTrap::TypeError(format!("cannot reassign const {name}")));
                }
                b.val = val;
                return Ok(());
            }
        }
        Err(JsTrap::RuntimeError(format!("cannot assign undeclared var: {name}")))
    }

    pub(crate) fn get_prop(&self, obj: &JsVal, prop: &str, doc: &Document) -> Result<JsVal, JsTrap> {
        if is_forbidden_prop(prop) {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        match obj {
            JsVal::Obj(id) => Ok(self
                .objects
                .get(*id)
                .and_then(|m| m.get(prop))
                .cloned()
                .unwrap_or(JsVal::Null)),
            JsVal::Array(id) if prop == "length" => {
                Ok(JsVal::Num(self.arrays.get(*id).map_or(0, Vec::len) as f64))
            }
            JsVal::Str(s) if prop == "length" => Ok(JsVal::Num(s.chars().count() as f64)),
            JsVal::Host(HostTag::Document) if prop == "body" => {
                let body_id = doc
                    .nodes
                    .iter()
                    .find(|n| doc.element(n.id).is_some_and(|e| e.tag == "body"))
                    .map(|n| n.id)
                    .unwrap_or(doc.root);
                Ok(JsVal::Element(body_id))
            }
            JsVal::Element(nid) => match prop {
                "textContent" => Ok(JsVal::Str(doc.text_content(*nid))),
                "value" => Ok(JsVal::Str(doc.get_value(*nid).unwrap_or("").to_string())),
                "id" => Ok(JsVal::Str(doc.get_attr(*nid, "id").unwrap_or("").to_string())),
                "className" => Ok(JsVal::Str(doc.get_attr(*nid, "class").unwrap_or("").to_string())),
                "src" => Ok(JsVal::Str(doc.get_attr(*nid, "src").unwrap_or("").to_string())),
                "tagName" => Ok(JsVal::Str(
                    doc.element(*nid).map(|e| e.tag.to_ascii_uppercase()).unwrap_or_default(),
                )),
                _ => Ok(JsVal::Null),
            },
            _ => Ok(JsVal::Null),
        }
    }

    pub(crate) fn set_prop(
        &mut self,
        obj: &JsVal,
        prop: &str,
        val: JsVal,
        doc: &mut Document,
    ) -> Result<(), JsTrap> {
        if is_forbidden_prop(prop) {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        if let JsVal::Element(nid) = obj {
            let s = val.to_display_string();
            match prop {
                "textContent" => {
                    let _ = doc.set_text_content(*nid, &s);
                    return Ok(());
                }
                "value" => {
                    let _ = doc.set_value(*nid, &s);
                    return Ok(());
                }
                "id" => {
                    let _ = doc.set_attr(*nid, "id", &s);
                    return Ok(());
                }
                "className" => {
                    let _ = doc.set_attr(*nid, "class", &s);
                    return Ok(());
                }
                "src" => {
                    let _ = doc.set_attr(*nid, "src", &s);
                    return Ok(());
                }
                _ => {
                    return Err(JsTrap::TypeError(format!("unsupported element property: {prop}")));
                }
            }
        }
        let JsVal::Obj(id) = obj else {
            return Err(JsTrap::TypeError("property assignment requires object".to_string()));
        };
        let map = self
            .objects
            .get_mut(*id)
            .ok_or_else(|| JsTrap::RuntimeError("dangling object handle".to_string()))?;
        map.insert(prop.to_string(), val);
        Ok(())
    }

    pub(crate) fn get_index(
        &self,
        obj: &JsVal,
        idx: &JsVal,
        doc: &Document,
    ) -> Result<JsVal, JsTrap> {
        match obj {
            JsVal::Obj(_) | JsVal::Element(_) | JsVal::Host(HostTag::Document) => {
                self.get_prop(obj, &idx.to_display_string(), doc)
            }
            JsVal::Array(id) => {
                let n = idx.as_num();
                if n < 0.0 || n.is_nan() {
                    return Ok(JsVal::Null);
                }
                Ok(self
                    .arrays
                    .get(*id)
                    .and_then(|a| a.get(n as usize))
                    .cloned()
                    .unwrap_or(JsVal::Null))
            }
            _ => Ok(JsVal::Null),
        }
    }

    pub(crate) fn set_index(
        &mut self,
        obj: &JsVal,
        idx: &JsVal,
        val: JsVal,
        doc: &mut Document,
    ) -> Result<(), JsTrap> {
        match obj {
            JsVal::Obj(_) | JsVal::Element(_) => self.set_prop(obj, &idx.to_display_string(), val, doc),
            JsVal::Array(id) => {
                let n = idx.as_num();
                if n < 0.0 || n.is_nan() {
                    return Err(JsTrap::TypeError("invalid array index".to_string()));
                }
                let ui = n as usize;
                if ui >= self.policy.max_heap_objects {
                    return Err(JsTrap::HeapLimitExceeded);
                }
                let arr = self
                    .arrays
                    .get_mut(*id)
                    .ok_or_else(|| JsTrap::RuntimeError("dangling array handle".to_string()))?;
                while arr.len() <= ui {
                    arr.push(JsVal::Null);
                }
                if let Some(slot) = arr.get_mut(ui) {
                    *slot = val;
                }
                Ok(())
            }
            _ => Err(JsTrap::TypeError("index assignment unsupported".to_string())),
        }
    }

    pub(crate) fn call_value(
        &mut self,
        callee: &JsVal,
        args: &[JsVal],
        doc: &mut Document,
    ) -> Result<JsVal, JsTrap> {
        match callee {
            JsVal::Func(fid) => self.invoke_closure(*fid, args, doc),
            JsVal::Host(HostTag::BlindFetch) => {
                eval_fetch_call(args, &self.policy.net, &self.fixtures, &mut self.egress_attempts)
            }
            _ => Err(JsTrap::TypeError("value is not callable".to_string())),
        }
    }

    pub(crate) fn invoke_closure(
        &mut self,
        fid: usize,
        args: &[JsVal],
        doc: &mut Document,
    ) -> Result<JsVal, JsTrap> {
        if self.call_depth >= self.policy.max_call_depth {
            return Err(JsTrap::CallDepthExceeded);
        }
        let closure = self
            .closures
            .get(fid)
            .cloned()
            .ok_or_else(|| JsTrap::RuntimeError("dangling closure handle".to_string()))?;
        self.call_depth = self.call_depth.saturating_add(1);
        let saved_tail: Vec<EnvFrame> = self.envs.drain(1..).collect();
        let cap_len = closure.captured.len();
        for cap in closure.captured {
            self.envs.push(cap);
        }
        let mut call_frame = BTreeMap::new();
        for (idx, pname) in closure.proto.params.iter().enumerate() {
            let val = args.get(idx).cloned().unwrap_or(JsVal::Null);
            call_frame.insert(pname.clone(), Binding { val, is_const: false });
        }
        self.envs.push(EnvFrame { vars: call_frame });
        let result = self.exec_ops(&closure.proto.ops, doc);
        let cap_end = 1usize.saturating_add(cap_len).min(self.envs.len());
        let updated_captured: Vec<EnvFrame> = self.envs.drain(1..cap_end).collect();
        self.envs.truncate(1);
        self.envs.extend(saved_tail);
        if let Some(slot) = self.closures.get_mut(fid) {
            if slot.captured.len() == updated_captured.len() {
                slot.captured = updated_captured;
            }
        }
        self.call_depth = self.call_depth.saturating_sub(1);
        result
    }

    pub(crate) fn call_method(
        &mut self,
        recv: &JsVal,
        name: &str,
        args: &[JsVal],
        doc: &mut Document,
    ) -> Result<JsVal, JsTrap> {
        if is_forbidden_prop(name) {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        match recv {
            JsVal::Host(HostTag::Math) => eval_math_method(name, args),
            JsVal::Host(HostTag::Document) => eval_document_method(name, args, doc),
            JsVal::Host(HostTag::Console) if name == "log" => {
                let line = args.iter().map(JsVal::to_display_string).collect::<Vec<String>>().join(" ");
                self.console_logs.push(line);
                Ok(JsVal::Null)
            }
            JsVal::Element(nid) => self.call_element_method(*nid, name, args, doc),
            JsVal::Array(id) if name == "push" => {
                self.check_heap()?;
                let val = args.first().cloned().unwrap_or(JsVal::Null);
                let arr = self
                    .arrays
                    .get_mut(*id)
                    .ok_or_else(|| JsTrap::RuntimeError("dangling array".to_string()))?;
                arr.push(val);
                Ok(JsVal::Num(arr.len() as f64))
            }
            JsVal::Str(s) => match name {
                "trim" => Ok(JsVal::Str(s.trim().to_string())),
                "toLowerCase" => Ok(JsVal::Str(s.to_ascii_lowercase())),
                "toUpperCase" => Ok(JsVal::Str(s.to_ascii_uppercase())),
                "includes" => {
                    let needle = args.first().map(JsVal::to_display_string).unwrap_or_default();
                    Ok(JsVal::Bool(s.contains(&needle)))
                }
                _ => Err(JsTrap::TypeError(format!("unknown string method: {name}"))),
            },
            JsVal::Obj(_) => {
                let func = self.get_prop(recv, name, doc)?;
                self.call_value(&func, args, doc)
            }
            _ => Err(JsTrap::TypeError(format!("cannot call method {name}"))),
        }
    }
}
