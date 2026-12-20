use crate::constants::codec_util::{
    format_iso_ms, format_utc_ms,
    ms_to_utc_parts,
};
use crate::constants::vm_sentinels::{
    PREFIX_SYM, PREFIX_SYM_FOR, SENTINEL_CHAR, SLOT_HIGH_BIT, U31_MAX,
};
use crate::constants::webapi::{DAYS, MONTHS};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_intrinsics::call_method_builtin;
use crate::reg_vm::{
    NativeFn, RegVm,
};
use crate::zero_js_ast::JsTrap;
use super::parse_date_uri::*;

impl RegVm {
    pub(super) fn exec_reflect_method(
        &mut self,
        method: &str,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        if !matches!(method, "apply" | "construct") && !Self::is_non_prim(target) {
            return Err(JsTrap::TypeError(format!("Reflect.{method} called on non-object")));
        }
        match method {
            "get" => {
                let key = args.get(1).map(|&w| self.format_word(w)).unwrap_or_default();
                let receiver = args.get(2).copied().unwrap_or(target);
                self.check_prop_read_guard(target, &key)?;
                if !self.proxy_targets.is_empty() {
                    if let Some(oid) = target.as_obj_id() {
                        if self.proxy_targets.contains_key(&oid) {
                            return self.proxy_get_prop_depth(oid, &key, receiver, doc, 0);
                        }
                    }
                }
                if key == "size" {
                    if let Some(oid) = target.as_obj_id() {
                        use crate::reg_vm::BuiltInProtoKind;
                        let pkind = self.builtin_proto_kinds.get(&oid).copied();
                        if matches!(pkind, Some(BuiltInProtoKind::Map | BuiltInProtoKind::Set)) {
                            let recv = self.unwrap_proxy_target_word(receiver)?;
                            let ok = (pkind == Some(BuiltInProtoKind::Map)
                                && recv.as_map_id().is_some())
                                || (pkind == Some(BuiltInProtoKind::Set)
                                    && recv.as_set_id().is_some());
                            if ok {
                                return self.get_prop_by_name_val(recv, "size", doc);
                            }
                        }
                    }
                }
                if !self.accessors.is_empty() {
                    if let Some(oid) = target.as_obj_id().or_else(|| self.get_callable_props_oid(target)) {
                        let sym = self.syms.intern(&key);
                        if let Some(v) = self.try_get_accessor_prop(receiver, oid, sym, doc.as_deref_mut())? {
                            return Ok(v);
                        }
                    }
                }
                self.get_prop_by_name_val(target, &key, doc)
            }
            "set" => {
                let key = args.get(1).map(|&w| self.format_word(w)).unwrap_or_default();
                let val = args.get(2).copied().unwrap_or(JsWord::UNDEFINED);
                let receiver = args.get(3).copied().unwrap_or(target);
                let is_null_p = target
                    .as_obj_id()
                    .is_some_and(|oid| self.is_null_proto_user_obj(oid));
                if key == "__proto__"
                    && !is_null_p
                    && self.try_write_user_ctor_super_proto(target, val)?
                {
                    return Ok(JsWord::TRUE);
                }
                self.check_prop_write_guard(target, &key)?;
                if !self.proxy_targets.is_empty() {
                    if let Some(oid) = target.as_obj_id() {
                        if self.proxy_targets.contains_key(&oid) {
                            let ok = self.proxy_set_prop_depth(oid, &key, val, receiver, doc, 0)?;
                            return Ok(JsWord::from_bool(ok));
                        }
                    }
                }
                self.check_prop_write_guard_val(target, &key, val)?;
                if let Some(oid) = target.as_obj_id() {
                    self.check_proto_write_policy(oid, &key, Some(val))?;
                    if self.objects.get(oid as usize).is_some_and(|o| o.frozen) {
                        return Ok(JsWord::FALSE);
                    }
                }
                if !self.accessors.is_empty() {
                    if let Some(oid) = target.as_obj_id().or_else(|| self.get_callable_props_oid(target)) {
                        let sym = self.syms.intern(&key);
                        if self.try_set_accessor_prop(receiver, oid, sym, val, doc.as_deref_mut())? {
                            return Ok(JsWord::TRUE);
                        }
                    }
                }
                self.set_obj_prop_name_doc(target, &key, val, doc)?;
                Ok(JsWord::TRUE)
            }
            "has" => {
                let key_w = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                let found = self.eval_in_op(key_w, target, doc)?;
                Ok(JsWord::from_bool(found))
            }
            "deleteProperty" => {
                let key = args.get(1).map(|&w| self.format_word(w)).unwrap_or_default();
                let ok = self.delete_prop_name(target, &key)?;
                Ok(JsWord::from_bool(ok))
            }
            "apply" => {
                if !self.is_callable_word(target) {
                    return Err(JsTrap::TypeError("Reflect.apply: target is not callable".to_string()));
                }
                let this_arg = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                let call_args = self.read_array_like_args(
                    args.get(2).copied().unwrap_or(JsWord::UNDEFINED),
                    doc.as_deref_mut(),
                )?;
                self.call_word(target, this_arg, &call_args, doc)
            }
            "construct" => {
                if !self.is_callable_word(target) {
                    return Err(JsTrap::TypeError("Reflect.construct: target is not a constructor".to_string()));
                }
                let call_args = self.read_array_like_args(
                    args.get(1).copied().unwrap_or(JsWord::UNDEFINED),
                    doc.as_deref_mut(),
                )?;
                let new_target = args.get(2).copied().unwrap_or(target);
                if args.len() >= 3 && !self.is_callable_word(new_target) {
                    return Err(JsTrap::TypeError("Reflect.construct: newTarget is not a constructor".to_string()));
                }
                let obj = self.new_call_with_target(target, &call_args, new_target, doc)?;
                if new_target != target {
                    if let Some(proto_w) = self.resolve_proto_prop_mut(new_target)? {
                        if let Some(poid) = proto_w.as_obj_id() {
                            let target_oid = if let Some(oid) = obj.as_obj_id() {
                                Some(oid)
                            } else {
                                self.ensure_callable_props_oid(obj)?
                            };
                            if let Some(oid) = target_oid {
                                let is_locked = self
                                    .objects
                                    .get(oid as usize)
                                    .is_some_and(|o| o.sealed_proto || o.frozen);
                                if !is_locked {
                                    if let Some(o) = self.objects.get_mut(oid as usize) {
                                        o.proto = Some(poid);
                                    }
                                }
                            }
                        }
                    }
                    if let Some(nt_cid) = new_target.as_class_id() {
                        self.record_container_class_id(obj, nt_cid);
                    }
                }
                Ok(obj)
            }
            "ownKeys" => {
                let mut cur = target;
                if !self.proxy_targets.is_empty() {
                    if let Some(oid) = cur.as_obj_id() {
                        if let Some(&(t, handler)) = self.proxy_targets.get(&oid) {
                            if t == JsWord::UNDEFINED {
                                return self.throw_catchable_type_error("Proxy revoked");
                            }
                            let trap = self.get_prop_by_name_val(handler, "ownKeys", doc.as_deref_mut())?;
                            if self.is_callable_word(trap) {
                                return self.call_word(trap, handler, &[t], doc);
                            }
                            cur = t;
                        }
                    }
                }
                let mut out = Vec::new();
                let mut seen = std::collections::HashSet::new();
                if let Some(aid) = cur.as_arr_id() {
                    let len = self.arrays.get(aid as usize).map_or(0, Vec::len);
                    for i in 0..len {
                        let s = i.to_string();
                        seen.insert(s.clone());
                        out.push(self.alloc_str(s));
                    }
                    seen.insert("length".to_string());
                    out.push(self.alloc_str("length".to_string()));
                }
                let mut sym_keys = Vec::new();
                for k in crate::reg_intrinsics::builtin_mop::builtin_own_string_keys(self, cur) {
                    if seen.insert(k.to_string()) {
                        out.push(self.alloc_str(k.to_string()));
                    }
                }
                if let Some(oid) = cur.as_obj_id().or_else(|| self.get_callable_props_oid(cur)) {
                    let syms = self.objects.get(oid as usize).map(|o| self.shapes.prop_syms(o.shape).to_vec()).unwrap_or_default();
                    for s in syms {
                        let k = self.syms.resolve(s).to_string();
                        if k.starts_with(SENTINEL_CHAR) { continue; }
                        if k.starts_with(PREFIX_SYM) || k.starts_with(PREFIX_SYM_FOR) {
                            if let Some(&sw) = self.sym_by_tag.get(&k) { sym_keys.push(sw); }
                        } else if seen.insert(k.clone()) {
                            out.push(self.alloc_str(k));
                        }
                    }
                    if let Some(&key) = self.user_proto_owner.get(&oid) {
                        if (key & SLOT_HIGH_BIT) != 0 {
                            for k in self.collect_class_own_prop_names(key & U31_MAX, false, &mut seen) {
                                out.push(self.alloc_str(k));
                            }
                        }
                    }
                }
                if let Some(cid) = cur.as_class_id() {
                    for k in self.collect_class_own_prop_names(cid, true, &mut seen) {
                        out.push(self.alloc_str(k));
                    }
                }
                for sw in crate::reg_intrinsics::builtin_mop::builtin_own_symbol_words(self, cur)? {
                    if !sym_keys.contains(&sw) {
                        sym_keys.push(sw);
                    }
                }
                out.extend(sym_keys);
                self.alloc_arr(out)
            }
            "getPrototypeOf" => {
                let mut cur = target;
                if !self.proxy_targets.is_empty() {
                    if let Some(oid) = cur.as_obj_id() {
                        if let Some(&(t, handler)) = self.proxy_targets.get(&oid) {
                            if t == JsWord::UNDEFINED {
                                return self.throw_catchable_type_error("Cannot perform 'getPrototypeOf' on a proxy that has been revoked");
                            }
                            let trap = self.get_prop_by_name_val(handler, "getPrototypeOf", doc.as_deref_mut())?;
                            if !trap.is_nullish() {
                                return self.call_word(trap, handler, &[t], doc);
                            }
                            cur = t;
                        }
                    }
                }
                call_method_builtin(self, JsWord::from_host(HostBuiltin::Object), "getPrototypeOf", &[cur], doc)
            }
            "setPrototypeOf" => {
                let proto = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                if target.as_obj_id().is_some_and(|oid| self.objects.get(oid as usize).is_some_and(|o| (o.frozen || o.sealed || o.non_extensible) && !o.sealed_proto)) {
                    return Ok(JsWord::FALSE);
                }
                let _ = call_method_builtin(self, JsWord::from_host(HostBuiltin::Object), "setPrototypeOf", &[target, proto], None)?;
                Ok(JsWord::TRUE)
            }
            "defineProperty" => {
                let key_w = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                let key = self.format_word(key_w);
                self.check_prop_write_guard(target, &key)?;
                let desc = args.get(2).copied().unwrap_or(JsWord::UNDEFINED);
                let is_sym = key_w.as_str_id().is_some_and(|sid| self.sym_descs.contains_key(&sid));
                if !self.proxy_targets.is_empty() {
                    if let Some(oid) = target.as_obj_id() {
                        if let Some(&(t, handler)) = self.proxy_targets.get(&oid) {
                            if t == JsWord::UNDEFINED { return Ok(JsWord::FALSE); }
                            let trap = self.get_prop_by_name_val(handler, "defineProperty", doc.as_deref_mut())?;
                            if self.is_callable_word(trap) {
                                let kw = if is_sym { key_w } else { self.alloc_str(key) };
                                let res = self.call_word(trap, handler, &[t, kw, desc], doc)?;
                                return Ok(JsWord::from_bool(self.is_truthy(res)));
                            }
                        }
                    }
                }
                if target.as_obj_id().is_some_and(|oid| self.objects.get(oid as usize).is_some_and(|o| o.frozen && !o.sealed_proto)) {
                    return Ok(JsWord::FALSE);
                }
                let kw = if is_sym { key_w } else { self.alloc_str(key) };
                let _ = call_method_builtin(self, JsWord::from_host(HostBuiltin::Object), "defineProperty", &[target, kw, desc], None)?;
                Ok(JsWord::TRUE)
            }
            "getOwnPropertyDescriptor" => {
                let key = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                let prop = self.format_word(key);
                self.get_own_prop_desc_word_depth(target, &prop, doc, 0)
            }
            "isExtensible" => Ok(JsWord::from_bool(self.is_extensible_word(target))),
            "preventExtensions" => {
                self.guard_capability(target, crate::reg_mop::CapEffect::PreventExtensions)?;
                if let Some(oid) = target.as_obj_id().or_else(|| self.ensure_callable_props_oid(target).ok().flatten()) {
                    if let Some(o) = self.objects.get_mut(oid as usize) {
                        o.non_extensible = true;
                        return Ok(JsWord::TRUE);
                    }
                }
                Ok(JsWord::FALSE)
            }
            _ => Err(JsTrap::TypeError(format!("unknown Reflect method {method}"))),
        }
    }

    fn sync_date_ms(&mut self, this_val: JsWord, oid: u32, next_ms: f64) -> Result<(), JsTrap> {
        let key_date_ms = crate::constants::webapi::KEY_DATE_MS;
        let has_key_ms = self.get_obj_prop_by_name(oid, key_date_ms).is_some();
        let has_dunder_ms = self.get_obj_prop_by_name(oid, "__date_ms").is_some();
        let ms_w = JsWord::from_f64(next_ms);
        if has_key_ms {
            self.set_obj_prop_name(this_val, key_date_ms, ms_w)?;
        }
        if has_dunder_ms || !has_key_ms {
            self.set_obj_prop_name(this_val, "__date_ms", ms_w)?;
        }
        if has_dunder_ms {
            let iso_w = self.alloc_str(format_iso_ms(next_ms));
            let utc_w = self.alloc_str(format_utc_ms(next_ms));
            for (prop, val) in [
                ("getTime", ms_w),
                ("valueOf", ms_w),
                ("toISOString", iso_w),
                ("toString", iso_w),
                ("toUTCString", utc_w),
                ("toGMTString", utc_w),
            ] {
                if let Some(cur_fn) = self.get_obj_prop_by_name(oid, prop) {
                    if let Some(nid) = cur_fn.as_nat_id() {
                        if matches!(self.native_fns.get(nid as usize), Some(NativeFn::ConstReturn(_))) {
                            let fn_w = self.alloc_native(NativeFn::ConstReturn(val))?;
                            self.set_obj_prop_name(this_val, prop, fn_w)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn exec_date_method(&mut self, this_val: JsWord, method: &str, args: &[JsWord]) -> Result<JsWord, JsTrap> {
        match method {
            "__static_now" => return Ok(JsWord::from_num(epoch_ms())),
            "__static_parse" => {
                let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                return Ok(JsWord::from_num(parse_date_ms(&s)));
            }
            "__static_utc" => return Ok(JsWord::from_num(date_parts_to_ms(self, args))),
            _ => {}
        }
        let oid = this_val.as_obj_id().ok_or_else(|| JsTrap::TypeError("not a Date".to_string()))?;
        let ms = self
            .get_obj_prop_by_name(oid, crate::constants::webapi::KEY_DATE_MS)
            .or_else(|| self.get_obj_prop_by_name(oid, "__date_ms"))
            .filter(|w| w.is_number())
            .map_or(f64::NAN, |w| w.to_num_lossy());
        match method {
            "getTime" | "valueOf" => Ok(JsWord::from_f64(ms)),
            "setTime" => {
                let next_ms = time_clip(args.first().map_or(f64::NAN, |&w| self.to_num(w)));
                self.sync_date_ms(this_val, oid, next_ms)?;
                Ok(JsWord::from_f64(next_ms))
            }
            "setMilliseconds" | "setUTCMilliseconds"
            | "setSeconds" | "setUTCSeconds"
            | "setMinutes" | "setUTCMinutes"
            | "setHours" | "setUTCHours"
            | "setDate" | "setUTCDate"
            | "setMonth" | "setUTCMonth"
            | "setFullYear" | "setUTCFullYear"
            | "setYear" => {
                let is_full_year = matches!(method, "setFullYear" | "setUTCFullYear" | "setYear");
                let base_ms = if is_full_year && !ms.is_finite() { 0.0 } else { ms };
                let Some((y, m, d, h, min, sec, rem_ms, _)) = ms_to_utc_parts(base_ms) else {
                    self.sync_date_ms(this_val, oid, f64::NAN)?;
                    return Ok(JsWord::from_f64(f64::NAN));
                };
                let arg_n = |idx: usize| -> Option<f64> {
                    args.get(idx).map(|&w| self.to_num(w))
                };
                let Some(a0) = arg_n(0) else {
                    self.sync_date_ms(this_val, oid, f64::NAN)?;
                    return Ok(JsWord::from_f64(f64::NAN));
                };
                let (mut ny, mut nm0, mut nd, mut nh, mut nmin, mut nsec, mut nms) = (
                    y,
                    i64::from(m) - 1,
                    f64::from(d),
                    h as f64,
                    min as f64,
                    sec as f64,
                    rem_ms as f64,
                );
                let next_ms = match method {
                    "setMilliseconds" | "setUTCMilliseconds" => {
                        nms = a0;
                        civil_parts_to_ms_raw(ny, nm0, nd, nh, nmin, nsec, nms)
                    }
                    "setSeconds" | "setUTCSeconds" => {
                        nsec = a0;
                        if let Some(v) = arg_n(1) { nms = v; }
                        civil_parts_to_ms_raw(ny, nm0, nd, nh, nmin, nsec, nms)
                    }
                    "setMinutes" | "setUTCMinutes" => {
                        nmin = a0;
                        if let Some(v) = arg_n(1) { nsec = v; }
                        if let Some(v) = arg_n(2) { nms = v; }
                        civil_parts_to_ms_raw(ny, nm0, nd, nh, nmin, nsec, nms)
                    }
                    "setHours" | "setUTCHours" => {
                        nh = a0;
                        if let Some(v) = arg_n(1) { nmin = v; }
                        if let Some(v) = arg_n(2) { nsec = v; }
                        if let Some(v) = arg_n(3) { nms = v; }
                        civil_parts_to_ms_raw(ny, nm0, nd, nh, nmin, nsec, nms)
                    }
                    "setDate" | "setUTCDate" => {
                        nd = a0;
                        civil_parts_to_ms_raw(ny, nm0, nd, nh, nmin, nsec, nms)
                    }
                    "setMonth" | "setUTCMonth" => {
                        if !a0.is_finite() || a0.abs() > 1e12 {
                            f64::NAN
                        } else {
                            nm0 = a0.trunc() as i64;
                            if let Some(v) = arg_n(1) { nd = v; }
                            civil_parts_to_ms_raw(ny, nm0, nd, nh, nmin, nsec, nms)
                        }
                    }
                    "setFullYear" | "setUTCFullYear" => {
                        if !a0.is_finite() || a0.abs() > 1e12 {
                            f64::NAN
                        } else {
                            ny = a0.trunc() as i64;
                            if let Some(v) = arg_n(1) {
                                if !v.is_finite() || v.abs() > 1e12 {
                                    f64::NAN
                                } else {
                                    nm0 = v.trunc() as i64;
                                    if let Some(dv) = arg_n(2) { nd = dv; }
                                    civil_parts_to_ms_raw(ny, nm0, nd, nh, nmin, nsec, nms)
                                }
                            } else {
                                civil_parts_to_ms_raw(ny, nm0, nd, nh, nmin, nsec, nms)
                            }
                        }
                    }
                    _ => {
                        if !a0.is_finite() || a0.abs() > 1e12 {
                            f64::NAN
                        } else {
                            let yi = a0.trunc() as i64;
                            ny = if (0..=99).contains(&yi) { 1900 + yi } else { yi };
                            civil_parts_to_ms_raw(ny, nm0, nd, nh, nmin, nsec, nms)
                        }
                    }
                };
                self.sync_date_ms(this_val, oid, next_ms)?;
                Ok(JsWord::from_f64(next_ms))
            }
            "getTimezoneOffset" => Ok(if ms.is_finite() { JsWord::from_int(0) } else { JsWord::from_f64(f64::NAN) }),
            "toISOString" | "toJSON" => Ok(self.alloc_str(format_iso_ms(ms))),
            "toUTCString" | "toGMTString" => Ok(self.alloc_str(format_utc_ms(ms))),
            "toString" => Ok(self.alloc_str(format_iso_ms(ms))),
            "toDateString" => {
                let s = match ms_to_utc_parts(ms) {
                    Some((year, month, day, _, _, _, _, dow)) => {
                        let dn = DAYS.get(dow).copied().unwrap_or("Thu");
                        let mn = MONTHS.get((month as usize).saturating_sub(1)).copied().unwrap_or("Jan");
                        format!("{dn} {mn} {day:02} {year:04}")
                    }
                    None => "Invalid Date".to_string(),
                };
                Ok(self.alloc_str(s))
            }
            "toTimeString" => {
                let s = match ms_to_utc_parts(ms) {
                    Some((_, _, _, h, m, sec, _, _)) => format!("{h:02}:{m:02}:{sec:02} GMT+0000 (UTC)"),
                    None => "Invalid Date".to_string(),
                };
                Ok(self.alloc_str(s))
            }
            "getFullYear" | "getUTCFullYear" => Ok(JsWord::from_num(ms_to_utc_parts(ms).map_or(f64::NAN, |p| p.0 as f64))),
            "getMonth" | "getUTCMonth" => Ok(JsWord::from_num(ms_to_utc_parts(ms).map_or(f64::NAN, |p| f64::from(p.1.saturating_sub(1))))),
            "getDate" | "getUTCDate" => Ok(JsWord::from_num(ms_to_utc_parts(ms).map_or(f64::NAN, |p| f64::from(p.2)))),
            "getDay" | "getUTCDay" => Ok(JsWord::from_num(ms_to_utc_parts(ms).map_or(f64::NAN, |p| p.7 as f64))),
            "getHours" | "getUTCHours" => Ok(JsWord::from_num(ms_to_utc_parts(ms).map_or(f64::NAN, |p| p.3 as f64))),
            "getMinutes" | "getUTCMinutes" => Ok(JsWord::from_num(ms_to_utc_parts(ms).map_or(f64::NAN, |p| p.4 as f64))),
            "getSeconds" | "getUTCSeconds" => Ok(JsWord::from_num(ms_to_utc_parts(ms).map_or(f64::NAN, |p| p.5 as f64))),
            "getMilliseconds" | "getUTCMilliseconds" => Ok(JsWord::from_num(ms_to_utc_parts(ms).map_or(f64::NAN, |p| p.6 as f64))),
            _ => Err(JsTrap::TypeError(format!("unknown Date method {method}"))),
        }
    }
}
