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
    DateCtor,
    ErrorCtor(&'static str),
    ImageCtor,
    RegExpCtor,
    StringCtor,
    NumberCtor,
    BooleanCtor,
    IsNaN,
    IsFinite,
    ParseInt,
    ParseFloat,
    EncodeUriComponent,
    DecodeUriComponent,
    Noop,
    ConstReturn(JsWord),
    RegExpTest(u32),
    RegExpExec(u32),
    BoundFn {
        func: JsWord,
        this_val: JsWord,
        bound_args: Vec<JsWord>,
    },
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
    pub builtin_nat_count: usize,
    pub builtin_closure_count: usize,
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
        let mut vm = Self {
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
            builtin_nat_count: 0, builtin_closure_count: 0,
        };
        let natives: [(&str, NativeFn); 20] = [
            ("Date", NativeFn::DateCtor),
            ("Error", NativeFn::ErrorCtor("Error")),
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
            ("isNaN", NativeFn::IsNaN),
            ("isFinite", NativeFn::IsFinite),
            ("parseInt", NativeFn::ParseInt),
            ("parseFloat", NativeFn::ParseFloat),
            ("encodeURIComponent", NativeFn::EncodeUriComponent),
            ("decodeURIComponent", NativeFn::DecodeUriComponent),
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
        vm.builtin_nat_count = vm.native_fns.len();
        vm.builtin_closure_count = vm.closures.len();
        vm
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
        self.objects.len()
            .saturating_add(self.arrays.len())
            .saturating_add(self.closures.len().saturating_sub(self.builtin_closure_count))
            .saturating_add(self.maps.len())
            .saturating_add(self.sets.len())
            .saturating_add(self.u8arrays.len())
            .saturating_add(self.promises.len())
            .saturating_add(self.native_fns.len().saturating_sub(self.builtin_nat_count))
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
                call_args: args,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn eval_str(src: &str) -> String {
        let mut vm = RegVm::new(JsPolicy::default());
        let w = vm.eval_ts(src).expect("eval_ts should succeed");
        vm.format_word(w)
    }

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
}
