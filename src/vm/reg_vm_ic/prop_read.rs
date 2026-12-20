use crate::constants::vm_sentinels::MAX_PROXY_DEPTH;
use crate::html_dom::Document;
use crate::nanbox::{JsWord, SymId};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;
use super::types::ProxyTrapLookup;

impl RegVm {
    pub(crate) fn get_prop_by_name_val(
        &mut self,
        obj: JsWord,
        prop_name: &str,
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        self.get_prop_by_name_depth(obj, prop_name, doc, 0)
    }

    fn lookup_accessor_chain(&self, oid: u32, sym: SymId) -> Option<(JsWord, JsWord)> {
        let mut cur = Some(oid);
        for _ in 0..32 {
            let id = cur?;
            if let Some(&acc) = self.accessors.get(&(id, sym.0)) {
                return Some(acc);
            }
            let o = self.objects.get(id as usize)?;
            if self.shapes.lookup(o.shape, sym).is_some() {
                return None;
            }
            cur = o.proto;
        }
        None
    }

    fn invoke_accessor_chain(
        &mut self,
        receiver: JsWord,
        oid: u32,
        sym: SymId,
        set_val: Option<JsWord>,
        doc: Option<&mut Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        let Some((getter, setter)) = self.lookup_accessor_chain(oid, sym) else {
            return Ok(None);
        };
        let (fn_w, kind_name) = if set_val.is_some() { (setter, "setter") } else { (getter, "getter") };
        if fn_w == JsWord::UNDEFINED {
            return Ok(Some(if set_val.is_some() { JsWord::TRUE } else { JsWord::UNDEFINED }));
        }
        if !self.is_callable_word(fn_w) {
            return Err(JsTrap::TypeError(format!("{kind_name} is not callable")));
        }
        if let Some(v) = set_val {
            let _ = self.call_word(fn_w, receiver, &[v], doc)?;
            Ok(Some(JsWord::TRUE))
        } else {
            self.call_word(fn_w, receiver, &[], doc).map(Some)
        }
    }

    pub(crate) fn try_get_accessor_prop(
        &mut self,
        receiver: JsWord,
        oid: u32,
        sym: SymId,
        doc: Option<&mut Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        self.invoke_accessor_chain(receiver, oid, sym, None, doc)
    }

    pub(crate) fn try_set_accessor_prop(
        &mut self,
        receiver: JsWord,
        oid: u32,
        sym: SymId,
        val: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<bool, JsTrap> {
        Ok(self.invoke_accessor_chain(receiver, oid, sym, Some(val), doc)?.is_some())
    }

    fn get_prop_by_name_depth(
        &mut self,
        obj: JsWord,
        prop_name: &str,
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<JsWord, JsTrap> {
        self.check_prop_read_guard(obj, prop_name)?;
        if prop_name == "__proto__"
            && !obj.as_obj_id().is_some_and(|oid| {
                self.is_null_proto_user_obj_read(oid) || self.obj_has_own_sym(oid, "__proto__")
            })
        {
            return self.resolve_dunder_proto_read(obj, doc.as_deref());
        }
        if prop_name == "prototype" {
            if let Some(proto_w) = self.resolve_proto_prop_mut(obj)? {
                return Ok(proto_w);
            }
        }
        if let Some(oid) = obj.as_obj_id() {
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&oid) {
                return self.proxy_get_prop_depth(oid, prop_name, obj, doc, depth);
            }
            let sym = self.syms.intern(prop_name);
            if self.accessor_syms.contains(&sym.0) {
                if let Some(v) = self.try_get_accessor_prop(obj, oid, sym, doc.as_deref_mut())? {
                    return Ok(v);
                }
            }
            if let Some(o) = self.objects.get(oid as usize) {
                if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                    return Ok(o.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED));
                }
            }
            if let Some(v) = self.backing_arr_prop(oid, prop_name) {
                return Ok(v);
            }
            return self.get_obj_class_method_prop(oid, sym, prop_name, doc);
        }
        let sym = self.syms.intern(prop_name);
        self.get_non_obj_prop_unified(obj, sym, prop_name, doc)
    }

    pub(crate) fn resolve_proxy_trap(
        &mut self,
        oid: u32,
        trap_name: &str,
        guard_prop: Option<(&str, bool)>,
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<ProxyTrapLookup, JsTrap> {
        if depth >= MAX_PROXY_DEPTH {
            return Err(JsTrap::CallDepthExceeded);
        }
        let proxy_w = JsWord::from_obj_id(oid);
        if let Some((prop, is_write)) = guard_prop {
            if is_write {
                self.check_prop_write_guard(proxy_w, prop)?;
            } else {
                self.check_prop_read_guard(proxy_w, prop)?;
            }
        }
        let Some(&(target, handler)) = self.proxy_targets.get(&oid) else {
            return Ok(ProxyTrapLookup::NotProxy);
        };
        if target == JsWord::UNDEFINED {
            return self.throw_catchable_type_error(&format!(
                "Cannot perform '{trap_name}' on a proxy that has been revoked"
            ));
        }
        if let Some((prop, is_write)) = guard_prop {
            if is_write {
                self.check_prop_write_guard(target, prop)?;
            } else {
                self.check_prop_read_guard(target, prop)?;
            }
        }
        let trap = self.get_prop_by_name_depth(handler, trap_name, doc.as_deref_mut(), depth.saturating_add(1))?;
        if !trap.is_nullish() {
            if !self.is_callable_word(trap) {
                return self.throw_catchable_type_error(&format!("Proxy '{trap_name}' trap is not callable"));
            }
            return Ok(ProxyTrapLookup::Trap { target, handler, trap });
        }
        Ok(ProxyTrapLookup::Forward(target))
    }

    pub(crate) fn prop_name_to_key_word(&mut self, name: &str) -> JsWord {
        if let Some(&sw) = self.sym_by_tag.get(name) {
            sw
        } else {
            self.alloc_str(name.to_string())
        }
    }

    pub(crate) fn proxy_get_prop_depth(
        &mut self,
        oid: u32,
        prop_name: &str,
        receiver: JsWord,
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<JsWord, JsTrap> {
        match self.resolve_proxy_trap(oid, "get", Some((prop_name, false)), doc.as_deref_mut(), depth)? {
            ProxyTrapLookup::NotProxy => {
                let sym = self.syms.intern(prop_name);
                self.get_obj_class_method_prop(oid, sym, prop_name, doc)
            }
            ProxyTrapLookup::Trap { target, handler, trap } => {
                let kw = self.prop_name_to_key_word(prop_name);
                self.call_word(trap, handler, &[target, kw, receiver], doc)
            }
            ProxyTrapLookup::Forward(target) => {
                if let Some(t_oid) = target.as_obj_id() {
                    if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&t_oid) {
                        return self.proxy_get_prop_depth(
                            t_oid,
                            prop_name,
                            receiver,
                            doc,
                            depth.saturating_add(1),
                        );
                    }
                }
                if !self.accessors.is_empty() {
                    if let Some(t_oid) = target
                        .as_obj_id()
                        .or_else(|| self.get_callable_props_oid(target))
                    {
                        let sym = self.syms.intern(prop_name);
                        if let Some(v) =
                            self.try_get_accessor_prop(receiver, t_oid, sym, doc.as_deref_mut())?
                        {
                            return Ok(v);
                        }
                    }
                }
                if target.as_arr_id().is_some()
                    || target.as_u8a_id().is_some()
                    || target.as_str_id().is_some()
                {
                    let kw = self.alloc_str(prop_name.to_string());
                    return self.get_index_word(target, kw, false, doc);
                }
                self.get_prop_by_name_depth(target, prop_name, doc, depth.saturating_add(1))
            }
        }
    }

    pub(crate) fn proxy_set_prop_depth(
        &mut self,
        oid: u32,
        prop_name: &str,
        val: JsWord,
        receiver: JsWord,
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<bool, JsTrap> {
        match self.resolve_proxy_trap(oid, "set", Some((prop_name, true)), doc.as_deref_mut(), depth)? {
            ProxyTrapLookup::NotProxy => Ok(false),
            ProxyTrapLookup::Trap { target, handler, trap } => {
                let kw = self.prop_name_to_key_word(prop_name);
                let res = self.call_word(trap, handler, &[target, kw, val, receiver], doc)?;
                Ok(self.is_truthy(res))
            }
            ProxyTrapLookup::Forward(target) => {
                if let Some(t_oid) = target.as_obj_id() {
                    if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&t_oid) {
                        return self.proxy_set_prop_depth(t_oid, prop_name, val, receiver, doc, depth.saturating_add(1));
                    }
                }
                if target.as_arr_id().is_some() || target.as_u8a_id().is_some() {
                    let kw = self.alloc_str(prop_name.to_string());
                    self.set_index_word(target, kw, val, doc)?;
                    return Ok(true);
                }
                self.set_obj_prop_name_doc(target, prop_name, val, doc)?;
                Ok(true)
            }
        }
    }

    pub(crate) fn proxy_delete_prop_depth(
        &mut self,
        oid: u32,
        prop_name: &str,
        depth: usize,
    ) -> Result<bool, JsTrap> {
        match self.resolve_proxy_trap(oid, "deleteProperty", Some((prop_name, true)), None, depth)? {
            ProxyTrapLookup::NotProxy => Ok(true),
            ProxyTrapLookup::Trap { target, handler, trap } => {
                let kw = self.prop_name_to_key_word(prop_name);
                let res = self.call_word(trap, handler, &[target, kw], None)?;
                Ok(self.is_truthy(res))
            }
            ProxyTrapLookup::Forward(target) => self.delete_prop_name(target, prop_name),
        }
    }

    pub(crate) fn get_prop_ic(
        &mut self,
        obj: JsWord,
        proto_id: u32,
        site_idx: usize,
        optional: bool,
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if optional && obj.is_nullish() { return Ok(JsWord::UNDEFINED); }
        let sym = self.protos.get(proto_id as usize)
            .and_then(|p| p.prop_sites.get(site_idx))
            .map(|s| s.sym)
            .ok_or_else(|| JsTrap::RuntimeError("bad prop site".to_string()))?;
        if obj.is_nullish() {
            let prop_name = self.syms.resolve(sym).to_string();
            return self.throw_nullish_read_type_error(obj, &prop_name);
        }
        if let Some(eid) = obj.as_elem_id() {
            if (self.accessor_syms.is_empty() || !self.accessor_syms.contains(&sym.0))
                && (self.elem_expandos.is_empty() || self.get_elem_expando(eid, sym).is_none())
            {
                match self.syms.resolve(sym) {
                    "style" => return crate::webapi::webapi_cssom::make_or_get_css_style(self, eid, doc.as_deref()),
                    "textContent" | "innerText" => {
                        if let Some(d) = doc.as_deref() {
                            let id = eid as usize;
                            let s = d.comment_data(id).map_or_else(|| d.text_content(id), str::to_string);
                            return Ok(self.alloc_str(s));
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(oid) = obj.as_obj_id() {
            let prop_ref = self.syms.resolve(sym);
            if prop_ref == "cssText"
                && !self.accessor_oids.contains(&oid)
                && !self.proxy_targets.contains_key(&oid)
                && crate::webapi::webapi_cssom::is_css_style_obj(self, oid)
            {
                return Ok(crate::webapi::webapi_cssom::read_css_style_text(self, oid));
            }
            let is_special = matches!(prop_ref, "__proto__" | "constructor" | "prototype" | "cssText");
            if !is_special && !self.proxy_targets.contains_key(&oid) && !self.accessor_oids.contains(&oid) {
                if let Some(o) = self.objects.get(oid as usize) {
                    if let Some(ic_slot) = self.protos.get(proto_id as usize)
                        .and_then(|p| p.prop_sites.get(site_idx))
                        .and_then(|s| s.ic.lookup(o.shape.0))
                    {
                        if let Some(&v) = o.slots.get(usize::from(ic_slot)) {
                            self.record_prop_ic_hit(proto_id, site_idx);
                            return Ok(v);
                        }
                    }
                    let shape = o.shape;
                    if let Some(slot) = self.shapes.lookup(shape, sym) {
                        let v = o.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED);
                        self.record_prop_ic_insert(proto_id, site_idx, shape.0, slot);
                        return Ok(v);
                    }
                }
            }
        }
        let prop_name = self.syms.resolve(sym).to_string();
        self.check_prop_read_guard(obj, &prop_name)?;
        if prop_name == "__proto__"
            && !obj.as_obj_id().is_some_and(|oid| {
                self.is_null_proto_user_obj_read(oid) || self.obj_has_own_sym(oid, "__proto__")
            })
        {
            return self.resolve_dunder_proto_read(obj, doc.as_deref());
        }
        if prop_name == "prototype" {
            if let Some(proto_w) = self.resolve_proto_prop_mut(obj)? {
                return Ok(proto_w);
            }
        }
        if let Some(oid) = obj.as_obj_id() {
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&oid) {
                return self.proxy_get_prop_depth(oid, &prop_name, obj, doc, 0);
            }
            if self.accessor_syms.contains(&sym.0) {
                if let Some(v) = self.try_get_accessor_prop(obj, oid, sym, doc.as_deref_mut())? {
                    return Ok(v);
                }
            }
            let bypass_ic = self.accessor_oids.contains(&oid)
                || matches!(prop_name.as_str(), "__proto__" | "constructor" | "prototype" | "cssText");
            if let Some(o) = self.objects.get(oid as usize) {
                if !bypass_ic {
                    if let Some(ic_slot) = self.protos.get(proto_id as usize)
                        .and_then(|p| p.prop_sites.get(site_idx))
                        .and_then(|s| s.ic.lookup(o.shape.0))
                    {
                        if let Some(&v) = o.slots.get(usize::from(ic_slot)) {
                            self.record_prop_ic_hit(proto_id, site_idx);
                            return Ok(v);
                        }
                    }
                }
                let shape = o.shape;
                if let Some(slot) = self.shapes.lookup(shape, sym) {
                    if !bypass_ic {
                        self.record_prop_ic_insert(proto_id, site_idx, shape.0, slot);
                    }
                    return Ok(self.objects.get(oid as usize)
                        .and_then(|ob| ob.slots.get(usize::from(slot)))
                        .copied()
                        .unwrap_or(JsWord::UNDEFINED));
                }
            }
            return self.get_obj_class_method_prop(oid, sym, &prop_name, doc);
        }
        self.get_non_obj_prop_unified(obj, sym, &prop_name, doc)
    }
}
