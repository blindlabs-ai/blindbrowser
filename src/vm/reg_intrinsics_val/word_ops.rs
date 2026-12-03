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
        if opt && obj.is_nullish() {
            return Ok(JsWord::UNDEFINED);
        }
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
        if let Some(sid) = obj.as_str_id() {
            if let Some(i) = self.parse_elem_index(idx) {
                let ch = self.strings.get(sid as usize).and_then(|s| s.chars().nth(i));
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
        if key == "__proto__"
            && !obj.as_obj_id().is_some_and(|oid| self.is_null_proto_user_obj_read(oid))
        {
            return self.resolve_dunder_proto_read(obj, doc.as_deref());
        }
        if key.starts_with(SENTINEL_CHAR) {
            return Ok(JsWord::UNDEFINED);
        }
        if key == "prototype" {
            if let Some(p) = self.resolve_proto_prop_mut(obj)? {
                return Ok(p);
            }
        }
        let sym = self.syms.intern(&key);
        if let Some(oid) = obj.as_obj_id() {
            if key == "cssText" && crate::webapi::webapi_cssom::is_css_style_obj(self, oid) {
                return Ok(crate::webapi::webapi_cssom::read_css_style_text(self, oid));
            }
            let mut cur = Some(oid);
            let mut hops = 0u8;
            while let Some(id) = cur {
                if hops >= 32 {
                    break;
                }
                hops = hops.saturating_add(1);
                if !self.accessors.is_empty() {
                    if let Some(v) = self.try_get_accessor_prop(obj, id, sym, doc.as_deref_mut())? {
                        return Ok(v);
                    }
                }
                let (slot_val, class_pid, is_sealed, next_proto) =
                    match self.objects.get(id as usize) {
                    Some(o) => (
                        self.shapes
                            .lookup(o.shape, sym)
                            .and_then(|slot| o.slots.get(usize::from(slot)).copied()),
                        o.class_id
                            .and_then(|cid| self.lookup_class_method(cid, sym))
                            .or_else(|| self.user_proto_method_pid(id, sym)),
                        o.sealed_proto,
                        o.proto,
                    ),
                    None => break,
                };
                if let Some(v) = slot_val {
                    return Ok(v);
                }
                if let Some(v) = self.backing_arr_prop(id, &key) {
                    return Ok(v);
                }
                if let Some(pid) = class_pid {
                    return self.alloc_method_closure(pid);
                }
                if is_sealed {
                    if let Some(mw) = self.get_builtin_proto_method_mut(id, &key)? {
                        return Ok(mw);
                    }
                }
                cur = next_proto;
            }
            return self.fallback_obj_proto_prop(oid, &key);
        }
        self.get_non_obj_prop_unified(obj, sym, &key, doc)
    }

    pub(crate) fn set_index_word(
        &mut self,
        obj: JsWord,
        idx: JsWord,
        val: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        if let Some(aid) = obj.as_arr_id() {
            if let Some(i) = self.parse_elem_index(idx) {
                let cap = self.policy.max_heap_objects.min(1_048_576);
                if let Some(arr) = self.arrays.get_mut(aid as usize) {
                    if i < arr.len() {
                        if let Some(s) = arr.get_mut(i) {
                            *s = val;
                        }
                    } else {
                        if i >= cap {
                            return Err(JsTrap::HeapLimitExceeded);
                        }
                        arr.resize(i, JsWord::UNDEFINED);
                        arr.push(val);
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
            let sym = self.syms.intern(&key);
            if set_non_obj_prop(self, obj, sym, val, doc.as_deref_mut())? {
                return Ok(());
            }
        }
        self.set_obj_prop_name_doc(obj, &key, val, doc)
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
            return self
                .strings
                .get(sid as usize)
                .and_then(|s| s.trim().parse::<f64>().ok())
                .unwrap_or(f64::NAN);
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
            return self.strings.get(sa as usize) == self.strings.get(sb as usize);
        }
        false
    }

    pub(crate) fn loose_eq(&self, a: JsWord, b: JsWord) -> bool {
        if self.strict_eq(a, b) {
            return true;
        }
        if a.is_nullish() && b.is_nullish() {
            return true;
        }
        if let Some(bid) = a.as_bigint_id() {
            return self.loose_eq_bigint(self.bigint_val(bid), b);
        }
        if let Some(bid) = b.as_bigint_id() {
            return self.loose_eq_bigint(self.bigint_val(bid), a);
        }
        if (a.is_number() && b.as_str_id().is_some()) || (a.as_str_id().is_some() && b.is_number())
        {
            return self.to_num(a) == self.to_num(b);
        }
        false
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
        } else if w.as_str_id().is_some() {
            "string"
        } else if w.as_func_id().is_some()
            || w.as_class_id().is_some_and(|cid| !is_singleton_class(self, cid))
            || w.as_nat_id().is_some()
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
