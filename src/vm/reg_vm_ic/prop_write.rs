use crate::constants::vm_sentinels::PREFIX_SET;
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, ProtoTier, SymId};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::{is_forbidden_global, JsTrap};

impl RegVm {
    fn set_window_prop_inner(&mut self, sym: SymId, val: JsWord, check_const: bool) -> Result<(), JsTrap> {
        let name = self.syms.resolve(sym).to_string();
        self.check_prop_write_guard(JsWord::from_host(HostBuiltin::Window), &name)?;
        if is_forbidden_global(&name) { return Err(JsTrap::DynamicCodeForbidden); }
        if crate::vm::reg_intrinsics_val::mop_webidl::is_window_unforgeable_accessor(&name) {
            if self.cur_strict_mode {
                return self.throw_catchable_type_error(&format!(
                    "Cannot set property {name} of #<Window> which has only a getter"
                ));
            }
            return Ok(());
        }
        if check_const && self.const_globals.contains(&sym) {
            return Err(JsTrap::TypeError(format!("cannot reassign const {name}")));
        }
        self.globals.insert(sym, val);
        Ok(())
    }

    pub(crate) fn set_window_prop(&mut self, sym: SymId, val: JsWord) -> Result<(), JsTrap> {
        self.set_window_prop_inner(sym, val, true)
    }

    pub(crate) fn set_window_explicit_prop(&mut self, sym: SymId, val: JsWord) -> Result<(), JsTrap> {
        let val = if self.syms.resolve(sym) == "name" {
            let s = self.to_string_word(val, None)?;
            self.alloc_str(s)
        } else {
            val
        };
        self.set_window_prop_inner(sym, val, false)
    }

    fn set_elem_text_content_word(
        &mut self,
        eid: usize,
        val: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        if let Some(sid) = val.as_str_id() {
            if self.sym_descs.is_empty() || !self.sym_descs.contains_key(&sid) {
                return self.with_doc_mut(doc, |vm, d| {
                    let s = vm.strings.get(sid as usize).map_or("", String::as_str);
                    let _ = d.set_text_content_fast(eid, s);
                    Ok(())
                });
            }
        }
        let s = self.to_string_word(val, doc.as_deref_mut())?;
        self.with_doc_mut(doc, |_vm, d| {
            let _ = d.set_text_content_fast(eid, &s);
            Ok(())
        })
    }

    fn set_elem_inline_event(
        &mut self,
        eid: usize,
        prop: &str,
        ev: &str,
        val: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        self.retain_listeners(|b| !(b.node_id == eid && b.event == ev && !b.capture));
        let tag = if val.is_nullish() {
            None
        } else if val.as_func_id().is_some() || val.as_nat_id().is_some() {
            let _ = self.add_listener_dedup(eid, ev.to_string(), val, false, false);
            Some("fn".to_string())
        } else {
            Some(self.to_string_word(val, doc.as_deref_mut())?)
        };
        self.with_doc_mut(doc, |_vm, d| {
            let _ = d.set_inline_event_handler(eid, prop, tag.as_deref());
            Ok(())
        })
    }

    pub(crate) fn set_elem_prop(
        &mut self,
        eid: usize,
        prop: &str,
        val: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        self.check_prop_write_guard_val(JsWord::from_elem_id(eid as u32), prop, val)?;
        if matches!(prop, "data" | "nodeValue") {
            let (is_comment, is_text) = {
                let d = doc.as_deref().unwrap_or(&self.detached_dom);
                (
                    d.is_comment(eid),
                    matches!(
                        d.node(eid).map(|n| &n.kind),
                        Some(crate::html_dom::NodeKind::Text(_))
                    ),
                )
            };
            if is_comment {
                let s = if val == JsWord::NULL {
                    String::new()
                } else {
                    self.to_string_word(val, doc.as_deref_mut())?
                };
                self.with_doc_mut(doc, |_vm, d| {
                    let _ = d.set_comment_data(eid, &s);
                    Ok(())
                })?;
                return Ok(());
            }
            if is_text {
                if val == JsWord::NULL {
                    self.with_doc_mut(doc, |_vm, d| {
                        let _ = d.set_text_content_fast(eid, "");
                        Ok(())
                    })?;
                    return Ok(());
                }
                return self.set_elem_text_content_word(eid, val, doc);
            }
            if prop == "nodeValue" {
                return Ok(());
            }
        }
        if let Some(ev) = crate::html_dom::event_prop_to_type(prop) {
            return self.set_elem_inline_event(eid, prop, ev, val, doc);
        }
        let sym = self.syms.intern(prop);
        let eid_u32 = eid as u32;
        let recv = JsWord::from_elem_id(eid_u32);
        if !self.accessors.is_empty() {
            if let Some(exp_oid) = self.elem_expandos.get(&eid_u32).copied() {
                if self.try_set_accessor_prop(recv, exp_oid, sym, val, doc.as_deref_mut())? {
                    return Ok(());
                }
            }
        }
        let check_ce_acc = !self.accessors.is_empty()
            || self.elem_expandos.contains_key(&eid_u32)
            || doc
                .as_deref()
                .unwrap_or(&self.detached_dom)
                .element(eid)
                .is_some_and(|e| e.tag.contains('-'));
        if check_ce_acc && self.try_set_ce_elem_prop(recv, eid_u32, sym, prop, val, doc.as_deref_mut())? {
            return Ok(());
        }
        let (is_shadow_adopted, is_anchor_url_prop) = {
            let d = doc.as_deref().unwrap_or(&self.detached_dom);
            (
                prop == "adoptedStyleSheets" && d.is_shadow_root(eid),
                crate::webapi::webapi_dom_proto::is_url_utils_prop(prop)
                    && d.element(eid).is_some_and(|e| matches!(e.tag.as_str(), "a" | "area")),
            )
        };
        if is_shadow_adopted || is_anchor_url_prop {
            return crate::webapi::webapi_dom_proto::set_live_elem_proto_prop(
                self, eid_u32, prop, val, doc,
            );
        }
        self.set_elem_prop_direct(eid, prop, val, doc)
    }

    /// Direct element property write after prototype-accessor and URL/ShadowRoot dispatch.
    pub(crate) fn set_elem_prop_direct(
        &mut self,
        eid: usize,
        prop: &str,
        val: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        #[derive(Clone, Copy)]
        enum ElemPropKind {
            TextContent,
            InnerHtml,
            Value,
            Attr(&'static str),
            NonNegNumExpando,
            IntAttrExpando(&'static str),
            BoolAttr(&'static str),
        }
        const DOM_PROP_TABLE: &[(&str, ElemPropKind)] = &[
            ("textContent", ElemPropKind::TextContent),
            ("innerHTML", ElemPropKind::InnerHtml),
            ("value", ElemPropKind::Value),
            ("id", ElemPropKind::Attr("id")),
            ("className", ElemPropKind::Attr("class")),
            ("src", ElemPropKind::Attr("src")),
            ("href", ElemPropKind::Attr("href")),
            ("crossOrigin", ElemPropKind::Attr("crossorigin")),
            ("charset", ElemPropKind::Attr("charset")),
            ("role", ElemPropKind::Attr("role")),
            ("frameBorder", ElemPropKind::Attr("frameborder")),
            ("scrolling", ElemPropKind::Attr("scrolling")),
            ("scrollLeft", ElemPropKind::NonNegNumExpando),
            ("scrollTop", ElemPropKind::NonNegNumExpando),
            ("tabIndex", ElemPropKind::IntAttrExpando("tabindex")),
            ("checked", ElemPropKind::BoolAttr("checked")),
            ("selected", ElemPropKind::BoolAttr("selected")),
        ];
        if let Some(ev) = crate::html_dom::event_prop_to_type(prop) {
            return self.set_elem_inline_event(eid, prop, ev, val, doc);
        }
        let sym = self.syms.intern(prop);
        let eid_u32 = eid as u32;
        if let Some(&(_, kind)) = DOM_PROP_TABLE.iter().find(|&&(k, _)| k == prop) {
            match kind {
                ElemPropKind::TextContent => {
                    self.set_elem_text_content_word(eid, val, doc)?;
                }
                ElemPropKind::InnerHtml => {
                    let s = self.to_string_word(val, doc.as_deref_mut())?;
                    self.with_doc_mut(doc, |_vm, d| {
                        let _ = d.set_inner_html(eid, &s)?;
                        Ok(())
                    })?;
                }
                ElemPropKind::Value => {
                    let s = self.to_string_word(val, doc.as_deref_mut())?;
                    self.with_doc_mut(doc, |_vm, d| {
                        let _ = d.set_value(eid, &s);
                        Ok(())
                    })?;
                }
                ElemPropKind::Attr(attr) => {
                    let s = self.to_string_word(val, doc.as_deref_mut())?;
                    self.with_doc_mut(doc.as_deref_mut(), |_vm, d| {
                        let _ = d.set_attr(eid, attr, &s);
                        Ok(())
                    })?;
                    if attr.eq_ignore_ascii_case("src") {
                        crate::webapi::webapi_media::on_media_src_assigned(self, eid, &s, doc)?;
                    }
                }
                ElemPropKind::NonNegNumExpando => {
                    let n = self.to_num(val);
                    let norm = if n.is_nan() { 0.0 } else { n.max(0.0) };
                    let oid = self.ensure_elem_expando_oid(eid_u32)?;
                    self.set_obj_slot_sym(oid, sym, JsWord::from_num(norm))?;
                }
                ElemPropKind::IntAttrExpando(attr) => {
                    let n = self.to_num(val);
                    let iv = if n.is_finite() { n.trunc() } else { 0.0 };
                    let oid = self.ensure_elem_expando_oid(eid_u32)?;
                    self.set_obj_slot_sym(oid, sym, JsWord::from_num(iv))?;
                    self.with_doc_mut(doc, |_vm, d| {
                        let _ = d.set_attr(eid, attr, &format!("{}", iv as i64));
                        Ok(())
                    })?;
                }
                ElemPropKind::BoolAttr(attr) => {
                    let b = self.is_truthy(val);
                    self.with_doc_mut(doc, |_vm, d| {
                        if b { let _ = d.set_attr(eid, attr, ""); }
                        else { let _ = d.remove_attr(eid, attr); }
                        Ok(())
                    })?;
                }
            }
            return Ok(());
        }
        let iface = crate::webapi::reg_webapi::webapi_elem_iface_name(
            self,
            eid_u32,
            doc.as_deref(),
        );
        if crate::webapi::webidl_reflect::reflect_set_word(
            self,
            eid_u32,
            iface,
            prop,
            val,
            doc,
        )? {
            return Ok(());
        }
        let oid = self.ensure_elem_expando_oid(eid_u32)?;
        self.set_obj_slot_sym(oid, sym, val)
    }

    fn set_arr_length(&mut self, aid: u32, val: JsWord) -> Result<(), JsTrap> {
        let raw = self.to_num(val);
        if !raw.is_finite() || raw < 0.0 || raw.fract() != 0.0 || raw > (u32::MAX as f64) {
            return Err(JsTrap::TypeError("Invalid array length".to_string()));
        }
        let n = raw as usize;
        let cap = self.policy.max_heap_objects.saturating_mul(16).min(1_048_576);
        let Some(arr) = self.arrays.get_mut(aid as usize) else {
            return Ok(());
        };
        if n < arr.len() {
            arr.truncate(n);
            self.truncate_array_holes(aid, n);
        } else if n > arr.len() {
            if n > cap {
                return Err(JsTrap::HeapLimitExceeded);
            }
            let old_len = arr.len();
            arr.resize(n, JsWord::UNDEFINED);
            self.mark_array_hole_range(aid, old_len, n);
        }
        Ok(())
    }

    fn handle_container_prop_write(&mut self, obj: JsWord, name: &str, val: JsWord) -> Result<bool, JsTrap> {
        if let Some(aid) = obj.as_arr_id() {
            if name == "length" {
                self.set_arr_length(aid, val)?;
                return Ok(true);
            }
            if let Ok(idx) = name.parse::<usize>() {
                if idx < u32::MAX as usize && idx.to_string() == name {
                    let cap = self.policy.max_heap_objects.min(1_048_576);
                    if let Some(arr) = self.arrays.get_mut(aid as usize) {
                        if idx < arr.len() {
                            if let Some(s) = arr.get_mut(idx) {
                                *s = val;
                            }
                            self.clear_array_hole(aid, idx);
                        } else {
                            if idx >= cap {
                                return Err(JsTrap::HeapLimitExceeded);
                            }
                            let old_len = arr.len();
                            arr.resize(idx, JsWord::UNDEFINED);
                            arr.push(val);
                            self.mark_array_hole_range(aid, old_len, idx);
                        }
                    }
                    return Ok(true);
                }
            }
        }
        if (obj.as_u8a_id().is_some() && name == "length")
            || ((obj.as_set_id().is_some() || obj.as_map_id().is_some()) && name == "size")
        {
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn set_prop_ic(
        &mut self,
        obj: JsWord,
        val: JsWord,
        proto_id: u32,
        site_idx: usize,
        mut doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        let sym = self.protos.get(proto_id as usize)
            .and_then(|p| p.prop_sites.get(site_idx))
            .map(|s| s.sym)
            .ok_or_else(|| JsTrap::RuntimeError("bad prop site".to_string()))?;
        if let Some(eid) = obj.as_elem_id() {
            let prop_ref = self.syms.resolve(sym);
            if prop_ref == "__proto__" {
                if self.try_write_user_ctor_super_proto(obj, val)? {
                    return Ok(());
                }
                return self.guard_capability(
                    obj,
                    crate::reg_mop::CapEffect::WriteProp { name: "__proto__", val: Some(val) },
                );
            }
            if prop_ref == "prototype" {
                return self.guard_capability(
                    obj,
                    crate::reg_mop::CapEffect::WriteProp { name: "prototype", val: Some(val) },
                );
            }
            if prop_ref == "textContent" {
                return self.set_elem_text_content_word(eid as usize, val, doc);
            }
            let prop = prop_ref.to_string();
            return self.set_elem_prop(eid as usize, &prop, val, doc);
        }
        if let Some(oid) = obj.as_obj_id() {
            let prop_ref = self.syms.resolve(sym);
            if !matches!(prop_ref, "__proto__" | "prototype" | "constructor")
                && (self.proxy_targets.is_empty() || !self.proxy_targets.contains_key(&oid))
                && (self.accessor_oids.is_empty() || !self.accessor_oids.contains(&oid))
                && (self.non_writable_oids.is_empty() || !self.non_writable_oids.contains(&oid))
            {
                if let Some((proto_tier, class_id, frozen)) =
                    self.objects.get(oid as usize).map(|o| (o.proto_tier, o.class_id, o.frozen))
                {
                    if proto_tier == ProtoTier::UserCtor {
                        if class_id.is_some() && class_id == self.css_style_class_id {
                            let _ = crate::webapi::webapi_cssom::try_set_css_style_prop(self, oid, sym, val, doc, true)?;
                            return Ok(());
                        }
                        if class_id.is_some() && class_id == self.dom_string_map_class_id
                            && crate::webapi::webapi_cssom::try_set_dom_string_map_prop(self, oid, sym, val, doc.as_deref_mut())?
                        {
                            return Ok(());
                        }
                        if frozen {
                            return Ok(());
                        }
                        let (shape, proto, class_id, sealed, non_extensible, alloc_site) =
                            match self.objects.get(oid as usize) {
                                Some(o) => (o.shape, o.proto, o.class_id, o.sealed, o.non_extensible, o.alloc_site),
                                None => return Ok(()),
                            };
                        let no_class_setter = (class_id.is_none() && proto.is_none())
                            || !self.accessor_syms.contains(&sym.0);
                        if no_class_setter && sym != self.sym_css_text {
                            if let Some(ic_slot) = self.protos.get(proto_id as usize)
                                .and_then(|p| p.prop_sites.get(site_idx))
                                .and_then(|s| s.ic.lookup(shape.0))
                            {
                                if let Some(slot) = self.objects.get_mut(oid as usize).and_then(|ob| ob.slots.get_mut(usize::from(ic_slot))) {
                                    *slot = val;
                                    self.record_prop_ic_hit(proto_id, site_idx);
                                    return Ok(());
                                }
                            }
                        }
                        if let Some(slot_idx) = self.shapes.lookup(shape, sym) {
                            if no_class_setter {
                                if let Some(slot) = self.objects.get_mut(oid as usize).and_then(|ob| ob.slots.get_mut(usize::from(slot_idx))) {
                                    *slot = val;
                                }
                                self.record_prop_ic_insert(proto_id, site_idx, shape.0, slot_idx);
                                return Ok(());
                            }
                        } else if !sealed
                            && !non_extensible
                            && !self.accessor_syms.contains(&sym.0)
                            && !self.non_writable_syms.contains(&sym.0)
                            && (proto.is_none() || self.proxy_targets.is_empty() || self.find_proto_proxy(oid).is_none())
                        {
                            let (next_shape, slot_idx) = self.shapes.transition(shape, sym, &self.syms)?;
                            if let Some(ob) = self.objects.get_mut(oid as usize) {
                                ob.shape = next_shape;
                                let idx = usize::from(slot_idx);
                                if idx == ob.slots.len() { ob.slots.push(val); }
                                else if let Some(s) = ob.slots.get_mut(idx) { *s = val; }
                            }
                            self.record_prop_ic_insert(proto_id, site_idx, next_shape.0, slot_idx);
                            self.record_alloc_site_shape(alloc_site, next_shape);
                            return Ok(());
                        }
                    }
                }
            }
        }
        let prop = self.syms.resolve(sym).to_string();
        self.check_prop_write_guard_val(obj, &prop, val)?;
        let is_null_proto = obj.as_obj_id().is_some_and(|oid| self.is_null_proto_user_obj(oid));
        if prop == "__proto__"
            && !is_null_proto
            && self.try_write_user_ctor_super_proto(obj, val)?
        {
            return Ok(());
        }
        if prop == "prototype" && self.write_user_ctor_prototype(obj, val)? {
            return Ok(());
        }
        if obj.as_host() == Some(HostBuiltin::Window) {
            if crate::vm::reg_intrinsics_val::mop_webidl::is_window_unforgeable_accessor(&prop)
                && self.protos.get(proto_id as usize).is_some_and(|p| p.code.is_strict)
            {
                self.check_prop_write_guard(obj, &prop)?;
                return self.throw_catchable_type_error(&format!(
                    "Cannot set property {prop} of #<Window> which has only a getter"
                ));
            }
            return self.set_window_explicit_prop(sym, val);
        }
        let Some(oid) = obj.as_obj_id() else {
            if self.handle_container_prop_write(obj, &prop, val)? { return Ok(()); }
            if crate::reg_intrinsics::set_non_obj_prop(self, obj, sym, val, doc.as_deref_mut())? { return Ok(()); }
            if let Some(cid) = obj.as_class_id() {
                let ssym = self.syms.intern(&format!("{PREFIX_SET}{prop}"));
                if let Some(crate::reg_vm_call::ClassStaticLookup::Method(pid)) = self.lookup_class_static_prop(cid, ssym) {
                    let _ = self.exec_class_frame(pid, obj, &[val], doc)?;
                    return Ok(());
                }
            }
            if self.accessor_syms.contains(&sym.0) {
                if let Some(oid) = self.get_callable_props_oid(obj) {
                    if self.try_set_accessor_prop(obj, oid, sym, val, doc.as_deref_mut())? {
                        return Ok(());
                    }
                }
            }
            if let Some(oid) = self.ensure_callable_props_oid(obj)? {
                return self.set_obj_slot_sym(oid, sym, val);
            }
            if !obj.is_nullish() {
                let is_strict = self
                    .protos
                    .get(proto_id as usize)
                    .is_some_and(|p| p.code.is_strict);
                if !is_strict {
                    return Ok(());
                }
            }
            return self.throw_catchable_type_error("cannot set property on non-object");
        };
        if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&oid) {
            let _ = self.proxy_set_prop_depth(oid, &prop, val, obj, doc, 0)?;
            return Ok(());
        }
        self.check_proto_write_policy(oid, &prop, Some(val))?;
        if self.accessor_syms.contains(&sym.0) {
            if self.try_set_accessor_prop(obj, oid, sym, val, doc.as_deref_mut())? {
                return Ok(());
            }
        }
        if self.accessor_syms.contains(&sym.0)
            && self.try_call_class_setter(obj, oid, &prop, val, doc.as_deref_mut())?
        {
            return Ok(());
        }
        if !self.proxy_targets.is_empty()
            && self.objects.get(oid as usize).is_some_and(|o| self.shapes.lookup(o.shape, sym).is_none())
        {
            if let Some(poid) = self.find_proto_proxy(oid) {
                let _ = self.proxy_set_prop_depth(poid, &prop, val, obj, doc, 0)?;
                return Ok(());
            }
        }
        let is_strict = self.protos.get(proto_id as usize).is_some_and(|p| p.code.is_strict);
        let readonly = !self.is_prop_writable(oid, sym);
        if self
            .objects
            .get(oid as usize)
            .is_some_and(|o| o.proto_tier == ProtoTier::PrimordialCore)
        {
            if self.allows_intrinsic_raw_write(oid, &prop, val) {
                return self.write_obj_slot_sym_raw(oid, sym, val);
            }
            if is_strict {
                return Err(JsTrap::TypeError(format!(
                    "Cannot assign to read only property '{prop}' of object"
                )));
            }
            return Ok(());
        }
        if let Some(o) = self.objects.get_mut(oid as usize) {
            if o.frozen || readonly { return Ok(()); }
            if !self.accessor_oids.contains(&oid)
                && !self.non_writable_oids.contains(&oid)
                && (o.class_id.is_none() && o.proto.is_none() || !self.accessor_syms.contains(&sym.0))
                && (o.class_id.is_none() || (o.class_id != self.css_style_class_id && o.class_id != self.dom_string_map_class_id))
                && !matches!(prop.as_str(), "__proto__" | "prototype" | "constructor" | "cssText")
            {
                if let Some(ic_slot) = self.protos.get(proto_id as usize)
                    .and_then(|p| p.prop_sites.get(site_idx))
                    .and_then(|s| s.ic.lookup(o.shape.0))
                {
                    if let Some(slot) = o.slots.get_mut(usize::from(ic_slot)) {
                        *slot = val;
                        self.record_prop_ic_hit(proto_id, site_idx);
                        return Ok(());
                    }
                }
            }
            if (o.sealed || o.non_extensible) && self.shapes.lookup(o.shape, sym).is_none() {
                return Ok(());
            }
        }
        let (shape, alloc_site) = self.objects.get(oid as usize).map_or((self.shapes.empty_shape(), 0), |o| (o.shape, o.alloc_site));
        let (next_shape, slot_idx) = self.shapes.transition(shape, sym, &self.syms)?;
        if let Some(o) = self.objects.get_mut(oid as usize) {
            o.shape = next_shape;
            let idx = usize::from(slot_idx);
            if idx == o.slots.len() { o.slots.push(val); }
            else if let Some(s) = o.slots.get_mut(idx) { *s = val; }
        }
        if !matches!(prop.as_str(), "__proto__" | "prototype" | "constructor" | "cssText")
            && !crate::webapi::webapi_cssom::is_css_style_obj(self, oid)
            && !crate::webapi::webapi_cssom::is_dom_string_map_obj(self, oid)
        {
            self.record_prop_ic_insert(proto_id, site_idx, next_shape.0, slot_idx);
        }
        self.record_alloc_site_shape(alloc_site, next_shape);
        Ok(())
    }

    pub(crate) fn set_obj_prop_name(&mut self, obj: JsWord, name: &str, val: JsWord) -> Result<(), JsTrap> {
        self.set_obj_prop_name_doc(obj, name, val, None)
    }

    pub(crate) fn set_obj_prop_name_doc(
        &mut self,
        obj: JsWord,
        name: &str,
        val: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        self.check_prop_write_guard_val(obj, name, val)?;
        let is_null_proto = obj.as_obj_id().is_some_and(|oid| self.is_null_proto_user_obj(oid));
        if name == "__proto__"
            && !is_null_proto
            && self.try_write_user_ctor_super_proto(obj, val)?
        {
            return Ok(());
        }
        if name == "prototype" && self.write_user_ctor_prototype(obj, val)? {
            return Ok(());
        }
        if obj.as_host() == Some(HostBuiltin::Window) {
            let sym = self.syms.intern(name);
            return self.set_window_explicit_prop(sym, val);
        }
        if let Some(eid) = obj.as_elem_id() {
            return self.set_elem_prop(eid as usize, name, val, doc);
        }
        if self.handle_container_prop_write(obj, name, val)? {
            return Ok(());
        }
        if let Some(oid) = obj.as_obj_id() {
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&oid) {
                let _ = self.proxy_set_prop_depth(oid, name, val, obj, doc, 0)?;
                return Ok(());
            }
        }
        let Some(oid) = (if let Some(id) = obj.as_obj_id() { Some(id) } else { self.ensure_callable_props_oid(obj)? }) else {
            return Ok(());
        };
        self.check_proto_write_policy(oid, name, Some(val))?;
        let sym = self.syms.intern(name);
        if self.accessor_syms.contains(&sym.0) {
            if self.try_set_accessor_prop(obj, oid, sym, val, doc.as_deref_mut())? {
                return Ok(());
            }
        }
        if crate::webapi::webapi_cssom::try_set_css_style_prop(self, oid, sym, val, doc.as_deref_mut(), false)?
            || crate::webapi::webapi_cssom::try_set_dom_string_map_prop(self, oid, sym, val, doc.as_deref_mut())?
        {
            return Ok(());
        }
        if self.try_call_class_setter(obj, oid, name, val, doc.as_deref_mut())? {
            return Ok(());
        }
        if !self.proxy_targets.is_empty()
            && self.objects.get(oid as usize).is_some_and(|o| self.shapes.lookup(o.shape, sym).is_none())
        {
            if let Some(poid) = self.find_proto_proxy(oid) {
                let _ = self.proxy_set_prop_depth(poid, name, val, obj, doc, 0)?;
                return Ok(());
            }
        }
        self.set_obj_slot_sym(oid, sym, val)
    }

    fn find_proto_proxy(&self, oid: u32) -> Option<u32> {
        let mut cur = self.objects.get(oid as usize).and_then(|o| o.proto);
        for _ in 0..16 {
            let poid = cur?;
            if self.proxy_targets.contains_key(&poid) {
                return Some(poid);
            }
            cur = self.objects.get(poid as usize).and_then(|o| o.proto);
        }
        None
    }

    fn try_call_class_setter(
        &mut self,
        obj: JsWord,
        oid: u32,
        name: &str,
        val: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<bool, JsTrap> {
        let mut buf = [0u8; 128];
        let pfx = PREFIX_SET.as_bytes();
        let nbytes = name.as_bytes();
        let ssym = if pfx.len() + nbytes.len() <= buf.len() {
            buf[..pfx.len()].copy_from_slice(pfx);
            buf[pfx.len()..pfx.len() + nbytes.len()].copy_from_slice(nbytes);
            let key = std::str::from_utf8(&buf[..pfx.len() + nbytes.len()]).unwrap_or("");
            let Some(id) = self.syms.get(key) else {
                return Ok(false);
            };
            id
        } else {
            let Some(id) = self.syms.get(&format!("{PREFIX_SET}{name}")) else {
                return Ok(false);
            };
            id
        };
        let setter_pid = self.objects.get(oid as usize)
            .and_then(|o| o.class_id)
            .and_then(|cid| self.lookup_class_method(cid, ssym))
            .or_else(|| self.user_proto_method_pid(oid, ssym))
            .or_else(|| {
                let mut cur = self.objects.get(oid as usize).and_then(|o| o.proto);
                for _ in 0..16 {
                    let poid = cur?;
                    let po = self.objects.get(poid as usize)?;
                    if let Some(pid) = po.class_id.and_then(|cid| self.lookup_class_method(cid, ssym))
                        .or_else(|| self.user_proto_method_pid(poid, ssym))
                    {
                        return Some(pid);
                    }
                    cur = po.proto;
                }
                None
            });
        if let Some(pid) = setter_pid {
            let _ = self.exec_class_frame(pid, obj, &[val], doc)?;
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn delete_prop_name(&mut self, obj: JsWord, name: &str) -> Result<bool, JsTrap> {
        self.delete_prop_name_doc(obj, name, None)
    }

    pub(crate) fn delete_prop_name_doc(
        &mut self,
        obj: JsWord,
        name: &str,
        doc: Option<&mut Document>,
    ) -> Result<bool, JsTrap> {
        self.check_prop_write_guard(obj, name)?;
        if let Some(oid) = obj.as_obj_id() {
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&oid) {
                return self.proxy_delete_prop_depth(oid, name, 0);
            }
            if let Some(ok) = crate::webapi::webapi_cssom::try_delete_dom_string_map_prop(self, oid, name, doc) {
                return Ok(ok);
            }
        }
        if obj.as_host() == Some(HostBuiltin::Window) {
            if is_forbidden_global(name) {
                return Err(JsTrap::DynamicCodeForbidden);
            }
            if crate::vm::reg_intrinsics_val::mop_webidl::is_window_unforgeable_accessor(name) {
                return Ok(false);
            }
            if let Some(sym) = self.syms.get(name) {
                if self.const_globals.contains(&sym) {
                    return Ok(false);
                }
                self.globals.remove(&sym);
            }
            return Ok(true);
        }
        if let Some(aid) = obj.as_arr_id() {
            if name == "length" {
                return Ok(false);
            }
            if let Ok(idx) = name.parse::<usize>() {
                let in_bounds = self.arrays.get(aid as usize).is_some_and(|a| idx < a.len());
                if let Some(arr) = self.arrays.get_mut(aid as usize) {
                    if let Some(slot) = arr.get_mut(idx) {
                        *slot = JsWord::UNDEFINED;
                    }
                }
                if in_bounds {
                    self.mark_array_hole(aid, idx);
                }
                return Ok(true);
            }
        }
        self.guard_capability(obj, crate::reg_mop::CapEffect::DeleteProp(name))?;
        let target_oid = obj
            .as_obj_id()
            .or_else(|| self.get_callable_props_oid(obj))
            .or_else(|| obj.as_elem_id().and_then(|eid| self.elem_expandos.get(&eid).copied()));
        if let Some(oid) = target_oid {
            let Some(o) = self.objects.get(oid as usize) else {
                return Ok(true);
            };
            let locked_delete = o.frozen || o.sealed;
            let cur_shape = o.shape;
            let Some(sym) = self.syms.get(name) else {
                return Ok(true);
            };
            if locked_delete {
                return Ok(false);
            }
            let in_shape = self.shapes.lookup(cur_shape, sym).is_some();
            let has_acc = !self.accessors.is_empty() && self.get_accessor(oid, sym).is_some();
            if !in_shape && !has_acc {
                return Ok(true);
            }
            if !self.is_prop_configurable(oid, sym) {
                return Ok(false);
            }
            if has_acc {
                self.clear_accessor(oid, sym);
            }
            self.clear_prop_flags(oid, sym);
            if !in_shape {
                return Ok(true);
            }
            let Some(o) = self.objects.get(oid as usize) else {
                return Ok(true);
            };
            let kept: Vec<(SymId, JsWord)> = self
                .shapes
                .prop_syms(o.shape)
                .iter()
                .enumerate()
                .filter(|(_, &k)| k != sym)
                .map(|(idx, &k)| (k, o.slots.get(idx).copied().unwrap_or(JsWord::UNDEFINED)))
                .collect();
            let mut new_shape = self.shapes.empty_shape();
            let mut new_slots = Vec::with_capacity(kept.len());
            for (k, v) in kept {
                let (next_shape, slot_idx) = self.shapes.transition(new_shape, k, &self.syms)?;
                new_shape = next_shape;
                let idx = usize::from(slot_idx);
                if idx == new_slots.len() {
                    new_slots.push(v);
                } else if let Some(slot) = new_slots.get_mut(idx) {
                    *slot = v;
                }
            }
            if let Some(o_mut) = self.objects.get_mut(oid as usize) {
                o_mut.shape = new_shape;
                o_mut.slots = new_slots;
            }
            return Ok(true);
        }
        if let Some(aid) = obj.as_arr_id() {
            if let Ok(idx) = name.parse::<usize>() {
                if let Some(arr) = self.arrays.get_mut(aid as usize) {
                    if let Some(slot) = arr.get_mut(idx) {
                        *slot = JsWord::UNDEFINED;
                    }
                }
            }
            return Ok(true);
        }
        Ok(true)
    }

    pub(crate) fn init_regexp_obj(
        &mut self,
        obj: JsWord,
        pattern: &str,
        flags: &str,
    ) -> Result<JsWord, JsTrap> {
        let src_w = self.alloc_str(pattern.to_string());
        let flg_w = self.alloc_str(flags.to_string());
        self.set_obj_prop_name(obj, "source", src_w)?;
        self.set_obj_prop_name(obj, "flags", flg_w)?;
        self.set_obj_prop_name(obj, "global", JsWord::from_bool(flags.contains('g')))?;
        self.set_obj_prop_name(obj, "ignoreCase", JsWord::from_bool(flags.contains('i')))?;
        self.set_obj_prop_name(obj, "multiline", JsWord::from_bool(flags.contains('m')))?;
        self.set_obj_prop_name(obj, "dotAll", JsWord::from_bool(flags.contains('s')))?;
        self.set_obj_prop_name(obj, "sticky", JsWord::from_bool(flags.contains('y')))?;
        self.set_obj_prop_name(obj, "unicode", JsWord::from_bool(flags.contains('u')))?;
        self.set_obj_prop_name(obj, "hasIndices", JsWord::from_bool(flags.contains('d')))?;
        self.set_obj_prop_name(obj, "lastIndex", JsWord::from_int(0))?;
        Ok(obj)
    }

    pub(crate) fn alloc_ctor_instance(&mut self, ctor_name: &str) -> Result<JsWord, JsTrap> {
        let ctor = self.syms.get(ctor_name).and_then(|s| self.globals.get(&s).copied());
        let proto_oid = match ctor {
            Some(c) => self.resolve_proto_prop_mut(c)?.and_then(|w| w.as_obj_id()),
            None => None,
        };
        self.alloc_obj_with_proto(None, proto_oid, false, false)
    }

    pub(crate) fn alloc_regexp(&mut self, pattern: &str, flags: &str) -> Result<JsWord, JsTrap> {
        let obj = self.alloc_ctor_instance("RegExp")?;
        self.init_regexp_obj(obj, pattern, flags)
    }
}
