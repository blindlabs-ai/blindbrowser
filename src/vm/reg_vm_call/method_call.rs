use crate::constants::vm_sentinels::{
    KEY_ITER_DONE, PREFIX_GET,
};
use crate::constants::webapi::REFLECT_METHODS;
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_intrinsics::call_method_builtin;
use crate::reg_vm::{
    BuiltInProtoKind, NativeFn, PendingFramePush, RegVm,
};
use crate::zero_js_ast::{is_forbidden_global, JsTrap};
use super::parse_date_uri::*;
use super::types::ClassStaticLookup;

impl RegVm {
    fn try_call_fn_method(
        &mut self,
        recv: JsWord,
        name: &str,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
        defer: Option<&mut Option<PendingFramePush>>,
    ) -> Result<Option<JsWord>, JsTrap> {
        match name {
            "call" => {
                let this_arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                let rest = args.get(1..).unwrap_or(&[]);
                Ok(Some(self.call_word_inner_impl(recv, this_arg, rest, doc, defer)?))
            }
            "apply" => {
                let this_arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                let arg_list = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                let arr_args = self.read_apply_args_list(arg_list, true, doc.as_deref_mut())?;
                Ok(Some(self.call_word_inner_impl(recv, this_arg, &arr_args, doc, defer)?))
            }
            "bind" => {
                let this_arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                let bound_args = args.get(1..).unwrap_or(&[]).to_vec();
                Ok(Some(self.alloc_native(NativeFn::BoundFn {
                    func: recv,
                    this_val: this_arg,
                    bound_args,
                })?))
            }
            "toString" => Ok(Some(self.alloc_str(self.format_fn_to_string(recv)))),
            _ => Ok(None),
        }
    }

    pub(crate) fn call_method_sym(
        &mut self,
        recv: JsWord,
        sym: SymId,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let res = self.call_method_sym_impl(recv, sym, args, doc, None);
        self.map_webidl_catch_type_error(res)
    }

    pub(crate) fn call_method_sym_or_defer(
        &mut self,
        recv: JsWord,
        sym: SymId,
        args: &[JsWord],
        doc: Option<&mut Document>,
        defer: &mut Option<PendingFramePush>,
    ) -> Result<JsWord, JsTrap> {
        let res = self.call_method_sym_impl(recv, sym, args, doc, Some(defer));
        self.map_webidl_catch_type_error(res)
    }

    fn call_method_sym_impl(
        &mut self,
        recv: JsWord,
        sym: SymId,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
        mut defer: Option<&mut Option<PendingFramePush>>,
    ) -> Result<JsWord, JsTrap> {
        if sym == self.sym_dunder_proto {
            self.guard_capability(recv, crate::reg_mop::CapEffect::ReadDunderProto)?;
        }
        if let Some(oid) = recv.as_obj_id() {
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&oid) {
                let prop_name = self.syms.resolve(sym).to_string();
                let f = self.proxy_get_prop_depth(oid, &prop_name, recv, doc.as_deref_mut(), 0)?;
                return self.call_word_inner_impl(f, recv, args, doc, defer);
            }
            if sym == self.sym_next
                && self.get_obj_prop_by_name(oid, KEY_ITER_DONE) == Some(JsWord::TRUE)
            {
                let res = self.alloc_obj(None)?;
                self.set_obj_prop_name(res, "value", JsWord::UNDEFINED)?;
                self.set_obj_prop_name(res, "done", JsWord::TRUE)?;
                return Ok(res);
            }
            if self.accessor_syms.contains(&sym.0) {
                if let Some(f) = self.try_get_accessor_prop(recv, oid, sym, doc.as_deref_mut())? {
                    return self.call_word_inner_impl(f, recv, args, doc, defer);
                }
            }
            if let Some(o) = self.objects.get(oid as usize) {
                if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                    let f = o.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED);
                    return self.call_word_inner_impl(f, recv, args, doc, defer);
                }
                if let Some(pid) = o
                    .class_id
                    .and_then(|cid| self.lookup_class_method(cid, sym))
                    .or_else(|| self.user_proto_method_pid(oid, sym))
                {
                    return self.exec_class_frame_impl(pid, recv, args, doc, defer);
                }
                if o.sealed_proto {
                    let prop_name = self.syms.resolve(sym).to_string();
                    if let Some(f) = self.get_builtin_proto_method_mut(oid, &prop_name)? {
                        return self.call_word_inner_impl(f, recv, args, doc, defer);
                    }
                }
            }
            let prop_name = self.syms.resolve(sym).to_string();
            let gsym = self.syms.get(&format!("{PREFIX_GET}{prop_name}"));
            if let Some(gs) = gsym {
                if let Some(pid) = self
                    .user_proto_class_id(oid)
                    .and_then(|cid| self.lookup_class_method(cid, gs))
                {
                    let f = self.exec_class_frame(pid, recv, &[], doc.as_deref_mut())?;
                    return self.call_word_inner_impl(f, recv, args, doc, defer);
                }
            }
            let mut cur_proto = self.objects.get(oid as usize).and_then(|o| o.proto);
            for _ in 0..16 {
                let Some(poid) = cur_proto else { break; };
                if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&poid) {
                    let f = self.proxy_get_prop_depth(poid, &prop_name, recv, doc.as_deref_mut(), 0)?;
                    return self.call_word_inner_impl(f, recv, args, doc, defer);
                }
                if self.accessor_syms.contains(&sym.0) {
                    if let Some(f) = self.try_get_accessor_prop(recv, poid, sym, doc.as_deref_mut())? {
                        return self.call_word_inner_impl(f, recv, args, doc, defer);
                    }
                }
                let (slot_fn, class_pid, getter_pid, is_sealed, next_proto) = match self.objects.get(poid as usize) {
                    Some(po) => (
                        self.shapes
                            .lookup(po.shape, sym)
                            .map(|slot| po.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED)),
                        self.user_proto_class_id(poid).and_then(|cid| self.lookup_class_method(cid, sym)),
                        gsym.and_then(|gs| self.user_proto_class_id(poid).and_then(|cid| self.lookup_class_method(cid, gs))),
                        po.sealed_proto,
                        po.proto,
                    ),
                    None => break,
                };
                if let Some(f) = slot_fn {
                    return self.call_word_inner_impl(f, recv, args, doc, defer);
                }
                if let Some(pid) = class_pid {
                    return self.exec_class_frame_impl(pid, recv, args, doc, defer);
                }
                if let Some(gpid) = getter_pid {
                    let f = self.exec_class_frame(gpid, recv, &[], doc.as_deref_mut())?;
                    return self.call_word_inner_impl(f, recv, args, doc, defer);
                }
                if is_sealed {
                    if let Some(f) = self.get_builtin_proto_method_mut(poid, &prop_name)? {
                        return self.call_word_inner_impl(f, recv, args, doc, defer);
                    }
                }
                cur_proto = next_proto;
            }
        } else if recv.as_class_id().is_none() {
            if let Some(poid) = self.get_callable_props_oid(recv) {
                let prop_name = self.syms.resolve(sym).to_string();
                if let Some(f) = self.lookup_callable_props_chain(
                    recv,
                    poid,
                    sym,
                    &prop_name,
                    doc.as_deref_mut(),
                )? {
                    return self.call_word_inner_impl(f, recv, args, doc, defer);
                }
            }
        }
        if recv.as_func_id().is_some()
            || recv.as_nat_id().is_some()
            || recv.as_host().is_some_and(is_callable_host)
        {
            let name = self.syms.resolve(sym).to_string();
            if let Some(nid) = recv.as_nat_id() {
                if matches!(self.native_fns.get(nid as usize), Some(NativeFn::ReflectObj)) {
                    if REFLECT_METHODS.contains(&name.as_str()) {
                        return self.exec_reflect_method(&name, args, doc);
                    }
                    if crate::vm::reg_intrinsics_std::is_object_proto_method(&name) {
                        return crate::vm::reg_intrinsics_std::call_object_proto_method(
                            self, recv, &name, args, doc,
                        );
                    }
                    return Err(JsTrap::TypeError(format!("Reflect.{name} is not a function")));
                }
                if matches!(self.native_fns.get(nid as usize), Some(NativeFn::ProxyCtor)) && name == "revocable" {
                    return self.exec_proto_tearoff(
                        BuiltInProtoKind::Object,
                        "__proxy_revocable",
                        recv,
                        args,
                        doc,
                    );
                }
            }
            if name == "constructor" {
                return Err(JsTrap::DynamicCodeForbidden);
            }
            if matches!(name.as_str(), "call" | "apply" | "bind" | "toString") {
                if let Some(res) = self.try_call_fn_method(
                    recv,
                    &name,
                    args,
                    doc.as_deref_mut(),
                    defer.as_deref_mut(),
                )? {
                    return Ok(res);
                }
                return Err(JsTrap::TypeError(format!("unknown method {name}")));
            }
            if let Some(nid) = recv.as_nat_id() {
                match self.native_fns.get(nid as usize) {
                    Some(NativeFn::DateCtor) => match name.as_str() {
                        "now" => return Ok(JsWord::from_num(epoch_ms())),
                        "parse" => {
                            let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                            return Ok(JsWord::from_num(parse_date_ms(&s)));
                        }
                        "UTC" => return Ok(JsWord::from_num(date_parts_to_ms(self, args))),
                        _ => {}
                    },
                    Some(NativeFn::NumberCtor) => match name.as_str() {
                        "isNaN" => {
                            let res = args.first().and_then(|&w| w.as_f64()).is_some_and(f64::is_nan);
                            return Ok(JsWord::from_bool(res));
                        }
                        "isFinite" => {
                            let res = args.first().and_then(|&w| w.as_f64()).is_some_and(f64::is_finite);
                            return Ok(JsWord::from_bool(res));
                        }
                        "isInteger" => {
                            let res = args
                                .first()
                                .and_then(|&w| w.as_f64())
                                .is_some_and(|n| n.is_finite() && n.fract() == 0.0);
                            return Ok(JsWord::from_bool(res));
                        }
                        "isSafeInteger" => {
                            let res = args
                                .first()
                                .and_then(|&w| w.as_f64())
                                .is_some_and(|n| n.is_finite() && n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0);
                            return Ok(JsWord::from_bool(res));
                        }
                        "parseInt" => {
                            let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                            let rad = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map(|w| self.to_num(w));
                            return Ok(JsWord::from_num(js_parse_int(&s, rad)));
                        }
                        "parseFloat" => {
                            let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                            return Ok(JsWord::from_num(js_parse_float(&s)));
                        }
                        _ => {}
                    },
                    Some(NativeFn::StringCtor) if name == "fromCharCode" => {
                        let mut out = String::with_capacity(args.len());
                        for &w in args {
                            let code = (self.to_num(w) as u32) & 0xFFFF;
                            if let Some(ch) = char::from_u32(code) {
                                out.push(ch);
                            }
                        }
                        return Ok(self.alloc_str(out));
                    }
                    Some(NativeFn::StringCtor) if name == "fromCodePoint" => {
                        return self.exec_proto_tearoff(
                            BuiltInProtoKind::String,
                            "__static_fromCodePoint",
                            recv,
                            args,
                            doc,
                        );
                    }
                    Some(NativeFn::StringCtor) if name == "raw" => {
                        return self.exec_proto_tearoff(
                            BuiltInProtoKind::String,
                            "__static_raw",
                            recv,
                            args,
                            doc,
                        );
                    }
                    Some(NativeFn::BigIntCtor) if matches!(name.as_str(), "asUintN" | "asIntN") => {
                        return self.eval_bigint_wrap(name == "asIntN", args);
                    }
                    _ => {}
                }
            }
        }
        if recv.as_host() == Some(HostBuiltin::Window) {
            let name = self.syms.resolve(sym).to_string();
            self.check_prop_read_guard(recv, &name)?;
            if is_forbidden_global(&name) { return Err(JsTrap::DynamicCodeForbidden); }
            if let Some(&f) = self.globals.get(&sym) {
                return self.call_word_inner_impl(f, recv, args, doc, defer);
            }
            if let Some(f) = self.lookup_window_proto_prop(sym, doc.as_deref_mut())? {
                return self.call_word_inner_impl(f, recv, args, doc, defer);
            }
            if name == "addEventListener" {
                return self.call_add_event_listener_with_signal(recv, args, doc);
            }
            return call_method_builtin(self, recv, &name, args, doc);
        }
        if let Some(nid) = recv.as_nat_id() {
            if matches!(self.native_fns.get(nid as usize), Some(NativeFn::SymbolCtor)) {
                let name = self.syms.resolve(sym).to_string();
                if let Some(fn_w) = self.get_symbol_static_prop(&name)? {
                    return self.call_word_inner_impl(fn_w, recv, args, doc, defer);
                }
            }
        }
        if let Some(sid) = recv.as_str_id() {
            if let Some(desc_opt) = self.sym_descs.get(&sid).cloned() {
                let name = self.syms.resolve(sym);
                if name == "toString" {
                    let s = format!("Symbol({})", desc_opt.as_deref().unwrap_or(""));
                    return Ok(self.alloc_str(s));
                }
                if name == "valueOf" {
                    return Ok(recv);
                }
            }
        }
        if let Some(cid) = recv.as_class_id() {
            match self.lookup_class_static_prop(cid, sym) {
                Some(ClassStaticLookup::Prop(f)) => {
                    return self.call_word_inner_impl(f, recv, args, doc, defer);
                }
                Some(ClassStaticLookup::Method(pid)) => {
                    return self.exec_class_frame_impl(pid, recv, args, doc, defer);
                }
                None => {
                    let gname = self.syms.resolve(sym);
                    if let Some(gsym) = self.syms.get(&format!("{PREFIX_GET}{gname}")) {
                        if let Some(ClassStaticLookup::Method(pid)) = self.lookup_class_static_prop(cid, gsym) {
                            let f = self.exec_class_frame(pid, recv, &[], doc.as_deref_mut())?;
                            return self.call_word_inner_impl(f, recv, args, doc, defer);
                        }
                    }
                }
            }
            if !crate::reg_intrinsics::reg_webapi::is_singleton_class(self, cid) {
                let name = self.syms.resolve(sym).to_string();
                if let Some(res) = self.try_call_fn_method(
                    recv,
                    &name,
                    args,
                    doc.as_deref_mut(),
                    defer.as_deref_mut(),
                )? {
                    return Ok(res);
                }
            }
        }
        if recv.as_class_id().is_some() {
            if let Some(oid) = self.get_callable_props_oid(recv) {
                let prop_name = self.syms.resolve(sym).to_string();
                if let Some(f) = self.lookup_callable_props_chain(
                    recv,
                    oid,
                    sym,
                    &prop_name,
                    doc.as_deref_mut(),
                )? {
                    return self.call_word_inner_impl(f, recv, args, doc, defer);
                }
            }
        }
        if let Some(eid) = recv.as_elem_id() {
            if !self.accessors.is_empty() {
                if let Some(exp_oid) = self.elem_expandos.get(&eid).copied() {
                    if let Some(f) = self.try_get_accessor_prop(recv, exp_oid, sym, doc.as_deref_mut())? {
                        return self.call_word_inner_impl(f, recv, args, doc, defer);
                    }
                }
            }
            if let Some(f) = self.get_elem_expando(eid, sym) {
                return self.call_word_inner_impl(f, recv, args, doc, defer);
            }
            let name = self.syms.resolve(sym).to_string();
            if let Some(f) = self.try_get_ce_elem_prop(recv, eid, sym, &name, doc.as_deref_mut())? {
                return self.call_word_inner_impl(f, recv, args, doc, defer);
            }
            if name == "addEventListener" {
                return self.call_add_event_listener_with_signal(recv, args, doc);
            }
            return call_method_builtin(self, recv, &name, args, doc.as_deref_mut());
        }
        if recv.as_arr_id().is_some() {
            if let Some(cid) = self.container_class_id_of(recv) {
                if let Some(pid) = self.lookup_class_method(cid, sym) {
                    return self.exec_class_frame_impl(pid, recv, args, doc, defer);
                }
            }
            if let Some(poid) = self.get_callable_props_oid(recv) {
                if !self.arr_oid_has_proto_kind(poid, BuiltInProtoKind::Array) {
                    let name = self.syms.resolve(sym).to_string();
                    if self.arr_oid_has_proto_kind(poid, BuiltInProtoKind::Object)
                        && crate::reg_intrinsics_std::is_object_proto_method(&name)
                    {
                        return crate::reg_intrinsics_std::call_object_proto_method(
                            self, recv, &name, args, doc,
                        );
                    }
                    return Err(JsTrap::TypeError(format!("{name} is not a function")));
                }
            }
        } else if self.get_callable_props_oid(recv).is_none() {
            if let Some(cid) = self.container_class_id_of(recv) {
                if let Some(pid) = self.lookup_class_method(cid, sym) {
                    return self.exec_class_frame_impl(pid, recv, args, doc, defer);
                }
            }
        }
        let name = self.syms.resolve(sym).to_string();
        if recv.as_host() == Some(HostBuiltin::Document) {
            if let Some(f) = self.try_get_document_proto_method(sym)? {
                return self.call_word_inner_impl(f, recv, args, doc, defer);
            }
        }
        if name == "call" && !self.is_callable_word(recv) {
            return Err(JsTrap::TypeError(format!("not callable: {}", self.format_word(recv))));
        }
        if name == "addEventListener" {
            return self.call_add_event_listener_with_signal(recv, args, doc);
        }
        if recv.as_set_id().is_some() && Self::is_set_es2025_method(&name) {
            return self.exec_set_es2025_method(recv, &name, args, doc);
        }
        call_method_builtin(self, recv, &name, args, doc)
    }
}
