//! Register compiler context: lexical locals, upvalue resolution, constant/symbol/IC pools.

use crate::nanbox::{JsWord, PropIc, SymId, SymbolTable};
use crate::reg_ast::RStmt;
use crate::reg_bytecode::{
    CallSite, ClassSpec, Inst, PropSite, RegOp, RegProto, RegProtoCode, UpvalDesc,
};
use crate::reg_compiler::compile_body_hoisted;
use crate::zero_js_ast::JsTrap;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;
use std::sync::Arc;

pub(crate) const SPILL_REG_FLOOR: u8 = 128;
pub(crate) const ENV_SPILL_REG: u8 = 249;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LocalKind {
    Param,
    Var,
    Lexical,
    BlockFunc,
    Catch,
}

#[derive(Clone, Debug)]
pub(crate) enum LocalSlot {
    Reg(u8),
    Env(String),
}

#[derive(Clone)]
pub(crate) struct LocalVar {
    pub name: String,
    pub slot: LocalSlot,
    pub is_const: bool,
    pub captured: bool,
    pub scope_depth: usize,
    pub kind: LocalKind,
}

#[derive(Clone, Debug)]
pub(crate) enum UpvalAccess {
    Direct(u8),
    EnvProp { env_up: u8, key: String },
}

#[derive(Clone, Debug)]
pub(crate) struct FinallyExit {
    pub loop_id: usize,
    pub is_continue: bool,
    pub kind_code: i16,
}

#[derive(Clone, Debug)]
pub(crate) struct FinallyCtx {
    pub kind_slot: LocalSlot,
    pub val_slot: LocalSlot,
    pub to_finally_jumps: Vec<usize>,
    pub has_return: bool,
    pub exits: Vec<FinallyExit>,
}

#[derive(Clone, Debug)]
pub(crate) struct TryScopeCtx {
    pub has_try_handler: bool,
    pub finally_ctx: Option<FinallyCtx>,
}

#[derive(Default)]
pub(crate) struct LoopCtx {
    pub loop_id: usize,
    pub try_scope_len: usize,
    pub labels: Vec<String>,
    pub is_block: bool,
    pub is_switch: bool,
    pub breaks: Vec<usize>,
    pub continues: Vec<usize>,
}

pub(crate) struct FuncBuilder {
    pub ops: Vec<Inst>,
    pub consts: Vec<JsWord>,
    pub const_map: HashMap<u64, u16>,
    pub syms: Vec<SymId>,
    pub sym_map: HashMap<SymId, u16>,
    pub prop_sites: Vec<PropSite>,
    pub prop_site_map: HashMap<SymId, u16>,
    pub call_sites: Vec<CallSite>,
    pub call_site_map: HashMap<(u32, u8, bool), u16>,
    pub upvals: Vec<UpvalDesc>,
    pub locals: Vec<LocalVar>,
    pub local_prev: Vec<Option<usize>>,
    pub local_head: HashMap<String, usize>,
    pub scope_depth: usize,
    pub reg_floor: u8,
    pub captured_reg_floor: u8,
    pub next_reg: u8,
    pub env_reg: Option<u8>,
    pub spill_seq: u32,
    pub temp_top: u32,
    pub loops: Vec<LoopCtx>,
    pub next_loop_id: usize,
    pub try_scopes: Vec<TryScopeCtx>,
    pub pending_labels: Vec<String>,
    pub param_count: u8,
    pub is_async: bool,
    pub is_generator: bool,
    pub is_arrow: bool,
    pub is_strict: bool,
    pub owner_class: Option<u32>,
    pub fn_name: Option<SymId>,
    pub wide_jumps: Vec<(usize, usize)>,
    pub pre_upvals: HashMap<String, UpvalAccess>,
}

pub(crate) struct Compiler<'a> {
    pub syms: &'a mut SymbolTable,
    pub strings: &'a mut Vec<String>,
    pub bigints: &'a mut Vec<i128>,
    pub proto_base: u32,
    pub class_base: u32,
    pub protos: Vec<RegProto>,
    pub classes: Vec<ClassSpec>,
    pub lazy_fns: Vec<(u32, Arc<crate::reg_compiler::LazyFnBody>)>,
    pub defer_inner: bool,
    pub stack: Vec<FuncBuilder>,
    pub top_level_lexicals: HashSet<String>,
    pub str_const_map: HashMap<String, u32>,
    pub bigint_const_map: HashMap<i128, u32>,
}

impl Compiler<'_> {
    pub fn is_top_level(&self) -> bool {
        self.stack.len() == 1 && self.stack.first().is_some_and(|fb| fb.scope_depth == 0)
    }

    pub fn enclosing_class(&self) -> Option<u32> {
        self.stack.iter().rev().find_map(|fb| fb.owner_class)
    }

    pub fn resolve_prop_name(&self, name: &str) -> Result<String, JsTrap> {
        use crate::constants::vm_sentinels::{PREFIX_PRIV, PREFIX_PRIV_FMT};
        if let Some(priv_name) = name.strip_prefix(PREFIX_PRIV) {
            let cid = self
                .enclosing_class()
                .ok_or_else(|| JsTrap::ParseError(format!("private field outside class: {priv_name}")))?;
            Ok(format!("{PREFIX_PRIV_FMT}{cid}:{priv_name}"))
        } else {
            Ok(name.to_string())
        }
    }

    pub fn push_func(&mut self, param_count: u8, is_async: bool, reserve_this: bool) {
        let mut fb = FuncBuilder {
            ops: Vec::new(), consts: Vec::new(), const_map: HashMap::new(),
            syms: Vec::new(), sym_map: HashMap::new(), prop_sites: Vec::new(),
            prop_site_map: HashMap::new(), call_sites: Vec::new(), call_site_map: HashMap::new(),
            upvals: Vec::new(), locals: Vec::new(), local_prev: Vec::new(),
            local_head: HashMap::new(), scope_depth: 0,
            reg_floor: 0, captured_reg_floor: 0, next_reg: 0, env_reg: None, spill_seq: 0, temp_top: 0,
            loops: Vec::new(), next_loop_id: 0, try_scopes: Vec::new(), pending_labels: Vec::new(),
            param_count, is_async, is_generator: false, is_arrow: false, is_strict: false,
            owner_class: None, fn_name: None, wide_jumps: Vec::new(), pre_upvals: HashMap::new(),
        };
        if reserve_this {
            Self::push_local_in(&mut fb, LocalVar {
                name: crate::constants::vm_sentinels::SENTINEL_THIS.to_string(),
                slot: LocalSlot::Reg(0),
                is_const: true,
                captured: false,
                scope_depth: 0,
                kind: LocalKind::Param,
            });
            fb.reg_floor = 1;
            fb.next_reg = 1;
        }
        self.stack.push(fb);
    }

    fn push_local_in(fb: &mut FuncBuilder, lv: LocalVar) {
        let idx = fb.locals.len();
        let prev = if !fb.local_head.is_empty() {
            fb.local_head.insert(lv.name.clone(), idx)
        } else {
            None
        };
        fb.locals.push(lv);
        fb.local_prev.push(prev);
        if fb.local_head.is_empty() && fb.locals.len() >= 16 {
            for (i, l) in fb.locals.iter().enumerate() {
                let p = fb.local_head.insert(l.name.clone(), i);
                if let Some(slot) = fb.local_prev.get_mut(i) {
                    *slot = p;
                }
            }
        }
    }

    fn pop_local_in(fb: &mut FuncBuilder) -> Option<LocalVar> {
        let lv = fb.locals.pop()?;
        let prev = fb.local_prev.pop().flatten();
        if !fb.local_head.is_empty() {
            match prev {
                Some(pi) => { fb.local_head.insert(lv.name.clone(), pi); }
                None => { fb.local_head.remove(&lv.name); }
            }
        }
        Some(lv)
    }

    pub(crate) fn push_local(&mut self, lv: LocalVar) -> Result<(), JsTrap> {
        Self::push_local_in(self.cur()?, lv);
        Ok(())
    }

    pub(crate) fn pop_local(&mut self) -> Result<Option<LocalVar>, JsTrap> {
        Ok(Self::pop_local_in(self.cur()?))
    }

    pub(crate) fn find_local_idx(fb: &FuncBuilder, name: &str) -> Option<usize> {
        if !fb.local_head.is_empty() {
            fb.local_head.get(name).copied()
        } else {
            fb.locals.iter().rposition(|l| l.name == name)
        }
    }

    pub fn pop_func(&mut self) -> Result<u32, JsTrap> {
        let mut fb = self.stack.pop().ok_or_else(|| JsTrap::RuntimeError("compiler stack".to_string()))?;
        if let Some(env_r) = fb.env_reg {
            fb.ops.insert(0, Inst::abc(RegOp::NewObj, env_r, 0, 0));
            for (wp, wt) in &mut fb.wide_jumps {
                *wp = wp.saturating_add(1);
                *wt = wt.saturating_add(1);
            }
        }
        if !fb.wide_jumps.is_empty() {
            resolve_wide_jumps(&mut fb.ops, &mut fb.wide_jumps)?;
        }
        let captured_regs = self.compute_captured_regs(&fb.ops);
        crate::compiler::reg_opt::optimize_func_ops_ctx(&mut fb.ops, &fb.consts, captured_regs);
        let reg_count = Self::compute_reg_count(&fb.ops, &fb.call_sites, fb.param_count);
        let id = self.proto_base.saturating_add(self.protos.len() as u32);
        let code = Arc::new(RegProtoCode {
            ops: fb.ops, consts: fb.consts, syms: fb.syms, call_sites: fb.call_sites,
            upvals: fb.upvals, param_count: fb.param_count, reg_count, is_async: fb.is_async,
            is_generator: fb.is_generator, is_arrow: fb.is_arrow, is_strict: fb.is_strict, owner_class: fb.owner_class, fn_name: fb.fn_name,
        });
        self.protos.push(RegProto { code, prop_sites: fb.prop_sites });
        Ok(id)
    }

    fn mark_proto_upvals(&self, pid: u32, mask: &mut [u64; 4]) -> bool {
        let Some(idx) = pid.checked_sub(self.proto_base).map(|v| v as usize) else {
            return false;
        };
        let Some(proto) = self.protos.get(idx) else {
            return false;
        };
        for u in &proto.code.upvals {
            if u.is_local {
                let r = usize::from(u.index);
                if let Some(w) = mask.get_mut(r >> 6) {
                    *w |= 1u64 << (r & 63);
                }
            }
        }
        true
    }

    fn compute_captured_regs(&self, ops: &[Inst]) -> [u64; 4] {
        let mut mask = [0u64; 4];
        let mut pc = 0usize;
        while let Some(&inst) = ops.get(pc) {
            let op = RegOp::from_u8(inst.op_u8());
            let ok = match op {
                Some(RegOp::MakeClosure) => self.mark_proto_upvals(inst.bx() as u32, &mut mask),
                Some(RegOp::DefineClassMethod) => {
                    let pid = ops.get(pc.saturating_add(1)).map_or(u32::MAX, |w| w.0);
                    self.mark_proto_upvals(pid, &mut mask)
                }
                Some(RegOp::MakeClass) => self.mark_class_upvals(inst.bx() as u32, &mut mask),
                _ => true,
            };
            if !ok {
                return [u64::MAX; 4];
            }
            pc = pc.saturating_add(if op.is_some_and(RegOp::is_wide_op) { 2 } else { 1 });
        }
        mask
    }

    fn mark_class_upvals(&self, cid: u32, mask: &mut [u64; 4]) -> bool {
        let Some(cidx) = cid.checked_sub(self.class_base).map(|v| v as usize) else {
            return false;
        };
        let Some(cls) = self.classes.get(cidx) else {
            return false;
        };
        let ctor_ok = cls.ctor_proto.is_none_or(|p| self.mark_proto_upvals(p, mask));
        let static_ok = cls.static_fields_init.is_none_or(|p| self.mark_proto_upvals(p, mask));
        let meth_ok = cls.methods.iter().all(|&(_, p)| self.mark_proto_upvals(p, mask));
        let smeth_ok = cls.static_methods.iter().all(|&(_, p)| self.mark_proto_upvals(p, mask));
        ctor_ok && static_ok && meth_ok && smeth_ok
    }

    fn compute_reg_count(ops: &[Inst], call_sites: &[crate::reg_bytecode::CallSite], param_count: u8) -> u16 {
        let mut max_r = usize::from(param_count).saturating_add(1);
        let mut i = 0usize;
        while i < ops.len() {
            let inst = ops[i];
            let op_u8 = inst.op_u8();
            if op_u8 != RegOp::Jump as u8 {
                max_r = max_r.max(inst.a().saturating_add(1));
            }
            if let Some(op) = RegOp::from_u8(op_u8) {
                match op {
                    RegOp::Call | RegOp::NewCall | RegOp::SuperCall => {
                        max_r = max_r.max(inst.b().saturating_add(inst.c()).saturating_add(1));
                    }
                    RegOp::NewArr => {
                        max_r = max_r.max(inst.b().saturating_add(inst.c()));
                    }
                    RegOp::CallMethod | RegOp::SuperMethod => {
                        if let Some(cs) = call_sites.get(inst.c()) {
                            max_r = max_r.max(inst.b().saturating_add(usize::from(cs.argc)).saturating_add(1));
                        }
                    }
                    RegOp::CallMethodWide | RegOp::SuperMethodWide => {
                        let idx = ops.get(i + 1).map_or(0, |w| w.0 as usize);
                        if let Some(cs) = call_sites.get(idx) {
                            max_r = max_r.max(inst.b().saturating_add(usize::from(cs.argc)).saturating_add(1));
                        }
                    }
                    RegOp::Move | RegOp::ForLoopRange | RegOp::AddGlobal | RegOp::Neg | RegOp::Not | RegOp::BitNot
                    | RegOp::Typeof | RegOp::GetPropIC | RegOp::SetPropIC | RegOp::GetPropOpt
                    | RegOp::ToStr | RegOp::IterLen | RegOp::GetPropICWide | RegOp::SetPropICWide
                    | RegOp::GetPropOptWide | RegOp::ObjKeys | RegOp::IterInit | RegOp::ArrayPush
                    | RegOp::ObjectSpread | RegOp::DefineClassMethod | RegOp::SuperCallSpread
                    | RegOp::SuperMethodSpread | RegOp::Await | RegOp::Yield
                    | RegOp::DynamicImport | RegOp::SetObjLitProto => {
                        max_r = max_r.max(inst.b().saturating_add(1));
                    }
                    RegOp::Add | RegOp::AddInt | RegOp::AddNum | RegOp::Sub | RegOp::Mul
                    | RegOp::Div | RegOp::Mod | RegOp::Pow | RegOp::BitAnd | RegOp::BitOr
                    | RegOp::BitXor | RegOp::Shl | RegOp::Shr | RegOp::Ushr | RegOp::Eq
                    | RegOp::Neq | RegOp::StrictEq | RegOp::StrictNeq | RegOp::Lt | RegOp::Le
                    | RegOp::Gt | RegOp::Ge | RegOp::GetIndex | RegOp::SetIndex
                    | RegOp::GetIndexOpt | RegOp::Concat | RegOp::InOp | RegOp::NewRegex
                    | RegOp::DeleteProp | RegOp::DeleteIndex | RegOp::Instanceof
                    | RegOp::IterStep | RegOp::ArraySpread | RegOp::CallSpread
                    | RegOp::CallMethodSpread | RegOp::NewCallSpread => {
                        max_r = max_r.max(inst.b().saturating_add(1)).max(inst.c().saturating_add(1));
                    }
                    _ => {}
                }
                i += if op.is_wide_op() { 2 } else { 1 };
            } else {
                i += 1;
            }
        }
        max_r.min(256) as u16
    }

    pub fn cur(&mut self) -> Result<&mut FuncBuilder, JsTrap> {
        self.stack.last_mut().ok_or_else(|| JsTrap::RuntimeError("no func builder".to_string()))
    }

    fn alloc_reg_slot(&mut self, pinned: bool) -> Result<u8, JsTrap> {
        let depth = self.stack.len();
        let fb = self.cur()?;
        let cur = if pinned { fb.reg_floor } else { fb.next_reg };
        let limit = if pinned { 248 } else { ENV_SPILL_REG };
        if cur >= limit {
            let kind = if pinned { "alloc_pinned_reg" } else { "alloc_reg" };
            return Err(JsTrap::RuntimeError(format!(
                "register file overflow ({kind} floor={} next={} depth={} ops={})",
                fb.reg_floor, fb.next_reg, depth, fb.ops.len()
            )));
        }
        let next = cur.saturating_add(1);
        if pinned {
            fb.reg_floor = next;
        }
        fb.next_reg = next;
        Ok(cur)
    }

    pub fn alloc_reg(&mut self) -> Result<u8, JsTrap> {
        self.alloc_reg_slot(false)
    }

    pub fn alloc_pinned_reg(&mut self) -> Result<u8, JsTrap> {
        self.alloc_reg_slot(true)
    }

    pub fn pin_reg(&mut self, r: u8) -> Result<u8, JsTrap> {
        let depth = self.stack.len();
        let floor = self.cur()?.reg_floor;
        if r < floor {
            self.cur()?.next_reg = floor;
            return Ok(r);
        }
        if floor >= 248 {
            let next = self.cur()?.next_reg;
            let ops_len = self.cur()?.ops.len();
            return Err(JsTrap::RuntimeError(format!(
                "register file overflow (pin_reg floor={floor} next={next} depth={depth} ops={ops_len})"
            )));
        }
        if r != floor {
            self.emit(Inst::abc(RegOp::Move, floor, r, 0));
        }
        let fb = self.cur()?;
        fb.reg_floor = floor.saturating_add(1);
        fb.next_reg = fb.reg_floor;
        Ok(floor)
    }

    pub fn rewind_scratch(&mut self) {
        if let Ok(fb) = self.cur() {
            fb.next_reg = fb.reg_floor;
        }
    }

    fn alloc_temp_slot(&mut self, is_expr: bool) -> Result<LocalSlot, JsTrap> {
        let _ = self.ensure_env_reg()?;
        let fb = self.cur()?;
        let (seq, prefix) = if is_expr {
            let s = fb.temp_top;
            fb.temp_top = s.saturating_add(1);
            (s, crate::constants::vm_sentinels::PREFIX_EXPR_TMP)
        } else {
            let s = fb.spill_seq;
            fb.spill_seq = s.saturating_add(1);
            (s, crate::constants::vm_sentinels::PREFIX_SPILL_TMP)
        };
        Ok(LocalSlot::Env(format!("{prefix}{seq}")))
    }

    pub fn alloc_env_temp_slot(&mut self) -> Result<LocalSlot, JsTrap> {
        self.alloc_temp_slot(false)
    }

    pub fn alloc_expr_temp_slot(&mut self) -> Result<LocalSlot, JsTrap> {
        self.alloc_temp_slot(true)
    }

    pub fn pin_temp(&mut self, val_r: u8) -> Result<LocalSlot, JsTrap> {
        let floor = self.cur()?.reg_floor;
        if floor < SPILL_REG_FLOOR {
            if val_r >= floor {
                Ok(LocalSlot::Reg(self.pin_reg(val_r)?))
            } else {
                let r = self.alloc_pinned_reg()?;
                self.emit(Inst::abc(RegOp::Move, r, val_r, 0));
                Ok(LocalSlot::Reg(r))
            }
        } else {
            let slot = self.alloc_env_temp_slot()?;
            self.store_local_slot(&slot, val_r)?;
            Ok(slot)
        }
    }

    pub fn alloc_pinned_temp(&mut self) -> Result<LocalSlot, JsTrap> {
        if self.cur()?.reg_floor < SPILL_REG_FLOOR {
            Ok(LocalSlot::Reg(self.alloc_pinned_reg()?))
        } else {
            self.alloc_env_temp_slot()
        }
    }

    pub fn ensure_env_if_at_limit(&mut self) -> Result<(), JsTrap> {
        let need = {
            let fb = self.cur()?;
            let spill_limit = SPILL_REG_FLOOR.max(fb.param_count.saturating_add(1));
            fb.env_reg.is_none() && fb.reg_floor >= spill_limit
        };
        if need {
            let _ = self.ensure_env_reg()?;
        }
        Ok(())
    }

    pub fn ensure_env_reg(&mut self) -> Result<u8, JsTrap> {
        if let Some(r) = self.cur()?.env_reg {
            return Ok(r);
        }
        self.cur()?.env_reg = Some(ENV_SPILL_REG);
        Ok(ENV_SPILL_REG)
    }

    pub fn alloc_local_slot(&mut self, name: &str, is_const: bool) -> Result<LocalSlot, JsTrap> {
        self.alloc_local_slot_kind(name, is_const, LocalKind::Lexical)
    }

    pub fn alloc_loop_local_slot(
        &mut self,
        name: &str,
        is_const: bool,
        need_reg: bool,
    ) -> Result<LocalSlot, JsTrap> {
        if need_reg && self.cur()?.reg_floor < 224 {
            let r = self.alloc_pinned_reg()?;
            let fb = self.cur()?;
            let scope_depth = fb.scope_depth;
            Self::push_local_in(fb, LocalVar {
                name: name.to_string(),
                slot: LocalSlot::Reg(r),
                is_const,
                captured: false,
                scope_depth,
                kind: LocalKind::Lexical,
            });
            return Ok(LocalSlot::Reg(r));
        }
        self.alloc_local_slot(name, is_const)
    }

    pub fn alloc_local_slot_kind(
        &mut self,
        name: &str,
        is_const: bool,
        kind: LocalKind,
    ) -> Result<LocalSlot, JsTrap> {
        let (reg_floor, spill_limit) = {
            let fb = self.cur()?;
            (fb.reg_floor, SPILL_REG_FLOOR.max(fb.param_count.saturating_add(1)))
        };
        let slot = if reg_floor < spill_limit {
            let r = self.alloc_pinned_reg()?;
            LocalSlot::Reg(r)
        } else {
            let _ = self.ensure_env_reg()?;
            let fb = self.cur()?;
            let seq = fb.spill_seq;
            fb.spill_seq = seq.saturating_add(1);
            let key = format!("{}{seq}:{name}", crate::constants::vm_sentinels::PREFIX_VAR_SPILL);
            LocalSlot::Env(key)
        };
        let fb = self.cur()?;
        let scope_depth = fb.scope_depth;
        Self::push_local_in(fb, LocalVar {
            name: name.to_string(),
            slot: slot.clone(),
            is_const,
            captured: false,
            scope_depth,
            kind,
        });
        Ok(slot)
    }

    pub fn store_local_slot(&mut self, slot: &LocalSlot, val_r: u8) -> Result<(), JsTrap> {
        match slot {
            LocalSlot::Reg(r) => {
                if *r != val_r {
                    self.emit(Inst::abc(RegOp::Move, *r, val_r, 0));
                }
                Ok(())
            }
            LocalSlot::Env(key) => {
                let env_r = self.ensure_env_reg()?;
                let site = self.add_prop_site(key)?;
                self.emit_set_prop(env_r, val_r, site);
                Ok(())
            }
        }
    }

    pub fn load_local_slot(&mut self, slot: &LocalSlot, hint: Option<u8>) -> Result<u8, JsTrap> {
        match slot {
            LocalSlot::Reg(r) => {
                if let Some(d) = hint {
                    if d != *r {
                        self.emit(Inst::abc(RegOp::Move, d, *r, 0));
                    }
                    Ok(d)
                } else {
                    Ok(*r)
                }
            }
            LocalSlot::Env(key) => {
                let dst = if let Some(h) = hint { h } else { self.alloc_reg()? };
                let env_r = self.ensure_env_reg()?;
                let site = self.add_prop_site(key)?;
                self.emit_get_prop(dst, env_r, site, false);
                Ok(dst)
            }
        }
    }

    pub fn release_scope(&mut self, prev_locals: usize, prev_floor: u8) -> Result<(), JsTrap> {
        let fb = self.cur()?;
        let max_cap_floor = fb.locals.get(prev_locals..).map_or(0, |sl| {
            sl.iter()
                .filter(|l| l.captured)
                .filter_map(|l| match l.slot {
                    LocalSlot::Reg(r) => Some(r.saturating_add(1)),
                    LocalSlot::Env(_) => None,
                })
                .max()
                .unwrap_or(0)
        });
        while fb.locals.len() > prev_locals {
            let _ = Self::pop_local_in(fb);
        }
        fb.captured_reg_floor = fb.captured_reg_floor.max(max_cap_floor);
        let next_floor = prev_floor.max(fb.captured_reg_floor);
        fb.reg_floor = next_floor;
        fb.next_reg = next_floor;
        Ok(())
    }

    pub fn emit(&mut self, inst: Inst) {
        if let Ok(fb) = self.cur() {
            fb.ops.push(inst);
        }
    }

    fn emit_site_op(&mut self, op: RegOp, wide_op: RegOp, a: u8, b: u8, site: u16) {
        if let Ok(s8) = u8::try_from(site) {
            self.emit(Inst::abc(op, a, b, s8));
        } else {
            self.emit(Inst::abc(wide_op, a, b, 0));
            self.emit(Inst(u32::from(site)));
        }
    }

    pub fn emit_get_prop(&mut self, dst: u8, obj: u8, site: u16, optional: bool) {
        let (op, wide) = if optional {
            (RegOp::GetPropOpt, RegOp::GetPropOptWide)
        } else {
            (RegOp::GetPropIC, RegOp::GetPropICWide)
        };
        self.emit_site_op(op, wide, dst, obj, site);
    }

    pub fn emit_set_prop(&mut self, obj: u8, val: u8, site: u16) {
        self.emit_site_op(RegOp::SetPropIC, RegOp::SetPropICWide, obj, val, site);
    }

    pub fn emit_call_method(&mut self, dst: u8, obj: u8, site: u16) {
        self.emit_site_op(RegOp::CallMethod, RegOp::CallMethodWide, dst, obj, site);
    }

    pub fn emit_super_method(&mut self, dst: u8, base: u8, site: u16) {
        self.emit_site_op(RegOp::SuperMethod, RegOp::SuperMethodWide, dst, base, site);
    }

    pub fn emit_jump(&mut self, op: RegOp, a: u8) -> Result<usize, JsTrap> {
        let fb = self.cur()?;
        let pos = fb.ops.len();
        fb.ops.push(Inst::asbx(op, a, 0));
        Ok(pos)
    }

    pub fn patch_jump(&mut self, pos: usize) -> Result<(), JsTrap> {
        let target = self.cur()?.ops.len();
        self.patch_jump_to(pos, target)
    }

    pub fn patch_jump_to(&mut self, pos: usize, target: usize) -> Result<(), JsTrap> {
        let fb = self.cur()?;
        if !patch_inst_sbx(&mut fb.ops, pos, target) {
            fb.wide_jumps.push((pos, target));
        }
        Ok(())
    }

    pub fn add_const(&mut self, w: JsWord) -> Result<u16, JsTrap> {
        let fb = self.cur()?;
        intern_with_threshold(&mut fb.consts, &mut fb.const_map, w.0, &CONST_POOL, |c| c.0, || w)
    }

    pub fn add_str_const(&mut self, s: &str) -> Result<u16, JsTrap> {
        let sid = crate::reg_compiler::intern_pool_u32(
            self.strings, &mut self.str_const_map, s, || s.to_string(), "str pool full",
        )?;
        self.add_const(JsWord::from_str_id(sid))
    }

    pub fn add_bigint_const(&mut self, v: i128) -> Result<u16, JsTrap> {
        let bid = crate::reg_compiler::intern_pool_u32(
            self.bigints, &mut self.bigint_const_map, &v, || v, "bigint pool full",
        )?;
        self.add_const(JsWord::from_bigint_id(bid))
    }

    pub fn add_sym(&mut self, name: &str) -> Result<u16, JsTrap> {
        let sym = self.syms.intern(name);
        let fb = self.cur()?;
        intern_with_threshold(&mut fb.syms, &mut fb.sym_map, sym, &SYM_POOL, |&s| s, || sym)
    }

    fn intern_prop_sym(&mut self, name: &str) -> Result<SymId, JsTrap> {
        let resolved = self.resolve_prop_name(name)?;
        Ok(self.syms.intern(&resolved))
    }

    pub fn add_prop_site(&mut self, name: &str) -> Result<u16, JsTrap> {
        let sym = self.intern_prop_sym(name)?;
        let fb = self.cur()?;
        intern_with_threshold(
            &mut fb.prop_sites,
            &mut fb.prop_site_map,
            sym,
            &PROP_SITE_POOL,
            |s| s.sym,
            || PropSite { sym, ic: PropIc::default() },
        )
    }

    pub fn add_call_site(&mut self, name: &str, argc: u8, optional: bool) -> Result<u16, JsTrap> {
        let sym = self.intern_prop_sym(name)?;
        let fb = self.cur()?;
        intern_with_threshold(
            &mut fb.call_sites,
            &mut fb.call_site_map,
            (sym.0, argc, optional),
            &CALL_SITE_POOL,
            |s| (s.sym.0, s.argc, s.optional),
            || CallSite { sym, argc, optional },
        )
    }

    pub fn resolve_local_slot(&self, func_idx: usize, name: &str) -> Option<(LocalSlot, bool)> {
        let fb = self.stack.get(func_idx)?;
        let idx = Self::find_local_idx(fb, name)?;
        fb.locals.get(idx).map(|l| (l.slot.clone(), l.is_const))
    }

    pub fn resolve_current_scope_slot(&self, name: &str) -> Option<(LocalSlot, bool)> {
        let fb = self.stack.last()?;
        let depth = fb.scope_depth;
        fb.locals
            .iter()
            .rev()
            .take_while(|l| l.scope_depth == depth)
            .find(|l| l.name == name)
            .map(|l| (l.slot.clone(), l.is_const))
    }

    pub fn resolve_upval_access(&mut self, func_idx: usize, name: &str) -> Option<UpvalAccess> {
        if let Some(acc) = self.stack.get(func_idx).and_then(|fb| fb.pre_upvals.get(name)).cloned() {
            return Some(acc);
        }
        if func_idx == 0 {
            return None;
        }
        let parent = func_idx.saturating_sub(1);
        let found = self.stack.get(parent).and_then(|pfb| {
            let idx = Self::find_local_idx(pfb, name)?;
            pfb.locals.get(idx).map(|l| (idx, l.slot.clone()))
        });
        if let Some((idx, slot)) = found {
            match slot {
                LocalSlot::Reg(reg) => {
                    if let Some(loc) = self.stack.get_mut(parent).and_then(|p| p.locals.get_mut(idx)) {
                        loc.captured = true;
                    }
                    return self.add_upval(func_idx, true, reg).map(UpvalAccess::Direct);
                }
                LocalSlot::Env(key) => {
                    let env_r = self.stack.get(parent)?.env_reg?;
                    if let Some(loc) = self.stack.get_mut(parent).and_then(|p| p.locals.get_mut(idx)) {
                        loc.captured = true;
                    }
                    let env_up = self.add_upval(func_idx, true, env_r)?;
                    return Some(UpvalAccess::EnvProp { env_up, key });
                }
            }
        }
        match self.resolve_upval_access(parent, name)? {
            UpvalAccess::Direct(up) => self.add_upval(func_idx, false, up).map(UpvalAccess::Direct),
            UpvalAccess::EnvProp { env_up, key } => {
                let my_env_up = self.add_upval(func_idx, false, env_up)?;
                Some(UpvalAccess::EnvProp { env_up: my_env_up, key })
            }
        }
    }

    fn access_upval_slot(&mut self, is_store: bool, acc: &UpvalAccess, reg: u8) -> Result<(), JsTrap> {
        match acc {
            UpvalAccess::Direct(up) => {
                let op = if is_store { RegOp::StoreUpval } else { RegOp::LoadUpval };
                self.emit(Inst::abx(op, reg, u16::from(*up)));
                Ok(())
            }
            UpvalAccess::EnvProp { env_up, key } => {
                let saved = self.cur()?.next_reg;
                let env_r = if is_store { self.alloc_reg()? } else { reg };
                let site = self.add_prop_site(key)?;
                self.emit(Inst::abx(RegOp::LoadUpval, env_r, u16::from(*env_up)));
                if is_store {
                    self.emit_set_prop(env_r, reg, site);
                    self.cur()?.next_reg = saved;
                } else {
                    self.emit_get_prop(reg, env_r, site, false);
                }
                Ok(())
            }
        }
    }

    pub fn load_upval_access(&mut self, acc: &UpvalAccess, dst: u8) -> Result<(), JsTrap> {
        self.access_upval_slot(false, acc, dst)
    }

    pub fn store_upval_access(&mut self, acc: &UpvalAccess, val_r: u8) -> Result<(), JsTrap> {
        self.access_upval_slot(true, acc, val_r)
    }

    fn add_upval(&mut self, func_idx: usize, is_local: bool, index: u8) -> Option<u8> {
        let fb = self.stack.get_mut(func_idx)?;
        if let Some(pos) = fb.upvals.iter().position(|u| u.is_local == is_local && u.index == index) {
            return Some(pos as u8);
        }
        let idx = fb.upvals.len();
        if idx >= 250 {
            return None;
        }
        fb.upvals.push(UpvalDesc { is_local, index });
        Some(idx as u8)
    }

    pub fn set_proto_name(&mut self, pid: u32, name: &str) {
        if let Some(i) = pid.checked_sub(self.proto_base).map(|v| v as usize) {
            let s = self.syms.intern(name);
            if let Some(c) = self.protos.get_mut(i).and_then(|p| Arc::get_mut(&mut p.code)) {
                c.fn_name = Some(s);
            }
        }
    }

    pub fn compile_func_body(
        &mut self,
        params: &[String],
        body: &[RStmt],
        is_async: bool,
        is_generator: bool,
    ) -> Result<u32, JsTrap> {
        self.compile_method_body(params, body, is_async, is_generator, None)
    }

    pub fn compile_arrow_body(
        &mut self,
        params: &[String],
        body: &[RStmt],
        is_async: bool,
    ) -> Result<u32, JsTrap> {
        self.compile_body_inner(params, body, is_async, false, None, true)
    }

    pub fn compile_method_body(
        &mut self,
        params: &[String],
        body: &[RStmt],
        is_async: bool,
        is_generator: bool,
        owner_class: Option<u32>,
    ) -> Result<u32, JsTrap> {
        self.compile_body_inner(params, body, is_async, is_generator, owner_class, false)
    }

    fn compile_body_inner(
        &mut self,
        params: &[String],
        body: &[RStmt],
        is_async: bool,
        is_generator: bool,
        owner_class: Option<u32>,
        is_arrow: bool,
    ) -> Result<u32, JsTrap> {
        let enclosing_strict = self.stack.last().is_some_and(|fb| fb.is_strict);
        let is_strict = enclosing_strict
            || owner_class.is_some()
            || crate::reg_compiler::has_use_strict_directive(body);
        if is_strict {
            super::reg_syntax_laws::validate_compiled_strict_params(params)?;
        }
        if self.defer_inner {
            return crate::reg_compiler::reg_lazy::defer_func_body(
                self, params, body, is_async, is_generator, owner_class, is_arrow, is_strict,
            );
        }
        self.push_func(params.len() as u8, is_async, !is_arrow);
        let fb = self.cur()?;
        fb.is_generator = is_generator;
        fb.is_arrow = is_arrow;
        fb.is_strict = is_strict;
        fb.owner_class = owner_class;
        if is_arrow {
            fb.reg_floor = 1;
            fb.next_reg = 1;
        }
        for p in params {
            let _ = self.alloc_local_slot_kind(p, false, LocalKind::Param)?;
        }
        compile_body_hoisted(self, body)?;
        let undef = self.alloc_reg()?;
        self.emit(Inst::abc(RegOp::LoadSpec, undef, 0, 0));
        self.emit(Inst::abc(RegOp::Return, undef, 0, 0));
        self.pop_func()
    }
}

struct InternPolicy {
    threshold: usize,
    dedupe_below: bool,
    err_msg: &'static str,
}

const CONST_POOL: InternPolicy =
    InternPolicy { threshold: 16, dedupe_below: true, err_msg: "const pool full" };
const SYM_POOL: InternPolicy =
    InternPolicy { threshold: 16, dedupe_below: true, err_msg: "sym pool full" };
const PROP_SITE_POOL: InternPolicy =
    InternPolicy { threshold: 128, dedupe_below: false, err_msg: "prop site overflow" };
const CALL_SITE_POOL: InternPolicy =
    InternPolicy { threshold: 16, dedupe_below: true, err_msg: "call site overflow" };

/// Interns a pool item with linear dedupe below `threshold` (when enabled) and O(1) map lookup at/above `threshold`.
#[inline]
fn intern_with_threshold<T, K, FK, FT>(
    items: &mut Vec<T>,
    map: &mut HashMap<K, u16>,
    key: K,
    policy: &InternPolicy,
    key_of: FK,
    make_item: FT,
) -> Result<u16, JsTrap>
where
    K: Eq + Hash + Copy,
    FK: Fn(&T) -> K,
    FT: FnOnce() -> T,
{
    if !map.is_empty() {
        if let Some(&pos) = map.get(&key) {
            return Ok(pos);
        }
    } else if policy.dedupe_below {
        if let Some(pos) = items.iter().position(|item| key_of(item) == key) {
            return Ok(pos as u16);
        }
    }
    let idx = items.len();
    let pos = u16::try_from(idx).map_err(|_| JsTrap::RuntimeError(policy.err_msg.to_string()))?;
    items.push(make_item());
    if items.len() >= policy.threshold {
        if map.is_empty() {
            for (i, item) in items.iter().enumerate() {
                map.entry(key_of(item)).or_insert(i as u16);
            }
        } else {
            map.insert(key, pos);
        }
    }
    Ok(pos)
}

impl Compiler<'_> {
    fn push_loop_entry(&mut self, labels: Vec<String>, is_block: bool, is_switch: bool) -> Result<(), JsTrap> {
        let fb = self.cur()?;
        let loop_id = fb.next_loop_id;
        fb.next_loop_id = loop_id.saturating_add(1);
        let try_scope_len = fb.try_scopes.len();
        fb.loops.push(LoopCtx {
            loop_id,
            try_scope_len,
            labels,
            is_block,
            is_switch,
            breaks: Vec::new(),
            continues: Vec::new(),
        });
        Ok(())
    }

    pub(crate) fn push_loop_ctx(&mut self) -> Result<(), JsTrap> {
        let labels = std::mem::take(&mut self.cur()?.pending_labels);
        self.push_loop_entry(labels, false, false)
    }

    pub(crate) fn push_switch_ctx(&mut self) -> Result<(), JsTrap> {
        let labels = std::mem::take(&mut self.cur()?.pending_labels);
        self.push_loop_entry(labels, false, true)
    }

    pub(crate) fn push_labeled_block_ctx(&mut self, labels: Vec<String>) -> Result<(), JsTrap> {
        self.push_loop_entry(labels, true, false)
    }
}

fn is_rel_jump_op(op: RegOp) -> bool {
    matches!(
        op,
        RegOp::Jump | RegOp::JumpIfFalse | RegOp::JumpIfTrue | RegOp::JumpIfNullish | RegOp::TryPush
    )
}

fn patch_inst_sbx(ops: &mut [Inst], pos: usize, target: usize) -> bool {
    let delta = (target as i32) - (pos as i32) - 1;
    let Ok(sbx) = i16::try_from(delta) else {
        return false;
    };
    if let Some(slot) = ops.get_mut(pos) {
        let a = slot.a() as u8;
        if let Some(op) = RegOp::from_u8(slot.op_u8()) {
            *slot = Inst::asbx(op, a, sbx);
        }
    }
    true
}

fn find_trampoline_mid(ops: &[Inst], raw_mid: usize) -> usize {
    let mut wide_data = vec![false; ops.len().saturating_add(1)];
    let mut skip = false;
    for (pc, inst) in ops.iter().enumerate() {
        if skip {
            if let Some(slot) = wide_data.get_mut(pc) {
                *slot = true;
            }
            skip = false;
            continue;
        }
        if RegOp::from_u8(inst.op_u8()).is_some_and(RegOp::is_wide_op) {
            skip = true;
        }
    }
    let mut mid = raw_mid.min(ops.len());
    for _ in 0..8 {
        if wide_data.get(mid).copied().unwrap_or(false) {
            mid = mid.saturating_add(1);
        }
        let scan_end = mid.saturating_add(260).min(ops.len());
        let mut bumped = false;
        let mut pc = mid;
        while pc < scan_end {
            if !wide_data.get(pc).copied().unwrap_or(false) {
                if let Some(inst) = ops.get(pc) {
                    if RegOp::from_u8(inst.op_u8()) == Some(RegOp::ForLoopRange) {
                        let span_start = pc.saturating_sub(usize::from(inst.c()));
                        if span_start <= mid {
                            mid = pc.saturating_add(1);
                            bumped = true;
                            break;
                        }
                    }
                }
            }
            pc = pc.saturating_add(1);
        }
        if !bumped {
            break;
        }
    }
    mid.min(ops.len())
}

fn resolve_wide_jumps(
    ops: &mut Vec<Inst>,
    wide_jumps: &mut Vec<(usize, usize)>,
) -> Result<(), JsTrap> {
    for _ in 0..4096 {
        let Some((pos, target)) = wide_jumps.pop() else {
            return Ok(());
        };
        if patch_inst_sbx(ops, pos, target) {
            continue;
        }
        let raw_mid = if target > pos {
            pos.saturating_add(24000)
        } else {
            pos.saturating_sub(24000)
        };
        let mid = find_trampoline_mid(ops, raw_mid);
        ops.splice(mid..mid, [Inst::asbx(RegOp::Jump, 0, 1), Inst::asbx(RegOp::Jump, 0, 0)]);

        let mut promoted: Vec<(usize, usize)> = Vec::new();
        let mut pc = 0usize;
        while pc < ops.len() {
            if pc == mid || pc == mid.saturating_add(1) {
                pc = pc.saturating_add(1);
                continue;
            }
            let inst = ops.get(pc).copied().unwrap_or(Inst(0));
            let Some(op) = RegOp::from_u8(inst.op_u8()) else {
                pc = pc.saturating_add(1);
                continue;
            };
            if op.is_wide_op() {
                pc = pc.saturating_add(2);
                continue;
            }
            if is_rel_jump_op(op) {
                let orig_pc = if pc < mid { pc } else { pc.saturating_sub(2) };
                if orig_pc != pos && !wide_jumps.iter().any(|&(wp, _)| wp == orig_pc) {
                    let orig_target = ((orig_pc as isize) + 1 + (inst.sbx() as isize)) as usize;
                    let new_target = if orig_target >= mid {
                        orig_target.saturating_add(2)
                    } else {
                        orig_target
                    };
                    if !patch_inst_sbx(ops, pc, new_target) {
                        promoted.push((pc, new_target));
                    }
                }
            }
            pc = pc.saturating_add(1);
        }

        for (wp, wt) in wide_jumps.iter_mut() {
            if *wp >= mid {
                *wp = wp.saturating_add(2);
            }
            if *wt >= mid {
                *wt = wt.saturating_add(2);
            }
        }
        wide_jumps.extend(promoted);

        let new_pos = if pos >= mid { pos.saturating_add(2) } else { pos };
        let new_target = if target >= mid { target.saturating_add(2) } else { target };
        let tramp = mid.saturating_add(1);
        if !patch_inst_sbx(ops, new_pos, tramp) {
            return Err(JsTrap::RuntimeError("jump overflow".to_string()));
        }
        if !patch_inst_sbx(ops, tramp, new_target) {
            wide_jumps.push((tramp, new_target));
        }
    }
    if wide_jumps.is_empty() {
        Ok(())
    } else {
        Err(JsTrap::RuntimeError("jump overflow".to_string()))
    }
}
