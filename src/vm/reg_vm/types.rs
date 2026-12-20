//! 64-bit NaN-boxed W^X register VM with flat r0..r255 stack frames,
//! V8-style Hidden-Class Inline Caches, and numeric loop superinstructions.

use crate::html_dom::NodeId;
use crate::nanbox::{
    AllocSiteFeedback, HostBuiltin, JsWord, ShapeObj, ShapeTable, SymId, SymbolTable,
};
use crate::reg_bytecode::{ClassSpec, RegProto};
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::JsPolicy;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

use super::super::reg_gc::GcHeapState;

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
    TypedArray,
    Uint8Array,
    Iterator,
    Document,
    WebClass(u32),
}

#[derive(Clone, Debug)]
pub enum NativeFn {
    PromiseResolve(u32),
    PromiseReject(u32),
    PromResolveThenable {
        pid: u32,
        thenable: JsWord,
        then_fn: JsWord,
    },
    PromCapExecutor(u32),
    PromCapReaction {
        user_cb: Option<JsWord>,
        is_reject: bool,
        resolve: JsWord,
        reject: JsWord,
    },
    PromFinallyThunk {
        ctor: JsWord,
        on_finally: JsWord,
        is_reject: bool,
    },
    PromThrow(JsWord),
    ThrowTypeError(&'static str),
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
    IteratorCtor,
    IterNext,
    IterHelperNext,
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
    StructuredClone,
    ProxyCtor,
    ProxyRevoke(u32),
    ReflectObj,
    ReflectMethod(&'static str),
    Noop,
    ConstReturn(JsWord),
    ProtoTearOff {
        kind: BuiltInProtoKind,
        method: &'static str,
    },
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
        kind: u8,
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
#[cfg(debug_assertions)]
pub(crate) const MAX_RUST_REENTRY_DEPTH: usize = 40;
#[cfg(not(debug_assertions))]
pub(crate) const MAX_RUST_REENTRY_DEPTH: usize = 96;

#[derive(Clone, Debug, Default)]
pub struct OpenHashIndex {
    pub slots: Vec<u32>,
    pub live: usize,
    pub used: usize,
}

#[derive(Clone, Debug)]
pub struct RegClosure {
    pub proto_id: u32,
    pub upvals: Vec<u32>,
    pub props_obj: Option<u32>,
}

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

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RegEventKey {
    pub(crate) node_id: NodeId,
    pub(crate) event: String,
    pub(crate) handler: JsWord,
    pub(crate) capture: bool,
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
    pub(crate) str_meta_cache: Vec<(u32, u32)>,
    pub bigints: Vec<i128>,
    pub objects: Vec<ShapeObj>,
    pub arrays: Vec<Vec<JsWord>>,
    pub(crate) array_holes: HashMap<u32, crate::reg_vm_ops::SparseHoles>,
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
    pub(crate) listener_keys: HashSet<RegEventKey>,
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
    pub(crate) rust_reentry_depth: usize,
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
    pub(crate) dom_string_map_class_id: Option<u32>,
    pub(crate) sym_length: SymId,
    pub(crate) sym_dunder_proto: SymId,
    pub(crate) sym_constructor: SymId,
    pub(crate) sym_prototype: SymId,
    pub(crate) sym_css_text: SymId,
    pub(crate) sym_st_dirty: SymId,
    pub(crate) sym_st_elem: SymId,
    pub(crate) has_computed_css: bool,
    pub(crate) sym_st_comp: Option<SymId>,
    pub(crate) elem_style_cache: Vec<u32>,
    pub(crate) css_slot_cache: (u32, u32, u16, u16, u16),
    pub(crate) sym_next: SymId,
    pub(crate) sym_args_kind: SymId,
    pub(crate) sym_callee: SymId,
    pub(crate) sym_iterator_key: Option<SymId>,
    pub(crate) cached_args_tag_str: Option<JsWord>,
    pub(crate) cached_throw_type_error: Option<JsWord>,
    pub(crate) cached_arr_values_fn: Option<JsWord>,
    pub(crate) cached_arr_proto_oid: Option<u32>,
    pub(crate) sym_by_tag: HashMap<String, JsWord>,
    pub(crate) user_proto_owner: HashMap<u32, u32>,
    pub(crate) arr_class_id: HashMap<u32, u32>,
    pub(crate) container_class_id: HashMap<u32, u32>,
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
    pub(crate) layout_signed_bounds: HashMap<u32, (f32, f32, f32, f32)>,
    pub(crate) viewport_w: u32,
    pub(crate) viewport_h: u32,
    pub host_env: crate::host_env::HostEnv,
    pub(crate) module_namespaces: HashMap<String, JsWord>,
    pub(crate) module_sources: HashMap<String, String>,
    pub(crate) module_aliases: HashMap<String, String>,
    pub(crate) requested_modules: Vec<String>,
    pub(crate) pending_dynamic_imports: Vec<(String, u32)>,
    pub(crate) pinned_words: Vec<JsWord>,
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
    pub(crate) pending_gen_return_val: Option<JsWord>,
    pub(crate) call_frames: Vec<JsCallFrame>,
    pub(crate) detached_dom: crate::html_dom::Document,
    pub(crate) current_script_node: Option<usize>,
    pub(crate) cur_strict_mode: bool,
    pub(crate) use_counter: Option<Box<crate::vm::use_counter::UseCounter>>,
}

pub(super) const HOST_GLOBALS: [(&str, HostBuiltin); 21] = [
    ("console", HostBuiltin::Console),
    ("Math", HostBuiltin::Math),
    ("Object", HostBuiltin::Object),
    ("JSON", HostBuiltin::Json),
    ("crypto", HostBuiltin::Crypto),
    ("Zero", HostBuiltin::Zero),
    ("Promise", HostBuiltin::Promise),
    ("document", HostBuiltin::Document),
    ("blindFetch", HostBuiltin::BlindFetch),
    ("fetch", HostBuiltin::Fetch),
    ("Array", HostBuiltin::Array),
    ("Map", HostBuiltin::MapCtor),
    ("Set", HostBuiltin::SetCtor),
    ("Uint8Array", HostBuiltin::Uint8ArrayCtor),
    ("window", HostBuiltin::Window),
    ("globalThis", HostBuiltin::Window),
    ("self", HostBuiltin::Window),
    ("location", HostBuiltin::Location),
    ("navigator", HostBuiltin::Navigator),
    ("setTimeout", HostBuiltin::SetTimeout),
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

pub(super) enum FrameStep {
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

pub(crate) fn parse_bigint(raw: &str) -> Result<i128, JsTrap> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(0);
    }
    let (radix, body, neg) =
        if let Some(rest) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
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
        return Err(JsTrap::TypeError(format!(
            "Cannot convert {raw} to a BigInt"
        )));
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
        JsTrap::FuelExhausted
            | JsTrap::HeapLimitExceeded
            | JsTrap::DynamicCodeForbidden
            | JsTrap::PrototypePollutionBlocked
            | JsTrap::EgressBlocked(_)
    )
}

impl RegVm {
    pub(crate) fn add_listener_dedup(
        &mut self,
        node_id: NodeId,
        event: String,
        handler: JsWord,
        capture: bool,
        once: bool,
    ) -> bool {
        let key = RegEventKey {
            node_id,
            event: event.clone(),
            handler,
            capture,
        };
        if !self.listener_keys.insert(key) {
            return false;
        }
        self.listeners.push(RegEventBinding {
            node_id,
            event,
            handler,
            capture,
            once,
        });
        true
    }

    pub(crate) fn remove_listener_exact(
        &mut self,
        node_id: NodeId,
        event: &str,
        handler: JsWord,
        capture: bool,
    ) -> bool {
        let key = RegEventKey {
            node_id,
            event: event.to_string(),
            handler,
            capture,
        };
        if !self.listener_keys.remove(&key) {
            return false;
        }
        if let Some(pos) = self.listeners.iter().position(|b| {
            b.node_id == node_id && b.event == event && b.handler == handler && b.capture == capture
        }) {
            self.listeners.remove(pos);
        }
        true
    }

    pub(crate) fn retain_listeners<F: FnMut(&RegEventBinding) -> bool>(&mut self, mut keep: F) {
        let keys = &mut self.listener_keys;
        self.listeners.retain(|b| {
            let ok = keep(b);
            if !ok {
                keys.remove(&RegEventKey {
                    node_id: b.node_id,
                    event: b.event.clone(),
                    handler: b.handler,
                    capture: b.capture,
                });
            }
            ok
        });
    }
}
