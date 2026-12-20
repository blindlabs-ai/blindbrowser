use crate::constants::webapi::KEY_ABORT_LISTENERS;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_intrinsics::call_method_builtin;
use crate::reg_intrinsics_std::{coll_live_pairs, ht_delete, ht_lookup, ht_upsert};
use crate::reg_vm::{
    NativeFn, RegVm,
};
use crate::zero_js_ast::JsTrap;

impl RegVm {
    pub(super) fn is_set_es2025_method(name: &str) -> bool {
        matches!(
            name,
            "union"
                | "intersection"
                | "difference"
                | "symmetricDifference"
                | "isSubsetOf"
                | "isSupersetOf"
                | "isDisjointFrom"
        )
    }

    fn set_like_keys_and_has(
        &mut self,
        other: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<(f64, Option<u32>, Option<(JsWord, JsWord)>), JsTrap> {
        if let Some(osid) = other.as_set_id() {
            let sz = coll_live_pairs(self, false, osid).len() as f64;
            return Ok((sz, Some(osid), None));
        }
        if other.is_nullish() || other.as_obj_id().is_none() {
            return Err(JsTrap::TypeError(
                "Set operation argument must be an object".to_string(),
            ));
        }
        let raw_size = self.get_prop_by_name_val(other, "size", doc.as_deref_mut())?;
        let sz = self.to_num(raw_size);
        if sz.is_nan() {
            return Err(JsTrap::TypeError("Set-like size must be a number".to_string()));
        }
        if sz < 0.0 {
            let msg = self.alloc_str("Set-like size cannot be negative".to_string());
            let err = self.alloc_error_obj("RangeError", &[msg])?;
            self.last_exc = err;
            return Err(JsTrap::RuntimeError(
                "RangeError: Set-like size cannot be negative".to_string(),
            ));
        }
        let has_fn = self.get_prop_by_name_val(other, "has", doc.as_deref_mut())?;
        if !self.is_callable_word(has_fn) {
            return Err(JsTrap::TypeError("Set-like object must have callable has".to_string()));
        }
        let keys_fn = self.get_prop_by_name_val(other, "keys", doc)?;
        if !self.is_callable_word(keys_fn) {
            return Err(JsTrap::TypeError("Set-like object must have callable keys".to_string()));
        }
        Ok((sz, None, Some((has_fn, keys_fn))))
    }

    fn collect_set_like_keys(
        &mut self,
        other: JsWord,
        other_sid: Option<u32>,
        keys_fn: Option<JsWord>,
        mut doc: Option<&mut Document>,
    ) -> Result<Vec<JsWord>, JsTrap> {
        if let Some(osid) = other_sid {
            return Ok(coll_live_pairs(self, false, osid).into_iter().map(|(k, _)| k).collect());
        }
        let kfn = keys_fn.unwrap_or(JsWord::UNDEFINED);
        let iter = self.call_word(kfn, other, &[], doc.as_deref_mut())?;
        let next_sym = self.syms.intern("next");
        let mut out = Vec::new();
        for _ in 0..1_048_576usize {
            let step = self.call_method_sym(iter, next_sym, &[], doc.as_deref_mut())?;
            let done_w = self.get_prop_by_name_val(step, "done", doc.as_deref_mut())?;
            if self.is_truthy(done_w) {
                return Ok(out);
            }
            out.push(self.get_prop_by_name_val(step, "value", doc.as_deref_mut())?);
        }
        Err(JsTrap::HeapLimitExceeded)
    }

    fn set_like_has(
        &mut self,
        other: JsWord,
        other_sid: Option<u32>,
        has_fn: Option<JsWord>,
        key: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<bool, JsTrap> {
        if let Some(osid) = other_sid {
            return Ok(ht_lookup(self, false, osid, key).is_some());
        }
        let hfn = has_fn.unwrap_or(JsWord::UNDEFINED);
        let res = self.call_word(hfn, other, &[key], doc)?;
        Ok(self.is_truthy(res))
    }

    pub(super) fn exec_set_es2025_method(
        &mut self,
        recv: JsWord,
        method: &str,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let Some(sid) = recv.as_set_id() else {
            return Err(JsTrap::TypeError(format!("Set.prototype.{method} requires a Set")));
        };
        let other = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        let (other_sz, other_sid, fns) = self.set_like_keys_and_has(other, doc.as_deref_mut())?;
        let has_fn = fns.map(|(h, _)| h);
        let keys_fn = fns.map(|(_, k)| k);
        let self_keys: Vec<JsWord> = coll_live_pairs(self, false, sid)
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        let self_sz = self_keys.len() as f64;
        match method {
            "isSubsetOf" => {
                if self_sz > other_sz {
                    return Ok(JsWord::FALSE);
                }
                for k in self_keys {
                    if !self.set_like_has(other, other_sid, has_fn, k, doc.as_deref_mut())? {
                        return Ok(JsWord::FALSE);
                    }
                }
                Ok(JsWord::TRUE)
            }
            "isSupersetOf" => {
                if self_sz < other_sz {
                    return Ok(JsWord::FALSE);
                }
                let okeys = self.collect_set_like_keys(other, other_sid, keys_fn, doc)?;
                for k in okeys {
                    if ht_lookup(self, false, sid, k).is_none() {
                        return Ok(JsWord::FALSE);
                    }
                }
                Ok(JsWord::TRUE)
            }
            "isDisjointFrom" => {
                if self_sz <= other_sz {
                    for k in self_keys {
                        if self.set_like_has(other, other_sid, has_fn, k, doc.as_deref_mut())? {
                            return Ok(JsWord::FALSE);
                        }
                    }
                } else {
                    let okeys = self.collect_set_like_keys(other, other_sid, keys_fn, doc)?;
                    for k in okeys {
                        if ht_lookup(self, false, sid, k).is_some() {
                            return Ok(JsWord::FALSE);
                        }
                    }
                }
                Ok(JsWord::TRUE)
            }
            "union" | "intersection" | "difference" | "symmetricDifference" => {
                let res_id = self.sets.len() as u32;
                self.sets.push(Vec::new());
                match method {
                    "union" => {
                        for k in self_keys {
                            ht_upsert(self, false, res_id, k, JsWord::UNDEFINED);
                        }
                        let okeys = self.collect_set_like_keys(other, other_sid, keys_fn, doc)?;
                        for k in okeys {
                            ht_upsert(self, false, res_id, k, JsWord::UNDEFINED);
                        }
                    }
                    "intersection" => {
                        if self_sz <= other_sz {
                            for k in self_keys {
                                let d = doc.as_deref_mut();
                                if self.set_like_has(other, other_sid, has_fn, k, d)? {
                                    ht_upsert(self, false, res_id, k, JsWord::UNDEFINED);
                                }
                            }
                        } else {
                            let okeys = self.collect_set_like_keys(other, other_sid, keys_fn, doc)?;
                            for k in okeys {
                                if ht_lookup(self, false, sid, k).is_some() {
                                    ht_upsert(self, false, res_id, k, JsWord::UNDEFINED);
                                }
                            }
                        }
                    }
                    "difference" => {
                        for k in self_keys {
                            let d = doc.as_deref_mut();
                            if !self.set_like_has(other, other_sid, has_fn, k, d)? {
                                ht_upsert(self, false, res_id, k, JsWord::UNDEFINED);
                            }
                        }
                    }
                    _ => {
                        for k in self_keys {
                            ht_upsert(self, false, res_id, k, JsWord::UNDEFINED);
                        }
                        let okeys = self.collect_set_like_keys(other, other_sid, keys_fn, doc)?;
                        for k in okeys {
                            if ht_lookup(self, false, sid, k).is_some() {
                                ht_delete(self, false, res_id, k);
                            } else {
                                ht_upsert(self, false, res_id, k, JsWord::UNDEFINED);
                            }
                        }
                    }
                }
                Ok(JsWord::from_set_id(res_id))
            }
            _ => Err(JsTrap::TypeError(format!("unknown Set.{method}"))),
        }
    }

    pub(super) fn call_add_event_listener_with_signal(
        &mut self,
        recv: JsWord,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let ev_w = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
        let opts = args.get(2).copied().unwrap_or(JsWord::UNDEFINED);
        if opts.as_obj_id().is_none() {
            return call_method_builtin(self, recv, "addEventListener", args, doc);
        }
        let sig = self.get_prop_by_name_val(opts, "signal", doc.as_deref_mut())?;
        let cap_w = self.get_prop_by_name_val(opts, "capture", doc.as_deref_mut())?;
        let once_w = self.get_prop_by_name_val(opts, "once", doc.as_deref_mut())?;
        let capture = self.is_truthy(cap_w);
        let once = self.is_truthy(once_w);
        if sig.as_obj_id().is_some() {
            let aborted = self.get_prop_by_name_val(sig, "aborted", doc.as_deref_mut())?;
            if self.is_truthy(aborted) {
                return Ok(JsWord::UNDEFINED);
            }
        }
        let norm_opts = if once {
            let o = self.alloc_obj(None)?;
            self.set_obj_prop_name(o, "capture", JsWord::from_bool(capture))?;
            self.set_obj_prop_name(o, "once", JsWord::TRUE)?;
            o
        } else {
            JsWord::from_bool(capture)
        };
        let res = call_method_builtin(
            self,
            recv,
            "addEventListener",
            &[ev_w, handler, norm_opts],
            doc.as_deref_mut(),
        )?;
        if let Some(sig_oid) = sig.as_obj_id() {
            if self.get_obj_prop_by_name(sig_oid, KEY_ABORT_LISTENERS).is_some() {
                let ev_name = self.format_word(ev_w);
                let remover = self.alloc_native(NativeFn::AbortRemoveListener {
                    target: recv,
                    event: ev_name,
                    handler,
                    capture,
                })?;
                let abort_s = self.alloc_str("abort".to_string());
                let _ = call_method_builtin(
                    self,
                    sig,
                    "addEventListener",
                    &[abort_s, remover],
                    doc,
                )?;
            }
        }
        Ok(res)
    }

    pub(crate) fn format_fn_to_string(&self, w: JsWord) -> String {
        if let Some(cid) = w.as_class_id() {
            if self.is_user_class(w).is_some()
                && !crate::reg_intrinsics::reg_webapi::is_singleton_class(self, cid)
            {
                let name = self
                    .classes
                    .get(cid as usize)
                    .map(|c| self.syms.resolve(c.name))
                    .unwrap_or("");
                return if name.is_empty() {
                    "class {}".to_string()
                } else {
                    format!("class {name} {{}}")
                };
            }
        }
        if let Some(fid) = self.is_user_closure(w) {
            if self.fn_name_str(w).is_none() {
                if let Some(cl) = self.closures.get(fid as usize) {
                    if let Some(proto) = self.protos.get(cl.proto_id as usize) {
                        let code = &proto.code;
                        let async_p = if code.is_async { "async " } else { "" };
                        if code.is_arrow {
                            return format!("{async_p}() => {{}}");
                        }
                        let star = if code.is_generator { "*" } else { "" };
                        let name = cl
                            .props_obj
                            .and_then(|oid| self.get_obj_prop_by_name(oid, "name"))
                            .and_then(|nw| nw.as_str_id())
                            .and_then(|sid| self.strings.get(sid as usize).map(String::as_str))
                            .or_else(|| code.fn_name.map(|s| self.syms.resolve(s)))
                            .or_else(|| {
                                self.globals
                                    .iter()
                                    .filter(|(_, &gw)| gw == w)
                                    .map(|(&sym, _)| self.syms.resolve(sym))
                                    .min()
                            })
                            .unwrap_or("");
                        return if name.is_empty() {
                            format!("{async_p}function{star} () {{}}")
                        } else {
                            format!("{async_p}function{star} {name}() {{}}")
                        };
                    }
                }
            }
        }
        // ECMA-262 Sec 20.2.3.5: bound function exotic objects always format without a name.
        if let Some(nid) = w.as_nat_id() {
            if matches!(
                self.native_fns.get(nid as usize),
                Some(NativeFn::BoundFn { .. })
            ) {
                return "function () { [native code] }".to_string();
            }
        }
        let name = self.fn_name_str(w).unwrap_or_default();
        if name.is_empty() {
            "function () { [native code] }".to_string()
        } else {
            format!("function {name}() {{ [native code] }}")
        }
    }
}
