//! 64-bit NaN-boxed W^X register VM with flat r0..r255 stack frames,
//! V8-style Hidden-Class Inline Caches, and numeric loop superinstructions.

use crate::html_dom::{Document, NodeId};
use crate::nanbox::{HostBuiltin, JsWord, ShapeObj, ShapeTable, SymId, SymbolTable};
use crate::reg_ast::parse_reg_program;
use crate::reg_bytecode::{ClassSpec, RegOp, RegProto};
use crate::reg_compiler::compile_reg_program;
use crate::reg_vm_ops::FrameExec;
use crate::ts_strip::strip_typescript;
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::{JsPolicy, JsVal};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::Arc;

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

#[derive(Clone, Debug)]
pub enum NativeFn {
    PromiseResolve(u32),
    PromiseReject(u32),
    RespText(u32),
    RespJson(u32),
}

#[derive(Clone, Debug)]
pub struct RegClosure { pub proto_id: u32, pub upvals: Vec<u32> }

#[derive(Clone, Copy, Debug)]
pub struct PromHandler {
    pub on_fulfilled: Option<JsWord>,
    pub on_rejected: Option<JsWord>,
    pub target_prom: u32,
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
}

#[derive(Clone, Debug)]
pub struct RegVm {
    pub policy: JsPolicy,
    pub syms: SymbolTable,
    pub shapes: ShapeTable,
    pub strings: Vec<String>,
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
    pub fetch_hook: Option<FetchHook>,
    pub fixtures: BTreeMap<String, String>,
    pub console_logs: Vec<String>,
    pub blocked_traps: Vec<JsTrap>,
    pub egress_attempts: Vec<String>,
    pub fuel_used: u64,
    pub call_depth: usize,
    pub last_exc: JsWord,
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

impl RegVm {
    pub fn new(policy: JsPolicy) -> Self {
        let mut syms = SymbolTable::default();
        let mut globals = HashMap::new();
        for (name, host) in HOST_GLOBALS {
            globals.insert(syms.intern(name), JsWord::from_host(host));
        }
        Self {
            policy, syms, shapes: ShapeTable::default(), strings: Vec::new(),
            objects: Vec::new(), arrays: Vec::new(), closures: Vec::new(),
            native_fns: Vec::new(), classes: Vec::new(), maps: Vec::new(),
            sets: Vec::new(), u8arrays: Vec::new(), promises: Vec::new(),
            upvals: Vec::new(), protos: Vec::new(), globals,
            const_globals: HashSet::new(), microtasks: VecDeque::new(),
            timers: Vec::new(), next_timer_seq: 0, listeners: Vec::new(),
            page_url: "about:blank".to_string(), fetch_hook: None,
            fixtures: BTreeMap::new(), console_logs: Vec::new(),
            blocked_traps: Vec::new(), egress_attempts: Vec::new(),
            fuel_used: 0, call_depth: 0, last_exc: JsWord::UNDEFINED,
        }
    }

    pub fn policy(&self) -> &JsPolicy { &self.policy }
    pub fn set_page_url(&mut self, url: &str) { self.page_url = url.to_string(); }
    pub fn set_fetch_hook(&mut self, hook: Option<FetchHook>) { self.fetch_hook = hook; }

    pub fn register_fetch_fixture(&mut self, url: &str, body: &str) {
        self.fixtures.insert(url.to_string(), body.to_string());
    }

    pub fn console_logs(&self) -> &[String] { &self.console_logs }
    pub fn blocked_traps(&self) -> &[JsTrap] { &self.blocked_traps }
    pub fn egress_attempts(&self) -> &[String] { &self.egress_attempts }
    pub fn fuel_used(&self) -> u64 { self.fuel_used }

    pub fn heap_len(&self) -> usize {
        self.objects.len().saturating_add(self.arrays.len())
            .saturating_add(self.closures.len()).saturating_add(self.maps.len())
            .saturating_add(self.sets.len()).saturating_add(self.u8arrays.len())
            .saturating_add(self.promises.len()).saturating_add(self.native_fns.len())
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
        let low_ev = event.to_ascii_lowercase();
        let handlers: Vec<JsWord> = self
            .listeners
            .iter()
            .filter(|b| b.node_id == node_id && b.event == low_ev)
            .map(|b| b.handler)
            .collect();
        let mut fired: usize = 0;
        let elem = JsWord::from_elem_id(node_id as u32);
        for h in handlers {
            let target = if let Some(sid) = h.as_str_id() {
                let fname = self.strings.get(sid as usize).cloned().unwrap_or_default();
                let sym = self.syms.intern(&fname);
                self.globals.get(&sym).copied()
            } else {
                Some(h)
            };
            if let Some(fn_w) = target {
                if let Err(trap) = self.call_word(fn_w, elem, &[elem], Some(doc)) {
                    self.blocked_traps.push(trap.clone());
                    return Err(trap);
                }
                if let Err(trap) = self.drain_microtasks(Some(doc)) {
                    self.blocked_traps.push(trap.clone());
                    return Err(trap);
                }
                fired = fired.saturating_add(1);
            }
        }
        Ok(fired)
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
        let res = self.eval_js_inner(&stripped, doc);
        if let Err(ref trap) = res { self.blocked_traps.push(trap.clone()); }
        res
    }

    fn eval_js_inner(&mut self, source: &str, mut doc: Option<&mut Document>) -> Result<JsWord, JsTrap> {
        let prog = parse_reg_program(source)?;
        let pbase = self.protos.len() as u32;
        let cbase = self.classes.len() as u32;
        let unit = compile_reg_program(&prog, &mut self.syms, &mut self.strings, pbase, cbase)?;
        self.protos.extend(unit.protos);
        self.classes.extend(unit.classes);
        let out = self.exec_frame(unit.main_proto, JsWord::UNDEFINED, &[], &[], doc.as_deref_mut())?;
        self.drain_microtasks(doc)?;
        Ok(out)
    }

    pub(crate) fn exec_frame(
        &mut self,
        proto_id: u32,
        this_val: JsWord,
        args: &[JsWord],
        upvals: &[u32],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if self.call_depth >= self.policy.max_call_depth {
            return Err(JsTrap::CallDepthExceeded);
        }
        let code = self.protos.get(proto_id as usize)
            .ok_or_else(|| JsTrap::RuntimeError("bad proto".to_string()))?
            .code.clone();
        self.call_depth = self.call_depth.saturating_add(1);
        let mut regs = [JsWord::UNDEFINED; 256];
        regs[0] = this_val;
        for (i, &arg) in args.iter().take(usize::from(code.param_count)).enumerate() {
            if let Some(slot) = regs.get_mut(i.saturating_add(1)) { *slot = arg; }
        }
        let mut try_stack: Vec<usize> = Vec::new();
        let mut open_upvals: Vec<(u8, u32)> = Vec::new();
        let mut pc: usize = 0;
        let max_fuel = self.policy.max_fuel;
        let mut fuel = max_fuel.saturating_sub(self.fuel_used);
        let ops = code.ops.as_slice();
        let res = loop {
            let Some(&inst) = ops.get(pc) else { break Ok(JsWord::UNDEFINED); };
            if fuel == 0 { self.fuel_used = max_fuel; break Err(JsTrap::FuelExhausted); }
            fuel = fuel.saturating_sub(1);
            pc = pc.saturating_add(1);
            let op_u8 = inst.op_u8();
            let a = inst.a();
            if op_u8 == RegOp::ForLoopRange as u8 {
                let lim = regs.get(inst.b()).copied().unwrap_or(JsWord::UNDEFINED);
                let cur = regs.get(a).copied().unwrap_or(JsWord::UNDEFINED);
                if let (Some(iv), Some(lv)) = (cur.as_int(), lim.as_int()) {
                    let next = iv.wrapping_add(1);
                    if let Some(slot) = regs.get_mut(a) { *slot = JsWord::from_int(next); }
                    if next < lv { pc = pc.saturating_sub(inst.c().saturating_add(1)); }
                    continue;
                }
                let next_f = cur.to_num_lossy() + 1.0;
                if let Some(slot) = regs.get_mut(a) { *slot = JsWord::from_f64(next_f); }
                if next_f < lim.to_num_lossy() { pc = pc.saturating_sub(inst.c().saturating_add(1)); }
                continue;
            }
            if op_u8 == RegOp::AddInt as u8 || op_u8 == RegOp::AddNum as u8 {
                let l = regs.get(inst.b()).copied().unwrap_or(JsWord::UNDEFINED);
                let r = regs.get(inst.c()).copied().unwrap_or(JsWord::UNDEFINED);
                if let (Some(li), Some(ri)) = (l.as_int(), r.as_int()) {
                    let v = li.checked_add(ri).map_or_else(
                        || JsWord::from_f64(f64::from(li) + f64::from(ri)),
                        JsWord::from_int,
                    );
                    if let Some(slot) = regs.get_mut(a) { *slot = v; }
                    continue;
                }
                if l.is_number() && r.is_number() {
                    if let Some(slot) = regs.get_mut(a) { *slot = JsWord::from_f64(l.to_num_lossy() + r.to_num_lossy()); }
                    continue;
                }
            }
            if op_u8 == RegOp::Return as u8 {
                if !open_upvals.is_empty() { self.flush_open_upvals(&regs, &open_upvals); }
                let mut val = regs.get(a).copied().unwrap_or(JsWord::UNDEFINED);
                if code.is_async {
                    self.fuel_used = max_fuel.saturating_sub(fuel);
                    match self.make_resolved_promise(val) {
                        Ok(p) => val = p,
                        Err(t) => break Err(t),
                    }
                    fuel = max_fuel.saturating_sub(self.fuel_used);
                }
                break Ok(val);
            }
            self.fuel_used = max_fuel.saturating_sub(fuel);
            let mut fx = FrameExec {
                proto_id, code: &code, regs: &mut regs, upvals,
                open_upvals: &mut open_upvals, pc: &mut pc, try_stack: &mut try_stack,
            };
            let step = self.exec_slow_op(inst, &mut fx, doc.as_deref_mut());
            fuel = max_fuel.saturating_sub(self.fuel_used);
            if let Err(trap) = step {
                if let Some(catch_pc) = try_stack.pop() {
                    if is_catchable(&trap) {
                        if op_u8 != RegOp::Throw as u8 && self.last_exc == JsWord::UNDEFINED {
                            self.last_exc = self.alloc_str(format!("{trap:?}"));
                        }
                        pc = catch_pc;
                        continue;
                    }
                }
                break Err(trap);
            }
        };
        self.fuel_used = max_fuel.saturating_sub(fuel);
        self.call_depth = self.call_depth.saturating_sub(1);
        res
    }
}

pub(crate) fn is_catchable(trap: &JsTrap) -> bool {
    !matches!(
        trap,
        JsTrap::FuelExhausted | JsTrap::HeapLimitExceeded | JsTrap::DynamicCodeForbidden
            | JsTrap::PrototypePollutionBlocked | JsTrap::EgressBlocked(_)
    )
}
