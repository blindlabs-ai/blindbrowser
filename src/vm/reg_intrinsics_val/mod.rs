//! Value conversion, equality, indexing, non-object property lookup, and string formatting.

mod elem_prop;
mod host_prop;
pub(crate) mod mop_webidl;
mod tearoff;
mod word_ops;

use crate::constants::vm_sentinels::{SENTINEL_CHAR, SLOT_LEN_MASK, SLOT_TAG_MASK};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_intrinsics::reg_webapi::{
    class_webidl_const, get_class_singleton_prop, is_node_class, populate_iface_proto_consts,
    webapi_u8a_ctor_prop, webapi_u8a_prop,
};
use crate::reg_vm::{NativeFn, RegVm};
use crate::reg_vm_call::ClassStaticLookup;
use crate::zero_js_ast::JsTrap;

/// Parses an ECMA-262 canonical array index string (`"0"` or `[1-9][0-9]*` `< u32::MAX`).
fn parse_canonical_array_index(s: &str) -> Option<usize> {
    if s == "0" {
        return Some(0);
    }
    let bytes = s.as_bytes();
    if !matches!(bytes.first(), Some(b'1'..=b'9')) || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let n = s.parse::<u32>().ok()?;
    (n < u32::MAX).then_some(n as usize)
}

impl RegVm {
    /// Returns `(utf16_len, is_ascii)` for `sid`, cached lazily and self-validated by byte length.
    /// Every non-ASCII UTF-8 scalar satisfies `utf16_len < utf8_len`, so `utf16_len == byte_len <=> is_ascii`.
    pub(crate) fn str_utf16_meta(&mut self, sid: u32) -> (usize, bool) {
        let Some(s) = self.strings.get(sid as usize) else {
            return (0, true);
        };
        let byte_len = s.len();
        if byte_len >= u32::MAX as usize {
            let ulen = crate::reg_vm_ic::string_utf16::js_str_utf16_len(s);
            return (ulen, ulen == byte_len);
        }
        let blen_u32 = byte_len as u32;
        let idx = sid as usize;
        if let Some(&(cached_b, cached_u)) = self.str_meta_cache.get(idx) {
            if cached_b == blen_u32 {
                return (cached_u as usize, cached_u == cached_b);
            }
        }
        let ulen = crate::reg_vm_ic::string_utf16::js_str_utf16_len(s);
        if self.str_meta_cache.len() <= idx {
            self.str_meta_cache.resize(idx.saturating_add(1), (u32::MAX, 0));
        }
        self.str_meta_cache[idx] = (blen_u32, ulen as u32);
        (ulen, ulen == byte_len)
    }

    #[inline(never)]
    fn take_detached_doc(&mut self) -> Document {
        std::mem::replace(&mut self.detached_dom, Document::empty())
    }

    #[inline(never)]
    fn restore_detached_doc(&mut self, det: Document) {
        self.detached_dom = det;
    }

    /// Runs pure-Rust non-reentrant read logic against `doc` or `self.detached_dom`.
    pub(crate) fn with_doc_ref<T>(
        &mut self,
        doc: Option<&Document>,
        f: impl FnOnce(&mut RegVm, &Document) -> Result<T, JsTrap>,
    ) -> Result<T, JsTrap> {
        if let Some(d) = doc {
            return f(self, d);
        }
        let det = self.take_detached_doc();
        let res = f(self, &det);
        self.restore_detached_doc(det);
        res
    }

    /// Runs pure-Rust non-reentrant mutation against `doc` or `self.detached_dom`.
    /// Callers MUST coerce all JS args before entering and NEVER run JS callbacks inside `f`.
    pub(crate) fn with_doc_mut<T>(
        &mut self,
        doc: Option<&mut Document>,
        f: impl FnOnce(&mut RegVm, &mut Document) -> Result<T, JsTrap>,
    ) -> Result<T, JsTrap> {
        if let Some(d) = doc {
            return f(self, d);
        }
        let mut det = self.take_detached_doc();
        let res = f(self, &mut det);
        self.restore_detached_doc(det);
        res
    }

    pub(crate) fn set_elem_expando_by_name(
        &mut self,
        eid: u32,
        name: &str,
        val: JsWord,
    ) -> Result<(), JsTrap> {
        let sym = self.syms.intern(name);
        let oid = self.ensure_elem_expando_oid(eid)?;
        self.set_obj_slot_sym(oid, sym, val)
    }

    pub(crate) fn get_prop_non_obj(
        &mut self,
        obj: JsWord,
        sym: SymId,
        doc: Option<&Document>,
    ) -> Result<JsWord, JsTrap> {
        let name = self.syms.resolve(sym).to_string();
        self.check_prop_read_guard(obj, &name)?;
        if name == "prototype" {
            if let Some(p) = self.resolve_proto_prop_mut(obj)? {
                if let (Some(cid), Some(poid)) = (obj.as_class_id(), p.as_obj_id()) {
                    if is_node_class(self, cid) {
                        self.maybe_sync_node_proto_consts();
                    }
                    populate_iface_proto_consts(self, cid, poid)?;
                }
                return Ok(p);
            }
        }
        if name == "length" {
            if let Some(aid) = obj.as_arr_id() {
                let len = self.arrays.get(aid as usize).map_or(0, Vec::len);
                return Ok(JsWord::from_int(len as i32));
            }
            if let Some(sid) = obj.as_str_id() {
                let (len, _) = self.str_utf16_meta(sid);
                return Ok(JsWord::from_int(len as i32));
            }
            if let Some(uid) = obj.as_u8a_id() {
                let len = self.u8arrays.get(uid as usize).map_or(0, Vec::len);
                return Ok(JsWord::from_int(len as i32));
            }
            if let Some(len) = self.fn_arity_length(obj) {
                return Ok(JsWord::from_int(len as i32));
            }
        }
        if let Some(idx) = parse_canonical_array_index(&name) {
            if let Some(aid) = obj.as_arr_id() {
                if let Some(&val) = self.arrays.get(aid as usize).and_then(|a| a.get(idx)) {
                    if !self.is_array_hole(aid, idx) {
                        return Ok(val);
                    }
                }
            } else if let Some(uid) = obj.as_u8a_id() {
                if let Some(&b) = self.u8arrays.get(uid as usize).and_then(|u| u.get(idx)) {
                    return Ok(JsWord::from_int(i32::from(b)));
                }
                return Ok(JsWord::UNDEFINED);
            } else if let Some(sid) = obj.as_str_id() {
                if !self.sym_descs.contains_key(&sid) {
                    let (_, is_ascii) = self.str_utf16_meta(sid);
                    if let Some(ch) = self.strings.get(sid as usize).and_then(|s| {
                        crate::reg_vm_ic::string_utf16::js_utf16_char_at_hint(s, is_ascii, idx)
                    }) {
                        return Ok(self.alloc_str(ch.to_string()));
                    }
                }
            }
        }
        if name == "name" {
            if let Some(n) = self.fn_name_str(obj) {
                return Ok(self.alloc_str(n));
            }
        }
        if name == "size" {
            if let Some(mid) = obj.as_map_id() {
                let n = self.map_ht.get(&mid).map_or_else(
                    || self.maps.get(mid as usize).map_or(0, Vec::len),
                    |h| h.live,
                );
                return Ok(JsWord::from_int(n as i32));
            }
            if let Some(sid) = obj.as_set_id() {
                let n = self.set_ht.get(&sid).map_or_else(
                    || self.sets.get(sid as usize).map_or(0, Vec::len),
                    |h| h.live,
                );
                return Ok(JsWord::from_int(n as i32));
            }
        }
        if let Some(host) = obj.as_host() {
            if let Some(res) = self.get_host_builtin_prop(host, obj, sym, &name, doc)? {
                return Ok(res);
            }
            if host == HostBuiltin::Uint8ArrayCtor {
                if let Some(v) = webapi_u8a_ctor_prop(&name) {
                    return Ok(v);
                }
            }
        }
        if let Some(uid) = obj.as_u8a_id() {
            if let Some(v) = webapi_u8a_prop(self, uid, &name)? {
                return Ok(v);
            }
        }
        if let Some(cid) = obj.as_class_id() {
            if let Some(oid) = self.get_callable_props_oid(obj) {
                if let Some(o) = self.objects.get(oid as usize) {
                    if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                        let v = o.slots.get(usize::from(slot)).copied();
                        return Ok(v.unwrap_or(JsWord::UNDEFINED));
                    }
                }
            }
            if let Some(val) = get_class_singleton_prop(self, cid, &name) {
                return Ok(val);
            }
            if let Some(val) = class_webidl_const(self, cid, &name) {
                return Ok(val);
            }
        }
        if let Some(eid) = obj.as_elem_id() {
            if let Some(res) = self.get_elem_prop_non_obj(obj, eid, sym, &name, doc)? {
                return Ok(res);
            }
        }
        if name != "prototype" {
            if let Some(cid) = obj.as_class_id() {
                match self.lookup_class_static_prop(cid, sym) {
                    Some(ClassStaticLookup::Prop(val)) => return Ok(val),
                    Some(ClassStaticLookup::Method(pid)) => return self.alloc_method_closure(pid),
                    None => {}
                }
            }
        }
        if let Some(oid) = self.get_callable_props_oid(obj) {
            if let Some(val) = self.lookup_callable_props_chain(obj, oid, sym, &name, None)? {
                return Ok(val);
            }
        }
        if let Some(pid) = obj.as_prom_id() {
            let k = SLOT_TAG_MASK | (pid & SLOT_LEN_MASK);
            if let Some(&oid) = self.fn_props.get(&k) {
                if let Some(o) = self.objects.get(oid as usize) {
                    if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                        let v = o.slots.get(usize::from(slot)).copied();
                        return Ok(v.unwrap_or(JsWord::UNDEFINED));
                    }
                }
            }
        }
        if let Some(nid) = obj.as_nat_id() {
            if matches!(self.native_fns.get(nid as usize), Some(NativeFn::NumberCtor)) {
                let num_const = match name.as_str() {
                    "MIN_SAFE_INTEGER" => Some(-9_007_199_254_740_991.0),
                    "MAX_SAFE_INTEGER" => Some(9_007_199_254_740_991.0),
                    "MAX_VALUE" => Some(f64::MAX),
                    "MIN_VALUE" => Some(f64::from_bits(1)),
                    "EPSILON" => Some(f64::EPSILON),
                    "NaN" => Some(f64::NAN),
                    "POSITIVE_INFINITY" => Some(f64::INFINITY),
                    "NEGATIVE_INFINITY" => Some(f64::NEG_INFINITY),
                    _ => None,
                };
                if let Some(v) = num_const {
                    return Ok(JsWord::from_num(v));
                }
            }
        }
        if obj.as_elem_id().is_none() {
            if let Some(tear) = self.get_proto_tearoff_for_non_obj(obj, &name, doc)? {
                return Ok(tear);
            }
        }
        let _ = SENTINEL_CHAR;
        Ok(JsWord::UNDEFINED)
    }
}
