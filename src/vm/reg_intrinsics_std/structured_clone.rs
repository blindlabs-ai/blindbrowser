//! HTML StructuredSerialize / StructuredDeserialize (`structuredClone`) implementation.

use std::collections::HashMap;

use crate::constants::vm_sentinels::SENTINEL_CHAR;
use crate::nanbox::{JsWord, SymId};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

use super::{coll_live_pairs, ht_upsert};

const MAX_CLONE_DEPTH: usize = 256;

impl RegVm {
    /// Clones a JS value per HTML `structuredClone(value)` with cycle preservation.
    pub(crate) fn exec_structured_clone(&mut self, args: &[JsWord]) -> Result<JsWord, JsTrap> {
        let Some(&val) = args.first() else {
            return Err(JsTrap::TypeError(
                "structuredClone requires at least 1 argument".to_string(),
            ));
        };
        let mut seen: HashMap<u64, JsWord> = HashMap::new();
        self.clone_structured_word(val, &mut seen, 0)
    }

    fn throw_data_clone_err(&mut self, msg: &str) -> JsTrap {
        if let Ok(err) = self.alloc_ctor_instance("DOMException") {
            let nw = self.alloc_str("DataCloneError".to_string());
            let mw = self.alloc_str(msg.to_string());
            let _ = self.set_obj_prop_name(err, "name", nw);
            let _ = self.set_obj_prop_name(err, "message", mw);
            let _ = self.set_obj_prop_name(err, "code", JsWord::from_int(25));
            self.last_exc = err;
        }
        JsTrap::RuntimeError(format!("DataCloneError: {msg}"))
    }

    fn is_cloneable_prim(&self, w: JsWord) -> bool {
        if w.is_nullish()
            || w.is_number()
            || w.is_bigint()
            || w == JsWord::TRUE
            || w == JsWord::FALSE
        {
            return true;
        }
        w.as_str_id()
            .is_some_and(|sid| !self.sym_descs.contains_key(&sid))
    }

    fn clone_structured_word(
        &mut self,
        w: JsWord,
        seen: &mut HashMap<u64, JsWord>,
        depth: usize,
    ) -> Result<JsWord, JsTrap> {
        if depth > MAX_CLONE_DEPTH {
            return Err(self.throw_data_clone_err("structuredClone max recursion depth exceeded"));
        }
        if self.is_cloneable_prim(w) {
            return Ok(w);
        }
        if let Some(&cached) = seen.get(&w.0) {
            return Ok(cached);
        }
        if let Some(aid) = w.as_arr_id() {
            return self.clone_structured_array(w, aid, seen, depth);
        }
        if let Some(uid) = w.as_u8a_id() {
            let bytes = self.u8arrays.get(uid as usize).cloned().unwrap_or_default();
            let cloned = self.alloc_u8a(bytes)?;
            seen.insert(w.0, cloned);
            return Ok(cloned);
        }
        if let Some(mid) = w.as_map_id() {
            let new_mid = self.alloc_map()?;
            let cloned = JsWord::from_map_id(new_mid);
            seen.insert(w.0, cloned);
            for (k, v) in coll_live_pairs(self, true, mid) {
                let ck = self.clone_structured_word(k, seen, depth + 1)?;
                let cv = self.clone_structured_word(v, seen, depth + 1)?;
                ht_upsert(self, true, new_mid, ck, cv);
            }
            return Ok(cloned);
        }
        if let Some(sid) = w.as_set_id() {
            let new_sid = self.alloc_set()?;
            let cloned = JsWord::from_set_id(new_sid);
            seen.insert(w.0, cloned);
            for (k, _) in coll_live_pairs(self, false, sid) {
                let ck = self.clone_structured_word(k, seen, depth + 1)?;
                ht_upsert(self, false, new_sid, ck, ck);
            }
            return Ok(cloned);
        }
        if let Some(oid) = w.as_obj_id() {
            return self.clone_structured_object(w, oid, seen, depth);
        }
        Err(self.throw_data_clone_err("Value could not be cloned"))
    }

    fn clone_structured_array(
        &mut self,
        orig: JsWord,
        aid: u32,
        seen: &mut HashMap<u64, JsWord>,
        depth: usize,
    ) -> Result<JsWord, JsTrap> {
        let items = self.arrays.get(aid as usize).cloned().unwrap_or_default();
        let holes = self.array_holes.get(&aid).cloned();
        let cloned = self.alloc_arr(vec![JsWord::UNDEFINED; items.len()])?;
        seen.insert(orig.0, cloned);
        let Some(new_aid) = cloned.as_arr_id() else {
            return Ok(cloned);
        };
        if let Some(h) = holes.clone() {
            self.array_holes.insert(new_aid, h);
        }
        for (idx, elem) in items.into_iter().enumerate() {
            if holes.as_ref().is_some_and(|h| h.contains(idx)) {
                continue;
            }
            let c_elem = self.clone_structured_word(elem, seen, depth + 1)?;
            if let Some(slot) = self.arrays.get_mut(new_aid as usize).and_then(|a| a.get_mut(idx)) {
                *slot = c_elem;
            }
        }
        Ok(cloned)
    }

    fn clone_structured_object(
        &mut self,
        orig: JsWord,
        oid: u32,
        seen: &mut HashMap<u64, JsWord>,
        depth: usize,
    ) -> Result<JsWord, JsTrap> {
        if self.proxy_targets.contains_key(&oid) {
            return Err(self.throw_data_clone_err("Proxy object could not be cloned"));
        }
        if let Some(ms_w) = self
            .get_obj_prop_by_name(oid, crate::constants::webapi::KEY_DATE_MS)
            .or_else(|| self.get_obj_prop_by_name(oid, "__date_ms"))
            .filter(|v| v.is_number())
        {
            let cloned = self.alloc_ctor_instance("Date")?;
            seen.insert(orig.0, cloned);
            self.set_obj_prop_name(cloned, "__date_ms", ms_w)?;
            return Ok(cloned);
        }
        if self.is_regexp_instance(oid) {
            let pat = self
                .get_obj_prop_by_name(oid, "source")
                .map(|w| self.format_word(w))
                .unwrap_or_default();
            let flg = self
                .get_obj_prop_by_name(oid, "flags")
                .map(|w| self.format_word(w))
                .unwrap_or_default();
            let cloned = self.alloc_regexp(&pat, &flg)?;
            seen.insert(orig.0, cloned);
            return Ok(cloned);
        }
        let is_null_proto = self.is_null_proto_user_obj(oid);
        let cloned = if is_null_proto {
            self.alloc_obj_with_proto(None, None, false, true)?
        } else {
            self.alloc_ctor_instance("Object")?
        };
        seen.insert(orig.0, cloned);
        let Some(new_oid) = cloned.as_obj_id() else {
            return Ok(cloned);
        };
        let props: Vec<(SymId, JsWord)> = self
            .objects
            .get(oid as usize)
            .map(|o| {
                self.shapes
                    .prop_syms(o.shape)
                    .iter()
                    .enumerate()
                    .filter_map(|(idx, &sym)| {
                        let name = self.syms.resolve(sym);
                        if name.starts_with(SENTINEL_CHAR) || !self.is_prop_enumerable(oid, sym) {
                            return None;
                        }
                        let val = o.slots.get(idx).copied().unwrap_or(JsWord::UNDEFINED);
                        Some((sym, val))
                    })
                    .collect()
            })
            .unwrap_or_default();
        for (sym, val) in props {
            let c_val = self.clone_structured_word(val, seen, depth + 1)?;
            self.set_obj_slot_sym(new_oid, sym, c_val)?;
        }
        Ok(cloned)
    }

    fn is_regexp_instance(&mut self, oid: u32) -> bool {
        let Some(ctor) = self.syms.get("RegExp").and_then(|s| self.globals.get(&s).copied()) else {
            return false;
        };
        let rx_proto = self
            .resolve_proto_prop_mut(ctor)
            .ok()
            .flatten()
            .and_then(|p| p.as_obj_id());
        let Some(rx_proto) = rx_proto else {
            return false;
        };
        self.objects
            .get(oid as usize)
            .and_then(|o| o.proto)
            .is_some_and(|p| p == rx_proto)
    }
}
