//! Indexing, formatting, type coercion, and equality operations on JsWord.

use crate::constants::vm_sentinels::SENTINEL_CHAR;
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_intrinsics::reg_webapi::{
    format_webapi_obj, get_typed_array_index, is_singleton_class, set_typed_array_index,
};
use crate::reg_intrinsics::set_non_obj_prop;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

fn parse_radix_f64(digits: &str, radix: u32) -> f64 {
    if digits.is_empty() {
        return f64::NAN;
    }
    if let Ok(v) = u128::from_str_radix(digits, radix) {
        return v as f64;
    }
    let mut acc = 0.0_f64;
    for ch in digits.chars() {
        let Some(d) = ch.to_digit(radix) else {
            return f64::NAN;
        };
        acc = acc * f64::from(radix) + f64::from(d);
    }
    acc
}

fn parse_js_number_str(s: &str) -> f64 {
    let t = s.trim_matches(|c: char| c.is_whitespace() || c == '\u{FEFF}');
    if t.is_empty() {
        return 0.0;
    }
    if t == "Infinity" || t == "+Infinity" {
        return f64::INFINITY;
    }
    if t == "-Infinity" {
        return f64::NEG_INFINITY;
    }
    if let Some(hex) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return parse_radix_f64(hex, 16);
    }
    if let Some(bin) = t.strip_prefix("0b").or_else(|| t.strip_prefix("0B")) {
        return parse_radix_f64(bin, 2);
    }
    if let Some(oct) = t.strip_prefix("0o").or_else(|| t.strip_prefix("0O")) {
        return parse_radix_f64(oct, 8);
    }
    if !t.bytes().all(|b| matches!(b, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E')) {
        return f64::NAN;
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

impl RegVm {
    fn parse_elem_index(&self, idx: JsWord) -> Option<usize> {
        if let Some(n) = idx.as_int() {
            return (n >= 0).then_some(n as usize);
        }
        if let Some(f) = idx.as_f64() {
            if f.is_finite() && f >= 0.0 && f.fract() == 0.0 && f <= u32::MAX as f64 {
                return Some(f as usize);
            }
            return None;
        }
        if let Some(sid) = idx.as_str_id() {
            let s = self.strings.get(sid as usize)?;
            if s == "0" {
                return Some(0);
            }
            if s.starts_with(|c: char| ('1'..='9').contains(&c))
                && s.bytes().all(|b| b.is_ascii_digit())
            {
                return s.parse::<usize>().ok();
            }
        }
        None
    }

    pub(crate) fn get_index_word(
        &mut self,
        obj: JsWord,
        idx: JsWord,
        opt: bool,
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if obj.is_nullish() {
            if opt {
                return Ok(JsWord::UNDEFINED);
            }
            let prop_name = self.format_word(idx);
            return self.throw_nullish_read_type_error(obj, &prop_name);
        }
        let idx = self.to_property_key_word(idx, doc.as_deref_mut())?;
        if let Some(aid) = obj.as_arr_id() {
            if let Some(i) = self.parse_elem_index(idx) {
                let w = self
                    .arrays
                    .get(aid as usize)
                    .and_then(|a| a.get(i))
                    .copied()
                    .unwrap_or(JsWord::UNDEFINED);
                return Ok(w);
            }
        }
        if let Some(uid) = obj.as_u8a_id() {
            if let Some(i) = self.parse_elem_index(idx) {
                return Ok(self
                    .u8arrays
                    .get(uid as usize)
                    .and_then(|u| u.get(i))
                    .map_or(JsWord::UNDEFINED, |&b| JsWord::from_int(i32::from(b))));
            }
        }
        if let Some(sid) = obj.as_str_id().filter(|id| !self.sym_descs.contains_key(id)) {
            if let Some(i) = self.parse_elem_index(idx) {
                let (_, is_ascii) = self.str_utf16_meta(sid);
                let ch = self.strings.get(sid as usize).and_then(|s| {
                    crate::reg_vm_ic::string_utf16::js_utf16_char_at_hint(s, is_ascii, i)
                });
                return Ok(ch.map_or(JsWord::UNDEFINED, |c| self.alloc_str(c.to_string())));
            }
        }
        if let Some(oid) = obj.as_obj_id() {
            if let Some(i) = self.parse_elem_index(idx) {
                if let Some(v) = get_typed_array_index(self, oid, i) {
                    return Ok(v);
                }
            }
        }
        let key = self.format_word(idx);
        self.check_prop_read_guard(obj, &key)?;
        if key.starts_with(SENTINEL_CHAR) {
            return Ok(JsWord::UNDEFINED);
        }
        if let Some(oid) = obj.as_obj_id() {
            if key == "cssText" && crate::webapi::webapi_cssom::is_css_style_obj(self, oid) {
                return Ok(crate::webapi::webapi_cssom::read_css_style_text(self, oid));
            }
            return self.get_prop_by_name_val(obj, &key, doc);
        }
        let sym = self.syms.intern(&key);
        self.get_non_obj_prop_unified(obj, sym, &key, doc)
    }

    pub(crate) fn set_index_word(
        &mut self,
        obj: JsWord,
        idx: JsWord,
        val: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        let idx = self.to_property_key_word(idx, doc.as_deref_mut())?;
        if let Some(aid) = obj.as_arr_id() {
            if let Some(i) = self.parse_elem_index(idx) {
                let cap = self.policy.max_heap_objects.min(1_048_576);
                if let Some(arr) = self.arrays.get_mut(aid as usize) {
                    if i < arr.len() {
                        if let Some(s) = arr.get_mut(i) {
                            *s = val;
                        }
                        self.clear_array_hole(aid, i);
                    } else {
                        if i >= cap {
                            return Err(JsTrap::HeapLimitExceeded);
                        }
                        let old_len = arr.len();
                        arr.resize(i, JsWord::UNDEFINED);
                        arr.push(val);
                        self.mark_array_hole_range(aid, old_len, i);
                    }
                }
                return Ok(());
            }
        }
        if let Some(uid) = obj.as_u8a_id() {
            if let Some(i) = self.parse_elem_index(idx) {
                let b = (self.to_num(val) as i32 & 0xFF) as u8;
                if let Some(slot) = self.u8arrays.get_mut(uid as usize).and_then(|u| u.get_mut(i)) {
                    *slot = b;
                }
                return Ok(());
            }
        }
        if let Some(oid) = obj.as_obj_id() {
            if let Some(i) = self.parse_elem_index(idx) {
                if set_typed_array_index(self, oid, i, val)? {
                    return Ok(());
                }
            }
        }
        let key = self.format_word(idx);
        self.check_prop_write_guard_val(obj, &key, val)?;
        if key.starts_with(SENTINEL_CHAR) {
            return Ok(());
        }
        if key == "prototype" && self.write_user_ctor_prototype(obj, val)? {
            return Ok(());
        }
        if let Some(eid) = obj.as_elem_id() {
            return self.set_elem_prop(eid as usize, &key, val, doc);
        }
        if obj.as_obj_id().is_none() {
            if obj.is_nullish() {
                return Err(JsTrap::TypeError(
                    "cannot set property on non-object".to_string(),
                ));
            }
            let is_prim = obj.is_number()
                || obj.as_str_id().is_some()
                || obj.is_bool()
                || obj.is_bigint();
            if is_prim {
                let is_strict = self
                    .call_frames
                    .last()
                    .and_then(|f| self.protos.get(f.proto_id as usize))
                    .is_some_and(|p| p.code.is_strict);
                if is_strict {
                    return self.throw_catchable_type_error("cannot set property on non-object");
                }
                return Ok(());
            }
            let sym = self.syms.intern(&key);
            if set_non_obj_prop(self, obj, sym, val, doc.as_deref_mut())? {
                return Ok(());
            }
        }
        self.set_obj_prop_name_doc(obj, &key, val, doc)
    }

    pub(crate) fn throw_catchable_type_error<T>(&mut self, msg: &str) -> Result<T, JsTrap> {
        if self.catch_depth > 0 {
            self.throw_error_kind("TypeError", msg)
        } else {
            Err(JsTrap::TypeError(msg.to_string()))
        }
    }

    pub(crate) fn throw_nullish_read_type_error<T>(
        &mut self,
        obj: JsWord,
        prop_name: &str,
    ) -> Result<T, JsTrap> {
        let nullish_name = if obj == JsWord::NULL { "null" } else { "undefined" };
        self.throw_catchable_type_error(&format!(
            "Cannot read properties of {nullish_name} (reading '{prop_name}')"
        ))
    }

    pub(crate) fn throw_error_kind<T>(&mut self, kind: &str, msg: &str) -> Result<T, JsTrap> {
        let msg_w = self.alloc_str(msg.to_string());
        let err = self.alloc_error_obj(kind, &[msg_w])?;
        self.last_exc = err;
        Err(JsTrap::RuntimeError(format!("{kind}: {msg}")))
    }

    pub(crate) fn to_js_string_word(
        &mut self,
        w: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<String, JsTrap> {
        if w.is_nullish()
            || w.is_bool()
            || w.is_number()
            || w.is_bigint()
            || w.as_str_id().is_some()
        {
            return Ok(self.format_word(w));
        }
        if w.as_obj_id().is_some()
            || w.as_arr_id().is_some()
            || w.as_elem_id().is_some()
            || w.as_map_id().is_some()
            || w.as_set_id().is_some()
            || w.as_prom_id().is_some()
            || w.as_u8a_id().is_some()
        {
            let ts = self.get_prop_by_name_val(w, "toString", doc.as_deref_mut())?;
            if self.is_callable_word(ts) {
                let res = self.call_word(ts, w, &[], doc)?;
                if res.is_nullish()
                    || res.is_bool()
                    || res.is_number()
                    || res.is_bigint()
                    || res.as_str_id().is_some()
                {
                    return Ok(self.format_word(res));
                }
            }
            return Ok("[object Object]".to_string());
        }
        Ok(self.format_word(w))
    }

    pub fn format_word(&self, w: JsWord) -> String {
        if w == JsWord::UNDEFINED {
            return "undefined".to_string();
        }
        if w == JsWord::NULL {
            return "null".to_string();
        }
        if w == JsWord::TRUE {
            return "true".to_string();
        }
        if w == JsWord::FALSE {
            return "false".to_string();
        }
        if let Some(i) = w.as_int() {
            return format!("{i}");
        }
        if let Some(bid) = w.as_bigint_id() {
            return self.bigint_val(bid).to_string();
        }
        if let Some(n) = w.as_f64() {
            if n.is_nan() {
                return "NaN".to_string();
            }
            if n.is_infinite() {
                let s = if n.is_sign_negative() { "-Infinity" } else { "Infinity" };
                return s.to_string();
            }
            if n.fract() == 0.0 && (-9_007_199_254_740_991.0..=9_007_199_254_740_991.0).contains(&n)
            {
                return format!("{}", n as i64);
            }
            return format!("{n}");
        }
        if let Some(sid) = w.as_str_id() {
            return self.strings.get(sid as usize).cloned().unwrap_or_default();
        }
        if let Some(aid) = w.as_arr_id() {
            let parts: Vec<String> = self
                .arrays
                .get(aid as usize)
                .map(|a| a.iter().map(|&x| self.format_word(x)).collect())
                .unwrap_or_default();
            return parts.join(",");
        }
        if w.as_host() == Some(HostBuiltin::Location) {
            return self.page_url.clone();
        }
        if let Some(oid) = w.as_obj_id() {
            if let Some(s) = format_webapi_obj(self, oid) {
                return s;
            }
        }
        "[object]".to_string()
    }

    pub(crate) fn to_num(&self, w: JsWord) -> f64 {
        if let Some(sid) = w.as_str_id() {
            if self.sym_descs.contains_key(&sid) {
                return f64::NAN;
            }
            return self
                .strings
                .get(sid as usize)
                .map_or(f64::NAN, |s| parse_js_number_str(s));
        }
        w.to_num_lossy()
    }

    pub(crate) fn is_truthy(&self, w: JsWord) -> bool {
        if let Some(sid) = w.as_str_id() {
            return self.strings.get(sid as usize).is_some_and(|s| !s.is_empty());
        }
        if let Some(bid) = w.as_bigint_id() {
            return self.bigint_val(bid) != 0;
        }
        w.is_truthy_non_str()
    }

    pub(crate) fn strict_eq(&self, a: JsWord, b: JsWord) -> bool {
        if a == b {
            return !a.as_f64().is_some_and(f64::is_nan);
        }
        if let (Some(ba), Some(bb)) = (a.as_bigint_id(), b.as_bigint_id()) {
            return self.bigint_val(ba) == self.bigint_val(bb);
        }
        if a.is_number() && b.is_number() {
            return a.to_num_lossy() == b.to_num_lossy();
        }
        if let (Some(sa), Some(sb)) = (a.as_str_id(), b.as_str_id()) {
            return self.sym_descs.contains_key(&sa) == self.sym_descs.contains_key(&sb)
                && self.strings.get(sa as usize) == self.strings.get(sb as usize);
        }
        false
    }

    #[inline]
    fn is_plain_str(&self, w: JsWord) -> bool {
        w.as_str_id().is_some_and(|sid| !self.sym_descs.contains_key(&sid))
    }

    #[inline]
    fn bool_to_num_word(w: JsWord) -> JsWord {
        JsWord::from_num(if w == JsWord::TRUE { 1.0 } else { 0.0 })
    }

    fn loose_eq_prim_step(&self, a: JsWord, b: JsWord) -> Option<bool> {
        if self.strict_eq(a, b) {
            return Some(true);
        }
        if a.is_nullish() || b.is_nullish() {
            return Some(a.is_nullish() && b.is_nullish());
        }
        if a.is_bool() {
            return self.loose_eq_prim_step(Self::bool_to_num_word(a), b);
        }
        if b.is_bool() {
            return self.loose_eq_prim_step(a, Self::bool_to_num_word(b));
        }
        if Self::is_non_prim(a) || Self::is_non_prim(b) {
            return None;
        }
        if let Some(bid) = a.as_bigint_id() {
            return Some(self.loose_eq_bigint(self.bigint_val(bid), b));
        }
        if let Some(bid) = b.as_bigint_id() {
            return Some(self.loose_eq_bigint(self.bigint_val(bid), a));
        }
        if (a.is_number() && self.is_plain_str(b)) || (self.is_plain_str(a) && b.is_number()) {
            return Some(self.to_num(a) == self.to_num(b));
        }
        Some(false)
    }

    pub(crate) fn loose_eq_eval(
        &mut self,
        a: JsWord,
        b: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<bool, JsTrap> {
        self.loose_eq_eval_depth(a, b, doc, 0)
    }

    fn loose_eq_eval_depth(
        &mut self,
        a: JsWord,
        b: JsWord,
        mut doc: Option<&mut Document>,
        depth: u8,
    ) -> Result<bool, JsTrap> {
        if depth > 4 {
            return self.throw_catchable_type_error("Cannot convert object to primitive value");
        }
        if let Some(res) = self.loose_eq_prim_step(a, b) {
            return Ok(res);
        }
        let a_norm = if a.is_bool() { Self::bool_to_num_word(a) } else { a };
        let b_norm = if b.is_bool() { Self::bool_to_num_word(b) } else { b };
        if !Self::is_non_prim(a_norm) && Self::is_non_prim(b_norm) {
            let pb = self.to_primitive_hint(b_norm, "default", doc.as_deref_mut())?;
            return self.loose_eq_eval_depth(a_norm, pb, doc, depth.saturating_add(1));
        }
        if Self::is_non_prim(a_norm) && !Self::is_non_prim(b_norm) {
            let pa = self.to_primitive_hint(a_norm, "default", doc.as_deref_mut())?;
            return self.loose_eq_eval_depth(pa, b_norm, doc, depth.saturating_add(1));
        }
        Ok(false)
    }

    fn loose_eq_bigint(&self, bi: i128, other: JsWord) -> bool {
        if let Some(i) = other.as_int() {
            return bi == i128::from(i);
        }
        if let Some(n) = other.as_f64() {
            return n.is_finite()
                && n.fract() == 0.0
                && n >= -170_141_183_460_469_231_731_687_303_715_884_105_728.0
                && n < 170_141_183_460_469_231_731_687_303_715_884_105_728.0
                && (n as i128) == bi;
        }
        if other == JsWord::TRUE {
            return bi == 1;
        }
        if other == JsWord::FALSE {
            return bi == 0;
        }
        if let Some(sid) = other.as_str_id() {
            if self.sym_descs.contains_key(&sid) {
                return false;
            }
            return self
                .strings
                .get(sid as usize)
                .and_then(|s| crate::reg_vm::parse_bigint(s).ok())
                .is_some_and(|v| v == bi);
        }
        false
    }

    pub(crate) fn typeof_word(&self, w: JsWord) -> &'static str {
        if w == JsWord::UNDEFINED {
            "undefined"
        } else if w == JsWord::NULL {
            "object"
        } else if w.is_bool() {
            "boolean"
        } else if w.is_number() {
            "number"
        } else if w.is_bigint() {
            "bigint"
        } else if let Some(sid) = w.as_str_id() {
            if self.sym_descs.contains_key(&sid) {
                "symbol"
            } else {
                "string"
            }
        } else if w.as_func_id().is_some()
            || w.as_class_id().is_some_and(|cid| !is_singleton_class(self, cid))
            || w.as_nat_id().is_some_and(|nid| {
                !matches!(
                    self.native_fns.get(nid as usize),
                    Some(crate::reg_vm::NativeFn::ReflectObj)
                )
            })
            || matches!(
                w.as_host(),
                Some(
                    HostBuiltin::BlindFetch
                        | HostBuiltin::Fetch
                        | HostBuiltin::SetTimeout
                        | HostBuiltin::QueueMicrotask
                        | HostBuiltin::Object
                        | HostBuiltin::Array
                        | HostBuiltin::Promise
                        | HostBuiltin::MapCtor
                        | HostBuiltin::SetCtor
                        | HostBuiltin::Uint8ArrayCtor
                )
            )
        {
            "function"
        } else {
            "object"
        }
    }
}
