//! Deterministic fuel- and heap-bounded W^X bytecode VM core for ZeroJS.

use crate::html_dom::{Document, NodeId};
use crate::zero_js_ast::{parse_program, JsTrap};
use crate::zero_js_bytecode::{compile_program, FuncProto, Op};
use crate::zero_js_dom::{eval_binary, eval_unary, HostTag, JsPolicy, JsVal};
use std::collections::BTreeMap;

#[derive(Clone, Debug)]
pub struct Binding {
    pub val: JsVal,
    pub is_const: bool,
}

#[derive(Clone, Debug)]
pub struct EnvFrame {
    pub vars: BTreeMap<String, Binding>,
}

#[derive(Clone, Debug)]
pub struct Closure {
    pub proto: FuncProto,
    pub captured: Vec<EnvFrame>,
}

#[derive(Clone, Debug)]
pub enum ListenerTarget {
    Func(usize),
    Named(String),
}

#[derive(Clone, Debug)]
pub struct EventBinding {
    pub node_id: NodeId,
    pub event: String,
    pub handler: ListenerTarget,
}

#[derive(Clone, Debug)]
pub struct ZeroJsVm {
    pub(crate) policy: JsPolicy,
    pub(crate) envs: Vec<EnvFrame>,
    pub(crate) protos: Vec<FuncProto>,
    pub(crate) arrays: Vec<Vec<JsVal>>,
    pub(crate) objects: Vec<BTreeMap<String, JsVal>>,
    pub(crate) closures: Vec<Closure>,
    pub(crate) listeners: Vec<EventBinding>,
    pub(crate) fixtures: BTreeMap<String, String>,
    pub(crate) console_logs: Vec<String>,
    pub(crate) blocked_traps: Vec<JsTrap>,
    pub(crate) egress_attempts: Vec<String>,
    pub(crate) fuel_used: u64,
    pub(crate) call_depth: usize,
}

impl ZeroJsVm {
    pub fn new(policy: JsPolicy) -> Self {
        let mut globals = BTreeMap::new();
        for (name, tag) in [
            ("document", HostTag::Document),
            ("Math", HostTag::Math),
            ("console", HostTag::Console),
            ("blindFetch", HostTag::BlindFetch),
            ("fetch", HostTag::BlindFetch),
        ] {
            globals.insert(name.to_string(), Binding { val: JsVal::Host(tag), is_const: true });
        }
        Self {
            policy,
            envs: vec![EnvFrame { vars: globals }],
            protos: Vec::new(),
            arrays: Vec::new(),
            objects: Vec::new(),
            closures: Vec::new(),
            listeners: Vec::new(),
            fixtures: BTreeMap::new(),
            console_logs: Vec::new(),
            blocked_traps: Vec::new(),
            egress_attempts: Vec::new(),
            fuel_used: 0,
            call_depth: 0,
        }
    }

    pub fn register_fetch_fixture(&mut self, url: &str, body: &str) {
        self.fixtures.insert(url.to_string(), body.to_string());
    }

    pub fn console_logs(&self) -> &[String] { &self.console_logs }
    pub fn blocked_traps(&self) -> &[JsTrap] { &self.blocked_traps }
    pub fn egress_attempts(&self) -> &[String] { &self.egress_attempts }
    pub fn fuel_used(&self) -> u64 { self.fuel_used }
    pub fn policy(&self) -> &JsPolicy { &self.policy }

    pub fn heap_len(&self) -> usize {
        self.arrays.len().saturating_add(self.objects.len()).saturating_add(self.closures.len())
    }

    pub fn eval_script(&mut self, source: &str, doc: &mut Document) -> Result<JsVal, JsTrap> {
        let res = self.eval_script_inner(source, doc);
        if let Err(ref trap) = res {
            self.blocked_traps.push(trap.clone());
        }
        res
    }

    fn eval_script_inner(&mut self, source: &str, doc: &mut Document) -> Result<JsVal, JsTrap> {
        let prog = parse_program(source)?;
        let base = self.protos.len();
        let compiled = compile_program(&prog, base)?;
        self.protos.extend(compiled.funcs);
        self.exec_ops(&compiled.main_ops, doc)
    }

    pub(crate) fn burn_fuel(&mut self) -> Result<(), JsTrap> {
        self.fuel_used = self.fuel_used.saturating_add(1);
        if self.fuel_used > self.policy.max_fuel {
            return Err(JsTrap::FuelExhausted);
        }
        Ok(())
    }

    pub(crate) fn check_heap(&self) -> Result<(), JsTrap> {
        if self.heap_len() >= self.policy.max_heap_objects {
            return Err(JsTrap::HeapLimitExceeded);
        }
        Ok(())
    }

    pub(crate) fn exec_ops(&mut self, ops: &[Op], doc: &mut Document) -> Result<JsVal, JsTrap> {
        let mut stack: Vec<JsVal> = Vec::new();
        let mut pc: usize = 0;
        let base_env_len = self.envs.len();

        while let Some(op) = ops.get(pc) {
            self.burn_fuel()?;
            pc = pc.saturating_add(1);
            match op {
                Op::PushNull => stack.push(JsVal::Null),
                Op::PushBool(b) => stack.push(JsVal::Bool(*b)),
                Op::PushNum(n) => stack.push(JsVal::Num(*n)),
                Op::PushStr(s) => stack.push(JsVal::Str(s.clone())),
                Op::LoadVar(name) => stack.push(self.load_var(name)?),
                Op::DeclVar { name, is_const } => {
                    let val = stack.pop().unwrap_or(JsVal::Null);
                    if let Some(frame) = self.envs.last_mut() {
                        frame.vars.insert(name.clone(), Binding { val, is_const: *is_const });
                    }
                }
                Op::StoreVar(name) => {
                    self.store_var(name, stack.last().cloned().unwrap_or(JsVal::Null))?;
                }
                Op::MakeArray(n) => {
                    let start = stack.len().saturating_sub(*n);
                    let items: Vec<JsVal> = stack.drain(start..).collect();
                    stack.push(self.alloc_array(items)?);
                }
                Op::MakeObj(keys) => {
                    let start = stack.len().saturating_sub(keys.len());
                    let vals: Vec<JsVal> = stack.drain(start..).collect();
                    stack.push(self.alloc_object(keys, vals)?);
                }
                Op::MakeClosure(pid) => stack.push(self.alloc_closure(*pid)?),
                Op::GetProp(prop) => {
                    let obj = stack.pop().unwrap_or(JsVal::Null);
                    stack.push(self.get_prop(&obj, prop, doc)?);
                }
                Op::SetProp(prop) => {
                    let val = stack.pop().unwrap_or(JsVal::Null);
                    let obj = stack.pop().unwrap_or(JsVal::Null);
                    self.set_prop(&obj, prop, val.clone(), doc)?;
                    stack.push(val);
                }
                Op::GetIndex => {
                    let idx = stack.pop().unwrap_or(JsVal::Null);
                    let obj = stack.pop().unwrap_or(JsVal::Null);
                    stack.push(self.get_index(&obj, &idx, doc)?);
                }
                Op::SetIndex => {
                    let val = stack.pop().unwrap_or(JsVal::Null);
                    let idx = stack.pop().unwrap_or(JsVal::Null);
                    let obj = stack.pop().unwrap_or(JsVal::Null);
                    self.set_index(&obj, &idx, val.clone(), doc)?;
                    stack.push(val);
                }
                Op::BinOp(bop) => {
                    let r = stack.pop().unwrap_or(JsVal::Null);
                    let l = stack.pop().unwrap_or(JsVal::Null);
                    stack.push(eval_binary(*bop, &l, &r)?);
                }
                Op::UnOp(uop) => {
                    let v = stack.pop().unwrap_or(JsVal::Null);
                    stack.push(eval_unary(*uop, &v));
                }
                Op::Dup => stack.push(stack.last().cloned().unwrap_or(JsVal::Null)),
                Op::Pop => { let _ = stack.pop(); }
                Op::Jump(dst) => pc = *dst,
                Op::JumpIfFalse(dst) => {
                    if !stack.pop().unwrap_or(JsVal::Null).is_truthy() { pc = *dst; }
                }
                Op::JumpIfTrue(dst) => {
                    if stack.pop().unwrap_or(JsVal::Null).is_truthy() { pc = *dst; }
                }
                Op::Call(argc) => {
                    let start = stack.len().saturating_sub(*argc);
                    let args: Vec<JsVal> = stack.drain(start..).collect();
                    let callee = stack.pop().unwrap_or(JsVal::Null);
                    let out = self.call_value(&callee, &args, doc)?;
                    stack.push(out);
                }
                Op::CallMethod { name, argc } => {
                    let start = stack.len().saturating_sub(*argc);
                    let args: Vec<JsVal> = stack.drain(start..).collect();
                    let recv = stack.pop().unwrap_or(JsVal::Null);
                    let out = self.call_method(&recv, name, &args, doc)?;
                    stack.push(out);
                }
                Op::Return => {
                    self.envs.truncate(base_env_len);
                    return Ok(stack.pop().unwrap_or(JsVal::Null));
                }
                Op::PushScope => self.envs.push(EnvFrame { vars: BTreeMap::new() }),
                Op::PopScope => {
                    if self.envs.len() > base_env_len { let _ = self.envs.pop(); }
                }
            }
        }
        self.envs.truncate(base_env_len);
        Ok(stack.pop().unwrap_or(JsVal::Null))
    }
}
