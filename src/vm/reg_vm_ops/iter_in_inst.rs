use crate::constants::vm_sentinels::{
    PREFIX_SYM, PREFIX_SYM_FOR, SENTINEL_CHAR, SENTINEL_PROTO, SLOT_LEN_MASK,
};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_vm::{BuiltInProtoKind, NativeFn, RegVm};
use crate::zero_js_ast::JsTrap;

impl RegVm {
    pub(crate) fn eval_iter_init(&mut self, src: JsWord, mut doc: Option<&mut Document>) -> Result<JsWord, JsTrap> {
        let is_sym = src.as_str_id().is_some_and(|sid| self.sym_descs.contains_key(&sid));
        if src.as_arr_id().is_some()
            || (src.as_str_id().is_some() && !is_sym)
            || src.as_u8a_id().is_some()
        {
            return Ok(src);
        }
        if src.is_nullish() {
            return Err(JsTrap::TypeError(format!("{} is not iterable", self.format_word(src))));
        }
        let sym_w = self.get_symbol_static_prop("iterator")?.unwrap_or(JsWord::UNDEFINED);
        let iter_fn = self.get_index_word(src, sym_w, false, doc.as_deref_mut())?;
        if !self.is_callable_word(iter_fn) {
            return Err(JsTrap::TypeError(format!("{} is not iterable", self.format_word(src))));
        }
        let iter_obj = self.call_word(iter_fn, src, &[], doc)?;
        if !Self::is_non_prim(iter_obj) {
            return Err(JsTrap::TypeError("Iterator result is not an object".to_string()));
        }
        Ok(iter_obj)
    }

    pub(crate) fn eval_iter_step(
        &mut self,
        iter_w: JsWord,
        idx_w: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<bool, JsTrap> {
        let idx = idx_w.as_int().unwrap_or(0).max(0) as usize;
        if let Some(aid) = iter_w.as_arr_id() {
            if let Some(&v) = self.arrays.get(aid as usize).and_then(|a| a.get(idx)) {
                self.iter_cur_val = v;
                return Ok(true);
            }
            self.iter_cur_val = JsWord::UNDEFINED;
            return Ok(false);
        }
        if let Some(sid) = iter_w.as_str_id() {
            if !self.sym_descs.contains_key(&sid) {
                if let Some(ch) = self.strings.get(sid as usize).and_then(|s| s.chars().nth(idx)) {
                    self.iter_cur_val = self.alloc_str(ch.to_string());
                    return Ok(true);
                }
                self.iter_cur_val = JsWord::UNDEFINED;
                return Ok(false);
            }
        }
        if let Some(uid) = iter_w.as_u8a_id() {
            if let Some(&b) = self.u8arrays.get(uid as usize).and_then(|u| u.get(idx)) {
                self.iter_cur_val = JsWord::from_int(i32::from(b));
                return Ok(true);
            }
            self.iter_cur_val = JsWord::UNDEFINED;
            return Ok(false);
        }
        let next_sym = self.syms.intern("next");
        let step = self.call_method_sym(iter_w, next_sym, &[], doc.as_deref_mut())?;
        if !Self::is_non_prim(step) {
            return Err(JsTrap::TypeError("Iterator result is not an object".to_string()));
        }
        let done_w = self.get_prop_by_name_val(step, "done", doc.as_deref_mut())?;
        self.iter_cur_val = self.get_prop_by_name_val(step, "value", doc)?;
        if self.is_truthy(done_w) {
            return Ok(false);
        }
        Ok(true)
    }

    pub(crate) fn collect_iterable_words(
        &mut self,
        src: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<Vec<JsWord>, JsTrap> {
        let iter = self.eval_iter_init(src, doc.as_deref_mut())?;
        let mut out = Vec::new();
        for idx in 0..1_048_576usize {
            if !self.eval_iter_step(iter, JsWord::from_int(idx as i32), doc.as_deref_mut())? {
                return Ok(out);
            }
            out.push(self.iter_cur_val);
        }
        Err(JsTrap::HeapLimitExceeded)
    }

    pub(crate) fn collect_obj_keys(&mut self, obj_w: JsWord, doc: Option<&Document>) -> Vec<JsWord> {
        let mut cur_w = obj_w;
        if !self.proxy_targets.is_empty() {
            if let Some(oid) = obj_w.as_obj_id() {
                if let Some(&(target, handler)) = self.proxy_targets.get(&oid) {
                    if target == JsWord::UNDEFINED {
                        return Vec::new();
                    }
                    if let Ok(trap) = self.get_prop_by_name_val(handler, "ownKeys", None) {
                        if self.is_callable_word(trap) {
                            if let Ok(arr_w) = self.call_word(trap, handler, &[target], None) {
                                if let Some(aid) = arr_w.as_arr_id() {
                                    return self.arrays.get(aid as usize).cloned().unwrap_or_default();
                                }
                            }
                        }
                    }
                    cur_w = target;
                }
            }
        }
        let obj_w = cur_w;
        let mut out = Vec::new();
        if let Some(aid) = obj_w.as_arr_id() {
            let len = self.arrays.get(aid as usize).map_or(0, Vec::len);
            out.reserve(len);
            for i in 0..len {
                if !self.is_array_hole(aid, i) {
                    out.push(self.alloc_str(i.to_string()));
                }
            }
            if self.get_callable_props_oid(obj_w).is_none() {
                return out;
            }
        }
        if let Some(oid) = obj_w.as_obj_id().or_else(|| self.get_callable_props_oid(obj_w)) {
            if let Some(entries) =
                crate::webapi::webapi_cssom::dom_string_map_entries(self, oid, doc)
            {
                return entries.into_iter().map(|(k, _)| self.alloc_str(k)).collect();
            }
            let mut names: Vec<String> = Vec::new();
            let mut seen = std::collections::HashSet::new();
            let mut syms_scratch: Vec<SymId> = Vec::new();
            let mut cur_oid = Some(oid);
            for _ in 0..16 {
                let Some(id) = cur_oid else { break; };
                let Some(o) = self.objects.get(id as usize) else { break; };
                if o.sealed_proto {
                    break;
                }
                self.shapes.collect_prop_syms_into(o.shape, &mut syms_scratch);
                for &s in &syms_scratch {
                    if !self.is_prop_enumerable(id, s) {
                        continue;
                    }
                    let k = self.syms.resolve(s);
                    if !k.starts_with(SENTINEL_CHAR)
                        && !k.starts_with(PREFIX_SYM)
                        && !k.starts_with(PREFIX_SYM_FOR)
                        && k != "constructor"
                        && seen.insert(k.to_string())
                    {
                        names.push(k.to_string());
                    }
                }
                cur_oid = o.proto;
            }
            for s in names {
                out.push(self.alloc_str(s));
            }
            return out;
        }
        if obj_w.as_host() == Some(HostBuiltin::Window) {
            let mut names: Vec<String> = self
                .globals
                .keys()
                .map(|&s| self.syms.resolve(s).to_string())
                .filter(|k| !k.starts_with(SENTINEL_CHAR))
                .collect();
            crate::util_sort::sort_stable(&mut names);
            return names.into_iter().map(|s| self.alloc_str(s)).collect();
        }
        Vec::new()
    }

    fn class_chain_matches_cid(&self, start_cid: u32, target_cid: u32) -> bool {
        let mut found = false;
        let mut cur = Some(start_cid);
        for _ in 0..64 {
            if let Some(cid) = cur {
                found |= cid == target_cid;
                cur = self.resolve_parent_class(cid);
            }
        }
        found
    }

    fn proto_chain_matches(&self, lhs: JsWord, target_pid: u32) -> bool {
        let mut found = false;
        if let Some(oid) = lhs.as_obj_id().or_else(|| self.get_callable_props_oid(lhs)) {
            let mut cur = self.objects.get(oid as usize).and_then(|o| o.proto);
            for _ in 0..64 {
                if let Some(poid) = cur {
                    found |= poid == target_pid;
                    cur = self.objects.get(poid as usize).and_then(|o| o.proto);
                }
            }
        }
        found
    }

    fn class_chain_matches(&self, lhs: JsWord, target_cid: u32) -> bool {
        if let Some(oid) = lhs.as_obj_id() {
            if let Some(start_cid) = self.objects.get(oid as usize).and_then(|o| o.class_id) {
                return self.class_chain_matches_cid(start_cid, target_cid);
            }
        }
        if let Some(start_cid) = self.container_class_id_of(lhs) {
            return self.class_chain_matches_cid(start_cid, target_cid);
        }
        false
    }

    pub(super) fn eval_instanceof_mut(
        &mut self,
        lhs: JsWord,
        rhs: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<bool, JsTrap> {
        if let Some(hi_key) = self.well_known_syms.get("hasInstance").map(|&kw| self.format_word(kw)) {
            if Self::is_non_prim(rhs) {
                let method = self.get_prop_by_name_val(rhs, &hi_key, doc.as_deref_mut())?;
                if self.is_callable_word(method) {
                    let res = self.call_word(method, rhs, &[lhs], doc)?;
                    return Ok(self.is_truthy(res));
                }
            }
        }
        Ok(self.eval_instanceof(lhs, rhs, doc.as_deref()))
    }

    pub(crate) fn eval_instanceof(&self, lhs: JsWord, rhs: JsWord, doc: Option<&Document>) -> bool {
        let mut cur_lhs = lhs;
        if !self.proxy_targets.is_empty() {
            for _ in 0..8 {
                let Some(oid) = cur_lhs.as_obj_id() else { break; };
                let Some(&(target, _)) = self.proxy_targets.get(&oid) else { break; };
                if target == JsWord::UNDEFINED {
                    return false;
                }
                cur_lhs = target;
            }
        }
        let mut rhs = self.unwrap_bound_target_ro(rhs);
        if !self.proxy_targets.is_empty() {
            for _ in 0..8 {
                let Some(oid) = rhs.as_obj_id() else { break; };
                let Some(&(target, _)) = self.proxy_targets.get(&oid) else { break; };
                if target == JsWord::UNDEFINED {
                    return false;
                }
                rhs = target;
            }
        }
        let lhs = cur_lhs;
        if let Some(eid) = lhs.as_elem_id() {
            if let Some(pw) = self
                .syms
                .get(SENTINEL_PROTO)
                .and_then(|ps| self.get_elem_expando(eid, ps))
            {
                if let Some(target_pid) = self.get_user_fn_proto_oid_ro(rhs) {
                    if pw.as_obj_id() == Some(target_pid) || self.proto_chain_matches(pw, target_pid) {
                        return true;
                    }
                }
            }
            if let Some(ce_ctor) = self.ce_ctor_for_elem(eid, doc) {
                if ce_ctor == rhs {
                    return true;
                }
                if let (Some(ce_cid), Some(target_cid)) = (ce_ctor.as_class_id(), rhs.as_class_id()) {
                    if self.class_chain_matches_cid(ce_cid, target_cid) {
                        return true;
                    }
                }
                if let (Some(ce_poid), Some(target_pid)) = (
                    self.get_user_fn_proto_oid_ro(ce_ctor),
                    self.get_user_fn_proto_oid_ro(rhs),
                ) {
                    if ce_poid == target_pid || self.proto_chain_matches(JsWord::from_obj_id(ce_poid), target_pid) {
                        return true;
                    }
                }
            }
        }
        if let Some(target_cid) = rhs.as_class_id() {
            if let Some(target_pid) = self.get_user_fn_proto_oid_ro(rhs) {
                if self.proto_chain_matches(lhs, target_pid) {
                    return true;
                }
            }
            if crate::reg_intrinsics::reg_webapi::webapi_instanceof(self, lhs, target_cid, doc) {
                return true;
            }
            return self.class_chain_matches(lhs, target_cid);
        }
        if let Some(target_pid) = self.get_user_fn_proto_oid_ro(rhs) {
            return self.proto_chain_matches(lhs, target_pid);
        }
        if let Some(host) = rhs.as_host() {
            return match host {
                HostBuiltin::Array => {
                    lhs.as_arr_id().is_some_and(|_| {
                        self.get_callable_props_oid(lhs)
                            .is_none_or(|oid| self.arr_oid_has_proto_kind(oid, BuiltInProtoKind::Array))
                    }) || lhs
                        .as_obj_id()
                        .is_some_and(|oid| self.sentinel_proto_chain_matches(oid, false))
                }
                HostBuiltin::MapCtor => lhs.as_map_id().is_some(),
                HostBuiltin::SetCtor => lhs.as_set_id().is_some(),
                HostBuiltin::Uint8ArrayCtor => {
                    crate::reg_intrinsics::reg_webapi::webapi_is_typed_array_kind(self, lhs, "Uint8Array")
                }
                HostBuiltin::Promise => lhs.as_prom_id().is_some(),
                HostBuiltin::Object => {
                    lhs.as_obj_id().is_some()
                        || lhs.as_arr_id().is_some_and(|_| {
                            self.get_callable_props_oid(lhs)
                                .is_none_or(|oid| self.arr_oid_has_proto_kind(oid, BuiltInProtoKind::Object))
                        })
                        || lhs.as_map_id().is_some()
                        || lhs.as_set_id().is_some()
                        || lhs.as_u8a_id().is_some()
                        || lhs.as_prom_id().is_some()
                }
                _ => false,
            };
        }
        if let Some(nid) = rhs.as_nat_id() {
            if matches!(self.native_fns.get(nid as usize), Some(NativeFn::FunctionCtor)) {
                return self.is_callable_word(lhs);
            }
            if let Some(&target_pid) = self.builtin_protos.get(&(nid & SLOT_LEN_MASK)) {
                if self.proto_chain_matches(lhs, target_pid) {
                    return true;
                }
            }
            let Some(oid) = lhs.as_obj_id() else { return false; };
            let Some(o) = self.objects.get(oid as usize) else { return false; };
            return match self.native_fns.get(nid as usize) {
                Some(NativeFn::ErrorCtor(kind)) => {
                    let has_msg = self.syms.get("message").is_some_and(|s| self.shapes.lookup(o.shape, s).is_some());
                    let name_slot = self.syms.get("name").and_then(|s| self.shapes.lookup(o.shape, s));
                    if !has_msg {
                        return false;
                    }
                    let Some(ns) = name_slot else { return false; };
                    if *kind == "Error" {
                        return true;
                    }
                    o.slots
                        .get(usize::from(ns))
                        .and_then(|w| w.as_str_id())
                        .and_then(|sid| self.strings.get(sid as usize))
                        .is_some_and(|s| s == kind)
                }
                Some(NativeFn::DateCtor) => {
                    self.syms.get("__date_ms").is_some_and(|s| self.shapes.lookup(o.shape, s).is_some())
                }
                Some(NativeFn::RegExpCtor) => {
                    self.syms.get("source").is_some_and(|s| self.shapes.lookup(o.shape, s).is_some())
                        && self.syms.get("flags").is_some_and(|s| self.shapes.lookup(o.shape, s).is_some())
                }
                _ => false,
            };
        }
        false
    }

    fn proxy_has_prop_depth(
        &mut self,
        oid: u32,
        key: &str,
        key_w: JsWord,
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<bool, JsTrap> {
        use crate::reg_vm_ic::ProxyTrapLookup;
        match self.resolve_proxy_trap(oid, "has", Some((key, false)), doc.as_deref_mut(), depth)? {
            ProxyTrapLookup::NotProxy => Ok(false),
            ProxyTrapLookup::Trap { target, handler, trap } => {
                let res = self.call_word(trap, handler, &[target, key_w], doc)?;
                Ok(self.is_truthy(res))
            }
            ProxyTrapLookup::Forward(target) => {
                if let Some(t_oid) = target.as_obj_id() {
                    if self.proxy_targets.contains_key(&t_oid) {
                        return self.proxy_has_prop_depth(t_oid, key, key_w, doc, depth.saturating_add(1));
                    }
                }
                self.eval_in_op(key_w, target, doc)
            }
        }
    }

    fn obj_chain_has_prop(
        &mut self,
        oid: u32,
        key: &str,
        key_w: JsWord,
        sym: SymId,
        mut doc: Option<&mut Document>,
    ) -> Result<bool, JsTrap> {
        use crate::constants::vm_sentinels::{PREFIX_GET, PREFIX_SET};
        let proto_sym = self.syms.get(SENTINEL_PROTO);
        let gsym = self.syms.get(&format!("{PREFIX_GET}{key}"));
        let ssym = self.syms.get(&format!("{PREFIX_SET}{key}"));
        let acc_empty = self.accessors.is_empty();
        let mut cur_oid = Some(oid);
        let mut null_proto = false;
        for _ in 0..16 {
            let Some(id) = cur_oid else { break; };
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&id) {
                return self.proxy_has_prop_depth(id, key, key_w, doc.as_deref_mut(), 0);
            }
            if let Some(ps) = proto_sym {
                if self.objects.get(id as usize).is_some_and(|o| {
                    self.shapes.lookup(o.shape, ps).and_then(|sl| o.slots.get(usize::from(sl)).copied())
                        == Some(JsWord::NULL)
                }) {
                    null_proto = true;
                }
            }
            if !acc_empty && self.get_accessor(id, sym).is_some() {
                return Ok(true);
            }
            let (has_own, cid, is_sealed, next_proto) = match self.objects.get(id as usize) {
                Some(o) => (
                    self.shapes.lookup(o.shape, sym).is_some(),
                    o.class_id,
                    o.sealed_proto,
                    o.proto,
                ),
                None => break,
            };
            if has_own {
                return Ok(true);
            }
            if let Some(c) = cid {
                if (key == "constructor" && next_proto.is_none())
                    || self.lookup_class_method(c, sym).is_some()
                    || gsym.is_some_and(|s| self.lookup_class_method(c, s).is_some())
                    || ssym.is_some_and(|s| self.lookup_class_method(c, s).is_some())
                {
                    return Ok(true);
                }
            }
            if self.user_proto_method_pid(id, sym).is_some()
                || gsym.is_some_and(|s| self.user_proto_method_pid(id, s).is_some())
                || ssym.is_some_and(|s| self.user_proto_method_pid(id, s).is_some())
            {
                return Ok(true);
            }
            if is_sealed {
                if self.sealed_proto_own_prop_kind(id, key)?.is_some() {
                    return Ok(true);
                }
                if let Some(&crate::reg_vm::BuiltInProtoKind::WebClass(wcid)) =
                    self.builtin_proto_kinds.get(&id)
                {
                    if crate::webapi::webidl_nonnode_proto::webidl_own_const(self, wcid, key)
                        .is_some()
                    {
                        return Ok(true);
                    }
                }
            }
            cur_oid = next_proto;
        }
        if !null_proto
            && (key == "constructor"
                || crate::reg_intrinsics_std::is_object_proto_method(key)
                || key == "toLocaleString")
        {
            return Ok(true);
        }
        Ok(false)
    }

    pub(crate) fn eval_in_op(
        &mut self,
        key_w: JsWord,
        obj_w: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<bool, JsTrap> {
        let key = self.format_word(key_w);
        self.check_prop_read_guard(obj_w, &key)?;
        self.guard_capability(obj_w, crate::reg_mop::CapEffect::InOp(&key))?;
        if !self.proxy_targets.is_empty() {
            if let Some(oid) = obj_w.as_obj_id() {
                if self.proxy_targets.contains_key(&oid) {
                    return self.proxy_has_prop_depth(oid, &key, key_w, doc, 0);
                }
            }
        }
        if obj_w.as_host() == Some(HostBuiltin::Window) {
            if key == "eval" {
                return Err(JsTrap::DynamicCodeForbidden);
            }
            return Ok(self.window_own_prop_exists(&key));
        }
        if self.callable_own_prop_exists(obj_w, &key) {
            return Ok(true);
        }
        if let Some(aid) = obj_w.as_arr_id() {
            if key == "length" { return Ok(true); }
            if let Ok(idx) = key.parse::<usize>() {
                if self.arrays.get(aid as usize).is_some_and(|a| idx < a.len())
                    && !self.is_array_hole(aid, idx)
                {
                    return Ok(true);
                }
            }
        }
        if let Some(cid) = obj_w.as_class_id() {
            use crate::constants::vm_sentinels::{PREFIX_GET, PREFIX_SET};
            if self.class_own_prop_exists(cid, &key) {
                return Ok(true);
            }
            let sym = self.syms.intern(&key);
            if self.lookup_class_static_prop(cid, sym).is_some() {
                return Ok(true);
            }
            let gsym = self.syms.get(&format!("{PREFIX_GET}{key}"));
            let ssym = self.syms.get(&format!("{PREFIX_SET}{key}"));
            if gsym.is_some_and(|s| self.lookup_class_static_prop(cid, s).is_some())
                || ssym.is_some_and(|s| self.lookup_class_static_prop(cid, s).is_some())
            {
                return Ok(true);
            }
            if !self.accessors.is_empty() {
                let mut cur = Some(obj_w);
                for _ in 0..64 {
                    let Some(w) = cur else { break; };
                    if let Some(oid) = self.get_callable_props_oid(w) {
                        if self.get_accessor(oid, sym).is_some() {
                            return Ok(true);
                        }
                    }
                    let Some(c) = w.as_class_id() else { break; };
                    cur = self.resolve_parent_word(c).map(|pw| self.unwrap_bound_target_ro(pw));
                }
            }
        }
        if let Some(eid) = obj_w.as_elem_id() {
            let sym = self.syms.intern(&key);
            if self.get_elem_expando(eid, sym).is_some() {
                return Ok(true);
            }
            if let Some(exp_oid) = self.elem_expandos.get(&eid).copied() {
                if self.obj_chain_has_prop(exp_oid, &key, key_w, sym, doc.as_deref_mut())? {
                    return Ok(true);
                }
            }
            if let Some(proto_w) = self
                .syms
                .get(SENTINEL_PROTO)
                .and_then(|ps| self.get_elem_expando(eid, ps))
            {
                if proto_w == JsWord::NULL {
                    return Ok(false);
                }
                if let Some(poid) = proto_w.as_obj_id() {
                    return self.obj_chain_has_prop(poid, &key, key_w, sym, doc);
                }
            }
            if let Some(ce_ctor) = self.ce_ctor_for_elem(eid, doc.as_deref()) {
                if let Some(poid) = self.get_user_fn_proto_oid_ro(ce_ctor) {
                    if self.obj_chain_has_prop(poid, &key, key_w, sym, doc.as_deref_mut())? {
                        return Ok(true);
                    }
                }
                if let Some(cid) = ce_ctor.as_class_id() {
                    if self.lookup_class_method(cid, sym).is_some() {
                        return Ok(true);
                    }
                    let gsym = self
                        .syms
                        .intern(&format!("{}{key}", crate::constants::vm_sentinels::PREFIX_GET));
                    let ssym = self
                        .syms
                        .intern(&format!("{}{key}", crate::constants::vm_sentinels::PREFIX_SET));
                    if self.lookup_class_method(cid, gsym).is_some()
                        || self.lookup_class_method(cid, ssym).is_some()
                    {
                        return Ok(true);
                    }
                }
            }
        }
        if obj_w.as_elem_id().is_some() || obj_w.as_host() == Some(HostBuiltin::Document) {
            if let Some(poid) = crate::reg_intrinsics::reg_webapi::webapi_proto_for_non_obj(
                self,
                obj_w,
                doc.as_deref(),
            )?
            .and_then(|p| p.as_obj_id())
            {
                let sym = self.syms.intern(&key);
                return self.obj_chain_has_prop(poid, &key, key_w, sym, doc);
            }
            return Ok(false);
        }
        if (obj_w.as_map_id().is_some() || obj_w.as_set_id().is_some()) && key == "size" {
            return Ok(true);
        }
        if let Some(oid) = obj_w.as_obj_id().or_else(|| self.get_callable_props_oid(obj_w)) {
            if let Some(hit) = crate::webapi::webapi_cssom::try_has_dom_string_map_prop(
                self,
                oid,
                &key,
                doc.as_deref(),
            ) {
                return Ok(hit);
            }
            let sym = self.syms.intern(&key);
            if self.obj_chain_has_prop(oid, &key, key_w, sym, doc.as_deref_mut())? {
                return Ok(true);
            }
            if obj_w.as_obj_id().is_some() {
                return Ok(false);
            }
        }
        if let Some(poid) = self.container_proto_oid(obj_w)? {
            let sym = self.syms.intern(&key);
            return self.obj_chain_has_prop(poid, &key, key_w, sym, doc);
        }
        if (matches!(obj_w.as_host(), Some(HostBuiltin::Math | HostBuiltin::Json))
            || obj_w.as_nat_id().is_some_and(|nid| {
                matches!(
                    self.native_fns.get(nid as usize),
                    Some(crate::reg_vm::NativeFn::ReflectObj)
                )
            }))
            && (key == "constructor"
                || crate::reg_intrinsics_std::is_object_proto_method(&key)
                || key == "toLocaleString")
        {
            return Ok(true);
        }
        Ok(false)
    }
}

