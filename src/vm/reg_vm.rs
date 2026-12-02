//! 64-bit NaN-boxed W^X register VM with flat r0..r255 stack frames,
//! V8-style Hidden-Class Inline Caches, and numeric loop superinstructions.

use crate::constants::vm_sentinels::{PREFIX_SYM, PREFIX_SYM_FOR, SLOT_HIGH_BIT, U31_MAX};
use crate::html_dom::{Document, NodeId};
use crate::nanbox::{AllocSiteFeedback, HostBuiltin, JsWord, ShapeObj, ShapeTable, SymId, SymbolTable};
use crate::reg_ast::parse_reg_program;
use crate::reg_bytecode::{ClassSpec, RegOp, RegProto};
use crate::reg_vm_ops::FrameExec;
use crate::ts_strip::strip_typescript;
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::{JsPolicy, JsVal};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use super::reg_gc::GcHeapState;

pub type FetchFn = dyn Fn(&str) -> Result<String, String> + Send + Sync;

#[derive(Clone)]
pub struct FetchHook(pub Arc<FetchFn>);

impl FetchHook {
    pub fn new<F: Fn(&str) -> Result<String, String> + Send + Sync + 'static>(f: F) -> Self {
        Self(Arc::new(f))
    }
}

impl std::fmt::Debug for FetchHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FetchHook(<fn>)")
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BuiltInProtoKind {
    Object,
    Array,
    Function,
    String,
    Number,
    Boolean,
    BigInt,
    RegExp,
    Date,
    Error,
    Promise,
    Map,
    Set,
    Symbol,
    Uint8Array,
    Document,
    WebClass(u32),
}

#[derive(Clone, Debug)]
pub enum NativeFn {
    PromiseResolve(u32),
    PromiseReject(u32),
    RespText(u32),
    RespJson(u32),
    DateCtor,
    FunctionCtor,
    ErrorCtor(&'static str),
    ImageCtor,
    RegExpCtor,
    StringCtor,
    NumberCtor,
    BooleanCtor,
    BigIntCtor,
    IterNext,
    ReturnThis,
    SymbolCtor,
    SymbolFor,
    SymbolKeyFor,
    IsNaN,
    IsFinite,
    ParseInt,
    ParseFloat,
    EncodeUriComponent,
    DecodeUriComponent,
    EncodeUri,
    DecodeUri,
    Escape,
    Unescape,
    ProxyCtor,
    ProxyRevoke(u32),
    ReflectObj,
    ReflectMethod(&'static str),
    Noop,
    ConstReturn(JsWord),
    ProtoTearOff { kind: BuiltInProtoKind, method: &'static str },
    RegExpTest(u32),
    RegExpExec(u32),
    PromCombStep {
        comb_id: u32,
        idx: usize,
        is_reject: bool,
    },
    BoundFn {
        func: JsWord,
        this_val: JsWord,
        bound_args: Vec<JsWord>,
    },
    ResumeAsync {
        frame_id: u32,
        is_reject: bool,
    },
    AbortRemoveListener {
        target: JsWord,
        event: String,
        handler: JsWord,
        capture: bool,
    },
    GenStep(u8),
}

#[derive(Clone, Debug)]
pub enum GenState {
    Start {
        proto_id: u32,
        this_val: JsWord,
        args: Vec<JsWord>,
        upvals: Vec<u32>,
    },
    Suspended(SuspendedAsyncFrame),
    Executing,
    Completed,
}

#[derive(Clone, Debug)]
pub enum GenExecMode {
    Start {
        proto_id: u32,
        this_val: JsWord,
        args: Vec<JsWord>,
        upvals: Vec<u32>,
    },
    Resume {
        frame: SuspendedAsyncFrame,
        is_throw: bool,
        val: JsWord,
    },
}

#[derive(Clone, Debug)]
pub struct SuspendedAsyncFrame {
    pub proto_id: u32,
    pub pc: usize,
    pub await_dst: u8,
    pub regs: Vec<JsWord>,
    pub args: Vec<JsWord>,
    pub upvals: Vec<u32>,
    pub open_upvals: Vec<(u8, u32)>,
    pub try_stack: Vec<(usize, bool)>,
    pub ret_prom_id: u32,
}

pub(crate) const COLL_TOMB: JsWord = JsWord(0xFFF8_2000_0000_0004);

#[derive(Clone, Debug, Default)]
pub struct OpenHashIndex {
    pub slots: Vec<u32>,
    pub live: usize,
    pub used: usize,
}

#[derive(Clone, Debug)]
pub struct RegClosure { pub proto_id: u32, pub upvals: Vec<u32>, pub props_obj: Option<u32> }

#[derive(Clone, Copy, Debug)]
pub struct PromHandler {
    pub on_fulfilled: Option<JsWord>,
    pub on_rejected: Option<JsWord>,
    pub target_prom: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PromCombKind {
    All,
    AllSettled,
    Any,
}

#[derive(Clone, Debug)]
pub(crate) struct PromCombinator {
    pub(crate) kind: PromCombKind,
    pub(crate) target_pid: u32,
    pub(crate) remaining: usize,
    pub(crate) settled_out: bool,
    pub(crate) results: Vec<JsWord>,
}

#[derive(Clone, Debug)]
pub struct RegPromise {
    pub settled: bool,
    pub rejected: bool,
    pub value: JsWord,
    pub handlers: Vec<PromHandler>,
}

#[derive(Clone, Copy, Debug)]
pub struct Microtask {
    pub cb: Option<JsWord>,
    pub arg: JsWord,
    pub is_reject: bool,
    pub target_prom: Option<u32>,
}

#[derive(Clone, Copy, Debug)]
pub struct TimerEntry {
    pub delay_ms: u64,
    pub seq: u64,
    pub cb: JsWord,
}

#[derive(Clone, Debug)]
pub struct RegEventBinding {
    pub node_id: NodeId,
    pub event: String,
    pub handler: JsWord,
    pub capture: bool,
    pub once: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FuelExhaustTrace {
    pub proto_id: u32,
    pub last_backedge_pc: usize,
    pub hot_op_tag: u8,
    pub last_global_or_prop: String,
    pub loop_summary: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VmProbe {
    pub ops_executed: u64,
    pub slow_ops_executed: u64,
    pub ic_hits: u64,
    pub ic_misses: u64,
    pub gc_runs: u64,
    pub gc_reclaimed: u64,
    pub faults: u64,
    pub max_vsp: usize,
}

#[derive(Clone, Debug)]
pub struct RegVm {
    pub policy: JsPolicy,
    pub syms: SymbolTable,
    pub shapes: ShapeTable,
    pub strings: Vec<String>,
    pub bigints: Vec<i128>,
    pub objects: Vec<ShapeObj>,
    pub arrays: Vec<Vec<JsWord>>,
    pub closures: Vec<RegClosure>,
    pub native_fns: Vec<NativeFn>,
    pub classes: Vec<ClassSpec>,
    pub maps: Vec<Vec<(JsWord, JsWord)>>,
    pub sets: Vec<Vec<JsWord>>,
    pub u8arrays: Vec<Vec<u8>>,
    pub promises: Vec<RegPromise>,
    pub upvals: Vec<JsWord>,
    pub protos: Vec<RegProto>,
    pub globals: HashMap<SymId, JsWord>,
    pub const_globals: HashSet<SymId>,
    pub microtasks: VecDeque<Microtask>,
    pub timers: Vec<TimerEntry>,
    pub next_timer_seq: u64,
    pub listeners: Vec<RegEventBinding>,
    pub page_url: String,
    pub(crate) doc_ready_state: &'static str,
    pub fetch_hook: Option<FetchHook>,
    pub fixtures: BTreeMap<String, String>,
    pub console_logs: Vec<String>,
    pub blocked_traps: Vec<JsTrap>,
    pub egress_attempts: Vec<String>,
    pub fuel_used: u64,
    pub(crate) fuel_limit: u64,
    pub call_depth: usize,
    pub(crate) catch_depth: u32,
    pub last_exc: JsWord,
    pub builtin_nat_count: usize,
    pub builtin_closure_count: usize,
    pub builtin_class_count: usize,
    pub fn_props: HashMap<u32, u32>,
    pub fn_props_back: HashMap<u32, JsWord>,
    pub builtin_protos: HashMap<u32, u32>,
    pub builtin_proto_kinds: HashMap<u32, BuiltInProtoKind>,
    pub(crate) intrinsic_proto_oids: HashSet<u32>,
    pub user_protos: HashMap<u32, JsWord>,
    pub elem_expandos: HashMap<u32, u32>,
    pub map_ht: HashMap<u32, OpenHashIndex>,
    pub set_ht: HashMap<u32, OpenHashIndex>,
    pub next_sym_id: u64,
    pub sym_descs: HashMap<u32, Option<String>>,
    pub sym_global_reg: HashMap<String, JsWord>,
    pub sym_global_rev: HashMap<u32, String>,
    pub well_known_syms: HashMap<String, JsWord>,
    pub class_proto_upvals: HashMap<u32, Vec<u32>>,
    pub class_parents: HashMap<u32, JsWord>,
    pub instantiated_classes: HashSet<u32>,
    pub proto_owner_class: HashMap<u32, u32>,
    pub last_super_override: Option<JsWord>,
    pub timer_args: HashMap<u64, Vec<JsWord>>,
    pub proxy_targets: HashMap<u32, (JsWord, JsWord)>,
    pub(crate) accessors: HashMap<(u32, u32), (JsWord, JsWord)>,
    pub(crate) accessor_oids: HashSet<u32>,
    pub(crate) accessor_syms: HashSet<u32>,
    pub(crate) class_accessor_syms: HashSet<u32>,
    pub(crate) prop_flags: HashMap<(u32, u32), u8>,
    pub(crate) non_writable_oids: HashSet<u32>,
    pub(crate) non_writable_syms: HashSet<u32>,
    pub(crate) css_style_class_id: Option<u32>,
    pub(crate) sym_length: SymId,
    pub(crate) sym_dunder_proto: SymId,
    pub(crate) sym_constructor: SymId,
    pub(crate) sym_prototype: SymId,
    pub(crate) sym_css_text: SymId,
    pub(crate) sym_next: SymId,
    pub(crate) sym_by_tag: HashMap<String, JsWord>,
    pub(crate) user_proto_owner: HashMap<u32, u32>,
    pub(crate) arr_class_id: HashMap<u32, u32>,
    pub(crate) current_new_target: JsWord,
    pub(crate) ce_construct_stack: Vec<JsWord>,
    pub(crate) iter_cur_val: JsWord,
    pub(crate) prom_combinators: Vec<PromCombinator>,
    pub fuel_trace: Option<FuelExhaustTrace>,
    pub(crate) last_eval_result: JsWord,
    pub(crate) gc: GcHeapState,
    pub(crate) lazy_fns: HashMap<u32, Arc<crate::reg_compiler::LazyFnBody>>,
    pub(crate) value_stack: Vec<JsWord>,
    pub(crate) vsp: usize,
    pub(crate) upval_root_stack: Vec<u32>,
    pub(crate) frame_open_upvals: Vec<(u8, u32)>,
    pub(crate) alloc_site_index: HashMap<(u32, usize), u32>,
    pub(crate) alloc_feedback: Vec<AllocSiteFeedback>,
    pub(crate) import_meta_objs: HashMap<String, JsWord>,
    pub probe_enabled: bool,
    pub probe: VmProbe,
    pub(crate) layout_bounds: HashMap<u32, (u32, u32, u32, u32)>,
    pub(crate) viewport_w: u32,
    pub(crate) viewport_h: u32,
    pub host_env: crate::host_env::HostEnv,
    pub(crate) module_namespaces: HashMap<String, JsWord>,
    pub(crate) module_sources: HashMap<String, String>,
    pub(crate) requested_modules: Vec<String>,
    pub(crate) pending_dynamic_imports: Vec<(String, u32)>,
    pub(crate) suspended_frames: Vec<Option<SuspendedAsyncFrame>>,
    pub(crate) free_suspended_frames: Vec<u32>,
    pub(crate) pending_resume_frame: Option<(u32, bool, JsWord)>,
    pub(crate) current_module_ns: Option<JsWord>,
    pub(crate) current_module_spec_id: Option<u32>,
    pub(crate) module_spec_pool: Vec<String>,
    pub(crate) module_proto_ranges: Vec<(u32, u32, u32)>,
    pub(crate) cloned_proto_specs: HashMap<u32, u32>,
    pub(crate) node_proto_consts_synced: bool,
    pub(crate) gen_states: HashMap<u32, GenState>,
    pub(crate) generator_proto: Option<u32>,
    pub(crate) pending_yield: Option<(u8, JsWord)>,
    pub(crate) pending_yielded_frame: Option<SuspendedAsyncFrame>,
    pub(crate) pending_resume_gen: Option<GenExecMode>,
    pub(crate) call_frames: Vec<JsCallFrame>,
}

const HOST_GLOBALS: [(&str, HostBuiltin); 21] = [
    ("console", HostBuiltin::Console), ("Math", HostBuiltin::Math),
    ("Object", HostBuiltin::Object), ("JSON", HostBuiltin::Json),
    ("crypto", HostBuiltin::Crypto), ("Zero", HostBuiltin::Zero),
    ("Promise", HostBuiltin::Promise), ("document", HostBuiltin::Document),
    ("blindFetch", HostBuiltin::BlindFetch), ("fetch", HostBuiltin::Fetch),
    ("Array", HostBuiltin::Array), ("Map", HostBuiltin::MapCtor),
    ("Set", HostBuiltin::SetCtor), ("Uint8Array", HostBuiltin::Uint8ArrayCtor),
    ("window", HostBuiltin::Window), ("globalThis", HostBuiltin::Window),
    ("self", HostBuiltin::Window), ("location", HostBuiltin::Location),
    ("navigator", HostBuiltin::Navigator), ("setTimeout", HostBuiltin::SetTimeout),
    ("queueMicrotask", HostBuiltin::QueueMicrotask),
];

pub(crate) struct PendingFramePush {
    pub(crate) proto_id: u32,
    pub(crate) this_val: JsWord,
    pub(crate) args: crate::reg_vm_ops::SmallCallArgs,
    pub(crate) upvals: Vec<u32>,
    pub(crate) new_call_inst: Option<(JsWord, JsWord)>,
    pub(crate) gen_step: Option<(u32, GenExecMode)>,
}

enum FrameStep {
    Continue,
    Done(Result<JsWord, JsTrap>),
}

#[derive(Clone, Debug)]
pub(crate) struct JsCallFrame {
    pub(crate) proto_id: u32,
    pub(crate) code: Arc<crate::reg_bytecode::RegProtoCode>,
    pub(crate) prev_module_spec_id: Option<u32>,
    pub(crate) prev_vsp: usize,
    pub(crate) prev_upval_top: usize,
    pub(crate) prev_open_top: usize,
    pub(crate) args_base: usize,
    pub(crate) args_len: usize,
    pub(crate) reg_base: usize,
    pub(crate) reg_len: usize,
    pub(crate) upval_base: usize,
    pub(crate) upval_len: usize,
    pub(crate) open_base: usize,
    pub(crate) try_stack: Vec<(usize, bool)>,
    pub(crate) pc: usize,
    pub(crate) ret_prom_id: Option<u32>,
    pub(crate) early_reject_val: Option<JsWord>,
    pub(crate) ret_dst: u8,
    pub(crate) new_call_inst: Option<(JsWord, JsWord)>,
    pub(crate) gen_oid: Option<u32>,
}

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
        let sym_next = syms.intern("next");
        let init_fuel_limit = policy.max_fuel;
        let mut vm = Self {
            policy, syms, shapes: ShapeTable::default(), strings: Vec::new(),
            bigints: Vec::new(),
            objects: Vec::new(), arrays: Vec::new(), closures: Vec::new(),
            native_fns: Vec::new(), classes: Vec::new(), maps: Vec::new(),
            sets: Vec::new(), u8arrays: Vec::new(), promises: Vec::new(),
            upvals: Vec::new(), protos: Vec::new(), globals,
            const_globals: HashSet::new(), microtasks: VecDeque::new(),
            timers: Vec::new(), next_timer_seq: 0, listeners: Vec::new(),
            page_url: "about:blank".to_string(), doc_ready_state: "complete", fetch_hook: None,
            fixtures: BTreeMap::new(), console_logs: Vec::new(),
            blocked_traps: Vec::new(), egress_attempts: Vec::new(),
            fuel_used: 0, fuel_limit: init_fuel_limit, call_depth: 0, catch_depth: 0, last_exc: JsWord::UNDEFINED,
            builtin_nat_count: 0, builtin_closure_count: 0,
            builtin_class_count: 0,
            fn_props: HashMap::new(),
            fn_props_back: HashMap::new(),
            builtin_protos: HashMap::new(),
            builtin_proto_kinds: HashMap::new(),
            intrinsic_proto_oids: HashSet::new(),
            user_protos: HashMap::new(),
            elem_expandos: HashMap::new(),
            map_ht: HashMap::new(), set_ht: HashMap::new(),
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
            sym_length,
            sym_dunder_proto,
            sym_constructor,
            sym_prototype,
            sym_css_text,
            sym_next,
            sym_by_tag: HashMap::new(),
            user_proto_owner: HashMap::new(),
            arr_class_id: HashMap::new(),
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
            viewport_w: 1280,
            viewport_h: 720,
            host_env: crate::host_env::HostEnv::detect(),
            module_namespaces: HashMap::new(),
            module_sources: HashMap::new(),
            requested_modules: Vec::new(),
            pending_dynamic_imports: Vec::new(),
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
            call_frames: Vec::new(),
        };
        let natives: [(&str, NativeFn); 30] = [
            ("Date", NativeFn::DateCtor),
            ("Function", NativeFn::FunctionCtor),
            ("Error", NativeFn::ErrorCtor("Error")),
            ("EvalError", NativeFn::ErrorCtor("EvalError")),
            ("TypeError", NativeFn::ErrorCtor("TypeError")),
            ("RangeError", NativeFn::ErrorCtor("RangeError")),
            ("SyntaxError", NativeFn::ErrorCtor("SyntaxError")),
            ("ReferenceError", NativeFn::ErrorCtor("ReferenceError")),
            ("URIError", NativeFn::ErrorCtor("URIError")),
            ("Image", NativeFn::ImageCtor),
            ("RegExp", NativeFn::RegExpCtor),
            ("String", NativeFn::StringCtor),
            ("Number", NativeFn::NumberCtor),
            ("Boolean", NativeFn::BooleanCtor),
            ("BigInt", NativeFn::BigIntCtor),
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
            .and_then(|s| vm.classes.iter().position(|c| c.name == s).map(|i| i as u32));
        vm.builtin_nat_count = vm.native_fns.len();
        vm.builtin_closure_count = vm.closures.len();
        vm.builtin_class_count = vm.classes.len();
        vm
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

    pub fn policy(&self) -> &JsPolicy { &self.policy }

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
            return Err(JsTrap::TypeError("Symbol.keyFor requires a symbol".to_string()));
        };
        if let Some(key) = self.sym_global_rev.get(&sid).cloned() {
            return Ok(self.alloc_str(key));
        }
        Ok(JsWord::UNDEFINED)
    }

    pub(crate) fn get_symbol_static_prop(&mut self, name: &str) -> Result<Option<JsWord>, JsTrap> {
        if let Some(&cached) = self.well_known_syms.get(name) {
            return Ok(Some(cached));
        }
        let val = match name {
            "for" => self.alloc_native(NativeFn::SymbolFor)?,
            "keyFor" => self.alloc_native(NativeFn::SymbolKeyFor)?,
            "iterator" | "asyncIterator" | "toStringTag" | "dispose" | "asyncDispose"
            | "hasInstance" | "toPrimitive" | "species" | "match" | "replace" | "search"
            | "split" => self.alloc_symbol(Some(format!("Symbol.{name}")))?,
            _ => return Ok(None),
        };
        self.well_known_syms.insert(name.to_string(), val);
        Ok(Some(val))
    }
    pub fn set_page_url(&mut self, url: &str) { self.page_url = url.to_string(); }
    pub fn set_fetch_hook(&mut self, hook: Option<FetchHook>) { self.fetch_hook = hook; }

    pub fn register_fetch_fixture(&mut self, url: &str, body: &str) {
        self.fixtures.insert(url.to_string(), body.to_string());
    }

    pub fn console_logs(&self) -> &[String] { &self.console_logs }
    pub fn blocked_traps(&self) -> &[JsTrap] { &self.blocked_traps }
    pub fn egress_attempts(&self) -> &[String] { &self.egress_attempts }
    pub fn fuel_used(&self) -> u64 { self.fuel_used }
    pub fn fuel_trace(&self) -> Option<&FuelExhaustTrace> { self.fuel_trace.as_ref() }

    pub(crate) fn set_accessor(&mut self, oid: u32, sym: SymId, get: JsWord, set: JsWord) {
        self.accessors.insert((oid, sym.0), (get, set));
        self.accessor_oids.insert(oid);
        self.accessor_syms.insert(sym.0);
    }

    pub(crate) fn clear_accessor(&mut self, oid: u32, sym: SymId) {
        if self.accessors.remove(&(oid, sym.0)).is_some() {
            self.rebuild_accessor_fast_sets();
        }
    }

    pub(crate) fn rebuild_accessor_fast_sets(&mut self) {
        self.accessor_oids.clear();
        self.accessor_syms.clear();
        for &(oid, sym_id) in self.accessors.keys() {
            self.accessor_oids.insert(oid);
            self.accessor_syms.insert(sym_id);
        }
        self.accessor_syms.extend(&self.class_accessor_syms);
    }

    pub(crate) fn register_class_accessor_syms_from(&mut self, start: usize) {
        use crate::constants::vm_sentinels::{PREFIX_GET, PREFIX_SET};
        let mut bases: Vec<String> = Vec::new();
        for cls in self.classes.iter().skip(start) {
            for &(msym, _) in &cls.methods {
                let name = self.syms.resolve(msym);
                if let Some(base) = name.strip_prefix(PREFIX_GET).or_else(|| name.strip_prefix(PREFIX_SET)) {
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
        } else if (prev & 1) != 0 {
            self.rebuild_non_writable_fast_sets();
        }
    }

    pub(crate) fn rebuild_non_writable_fast_sets(&mut self) {
        self.non_writable_oids.clear();
        self.non_writable_syms.clear();
        for (&(oid, sym_id), &flags) in &self.prop_flags {
            if (flags & 1) != 0 {
                self.non_writable_oids.insert(oid);
                self.non_writable_syms.insert(sym_id);
            }
        }
    }

    pub(crate) fn get_prop_flags(&self, oid: u32, sym: SymId) -> u8 {
        if self.prop_flags.is_empty() { 0 } else { self.prop_flags.get(&(oid, sym.0)).copied().unwrap_or(0) }
    }

    pub(crate) fn is_prop_writable(&self, oid: u32, sym: SymId) -> bool {
        (self.get_prop_flags(oid, sym) & 1) == 0
    }

    pub(crate) fn is_prop_enumerable(&self, oid: u32, sym: SymId) -> bool {
        (self.get_prop_flags(oid, sym) & 2) == 0
    }

    pub(crate) fn user_proto_method_pid(&self, oid: u32, sym: SymId) -> Option<u32> {
        let key = self.user_proto_owner.get(&oid).copied()?;
        if (key & SLOT_HIGH_BIT) == 0 { return None; }
        self.lookup_class_method(key & U31_MAX, sym)
    }

    pub fn heap_len(&self) -> usize {
        self.objects.len()
            .saturating_add(self.arrays.len())
            .saturating_add(self.closures.len().saturating_sub(self.builtin_closure_count))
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
        if w == JsWord::UNDEFINED || w == JsWord::NULL { return JsVal::Null; }
        if w == JsWord::TRUE { return JsVal::Bool(true); }
        if w == JsWord::FALSE { return JsVal::Bool(false); }
        if let Some(n) = w.as_f64() { return JsVal::Num(n); }
        if let Some(sid) = w.as_str_id() {
            return JsVal::Str(self.strings.get(sid as usize).cloned().unwrap_or_default());
        }
        if let Some(eid) = w.as_elem_id() { return JsVal::Element(eid as usize); }
        if let Some(aid) = w.as_arr_id() { return JsVal::Array(aid as usize); }
        if let Some(oid) = w.as_obj_id() { return JsVal::Obj(oid as usize); }
        if let Some(fid) = w.as_func_id() { return JsVal::Func(fid as usize); }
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
        let mut hops: Vec<(NodeId, Option<bool>)> = Vec::with_capacity(path.len().saturating_mul(2));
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
                    if let Some(pos) = self.listeners.iter().position(|b| {
                        b.node_id == hop_id && b.event == low_ev && b.handler == h && b.capture == cap
                    }) {
                        self.listeners.remove(pos);
                    }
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

    pub(crate) fn current_module_specifier_str(&self) -> Option<&str> {
        self.current_module_spec_id
            .and_then(|id| self.module_spec_pool.get(id as usize))
            .map(String::as_str)
    }

    pub fn current_import_meta_url(&self) -> String {
        if let Some(spec) = self.current_module_specifier_str().filter(|s| !s.trim().is_empty()) {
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
        if let Err(ref trap) = res { self.blocked_traps.push(trap.clone()); }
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

    fn eval_js_inner(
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
        for (pid, body) in unit.lazy_fns { self.lazy_fns.insert(pid, body); }
        let timers_before = self.timers.len();
        let microtasks_before = self.microtasks.len();
        let out = match self.exec_frame(unit.main_proto, JsWord::from_host(HostBuiltin::Window), &[], &[], doc.as_deref_mut()) {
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

    #[inline(never)]
    fn capture_suspended_frame_at(
        &mut self,
        idx: usize,
        await_dst: u8,
        ret_prom_id: u32,
    ) -> SuspendedAsyncFrame {
        let (
            proto_id, pc, open_base, reg_base, reg_len, args_base, args_len, upval_base,
            upval_len,
        ) = {
            let st = &self.call_frames[idx];
            (
                st.proto_id,
                st.pc,
                st.open_base,
                st.reg_base,
                st.reg_len,
                st.args_base,
                st.args_len,
                st.upval_base,
                st.upval_len,
            )
        };
        if open_base < self.frame_open_upvals.len() {
            self.flush_open_upvals_stack(reg_base, open_base);
        }
        let args = self.value_stack[args_base..args_base.saturating_add(args_len)].to_vec();
        let regs = self.value_stack[reg_base..reg_base.saturating_add(reg_len)].to_vec();
        let upvals = self
            .upval_root_stack[upval_base..upval_base.saturating_add(upval_len)]
            .to_vec();
        let open_upvals = self.frame_open_upvals[open_base..].to_vec();
        let try_stack = std::mem::take(&mut self.call_frames[idx].try_stack);
        SuspendedAsyncFrame {
            proto_id,
            pc,
            await_dst,
            regs,
            args,
            upvals,
            open_upvals,
            try_stack,
            ret_prom_id,
        }
    }

    #[inline(never)]
    fn restore_suspended_frame(
        &mut self,
        frame: SuspendedAsyncFrame,
        is_reject_or_throw: bool,
        val: JsWord,
        is_async_mode: bool,
    ) -> Result<JsCallFrame, JsTrap> {
        let mut try_stack = frame.try_stack;
        let rem_catches = try_stack.iter().filter(|&&(_, c)| c).count() as u32;
        self.catch_depth = self.catch_depth.saturating_add(rem_catches);
        let mut pc = frame.pc;
        let mut early_reject_val = None;
        let mut write_resumed_val = true;
        if is_reject_or_throw {
            write_resumed_val = false;
            self.last_exc = val;
            let trap = JsTrap::RuntimeError(self.format_thrown_word(val));
            let op_u8 = if is_async_mode { RegOp::Await as u8 } else { RegOp::Yield as u8 };
            if let Some(catch_pc) = self.try_catch_pc(op_u8, &trap, &mut try_stack) {
                pc = catch_pc;
            } else if is_async_mode {
                self.last_exc = JsWord::UNDEFINED;
                early_reject_val = Some(val);
            } else {
                self.catch_depth = self.catch_depth.saturating_sub(rem_catches);
                return Err(trap);
            }
        }
        let code = self
            .protos
            .get(frame.proto_id as usize)
            .ok_or_else(|| {
                self.catch_depth = self.catch_depth.saturating_sub(
                    try_stack.iter().filter(|&&(_, c)| c).count() as u32,
                );
                JsTrap::RuntimeError("bad proto".to_string())
            })?
            .code
            .clone();
        let prev_module_spec_id = self.current_module_spec_id;
        if !self.module_proto_ranges.is_empty() {
            self.current_module_spec_id = self.module_spec_id_for_proto(frame.proto_id);
        }
        self.fuel_used = self.fuel_used.saturating_add(1);
        self.call_depth = self.call_depth.saturating_add(1);
        let prev_vsp = self.vsp;
        let prev_upval_top = self.upval_root_stack.len();
        let prev_open_top = self.frame_open_upvals.len();
        let args_base = prev_vsp;
        let args_len = frame.args.len();
        let reg_base = args_base.saturating_add(args_len);
        let reg_len = frame.regs.len();
        let new_vsp = reg_base.saturating_add(reg_len);
        if self.value_stack.len() < new_vsp {
            self.value_stack.resize(new_vsp, JsWord::UNDEFINED);
        }
        if args_len > 0 {
            self.value_stack[args_base..reg_base].copy_from_slice(&frame.args);
        }
        if reg_len > 0 {
            self.value_stack[reg_base..new_vsp].copy_from_slice(&frame.regs);
        }
        self.vsp = new_vsp;
        let upval_base = prev_upval_top;
        let upval_len = frame.upvals.len();
        if upval_len > 0 {
            self.upval_root_stack.extend_from_slice(&frame.upvals);
        }
        let open_base = prev_open_top;
        if !frame.open_upvals.is_empty() {
            self.frame_open_upvals.extend_from_slice(&frame.open_upvals);
            self.reload_open_upvals_stack(reg_base, open_base);
        }
        if self.probe_enabled && self.vsp > self.probe.max_vsp {
            self.probe.max_vsp = self.vsp;
        }
        if write_resumed_val {
            self.set_r(reg_base, reg_len, usize::from(frame.await_dst), val);
        }
        Ok(JsCallFrame {
            proto_id: frame.proto_id,
            code,
            prev_module_spec_id,
            prev_vsp,
            prev_upval_top,
            prev_open_top,
            args_base,
            args_len,
            reg_base,
            reg_len,
            upval_base,
            upval_len,
            open_base,
            try_stack,
            pc,
            ret_prom_id: is_async_mode.then_some(frame.ret_prom_id),
            early_reject_val,
            ret_dst: 0,
            new_call_inst: None,
            gen_oid: None,
        })
    }

    #[cold]
    #[inline(never)]
    fn suspend_async_frame_idx(
        &mut self,
        idx: usize,
        await_dst: u8,
        awaited_pid: u32,
    ) -> Result<JsWord, JsTrap> {
        let ret_pid = match self.call_frames[idx].ret_prom_id {
            Some(p) => p,
            None => self.make_pending_promise()?,
        };
        let frame = self.capture_suspended_frame_at(idx, await_dst, ret_pid);
        let fid = if let Some(slot) = self.free_suspended_frames.pop() {
            if let Some(entry) = self.suspended_frames.get_mut(slot as usize) {
                *entry = Some(frame);
            }
            slot
        } else {
            let slot = self.suspended_frames.len() as u32;
            self.suspended_frames.push(Some(frame));
            slot
        };
        let ok_fn = self.alloc_native(NativeFn::ResumeAsync {
            frame_id: fid,
            is_reject: false,
        })?;
        let err_fn = self.alloc_native(NativeFn::ResumeAsync {
            frame_id: fid,
            is_reject: true,
        })?;
        if let Some(p) = self.promises.get_mut(awaited_pid as usize) {
            p.handlers.push(PromHandler {
                on_fulfilled: Some(ok_fn),
                on_rejected: Some(err_fn),
                target_prom: u32::MAX,
            });
        }
        Ok(JsWord::from_prom_id(ret_pid))
    }

    #[cold]
    #[inline(never)]
    fn setup_resumed_frame(&mut self) -> Result<JsCallFrame, JsTrap> {
        let Some((fid, is_reject, awaited_val)) = self.pending_resume_frame.take() else {
            return Err(JsTrap::RuntimeError("missing pending resume frame".to_string()));
        };
        let frame = self
            .suspended_frames
            .get_mut(fid as usize)
            .and_then(Option::take)
            .ok_or_else(|| JsTrap::RuntimeError("missing suspended frame".to_string()))?;
        self.free_suspended_frames.push(fid);
        self.restore_suspended_frame(frame, is_reject, awaited_val, true)
    }

    #[inline(never)]
    fn ensure_generator_proto(&mut self) -> Result<u32, JsTrap> {
        if let Some(oid) = self.generator_proto {
            return Ok(oid);
        }
        let obj_proto = self
            .resolve_proto_prop_mut(JsWord::from_host(HostBuiltin::Object))?
            .and_then(|w| w.as_obj_id());
        let proto_w = self.alloc_obj_with_proto(None, obj_proto, false, false)?;
        let oid = proto_w
            .as_obj_id()
            .ok_or_else(|| JsTrap::RuntimeError("generator proto alloc failed".to_string()))?;
        let next_fn = self.alloc_native(NativeFn::GenStep(0))?;
        let ret_fn = self.alloc_native(NativeFn::GenStep(1))?;
        let throw_fn = self.alloc_native(NativeFn::GenStep(2))?;
        let self_fn = self.alloc_native(NativeFn::ReturnThis)?;
        self.set_obj_prop_name(proto_w, "next", next_fn)?;
        self.set_obj_prop_name(proto_w, "return", ret_fn)?;
        self.set_obj_prop_name(proto_w, "throw", throw_fn)?;
        self.set_obj_prop_name(proto_w, "Symbol(Symbol.iterator)", self_fn)?;
        if let Some(sym_w) = self.get_symbol_static_prop("iterator")? {
            let key = self.format_word(sym_w);
            self.set_obj_prop_name(proto_w, &key, self_fn)?;
        }
        if let Some(o) = self.objects.get_mut(oid as usize) {
            o.sealed_proto = true;
            o.proto_tier = crate::nanbox::ProtoTier::PrimordialCore;
            o.frozen = true;
        }
        self.intrinsic_proto_oids.insert(oid);
        self.generator_proto = Some(oid);
        Ok(oid)
    }

    #[inline(never)]
    pub(crate) fn alloc_generator_obj(
        &mut self,
        proto_id: u32,
        this_val: JsWord,
        args: &[JsWord],
        upvals: &[u32],
    ) -> Result<JsWord, JsTrap> {
        let proto_oid = self.ensure_generator_proto()?;
        let gen_w = self.alloc_obj_with_proto(None, Some(proto_oid), false, false)?;
        if let Some(oid) = gen_w.as_obj_id() {
            self.gen_states.insert(
                oid,
                GenState::Start {
                    proto_id,
                    this_val,
                    args: args.to_vec(),
                    upvals: upvals.to_vec(),
                },
            );
        }
        Ok(gen_w)
    }

    #[inline(never)]
    fn suspend_generator_frame_idx(&mut self, idx: usize) -> Result<JsWord, JsTrap> {
        let Some((yield_dst, yielded_val)) = self.pending_yield.take() else {
            return Ok(JsWord::UNDEFINED);
        };
        let frame = self.capture_suspended_frame_at(idx, yield_dst, 0);
        self.pending_yielded_frame = Some(frame);
        Ok(yielded_val)
    }

    #[inline(never)]
    fn setup_gen_frame(&mut self) -> Result<JsCallFrame, JsTrap> {
        let Some(mode) = self.pending_resume_gen.take() else {
            return Err(JsTrap::RuntimeError("missing pending generator mode".to_string()));
        };
        match mode {
            GenExecMode::Start { proto_id, this_val, args, upvals } => {
                self.prepare_call_frame(proto_id, this_val, &args, &upvals, 0, None)
            }
            GenExecMode::Resume { frame, is_throw, val } => {
                self.restore_suspended_frame(frame, is_throw, val, false)
            }
        }
    }

    #[inline(never)]
    pub(crate) fn make_iter_result(&mut self, value: JsWord, done: bool) -> Result<JsWord, JsTrap> {
        let res = self.alloc_obj(None)?;
        self.set_obj_prop_name(res, "value", value)?;
        self.set_obj_prop_name(res, "done", JsWord::from_bool(done))?;
        Ok(res)
    }

    #[inline(never)]
    fn finish_completed_gen_step(&mut self, kind: u8, arg: JsWord) -> Result<JsWord, JsTrap> {
        match kind {
            1 => self.make_iter_result(arg, true),
            2 => {
                self.last_exc = arg;
                Err(JsTrap::RuntimeError(self.format_thrown_word(arg)))
            }
            _ => self.make_iter_result(JsWord::UNDEFINED, true),
        }
    }

    #[inline(never)]
    fn finish_running_gen_step(
        &mut self,
        oid: u32,
        proto_id: u32,
        this_val: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let res = self.exec_frame(proto_id, this_val, &[], &[], doc);
        match res {
            Ok(val) => {
                if let Some(frame) = self.pending_yielded_frame.take() {
                    self.gen_states.insert(oid, GenState::Suspended(frame));
                    self.make_iter_result(val, false)
                } else {
                    self.gen_states.insert(oid, GenState::Completed);
                    self.make_iter_result(val, true)
                }
            }
            Err(trap) => {
                self.pending_yield = None;
                self.pending_yielded_frame = None;
                self.pending_resume_gen = None;
                self.gen_states.insert(oid, GenState::Completed);
                Err(trap)
            }
        }
    }

    #[inline(never)]
    pub(crate) fn run_generator_step(
        &mut self,
        this_val: JsWord,
        kind: u8,
        arg: JsWord,
        doc: Option<&mut Document>,
        defer: Option<&mut Option<PendingFramePush>>,
    ) -> Result<JsWord, JsTrap> {
        let Some(oid) = this_val.as_obj_id() else {
            return Err(JsTrap::TypeError("Generator method called on non-object".to_string()));
        };
        let Some(state) = self.gen_states.remove(&oid) else {
            return Err(JsTrap::TypeError(
                "Generator method called on non-generator".to_string(),
            ));
        };
        match state {
            GenState::Executing => {
                self.gen_states.insert(oid, GenState::Executing);
                Err(JsTrap::TypeError("Generator is already executing".to_string()))
            }
            GenState::Completed => {
                self.gen_states.insert(oid, GenState::Completed);
                self.finish_completed_gen_step(kind, arg)
            }
            GenState::Start { proto_id, this_val: gen_this, args, upvals } => {
                if kind != 0 {
                    self.gen_states.insert(oid, GenState::Completed);
                    return self.finish_completed_gen_step(kind, arg);
                }
                self.gen_states.insert(oid, GenState::Executing);
                let mode = GenExecMode::Start {
                    proto_id,
                    this_val: gen_this,
                    args,
                    upvals,
                };
                if let Some(d) = defer {
                    *d = Some(PendingFramePush {
                        proto_id,
                        this_val: gen_this,
                        args: crate::reg_vm_ops::SmallCallArgs::from_slice(&[]),
                        upvals: Vec::new(),
                        new_call_inst: None,
                        gen_step: Some((oid, mode)),
                    });
                    return Ok(JsWord::UNDEFINED);
                }
                self.pending_resume_gen = Some(mode);
                self.finish_running_gen_step(oid, proto_id, gen_this, doc)
            }
            GenState::Suspended(frame) => {
                if kind == 1 {
                    self.gen_states.insert(oid, GenState::Completed);
                    return self.make_iter_result(arg, true);
                }
                let proto_id = frame.proto_id;
                self.gen_states.insert(oid, GenState::Executing);
                let mode = GenExecMode::Resume {
                    frame,
                    is_throw: kind == 2,
                    val: arg,
                };
                if let Some(d) = defer {
                    *d = Some(PendingFramePush {
                        proto_id,
                        this_val: JsWord::UNDEFINED,
                        args: crate::reg_vm_ops::SmallCallArgs::from_slice(&[]),
                        upvals: Vec::new(),
                        new_call_inst: None,
                        gen_step: Some((oid, mode)),
                    });
                    return Ok(JsWord::UNDEFINED);
                }
                self.pending_resume_gen = Some(mode);
                self.finish_running_gen_step(oid, proto_id, JsWord::UNDEFINED, doc)
            }
        }
    }

    #[inline(never)]
    fn prepare_call_frame(
        &mut self,
        proto_id: u32,
        this_val: JsWord,
        args: &[JsWord],
        upvals: &[u32],
        ret_dst: u8,
        new_call_inst: Option<(JsWord, JsWord)>,
    ) -> Result<JsCallFrame, JsTrap> {
        if self.protos.get(proto_id as usize).is_some_and(|p| p.code.ops.is_empty()) {
            let pbase = self.protos.len() as u32;
            crate::reg_compiler::ensure_proto_compiled(self, proto_id)?;
            if !self.module_proto_ranges.is_empty() {
                if let Some(spec_id) = self.module_spec_id_for_proto(proto_id) {
                    let pend = self.protos.len() as u32;
                    if pend > pbase {
                        self.module_proto_ranges.push((pbase, pend, spec_id));
                    }
                }
            }
        }
        let code = self
            .protos
            .get(proto_id as usize)
            .ok_or_else(|| JsTrap::RuntimeError("bad proto".to_string()))?
            .code
            .clone();
        let prev_module_spec_id = self.current_module_spec_id;
        if !self.module_proto_ranges.is_empty() {
            self.current_module_spec_id = self.module_spec_id_for_proto(proto_id);
        }
        self.fuel_used = self.fuel_used.saturating_add(1);
        self.call_depth = self.call_depth.saturating_add(1);
        let bound_this = if !code.is_strict && this_val.is_nullish() {
            JsWord::from_host(HostBuiltin::Window)
        } else {
            this_val
        };
        let reg_len = usize::from(code.reg_count)
            .saturating_add(2)
            .max(if code.ops.len() <= 8 { 16 } else { 1 })
            .min(256);
        let prev_vsp = self.vsp;
        let prev_upval_top = self.upval_root_stack.len();
        let prev_open_top = self.frame_open_upvals.len();
        let args_base = prev_vsp;
        let args_len = args.len();
        let reg_base = args_base.saturating_add(args_len);
        let new_vsp = reg_base.saturating_add(reg_len);
        if self.value_stack.len() < new_vsp {
            self.value_stack.resize(new_vsp, JsWord::UNDEFINED);
        } else {
            self.value_stack[reg_base..new_vsp].fill(JsWord::UNDEFINED);
        }
        if args_len > 0 {
            self.value_stack[args_base..reg_base].copy_from_slice(args);
        }
        self.value_stack[reg_base] = bound_this;
        let copy_params = usize::from(code.param_count).min(reg_len.saturating_sub(1));
        for (i, &arg) in args.iter().take(copy_params).enumerate() {
            self.value_stack[reg_base.saturating_add(1).saturating_add(i)] = arg;
        }
        self.vsp = new_vsp;
        let upval_base = prev_upval_top;
        let upval_len = upvals.len();
        if upval_len > 0 {
            self.upval_root_stack.extend_from_slice(upvals);
        }
        let open_base = prev_open_top;
        if self.probe_enabled && self.vsp > self.probe.max_vsp {
            self.probe.max_vsp = self.vsp;
        }
        Ok(JsCallFrame {
            proto_id,
            code,
            prev_module_spec_id,
            prev_vsp,
            prev_upval_top,
            prev_open_top,
            args_base,
            args_len,
            reg_base,
            reg_len,
            upval_base,
            upval_len,
            open_base,
            try_stack: Vec::new(),
            pc: 0,
            ret_prom_id: None,
            early_reject_val: None,
            ret_dst,
            new_call_inst,
            gen_oid: None,
        })
    }

    #[cold]
    #[inline(never)]
    fn finish_async_early_reject(
        &mut self,
        ret_prom_id: Option<u32>,
        err_w: JsWord,
    ) -> Result<JsWord, JsTrap> {
        if let Some(rpid) = ret_prom_id {
            self.settle_promise(rpid, true, err_w)
                .map(|()| JsWord::from_prom_id(rpid))
        } else {
            self.make_rejected_promise(err_w)
        }
    }

    #[cold]
    #[inline(never)]
    fn finish_async_return(
        &mut self,
        ret_prom_id: Option<u32>,
        val: JsWord,
        fuel: &mut u64,
        max_fuel: u64,
    ) -> Result<JsWord, JsTrap> {
        self.fuel_used = max_fuel.saturating_sub(*fuel);
        let res = if let Some(rpid) = ret_prom_id {
            self.settle_promise(rpid, false, val)
                .map(|()| JsWord::from_prom_id(rpid))
        } else {
            self.make_resolved_promise(val)
        };
        *fuel = max_fuel.saturating_sub(self.fuel_used);
        res
    }

    #[cold]
    #[inline(never)]
    fn handle_frame_trap_idx(
        &mut self,
        idx: usize,
        op_u8: u8,
        trap: JsTrap,
        fuel: &mut u64,
        max_fuel: u64,
    ) -> Result<Option<JsWord>, JsTrap> {
        let (is_async, reg_base, open_base, ret_prom_id) = {
            let st = &self.call_frames[idx];
            (st.code.is_async, st.reg_base, st.open_base, st.ret_prom_id)
        };
        let eff_trap = if matches!(trap, JsTrap::DynamicCodeForbidden)
            && (self.catch_depth > 0 || is_async)
        {
            self.blocked_traps.push(trap);
            let msg_w = self.alloc_str(
                "Dynamic code evaluation is blocked by Content Security Policy".to_string(),
            );
            let err_obj = self.alloc_error_obj("EvalError", &[msg_w]).unwrap_or(msg_w);
            self.last_exc = err_obj;
            JsTrap::RuntimeError(
                "EvalError: Dynamic code evaluation is blocked by Content Security Policy"
                    .to_string(),
            )
        } else {
            trap
        };
        let mut try_stack = std::mem::take(&mut self.call_frames[idx].try_stack);
        let catch_res = self.try_catch_pc(op_u8, &eff_trap, &mut try_stack);
        self.call_frames[idx].try_stack = try_stack;
        if let Some(catch_pc) = catch_res {
            self.call_frames[idx].pc = catch_pc;
            return Ok(None);
        }
        if is_async && is_catchable(&eff_trap) {
            if open_base < self.frame_open_upvals.len() {
                self.flush_open_upvals_stack(reg_base, open_base);
            }
            let err_w = self.trap_err_word(&eff_trap);
            self.last_exc = JsWord::UNDEFINED;
            self.fuel_used = max_fuel.saturating_sub(*fuel);
            let rej = if let Some(rpid) = ret_prom_id {
                self.settle_promise(rpid, true, err_w)
                    .map(|()| JsWord::from_prom_id(rpid))
            } else {
                self.make_rejected_promise(err_w)
            };
            *fuel = max_fuel.saturating_sub(self.fuel_used);
            return rej.map(Some);
        }
        Err(eff_trap)
    }

    #[cold]
    #[inline(never)]
    fn concat_two_strings(&mut self, ls: u32, rs: u32) -> JsWord {
        let s1 = self.strings.get(ls as usize).map_or("", String::as_str);
        let s2 = self.strings.get(rs as usize).map_or("", String::as_str);
        let mut out = String::with_capacity(s1.len() + s2.len());
        out.push_str(s1);
        out.push_str(s2);
        self.alloc_str(out)
    }

    pub(crate) fn resume_suspended_frame(
        &mut self,
        frame_id: u32,
        is_reject: bool,
        val: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        self.pending_resume_frame = Some((frame_id, is_reject, val));
        let _ = self.exec_frame(0, JsWord::UNDEFINED, &[], &[], doc)?;
        Ok(())
    }

    #[cfg_attr(debug_assertions, inline(never))]
    fn try_exec_get_prop_ic(
        &mut self,
        proto_id: u32,
        code: &crate::reg_bytecode::RegProtoCode,
        reg_base: usize,
        reg_len: usize,
        pc: &mut usize,
        inst: crate::reg_bytecode::Inst,
        op_u8: u8,
    ) -> bool {
        let a = inst.a();
        let is_wide = op_u8 >= 66;
        let optional = op_u8 == 43 || op_u8 == 68;
        let obj = self.get_r(reg_base, reg_len, inst.b());
        if optional && obj.is_nullish() {
            self.set_r(reg_base, reg_len, a, JsWord::UNDEFINED);
            if is_wide {
                *pc = pc.saturating_add(1);
            }
            return true;
        }
        let site_idx = if is_wide {
            code.ops.get(*pc).map_or(0, |i| i.0 as usize)
        } else {
            inst.c()
        };
        if let Some(oid) = obj.as_obj_id() {
            if !self.accessor_oids.contains(&oid) && !self.proxy_targets.contains_key(&oid) {
                let hit = self
                    .protos
                    .get(proto_id as usize)
                    .and_then(|p| p.prop_sites.get(site_idx))
                    .and_then(|site| {
                        let sym = site.sym;
                        self.objects.get(oid as usize).and_then(|o| {
                            if let Some(slot_idx) = site.ic.lookup(o.shape.0) {
                                o.slots
                                    .get(usize::from(slot_idx))
                                    .copied()
                                    .map(|v| (true, v, 0u32, slot_idx))
                            } else if sym != self.sym_dunder_proto
                                && sym != self.sym_constructor
                                && sym != self.sym_prototype
                                && sym != self.sym_css_text
                            {
                                self.shapes.lookup(o.shape, sym).map(|slot_idx| {
                                    let v = o
                                        .slots
                                        .get(usize::from(slot_idx))
                                        .copied()
                                        .unwrap_or(JsWord::UNDEFINED);
                                    (false, v, o.shape.0, slot_idx)
                                })
                            } else {
                                None
                            }
                        })
                    });
                if let Some((is_hit, v, shape_id, slot_idx)) = hit {
                    if is_hit {
                        self.record_prop_ic_hit(proto_id, site_idx);
                    } else {
                        self.record_prop_ic_insert(proto_id, site_idx, shape_id, slot_idx);
                    }
                    self.set_r(reg_base, reg_len, a, v);
                    if is_wide {
                        *pc = pc.saturating_add(1);
                    }
                    return true;
                }
            }
        } else if let Some(site) = self
            .protos
            .get(proto_id as usize)
            .and_then(|p| p.prop_sites.get(site_idx))
        {
            if site.sym == self.sym_length {
                if let Some(aid) = obj.as_arr_id() {
                    let len = self.arrays.get(aid as usize).map_or(0, Vec::len);
                    self.set_r(reg_base, reg_len, a, JsWord::from_int(len as i32));
                    if is_wide {
                        *pc = pc.saturating_add(1);
                    }
                    return true;
                }
                if let Some(sid) = obj.as_str_id() {
                    if !self.sym_descs.contains_key(&sid) {
                        let len = self
                            .strings
                            .get(sid as usize)
                            .map_or(0, |s| s.chars().count());
                        self.set_r(reg_base, reg_len, a, JsWord::from_int(len as i32));
                        if is_wide {
                            *pc = pc.saturating_add(1);
                        }
                        return true;
                    }
                }
            }
        }
        false
    }

    #[cfg_attr(debug_assertions, inline(never))]
    fn try_exec_set_prop_ic(
        &mut self,
        proto_id: u32,
        code: &crate::reg_bytecode::RegProtoCode,
        reg_base: usize,
        reg_len: usize,
        pc: &mut usize,
        inst: crate::reg_bytecode::Inst,
        op_u8: u8,
    ) -> bool {
        let a = inst.a();
        let is_wide = op_u8 == 67;
        let obj = self.get_r(reg_base, reg_len, a);
        let Some(oid) = obj.as_obj_id() else {
            return false;
        };
        if self.accessor_oids.contains(&oid)
            || self.proxy_targets.contains_key(&oid)
            || self.non_writable_oids.contains(&oid)
        {
            return false;
        }
        let site_idx = if is_wide {
            code.ops.get(*pc).map_or(0, |i| i.0 as usize)
        } else {
            inst.c()
        };
        let mut wrote = false;
        if let Some(site) = self
            .protos
            .get(proto_id as usize)
            .and_then(|p| p.prop_sites.get(site_idx))
        {
            let rhs_val = self.get_r(reg_base, reg_len, inst.b());
            let no_class_setter_base = !self.accessor_syms.contains(&site.sym.0);
            let css_id = self.css_style_class_id;
            if let Some(o) = self.objects.get_mut(oid as usize) {
                let no_class_setter =
                    (o.class_id.is_none() && o.proto.is_none()) || no_class_setter_base;
                let not_css_style = o.class_id.is_none() || o.class_id != css_id;
                if o.proto_tier == crate::nanbox::ProtoTier::UserCtor
                    && !o.frozen
                    && no_class_setter
                    && not_css_style
                {
                    if let Some(ic_slot) = site.ic.lookup(o.shape.0) {
                        if let Some(slot) = o.slots.get_mut(usize::from(ic_slot)) {
                            *slot = rhs_val;
                            wrote = true;
                        }
                    }
                }
            }
        }
        if wrote {
            self.record_prop_ic_hit(proto_id, site_idx);
            if is_wide {
                *pc = pc.saturating_add(1);
            }
            return true;
        }
        false
    }

    #[inline(never)]
    fn enter_exec_frame(
        &mut self,
        proto_id: u32,
        this_val: JsWord,
        args: &[JsWord],
        upvals: &[u32],
    ) -> Result<Option<usize>, JsTrap> {
        if self.call_depth >= self.policy.max_call_depth {
            self.pending_resume_frame = None;
            self.pending_resume_gen = None;
            return Err(JsTrap::CallDepthExceeded);
        }
        let max_fuel = self.fuel_limit;
        if self.fuel_used >= max_fuel {
            self.pending_resume_frame = None;
            self.pending_resume_gen = None;
            return Err(JsTrap::FuelExhausted);
        }
        if self.pending_resume_frame.is_none()
            && self.pending_resume_gen.is_none()
            && self
                .protos
                .get(proto_id as usize)
                .is_some_and(|p| p.code.is_generator && !p.code.is_async)
        {
            return Ok(None);
        }
        let frame = if self.pending_resume_frame.is_some() {
            self.setup_resumed_frame()?
        } else if self.pending_resume_gen.is_some() {
            self.setup_gen_frame()?
        } else {
            self.prepare_call_frame(proto_id, this_val, args, upvals, 0, None)?
        };
        let base_depth = self.call_frames.len();
        self.call_frames.push(frame);
        Ok(Some(base_depth))
    }

    #[inline(never)]
    fn pop_call_frame(&mut self) -> JsCallFrame {
        let st = self.call_frames.pop().expect("call_frames non-empty");
        let rem_catches = st.try_stack.iter().filter(|&&(_, is_catch)| is_catch).count() as u32;
        self.catch_depth = self.catch_depth.saturating_sub(rem_catches);
        self.call_depth = self.call_depth.saturating_sub(1);
        self.vsp = st.prev_vsp;
        self.upval_root_stack.truncate(st.prev_upval_top);
        self.frame_open_upvals.truncate(st.prev_open_top);
        self.current_module_spec_id = st.prev_module_spec_id;
        if let Some((_, prev_nt)) = st.new_call_inst {
            self.current_new_target = prev_nt;
        }
        st
    }

    #[inline(never)]
    fn drain_frames_to_base(&mut self, base_depth: usize) {
        while self.call_frames.len() > base_depth {
            let st = self.pop_call_frame();
            if let Some(oid) = st.gen_oid {
                self.gen_states.insert(oid, GenState::Completed);
            }
        }
    }

    #[inline(never)]
    fn finish_popped_return(
        &mut self,
        base_depth: usize,
        res: Result<JsWord, JsTrap>,
    ) -> FrameStep {
        let popped = self.pop_call_frame();
        let has_caller = self.call_frames.len() > base_depth;
        let out_res = if let Some(oid) = popped.gen_oid {
            match res {
                Ok(val) => {
                    if has_caller {
                        let (rb, rl) = {
                            let c = &self.call_frames[self.call_frames.len() - 1];
                            (c.reg_base, c.reg_len)
                        };
                        self.set_r(rb, rl, usize::from(popped.ret_dst), val);
                    }
                    if let Some(frame) = self.pending_yielded_frame.take() {
                        self.gen_states.insert(oid, GenState::Suspended(frame));
                        self.make_iter_result(val, false)
                    } else {
                        self.gen_states.insert(oid, GenState::Completed);
                        self.make_iter_result(val, true)
                    }
                }
                Err(trap) => {
                    self.pending_yield = None;
                    self.pending_yielded_frame = None;
                    self.pending_resume_gen = None;
                    self.gen_states.insert(oid, GenState::Completed);
                    Err(trap)
                }
            }
        } else {
            res.map(|val| {
                if let Some((inst, _)) = popped.new_call_inst {
                    if crate::reg_vm_call::is_obj_override(val) { val } else { inst }
                } else {
                    val
                }
            })
        };
        if has_caller {
            match out_res {
                Ok(v) => {
                    let caller_idx = self.call_frames.len() - 1;
                    let (reg_base, reg_len, open_base) = {
                        let c = &self.call_frames[caller_idx];
                        (c.reg_base, c.reg_len, c.open_base)
                    };
                    if open_base < self.frame_open_upvals.len() {
                        self.reload_open_upvals_stack(reg_base, open_base);
                    }
                    self.set_r(reg_base, reg_len, usize::from(popped.ret_dst), v);
                    FrameStep::Continue
                }
                Err(e) => {
                    self.drain_frames_to_base(base_depth);
                    FrameStep::Done(Err(e))
                }
            }
        } else {
            FrameStep::Done(out_res)
        }
    }

    #[cold]
    #[inline(never)]
    fn unwind_call_frames(
        &mut self,
        base_depth: usize,
        op_u8: u8,
        mut trap: JsTrap,
        fuel: &mut u64,
        max_fuel: u64,
    ) -> FrameStep {
        while self.call_frames.len() > base_depth {
            let top_idx = self.call_frames.len() - 1;
            match self.handle_frame_trap_idx(top_idx, op_u8, trap, fuel, max_fuel) {
                Ok(None) => {
                    let (reg_base, open_base) = {
                        let st = &self.call_frames[top_idx];
                        (st.reg_base, st.open_base)
                    };
                    if open_base < self.frame_open_upvals.len() {
                        self.reload_open_upvals_stack(reg_base, open_base);
                    }
                    return FrameStep::Continue;
                }
                Ok(Some(w)) => {
                    return self.finish_popped_return(base_depth, Ok(w));
                }
                Err(next_trap) => {
                    let (reg_base, open_base) = {
                        let st = &self.call_frames[top_idx];
                        (st.reg_base, st.open_base)
                    };
                    if open_base < self.frame_open_upvals.len() {
                        self.flush_open_upvals_stack(reg_base, open_base);
                    }
                    let popped = self.pop_call_frame();
                    if let Some(oid) = popped.gen_oid {
                        self.pending_yield = None;
                        self.pending_yielded_frame = None;
                        self.pending_resume_gen = None;
                        self.gen_states.insert(oid, GenState::Completed);
                    }
                    if self.call_frames.len() > base_depth && is_catchable(&next_trap) {
                        trap = next_trap;
                        continue;
                    }
                    self.drain_frames_to_base(base_depth);
                    return FrameStep::Done(Err(next_trap));
                }
            }
        }
        FrameStep::Done(Err(trap))
    }

    #[inline(never)]
    fn push_pending_call_frame(
        &mut self,
        base_depth: usize,
        op_u8: u8,
        pending: PendingFramePush,
        dst_reg: u8,
        fuel: &mut u64,
        max_fuel: u64,
    ) -> FrameStep {
        if self.call_depth >= self.policy.max_call_depth {
            if let Some((_, prev_nt)) = pending.new_call_inst {
                self.current_new_target = prev_nt;
            }
            if let Some((oid, _)) = pending.gen_step {
                self.gen_states.insert(oid, GenState::Completed);
            }
            return self.unwind_call_frames(
                base_depth,
                op_u8,
                JsTrap::CallDepthExceeded,
                fuel,
                max_fuel,
            );
        }
        self.fuel_used = max_fuel.saturating_sub(*fuel);
        if self.fuel_used >= max_fuel {
            if let Some((_, prev_nt)) = pending.new_call_inst {
                self.current_new_target = prev_nt;
            }
            if let Some((oid, _)) = pending.gen_step {
                self.gen_states.insert(oid, GenState::Completed);
            }
            let top_idx = self.call_frames.len() - 1;
            let pid = self.call_frames[top_idx].proto_id;
            let code = self.call_frames[top_idx].code.clone();
            let trap_pc = self.call_frames[top_idx].pc.saturating_sub(1);
            self.record_cold_fuel_trace(pid, &code, trap_pc, trap_pc, op_u8);
            self.drain_frames_to_base(base_depth);
            return FrameStep::Done(Err(JsTrap::FuelExhausted));
        }
        let frame_res = if let Some((oid, mode)) = pending.gen_step {
            self.pending_resume_gen = Some(mode);
            let res = self.setup_gen_frame().map(|mut f| {
                f.ret_dst = dst_reg;
                f.gen_oid = Some(oid);
                f
            });
            if res.is_err() {
                self.gen_states.insert(oid, GenState::Completed);
            }
            res
        } else {
            self.prepare_call_frame(
                pending.proto_id,
                pending.this_val,
                pending.args.as_slice(),
                &pending.upvals,
                dst_reg,
                pending.new_call_inst,
            )
        };
        match frame_res {
            Ok(frame) => {
                self.call_frames.push(frame);
                *fuel = max_fuel.saturating_sub(self.fuel_used);
                FrameStep::Continue
            }
            Err(trap) => {
                if let Some((_, prev_nt)) = pending.new_call_inst {
                    self.current_new_target = prev_nt;
                }
                self.unwind_call_frames(base_depth, op_u8, trap, fuel, max_fuel)
            }
        }
    }

    #[inline(never)]
    fn step_top_call_frame(
        &mut self,
        base_depth: usize,
        mut doc: Option<&mut Document>,
        fuel: &mut u64,
        max_fuel: u64,
    ) -> FrameStep {
        let top_idx = self.call_frames.len() - 1;
        if let Some(err_w) = self.call_frames[top_idx].early_reject_val {
            let rpid = self.call_frames[top_idx].ret_prom_id;
            let res = self.finish_async_early_reject(rpid, err_w);
            return self.finish_popped_return(base_depth, res);
        }
        let (
            proto_id,
            code,
            reg_base,
            reg_len,
            upval_base,
            upval_len,
            args_base,
            args_len,
            open_base,
            mut pc,
            ret_prom_id,
        ) = {
            let st = &self.call_frames[top_idx];
            (
                st.proto_id,
                st.code.clone(),
                st.reg_base,
                st.reg_len,
                st.upval_base,
                st.upval_len,
                st.args_base,
                st.args_len,
                st.open_base,
                st.pc,
                st.ret_prom_id,
            )
        };
        let mut op_tick: u32 = 0;
        loop {
            let Some(&inst) = code.ops.get(pc) else {
                self.call_frames[top_idx].pc = pc;
                let res = if code.is_async {
                    self.finish_async_return(ret_prom_id, JsWord::UNDEFINED, fuel, max_fuel)
                } else {
                    Ok(JsWord::UNDEFINED)
                };
                return self.finish_popped_return(base_depth, res);
            };
            let prev_pc = pc;
            pc = pc.saturating_add(1);
            let op_u8 = inst.op_u8();
            let a = inst.a();
            if self.probe_enabled {
                self.probe.ops_executed = self.probe.ops_executed.saturating_add(1);
            }
            if op_u8 == RegOp::ForLoopRange as u8 {
                if *fuel == 0 {
                    self.fuel_used = max_fuel;
                    self.record_cold_fuel_trace(proto_id, &code, prev_pc, prev_pc, op_u8);
                    self.drain_frames_to_base(base_depth);
                    return FrameStep::Done(Err(JsTrap::FuelExhausted));
                }
                *fuel = fuel.saturating_sub(1);
                let lim = self.get_r(reg_base, reg_len, inst.b());
                let cur = self.get_r(reg_base, reg_len, a);
                if let (Some(iv), Some(lv)) = (cur.as_int(), lim.as_int()) {
                    let next = iv.wrapping_add(1);
                    self.set_r(reg_base, reg_len, a, JsWord::from_int(next));
                    if next < lv {
                        pc = pc.saturating_sub(inst.c().saturating_add(1));
                    }
                    continue;
                }
                let next_f = cur.to_num_lossy() + 1.0;
                self.set_r(reg_base, reg_len, a, JsWord::from_f64(next_f));
                if next_f < lim.to_num_lossy() {
                    pc = pc.saturating_sub(inst.c().saturating_add(1));
                }
                continue;
            }
            op_tick = op_tick.wrapping_add(1);
            if (op_tick & 31) == 0 {
                if *fuel == 0 {
                    self.fuel_used = max_fuel;
                    self.record_cold_fuel_trace(proto_id, &code, prev_pc, prev_pc, op_u8);
                    self.drain_frames_to_base(base_depth);
                    return FrameStep::Done(Err(JsTrap::FuelExhausted));
                }
                *fuel = fuel.saturating_sub(1);
            }
            if op_u8 == RegOp::AddInt as u8 || op_u8 == RegOp::AddNum as u8 {
                let l = self.get_r(reg_base, reg_len, inst.b());
                let r = self.get_r(reg_base, reg_len, inst.c());
                if let (Some(li), Some(ri)) = (l.as_int(), r.as_int()) {
                    let v = li.checked_add(ri).map_or_else(
                        || JsWord::from_f64(f64::from(li) + f64::from(ri)),
                        JsWord::from_int,
                    );
                    self.set_r(reg_base, reg_len, a, v);
                    continue;
                }
                if l.is_number() && r.is_number() {
                    let sum = l.to_num_lossy() + r.to_num_lossy();
                    self.set_r(reg_base, reg_len, a, JsWord::from_f64(sum));
                    continue;
                }
                if let (Some(ls), Some(rs)) = (l.as_str_id(), r.as_str_id()) {
                    if !self.sym_descs.contains_key(&ls) && !self.sym_descs.contains_key(&rs) {
                        let w = self.concat_two_strings(ls, rs);
                        self.set_r(reg_base, reg_len, a, w);
                        continue;
                    }
                }
            }
            if op_u8 == RegOp::Return as u8 {
                if open_base < self.frame_open_upvals.len() {
                    self.flush_open_upvals_stack(reg_base, open_base);
                }
                let val = self.get_r(reg_base, reg_len, a);
                self.call_frames[top_idx].pc = pc;
                let res = if code.is_async {
                    self.finish_async_return(ret_prom_id, val, fuel, max_fuel)
                } else {
                    Ok(val)
                };
                return self.finish_popped_return(base_depth, res);
            }
            match op_u8 {
                0 => {
                    let v = code
                        .consts
                        .get(inst.bx())
                        .copied()
                        .unwrap_or(JsWord::UNDEFINED);
                    self.set_r(reg_base, reg_len, a, v);
                    continue;
                }
                1 => {
                    self.set_r(reg_base, reg_len, a, JsWord::from_int(inst.sbx()));
                    continue;
                }
                2 => {
                    let v = match inst.b() {
                        1 => JsWord::NULL,
                        2 => JsWord::FALSE,
                        3 => JsWord::TRUE,
                        4 => self.current_new_target,
                        5 => match self.current_import_meta_object() {
                            Ok(obj) => obj,
                            Err(t) => {
                                self.call_frames[top_idx].pc = pc;
                                return self.unwind_call_frames(
                                    base_depth, op_u8, t, fuel, max_fuel,
                                );
                            }
                        },
                        _ => JsWord::UNDEFINED,
                    };
                    self.set_r(reg_base, reg_len, a, v);
                    continue;
                }
                3 => {
                    let rb = self.get_r(reg_base, reg_len, inst.b());
                    self.set_r(reg_base, reg_len, a, rb);
                    continue;
                }
                4 => {
                    let sym = code.syms.get(inst.bx()).copied().unwrap_or(SymId(0));
                    if let Some(&val) = self.globals.get(&sym) {
                        self.set_r(reg_base, reg_len, a, val);
                        continue;
                    }
                }
                6 => {
                    let bx = inst.bx();
                    let v = if bx < upval_len {
                        self.upval_root_stack
                            .get(upval_base.saturating_add(bx))
                            .and_then(|&uid| self.upvals.get(uid as usize).copied())
                            .unwrap_or(JsWord::UNDEFINED)
                    } else {
                        JsWord::UNDEFINED
                    };
                    self.set_r(reg_base, reg_len, a, v);
                    continue;
                }
                7 => {
                    let bx = inst.bx();
                    if bx < upval_len {
                        if let Some(&uid) = self
                            .upval_root_stack
                            .get(upval_base.saturating_add(bx))
                        {
                            let va = self.get_r(reg_base, reg_len, a);
                            if let Some(slot) = self.upvals.get_mut(uid as usize) {
                                *slot = va;
                            }
                        }
                    }
                    continue;
                }
                24 | 25 => {
                    let l = self.get_r(reg_base, reg_len, inst.b());
                    let r = self.get_r(reg_base, reg_len, inst.c());
                    let eq = self.strict_eq(l, r);
                    let res_b = if op_u8 == 24 { eq } else { !eq };
                    self.set_r(reg_base, reg_len, a, JsWord::from_bool(res_b));
                    continue;
                }
                31 => {
                    let rb = self.get_r(reg_base, reg_len, inst.b());
                    let not_b = JsWord::from_bool(!self.is_truthy(rb));
                    self.set_r(reg_base, reg_len, a, not_b);
                    continue;
                }
                34 | 35 | 36 | 37 => {
                    let take = match op_u8 {
                        34 => true,
                        35 => !self.is_truthy(self.get_r(reg_base, reg_len, a)),
                        36 => self.is_truthy(self.get_r(reg_base, reg_len, a)),
                        _ => self.get_r(reg_base, reg_len, a).is_nullish(),
                    };
                    if take {
                        pc = ((pc as i32) + inst.sbx()) as usize;
                        if pc < prev_pc {
                            if *fuel == 0 {
                                self.fuel_used = max_fuel;
                                self.record_cold_fuel_trace(
                                    proto_id, &code, pc, prev_pc, op_u8,
                                );
                                self.drain_frames_to_base(base_depth);
                                return FrameStep::Done(Err(JsTrap::FuelExhausted));
                            }
                            *fuel = fuel.saturating_sub(1);
                        }
                    }
                    continue;
                }
                41 | 43 | 66 | 68 => {
                    if self.try_exec_get_prop_ic(
                        proto_id, &code, reg_base, reg_len, &mut pc, inst, op_u8,
                    ) {
                        continue;
                    }
                }
                42 | 67 => {
                    if self.try_exec_set_prop_ic(
                        proto_id, &code, reg_base, reg_len, &mut pc, inst, op_u8,
                    ) {
                        continue;
                    }
                }
                _ => {}
            }
            self.fuel_used = max_fuel.saturating_sub(*fuel);
            if self.probe_enabled {
                self.probe.slow_ops_executed = self.probe.slow_ops_executed.saturating_add(1);
            }
            if Self::op_can_alloc(op_u8)
                && self.heap_len() >= self.gc.effective_threshold(self.policy.max_heap_objects)
            {
                self.maybe_collect_garbage_in_frame();
            }
            self.call_frames[top_idx].pc = pc;
            let mut try_stack = std::mem::take(&mut self.call_frames[top_idx].try_stack);
            let mut suspend_prom: Option<(u32, u8)> = None;
            let mut push_frame: Option<(PendingFramePush, u8)> = None;
            let mut fx = FrameExec {
                proto_id,
                code: &code,
                reg_base,
                reg_len,
                upval_base,
                upval_len,
                args_base,
                args_len,
                open_base,
                pc: &mut pc,
                try_stack: &mut try_stack,
                suspend_prom: &mut suspend_prom,
                push_frame: &mut push_frame,
            };
            let step = self.exec_slow_op(inst, &mut fx, doc.as_deref_mut());
            self.call_frames[top_idx].pc = pc;
            self.call_frames[top_idx].try_stack = try_stack;
            *fuel = max_fuel.saturating_sub(self.fuel_used);
            if let Some((awaited_pid, await_dst)) = suspend_prom {
                self.fuel_used = max_fuel.saturating_sub(*fuel);
                let res = self.suspend_async_frame_idx(top_idx, await_dst, awaited_pid);
                return self.finish_popped_return(base_depth, res);
            }
            if self.pending_yield.is_some() {
                self.fuel_used = max_fuel.saturating_sub(*fuel);
                let res = self.suspend_generator_frame_idx(top_idx);
                return self.finish_popped_return(base_depth, res);
            }
            if let Err(trap) = step {
                return self.unwind_call_frames(base_depth, op_u8, trap, fuel, max_fuel);
            }
            if let Some((pending, dst_reg)) = push_frame {
                return self.push_pending_call_frame(
                    base_depth, op_u8, pending, dst_reg, fuel, max_fuel,
                );
            }
            if Self::op_can_alloc(op_u8) {
                self.maybe_collect_garbage_in_frame();
            }
            if !self.node_proto_consts_synced
                && matches!(op_u8, 41 | 43 | 45 | 66 | 68)
            {
                self.maybe_sync_node_proto_consts();
            }
            if pc < prev_pc {
                if *fuel == 0 {
                    self.fuel_used = max_fuel;
                    self.record_cold_fuel_trace(proto_id, &code, pc, prev_pc, op_u8);
                    self.drain_frames_to_base(base_depth);
                    return FrameStep::Done(Err(JsTrap::FuelExhausted));
                }
                *fuel = fuel.saturating_sub(1);
            }
        }
    }

    pub(crate) fn exec_frame(
        &mut self,
        proto_id: u32,
        this_val: JsWord,
        args: &[JsWord],
        upvals: &[u32],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let Some(base_depth) = self.enter_exec_frame(proto_id, this_val, args, upvals)? else {
            return self.alloc_generator_obj(proto_id, this_val, args, upvals);
        };
        let max_fuel = self.fuel_limit;
        let mut fuel = max_fuel.saturating_sub(self.fuel_used);
        let res = loop {
            match self.step_top_call_frame(base_depth, doc.as_deref_mut(), &mut fuel, max_fuel) {
                FrameStep::Continue => {}
                FrameStep::Done(r) => break r,
            }
        };
        self.fuel_used = max_fuel.saturating_sub(fuel);
        res
    }

    pub(crate) fn trap_err_word(&mut self, trap: &JsTrap) -> JsWord {
        if self.last_exc != JsWord::UNDEFINED {
            self.last_exc
        } else {
            self.alloc_str(format!("{trap:?}"))
        }
    }

    fn try_catch_pc(&mut self, op_u8: u8, trap: &JsTrap, try_stack: &mut Vec<(usize, bool)>) -> Option<usize> {
        if !is_catchable(trap) {
            return None;
        }
        let (catch_pc, is_catch) = try_stack.pop()?;
        if is_catch {
            self.catch_depth = self.catch_depth.saturating_sub(1);
        }
        if op_u8 != RegOp::Throw as u8
            && !(matches!(trap, JsTrap::RuntimeError(_)) && self.last_exc != JsWord::UNDEFINED)
        {
            self.last_exc = self.alloc_str(format!("{trap:?}"));
        }
        Some(catch_pc)
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn record_cold_drain_trace(&mut self, cb: Option<JsWord>, label: &str) {
        if self.fuel_trace.is_some() {
            return;
        }
        let pid = cb
            .and_then(|w| w.as_func_id())
            .and_then(|fid| self.closures.get(fid as usize))
            .map_or(0, |cl| cl.proto_id);
        let op_summary = self
            .protos
            .get(pid as usize)
            .map(|p| Self::format_cold_loop_summary(&p.code.ops, 0, p.code.ops.len().saturating_sub(1), 0))
            .unwrap_or_default();
        self.fuel_trace = Some(FuelExhaustTrace {
            proto_id: pid,
            last_backedge_pc: 0,
            hot_op_tag: RegOp::Call as u8,
            last_global_or_prop: label.to_string(),
            loop_summary: op_summary,
        });
    }

    #[cold]
    #[inline(never)]
    fn record_cold_fuel_trace(
        &mut self,
        proto_id: u32,
        code: &crate::reg_bytecode::RegProtoCode,
        head_hint_pc: usize,
        trap_pc: usize,
        op_u8: u8,
    ) {
        if self.fuel_trace.is_some() {
            return;
        }
        let ops = code.ops.as_slice();
        let (loop_head, backedge_pc) = Self::find_cold_loop_bounds(ops, head_hint_pc, trap_pc);
        let last_global_or_prop = self.extract_cold_symbol(proto_id, code, loop_head, backedge_pc, trap_pc);
        let loop_summary = Self::format_cold_loop_summary(ops, loop_head, backedge_pc, trap_pc);
        self.fuel_trace = Some(FuelExhaustTrace {
            proto_id,
            last_backedge_pc: backedge_pc,
            hot_op_tag: op_u8,
            last_global_or_prop,
            loop_summary,
        });
    }

    fn backedge_target(ops: &[crate::reg_bytecode::Inst], pc: usize) -> Option<usize> {
        let inst = ops.get(pc)?;
        let op = RegOp::from_u8(inst.op_u8())?;
        if op == RegOp::ForLoopRange {
            let next_pc = pc.saturating_add(1);
            return Some(next_pc.saturating_sub(inst.c().saturating_add(1)));
        }
        if matches!(op, RegOp::Jump | RegOp::JumpIfFalse | RegOp::JumpIfTrue | RegOp::JumpIfNullish)
            && inst.sbx() < 0
        {
            let target = ((pc.saturating_add(1) as i32) + inst.sbx()).max(0) as usize;
            return Some(target);
        }
        None
    }

    fn find_cold_loop_bounds(
        ops: &[crate::reg_bytecode::Inst],
        head_hint_pc: usize,
        trap_pc: usize,
    ) -> (usize, usize) {
        if let Some(target) = Self::backedge_target(ops, trap_pc) {
            return (target, trap_pc);
        }
        let mut i = trap_pc;
        while i < ops.len() {
            if let Some(target) = Self::backedge_target(ops, i) {
                if target <= trap_pc {
                    return (target, i);
                }
            }
            let step = ops
                .get(i)
                .and_then(|inst| RegOp::from_u8(inst.op_u8()))
                .map_or(1, |op| if op.is_wide_op() { 2 } else { 1 });
            i = i.saturating_add(step);
        }
        (head_hint_pc.min(trap_pc), trap_pc)
    }

    pub(crate) fn cold_inst_symbol(
        &self,
        proto_id: u32,
        code: &crate::reg_bytecode::RegProtoCode,
        pc: usize,
    ) -> Option<SymId> {
        let inst = code.ops.get(pc)?;
        let op = RegOp::from_u8(inst.op_u8())?;
        match op {
            RegOp::LoadGlobal | RegOp::StoreGlobal | RegOp::StoreGlobalConst | RegOp::ExportProp => {
                code.syms.get(inst.bx()).copied()
            }
            RegOp::AddGlobal => code.syms.get(inst.c()).copied(),
            RegOp::GetPropIC | RegOp::GetPropOpt | RegOp::SetPropIC => self
                .protos
                .get(proto_id as usize)
                .and_then(|p| p.prop_sites.get(inst.c()))
                .map(|s| s.sym),
            RegOp::GetPropICWide | RegOp::GetPropOptWide | RegOp::SetPropICWide => {
                let site = code.ops.get(pc.saturating_add(1)).map_or(0, |w| w.0 as usize);
                self.protos
                    .get(proto_id as usize)
                    .and_then(|p| p.prop_sites.get(site))
                    .map(|s| s.sym)
            }
            RegOp::CallMethod | RegOp::SuperMethod => {
                code.call_sites.get(inst.c()).map(|s| s.sym)
            }
            RegOp::CallMethodWide | RegOp::SuperMethodWide | RegOp::CallMethodSpread | RegOp::SuperMethodSpread => {
                let site = code.ops.get(pc.saturating_add(1)).map_or(0, |w| w.0 as usize);
                code.call_sites.get(site).map(|s| s.sym)
            }
            _ => None,
        }
    }

    fn extract_cold_symbol(
        &self,
        proto_id: u32,
        code: &crate::reg_bytecode::RegProtoCode,
        loop_head: usize,
        backedge_pc: usize,
        trap_pc: usize,
    ) -> String {
        let hi = trap_pc.min(code.ops.len().saturating_sub(1));
        for pc in (loop_head..=hi).rev() {
            if let Some(sym) = self.cold_inst_symbol(proto_id, code, pc) {
                return self.syms.resolve(sym).to_string();
            }
        }
        let end = backedge_pc.min(code.ops.len().saturating_sub(1));
        for pc in trap_pc.saturating_add(1)..=end {
            if let Some(sym) = self.cold_inst_symbol(proto_id, code, pc) {
                return self.syms.resolve(sym).to_string();
            }
        }
        String::new()
    }

    fn format_cold_loop_summary(
        ops: &[crate::reg_bytecode::Inst],
        loop_head: usize,
        backedge_pc: usize,
        trap_pc: usize,
    ) -> String {
        let mut out = String::new();
        let end = backedge_pc.min(ops.len().saturating_sub(1));
        let mut i = loop_head;
        let mut count = 0usize;
        while i <= end && count < 24 {
            if let Some(inst) = ops.get(i) {
                if !out.is_empty() {
                    out.push(' ');
                }
                let mark = if i == trap_pc { "*" } else { "" };
                if let Some(op) = RegOp::from_u8(inst.op_u8()) {
                    out.push_str(&format!("{mark}{i}:{op:?}"));
                    let step = if op.is_wide_op() { 2 } else { 1 };
                    i = i.saturating_add(step);
                } else {
                    out.push_str(&format!("{mark}{i}:?"));
                    i = i.saturating_add(1);
                }
                count = count.saturating_add(1);
            } else {
                break;
            }
        }
        out
    }
}

pub(crate) fn parse_bigint(raw: &str) -> Result<i128, JsTrap> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(0);
    }
    let (radix, body, neg) = if let Some(rest) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        (16, rest, false)
    } else if let Some(rest) = s.strip_prefix("0b").or_else(|| s.strip_prefix("0B")) {
        (2, rest, false)
    } else if let Some(rest) = s.strip_prefix("0o").or_else(|| s.strip_prefix("0O")) {
        (8, rest, false)
    } else if let Some(rest) = s.strip_prefix('-') {
        (10, rest, true)
    } else if let Some(rest) = s.strip_prefix('+') {
        (10, rest, false)
    } else {
        (10, s, false)
    };
    if body.is_empty() {
        return Err(JsTrap::TypeError(format!("Cannot convert {raw} to a BigInt")));
    }
    if neg {
        let with_sign = format!("-{body}");
        i128::from_str_radix(&with_sign, radix)
            .map_err(|_| JsTrap::TypeError(format!("Cannot convert {raw} to a BigInt")))
    } else {
        i128::from_str_radix(body, radix)
            .map_err(|_| JsTrap::TypeError(format!("Cannot convert {raw} to a BigInt")))
    }
}

pub(crate) fn is_catchable(trap: &JsTrap) -> bool {
    !matches!(
        trap,
        JsTrap::FuelExhausted | JsTrap::HeapLimitExceeded | JsTrap::DynamicCodeForbidden
            | JsTrap::PrototypePollutionBlocked | JsTrap::EgressBlocked(_)
    )
}

#[cfg(test)]
pub(crate) fn eval_ts_str(src: &str) -> String {
    let mut vm = RegVm::new(JsPolicy::default());
    let w = vm.eval_ts(src).expect("eval_ts should succeed");
    vm.format_word(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eval_str(src: &str) -> String { eval_ts_str(src) }

    #[test]
    fn test_blocker1_closure_ctor_date_error_fn_methods() {
        let mut vm = RegVm::new(JsPolicy::default());
        let res = vm.eval_ts(r#"
            function Pair(a, b) {
                this.a = a;
                this.b = b;
                this.argc = arguments.length;
            }
            function Override(v) {
                this.v = v;
                return { custom: v * 10 };
            }
            let p = new Pair(3, 4, 5);
            let o = new Override(7);
            function add(x, y) { return this.base + x + y; }
            let ctx = { base: 100 };
            let c1 = add.call(ctx, 2, 3);
            let c2 = add.apply(ctx, [4, 5]);
            let bfn = add.bind(ctx, 6);
            let c3 = bfn(7);
            let d0 = new Date(123456);
            let dnow = Date.now();
            let err = new TypeError("bad_arg");
            [
                p.a + p.b,
                p.argc,
                o.custom,
                o.v === undefined,
                c1,
                c2,
                c3,
                d0.getTime(),
                dnow > 0,
                err.name,
                err.message,
                err instanceof Error,
                err instanceof TypeError,
                parseInt("0xff", 16),
                parseFloat("3.25px"),
                encodeURIComponent("a b&c"),
                decodeURIComponent("a%20b%26c"),
                isNaN("xyz"),
                isFinite(42),
                String(99),
                Number("12"),
                Boolean(0)
            ].join("|")
        "#).expect("blocker1");
        let out = vm.format_word(res);
        assert_ne!(out, "");
        assert_ne!(out, "undefined");
        assert_eq!(
            out,
            "7|3|70|true|105|109|113|123456|true|TypeError|bad_arg|true|true|255|3.25|a%20b%26c|a b&c|true|true|99|12|false"
        );
    }

    #[test]
    fn test_blocker2_regex_escapes_and_redos_cap() {
        let mut vm = RegVm::new(JsPolicy::default());
        let ok_w = vm.eval_ts(r#"
            let re = /^https?:\/\/[^/]+\//i;
            let hit = re.test("HTTPS://Example.com/watch?v=1");
            let miss = re.test("ftp://example.com/file");
            let g = new RegExp("a(\\d+)b", "g");
            let m1 = g.exec("xxa42byya99b");
            let m2 = g.exec("xxa42byya99b");
            let esc = "\x3d" + "|" + "\u003d" + "|" + "\u{1F600}".length;
            let redos = /(a+)+$/.test("aaaaaaaaaaaaaaaaaaaaaaaaaaaa!");
            [hit, miss, m1[0], m1[1], m2[0], m2[1], esc, redos].join(",")
        "#).expect("blocker2");
        let out = vm.format_word(ok_w);
        let parts: Vec<&str> = out.split(',').collect();
        assert_eq!(parts.first().copied(), Some("true"));
        assert_eq!(parts.get(1).copied(), Some("false"));
        assert_ne!(parts.first(), parts.get(1));
        assert_eq!(parts.get(2).copied(), Some("a42b"));
        assert_eq!(parts.get(3).copied(), Some("42"));
        assert_eq!(parts.get(4).copied(), Some("a99b"));
        assert_eq!(parts.get(5).copied(), Some("99"));
        assert_eq!(parts.get(6).copied(), Some("=|=|1"));
        assert_eq!(parts.get(7).copied(), Some("false"));
    }

    #[test]
    fn test_blocker3_comma_for_in_void_delete_instanceof_labels() {
        let out = eval_str(r#"
            import { foo } from "./ignored.js";
            let comma = (1, 2, 3);
            let sum = 0;
            for (let i = 0, j = 10; i < 3; i++, j--) {
                sum += i + j;
            }
            let o = { a: 1, b: 2, c: 3 };
            let before = "b" in o;
            delete o.b;
            let after = "b" in o;
            let keys = [];
            for (let k in o) {
                keys.push(k);
            }
            let v0 = (void 0) === undefined;
            let stopped = 0;
            outer: for (let x = 0; x < 5; x++) {
                stopped = x + 1;
                break outer;
            }
            let arr_ok = [1, 2] instanceof Array;
            [comma, sum, before, after, keys.join("+"), v0, stopped, arr_ok].join("|")
        "#);
        assert_ne!(out, "1|0|false|true||false|99|false");
        assert_eq!(out, "3|30|true|false|a+c|true|1|true");
    }

    #[test]
    fn test_blocker4_private_class_isolation_and_inheritance() {
        let out = eval_str(r##"
            class BoxA {
                #x = 10;
                #double() { return this.#x * 2; }
                read() { return this.#double(); }
            }
            class BoxB {
                #x = 77;
                read() { return this.#x; }
            }
            class SubA extends BoxA {
                #y = 5;
                constructor() {
                    super();
                    this.#y += 1;
                }
                total() { return this.read() + this.#y; }
            }
            let a = new BoxA();
            let b = new BoxB();
            let s = new SubA();
            let leaked = a["#x"] === undefined;
            let pub_keys = [];
            for (let k in a) { pub_keys.push(k); }
            [a.read(), b.read(), s.total(), leaked, pub_keys.length, s instanceof BoxA, s instanceof SubA].join("|")
        "##);
        let parts: Vec<&str> = out.split('|').collect();
        assert_ne!(parts.first(), parts.get(1));
        assert_eq!(out, "20|77|26|true|0|true|true");
    }

    #[test]
    fn test_blocker5_wide_prop_sites_and_large_array() {
        let mut src = String::from("let o = {};\n");
        for i in 0..310 {
            src.push_str(&format!("o.k{i} = {i};\n"));
        }
        src.push_str("let sum = o.k0 + o.k255 + o.k256 + o.k309;\n");
        src.push_str("let big = [");
        for i in 0..76 {
            if i > 0 { src.push(','); }
            src.push_str(&i.to_string());
        }
        src.push_str("];\n[sum, big.length, big[75]].join('|')");
        let out = eval_str(&src);
        assert_ne!(out, "0|0|0");
        assert_eq!(out, "820|76|75");
    }

    #[test]
    fn test_t1_t2_startup_heap_zero_and_web_apis() {
        let mut vm = RegVm::new(JsPolicy::default());
        assert_eq!(vm.heap_len(), 0);
        let out_w = vm.eval_ts(r#"
            document.cookie = "sid=abc123";
            localStorage.setItem("theme", "dark");
            let u = new URL("https://blindlabs.ai/developers/?v=2");
            let p = performance.now();
            let id = requestAnimationFrame(() => {});
            cancelAnimationFrame(id);
            [document.cookie, localStorage.getItem("theme"), u.hostname, p >= 0].join("|")
        "#).expect("web_apis");
        let out = vm.format_word(out_w);
        assert_ne!(out, "|||false");
        assert_eq!(out, "sid=abc123|dark|blindlabs.ai|true");
    }

    #[test]
    fn test_w3_t2_k1_closure_security_o1_dom_regex_perf_counterfactual() {
        let mut vm = RegVm::new(JsPolicy { max_fuel: 5_000_000, max_heap_objects: 65_536, ..JsPolicy::default() });
        assert_eq!(vm.heap_len(), 0);
        let bag = vm.eval_ts(r#"function f(){return 1;} f.x=7; f.saveReferrer=()=>42;
            let ks=Object.keys(f).join(","), h0="x" in f; delete f.x;
            [f.saveReferrer(), ks, h0, "x" in f].join("|")"#).expect("callable bag");
        assert_ne!(vm.format_word(bag), "0||false|true");
        assert_eq!(vm.format_word(bag), "42|x,saveReferrer|true|false");
        for bad in ["function g(){} g.__proto__={};", "Object.__proto__={};", "function g(){} g[\"__proto__\"]={};"] {
            let r = vm.eval_ts(bad);
            assert_ne!(r, Ok(JsWord::UNDEFINED));
            assert!(matches!(r, Err(JsTrap::PrototypePollutionBlocked)));
        }
        assert!(matches!(vm.eval_ts("(1).x = 2;"), Err(JsTrap::TypeError(_))));
        let coll = vm.eval_ts(r#"let m=new Map([[1,"a"],[2,"b"],[3,"c"]]);
            m.set(-0.0,"z"); m.set(NaN,"n"); m.delete(2);
            let ks=[]; m.forEach((v,k)=>ks.push(k+"="+v));
            let s=new Set([-0.0,0,NaN,NaN,"x","y"]); s.delete("x");
            let u=new URLSearchParams(new Map([["q","a b"]])); u.set("p","2");
            let bm=new Map(), bs=new Set();
            for (let i=0; i<5000; i++) { bm.set("k"+i, i); bs.add(i); }
            [m.get(0), m.get(NaN), m.size, ks.join(","), s.size, Array.from(s).length, u.toString(),
             bm.get("k4999"), bm.size, bs.has(4999), bs.size].join("|")"#).expect("o1 map/set");
        assert_ne!(vm.format_word(coll), "");
        assert_eq!(vm.format_word(coll), "z|n|4|1=a,3=c,0=z,NaN=n|3|3|q=a+b&p=2|4999|5000|true|5000");
        let mut doc = crate::html_dom::parse_html_sanitized("<div id='r'><span class='a'>hi</span><video id='v'></video><b id='d'>x</b></div>");
        let dom = vm.eval_ts_with_doc(r##"let r=document.getElementById("r"), sp=r.querySelector("span");
            sp.classList.add("b"); let tg=sp.classList.toggle("a"); r.querySelector("#d").remove();
            let v=document.getElementById("v"); v.load(); HTMLMediaElement.load(); v.onclick=()=>9;
            localStorage.setItem("k","1"); localStorage.removeItem("k");
            let it={ next(){ return {value:1,done:false}; } }, r1=it.return(99), r2=it.next();
            performance.mark("s"); performance.measure("m","s");
            let C={ __new__:(x)=>({v:x+1}) };
            [sp.classList.contains("b"), tg, document.getElementsByTagName("b").length, r.querySelectorAll("span").length,
             localStorage.getItem("k")===null, v.canPlayType("video/mp4"), r1.value, r1.done, r2.done,
             "a1b2".replace(/(\d)/g,"$1!"), "aba".replaceAll("a","Z"), "x1y2".match(/\d/g).join(","),
             "x1y2".matchAll(/(\d)/g).length, performance.getEntriesByName("m").length, (new C(41)).v].join("|")"##, Some(&mut doc)).expect("dom");
        assert_ne!(vm.format_word(dom), "");
        assert_eq!(
            vm.format_word(dom),
            "true|false|0|1|true|maybe|99|true|true|a1!b2!|ZbZ|1,2|2|1|42"
        );
        assert!(vm.listeners.iter().any(|l| l.event == "click"));
        assert!(matches!(vm.eval_ts("\"ab\".matchAll(/a/)"), Err(JsTrap::TypeError(_))));
        assert!(matches!(vm.eval_ts("\"ab\".replaceAll(/a/, \"x\")"), Err(JsTrap::TypeError(_))));
    }

    #[test]
    fn test_w4_signal1_signal2_proto_airlock_and_top_level_this() {
        let mut vm = RegVm::new(JsPolicy::default());
        assert_eq!(vm.heap_len(), 0);
        // Signal-1: dead polyfill branch must NOT trap at compile time; top-level `this === globalThis`.
        let ok = vm.eval_ts(r#"
            let dead = false && (({}).__proto__ = 1);
            this.gbar_ = { v: 42 };
            function F() { this.a = 10; }
            F.prototype.m = function() { return this.a + 7; };
            let f = new F();
            function G() {}
            G.prototype = { k: 9 };
            let g = new G();
            let sliced = Array.prototype.slice.call([10, 20, 30], 1).join(",");
            let has_a = Object.prototype.hasOwnProperty.call({ a: 1 }, "a");
            let has_ts = Object.prototype.hasOwnProperty.call({ a: 1 }, "toString");
            [dead, gbar_.v, f.m(), f instanceof F, f.constructor === F,
             F.prototype.constructor === F, g.k, sliced, has_a, has_ts,
             "slice" in Array.prototype, "hasOwnProperty" in Object.prototype].join("|")
        "#).expect("signal1/2 positive");
        assert_ne!(vm.format_word(ok), "");
        assert_eq!(
            vm.format_word(ok),
            "false|42|17|true|true|true|9|20,30|true|false|true|true"
        );
        // Signal-2 traps: built-in prototype mutation/delete + plain `{}.constructor` + live `__proto__`.
        for bad in [
            "delete Array.prototype.entries;",
            "Object.prototype.x = 1;",
            "({}.constructor.prototype.pwn = 1);",
            "Object.freeze(Object.prototype); Object.prototype.x = 1;",
            "let o = {}; o.__proto__.pwn = 1;",
            "Object.prototype.__proto__ = {};",
            "Array.prototype = {};",
            "window.constructor = 1;",
        ] {
            let r = vm.eval_ts(bad);
            assert_ne!(r, Ok(JsWord::UNDEFINED), "must trap: {bad}");
            assert!(
                matches!(r, Err(JsTrap::PrototypePollutionBlocked)),
                "unexpected trap for {bad}: {r:?}"
            );
        }
        // DOM static descriptor table + elem_expandos (`scrollLeft` non-negative via .max(0.0)).
        let mut doc = crate::html_dom::parse_html_sanitized("<div id='box'></div>");
        let dom = vm.eval_ts_with_doc(r#"
            let b = document.getElementById("box");
            b.scrollLeft = -15;
            let s0 = b.scrollLeft;
            b.scrollLeft = 24;
            b.nonce = "n1";
            b._custom = 99;
            [s0, b.scrollLeft, b.getAttribute("nonce"), b._custom].join("|")
        "#, Some(&mut doc)).expect("dom expandos");
        assert_eq!(vm.format_word(dom), "0|24|n1|99");
    }

    #[test]
    fn test_w6_arr_len_expandos_symbol_and_closure_inherits() {
        let mut vm = RegVm::new(JsPolicy { max_fuel: 5_000_000, max_heap_objects: 65_536, ..JsPolicy::default() });
        let res = vm.eval_ts(r#"
            let a = [1, 2, 3];
            a.length = 1;
            let len1 = a.length;
            a.length = 4;
            let len2 = a.length;
            let hole = a[2];
            a.foo = "bar";
            a.length = 0;
            let s = new Set([1, 2]); s.tag = "s1"; s.size = 99;
            let m = new Map([["k", 7]]); m.tag = "m1"; m.size = 99;
            let u = new Uint8Array([9, 8]); u.tag = "u1"; u.length = 99;
            let del_ok = delete a.foo;
            let after_del = a.foo;
            [len1, len2, typeof hole, a.length, s.tag, s.size, m.tag, m.size, u.tag, u.length, del_ok, typeof after_del].join("|")
        "#).expect("arr len & container expandos");
        assert_eq!(vm.format_word(res), "1|4|undefined|0|s1|2|m1|1|u1|2|true|undefined");

        for bad_len in ["let x=[]; x.length=-1;", "let x=[]; x.length=NaN;", "let x=[]; x.length=1.5;"] {
            assert!(matches!(vm.eval_ts(bad_len), Err(JsTrap::TypeError(_))), "bad length must trap: {bad_len}");
        }
        assert!(matches!(vm.eval_ts("let x=[]; x.length=2000000;"), Err(JsTrap::TypeError(_) | JsTrap::HeapLimitExceeded)));

        let sym_res = vm.eval_ts(r#"
            let s1 = Symbol("b"), s2 = Symbol("b");
            let g1 = Symbol.for("k"), g2 = Symbol.for("k");
            let obj = {};
            obj[s1] = 11;
            obj[Symbol.iterator] = 22;
            obj[Symbol.dispose] = 33;
            [typeof Symbol, typeof s1, s1 === s2, g1 === g2, Symbol.keyFor(g1),
             typeof Symbol.keyFor(s1), s1.description, s1.toString(), String(s1),
             obj[s1], obj[Symbol.iterator], obj[Symbol.dispose],
             typeof Symbol.asyncIterator, typeof Symbol.toStringTag].join("|")
        "#).expect("symbol global");
        assert_eq!(vm.format_word(sym_res), "function|symbol|false|true|k|undefined|b|Symbol(b)|Symbol(b)|11|22|33|symbol|symbol");
        let new_sym = vm.eval_ts("new Symbol('x');");
        assert!(matches!(new_sym, Err(JsTrap::TypeError(_))), "new Symbol returned: {new_sym:?}");

        let inh = vm.eval_ts(r#"
            function CustomErr(msg) { this.message = msg; }
            function C() {}
            C.prototype = Error.prototype;
            CustomErr.prototype = new C();
            CustomErr.prototype.constructor = CustomErr;
            let e = new CustomErr("boom");
            [e instanceof Error, e instanceof CustomErr, e.constructor === CustomErr, e.message].join("|")
        "#).expect("goog.inherits Error");
        assert_eq!(vm.format_word(inh), "true|true|true|boom");

        for bad in [
            "function C(){} C.prototype = Error.prototype; C.prototype.pwn = 1;",
            "function C(){} C.prototype = Error.prototype; delete C.prototype.toString;",
            "Error.prototype.pwn = 1;",
            "function C(){} C.prototype = Error.prototype; (new C()).__proto__.pwn = 1;",
            "Array.prototype = {};",
            "({}.constructor.prototype.pwn = 1);",
        ] {
            assert!(matches!(vm.eval_ts(bad), Err(JsTrap::PrototypePollutionBlocked)), "signal2 must trap: {bad}");
        }
    }

    #[test]
    fn test_w6_class_method_tearoff_and_prom_expando() {
        let mut vm = RegVm::new(JsPolicy { max_fuel: 5_000_000, max_heap_objects: 65_536, ..JsPolicy::default() });
        let res = vm.eval_ts(r#"
            class Foo {
                constructor(v) { this.v = v; this.b = this.m.bind(this); }
                m() { return this.v; }
            }
            class Sub extends Foo {
                constructor(v) { super(v); }
                s() { let f = this.m; return f.call(this) + 10; }
            }
            let f = new Foo(7);
            let sub = new Sub(5);
            let subBind = sub.m.bind(sub);
            let objProtoSub = Object.create(sub);
            let prom = new Promise(function() {});
            prom.expando = 99;
            let hadBefore = "expando" in prom;
            let valBefore = prom.expando;
            let delOk = delete prom.expando;
            let hadAfter = "expando" in prom;
            [f.b(), sub.b(), sub.s(), subBind(), objProtoSub.m.call(sub), hadBefore, valBefore, delOk, hadAfter, typeof prom.expando].join("|")
        "#).expect("class method tearoff and prom expando");
        assert_eq!(vm.format_word(res), "7|5|15|5|5|true|99|true|false|undefined");

        for bad in [
            "class Foo { m() { return 1; } } (new Foo()).__proto__;",
            "({}.constructor.prototype.pwn = 1);",
        ] {
            assert!(matches!(vm.eval_ts(bad), Err(JsTrap::PrototypePollutionBlocked)), "signal2 must trap: {bad}");
        }
    }

    #[test]
    fn test_w6b_class_upval_capture_and_safe_int() {
        let mut vm = RegVm::new(JsPolicy { max_fuel: 5_000_000, max_heap_objects: 65_536, ..JsPolicy::default() });
        let res = vm.eval_ts(r#"
            (function() {
                var sentinel = ["Google Sans", [400, 500]];
                return function() { return sentinel[0]; };
            })();
            var out = (function() {
                var secret = 41;
                var pa = class {
                    constructor(a) { this.x = a + secret; }
                    read() { return this.x + secret; }
                };
                var wa = class {
                    constructor(a) {
                        this.a = new pa(a);
                        this.f = this.m.bind(this);
                    }
                    m() { return this.a.read() + secret; }
                };
                var w = new wa(1);
                var torn = w.m;
                return [
                    typeof pa,
                    w.a.x,
                    w.a.read(),
                    w.m(),
                    w.f(),
                    torn.call(w),
                    Number.isSafeInteger(9007199254740991),
                    Number.isSafeInteger(-9007199254740991),
                    Number.isSafeInteger(9007199254740992),
                    Number.isSafeInteger(1.5),
                    Number.isSafeInteger("5")
                ].join("|");
            })();
            out
        "#).expect("class upval capture and isSafeInteger");
        assert_eq!(vm.format_word(res), "function|42|83|124|124|124|true|true|false|false|false");
    }

    #[test]
    fn test_w6b_class_upval_mutation_and_safe_int_tearoff_parity() {
        let mut vm = RegVm::new(JsPolicy { max_fuel: 5_000_000, max_heap_objects: 65_536, ..JsPolicy::default() });
        let res = vm.eval_ts(r#"
            (function() {
                var outer = 10;
                var readOuter = function() { return outer; };
                class Counter {
                    constructor(delta) { outer += delta; }
                    bump(d) { outer += d; return outer; }
                }
                var c = new Counter(5);
                var afterCtor = outer;
                var mRet = c.bump(7);
                var afterMethod = outer;
                var boundBump = c.bump.bind(c);
                var bRet = boundBump(3);
                var tornBump = c.bump;
                var tRet = tornBump.call(c, 4);
                var siblingBefore = readOuter();
                outer = 100;
                var afterOuterWrite = c.bump(1);
                var tear = Number.isSafeInteger;
                var inputs = [
                    9007199254740991, -9007199254740991,
                    9007199254740992, -9007199254740992,
                    0, -0, 1.5, "5", NaN, Infinity, null, undefined
                ];
                var parity = true;
                for (var i = 0; i < inputs.length; i++) {
                    if (Number.isSafeInteger(inputs[i]) !== tear(inputs[i])) {
                        parity = false;
                    }
                }
                return [
                    afterCtor, mRet, afterMethod, bRet, tRet,
                    siblingBefore, afterOuterWrite, readOuter(), outer,
                    parity, tear(9007199254740991), tear(9007199254740992)
                ].join("|");
            })()
        "#).expect("class upval mutation and tearoff parity");
        assert_eq!(vm.format_word(res), "15|22|22|25|29|29|101|101|101|true|true|false");
    }

    #[test]
    fn counterfactual_top100_vm_pareto_and_signal2_locks() {
        let mut vm = RegVm::new(JsPolicy::default());
        assert_eq!(vm.heap_len(), 0);

        let uuid_w = vm.eval_ts(r#"
            ([1e7] + -1e3 + -4e3 + -8e3 + -1e11).replace(/[018]/g, c =>
                (c ^ 4 & 15 >> c / 4).toString(16)
            )
        "#).expect("ToPrimitive array + concat");
        let uuid_s = vm.format_word(uuid_w);
        assert_eq!(uuid_s.len(), 36);
        assert_ne!(uuid_s, "NaN");

        let prim_w = vm.eval_ts(r#"
            const o1 = { valueOf() { return 10; } };
            const o2 = { toString() { return "hi"; } };
            (o1 + 5) + "|" + (o2 + 1) + "|" + Object({ a: 7 }).a + "|" + Array(3).length + "|" + Array(4, 5).join(",")
        "#).expect("ToPrimitive custom valueOf/toString and callable Object/Array");
        assert_eq!(vm.format_word(prim_w), "15|hi1|7|3|4,5");

        let fn_w = vm.eval_ts(r#"
            function add(x, y) { return this.b + x + y; }
            const ctx = { b: 100 };
            const bound = add.bind(ctx, 2);
            const logFn = console.log.bind(console);
            logFn("console_bind_ok");
            const st = setTimeout.bind(window);
            let fired = 0;
            const badId = st(() => { fired = -999; }, 0);
            clearTimeout(badId);
            st((a, b) => { fired = a + b; }, 0, 19, 23);
            st(() => { throw new TypeError("isolated_timer"); }, 0);
            const tags = [
                Object.prototype.toString.call(new Date(0)),
                Object.prototype.toString.call(new TypeError("x")),
                Object.prototype.toString.call(Reflect),
            ].join(",");
            bound(3) + "|" + fired + "|" + tags
        "#).expect("bind/console/timer isolation/toString tags");
        assert_eq!(vm.format_word(fn_w), "105|0|[object Date],[object Error],[object Object]");
        assert_eq!(vm.eval_ts("fired").unwrap(), JsWord::from_int(42));
        assert!(matches!(vm.eval_ts("Function('return 1')"), Err(JsTrap::DynamicCodeForbidden)));
        assert!(matches!(vm.eval_ts("new Function('x', 'return x')"), Err(JsTrap::DynamicCodeForbidden)));
        assert!(matches!(vm.eval_ts("(() => {}).constructor('return 1')"), Err(JsTrap::DynamicCodeForbidden)));
        assert!(matches!(vm.eval_ts("Function.prototype.pwn = 1;"), Err(JsTrap::PrototypePollutionBlocked)));
        assert_eq!(vm.eval_ts("typeof Function === 'function' && ((() => {}) instanceof Function)").unwrap(), JsWord::TRUE);
        assert_eq!(vm.eval_ts("1 + 1").unwrap(), JsWord::from_int(2));
        assert!(vm.console_logs().iter().any(|l| l.contains("console_bind_ok")));
        assert!(matches!(vm.eval_ts("setTimeout('1+1', 0)"), Err(JsTrap::DynamicCodeForbidden)));

        assert!(matches!(
            vm.eval_ts("setTimeout(undefined, 0); Object.prototype.pwn = 1;"),
            Err(JsTrap::PrototypePollutionBlocked)
        ));
        assert_eq!(vm.eval_ts("40 + 2").unwrap(), JsWord::from_int(42));

        let const_w = vm.eval_ts(r#"
            const PAGE_DATA = { v: 7 };
            window.PAGE_DATA = PAGE_DATA;
            window.PAGE_DATA.v
        "#).expect("window explicit property write over top-level const");
        assert_eq!(vm.format_word(const_w), "7");
        assert!(matches!(vm.eval_ts("PAGE_DATA = 9;"), Err(JsTrap::TypeError(_))));
        assert!(matches!(vm.eval_ts("window.eval = 1;"), Err(JsTrap::DynamicCodeForbidden)));
        assert!(matches!(vm.eval_ts("window.__proto__ = {};"), Err(JsTrap::PrototypePollutionBlocked)));

        let date_re_w = vm.eval_ts(r#"
            const d = new Date("2025-01-15T12:30:00Z");
            const utc = Date.UTC(2025, 0, 15, 12, 30, 0);
            const re = /(?<yr>\d{4})-(?<mo>\d{2})/y;
            const m = re.exec("2026-11");
            const uri = "https://a.com/q?x=1 2#h";
            const enc = encodeURI(uri);
            class CustomErr extends Error {}
            const ce = new CustomErr("boom");
            [
                d.getTime() === utc,
                d.getTimezoneOffset(),
                d.getUTCFullYear(),
                d.getUTCMonth(),
                d.getUTCDate(),
                re.sticky,
                re instanceof RegExp,
                m.groups.yr,
                m.groups.mo,
                m.index,
                re.lastIndex,
                decodeURI(enc) === uri && enc.includes("https://"),
                ce instanceof Error && ce instanceof CustomErr,
                ce.toString(),
                (204 >> -6),
                ((-1) >>> 0),
                (2147483648 | 0)
            ].join("|")
        "#).expect("Date/RegExp/URI/Error/ToInt32");
        assert_eq!(
            vm.format_word(date_re_w),
            "true|0|2025|0|15|true|true|2026|11|0|7|true|true|Error: boom|0|4294967295|-2147483648"
        );
        let thrown = vm.eval_ts("throw new TypeError('bad_input');").unwrap_err();
        assert_eq!(format!("{thrown:?}"), "RuntimeError(\"TypeError: bad_input\")");

        let proxy_w = vm.eval_ts(r#"
            const log = [];
            const target = { a: 1, b: 2 };
            const p = new Proxy(target, {
                get(t, k, r) { log.push("get:" + k); return Reflect.get(t, k, r); },
                set(t, k, v, r) { log.push("set:" + k); return Reflect.set(t, k, v, r); },
                has(t, k) { return k === "secret" || Reflect.has(t, k); },
                deleteProperty(t, k) { return Reflect.deleteProperty(t, k); }
            });
            p.c = 3;
            const hasSec = ("secret" in p) && ("a" in p);
            delete p.b;
            const fnP = new Proxy(function(x) { return x + 1; }, {
                apply(t, th, a) { return Reflect.apply(t, th, a) * 2; }
            });
            class Box { constructor(v) { this.v = v; } }
            const boxP = Reflect.construct(Box, [21]);
            const rev = Proxy.revocable({ k: 9 }, {});
            const beforeRev = rev.proxy.k;
            rev.revoke();
            let revThrew = false;
            try { rev.proxy.k; } catch (e) { revThrew = true; }
            [
                typeof Reflect,
                p.a,
                p.c,
                p.b === undefined,
                hasSec,
                fnP(5),
                boxP.v,
                beforeRev,
                revThrew,
                log.join(",")
            ].join("|")
        "#).expect("Proxy and Reflect traps");
        assert_eq!(vm.format_word(proxy_w), "object|1|3|true|true|12|21|9|true|set:c,get:a,get:c,get:b");
        assert!(matches!(
            vm.eval_ts("const xp = new Proxy({}, {}); xp.__proto__ = {};"),
            Err(JsTrap::PrototypePollutionBlocked)
        ));
        assert!(matches!(
            vm.eval_ts("Reflect.set(Object.prototype, 'pwn', 1);"),
            Err(JsTrap::PrototypePollutionBlocked)
        ));
        assert!(matches!(
            vm.eval_ts("Reflect.setPrototypeOf(Object.prototype, {});"),
            Err(JsTrap::PrototypePollutionBlocked)
        ));
    }

    #[test]
    fn cold_fuel_exhaust_trace_nonempty_vs_finite_loop() {
        let mut inf_vm = RegVm::new(JsPolicy { max_fuel: 200_000, max_heap_objects: 65_536, ..JsPolicy::default() });
        assert_eq!(inf_vm.heap_len(), 0);
        let inf_res = inf_vm.eval_ts("while (true) {}");
        assert_eq!(inf_res, Err(JsTrap::FuelExhausted));
        assert_eq!(inf_vm.fuel_used(), 200_000);
        let trace = inf_vm.fuel_trace().expect("cold FuelExhaustTrace must be populated");
        assert_ne!(trace.loop_summary, "");
        assert_ne!(trace.hot_op_tag, 0);

        let mut ok_vm = RegVm::new(JsPolicy { max_fuel: 200_000, max_heap_objects: 65_536, ..JsPolicy::default() });
        let ok_res = ok_vm.eval_ts("let acc = 0; for (let i = 0; i < 1000; i++) { acc += i; } acc;");
        assert_ne!(ok_res.is_ok(), inf_res.is_ok());
        assert_eq!(ok_res.unwrap().as_int(), Some(499_500));
        assert!(ok_vm.fuel_trace().is_none());
        assert!(ok_vm.fuel_used() < 200_000);
    }

    #[test]
    fn per_script_fuel_isolation_and_fn_expando_memoization() {
        let mut vm = RegVm::new(JsPolicy { max_fuel: 200_000, max_heap_objects: 65_536, ..JsPolicy::default() });
        let s1 = vm.eval_ts("while (true) {}");
        assert_eq!(s1, Err(JsTrap::FuelExhausted));
        assert_eq!(vm.fuel_used(), 200_000);
        assert!(vm.fuel_trace().is_some());

        let s2 = vm.eval_ts(r#"
            function decode(k, tag) {
                if (decode.cache === undefined) { decode.cache = {}; }
                const key = k + ":" + tag;
                if (!decode.cache[key]) {
                    let s = [];
                    for (let i = 0; i < 16; i++) { s.push((i + k) % 26); }
                    decode.cache[key] = String.fromCharCode(65 + s[0]) + tag;
                }
                return decode.cache[key];
            }
            const arr = [1, 2, 3, 4];
            let rot = 0;
            while (arr[0] !== 3 && rot < 8) { arr.push(arr.shift()); rot++; }
            decode(2, "ok") + "|" + rot + "|" + Object.keys(decode.cache).length + "|" + decode(2, "ok");
        "#);
        assert_ne!(s2, Err(JsTrap::FuelExhausted));
        assert_eq!(vm.format_word(s2.unwrap()), "Cok|2|1|Cok");
        assert!(vm.fuel_trace().is_none());
        assert!(vm.fuel_used() > 200_000);

        let mut zero_vm = RegVm::new(JsPolicy { max_fuel: 0, ..JsPolicy::default() });
        assert_eq!(zero_vm.eval_ts("1 + 1"), Err(JsTrap::FuelExhausted));
    }

    #[test]
    fn comment_and_text_data_node_value_ic_coherence_with_react_expando() {
        let mut vm = RegVm::new(JsPolicy { max_fuel: 200_000, max_heap_objects: 65_536, ..JsPolicy::default() });
        let mut doc = crate::html5_tree::parse_html5("<div id=\"root\"><!--empty--><span>hi</span></div>");
        let before = vm.eval_ts_with_doc(r#"
            const root = document.getElementById("root");
            const c = root.firstChild;
            const t = root.lastChild.firstChild;
            const prevC = c.data;
            const prevT = t.data;
            c._react = 1;
            c.data = "$";
            const afterDollar = c.data + "|" + c.nodeValue + "|" + c.textContent + "|" + c._react;
            c.nodeValue = "!";
            const afterBang = c.data + "|" + c.nodeValue + "|" + c.textContent + "|" + c._react;
            t.data = "bye";
            t.nodeValue = "ok";
            const afterText = t.data + "|" + t.nodeValue + "|" + t.textContent;
            [prevC, prevT, afterDollar, afterBang, afterText].join("::");
        "#, Some(&mut doc)).expect("comment and text coherence");
        let out = vm.format_word(before);
        let parts: Vec<&str> = out.split("::").collect();
        assert_eq!(parts.len(), 5);
        assert_ne!(parts[0], "$");
        assert_eq!(parts[2], "$|$|$|1");
        assert_ne!(parts[3], parts[2]);
        assert_eq!(parts[3], "!|!|!|1");
        assert_ne!(parts[1], "ok");
        assert_eq!(parts[4], "ok|ok|ok");
    }

    #[test]
    fn accessor_seam_get_set_method_reflect_and_shadowing() {
        let mut vm = RegVm::new(JsPolicy { max_fuel: 200_000, max_heap_objects: 65_536, ..JsPolicy::default() });
        let base_w = vm.eval_ts("const base = { _x: 10 }; base;").expect("base");
        let base_oid = base_w.as_obj_id().expect("base oid");
        let get_fn = vm.eval_ts("(function() { return this._x * 2; })").expect("get fn");
        let set_fn = vm.eval_ts("(function(v) { this._x = v + 1; })").expect("set fn");
        let sym_x = vm.syms.intern("x");
        vm.set_accessor(base_oid, sym_x, get_fn, set_fn);
        let m_get = vm.eval_ts("(function() { return () => this._x + 5; })").expect("m get");
        let sym_m = vm.syms.intern("m");
        vm.set_accessor(base_oid, sym_m, m_get, JsWord::UNDEFINED);

        let before = vm.eval_ts("base.x").expect("getter");
        assert_eq!(before.as_int(), Some(20));
        let res = vm.eval_ts(r#"
            base.x = 7;
            const afterSet = base["x"];
            const viaMethod = base.m();
            const viaReflectGet = Reflect.get(base, "x");
            Reflect.set(base, "x", 3);
            const afterReflect = base.x;
            const child = Object.create(base);
            child._x = 100;
            const protoAcc = child.x;
            delete base.x;
            [afterSet, viaMethod, viaReflectGet, afterReflect, protoAcc, base.x === undefined].join("|");
        "#).expect("accessor ops");
        let out = vm.format_word(res);
        assert_ne!(out, "20|13|20|20|20|false");
        assert_eq!(out, "16|13|16|8|200|true");
    }

    #[test]
    fn extends_ctor_hoisted_class_and_arrow_lexical_this_knockouts() {
        let mut vm = RegVm::new(JsPolicy { max_fuel: 200_000, ..JsPolicy::default() });
        assert_eq!(vm.heap_len(), 0);

        let ok = vm.eval_ts(r#"
            function Base(a, b) { this.sum = a + b; }
            Base.prototype.mul = function(k) { return this.sum * k; };
            const Bound = Base.bind(null, 10);
            class SubBound extends Bound { extra() { return this.sum + 1; } }
            const sb = new SubBound(5);

            class SubErr extends TypeError { tag() { return "E:" + this.message; } }
            const se = new SubErr("boom");

            class SubRe extends RegExp { has(s) { return this.test(s); } }
            const sr = new SubRe("ab+", "i");

            class SubUrl extends URL { path() { return this.pathname; } }
            const su = new SubUrl("https://example.com/ok");

            class SubNum extends Number { doubled() { return this.valueOf() * 2; } }
            const sn = new SubNum(21);

            let g;
            const hoistedRes = (function() {
                g = () => B;
                class B { v() { return 7; } }
                class S extends (g()) {}
                return new S().v();
            })();

            const a = new (class {
                constructor() {
                    this.x = 0;
                    this.fn = () => { this.x = 1; };
                    this.deep = () => () => { this.x = 42; };
                    this.reg = function() { return this; };
                    this.arr = () => this;
                }
            })();
            const f = a.fn;
            f();
            const afterF = a.x;
            const df = a.deep();
            df();
            const afterDeep = a.x;
            const rf = a.reg;
            const af = a.arr;
            const regMatch = (rf() === a);
            const arrMatch = (af() === a);

            [
                sb.mul(2), sb.extra(), se.tag(), sr.has("xABBB"),
                su.path(), sn.doubled(), hoistedRes, afterF, afterDeep,
                regMatch, arrMatch
            ].join("|");
        "#).expect("extends and arrow lexical this");
        let out = vm.format_word(ok);
        assert_ne!(out, "0|0|E:|false||0|0|0|0|true|false");
        assert_eq!(out, "30|16|E:boom|true|/ok|42|7|1|42|false|true");

        for bad_src in [
            "class Bad extends ({}) {} new Bad();",
            "class Bad2 extends 123 {} new Bad2();",
            "class Bad3 extends Math {} new Bad3();",
        ] {
            let mut bad_vm = RegVm::new(JsPolicy { max_fuel: 200_000, ..JsPolicy::default() });
            assert_eq!(
                bad_vm.eval_ts(bad_src),
                Err(JsTrap::TypeError("parent is not a constructor".to_string())),
                "must trap on {bad_src}"
            );
        }

        let mut inf_vm = RegVm::new(JsPolicy { max_fuel: 200_000, ..JsPolicy::default() });
        assert_eq!(inf_vm.eval_ts("while (true) {}"), Err(JsTrap::FuelExhausted));
        assert_eq!(inf_vm.fuel_used(), 200_000);
    }
}
