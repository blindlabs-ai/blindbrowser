use crate::constants::vm_sentinels::{
    CLS_WEBSOCKET, PREFIX_GET, PROM_ID_TAG_LIMIT, SENTINEL_CHAR, SENTINEL_PROTO, SLOT_HIGH_BIT,
    SLOT_LEN_MASK, SLOT_TAG_ARR, SLOT_TAG_MAP, SLOT_TAG_MASK, SLOT_TAG_SET, SLOT_TAG_U8A, U31_MAX,
};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_bytecode::ClassSpec;
use crate::reg_vm::{BuiltInProtoKind, NativeFn, RegVm};
use crate::reg_vm_call::ClassStaticLookup;
use crate::zero_js_ast::JsTrap;

impl RegVm {
    fn clone_class_proto(&mut self, pid: u32, new_cid: u32) -> Result<u32, JsTrap> {
        let mut proto = self
            .protos
            .get(pid as usize)
            .cloned()
            .ok_or_else(|| JsTrap::RuntimeError("bad class proto".to_string()))?;
        for site in &mut proto.prop_sites {
            site.ic = crate::nanbox::PropIc::default();
        }
        let new_pid = self.protos.len() as u32;
        self.protos.push(proto);
        self.proto_owner_class.insert(new_pid, new_cid);
        if !self.module_proto_ranges.is_empty() {
            if let Some(spec_id) = self.module_spec_id_for_proto(pid) {
                self.cloned_proto_specs.insert(new_pid, spec_id);
            }
        }
        Ok(new_pid)
    }

    pub(crate) fn instantiate_runtime_class(&mut self, tmpl_cid: u32) -> Result<u32, JsTrap> {
        if self.instantiated_classes.insert(tmpl_cid) {
            return Ok(tmpl_cid);
        }
        self.check_heap()?;
        if self.classes.len().saturating_sub(self.builtin_class_count) >= self.policy.max_heap_objects {
            return Err(JsTrap::HeapLimitExceeded);
        }
        let spec = self
            .classes
            .get(tmpl_cid as usize)
            .cloned()
            .ok_or_else(|| JsTrap::RuntimeError("bad class template".to_string()))?;
        let new_cid = self.classes.len() as u32;
        let ctor_proto = match spec.ctor_proto {
            Some(pid) => Some(self.clone_class_proto(pid, new_cid)?),
            None => None,
        };
        let static_fields_init = match spec.static_fields_init {
            Some(pid) => Some(self.clone_class_proto(pid, new_cid)?),
            None => None,
        };
        let mut methods = Vec::with_capacity(spec.methods.len());
        for (sym, pid) in spec.methods {
            methods.push((sym, self.clone_class_proto(pid, new_cid)?));
        }
        let mut static_methods = Vec::with_capacity(spec.static_methods.len());
        for (sym, pid) in spec.static_methods {
            static_methods.push((sym, self.clone_class_proto(pid, new_cid)?));
        }
        self.classes.push(ClassSpec {
            name: spec.name,
            parent_name: spec.parent_name,
            ctor_proto,
            methods,
            static_methods,
            static_fields_init,
        });
        Ok(new_cid)
    }

    pub(crate) fn capture_class_upvals_stack(
        &mut self,
        cid: u32,
        reg_base: usize,
        upval_base: usize,
        upval_len: usize,
        open_base: usize,
    ) {
        let Some(cls) = self.classes.get(cid as usize) else { return; };
        let extra = cls.static_methods.len().saturating_add(2);
        let mut pids = Vec::with_capacity(cls.methods.len().saturating_add(extra));
        if let Some(ctor_pid) = cls.ctor_proto {
            pids.push(ctor_pid);
        }
        if let Some(init_pid) = cls.static_fields_init {
            pids.push(init_pid);
        }
        for &(_, m_pid) in &cls.methods {
            pids.push(m_pid);
        }
        for &(_, m_pid) in &cls.static_methods {
            pids.push(m_pid);
        }
        for pid in pids {
            if self.protos.get(pid as usize).is_some_and(|p| !p.code.upvals.is_empty()) {
                let ups = self.capture_proto_upvals_stack(pid, reg_base, upval_base, upval_len, open_base);
                self.class_proto_upvals.insert(pid, ups);
            }
        }
    }

    pub(crate) fn alloc_method_closure(&mut self, proto_id: u32) -> Result<JsWord, JsTrap> {
        let upvals = self.class_proto_upvals.get(&proto_id).cloned().unwrap_or_default();
        self.alloc_closure_with_upvals(proto_id, upvals)
    }

    pub(crate) fn container_sub_key(w: JsWord) -> Option<u32> {
        if let Some(sid) = w.as_set_id() {
            return (sid < PROM_ID_TAG_LIMIT).then_some(SLOT_TAG_SET | sid);
        }
        if let Some(mid) = w.as_map_id() {
            return (mid < PROM_ID_TAG_LIMIT).then_some(SLOT_TAG_MAP | mid);
        }
        w.as_u8a_id().and_then(|uid| (uid < PROM_ID_TAG_LIMIT).then_some(SLOT_TAG_U8A | uid))
    }

    pub(crate) fn record_container_class_id(&mut self, w: JsWord, cid: u32) {
        if let Some(aid) = w.as_arr_id() {
            self.arr_class_id.insert(aid, cid);
        } else if let Some(k) = Self::container_sub_key(w) {
            self.container_class_id.insert(k, cid);
        }
    }

    pub(crate) fn container_class_id_of(&self, w: JsWord) -> Option<u32> {
        if let Some(aid) = w.as_arr_id() {
            return self.arr_class_id.get(&aid).copied();
        }
        Self::container_sub_key(w).and_then(|k| self.container_class_id.get(&k).copied())
    }

    fn container_ctor_word(&self, w: JsWord) -> Option<JsWord> {
        if let Some(cid) = self.container_class_id_of(w) {
            return Some(JsWord::from_class_id(cid));
        }
        if w.as_arr_id().is_some() { return Some(JsWord::from_host(HostBuiltin::Array)); }
        if w.as_map_id().is_some() { return Some(JsWord::from_host(HostBuiltin::MapCtor)); }
        if w.as_set_id().is_some() { return Some(JsWord::from_host(HostBuiltin::SetCtor)); }
        if w.as_u8a_id().is_some() { return Some(JsWord::from_host(HostBuiltin::Uint8ArrayCtor)); }
        w.as_prom_id().map(|_| JsWord::from_host(HostBuiltin::Promise))
    }

    fn fn_prop_key(w: JsWord) -> Option<u32> {
        if let Some(nid) = w.as_nat_id() { return Some(nid & SLOT_LEN_MASK); }
        if let Some(h) = w.as_host().filter(|&h| h != HostBuiltin::Window) { return Some(0x4000_0000 | (h as u32)); }
        if let Some(cid) = w.as_class_id() { return Some(SLOT_HIGH_BIT | (cid & SLOT_LEN_MASK)); }
        if let Some(aid) = w.as_arr_id() { return (aid < PROM_ID_TAG_LIMIT).then_some(SLOT_TAG_ARR | aid); }
        if let Some(pid) = w.as_prom_id() { return (pid < PROM_ID_TAG_LIMIT).then_some(SLOT_TAG_MASK | pid); }
        Self::container_sub_key(w)
    }

    pub(crate) fn get_callable_props_oid(&self, w: JsWord) -> Option<u32> {
        w.as_func_id()
            .and_then(|fid| self.closures.get(fid as usize)?.props_obj)
            .or_else(|| Self::fn_prop_key(w).and_then(|k| self.fn_props.get(&k).copied()))
    }

    pub(crate) fn container_proto_oid(&mut self, w: JsWord) -> Result<Option<u32>, JsTrap> {
        let ctor = if let Some(c) = self.container_ctor_word(w) {
            Some(c)
        } else if self.is_callable_word(w)
            && !w.as_class_id().is_some_and(|cid| self.resolve_parent_word(cid).is_some())
        {
            self.find_nat_ctor_word("Function", |f| matches!(f, NativeFn::FunctionCtor))
        } else {
            None
        };
        let Some(c) = ctor else { return Ok(None); };
        Ok(self.resolve_proto_prop_mut(c)?.and_then(|p| p.as_obj_id()))
    }

    pub(crate) fn backing_arr_prop(&self, oid: u32, name: &str) -> Option<JsWord> {
        let aid = self.fn_props_back.get(&oid).and_then(|w| w.as_arr_id())?;
        let arr = self.arrays.get(aid as usize)?;
        if name == "length" {
            return Some(JsWord::from_int(arr.len() as i32));
        }
        name.parse::<usize>().ok().and_then(|i| arr.get(i).copied())
    }

    pub(crate) fn lookup_callable_props_chain(
        &mut self,
        recv: JsWord,
        start_poid: u32,
        sym: SymId,
        prop_name: &str,
        mut doc: Option<&mut Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        let mut cur = Some(start_poid);
        for _ in 0..32 {
            let Some(oid) = cur else { break; };
            if self.objects.get(oid as usize).map_or(true, |o| o.sealed_proto) {
                break;
            }
            if !self.accessors.is_empty() && self.accessors.contains_key(&(oid, sym.0)) {
                if let Some(v) = self.try_get_accessor_prop(recv, oid, sym, doc.as_deref_mut())? {
                    return Ok(Some(v));
                }
            }
            let (slot_val, next_proto) = match self.objects.get(oid as usize) {
                Some(o) => (
                    self.shapes.lookup(o.shape, sym).map(|s| {
                        o.slots.get(usize::from(s)).copied().unwrap_or(JsWord::UNDEFINED)
                    }),
                    o.proto,
                ),
                None => break,
            };
            if let Some(val) = slot_val {
                return Ok(Some(val));
            }
            if let Some(val) = self.backing_arr_prop(oid, prop_name) {
                return Ok(Some(val));
            }
            if let Some(cid) = self.user_proto_class_id(oid) {
                if let Some(pid) = self.lookup_class_method(cid, sym) {
                    return Ok(Some(self.alloc_method_closure(pid)?));
                }
                if let Some(gsym) = self.syms.get(&format!("{PREFIX_GET}{prop_name}")) {
                    if let Some(pid) = self.lookup_class_method(cid, gsym) {
                        return Ok(Some(self.exec_class_frame(pid, recv, &[], doc)?));
                    }
                }
            }
            if oid != start_poid && prop_name != "prototype" {
                if let Some(w) = self.fn_props_back.get(&oid).copied() {
                    if let Some(v) = self.lookup_callable_super_static(
                        w,
                        recv,
                        sym,
                        prop_name,
                        doc.as_deref_mut(),
                    )? {
                        return Ok(Some(v));
                    }
                }
            }
            if next_proto.is_none() && prop_name != "prototype" {
                if let Some(proto_w) = self
                    .syms
                    .get(SENTINEL_PROTO)
                    .and_then(|ps| self.get_obj_slot_sym(oid, ps))
                    .filter(|&w| w != JsWord::NULL && w.as_obj_id().is_none())
                {
                    if let Some(v) = self.lookup_callable_super_static(
                        proto_w,
                        recv,
                        sym,
                        prop_name,
                        doc.as_deref_mut(),
                    )? {
                        return Ok(Some(v));
                    }
                }
            }
            cur = next_proto;
        }
        Ok(None)
    }

    pub(crate) fn ensure_callable_props_oid(&mut self, w: JsWord) -> Result<Option<u32>, JsTrap> {
        if let Some(oid) = self.get_callable_props_oid(w) { return Ok(Some(oid)); }
        let fid = w.as_func_id().filter(|&f| (f as usize) < self.closures.len());
        let key = Self::fn_prop_key(w);
        if fid.is_none() && key.is_none() { return Ok(None); }
        let proto = self.container_proto_oid(w)?;
        let oid = self.alloc_obj_with_proto(None, proto, false, false)?.as_obj_id();
        if let Some(id) = oid {
            if let Some(f) = fid {
                if let Some(cl) = self.closures.get_mut(f as usize) { cl.props_obj = Some(id); }
            } else if let Some(k) = key {
                self.fn_props.insert(k, id);
                self.fn_props_back.insert(id, w);
            }
        }
        Ok(oid)
    }

    pub(crate) fn obj_has_own_sym(&self, oid: u32, prop: &str) -> bool {
        self.syms.get(prop).is_some_and(|sym| {
            self.objects
                .get(oid as usize)
                .is_some_and(|o| self.shapes.lookup(o.shape, sym).is_some())
        })
    }

    pub(crate) fn is_extensible_word(&self, target: JsWord) -> bool {
        if let Some(oid) = target.as_obj_id().or_else(|| self.get_callable_props_oid(target)) {
            return self
                .objects
                .get(oid as usize)
                .is_some_and(|o| !o.frozen && !o.sealed && !o.non_extensible && !o.sealed_proto);
        }
        target.as_arr_id().is_some()
            || target.as_func_id().is_some()
            || target.as_class_id().is_some()
            || target.as_map_id().is_some()
            || target.as_set_id().is_some()
            || target.as_u8a_id().is_some()
            || target.as_prom_id().is_some()
            || target.as_elem_id().is_some()
    }

    pub(crate) fn is_user_closure(&self, w: JsWord) -> Option<u32> {
        w.as_func_id().filter(|&f| (f as usize) >= self.builtin_closure_count)
    }

    pub(crate) fn is_user_class(&self, w: JsWord) -> Option<u32> {
        w.as_class_id().filter(|&c| {
            (c as usize) >= self.builtin_class_count
                && !self
                    .classes
                    .get(c as usize)
                    .is_some_and(|cs| self.syms.resolve(cs.name).starts_with(SENTINEL_CHAR))
        })
    }

    pub(crate) fn user_ctor_key(&self, w: JsWord) -> Option<u32> {
        if let Some(fid) = self.is_user_closure(w) {
            return Some(fid & U31_MAX);
        }
        self.is_user_class(w).map(|cid| SLOT_HIGH_BIT | (cid & U31_MAX))
    }

    pub(crate) fn sentinel_proto_chain_matches(&self, start_oid: u32, check_null: bool) -> bool {
        let Some(proto_sym) = self.syms.get(SENTINEL_PROTO) else { return false; };
        let mut cur = Some(start_oid);
        let mut found = false;
        let mut stopped = false;
        for _ in 0..64 {
            if let Some(id) = cur {
                if let Some(o) = self.objects.get(id as usize) {
                    if let Some(pw) = self
                        .shapes
                        .lookup(o.shape, proto_sym)
                        .and_then(|sl| o.slots.get(usize::from(sl)).copied())
                    {
                        if check_null {
                            found |= pw == JsWord::NULL;
                        } else if !stopped {
                            if pw == JsWord::NULL {
                                stopped = true;
                            } else {
                                found |= pw.as_arr_id().is_some();
                            }
                        }
                    }
                    cur = o.proto;
                } else {
                    cur = None;
                }
            }
        }
        found
    }

    pub(crate) fn arr_oid_has_proto_kind(&self, start_oid: u32, kind: BuiltInProtoKind) -> bool {
        let proto_sym = self.syms.get(SENTINEL_PROTO);
        if let Some(ps) = proto_sym {
            if self.get_obj_slot_sym(start_oid, ps) == Some(JsWord::NULL) {
                return false;
            }
        }
        let mut cur = self.objects.get(start_oid as usize).and_then(|o| o.proto);
        for _ in 0..64 {
            let Some(poid) = cur else {
                return kind == BuiltInProtoKind::Object;
            };
            if let Some(ps) = proto_sym {
                if self.get_obj_slot_sym(poid, ps) == Some(JsWord::NULL) {
                    return false;
                }
            }
            if self.builtin_proto_kinds.get(&poid) == Some(&kind) {
                return true;
            }
            cur = self.objects.get(poid as usize).and_then(|o| o.proto);
        }
        false
    }

    pub(crate) fn fallback_obj_proto_prop(&mut self, oid: u32, prop_name: &str) -> Result<JsWord, JsTrap> {
        if prop_name == "constructor" {
            if self.builtin_proto_kinds.get(&oid) == Some(&BuiltInProtoKind::Function) {
                if let Some(fw) = self.find_nat_ctor_word("Function", |f| matches!(f, NativeFn::FunctionCtor)) {
                    return Ok(fw);
                }
            }
            if let Some(o) = self.objects.get(oid as usize) {
                if o.proto.is_none() {
                    if let Some(cid) = o.class_id {
                        return Ok(JsWord::from_class_id(cid));
                    }
                }
            }
        }
        if !self.sentinel_proto_chain_matches(oid, true) {
            if let Some(obj_proto_oid) = self
                .resolve_proto_prop_mut(JsWord::from_host(HostBuiltin::Object))?
                .and_then(|w| w.as_obj_id())
            {
                if let Some(mw) = self.get_builtin_proto_method_mut(obj_proto_oid, prop_name)? {
                    return Ok(mw);
                }
            }
        }
        Ok(JsWord::UNDEFINED)
    }

    pub(crate) fn resolve_dunder_proto_read(
        &mut self,
        obj: JsWord,
        doc: Option<&Document>,
    ) -> Result<JsWord, JsTrap> {
        if let Some(oid) = obj.as_obj_id().or_else(|| self.get_callable_props_oid(obj)) {
            if let Some(sym) = self.syms.get(SENTINEL_PROTO) {
                if let Some(pw) = self.objects.get(oid as usize).and_then(|o| {
                    self.shapes.lookup(o.shape, sym).and_then(|sl| o.slots.get(usize::from(sl)).copied())
                }) {
                    return Ok(pw);
                }
            }
            if obj.as_obj_id().is_none() {
                if let Some(pw) = crate::reg_intrinsics::reg_webapi::webapi_proto_for_non_obj(
                    self, obj, doc,
                )? {
                    return Ok(pw);
                }
            }
            if let Some(poid) = self.objects.get(oid as usize).and_then(|o| o.proto) {
                return Ok(JsWord::from_obj_id(poid));
            }
            if obj.as_obj_id().is_some() {
                if self.builtin_proto_kinds.get(&oid) == Some(&BuiltInProtoKind::Object) {
                    return Ok(JsWord::NULL);
                }
                if let Some(cid) = self.objects.get(oid as usize).and_then(|o| o.class_id) {
                    let ctor = JsWord::from_class_id(cid);
                    if self.is_user_class(ctor).is_some() {
                        if let Some(p) = self.get_or_create_user_proto(ctor)? {
                            return Ok(p);
                        }
                    }
                }
                return Ok(self
                    .resolve_proto_prop_mut(JsWord::from_host(HostBuiltin::Object))?
                    .unwrap_or(JsWord::NULL));
            }
        }
        if let Some(eid) = obj.as_elem_id() {
            if let Some(sym) = self.syms.get(SENTINEL_PROTO) {
                if let Some(pw) = self.get_elem_expando(eid, sym) {
                    return Ok(pw);
                }
            }
        }
        if let Some(pw) = crate::reg_intrinsics::reg_webapi::webapi_proto_for_non_obj(self, obj, doc)? {
            return Ok(pw);
        }
        if self.is_callable_word(obj) {
            if let Some(fw) = self.find_nat_ctor_word("Function", |f| matches!(f, NativeFn::FunctionCtor)) {
                return Ok(self.resolve_proto_prop_mut(fw)?.unwrap_or(JsWord::NULL));
            }
        }
        let ctor = if let Some(c) = self.container_ctor_word(obj) {
            Some(c)
        } else if obj
            .as_str_id()
            .is_some_and(|sid| self.sym_descs.contains_key(&sid))
        {
            self.syms.get("Symbol").and_then(|s| self.globals.get(&s).copied())
        } else if obj.as_str_id().is_some() {
            self.syms.get("String").and_then(|s| self.globals.get(&s).copied())
        } else if obj.is_number() {
            self.syms.get("Number").and_then(|s| self.globals.get(&s).copied())
        } else if obj == JsWord::TRUE || obj == JsWord::FALSE {
            self.syms.get("Boolean").and_then(|s| self.globals.get(&s).copied())
        } else if obj.is_bigint() {
            self.syms.get("BigInt").and_then(|s| self.globals.get(&s).copied())
        } else {
            None
        };
        if let Some(c) = ctor {
            return Ok(self.resolve_proto_prop_mut(c)?.unwrap_or(JsWord::NULL));
        }
        Ok(JsWord::NULL)
    }

    fn lookup_callable_super_static(
        &mut self,
        w: JsWord,
        recv: JsWord,
        sym: SymId,
        prop_name: &str,
        doc: Option<&mut Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        if let Some(cid) = w.as_class_id() {
            match self.lookup_class_static_prop(cid, sym) {
                Some(ClassStaticLookup::Prop(val)) => return Ok(Some(val)),
                Some(ClassStaticLookup::Method(pid)) => {
                    return Ok(Some(self.alloc_method_closure(pid)?));
                }
                None => {
                    let getter = format!("{PREFIX_GET}{prop_name}");
                    if let Some(gsym) = self.syms.get(&getter) {
                        if let Some(ClassStaticLookup::Method(pid)) =
                            self.lookup_class_static_prop(cid, gsym)
                        {
                            return Ok(Some(self.exec_class_frame(pid, recv, &[], doc)?));
                        }
                    }
                }
            }
        }
        if let Some(host) = w.as_host() {
            let prop_arg = if crate::reg_intrinsics::normalize_builtin_method_name(prop_name)
                == "Symbol(Symbol.species)"
            {
                recv
            } else {
                w
            };
            if let Some(v) =
                self.get_host_builtin_prop(host, prop_arg, sym, prop_name, doc.as_deref())?
            {
                return Ok(Some(v));
            }
            if let Some(m) = Self::static_host_method_name(host, prop_name) {
                if host == HostBuiltin::Promise {
                    if let Some(sm) =
                        crate::reg_intrinsics::builtin_mop::promise_static_tearoff_name(m)
                    {
                        return Ok(Some(self.alloc_native(NativeFn::ProtoTearOff {
                            kind: BuiltInProtoKind::Promise,
                            method: sm,
                        })?));
                    }
                }
                return Ok(Some(self.alloc_bound_tearoff(
                    BuiltInProtoKind::Object,
                    m,
                    w,
                )?));
            }
        }
        if let Some(nid) = w.as_nat_id() {
            if let Some(v) = self.get_builtin_nat_static_prop(nid, prop_name)? {
                return Ok(Some(v));
            }
        }
        Ok(None)
    }

    pub(crate) fn is_callable_props_locked(&self, obj: JsWord) -> bool {
        self.get_callable_props_oid(obj).is_some_and(|oid| {
            self.objects
                .get(oid as usize)
                .is_some_and(|o| o.sealed_proto || o.frozen)
        })
    }

    pub(crate) fn is_allowed_super_ctor_proto(&self, val: JsWord) -> bool {
        if self.user_ctor_key(val).is_some() {
            return true;
        }
        if let Some(oid) = val.as_obj_id() {
            return self.builtin_proto_kinds.get(&oid) == Some(&BuiltInProtoKind::Function);
        }
        if val.as_host().is_some_and(|h| {
            matches!(
                h,
                HostBuiltin::Object
                    | HostBuiltin::Array
                    | HostBuiltin::Promise
                    | HostBuiltin::MapCtor
                    | HostBuiltin::SetCtor
                    | HostBuiltin::Uint8ArrayCtor
            )
        }) {
            return true;
        }
        if let Some(nid) = val.as_nat_id() {
            return matches!(
                self.native_fns.get(nid as usize),
                Some(
                    NativeFn::DateCtor
                        | NativeFn::FunctionCtor
                        | NativeFn::ErrorCtor(_)
                        | NativeFn::ImageCtor
                        | NativeFn::RegExpCtor
                        | NativeFn::StringCtor
                        | NativeFn::NumberCtor
                        | NativeFn::BooleanCtor
                        | NativeFn::BigIntCtor
                        | NativeFn::IteratorCtor
                        | NativeFn::SymbolCtor
                        | NativeFn::ProxyCtor
                        | NativeFn::BoundFn { .. }
                )
            );
        }
        val.as_class_id().is_some_and(|cid| {
            self.is_user_class(val).is_none()
                && self
                    .classes
                    .get(cid as usize)
                    .is_some_and(|c| self.syms.resolve(c.name) != CLS_WEBSOCKET)
        })
    }
}
