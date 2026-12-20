use crate::constants::vm_sentinels::{
    CLS_ELEMENT, CLS_NODE, PREFIX_GET, PREFIX_HTML, PREFIX_PROP, SLOT_HIGH_BIT, U31_MAX,
};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_intrinsics::new_builtin_ctor;
use crate::reg_vm::{
    BuiltInProtoKind, NativeFn, PendingFramePush, RegVm,
};
use crate::reg_vm_ops::SmallCallArgs;
use crate::zero_js_ast::JsTrap;
use std::borrow::Cow;
use super::parse_date_uri::*;
use super::types::{ClassStaticLookup, FIELDS_INIT_KEY};

impl RegVm {
    pub(crate) fn unwrap_bound_target_ro(&self, mut w: JsWord) -> JsWord {
        for _ in 0..16 {
            if let Some(nid) = w.as_nat_id() {
                if let Some(NativeFn::BoundFn { func, .. }) = self.native_fns.get(nid as usize) {
                    w = *func;
                    continue;
                }
            }
            break;
        }
        w
    }

    pub(super) fn unwrap_bound_ctor<'a>(
        &self,
        mut ctor: JsWord,
        args: &'a [JsWord],
    ) -> (JsWord, Cow<'a, [JsWord]>) {
        let mut chunks: Vec<Vec<JsWord>> = Vec::new();
        for _ in 0..16 {
            if let Some(nid) = ctor.as_nat_id() {
                if let Some(NativeFn::BoundFn { func, bound_args, .. }) = self.native_fns.get(nid as usize) {
                    chunks.push(bound_args.clone());
                    ctor = *func;
                    continue;
                }
            }
            break;
        }
        if chunks.is_empty() {
            return (ctor, Cow::Borrowed(args));
        }
        let mut combined = Vec::new();
        for chunk in chunks.iter().rev() {
            combined.extend_from_slice(chunk);
        }
        combined.extend_from_slice(args);
        (ctor, Cow::Owned(combined))
    }

    pub(crate) fn resolve_parent_word(&self, cid: u32) -> Option<JsWord> {
        if let Some(&w) = self.class_parents.get(&cid) {
            return Some(w);
        }
        let parent_sym = self.classes.get(cid as usize)?.parent_name?;
        self.globals.get(&parent_sym).copied()
    }

    pub(crate) fn resolve_parent_class(&self, cid: u32) -> Option<u32> {
        self.resolve_parent_word(cid)
            .map(|w| self.unwrap_bound_target_ro(w))
            .and_then(|w| w.as_class_id())
    }

    pub(crate) fn lookup_class_method(&self, start_cid: u32, sym: SymId) -> Option<u32> {
        let mut cur = Some(start_cid);
        for _ in 0..64 {
            let cid = cur?;
            let cls = self.classes.get(cid as usize)?;
            if let Some((_, pid)) = cls.methods.iter().find(|(s, _)| *s == sym) {
                return Some(*pid);
            }
            cur = self.resolve_parent_class(cid);
        }
        None
    }

    pub(crate) fn lookup_class_static_prop(&self, start_cid: u32, sym: SymId) -> Option<ClassStaticLookup> {
        let mut cur = Some(JsWord::from_class_id(start_cid));
        for _ in 0..64 {
            let w = cur?;
            if let Some(oid) = self.get_callable_props_oid(w) {
                if let Some(o) = self.objects.get(oid as usize) {
                    if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                        let v = o.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED);
                        return Some(ClassStaticLookup::Prop(v));
                    }
                }
            }
            let Some(cid) = w.as_class_id() else {
                break;
            };
            let cls = self.classes.get(cid as usize)?;
            if let Some((_, pid)) = cls.static_methods.iter().find(|(s, _)| *s == sym) {
                return Some(ClassStaticLookup::Method(*pid));
            }
            cur = self.resolve_parent_word(cid).map(|pw| self.unwrap_bound_target_ro(pw));
        }
        None
    }

    pub(crate) fn lookup_own_class_sym(&self, cid: u32, sym: SymId, is_static: bool) -> Option<u32> {
        let cls = self.classes.get(cid as usize)?;
        let table = if is_static { &cls.static_methods } else { &cls.methods };
        table.iter().find(|(s, _)| *s == sym).map(|(_, pid)| *pid)
    }

    fn lookup_own_class_method(&self, cid: u32, name: &str) -> Option<u32> {
        self.syms.get(name).and_then(|sym| self.lookup_own_class_sym(cid, sym, false))
    }

    pub(crate) fn exec_class_frame(
        &mut self,
        pid: u32,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        self.exec_class_frame_impl(pid, this_val, args, doc, None)
    }

    pub(crate) fn exec_class_frame_impl(
        &mut self,
        pid: u32,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
        defer: Option<&mut Option<PendingFramePush>>,
    ) -> Result<JsWord, JsTrap> {
        let ups = self.class_proto_upvals.get(&pid).cloned().unwrap_or_default();
        if let Some(d) = defer {
            if self
                .protos
                .get(pid as usize)
                .is_some_and(|p| p.code.is_generator && !p.code.is_async)
            {
                return self.alloc_generator_obj(pid, this_val, args, &ups);
            }
            *d = Some(PendingFramePush {
                proto_id: pid,
                this_val,
                args: SmallCallArgs::from_slice(args),
                upvals: ups,
                new_call_inst: None,
                gen_step: None,
            });
            return Ok(JsWord::UNDEFINED);
        }
        self.exec_frame_sync_open(pid, this_val, args, &ups, doc)
    }

    fn init_class_fields(
        &mut self,
        cid: u32,
        inst: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        if let Some(pid) = self.lookup_own_class_method(cid, FIELDS_INIT_KEY) {
            let _ = self.exec_class_frame(pid, inst, &[], doc)?;
        }
        Ok(())
    }

    fn construct_parent_in_place(
        &mut self,
        parent_w: JsWord,
        inst: JsWord,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<JsWord, JsTrap> {
        if depth > 64 {
            return Err(JsTrap::CallDepthExceeded);
        }
        if parent_w == JsWord::NULL {
            return Err(JsTrap::TypeError("cannot call super() when extending null".to_string()));
        }
        let (target, eff_args) = self.unwrap_bound_ctor(parent_w, args);
        if let Some(pcid) = target.as_class_id() {
            return self.construct_class_in_place(pcid, inst, &eff_args, doc, depth.saturating_add(1));
        }
        if let Some(pfid) = target.as_func_id() {
            let cl = self
                .closures
                .get(pfid as usize)
                .cloned()
                .ok_or_else(|| JsTrap::TypeError("bad parent constructor".to_string()))?;
            let ret = self.exec_frame_sync_open(cl.proto_id, inst, &eff_args, &cl.upvals, doc)?;
            return Ok(if is_obj_override(ret) { ret } else { inst });
        }
        if let Some(nid) = target.as_nat_id() {
            let nf = self
                .native_fns
                .get(nid as usize)
                .cloned()
                .ok_or_else(|| JsTrap::TypeError("bad native parent constructor".to_string()))?;
            return match nf {
                NativeFn::ErrorCtor(kind) => self.init_error_obj(inst, kind, &eff_args),
                NativeFn::DateCtor => self.init_date_obj(inst, &eff_args),
                NativeFn::ImageCtor => self.init_image_obj(inst),
                NativeFn::RegExpCtor => {
                    let (pat, flg) = self.regexp_args(&eff_args);
                    self.init_regexp_obj(inst, &pat, &flg)
                }
                NativeFn::ProxyCtor => self.alloc_proxy_obj(&eff_args),
                NativeFn::StringCtor => {
                    let s = self.eval_string_ctor_arg(&eff_args, false, doc)?;
                    let sw = self.alloc_str(s);
                    self.init_prim_wrapper(inst, sw)
                }
                NativeFn::NumberCtor => {
                    let n = match eff_args.first().copied() {
                        Some(w) => {
                            let pw = self.try_symbol_to_primitive(w, "number", doc.as_deref_mut())?.unwrap_or(w);
                            self.to_num(pw)
                        }
                        None => 0.0,
                    };
                    self.init_prim_wrapper(inst, JsWord::from_num(n))
                }
                NativeFn::BooleanCtor => {
                    let b = eff_args.first().is_some_and(|&w| self.is_truthy(w));
                    self.init_prim_wrapper(inst, JsWord::from_bool(b))
                }
                NativeFn::IteratorCtor => Ok(inst),
                _ => Err(JsTrap::TypeError("parent is not a constructor".to_string())),
            };
        }
        if let Some(host) = target.as_host() {
            return match host {
                HostBuiltin::Object => Ok(inst),
                HostBuiltin::Array
                | HostBuiltin::MapCtor
                | HostBuiltin::SetCtor
                | HostBuiltin::Uint8ArrayCtor
                | HostBuiltin::Promise => new_builtin_ctor(self, host, &eff_args, doc),
                _ => Err(JsTrap::TypeError("parent is not a constructor".to_string())),
            };
        }
        if let Some(oid) = target.as_obj_id() {
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&oid) {
                return self.proxy_construct_depth(oid, &eff_args, target, doc, 0);
            }
            let hook = self
                .get_obj_prop_by_name(oid, "__new__")
                .or_else(|| self.get_obj_prop_by_name(oid, "construct"))
                .or_else(|| self.get_obj_prop_by_name(oid, "__call__"));
            if let Some(f) = hook {
                if f.as_func_id().is_some() || f.as_nat_id().is_some() || f.as_class_id().is_some() {
                    let ret = self.call_word(f, inst, &eff_args, doc)?;
                    return Ok(if is_obj_override(ret) { ret } else { inst });
                }
            }
        }
        Err(JsTrap::TypeError("parent is not a constructor".to_string()))
    }

    fn attach_class_instance_proto(&mut self, cid: u32, out: JsWord) -> Result<(), JsTrap> {
        self.record_container_class_id(out, cid);
        let is_prom = out.as_prom_id().is_some();
        if is_prom || Self::container_sub_key(out).is_some() {
            if let Some(proto_w) = self.get_or_create_user_proto(JsWord::from_class_id(cid))? {
                if let Some(oid) = self.ensure_callable_props_oid(out)? {
                    if let Some(o) = self.objects.get_mut(oid as usize) {
                        o.proto = proto_w.as_obj_id();
                    }
                    if is_prom {
                        self.set_obj_prop_name(
                            JsWord::from_obj_id(oid),
                            crate::constants::vm_sentinels::SENTINEL_PROTO,
                            proto_w,
                        )?;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn construct_class_in_place(
        &mut self,
        cid: u32,
        inst: JsWord,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<JsWord, JsTrap> {
        if depth > 64 {
            return Err(JsTrap::CallDepthExceeded);
        }
        if self.is_web_element_class(cid) && self.ce_construct_stack.last().copied() == Some(inst) {
            self.ce_construct_stack.pop();
        }
        let own_ctor = self.classes.get(cid as usize).and_then(|c| c.ctor_proto);
        if let Some(parent_w) = self.resolve_parent_word(cid) {
            if let Some(pid) = own_ctor {
                let prev_override = self.last_super_override.take();
                let ret = self.exec_class_frame(pid, inst, args, doc)?;
                let super_ovr = self.last_super_override.take();
                self.last_super_override = prev_override;
                let out = if is_obj_override(ret) { ret } else { super_ovr.unwrap_or(inst) };
                self.attach_class_instance_proto(cid, out)?;
                return Ok(out);
            }
            let out = self.construct_parent_in_place(
                parent_w,
                inst,
                args,
                doc.as_deref_mut(),
                depth.saturating_add(1),
            )?;
            self.attach_class_instance_proto(cid, out)?;
            self.init_class_fields(cid, out, doc)?;
            return Ok(out);
        }
        self.init_class_fields(cid, inst, doc.as_deref_mut())?;
        if let Some(pid) = own_ctor {
            let ret = self.exec_class_frame(pid, inst, args, doc)?;
            if is_obj_override(ret) {
                return Ok(ret);
            }
        }
        Ok(inst)
    }

    pub(crate) fn call_super_ctor(
        &mut self,
        owner_cid: u32,
        this_val: JsWord,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let parent_w = self
            .resolve_parent_word(owner_cid)
            .ok_or_else(|| JsTrap::TypeError("no parent class for super()".to_string()))?;
        let out = self.construct_parent_in_place(parent_w, this_val, args, doc.as_deref_mut(), 0)?;
        if out != this_val && is_obj_override(out) {
            self.last_super_override = Some(out);
        }
        self.attach_class_instance_proto(owner_cid, out)?;
        self.init_class_fields(owner_cid, out, doc)?;
        Ok(out)
    }

    pub(super) fn is_web_element_class(&self, cid: u32) -> bool {
        self.is_user_class(JsWord::from_class_id(cid)).is_none()
            && self.classes.get(cid as usize).is_some_and(|c| {
                let t = self.syms.resolve(c.name);
                t.starts_with(PREFIX_HTML) || matches!(t, CLS_ELEMENT | CLS_NODE)
            })
    }

    fn is_ce_lifecycle_base_proto(&self, poid: u32, prop: &str) -> bool {
        if !matches!(
            prop,
            "connectedCallback"
                | "disconnectedCallback"
                | "attributeChangedCallback"
                | "adoptedCallback"
        ) {
            return false;
        }
        matches!(
            self.builtin_proto_kinds.get(&poid),
            Some(&BuiltInProtoKind::WebClass(cid)) if self.is_web_element_class(cid)
        )
    }

    pub(crate) fn user_proto_class_id(&self, poid: u32) -> Option<u32> {
        self.objects
            .get(poid as usize)
            .and_then(|po| po.class_id)
            .or_else(|| {
                self.user_proto_owner
                    .get(&poid)
                    .copied()
                    .filter(|k| (k & SLOT_HIGH_BIT) != 0)
                    .map(|k| k & U31_MAX)
            })
    }

    fn finish_super_val(
        &mut self,
        val: JsWord,
        is_call: bool,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
        defer: Option<&mut Option<PendingFramePush>>,
    ) -> Result<JsWord, JsTrap> {
        if is_call {
            self.call_word_inner_impl(val, this_val, args, doc, defer)
        } else {
            Ok(val)
        }
    }

    fn finish_super_pid(
        &mut self,
        pid: u32,
        is_call: bool,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
        defer: Option<&mut Option<PendingFramePush>>,
    ) -> Result<JsWord, JsTrap> {
        if is_call {
            self.exec_class_frame_impl(pid, this_val, args, doc, defer)
        } else {
            self.alloc_method_closure(pid)
        }
    }

    pub(crate) fn call_super_method_or_defer(
        &mut self,
        owner_cid: u32,
        sym: SymId,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
        defer: &mut Option<PendingFramePush>,
    ) -> Result<JsWord, JsTrap> {
        self.call_super_method_impl(owner_cid, sym, this_val, args, doc, Some(defer))
    }

    fn call_super_method_impl(
        &mut self,
        owner_cid: u32,
        sym: SymId,
        this_val: JsWord,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
        defer: Option<&mut Option<PendingFramePush>>,
    ) -> Result<JsWord, JsTrap> {
        let parent_w = self
            .resolve_parent_word(owner_cid)
            .map(|pw| self.unwrap_bound_target_ro(pw))
            .ok_or_else(|| JsTrap::TypeError("no parent class for super".to_string()))?;
        let full_name = self.syms.resolve(sym).to_string();
        let (is_call, prop_name) = match full_name.strip_prefix(PREFIX_PROP) {
            Some(raw) => (false, raw),
            None => (true, full_name.as_str()),
        };
        let raw_sym = if is_call { sym } else { self.syms.intern(prop_name) };
        let get_sym = self.syms.get(&format!("{PREFIX_GET}{prop_name}"));
        if this_val.as_class_id().is_some() {
            if let Some(pcid) = parent_w.as_class_id() {
                match self.lookup_class_static_prop(pcid, raw_sym) {
                    Some(ClassStaticLookup::Prop(f)) => {
                        return self.finish_super_val(f, is_call, this_val, args, doc, defer);
                    }
                    Some(ClassStaticLookup::Method(pid)) => {
                        return self.finish_super_pid(pid, is_call, this_val, args, doc, defer);
                    }
                    None => {}
                }
                if let Some(gs) = get_sym {
                    if let Some(ClassStaticLookup::Method(pid)) = self.lookup_class_static_prop(pcid, gs) {
                        let v = self.exec_class_frame(pid, this_val, &[], doc.as_deref_mut())?;
                        return self.finish_super_val(v, is_call, this_val, args, doc, defer);
                    }
                }
            } else if let Some(oid) = self.get_callable_props_oid(parent_w) {
                if let Some(f) = self
                    .objects
                    .get(oid as usize)
                    .and_then(|o| self.shapes.lookup(o.shape, raw_sym).and_then(|s| o.slots.get(usize::from(s)).copied()))
                {
                    return self.finish_super_val(f, is_call, this_val, args, doc, defer);
                }
            }
            if !is_call {
                return Ok(JsWord::UNDEFINED);
            }
            return Err(JsTrap::TypeError(format!("unknown super method {prop_name}")));
        }
        let mut cur_proto = self.resolve_proto_prop_mut(parent_w)?.and_then(|w| w.as_obj_id());
        for _ in 0..64 {
            let Some(poid) = cur_proto else { break; };
            let (slot_fn, is_sealed, next_proto) = match self.objects.get(poid as usize) {
                Some(po) => (
                    self.shapes
                        .lookup(po.shape, raw_sym)
                        .and_then(|slot| po.slots.get(usize::from(slot)).copied()),
                    po.sealed_proto,
                    po.proto,
                ),
                None => break,
            };
            if let Some(f) = slot_fn {
                return self.finish_super_val(f, is_call, this_val, args, doc, defer);
            }
            if let Some(&(getter, _)) = self.accessors.get(&(poid, raw_sym.0)) {
                if getter == JsWord::UNDEFINED {
                    return self.finish_super_val(
                        JsWord::UNDEFINED,
                        is_call,
                        this_val,
                        args,
                        doc,
                        defer,
                    );
                }
                let v = self.call_word(getter, this_val, &[], doc.as_deref_mut())?;
                return self.finish_super_val(v, is_call, this_val, args, doc, defer);
            }
            if let Some(cid) = self.user_proto_class_id(poid) {
                if let Some(pid) = self.lookup_own_class_sym(cid, raw_sym, false) {
                    return self.finish_super_pid(pid, is_call, this_val, args, doc, defer);
                }
                if let Some(pid) = get_sym.and_then(|gs| self.lookup_own_class_sym(cid, gs, false)) {
                    let v = self.exec_class_frame(pid, this_val, &[], doc.as_deref_mut())?;
                    return self.finish_super_val(v, is_call, this_val, args, doc, defer);
                }
            }
            if is_sealed {
                if let Some(f) = self.get_builtin_proto_method_mut(poid, prop_name)? {
                    return self.finish_super_val(f, is_call, this_val, args, doc, defer);
                }
                if is_call && self.is_ce_lifecycle_base_proto(poid, prop_name) {
                    return Ok(JsWord::UNDEFINED);
                }
            }
            cur_proto = next_proto;
        }
        if !is_call {
            return Ok(JsWord::UNDEFINED);
        }
        Err(JsTrap::TypeError(format!("unknown super method {prop_name}")))
    }
}
