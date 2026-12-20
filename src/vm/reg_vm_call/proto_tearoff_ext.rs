use crate::constants::vm_sentinels::{
    KEY_PRIM_VAL, PREFIX_GET, PREFIX_SET, REGEX_MAX_STEPS, SENTINEL_CHAR,
};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_intrinsics::call_method_builtin;
use crate::vm::reg_mop_cap::CapEffect;
use crate::reg_vm::{NativeFn, RegVm};
use crate::zero_js_ast::JsTrap;

impl RegVm {
    pub(crate) fn is_regexp_val(
        &mut self,
        w: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<bool, JsTrap> {
        if !Self::is_non_prim(w) {
            return Ok(false);
        }
        if let Some(sym_w) = self.get_symbol_static_prop("match")? {
            let match_key = self.format_word(sym_w);
            let matcher = self.get_prop_by_name_val(w, &match_key, doc.as_deref_mut())?;
            if matcher != JsWord::UNDEFINED {
                return Ok(self.is_truthy(matcher));
            }
        }
        Ok(w.as_obj_id().is_some_and(|oid| self.is_internal_regexp_oid(oid)))
    }

    pub(crate) fn regexp_exec_step(
        &mut self,
        rx: JsWord,
        s_w: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let exec_fn = self.get_prop_by_name_val(rx, "exec", doc.as_deref_mut())?;
        if self.is_callable_word(exec_fn) {
            let res = self.call_word(exec_fn, rx, &[s_w], doc)?;
            if res != JsWord::NULL && !Self::is_non_prim(res) {
                return self.throw_catchable_type_error(
                    "RegExp exec method must return an Object or null",
                );
            }
            return Ok(res);
        }
        if let Some(oid) = rx.as_obj_id().filter(|&id| self.is_internal_regexp_oid(id)) {
            return self.exec_regexp(oid, &[s_w], true);
        }
        self.throw_catchable_type_error("RegExp.prototype method requires a RegExp or exec")
    }

    pub(super) fn exec_fn_has_instance(
        &mut self,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&Document>,
    ) -> JsWord {
        let lhs = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        if !self.is_callable_word(this_val) || !Self::is_non_prim(lhs) {
            return JsWord::FALSE;
        }
        JsWord::from_bool(self.eval_instanceof(lhs, this_val, doc))
    }

    pub(super) fn exec_regexp_test(
        &mut self,
        this_val: JsWord,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if !Self::is_non_prim(this_val) {
            return self.throw_catchable_type_error("RegExp.prototype.test called on non-object");
        }
        let s_arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        let s_str = self.to_string_word(s_arg, doc.as_deref_mut())?;
        let s_w = self.alloc_str(s_str);
        let res = self.regexp_exec_step(this_val, s_w, doc)?;
        Ok(JsWord::from_bool(res != JsWord::NULL))
    }

    fn construct_regexp_from_args(
        &mut self,
        pat_w: JsWord,
        flg_w: JsWord,
        pat_is_re: bool,
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let (pat, flg) = if pat_is_re {
            let src_w = self.get_prop_by_name_val(pat_w, "source", doc.as_deref_mut())?;
            let pat = if src_w == JsWord::UNDEFINED {
                String::new()
            } else {
                self.to_string_word(src_w, doc.as_deref_mut())?
            };
            let flg = if flg_w == JsWord::UNDEFINED {
                let fw = self.get_prop_by_name_val(pat_w, "flags", doc.as_deref_mut())?;
                if fw == JsWord::UNDEFINED {
                    String::new()
                } else {
                    self.to_string_word(fw, doc)?
                }
            } else {
                self.to_string_word(flg_w, doc)?
            };
            (pat, flg)
        } else {
            let pat = if pat_w == JsWord::UNDEFINED {
                String::new()
            } else {
                self.to_string_word(pat_w, doc.as_deref_mut())?
            };
            let flg = if flg_w == JsWord::UNDEFINED {
                String::new()
            } else {
                self.to_string_word(flg_w, doc)?
            };
            (pat, flg)
        };
        self.alloc_regexp(&pat, &flg)
    }

    pub(super) fn eval_regexp_ctor_call(
        &mut self,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let pat_w = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        let flg_w = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
        let pat_is_re = self.is_regexp_val(pat_w, doc.as_deref_mut())?;
        if pat_is_re && flg_w == JsWord::UNDEFINED {
            let pat_ctor = self.get_prop_by_name_val(pat_w, "constructor", doc.as_deref_mut())?;
            let re_ctor = self.find_nat_ctor_word("RegExp", |f| matches!(f, NativeFn::RegExpCtor));
            if re_ctor.is_some_and(|rc| pat_ctor == rc) {
                return Ok(pat_w);
            }
        }
        self.construct_regexp_from_args(pat_w, flg_w, pat_is_re, doc)
    }

    pub(super) fn eval_regexp_ctor_new(
        &mut self,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let pat_w = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        let flg_w = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
        let pat_is_re = self.is_regexp_val(pat_w, doc.as_deref_mut())?;
        if pat_w.as_obj_id().is_some_and(|oid| self.is_internal_regexp_oid(oid)) {
            let (pat, flg) = self.regexp_args(args);
            return self.alloc_regexp(&pat, &flg);
        }
        self.construct_regexp_from_args(pat_w, flg_w, pat_is_re, doc)
    }

    fn to_prop_key_str(
        &mut self,
        key_w: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<String, JsTrap> {
        if key_w
            .as_str_id()
            .is_some_and(|sid| self.sym_descs.contains_key(&sid))
            || self.unwrap_symbol_value(key_w).is_some()
        {
            Ok(self.format_word(key_w))
        } else {
            self.to_string_word(key_w, doc)
        }
    }

    pub(super) fn exec_typed_array_getter_tearoff(
        &mut self,
        method: &str,
        this_val: JsWord,
    ) -> Result<Option<JsWord>, JsTrap> {
        let is_tag = method == "Symbol(Symbol.toStringTag)";
        if !is_tag && !matches!(method, "buffer" | "byteLength" | "byteOffset" | "length") {
            return Ok(None);
        }
        let target = self.unwrap_proxy_target_word(this_val)?;
        if let Some(uid) = target.as_u8a_id() {
            if is_tag {
                return Ok(Some(self.alloc_str("Uint8Array".to_string())));
            }
            let val = crate::reg_intrinsics::reg_webapi::webapi_u8a_prop(self, uid, method)?
                .unwrap_or(JsWord::UNDEFINED);
            return Ok(Some(val));
        }
        if let Some(oid) = target.as_obj_id().filter(|&o| self.is_branded_web_kind(o, "TypedArray")) {
            use crate::constants::vm_sentinels::{KEY_TA_ARR, KEY_TA_KIND, KEY_TA_LEN, KEY_TA_OFFSET};
            let kind_w = self.get_obj_prop_by_name(oid, KEY_TA_KIND);
            if is_tag {
                return Ok(Some(kind_w.unwrap_or(JsWord::UNDEFINED)));
            }
            let val = match method {
                "buffer" => match self.get_obj_prop_by_name(oid, KEY_TA_ARR).and_then(|w| w.as_u8a_id()) {
                    Some(uid) => crate::reg_intrinsics::reg_webapi::webapi_u8a_prop(self, uid, "buffer")?
                        .unwrap_or(JsWord::UNDEFINED),
                    None => self.get_obj_prop_by_name(oid, "buffer").unwrap_or(JsWord::UNDEFINED),
                },
                "byteOffset" => {
                    let off = self
                        .get_obj_prop_by_name(oid, KEY_TA_OFFSET)
                        .map_or(0, |w| self.to_num(w).max(0.0) as usize);
                    JsWord::from_int(off as i32)
                }
                _ => {
                    let len = self
                        .get_obj_prop_by_name(oid, KEY_TA_LEN)
                        .map_or(0, |w| self.to_num(w).max(0.0) as usize);
                    let scale = if method == "length" {
                        1
                    } else {
                        kind_w
                            .and_then(|w| w.as_str_id())
                            .and_then(|sid| self.strings.get(sid as usize).map(String::as_str))
                            .map_or(1, |k| match k {
                                "Float64Array" | "BigInt64Array" | "BigUint64Array" => 8,
                                "Float32Array" | "Int32Array" | "Uint32Array" => 4,
                                "Int16Array" | "Uint16Array" => 2,
                                _ => 1,
                            })
                    };
                    JsWord::from_int(len.saturating_mul(scale) as i32)
                }
            };
            return Ok(Some(val));
        }
        if is_tag {
            return Ok(Some(JsWord::UNDEFINED));
        }
        self.throw_catchable_type_error(&format!(
            "Method get %TypedArray%.prototype.{method} called on incompatible receiver"
        ))
        .map(Some)
    }

    fn exec_object_annex_b_accessor(
        &mut self,
        method: &str,
        this_val: JsWord,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if this_val.is_nullish() {
            return self.throw_catchable_type_error("Cannot convert undefined or null to object");
        }
        let is_define = matches!(method, "__defineGetter__" | "__defineSetter__");
        let is_getter = matches!(method, "__defineGetter__" | "__lookupGetter__");
        if is_define {
            let func = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            if !self.is_callable_word(func) {
                return self.throw_catchable_type_error(&format!(
                    "Object.prototype.{method}: Expecting function"
                ));
            }
            let key_w = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let key = self.to_prop_key_str(key_w, doc.as_deref_mut())?;
            if this_val.as_obj_id().is_some_and(|oid| {
                self.objects
                    .get(oid as usize)
                    .is_some_and(|o| o.sealed_proto)
            }) {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            self.guard_capability(this_val, CapEffect::DefineAccessorProp { name: &key })?;
            let Some(oid) = this_val.as_obj_id() else {
                if this_val.as_host().is_some() {
                    return Err(JsTrap::PrototypePollutionBlocked);
                }
                return Ok(JsWord::UNDEFINED);
            };
            let sym = self.syms.intern(&key);
            if let Some(o) = self.objects.get(oid as usize) {
                let exists = self.shapes.lookup(o.shape, sym).is_some()
                    || self.get_accessor(oid, sym).is_some();
                if o.frozen || ((o.sealed || o.non_extensible) && !exists) {
                    return self.throw_catchable_type_error(
                        "Cannot define property on non-extensible object",
                    );
                }
            }
            let (prev_g, prev_s) = self
                .get_accessor(oid, sym)
                .unwrap_or((JsWord::UNDEFINED, JsWord::UNDEFINED));
            let (next_g, next_s) = if is_getter { (func, prev_s) } else { (prev_g, func) };
            self.set_accessor(oid, sym, next_g, next_s);
            return Ok(JsWord::UNDEFINED);
        }
        let key_w = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        let key = self.to_prop_key_str(key_w, doc.as_deref_mut())?;
        let sym = self.syms.get(&key);
        let pfx = if is_getter { PREFIX_GET } else { PREFIX_SET };
        let pfx_sym = self.syms.get(&format!("{pfx}{key}"));
        let mut cur = this_val;
        for _ in 0..REGEX_MAX_STEPS.min(32) {
            if cur.is_nullish() {
                break;
            }
            let Some(oid) = cur.as_obj_id() else {
                break;
            };
            if let Some(s) = sym {
                if let Some((g, st)) = self.get_accessor(oid, s) {
                    return Ok(if is_getter { g } else { st });
                }
            }
            if let Some(ps) = pfx_sym {
                if let Some(pid) = self.user_proto_method_pid(oid, ps) {
                    return self.alloc_method_closure(pid);
                }
            }
            if let Some(s) = sym {
                if self
                    .objects
                    .get(oid as usize)
                    .is_some_and(|o| self.shapes.lookup(o.shape, s).is_some())
                {
                    return Ok(JsWord::UNDEFINED);
                }
            }
            let next = self.resolve_dunder_proto_read(cur, doc.as_deref())?;
            if next == cur {
                break;
            }
            cur = next;
        }
        Ok(JsWord::UNDEFINED)
    }

    pub(super) fn exec_object_proto_tearoff(
        &mut self,
        method: &str,
        this_val: JsWord,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        match method {
            "__proxy_revocable" => {
                let proxy = self.alloc_proxy_obj(args)?;
                let poid = proxy.as_obj_id().unwrap_or(0);
                let revoke = self.alloc_native(NativeFn::ProxyRevoke(poid))?;
                let res = self.alloc_obj(None)?;
                self.set_obj_prop_name(res, "proxy", proxy)?;
                self.set_obj_prop_name(res, "revoke", revoke)?;
                Ok(res)
            }
            "__defineGetter__" | "__defineSetter__" | "__lookupGetter__" | "__lookupSetter__" => {
                self.exec_object_annex_b_accessor(method, this_val, args, doc)
            }
            "hasOwnProperty" => {
                if this_val.is_nullish() {
                    return Err(JsTrap::TypeError(
                        "cannot convert undefined or null to object".to_string(),
                    ));
                }
                let prop = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                let has = self.has_own_prop_name(this_val, &prop)?;
                Ok(JsWord::from_bool(has))
            }
            "toString" => {
                if !this_val.is_nullish() {
                    if let Some(tag_key) = self
                        .get_symbol_static_prop("toStringTag")?
                        .map(|kw| self.format_word(kw))
                    {
                        let tv = self.get_prop_by_name_val(this_val, &tag_key, doc.as_deref_mut())?;
                        if let Some(sid) =
                            tv.as_str_id().filter(|id| !self.sym_descs.contains_key(id))
                        {
                            let custom = self.strings.get(sid as usize).cloned().unwrap_or_default();
                            return Ok(self.alloc_str(format!("[object {custom}]")));
                        }
                    }
                }
                let tag = if this_val == JsWord::UNDEFINED {
                    "[object Undefined]"
                } else if this_val == JsWord::NULL {
                    "[object Null]"
                } else if this_val.as_arr_id().is_some() {
                    "[object Array]"
                } else if this_val.as_func_id().is_some()
                    || this_val.as_class_id().is_some_and(|cid| {
                        !crate::reg_intrinsics::reg_webapi::is_singleton_class(self, cid)
                    })
                    || this_val.as_nat_id().is_some_and(|nid| {
                        !matches!(self.native_fns.get(nid as usize), Some(NativeFn::ReflectObj))
                    })
                {
                    "[object Function]"
                } else if this_val
                    .as_str_id()
                    .is_some_and(|sid| self.sym_descs.contains_key(&sid))
                    || self.unwrap_symbol_value(this_val).is_some()
                {
                    "[object Symbol]"
                } else if this_val.as_str_id().is_some() {
                    "[object String]"
                } else if this_val.is_number() {
                    "[object Number]"
                } else if this_val == JsWord::TRUE || this_val == JsWord::FALSE {
                    "[object Boolean]"
                } else if this_val.as_map_id().is_some() {
                    "[object Map]"
                } else if this_val.as_set_id().is_some() {
                    "[object Set]"
                } else if this_val.as_prom_id().is_some() {
                    "[object Promise]"
                } else if this_val.as_u8a_id().is_some() {
                    "[object Uint8Array]"
                } else if let Some(oid) = this_val.as_obj_id() {
                    if let Some(kind_str) = self
                        .get_obj_prop_by_name(oid, crate::constants::vm_sentinels::KEY_KIND)
                        .and_then(|w| w.as_str_id())
                        .and_then(|sid| self.strings.get(sid as usize).map(String::as_str))
                    {
                        if kind_str == "TypedArray" {
                            if let Some(ta_kind) = self
                                .get_obj_prop_by_name(
                                    oid,
                                    crate::constants::vm_sentinels::KEY_TA_KIND,
                                )
                                .and_then(|w| w.as_str_id())
                                .and_then(|sid| self.strings.get(sid as usize).cloned())
                            {
                                return Ok(self.alloc_str(format!("[object {ta_kind}]")));
                            }
                        } else if kind_str == "Arguments" {
                            return Ok(self.alloc_str("[object Arguments]".to_string()));
                        }
                    }
                    if let Some(pv) = self.get_obj_prop_by_name(oid, KEY_PRIM_VAL) {
                        if pv.as_str_id().is_some_and(|sid| !self.sym_descs.contains_key(&sid)) {
                            return Ok(self.alloc_str("[object String]".to_string()));
                        } else if pv.is_number() {
                            return Ok(self.alloc_str("[object Number]".to_string()));
                        } else if pv.is_bool() {
                            return Ok(self.alloc_str("[object Boolean]".to_string()));
                        } else if pv.is_bigint() {
                            return Ok(self.alloc_str("[object BigInt]".to_string()));
                        }
                    }
                    if self.get_obj_prop_by_name(oid, "__date_ms").is_some() {
                        "[object Date]"
                    } else if self.get_obj_prop_by_name(oid, "source").is_some()
                        && self.get_obj_prop_by_name(oid, "flags").is_some()
                    {
                        "[object RegExp]"
                    } else if self.get_obj_prop_by_name(oid, "name").is_some()
                        && self.get_obj_prop_by_name(oid, "message").is_some()
                    {
                        "[object Error]"
                    } else {
                        "[object Object]"
                    }
                } else if let Some(eid) = this_val.as_elem_id() {
                    let iface = self.elem_webidl_iface_name(eid, doc.as_deref());
                    return Ok(self.alloc_str(format!("[object {iface}]")));
                } else if this_val.as_host() == Some(crate::nanbox::HostBuiltin::Document) {
                    "[object Document]"
                } else {
                    "[object Object]"
                };
                Ok(self.alloc_str(tag.to_string()))
            }
            "valueOf" => Ok(this_val),
            "isPrototypeOf" => {
                let mut cur = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                let is_prim = cur.is_nullish()
                    || cur.is_number()
                    || cur.is_bool()
                    || cur.is_bigint()
                    || cur.as_str_id().is_some();
                if !is_prim {
                    if let Some(proto_oid) = this_val.as_obj_id() {
                        for _ in 0..32 {
                            if cur.is_nullish() {
                                break;
                            }
                            let next = self.resolve_dunder_proto_read(cur, doc.as_deref())?;
                            if next.as_obj_id() == Some(proto_oid) {
                                return Ok(JsWord::TRUE);
                            }
                            if next == cur {
                                break;
                            }
                            cur = next;
                        }
                    }
                }
                Ok(JsWord::FALSE)
            }
            "propertyIsEnumerable" => {
                let prop = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                if prop.starts_with(SENTINEL_CHAR) {
                    return Ok(JsWord::FALSE);
                }
                if !self.proxy_targets.is_empty()
                    && this_val
                        .as_obj_id()
                        .is_some_and(|oid| self.proxy_targets.contains_key(&oid))
                {
                    let desc = self.get_own_prop_desc_word_depth(
                        this_val,
                        &prop,
                        doc.as_deref_mut(),
                        0,
                    )?;
                    let ok = desc
                        .as_obj_id()
                        .and_then(|doid| self.get_obj_prop_by_name(doid, "enumerable"))
                        .is_some_and(|w| self.is_truthy(w));
                    return Ok(JsWord::from_bool(ok));
                }
                let has = if let Some(oid) = this_val.as_obj_id() {
                    self.syms.get(&prop).is_some_and(|sym| {
                        self.objects
                            .get(oid as usize)
                            .is_some_and(|o| self.shapes.lookup(o.shape, sym).is_some())
                            && self.is_prop_enumerable(oid, sym)
                    })
                } else if let Some(aid) = this_val.as_arr_id() {
                    prop.parse::<usize>().is_ok_and(|i| {
                        self.arrays.get(aid as usize).is_some_and(|a| i < a.len())
                            && !self.is_array_hole(aid, i)
                    })
                } else {
                    false
                };
                Ok(JsWord::from_bool(has))
            }
            "toLocaleString" => {
                if this_val.is_nullish() {
                    return self.throw_catchable_type_error(
                        "Cannot convert undefined or null to object",
                    );
                }
                let f = self.get_prop_by_name_val(this_val, "toString", doc.as_deref_mut())?;
                self.call_word(f, this_val, &[], doc)
            }
            _ => call_method_builtin(self, this_val, method, args, doc),
        }
    }

    pub(crate) fn exec_regexp_match_all_iter(
        &mut self,
        rx: JsWord,
        s_str: &str,
        mut doc: Option<&mut Document>,
    ) -> Result<Vec<JsWord>, JsTrap> {
        let flg_w = self.get_prop_by_name_val(rx, "flags", doc.as_deref_mut())?;
        let flg = if flg_w == JsWord::UNDEFINED {
            String::new()
        } else {
            self.to_string_word(flg_w, doc.as_deref_mut())?
        };
        if !flg.contains('g') {
            return self.throw_catchable_type_error("matchAll requires global RegExp");
        }
        let s_w = self.alloc_str(s_str.to_string());
        let src_w = self.get_prop_by_name_val(rx, "source", doc.as_deref_mut())?;
        let pat = if src_w == JsWord::UNDEFINED {
            String::new()
        } else {
            self.to_string_word(src_w, doc.as_deref_mut())?
        };
        let li_w = self.get_prop_by_name_val(rx, "lastIndex", doc.as_deref_mut())?;
        let saved_li = self.to_num(li_w).max(0.0) as i32;
        let clone_rx = self.alloc_regexp(&pat, &flg)?;
        self.set_obj_prop_name_doc(clone_rx, "lastIndex", JsWord::from_int(saved_li), doc.as_deref_mut())?;
        let mut out = Vec::new();
        for _ in 0..REGEX_MAX_STEPS {
            let m = self.regexp_exec_step(clone_rx, s_w, doc.as_deref_mut())?;
            if m == JsWord::NULL {
                break;
            }
            let m0_w = self.get_prop_by_name_val(m, "0", doc.as_deref_mut())?;
            let m0 = self.to_string_word(m0_w, doc.as_deref_mut())?;
            out.push(m);
            if m0.is_empty() {
                let li = self.get_prop_by_name_val(clone_rx, "lastIndex", doc.as_deref_mut())?;
                let next_idx = (self.to_num(li).max(0.0) as i32).saturating_add(1);
                self.set_obj_prop_name_doc(
                    clone_rx,
                    "lastIndex",
                    JsWord::from_int(next_idx),
                    doc.as_deref_mut(),
                )?;
            }
        }
        Ok(out)
    }
}
