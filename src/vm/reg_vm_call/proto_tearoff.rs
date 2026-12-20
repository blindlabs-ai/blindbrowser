use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_intrinsics::{call_method_builtin, call_method_builtin_native};
use crate::reg_vm::{
    BuiltInProtoKind, NativeFn, RegVm,
};
use crate::zero_js_ast::JsTrap;
use super::ctors_prom::PrimBrand;

impl RegVm {
    fn check_webidl_receiver_or_throw(
        &mut self,
        iface: &str,
        raw_recv: JsWord,
        doc: Option<&Document>,
    ) -> Result<JsWord, JsTrap> {
        match crate::webapi::webidl_meta::webidl_check_receiver(self, iface, raw_recv, doc) {
            crate::webapi::webidl_meta::ReceiverCheck::Ok(w) => Ok(w),
            crate::webapi::webidl_meta::ReceiverCheck::TypeError(msg) => {
                crate::webapi::webidl_nonnode_proto::throw_webidl_type_error(self, msg)
            }
        }
    }

    fn is_obj_proto_method_for_iface(iface: &str, method: &str) -> bool {
        matches!(
            method,
            "hasOwnProperty"
                | "isPrototypeOf"
                | "propertyIsEnumerable"
                | "valueOf"
                | "toLocaleString"
        ) || (method == "toString"
            && !crate::webapi::webidl_meta::is_webidl_member_for_iface(iface, "toString"))
    }

    pub(super) fn map_webidl_catch_type_error(
        &mut self,
        res: Result<JsWord, JsTrap>,
    ) -> Result<JsWord, JsTrap> {
        match res {
            Err(JsTrap::TypeError(msg)) if self.catch_depth > 0 => {
                crate::webapi::webidl_nonnode_proto::throw_webidl_type_error(self, msg)
            }
            other => other,
        }
    }

    pub(crate) fn unwrap_proxy_target_word(&self, mut w: JsWord) -> Result<JsWord, JsTrap> {
        for _ in 0..crate::constants::vm_sentinels::MAX_PROXY_DEPTH {
            let Some(oid) = w.as_obj_id() else {
                return Ok(w);
            };
            let Some(&(target, _)) = self.proxy_targets.get(&oid) else {
                return Ok(w);
            };
            if target == JsWord::UNDEFINED {
                return Err(JsTrap::TypeError(
                    "Cannot perform operation on a proxy that has been revoked".to_string(),
                ));
            }
            w = target;
        }
        Err(JsTrap::CallDepthExceeded)
    }

    fn call_doc_or_native(
        &mut self,
        recv: JsWord,
        method: &str,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if let Some(eid) = recv.as_elem_id() {
            if matches!(
                method,
                "getBBox" | "getComputedTextLength" | "getTotalLength" | "getPointAtLength"
            ) {
                if let Some(res) = crate::webapi::webapi_svg_geom::try_call_svg_geom_method(
                    self,
                    eid as usize,
                    method,
                    args,
                    doc.as_deref_mut(),
                )? {
                    return Ok(res);
                }
            }
            let is_subdoc = doc
                .as_deref()
                .unwrap_or(&self.detached_dom)
                .is_document_node(eid as usize);
            if is_subdoc {
                if let Some(res) = crate::webapi::reg_webapi::try_call_document_webapi_method(
                    self,
                    recv,
                    eid as usize,
                    false,
                    method,
                    args,
                    doc.as_deref_mut(),
                )? {
                    return Ok(res);
                }
            }
        }
        call_method_builtin_native(self, recv, method, args, doc)
    }

    pub(crate) fn exec_proto_tearoff(
        &mut self,
        kind: BuiltInProtoKind,
        method: &str,
        this_val: JsWord,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        match kind {
            BuiltInProtoKind::Object => {
                self.exec_object_proto_tearoff(method, this_val, args, doc)
            }
            BuiltInProtoKind::Function => match method {
                "Symbol(Symbol.hasInstance)" => {
                    Ok(self.exec_fn_has_instance(this_val, args, doc.as_deref()))
                }
                "call" => {
                    let recv = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let rest = args.get(1..).unwrap_or(&[]);
                    let res = self.call_word(this_val, recv, rest, doc);
                    self.map_webidl_catch_type_error(res)
                }
                "apply" => {
                    let recv = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let arg_list = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                    let arr_args = self.read_apply_args_list(arg_list, true, doc.as_deref_mut())?;
                    let res = self.call_word(this_val, recv, &arr_args, doc);
                    self.map_webidl_catch_type_error(res)
                }
                "bind" => {
                    let recv = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let bound_args = args.get(1..).unwrap_or(&[]).to_vec();
                    self.alloc_native(NativeFn::BoundFn {
                        func: this_val,
                        this_val: recv,
                        bound_args,
                    })
                }
                "toString" => Ok(self.alloc_str(self.format_fn_to_string(this_val))),
                _ => {
                    let res = call_method_builtin(self, this_val, method, args, doc);
                    self.map_webidl_catch_type_error(res)
                }
            },
            BuiltInProtoKind::Array => {
                if this_val.as_arr_id().is_some() {
                    return call_method_builtin(self, this_val, method, args, doc);
                }
                if method == "push" && this_val.as_obj_id().is_some() {
                    const MAX_SAFE_LEN: u64 = 9_007_199_254_740_991;
                    let len_w = self.get_prop_by_name_val(this_val, "length", doc.as_deref_mut())?;
                    let len_f = self.to_num(len_w);
                    let len: u64 = if len_f.is_nan() || len_f <= 0.0 {
                        0
                    } else if len_f >= MAX_SAFE_LEN as f64 {
                        MAX_SAFE_LEN
                    } else {
                        len_f.trunc() as u64
                    };
                    let arg_count = args.len() as u64;
                    if len + arg_count > MAX_SAFE_LEN {
                        return Err(JsTrap::TypeError("Invalid array length".to_string()));
                    }
                    for (i, &arg) in args.iter().enumerate() {
                        let idx_key = (len + i as u64).to_string();
                        self.set_obj_prop_name_doc(this_val, &idx_key, arg, doc.as_deref_mut())?;
                    }
                    let new_len_w = JsWord::from_num((len + arg_count) as f64);
                    self.set_obj_prop_name_doc(this_val, "length", new_len_w, doc)?;
                    return Ok(new_len_w);
                }
                let items: Vec<JsWord> = if let Some(_oid) = this_val.as_obj_id() {
                    let len_w = self.get_prop_by_name_val(this_val, "length", doc.as_deref_mut())?;
                    let len = (self.to_num(len_w).max(0.0) as usize).min(65536);
                    let mut out = Vec::with_capacity(len);
                    for i in 0..len {
                        let v = self.get_prop_by_name_val(this_val, &i.to_string(), doc.as_deref_mut())?;
                        out.push(v);
                    }
                    out
                } else if let Some(sid) = this_val.as_str_id() {
                    let s = self.strings.get(sid as usize).cloned().unwrap_or_default();
                    s.chars().take(65536).map(|c| self.alloc_str(c.to_string())).collect()
                } else if let Some(uid) = this_val.as_u8a_id() {
                    self.u8arrays
                        .get(uid as usize)
                        .map(|v| v.iter().take(65536).map(|&b| JsWord::from_int(i32::from(b))).collect())
                        .unwrap_or_default()
                } else {
                    return call_method_builtin(self, this_val, method, args, doc);
                };
                let tmp = self.alloc_arr(items)?;
                let tmp_aid = tmp.as_arr_id();
                let res = call_method_builtin(self, tmp, method, args, doc)?;
                if matches!(method, "push" | "pop" | "splice" | "reverse" | "sort" | "shift" | "unshift") {
                    if let (Some(_oid), Some(aid)) = (this_val.as_obj_id(), tmp_aid) {
                        let updated = self.arrays.get(aid as usize).cloned().unwrap_or_default();
                        for (i, item) in updated.iter().enumerate() {
                            self.set_obj_prop_name(this_val, &i.to_string(), *item)?;
                        }
                        self.set_obj_prop_name(this_val, "length", JsWord::from_num(updated.len() as f64))?;
                    }
                }
                Ok(res)
            }
            BuiltInProtoKind::String => {
                match method {
                    "__static_fromCharCode" => {
                        let mut out = String::with_capacity(args.len());
                        for &w in args {
                            let code = (self.to_num(w) as u32) & 0xFFFF;
                            if let Some(ch) = char::from_u32(code) {
                                out.push(ch);
                            }
                        }
                        return Ok(self.alloc_str(out));
                    }
                    "__static_fromCodePoint" => {
                        let mut out = String::with_capacity(args.len());
                        for &w in args {
                            let n = self.to_num(w);
                            if !n.is_finite() || n < 0.0 || n > 0x10_FFFF as f64 || n.fract() != 0.0 {
                                return Err(JsTrap::TypeError("Invalid code point".to_string()));
                            }
                            if let Some(ch) = char::from_u32(n as u32) {
                                out.push(ch);
                            }
                        }
                        return Ok(self.alloc_str(out));
                    }
                    "__static_raw" => {
                        let tmpl = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                        if tmpl.is_nullish() {
                            return Err(JsTrap::TypeError(
                                "Cannot convert undefined or null to object".to_string(),
                            ));
                        }
                        let raw = self.get_prop_by_name_val(tmpl, "raw", doc.as_deref_mut())?;
                        if raw.is_nullish() {
                            return Err(JsTrap::TypeError(
                                "Cannot convert undefined or null to object".to_string(),
                            ));
                        }
                        let len_w =
                            self.get_prop_by_name_val(raw, "length", doc.as_deref_mut())?;
                        let len_f = self.to_num(len_w);
                        let len = if !len_f.is_finite() || len_f <= 0.0 {
                            0usize
                        } else {
                            (len_f.trunc() as usize).min(65_536)
                        };
                        let mut out = String::new();
                        for i in 0..len {
                            let idx = JsWord::from_int(i as i32);
                            let seg = self.get_index_accessor_or_word(
                                raw,
                                idx,
                                false,
                                doc.as_deref_mut(),
                            )?;
                            out.push_str(&self.format_word(seg));
                            if i + 1 < len {
                                if let Some(&sub) = args.get(i + 1) {
                                    out.push_str(&self.format_word(sub));
                                }
                            }
                        }
                        return Ok(self.alloc_str(out));
                    }
                    _ => {}
                }
                if matches!(method, "valueOf" | "toString") {
                    return self.unwrap_prim_brand(this_val, PrimBrand::String);
                }
                if this_val.is_nullish() {
                    return Err(JsTrap::TypeError(
                        "String.prototype method called on null or undefined".to_string(),
                    ));
                }
                let sw = if this_val
                    .as_str_id()
                    .is_some_and(|sid| !self.sym_descs.contains_key(&sid))
                {
                    this_val
                } else {
                    let s = self.to_string_word(this_val, doc.as_deref_mut())?;
                    self.alloc_str(s)
                };
                call_method_builtin(self, sw, method, args, doc)
            }
            BuiltInProtoKind::Date => {
                let target = self.unwrap_proxy_target_word(this_val)?;
                self.exec_date_method(target, method, args)
            }
            BuiltInProtoKind::Number => match method {
                "__static_isNaN" => Ok(JsWord::from_bool(args.first().and_then(|&w| w.as_f64()).is_some_and(f64::is_nan))),
                "__static_isFinite" => Ok(JsWord::from_bool(args.first().and_then(|&w| w.as_f64()).is_some_and(f64::is_finite))),
                "__static_isInteger" => Ok(JsWord::from_bool(args.first().and_then(|&w| w.as_f64()).is_some_and(|n| n.is_finite() && n.fract() == 0.0))),
                "__static_isSafeInteger" => Ok(JsWord::from_bool(args.first().and_then(|&w| w.as_f64()).is_some_and(|n| n.is_finite() && n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0))),
                _ => {
                    let nw = self.unwrap_prim_brand(this_val, PrimBrand::Number)?;
                    call_method_builtin(self, nw, method, args, doc)
                }
            },
            BuiltInProtoKind::BigInt => match method {
                "__static_asUintN" => self.eval_bigint_wrap(false, args),
                "__static_asIntN" => self.eval_bigint_wrap(true, args),
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::Error => match method {
                "toString" => {
                    if !Self::is_non_prim(this_val) {
                        return self.throw_catchable_type_error(
                            "Error.prototype.toString requires that 'this' be an Object",
                        );
                    }
                    let name_w = self.get_prop_by_name_val(
                        this_val,
                        "name",
                        doc.as_deref_mut(),
                    )?;
                    let name = if name_w == JsWord::UNDEFINED {
                        "Error".to_string()
                    } else {
                        self.to_string_word(name_w, doc.as_deref_mut())?
                    };
                    let msg_w = self.get_prop_by_name_val(
                        this_val,
                        "message",
                        doc.as_deref_mut(),
                    )?;
                    let msg = if msg_w == JsWord::UNDEFINED {
                        String::new()
                    } else {
                        self.to_string_word(msg_w, doc)?
                    };
                    let s = if name.is_empty() {
                        msg
                    } else if msg.is_empty() {
                        name
                    } else {
                        format!("{name}: {msg}")
                    };
                    Ok(self.alloc_str(s))
                }
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::RegExp => {
                if let Some(val) =
                    self.exec_builtin_getter_tearoff(kind, method, this_val, doc.as_deref_mut())?
                {
                    return Ok(val);
                }
                if matches!(
                    method,
                    "Symbol(Symbol.match)"
                        | "Symbol(Symbol.matchAll)"
                        | "Symbol(Symbol.replace)"
                        | "Symbol(Symbol.search)"
                        | "Symbol(Symbol.split)"
                ) {
                    return crate::reg_intrinsics::call_regexp_symbol_method(
                        self, method, this_val, args, doc,
                    );
                }
                if method == "test" {
                    return self.exec_regexp_test(this_val, args, doc);
                }
                let target = self.unwrap_proxy_target_word(this_val)?;
                match method {
                    "exec" => {
                        let Some(oid) = target.as_obj_id() else {
                            return Err(JsTrap::TypeError(
                                "RegExp.prototype.exec called on non-RegExp".to_string(),
                            ));
                        };
                        self.exec_regexp(oid, args, true)
                    }
                    "toString" => {
                        let Some(oid) = target.as_obj_id() else {
                            return Ok(self.alloc_str("/(?:)/".to_string()));
                        };
                        let pat = self
                            .get_obj_prop_by_name(oid, "source")
                            .map(|w| self.format_word(w))
                            .unwrap_or_default();
                        let flg = self
                            .get_obj_prop_by_name(oid, "flags")
                            .map(|w| self.format_word(w))
                            .unwrap_or_default();
                        Ok(self.alloc_str(format!("/{pat}/{flg}")))
                    }
                    _ => call_method_builtin(self, target, method, args, doc),
                }
            }
            BuiltInProtoKind::Boolean => match method {
                "valueOf" => self.unwrap_prim_brand(this_val, PrimBrand::Boolean),
                "toString" => {
                    let b = self.unwrap_prim_brand(this_val, PrimBrand::Boolean)?;
                    Ok(self.alloc_str(self.format_word(b)))
                }
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::Symbol => {
                let sym_w = self.unwrap_symbol_value(this_val);
                let desc_opt = sym_w
                    .and_then(|w| w.as_str_id())
                    .and_then(|sid| self.sym_descs.get(&sid).cloned());
                match method {
                    "description" => {
                        let Some(d_opt) = desc_opt else {
                            return Err(JsTrap::TypeError(
                                "Symbol.prototype.description requires a Symbol".to_string(),
                            ));
                        };
                        Ok(match d_opt {
                            Some(d) => self.alloc_str(d),
                            None => JsWord::UNDEFINED,
                        })
                    }
                    "toString" => {
                        let Some(d_opt) = desc_opt else {
                            return Err(JsTrap::TypeError(
                                "Symbol.prototype.toString requires a Symbol".to_string(),
                            ));
                        };
                        Ok(self.alloc_str(format!("Symbol({})", d_opt.as_deref().unwrap_or(""))))
                    }
                    "valueOf" | "Symbol(Symbol.toPrimitive)" => {
                        sym_w.ok_or_else(|| {
                            JsTrap::TypeError(
                                "Symbol.prototype method requires a Symbol".to_string(),
                            )
                        })
                    }
                    _ => call_method_builtin(self, this_val, method, args, doc),
                }
            }
            BuiltInProtoKind::Map => {
                let target = self.unwrap_proxy_target_word(this_val)?;
                if method == "size" {
                    if target.as_map_id().is_none() {
                        return self.throw_catchable_type_error(
                            "Method get Map.prototype.size called on incompatible receiver",
                        );
                    }
                    let sym = self.syms.intern("size");
                    return self.get_prop_non_obj(target, sym, doc.as_deref());
                }
                let eff = if target.as_map_id().is_some() { target } else { this_val };
                let res = call_method_builtin(self, eff, method, args, doc)?;
                if method == "set" && res == eff {
                    return Ok(this_val);
                }
                Ok(res)
            }
            BuiltInProtoKind::Set => {
                let target = self.unwrap_proxy_target_word(this_val)?;
                if method == "size" {
                    if target.as_set_id().is_none() {
                        return self.throw_catchable_type_error(
                            "Method get Set.prototype.size called on incompatible receiver",
                        );
                    }
                    let sym = self.syms.intern("size");
                    return self.get_prop_non_obj(target, sym, doc.as_deref());
                }
                let eff = if target.as_set_id().is_some() { target } else { this_val };
                if Self::is_set_es2025_method(method) {
                    return self.exec_set_es2025_method(eff, method, args, doc);
                }
                let res = call_method_builtin(self, eff, method, args, doc)?;
                if method == "add" && res == eff {
                    return Ok(this_val);
                }
                Ok(res)
            }
            BuiltInProtoKind::TypedArray
            | BuiltInProtoKind::Uint8Array
            | BuiltInProtoKind::Promise => {
                if kind == BuiltInProtoKind::Promise {
                    if let Some(static_m) = method.strip_prefix("__static_") {
                        return crate::reg_intrinsics::builtin_mop::eval_promise_static_method(
                            self, this_val, static_m, args, doc,
                        );
                    }
                }
                if kind == BuiltInProtoKind::TypedArray {
                    if let Some(val) = self.exec_typed_array_getter_tearoff(method, this_val)? {
                        return Ok(val);
                    }
                }
                let target = self.unwrap_proxy_target_word(this_val)?;
                let is_ta_obj = target
                    .as_obj_id()
                    .is_some_and(|oid| self.is_branded_web_kind(oid, "TypedArray"));
                let eff = if (matches!(
                    kind,
                    BuiltInProtoKind::TypedArray | BuiltInProtoKind::Uint8Array
                ) && (target.as_u8a_id().is_some() || is_ta_obj))
                    || (kind == BuiltInProtoKind::Promise && target.as_prom_id().is_some())
                {
                    target
                } else {
                    this_val
                };
                if matches!(
                    kind,
                    BuiltInProtoKind::TypedArray | BuiltInProtoKind::Uint8Array
                ) && eff.as_u8a_id().is_none()
                    && !is_ta_obj
                {
                    return self.throw_error_kind(
                        "TypeError",
                        &format!("Method %TypedArray%.prototype.{method} called on incompatible receiver"),
                    );
                }
                if kind == BuiltInProtoKind::Promise && eff.as_prom_id().is_none() {
                    if method == "catch" {
                        let on_rej = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                        let then_fn = self.get_prop_by_name_val(
                            eff,
                            "then",
                            doc.as_deref_mut(),
                        )?;
                        return self.call_word(then_fn, eff, &[JsWord::UNDEFINED, on_rej], doc);
                    }
                    if method == "finally" {
                        if !Self::is_non_prim(eff) {
                            return Err(JsTrap::TypeError(
                                "Promise.prototype.finally called on non-object".to_string(),
                            ));
                        }
                        let ctor = crate::reg_intrinsics_std::resolve_promise_species_ctor(
                            self,
                            eff,
                            doc.as_deref_mut(),
                        )?;
                        let on_fin = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                        let (then_fin, catch_fin) = if self.is_callable_word(on_fin) {
                            let tf = self.alloc_native(NativeFn::PromFinallyThunk {
                                ctor,
                                on_finally: on_fin,
                                is_reject: false,
                            })?;
                            let cf = self.alloc_native(NativeFn::PromFinallyThunk {
                                ctor,
                                on_finally: on_fin,
                                is_reject: true,
                            })?;
                            (tf, cf)
                        } else {
                            (on_fin, on_fin)
                        };
                        let then_fn = self.get_prop_by_name_val(
                            eff,
                            "then",
                            doc.as_deref_mut(),
                        )?;
                        return self.call_word(then_fn, eff, &[then_fin, catch_fin], doc);
                    }
                }
                call_method_builtin(self, eff, method, args, doc)
            }
            BuiltInProtoKind::WebClass(cid) => {
                if let Some(val) =
                    self.exec_builtin_getter_tearoff(kind, method, this_val, doc.as_deref_mut())?
                {
                    return Ok(val);
                }
                let cls_name = self.classes.get(cid as usize).map(|c| self.syms.resolve(c.name));
                let global_default = this_val.is_nullish()
                    && (cls_name == Some(crate::constants::webapi::CLS_WINDOW)
                        || (cls_name == Some(crate::constants::webapi::CLS_EVENT_TARGET)
                            && matches!(
                                method,
                                "addEventListener" | "removeEventListener" | "dispatchEvent"
                            )));
                let is_weak = matches!(
                    cls_name,
                    Some("\x01WeakMap" | "\x01WeakSet" | "\x01WeakRef")
                );
                let raw_recv = if global_default {
                    JsWord::from_host(crate::nanbox::HostBuiltin::Window)
                } else {
                    this_val
                };
                let (recv, webidl_iface) = if let Some(iface) =
                    crate::webapi::webidl_nonnode_proto::own_webidl_iface(self, cid)
                {
                    if Self::is_obj_proto_method_for_iface(iface, method) {
                        (raw_recv, None)
                    } else {
                        (
                            self.check_webidl_receiver_or_throw(iface, raw_recv, doc.as_deref())?,
                            Some(iface),
                        )
                    }
                } else {
                    (raw_recv, None)
                };
                if let Some(iface) = webidl_iface {
                    crate::webapi::webidl_nonnode_proto::webidl_validate_live_call(
                        self,
                        iface,
                        method,
                        args,
                        doc.as_deref_mut(),
                    )?;
                }
                if method == "addEventListener" {
                    let res = self.call_add_event_listener_with_signal(recv, args, doc);
                    return self.map_webidl_catch_type_error(res);
                }
                let eff = if is_weak {
                    self.unwrap_proxy_target_word(recv)?
                } else {
                    recv
                };
                let res = self.call_doc_or_native(eff, method, args, doc);
                let res = self.map_webidl_catch_type_error(res)?;
                if is_weak && matches!(method, "set" | "add") && res == eff {
                    return Ok(recv);
                }
                Ok(res)
            }
            BuiltInProtoKind::Iterator => {
                crate::reg_intrinsics_std::call_iterator_proto_method(
                    self, this_val, method, args, doc,
                )
            }
            BuiltInProtoKind::Document => {
                let (recv, validate_doc) = if Self::is_obj_proto_method_for_iface("Document", method)
                    || (method == "toString" && this_val.as_elem_id().is_some())
                {
                    (this_val, false)
                } else {
                    (
                        self.check_webidl_receiver_or_throw("Document", this_val, doc.as_deref())?,
                        true,
                    )
                };
                if validate_doc {
                    crate::webapi::webidl_nonnode_proto::webidl_validate_live_call(
                        self,
                        "Document",
                        method,
                        args,
                        doc.as_deref_mut(),
                    )?;
                }
                if method == "addEventListener" {
                    let res = self.call_add_event_listener_with_signal(recv, args, doc);
                    return self.map_webidl_catch_type_error(res);
                }
                let res = self.call_doc_or_native(recv, method, args, doc);
                self.map_webidl_catch_type_error(res)
            }
        }
    }
}
