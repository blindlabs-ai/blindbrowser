use crate::constants::vm_sentinels::{PREFIX_SYM, PREFIX_SYM_FOR, SLOT_HIGH_BIT, U31_MAX};
use crate::html_dom::{Document, NodeId};
use crate::nanbox::{AllocSiteFeedback, HostBuiltin, JsWord, ShapeTable, SymId, SymbolTable};
use crate::nanbox_shape::{OBJ_IC_HAS_ACCESSOR, OBJ_IC_HAS_NON_WRITABLE};
use crate::reg_ast::parse_reg_program;
use crate::ts_strip::strip_typescript;
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::{JsPolicy, JsVal};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use super::super::reg_gc::GcHeapState;
use super::types::{
    is_catchable, FetchHook, FuelExhaustTrace, NativeFn, RegVm, VmProbe, HOST_GLOBALS,
};

impl RegVm {
    pub fn new(policy: JsPolicy) -> Self {
        let mut syms = SymbolTable::default();
        let mut globals = HashMap::new();
        for (name, host) in HOST_GLOBALS {
            globals.insert(syms.intern(name), JsWord::from_host(host));
        }
        globals.insert(syms.intern("NaN"), JsWord::from_f64(f64::NAN));
        globals.insert(syms.intern("Infinity"), JsWord::from_f64(f64::INFINITY));
        let sym_length = syms.intern("length");
        let sym_dunder_proto = syms.intern("__proto__");
        let sym_constructor = syms.intern("constructor");
        let sym_prototype = syms.intern("prototype");
        let sym_css_text = syms.intern("cssText");
        let sym_st_dirty = syms.intern("\x01st_d");
        let sym_st_elem = syms.intern(crate::constants::webapi::KEY_ST_ELEM);
        let sym_next = syms.intern("next");
        let sym_args_kind = syms.intern(crate::constants::vm_sentinels::KEY_KIND);
        let sym_callee = syms.intern("callee");
        let init_fuel_limit = policy.max_fuel;
        let mut vm = Self {
            policy,
            syms,
            shapes: ShapeTable::default(),
            strings: Vec::new(),
            str_meta_cache: Vec::new(),
            bigints: Vec::new(),
            objects: Vec::new(),
            arrays: Vec::new(),
            array_holes: HashMap::new(),
            closures: Vec::new(),
            native_fns: Vec::new(),
            classes: Vec::new(),
            maps: Vec::new(),
            sets: Vec::new(),
            u8arrays: Vec::new(),
            promises: Vec::new(),
            upvals: Vec::new(),
            protos: Vec::new(),
            globals,
            const_globals: HashSet::new(),
            microtasks: VecDeque::new(),
            timers: Vec::new(),
            next_timer_seq: 0,
            listeners: Vec::new(),
            listener_keys: HashSet::new(),
            page_url: "about:blank".to_string(),
            doc_ready_state: "complete",
            fetch_hook: None,
            fixtures: BTreeMap::new(),
            console_logs: Vec::new(),
            blocked_traps: Vec::new(),
            egress_attempts: Vec::new(),
            fuel_used: 0,
            fuel_limit: init_fuel_limit,
            call_depth: 0,
            rust_reentry_depth: 0,
            catch_depth: 0,
            last_exc: JsWord::UNDEFINED,
            builtin_nat_count: 0,
            builtin_closure_count: 0,
            builtin_class_count: 0,
            fn_props: HashMap::new(),
            fn_props_back: HashMap::new(),
            builtin_protos: HashMap::new(),
            builtin_proto_kinds: HashMap::new(),
            intrinsic_proto_oids: HashSet::new(),
            user_protos: HashMap::new(),
            elem_expandos: HashMap::new(),
            map_ht: HashMap::new(),
            set_ht: HashMap::new(),
            next_sym_id: 0,
            sym_descs: HashMap::new(),
            sym_global_reg: HashMap::new(),
            sym_global_rev: HashMap::new(),
            well_known_syms: HashMap::new(),
            class_proto_upvals: HashMap::new(),
            class_parents: HashMap::new(),
            instantiated_classes: HashSet::new(),
            proto_owner_class: HashMap::new(),
            last_super_override: None,
            timer_args: HashMap::new(),
            proxy_targets: HashMap::new(),
            accessors: HashMap::new(),
            accessor_oids: HashSet::new(),
            accessor_syms: HashSet::new(),
            class_accessor_syms: HashSet::new(),
            prop_flags: HashMap::new(),
            non_writable_oids: HashSet::new(),
            non_writable_syms: HashSet::new(),
            css_style_class_id: None,
            dom_string_map_class_id: None,
            sym_length,
            sym_dunder_proto,
            sym_constructor,
            sym_prototype,
            sym_css_text,
            sym_st_dirty,
            sym_st_elem,
            has_computed_css: false,
            sym_st_comp: None,
            elem_style_cache: Vec::new(),
            css_slot_cache: (u32::MAX, u32::MAX, u16::MAX, u16::MAX, u16::MAX),
            sym_next,
            sym_args_kind,
            sym_callee,
            sym_iterator_key: None,
            cached_args_tag_str: None,
            cached_throw_type_error: None,
            cached_arr_values_fn: None,
            cached_arr_proto_oid: None,
            sym_by_tag: HashMap::new(),
            user_proto_owner: HashMap::new(),
            arr_class_id: HashMap::new(),
            container_class_id: HashMap::new(),
            current_new_target: JsWord::UNDEFINED,
            ce_construct_stack: Vec::new(),
            iter_cur_val: JsWord::UNDEFINED,
            prom_combinators: Vec::new(),
            fuel_trace: None,
            last_eval_result: JsWord::UNDEFINED,
            gc: GcHeapState::default(),
            lazy_fns: HashMap::new(),
            value_stack: Vec::new(),
            vsp: 0,
            upval_root_stack: Vec::new(),
            frame_open_upvals: Vec::new(),
            alloc_site_index: HashMap::new(),
            alloc_feedback: vec![AllocSiteFeedback::default()],
            import_meta_objs: HashMap::new(),
            probe_enabled: false,
            probe: VmProbe::default(),
            layout_bounds: HashMap::new(),
            layout_signed_bounds: HashMap::new(),
            viewport_w: 1280,
            viewport_h: 720,
            host_env: crate::host_env::HostEnv::detect(),
            module_namespaces: HashMap::new(),
            module_sources: HashMap::new(),
            module_aliases: HashMap::new(),
            requested_modules: Vec::new(),
            pending_dynamic_imports: Vec::new(),
            pinned_words: Vec::new(),
            suspended_frames: Vec::new(),
            free_suspended_frames: Vec::new(),
            pending_resume_frame: None,
            current_module_ns: None,
            current_module_spec_id: None,
            module_spec_pool: Vec::new(),
            module_proto_ranges: Vec::new(),
            cloned_proto_specs: HashMap::new(),
            node_proto_consts_synced: false,
            gen_states: HashMap::new(),
            generator_proto: None,
            pending_yield: None,
            pending_yielded_frame: None,
            pending_resume_gen: None,
            pending_gen_return_val: None,
            call_frames: Vec::new(),
            detached_dom: Document::empty(),
            current_script_node: None,
            cur_strict_mode: false,
            use_counter: if crate::vm::use_counter::thread_use_counter_default() {
                Some(Box::new(crate::vm::use_counter::UseCounter::new()))
            } else {
                None
            },
        };
        let natives: [(&str, NativeFn); 33] = [
            ("Date", NativeFn::DateCtor),
            ("Function", NativeFn::FunctionCtor),
            ("Error", NativeFn::ErrorCtor("Error")),
            ("EvalError", NativeFn::ErrorCtor("EvalError")),
            ("TypeError", NativeFn::ErrorCtor("TypeError")),
            ("RangeError", NativeFn::ErrorCtor("RangeError")),
            ("SyntaxError", NativeFn::ErrorCtor("SyntaxError")),
            ("ReferenceError", NativeFn::ErrorCtor("ReferenceError")),
            ("URIError", NativeFn::ErrorCtor("URIError")),
            ("AggregateError", NativeFn::ErrorCtor("AggregateError")),
            ("Image", NativeFn::ImageCtor),
            ("RegExp", NativeFn::RegExpCtor),
            ("String", NativeFn::StringCtor),
            ("Number", NativeFn::NumberCtor),
            ("Boolean", NativeFn::BooleanCtor),
            ("BigInt", NativeFn::BigIntCtor),
            ("Iterator", NativeFn::IteratorCtor),
            ("Symbol", NativeFn::SymbolCtor),
            ("isNaN", NativeFn::IsNaN),
            ("isFinite", NativeFn::IsFinite),
            ("parseInt", NativeFn::ParseInt),
            ("parseFloat", NativeFn::ParseFloat),
            ("encodeURIComponent", NativeFn::EncodeUriComponent),
            ("decodeURIComponent", NativeFn::DecodeUriComponent),
            ("encodeURI", NativeFn::EncodeUri),
            ("decodeURI", NativeFn::DecodeUri),
            ("escape", NativeFn::Escape),
            ("unescape", NativeFn::Unescape),
            ("structuredClone", NativeFn::StructuredClone),
            ("Proxy", NativeFn::ProxyCtor),
            ("Reflect", NativeFn::ReflectObj),
            ("clearTimeout", NativeFn::Noop),
            ("clearInterval", NativeFn::Noop),
        ];
        for (name, nf) in natives {
            let id = vm.native_fns.len() as u32;
            vm.native_fns.push(nf);
            let sym = vm.syms.intern(name);
            vm.globals.insert(sym, JsWord::from_nat_id(id));
        }
        crate::reg_intrinsics::install_web_apis(&mut vm);
        vm.css_style_class_id = vm
            .syms
            .get(crate::constants::webapi::CLS_CSS_STYLE_DECL)
            .and_then(|s| {
                vm.classes
                    .iter()
                    .position(|c| c.name == s)
                    .map(|i| i as u32)
            });
        vm.dom_string_map_class_id = vm
            .syms
            .get(crate::constants::webapi::CLS_DOM_STRING_MAP)
            .and_then(|s| {
                vm.classes
                    .iter()
                    .position(|c| c.name == s)
                    .map(|i| i as u32)
            });
        vm.builtin_nat_count = vm.native_fns.len();
        vm.builtin_closure_count = vm.closures.len();
        vm.builtin_class_count = vm.classes.len();
        vm
    }

    /// Sets the currently executing `<script>` DOM node id for `document.currentScript`.
    #[inline]
    pub fn set_current_script_node(&mut self, node: Option<usize>) {
        self.current_script_node = node;
    }

    /// Returns `true` if object `id` is an immutable intrinsic built-in prototype.
    #[inline]
    pub fn is_intrinsic_proto(&self, id: usize) -> bool {
        let oid = id as u32;
        self.intrinsic_proto_oids.contains(&oid)
            || self
                .objects
                .get(id)
                .is_some_and(|o| o.proto_tier == crate::nanbox::ProtoTier::PrimordialCore)
    }

    #[inline(never)]
    pub(crate) fn maybe_sync_node_proto_consts(&mut self) {
        if !self.node_proto_consts_synced
            && crate::reg_intrinsics::reg_webapi::sync_node_proto_consts_if_materialized(self)
        {
            self.node_proto_consts_synced = true;
        }
    }

    pub(crate) fn set_sealed_proto_slot(
        &mut self,
        oid: u32,
        sym: SymId,
        val: JsWord,
    ) -> Result<(), JsTrap> {
        let shape = self
            .objects
            .get(oid as usize)
            .map_or(self.shapes.empty_shape(), |o| o.shape);
        let (next, slot) = self.shapes.transition(shape, sym, &self.syms)?;
        if let Some(o) = self.objects.get_mut(oid as usize) {
            o.shape = next;
            let idx = usize::from(slot);
            if idx == o.slots.len() {
                o.slots.push(val);
            } else if let Some(s) = o.slots.get_mut(idx) {
                *s = val;
            }
        }
        Ok(())
    }

    pub fn policy(&self) -> &JsPolicy {
        &self.policy
    }

    pub fn enable_use_counter(&mut self) {
        if self.use_counter.is_none() {
            self.use_counter = Some(Box::new(crate::vm::use_counter::UseCounter::new()));
        }
    }

    pub fn take_use_counter_json(&self) -> Option<String> {
        self.use_counter.as_ref().map(|uc| uc.to_json())
    }

    pub fn detached_dom(&self) -> &crate::html_dom::Document {
        &self.detached_dom
    }

    pub fn detached_dom_mut(&mut self) -> &mut crate::html_dom::Document {
        &mut self.detached_dom
    }

    pub fn host_env(&self) -> &crate::host_env::HostEnv {
        &self.host_env
    }

    pub fn host_env_mut(&mut self) -> &mut crate::host_env::HostEnv {
        &mut self.host_env
    }

    pub fn set_host_env(&mut self, env: crate::host_env::HostEnv) {
        self.host_env = env;
    }

    pub fn set_viewport_metrics(&mut self, dpr: f64, scroll_x: f64, scroll_y: f64) {
        if dpr.is_finite() && dpr > 0.0 {
            self.host_env.device_pixel_ratio = dpr;
        }
        if scroll_x.is_finite() {
            self.host_env.scroll_x = scroll_x.max(0.0);
        }
        if scroll_y.is_finite() {
            self.host_env.scroll_y = scroll_y.max(0.0);
        }
    }

    pub(crate) fn alloc_symbol(&mut self, desc: Option<String>) -> Result<JsWord, JsTrap> {
        self.check_heap()?;
        let id = self.next_sym_id;
        self.next_sym_id = self.next_sym_id.saturating_add(1);
        let tag = match &desc {
            Some(d) => format!("{PREFIX_SYM}{id}:{d}"),
            None => format!("{PREFIX_SYM}{id}:"),
        };
        let w = self.alloc_str(tag.clone());
        if let Some(sid) = w.as_str_id() {
            self.sym_descs.insert(sid, desc);
        }
        self.sym_by_tag.insert(tag, w);
        Ok(w)
    }

    pub(crate) fn symbol_for(&mut self, key: String) -> Result<JsWord, JsTrap> {
        if let Some(&existing) = self.sym_global_reg.get(&key) {
            return Ok(existing);
        }
        self.check_heap()?;
        let tag = format!("{PREFIX_SYM_FOR}{key}");
        let w = self.alloc_str(tag.clone());
        if let Some(sid) = w.as_str_id() {
            self.sym_descs.insert(sid, Some(key.clone()));
            self.sym_global_rev.insert(sid, key.clone());
        }
        self.sym_by_tag.insert(tag, w);
        self.sym_global_reg.insert(key, w);
        Ok(w)
    }

    pub(crate) fn symbol_key_for(&mut self, sym: JsWord) -> Result<JsWord, JsTrap> {
        let Some(sid) = sym.as_str_id().filter(|id| self.sym_descs.contains_key(id)) else {
            return Err(JsTrap::TypeError(
                "Symbol.keyFor requires a symbol".to_string(),
            ));
        };
        if let Some(key) = self.sym_global_rev.get(&sid).cloned() {
            return Ok(self.alloc_str(key));
        }
        Ok(JsWord::UNDEFINED)
    }

    pub(crate) fn get_symbol_static_prop(
        &mut self,
        name: &str,
    ) -> Result<Option<JsWord>, JsTrap> {
        if let Some(&cached) = self.well_known_syms.get(name) {
            return Ok(Some(cached));
        }
        let val = match name {
            "for" => self.alloc_native(NativeFn::SymbolFor)?,
            "keyFor" => self.alloc_native(NativeFn::SymbolKeyFor)?,
            "iterator"
            | "asyncIterator"
            | "toStringTag"
            | "dispose"
            | "asyncDispose"
            | "hasInstance"
            | "toPrimitive"
            | "species"
            | "match"
            | "matchAll"
            | "replace"
            | "search"
            | "split"
            | "unscopables"
            | "isConcatSpreadable" => self.alloc_symbol(Some(format!("Symbol.{name}")))?,
            _ => return Ok(None),
        };
        self.well_known_syms.insert(name.to_string(), val);
        Ok(Some(val))
    }
    pub fn set_page_url(&mut self, url: &str) {
        self.page_url = url.to_string();
    }
    pub fn set_fetch_hook(&mut self, hook: Option<FetchHook>) {
        self.fetch_hook = hook;
    }

    pub fn register_fetch_fixture(&mut self, url: &str, body: &str) {
        self.fixtures.insert(url.to_string(), body.to_string());
    }

    pub fn console_logs(&self) -> &[String] {
        &self.console_logs
    }
    pub fn blocked_traps(&self) -> &[JsTrap] {
        &self.blocked_traps
    }
    pub fn egress_attempts(&self) -> &[String] {
        &self.egress_attempts
    }
    pub fn fuel_used(&self) -> u64 {
        self.fuel_used
    }
    pub fn fuel_trace(&self) -> Option<&FuelExhaustTrace> {
        self.fuel_trace.as_ref()
    }

    pub(crate) fn set_accessor(&mut self, oid: u32, sym: SymId, get: JsWord, set: JsWord) {
        self.accessors.insert((oid, sym.0), (get, set));
        self.accessor_oids.insert(oid);
        self.accessor_syms.insert(sym.0);
        if let Some(o) = self.objects.get_mut(oid as usize) {
            o.ic_flags |= OBJ_IC_HAS_ACCESSOR;
        }
    }

    pub(crate) fn clear_accessor(&mut self, oid: u32, sym: SymId) {
        if self.accessors.remove(&(oid, sym.0)).is_some() {
            self.rebuild_accessor_fast_sets();
        }
    }

    pub(crate) fn rebuild_accessor_fast_sets(&mut self) {
        let prev = std::mem::take(&mut self.accessor_oids);
        for oid in prev {
            if let Some(o) = self.objects.get_mut(oid as usize) {
                o.ic_flags &= !OBJ_IC_HAS_ACCESSOR;
            }
        }
        self.accessor_syms.clear();
        for &(oid, sym_id) in self.accessors.keys() {
            self.accessor_oids.insert(oid);
            self.accessor_syms.insert(sym_id);
            if let Some(o) = self.objects.get_mut(oid as usize) {
                o.ic_flags |= OBJ_IC_HAS_ACCESSOR;
            }
        }
        self.accessor_syms.extend(&self.class_accessor_syms);
    }

    pub(crate) fn register_class_accessor_syms_from(&mut self, start: usize) {
        use crate::constants::vm_sentinels::{PREFIX_GET, PREFIX_SET};
        let mut bases: Vec<String> = Vec::new();
        for cls in self.classes.iter().skip(start) {
            for &(msym, _) in &cls.methods {
                let name = self.syms.resolve(msym);
                if let Some(base) = name
                    .strip_prefix(PREFIX_GET)
                    .or_else(|| name.strip_prefix(PREFIX_SET))
                {
                    bases.push(base.to_string());
                }
            }
        }
        for base in bases {
            let sid = self.syms.intern(&base).0;
            self.class_accessor_syms.insert(sid);
            self.accessor_syms.insert(sid);
        }
    }

    pub(crate) fn get_accessor(&self, oid: u32, sym: SymId) -> Option<(JsWord, JsWord)> {
        self.accessors.get(&(oid, sym.0)).copied()
    }

    pub(crate) fn set_prop_flags(&mut self, oid: u32, sym: SymId, flags: u8) {
        let prev = if flags == 0 {
            self.prop_flags.remove(&(oid, sym.0)).unwrap_or(0)
        } else {
            self.prop_flags.insert((oid, sym.0), flags).unwrap_or(0)
        };
        if (flags & 1) != 0 {
            self.non_writable_oids.insert(oid);
            self.non_writable_syms.insert(sym.0);
            if let Some(o) = self.objects.get_mut(oid as usize) {
                o.ic_flags |= OBJ_IC_HAS_NON_WRITABLE;
            }
        } else if (prev & 1) != 0 {
            self.rebuild_non_writable_fast_sets();
        }
    }

    pub(crate) fn clear_prop_flags(&mut self, oid: u32, sym: SymId) {
        if !self.prop_flags.is_empty() {
            self.set_prop_flags(oid, sym, 0);
        }
    }

    pub(crate) fn is_prop_configurable(&self, oid: u32, sym: SymId) -> bool {
        (self.get_prop_flags(oid, sym) & 4) == 0
    }

    pub(crate) fn rebuild_non_writable_fast_sets(&mut self) {
        let prev = std::mem::take(&mut self.non_writable_oids);
        for oid in prev {
            if let Some(o) = self.objects.get_mut(oid as usize) {
                o.ic_flags &= !OBJ_IC_HAS_NON_WRITABLE;
            }
        }
        self.non_writable_syms.clear();
        for (&(oid, sym_id), &flags) in &self.prop_flags {
            if (flags & 1) != 0 {
                self.non_writable_oids.insert(oid);
                self.non_writable_syms.insert(sym_id);
                if let Some(o) = self.objects.get_mut(oid as usize) {
                    o.ic_flags |= OBJ_IC_HAS_NON_WRITABLE;
                }
            }
        }
    }

    pub(crate) fn get_prop_flags(&self, oid: u32, sym: SymId) -> u8 {
        if self.prop_flags.is_empty() {
            0
        } else {
            self.prop_flags.get(&(oid, sym.0)).copied().unwrap_or(0)
        }
    }

    pub(crate) fn is_prop_writable(&self, oid: u32, sym: SymId) -> bool {
        (self.get_prop_flags(oid, sym) & 1) == 0
    }

    pub(crate) fn is_prop_enumerable(&self, oid: u32, sym: SymId) -> bool {
        (self.get_prop_flags(oid, sym) & 2) == 0
    }

    pub(crate) fn user_proto_method_pid(&self, oid: u32, sym: SymId) -> Option<u32> {
        let key = self.user_proto_owner.get(&oid).copied()?;
        if (key & SLOT_HIGH_BIT) == 0 {
            return None;
        }
        self.lookup_class_method(key & U31_MAX, sym)
    }

    pub fn heap_len(&self) -> usize {
        self.objects
            .len()
            .saturating_add(self.arrays.len())
            .saturating_add(
                self.closures
                    .len()
                    .saturating_sub(self.builtin_closure_count),
            )
            .saturating_add(self.maps.len())
            .saturating_add(self.sets.len())
            .saturating_add(self.u8arrays.len())
            .saturating_add(self.promises.len())
            .saturating_add(self.bigints.len())
            .saturating_add(self.native_fns.len().saturating_sub(self.builtin_nat_count))
            .saturating_sub(self.gc.reclaimed_total())
    }

    pub(crate) fn alloc_bigint(&mut self, v: i128) -> Result<JsWord, JsTrap> {
        self.check_heap()?;
        if let Some(id) = self.gc.pop_free_bigint() {
            if let Some(slot) = self.bigints.get_mut(id as usize) {
                *slot = v;
                return Ok(JsWord::from_bigint_id(id));
            }
        }
        let id = self.bigints.len() as u32;
        self.bigints.push(v);
        Ok(JsWord::from_bigint_id(id))
    }

    pub(crate) fn bigint_val(&self, id: u32) -> i128 {
        self.bigints.get(id as usize).copied().unwrap_or(0)
    }

    pub fn word_to_jsval(&self, w: JsWord) -> JsVal {
        if w == JsWord::UNDEFINED || w == JsWord::NULL {
            return JsVal::Null;
        }
        if w == JsWord::TRUE {
            return JsVal::Bool(true);
        }
        if w == JsWord::FALSE {
            return JsVal::Bool(false);
        }
        if let Some(n) = w.as_f64() {
            return JsVal::Num(n);
        }
        if let Some(sid) = w.as_str_id() {
            return JsVal::Str(self.strings.get(sid as usize).cloned().unwrap_or_default());
        }
        if let Some(eid) = w.as_elem_id() {
            return JsVal::Element(eid as usize);
        }
        if let Some(aid) = w.as_arr_id() {
            return JsVal::Array(aid as usize);
        }
        if let Some(oid) = w.as_obj_id() {
            return JsVal::Obj(oid as usize);
        }
        if let Some(fid) = w.as_func_id() {
            return JsVal::Func(fid as usize);
        }
        JsVal::Str(self.format_word(w))
    }

    pub fn dispatch_event(
        &mut self,
        node_id: NodeId,
        event: &str,
        doc: &mut Document,
    ) -> Result<usize, JsTrap> {
        self.maybe_collect_garbage_quiescent();
        let low_ev = event.to_ascii_lowercase();
        let path = crate::reg_intrinsics_std::build_dom_event_path(Some(doc), node_id, false);
        let mut fired: usize = 0;
        let elem = JsWord::from_elem_id(node_id as u32);
        let mut first_trap: Option<JsTrap> = None;
        let mut hops: Vec<(NodeId, Option<bool>)> =
            Vec::with_capacity(path.len().saturating_mul(2));
        for &(hop_id, _) in path.iter().skip(1).rev() {
            hops.push((hop_id, Some(true)));
        }
        hops.push((path[0].0, None));
        for &(hop_id, _) in path.iter().skip(1) {
            hops.push((hop_id, Some(false)));
        }
        for (hop_id, want_capture) in hops {
            let handlers: Vec<(JsWord, bool, bool)> = self
                .listeners
                .iter()
                .filter(|b| {
                    b.node_id == hop_id
                        && b.event == low_ev
                        && want_capture.is_none_or(|c| b.capture == c)
                })
                .map(|b| (b.handler, b.capture, b.once))
                .collect();
            let cur_w = if hop_id == doc.root && node_id != doc.root {
                JsWord::from_host(HostBuiltin::Document)
            } else {
                JsWord::from_elem_id(hop_id as u32)
            };
            for (h, cap, once) in handlers {
                if once {
                    let _ = self.remove_listener_exact(hop_id, &low_ev, h, cap);
                }
                let target = if let Some(sid) = h.as_str_id() {
                    let sym = self
                        .strings
                        .get(sid as usize)
                        .map(|fname| self.syms.intern(fname));
                    sym.and_then(|s| self.globals.get(&s).copied())
                } else {
                    Some(h)
                };
                if let Some(fn_w) = target {
                    if let Err(trap) = self.call_word(fn_w, cur_w, &[elem], Some(doc)) {
                        first_trap = Some(trap);
                        break;
                    }
                    if let Err(trap) = self.drain_microtasks(Some(doc)) {
                        first_trap = Some(trap);
                        break;
                    }
                    fired = fired.saturating_add(1);
                }
            }
            if first_trap.is_some() {
                break;
            }
        }
        if let Some(trap) = first_trap {
            self.blocked_traps.push(trap.clone());
            return Err(trap);
        }
        Ok(fired)
    }

    #[inline]
    pub(crate) fn get_r(&self, reg_base: usize, reg_len: usize, idx: usize) -> JsWord {
        if idx < reg_len {
            self.value_stack
                .get(reg_base.saturating_add(idx))
                .copied()
                .unwrap_or(JsWord::UNDEFINED)
        } else {
            JsWord::UNDEFINED
        }
    }

    #[inline]
    pub(crate) fn set_r(&mut self, reg_base: usize, reg_len: usize, idx: usize, val: JsWord) {
        if idx < reg_len {
            if let Some(slot) = self.value_stack.get_mut(reg_base.saturating_add(idx)) {
                *slot = val;
            }
        }
    }

    pub(crate) fn intern_module_specifier(&mut self, spec: &str) -> u32 {
        if let Some(idx) = self.module_spec_pool.iter().position(|s| s == spec) {
            return idx as u32;
        }
        let id = self.module_spec_pool.len() as u32;
        self.module_spec_pool.push(spec.to_string());
        id
    }

    pub(crate) fn module_spec_id_for_proto(&self, proto_id: u32) -> Option<u32> {
        if let Some(&spec_id) = self.cloned_proto_specs.get(&proto_id) {
            return Some(spec_id);
        }
        for &(start, end, spec_id) in self.module_proto_ranges.iter().rev() {
            if proto_id >= start && proto_id < end {
                return Some(spec_id);
            }
        }
        None
    }

    pub(crate) fn active_module_spec_id(&self) -> Option<u32> {
        if let Some(top) = self.call_frames.last() {
            return self.module_spec_id_for_proto(top.proto_id);
        }
        self.current_module_spec_id
    }

    pub(crate) fn active_module_specifier_str(&self) -> Option<&str> {
        self.active_module_spec_id()
            .and_then(|id| self.module_spec_pool.get(id as usize))
            .map(String::as_str)
    }

    pub fn current_import_meta_url(&self) -> String {
        if let Some(spec) = self
            .active_module_specifier_str()
            .filter(|s| !s.trim().is_empty())
        {
            return spec.to_string();
        }
        if !self.page_url.trim().is_empty() {
            return self.page_url.clone();
        }
        "about:blank".to_string()
    }

    pub(crate) fn current_import_meta_object(&mut self) -> Result<JsWord, JsTrap> {
        let url = self.current_import_meta_url();
        if let Some(&cached) = self.import_meta_objs.get(&url) {
            if cached.as_obj_id().is_some_and(|oid| {
                self.objects
                    .get(oid as usize)
                    .is_some_and(|o| o.shape != self.shapes.empty_shape())
            }) {
                return Ok(cached);
            }
        }
        let obj = self.alloc_obj(None)?;
        let url_sym = self.syms.intern("url");
        let url_val = self.alloc_str(url.clone());
        if let Some(oid) = obj.as_obj_id() {
            self.set_obj_slot_sym(oid, url_sym, url_val)?;
        }
        self.import_meta_objs.insert(url, obj);
        Ok(obj)
    }

    pub fn set_probe_enabled(&mut self, enabled: bool) {
        self.probe_enabled = enabled;
    }

    pub fn probe_stats(&self) -> &VmProbe {
        &self.probe
    }

    pub fn reset_probe(&mut self) {
        self.probe = VmProbe::default();
    }

    pub fn alloc_feedback(&self) -> &[AllocSiteFeedback] {
        &self.alloc_feedback
    }

    pub fn vsp(&self) -> usize {
        self.vsp
    }

    pub fn ic_stats(&self) -> (u64, u64) {
        let (mut hits, mut misses) = (0u64, 0u64);
        for proto in &self.protos {
            for site in &proto.prop_sites {
                hits = hits.saturating_add(u64::from(site.ic.hits));
                misses = misses.saturating_add(u64::from(site.ic.misses));
            }
        }
        (hits, misses)
    }

    pub fn eval_ts(&mut self, source: &str) -> Result<JsWord, JsTrap> {
        self.eval_ts_with_doc(source, None)
    }

    pub fn eval_ts_with_doc(
        &mut self,
        source: &str,
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let stripped = strip_typescript(source).map_err(JsTrap::ParseError)?;
        let res = self.eval_js_inner(&stripped, doc, false);
        if let Err(ref trap) = res {
            self.blocked_traps.push(trap.clone());
        }
        res
    }

    /// Evaluates an ES module under `specifier`, linking `import` and `export` declarations
    /// against the VM's module namespace registry.
    pub fn eval_module(&mut self, specifier: &str, source: &str) -> Result<JsWord, JsTrap> {
        self.eval_module_with_doc(specifier, source, None)
    }

    /// Registers raw JS/TS source text for lazy ES module evaluation by `import` / `import()`.
    pub fn register_module_source(&mut self, specifier: String, source: String) {
        self.module_sources.insert(specifier, source);
    }

    /// Registers an importmap bare/prefix specifier alias to its canonical module URL.
    pub fn register_module_alias(&mut self, bare: String, canonical: String) {
        self.module_aliases.insert(bare, canonical);
    }

    /// Drains dynamic/static module specifiers requested during execution that were not yet loaded.
    pub fn drain_requested_modules(&mut self) -> Vec<String> {
        std::mem::take(&mut self.requested_modules)
    }

    /// Drains pending `(specifier, promise_id)` pairs queued by async dynamic `import()`.
    pub(crate) fn drain_pending_dynamic_imports(&mut self) -> Vec<(String, u32)> {
        std::mem::take(&mut self.pending_dynamic_imports)
    }

    /// Evaluates an ES module under `specifier` with an optional DOM document.
    pub fn eval_module_with_doc(
        &mut self,
        specifier: &str,
        source: &str,
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let stripped = strip_typescript(source).map_err(JsTrap::ParseError)?;
        let ns = self.alloc_obj(None)?;
        self.module_namespaces.insert(specifier.to_string(), ns);
        let prev = self.current_module_ns.replace(ns);
        let spec_id = self.intern_module_specifier(specifier);
        let prev_spec = self.current_module_spec_id.replace(spec_id);
        let res = self.eval_js_inner(&stripped, doc, true);
        self.current_module_ns = prev;
        self.current_module_spec_id = prev_spec;
        if let Err(ref trap) = res {
            self.module_namespaces.remove(specifier);
            self.blocked_traps.push(trap.clone());
        }
        res
    }

    /// Returns the live namespace object for an evaluated ES module, if registered.
    pub fn module_namespace(&self, specifier: &str) -> Option<JsWord> {
        self.module_namespaces.get(specifier).copied()
    }

    pub(super) fn eval_js_inner(
        &mut self,
        source: &str,
        mut doc: Option<&mut Document>,
        is_module: bool,
    ) -> Result<JsWord, JsTrap> {
        self.maybe_collect_garbage_quiescent();
        self.fuel_limit = self.fuel_used.saturating_add(self.policy.max_fuel);
        if self.fuel_used < self.fuel_limit {
            self.fuel_trace = None;
        }
        let prog = match parse_reg_program(source) {
            Ok(p) => p,
            Err(e) => {
                if self.probe_enabled {
                    self.probe.faults = self.probe.faults.saturating_add(1);
                }
                return Err(e);
            }
        };
        let pbase = self.protos.len() as u32;
        let cbase = self.classes.len() as u32;
        let unit = match crate::reg_compiler::compile_reg_program_with_mode(
            &prog,
            &mut self.syms,
            &mut self.strings,
            &mut self.bigints,
            pbase,
            cbase,
            true,
            is_module,
        ) {
            Ok(u) => u,
            Err(e) => {
                if self.probe_enabled {
                    self.probe.faults = self.probe.faults.saturating_add(1);
                }
                return Err(e);
            }
        };
        self.protos.extend(unit.protos);
        if is_module {
            if let Some(spec_id) = self.current_module_spec_id {
                let pend = self.protos.len() as u32;
                if pend > pbase {
                    self.module_proto_ranges.push((pbase, pend, spec_id));
                }
            }
        }
        self.classes.extend(unit.classes);
        self.register_class_accessor_syms_from(cbase as usize);
        for (pid, body) in unit.lazy_fns {
            self.lazy_fns.insert(pid, body);
        }
        let timers_before = self.timers.len();
        let microtasks_before = self.microtasks.len();
        let out = match self.exec_frame(
            unit.main_proto,
            JsWord::from_host(HostBuiltin::Window),
            &[],
            &[],
            doc.as_deref_mut(),
        ) {
            Ok(v) => v,
            Err(trap) => {
                if self.probe_enabled {
                    self.probe.faults = self.probe.faults.saturating_add(1);
                }
                if !is_catchable(&trap) {
                    while self.timers.len() > timers_before {
                        if let Some(t) = self.timers.pop() {
                            self.timer_args.remove(&t.seq);
                        }
                    }
                    self.microtasks.truncate(microtasks_before);
                }
                return Err(trap);
            }
        };
        if let Err(trap) = self.drain_microtasks(doc) {
            if self.probe_enabled {
                self.probe.faults = self.probe.faults.saturating_add(1);
            }
            return Err(trap);
        }
        self.last_eval_result = out;
        Ok(out)
    }
}
