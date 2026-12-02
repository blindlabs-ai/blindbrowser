use crate::constants::vm_sentinels::{
    KEY_PRIM_VAL, SENTINEL_CHAR,
};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_intrinsics::{call_method_builtin, call_method_builtin_native};
use crate::reg_vm::{
    BuiltInProtoKind, NativeFn, RegVm,
};
use crate::zero_js_ast::JsTrap;

impl RegVm {
    pub(crate) fn exec_proto_tearoff(
        &mut self,
        kind: BuiltInProtoKind,
        method: &str,
        this_val: JsWord,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        match kind {
            BuiltInProtoKind::Object => match method {
                "__proxy_revocable" => {
                    let proxy = self.alloc_proxy_obj(args)?;
                    let poid = proxy.as_obj_id().unwrap_or(0);
                    let revoke = self.alloc_native(NativeFn::ProxyRevoke(poid))?;
                    let res = self.alloc_obj(None)?;
                    self.set_obj_prop_name(res, "proxy", proxy)?;
                    self.set_obj_prop_name(res, "revoke", revoke)?;
                    Ok(res)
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
                        if let Some(tag_key) = self.well_known_syms.get("toStringTag").map(|&kw| self.format_word(kw)) {
                            let tv = self.get_prop_by_name_val(this_val, &tag_key, doc.as_deref_mut())?;
                            if let Some(sid) = tv.as_str_id().filter(|id| !self.sym_descs.contains_key(id)) {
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
                        || this_val.as_nat_id().is_some_and(|nid| {
                            !matches!(self.native_fns.get(nid as usize), Some(NativeFn::ReflectObj))
                        })
                    {
                        "[object Function]"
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
                    let has = if let Some(oid) = this_val.as_obj_id() {
                        self.syms.get(&prop).is_some_and(|sym| {
                            self.objects
                                .get(oid as usize)
                                .is_some_and(|o| self.shapes.lookup(o.shape, sym).is_some())
                        })
                    } else if let Some(aid) = this_val.as_arr_id() {
                        prop.parse::<usize>()
                            .is_ok_and(|i| self.arrays.get(aid as usize).is_some_and(|a| i < a.len()))
                    } else {
                        false
                    };
                    Ok(JsWord::from_bool(has))
                }
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::Function => match method {
                "call" => {
                    let recv = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let rest = args.get(1..).unwrap_or(&[]);
                    self.call_word(this_val, recv, rest, doc)
                }
                "apply" => {
                    let recv = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let arr_args = if let Some(&a_w) = args.get(1) {
                        if let Some(aid) = a_w.as_arr_id() {
                            self.arrays.get(aid as usize).cloned().unwrap_or_default()
                        } else if let Some(oid) = a_w.as_obj_id() {
                            let len = self
                                .get_obj_prop_by_name(oid, "length")
                                .map_or(0, |w| (self.to_num(w).max(0.0) as usize).min(4096));
                            (0..len)
                                .map(|i| {
                                    self.get_obj_prop_by_name(oid, &i.to_string())
                                        .unwrap_or(JsWord::UNDEFINED)
                                })
                                .collect()
                        } else {
                            Vec::new()
                        }
                    } else {
                        Vec::new()
                    };
                    self.call_word(this_val, recv, &arr_args, doc)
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
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::Array => {
                if this_val.as_arr_id().is_some() {
                    return call_method_builtin(self, this_val, method, args, doc);
                }
                let items: Vec<JsWord> = if let Some(oid) = this_val.as_obj_id() {
                    let len = self
                        .get_obj_prop_on_chain(oid, "length")
                        .map_or(0, |w| (self.to_num(w).max(0.0) as usize).min(65536));
                    (0..len)
                        .map(|i| {
                            self.get_obj_prop_on_chain(oid, &i.to_string())
                                .unwrap_or(JsWord::UNDEFINED)
                        })
                        .collect()
                } else if let Some(sid) = this_val.as_str_id() {
                    let s = self.strings.get(sid as usize).cloned().unwrap_or_default();
                    s.chars()
                        .take(65536)
                        .map(|c| self.alloc_str(c.to_string()))
                        .collect()
                } else if let Some(uid) = this_val.as_u8a_id() {
                    self.u8arrays
                        .get(uid as usize)
                        .map(|v| {
                            v.iter()
                                .take(65536)
                                .map(|&b| JsWord::from_int(i32::from(b)))
                                .collect()
                        })
                        .unwrap_or_default()
                } else {
                    return call_method_builtin(self, this_val, method, args, doc);
                };
                let tmp = self.alloc_arr(items)?;
                let tmp_aid = tmp.as_arr_id();
                let res = call_method_builtin(self, tmp, method, args, doc)?;
                if matches!(
                    method,
                    "push" | "pop" | "splice" | "reverse" | "sort" | "shift" | "unshift"
                ) {
                    if let (Some(_oid), Some(aid)) = (this_val.as_obj_id(), tmp_aid) {
                        let updated = self.arrays.get(aid as usize).cloned().unwrap_or_default();
                        for (i, item) in updated.iter().enumerate() {
                            self.set_obj_prop_name(this_val, &i.to_string(), *item)?;
                        }
                        self.set_obj_prop_name(
                            this_val,
                            "length",
                            JsWord::from_num(updated.len() as f64),
                        )?;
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
                let sw = if this_val.as_str_id().is_some() {
                    this_val
                } else {
                    let s = self.format_word(this_val);
                    self.alloc_str(s)
                };
                call_method_builtin(self, sw, method, args, doc)
            }
            BuiltInProtoKind::Date => self.exec_date_method(this_val, method, args),
            BuiltInProtoKind::Number => match method {
                "__static_isNaN" => Ok(JsWord::from_bool(args.first().and_then(|&w| w.as_f64()).is_some_and(f64::is_nan))),
                "__static_isFinite" => Ok(JsWord::from_bool(args.first().and_then(|&w| w.as_f64()).is_some_and(f64::is_finite))),
                "__static_isInteger" => Ok(JsWord::from_bool(args.first().and_then(|&w| w.as_f64()).is_some_and(|n| n.is_finite() && n.fract() == 0.0))),
                "__static_isSafeInteger" => Ok(JsWord::from_bool(args.first().and_then(|&w| w.as_f64()).is_some_and(|n| n.is_finite() && n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0))),
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::BigInt => match method {
                "__static_asUintN" => self.eval_bigint_wrap(false, args),
                "__static_asIntN" => self.eval_bigint_wrap(true, args),
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::Error => match method {
                "toString" => {
                    let Some(oid) = this_val.as_obj_id() else {
                        return Ok(self.alloc_str("Error".to_string()));
                    };
                    let n = self.get_obj_prop_by_name(oid, "name").map_or_else(|| "Error".to_string(), |w| self.format_word(w));
                    let m = self.get_obj_prop_by_name(oid, "message").map(|w| self.format_word(w)).unwrap_or_default();
                    let s = if n.is_empty() { m } else if m.is_empty() { n } else { format!("{n}: {m}") };
                    Ok(self.alloc_str(s))
                }
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::RegExp => match method {
                "test" => {
                    let Some(oid) = this_val.as_obj_id() else {
                        return Err(JsTrap::TypeError("RegExp.prototype.test called on non-RegExp".to_string()));
                    };
                    self.exec_regexp(oid, args, false)
                }
                "exec" => {
                    let Some(oid) = this_val.as_obj_id() else {
                        return Err(JsTrap::TypeError("RegExp.prototype.exec called on non-RegExp".to_string()));
                    };
                    self.exec_regexp(oid, args, true)
                }
                "toString" => {
                    let Some(oid) = this_val.as_obj_id() else {
                        return Ok(self.alloc_str("/(?:)/".to_string()));
                    };
                    let pat = self.get_obj_prop_by_name(oid, "source").map(|w| self.format_word(w)).unwrap_or_default();
                    let flg = self.get_obj_prop_by_name(oid, "flags").map(|w| self.format_word(w)).unwrap_or_default();
                    Ok(self.alloc_str(format!("/{pat}/{flg}")))
                }
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::Boolean => match method {
                "valueOf" => {
                    if this_val == JsWord::TRUE || this_val == JsWord::FALSE {
                        Ok(this_val)
                    } else if let Some(v) = this_val.as_obj_id().and_then(|oid| self.get_obj_prop_by_name(oid, KEY_PRIM_VAL)) {
                        Ok(v)
                    } else {
                        Err(JsTrap::TypeError("Boolean.prototype.valueOf requires a Boolean".to_string()))
                    }
                }
                "toString" => {
                    let b = if this_val == JsWord::TRUE || this_val == JsWord::FALSE {
                        this_val
                    } else if let Some(v) = this_val.as_obj_id().and_then(|oid| self.get_obj_prop_by_name(oid, KEY_PRIM_VAL)) {
                        v
                    } else {
                        return Err(JsTrap::TypeError("Boolean.prototype.toString requires a Boolean".to_string()));
                    };
                    Ok(self.alloc_str(self.format_word(b)))
                }
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::Symbol => match method {
                "description" => {
                    let Some(desc_opt) = this_val
                        .as_str_id()
                        .and_then(|sid| self.sym_descs.get(&sid).cloned())
                    else {
                        return Err(JsTrap::TypeError(
                            "Symbol.prototype.description requires a Symbol".to_string(),
                        ));
                    };
                    Ok(match desc_opt {
                        Some(d) => self.alloc_str(d),
                        None => JsWord::UNDEFINED,
                    })
                }
                "toString" => {
                    let Some(desc_opt) = this_val
                        .as_str_id()
                        .and_then(|sid| self.sym_descs.get(&sid).cloned())
                    else {
                        return Err(JsTrap::TypeError(
                            "Symbol.prototype.toString requires a Symbol".to_string(),
                        ));
                    };
                    Ok(self.alloc_str(format!("Symbol({})", desc_opt.as_deref().unwrap_or(""))))
                }
                "valueOf" => {
                    if this_val
                        .as_str_id()
                        .is_some_and(|sid| self.sym_descs.contains_key(&sid))
                    {
                        Ok(this_val)
                    } else {
                        Err(JsTrap::TypeError(
                            "Symbol.prototype.valueOf requires a Symbol".to_string(),
                        ))
                    }
                }
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::Set => {
                if Self::is_set_es2025_method(method) {
                    return self.exec_set_es2025_method(this_val, method, args, doc);
                }
                call_method_builtin(self, this_val, method, args, doc)
            }
            BuiltInProtoKind::WebClass(_) | BuiltInProtoKind::Document => {
                if method == "addEventListener" {
                    return self.call_add_event_listener_with_signal(this_val, args, doc);
                }
                call_method_builtin_native(self, this_val, method, args, doc)
            }
            _ => call_method_builtin(self, this_val, method, args, doc),
        }
    }
}
