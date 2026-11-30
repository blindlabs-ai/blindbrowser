//! Register compiler context: lexical locals, upvalue resolution, constant/symbol/IC pools.

use crate::nanbox::{JsWord, PropIc, SymId, SymbolTable};
use crate::reg_ast::RStmt;
use crate::reg_bytecode::{
    CallSite, ClassSpec, Inst, PropSite, RegOp, RegProto, RegProtoCode, UpvalDesc,
};
use crate::reg_compiler::compile_body_hoisted;
use crate::zero_js_ast::JsTrap;
use std::collections::HashMap;
use std::sync::Arc;

pub(crate) const SPILL_REG_FLOOR: u8 = 128;
pub(crate) const ENV_SPILL_REG: u8 = 249;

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
}

#[derive(Clone, Debug)]
pub(crate) enum UpvalAccess {
    Direct(u8),
    EnvProp { env_up: u8, key: String },
}

#[derive(Default)]
pub(crate) struct LoopCtx {
    pub labels: Vec<String>,
    pub is_block: bool,
    pub breaks: Vec<usize>,
    pub continues: Vec<usize>,
}

pub(crate) struct FuncBuilder {
    pub ops: Vec<Inst>,
    pub consts: Vec<JsWord>,
    pub syms: Vec<SymId>,
    pub prop_sites: Vec<PropSite>,
    pub prop_site_map: HashMap<SymId, u16>,
    pub call_sites: Vec<CallSite>,
    pub upvals: Vec<UpvalDesc>,
    pub locals: Vec<LocalVar>,
    pub scope_depth: usize,
    pub reg_floor: u8,
    pub next_reg: u8,
    pub env_reg: Option<u8>,
    pub spill_seq: u32,
    pub temp_top: u32,
    pub loops: Vec<LoopCtx>,
    pub pending_labels: Vec<String>,
    pub param_count: u8,
    pub is_async: bool,
    pub is_arrow: bool,
    pub owner_class: Option<u32>,
    pub wide_jumps: Vec<(usize, usize)>,
}

pub(crate) struct Compiler<'a> {
    pub syms: &'a mut SymbolTable,
    pub strings: &'a mut Vec<String>,
    pub bigints: &'a mut Vec<i128>,
    pub proto_base: u32,
    pub class_base: u32,
    pub protos: Vec<RegProto>,
    pub classes: Vec<ClassSpec>,
    pub stack: Vec<FuncBuilder>,
}

impl Compiler<'_> {
    pub fn is_top_level(&self) -> bool {
        self.stack.len() == 1 && self.stack.first().is_some_and(|fb| fb.scope_depth == 0)
    }

    pub fn enclosing_class(&self) -> Option<u32> {
        self.stack.iter().rev().find_map(|fb| fb.owner_class)
    }

    pub fn resolve_prop_name(&self, name: &str) -> Result<String, JsTrap> {
        if let Some(priv_name) = name.strip_prefix("\x01priv:") {
            let cid = self
                .enclosing_class()
                .ok_or_else(|| JsTrap::ParseError(format!("private field outside class: {priv_name}")))?;
            Ok(format!("\x01p{cid}:{priv_name}"))
        } else {
            Ok(name.to_string())
        }
    }

    pub fn push_func(&mut self, param_count: u8, is_async: bool, reserve_this: bool) {
        let mut fb = FuncBuilder {
            ops: Vec::new(), consts: Vec::new(), syms: Vec::new(), prop_sites: Vec::new(),
            prop_site_map: HashMap::new(),
            call_sites: Vec::new(), upvals: Vec::new(), locals: Vec::new(), scope_depth: 0,
            reg_floor: 0, next_reg: 0, env_reg: None, spill_seq: 0, temp_top: 0,
            loops: Vec::new(), pending_labels: Vec::new(), param_count, is_async, is_arrow: false, owner_class: None,
            wide_jumps: Vec::new(),
        };
        if reserve_this {
            fb.locals.push(LocalVar {
                name: "\x01this".to_string(),
                slot: LocalSlot::Reg(0),
                is_const: true,
                captured: false,
            });
            fb.reg_floor = 1;
            fb.next_reg = 1;
        }
        self.stack.push(fb);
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
        let id = self.proto_base.saturating_add(self.protos.len() as u32);
        let code = Arc::new(RegProtoCode {
            ops: fb.ops, consts: fb.consts, syms: fb.syms, call_sites: fb.call_sites,
            upvals: fb.upvals, param_count: fb.param_count, is_async: fb.is_async,
            owner_class: fb.owner_class,
        });
        self.protos.push(RegProto { code, prop_sites: fb.prop_sites });
        Ok(id)
    }

    pub fn cur(&mut self) -> Result<&mut FuncBuilder, JsTrap> {
        self.stack.last_mut().ok_or_else(|| JsTrap::RuntimeError("no func builder".to_string()))
    }

    pub fn alloc_reg(&mut self) -> Result<u8, JsTrap> {
        let depth = self.stack.len();
        let fb = self.cur()?;
        if fb.next_reg >= ENV_SPILL_REG {
            return Err(JsTrap::RuntimeError(format!(
                "register file overflow (alloc_reg next={} floor={} depth={} ops={})",
                fb.next_reg, fb.reg_floor, depth, fb.ops.len()
            )));
        }
        let r = fb.next_reg;
        fb.next_reg = fb.next_reg.saturating_add(1);
        Ok(r)
    }

    pub fn alloc_pinned_reg(&mut self) -> Result<u8, JsTrap> {
        let depth = self.stack.len();
        let fb = self.cur()?;
        if fb.reg_floor >= 248 {
            return Err(JsTrap::RuntimeError(format!(
                "register file overflow (alloc_pinned_reg floor={} next={} depth={} ops={})",
                fb.reg_floor, fb.next_reg, depth, fb.ops.len()
            )));
        }
        let r = fb.reg_floor;
        fb.reg_floor = r.saturating_add(1);
        fb.next_reg = fb.reg_floor;
        Ok(r)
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

    pub fn alloc_env_temp_slot(&mut self) -> Result<LocalSlot, JsTrap> {
        let _ = self.ensure_env_reg()?;
        let fb = self.cur()?;
        let seq = fb.spill_seq;
        fb.spill_seq = seq.saturating_add(1);
        Ok(LocalSlot::Env(format!("\x01t{seq}")))
    }

    pub fn alloc_expr_temp_slot(&mut self) -> Result<LocalSlot, JsTrap> {
        let _ = self.ensure_env_reg()?;
        let fb = self.cur()?;
        let seq = fb.temp_top;
        fb.temp_top = seq.saturating_add(1);
        Ok(LocalSlot::Env(format!("\x01e{seq}")))
    }

    pub fn pin_temp(&mut self, val_r: u8) -> Result<LocalSlot, JsTrap> {
        if self.cur()?.reg_floor < SPILL_REG_FLOOR {
            Ok(LocalSlot::Reg(self.pin_reg(val_r)?))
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
        let (reg_floor, spill_limit) = {
            let fb = self.cur()?;
            (fb.reg_floor, SPILL_REG_FLOOR.max(fb.param_count.saturating_add(1)))
        };
        if reg_floor < spill_limit {
            let r = self.alloc_pinned_reg()?;
            let slot = LocalSlot::Reg(r);
            let fb = self.cur()?;
            fb.locals.push(LocalVar {
                name: name.to_string(),
                slot: slot.clone(),
                is_const,
                captured: false,
            });
            return Ok(slot);
        }
        let _ = self.ensure_env_reg()?;
        let fb = self.cur()?;
        let seq = fb.spill_seq;
        fb.spill_seq = seq.saturating_add(1);
        let key = format!("\x01v{seq}:{name}");
        let slot = LocalSlot::Env(key);
        fb.locals.push(LocalVar {
            name: name.to_string(),
            slot: slot.clone(),
            is_const,
            captured: false,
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
        fb.locals.truncate(prev_locals);
        let next_floor = prev_floor.max(max_cap_floor);
        fb.reg_floor = next_floor;
        fb.next_reg = next_floor;
        Ok(())
    }

    pub fn emit(&mut self, inst: Inst) {
        if let Ok(fb) = self.cur() {
            fb.ops.push(inst);
        }
    }

    pub fn emit_get_prop(&mut self, dst: u8, obj: u8, site: u16, optional: bool) {
        if let Ok(s8) = u8::try_from(site) {
            let op = if optional { RegOp::GetPropOpt } else { RegOp::GetPropIC };
            self.emit(Inst::abc(op, dst, obj, s8));
        } else {
            let op = if optional { RegOp::GetPropOptWide } else { RegOp::GetPropICWide };
            self.emit(Inst::abc(op, dst, obj, 0));
            self.emit(Inst(u32::from(site)));
        }
    }

    pub fn emit_set_prop(&mut self, obj: u8, val: u8, site: u16) {
        if let Ok(s8) = u8::try_from(site) {
            self.emit(Inst::abc(RegOp::SetPropIC, obj, val, s8));
        } else {
            self.emit(Inst::abc(RegOp::SetPropICWide, obj, val, 0));
            self.emit(Inst(u32::from(site)));
        }
    }

    pub fn emit_call_method(&mut self, dst: u8, obj: u8, site: u16) {
        if let Ok(s8) = u8::try_from(site) {
            self.emit(Inst::abc(RegOp::CallMethod, dst, obj, s8));
        } else {
            self.emit(Inst::abc(RegOp::CallMethodWide, dst, obj, 0));
            self.emit(Inst(u32::from(site)));
        }
    }

    pub fn emit_super_method(&mut self, dst: u8, base: u8, site: u16) {
        if let Ok(s8) = u8::try_from(site) {
            self.emit(Inst::abc(RegOp::SuperMethod, dst, base, s8));
        } else {
            self.emit(Inst::abc(RegOp::SuperMethodWide, dst, base, 0));
            self.emit(Inst(u32::from(site)));
        }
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
        let delta = (target as i32) - (pos as i32) - 1;
        if let Ok(sbx) = i16::try_from(delta) {
            if let Some(slot) = fb.ops.get_mut(pos) {
                let a = slot.a() as u8;
                if let Some(op) = RegOp::from_u8(slot.op_u8()) {
                    *slot = Inst::asbx(op, a, sbx);
                }
            }
        } else {
            fb.wide_jumps.push((pos, target));
        }
        Ok(())
    }

    pub fn add_const(&mut self, w: JsWord) -> Result<u16, JsTrap> {
        let fb = self.cur()?;
        if let Some(pos) = fb.consts.iter().position(|&c| c == w) {
            return Ok(pos as u16);
        }
        let idx = fb.consts.len();
        fb.consts.push(w);
        u16::try_from(idx).map_err(|_| JsTrap::RuntimeError("const pool full".to_string()))
    }

    pub fn add_str_const(&mut self, s: &str) -> Result<u16, JsTrap> {
        let sid = self.strings.len() as u32;
        self.strings.push(s.to_string());
        self.add_const(JsWord::from_str_id(sid))
    }

    pub fn add_bigint_const(&mut self, v: i128) -> Result<u16, JsTrap> {
        let bid = self.bigints.len() as u32;
        self.bigints.push(v);
        self.add_const(JsWord::from_bigint_id(bid))
    }

    pub fn add_sym(&mut self, name: &str) -> Result<u16, JsTrap> {
        let sym = self.syms.intern(name);
        let fb = self.cur()?;
        if let Some(pos) = fb.syms.iter().position(|&x| x == sym) {
            return Ok(pos as u16);
        }
        let idx = fb.syms.len();
        fb.syms.push(sym);
        u16::try_from(idx).map_err(|_| JsTrap::RuntimeError("sym pool full".to_string()))
    }

    pub fn add_prop_site(&mut self, name: &str) -> Result<u16, JsTrap> {
        let resolved = self.resolve_prop_name(name)?;
        let sym = self.syms.intern(&resolved);
        let fb = self.cur()?;
        if fb.prop_sites.len() >= 128 {
            if let Some(&pos) = fb.prop_site_map.get(&sym) {
                return Ok(pos);
            }
        }
        let idx = fb.prop_sites.len();
        let pos = u16::try_from(idx).map_err(|_| JsTrap::RuntimeError("prop site overflow".to_string()))?;
        fb.prop_sites.push(PropSite { sym, ic: PropIc::default() });
        if fb.prop_sites.len() >= 128 {
            if fb.prop_site_map.is_empty() {
                for (i, s) in fb.prop_sites.iter().enumerate() {
                    fb.prop_site_map.entry(s.sym).or_insert(i as u16);
                }
            } else {
                fb.prop_site_map.insert(sym, pos);
            }
        }
        Ok(pos)
    }

    pub fn add_call_site(&mut self, name: &str, argc: u8, optional: bool) -> Result<u16, JsTrap> {
        let resolved = self.resolve_prop_name(name)?;
        let sym = self.syms.intern(&resolved);
        let fb = self.cur()?;
        if let Some(pos) = fb.call_sites.iter().position(|s| {
            s.sym == sym && s.argc == argc && s.optional == optional
        }) {
            return Ok(pos as u16);
        }
        let idx = fb.call_sites.len();
        fb.call_sites.push(CallSite { sym, argc, optional });
        u16::try_from(idx).map_err(|_| JsTrap::RuntimeError("call site overflow".to_string()))
    }

    pub fn resolve_local_slot(&self, func_idx: usize, name: &str) -> Option<(LocalSlot, bool)> {
        let fb = self.stack.get(func_idx)?;
        fb.locals.iter().rev().find(|l| l.name == name).map(|l| (l.slot.clone(), l.is_const))
    }

    pub fn resolve_upval_access(&mut self, func_idx: usize, name: &str) -> Option<UpvalAccess> {
        if func_idx == 0 {
            return None;
        }
        let parent = func_idx.saturating_sub(1);
        if let Some((slot, _)) = self.resolve_local_slot(parent, name) {
            match slot {
                LocalSlot::Reg(reg) => {
                    if let Some(pfb) = self.stack.get_mut(parent) {
                        if let Some(loc) = pfb.locals.iter_mut().rev().find(|l| l.name == name) {
                            loc.captured = true;
                        }
                    }
                    return self.add_upval(func_idx, true, reg).map(UpvalAccess::Direct);
                }
                LocalSlot::Env(key) => {
                    let env_r = self.stack.get(parent)?.env_reg?;
                    if let Some(pfb) = self.stack.get_mut(parent) {
                        if let Some(loc) = pfb.locals.iter_mut().rev().find(|l| l.name == name) {
                            loc.captured = true;
                        }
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

    pub fn load_upval_access(&mut self, acc: &UpvalAccess, dst: u8) -> Result<(), JsTrap> {
        match acc {
            UpvalAccess::Direct(up) => {
                self.emit(Inst::abx(RegOp::LoadUpval, dst, u16::from(*up)));
                Ok(())
            }
            UpvalAccess::EnvProp { env_up, key } => {
                let site = self.add_prop_site(key)?;
                self.emit(Inst::abx(RegOp::LoadUpval, dst, u16::from(*env_up)));
                self.emit_get_prop(dst, dst, site, false);
                Ok(())
            }
        }
    }

    pub fn store_upval_access(&mut self, acc: &UpvalAccess, val_r: u8) -> Result<(), JsTrap> {
        match acc {
            UpvalAccess::Direct(up) => {
                self.emit(Inst::abx(RegOp::StoreUpval, val_r, u16::from(*up)));
                Ok(())
            }
            UpvalAccess::EnvProp { env_up, key } => {
                let saved = self.cur()?.next_reg;
                let env_tmp = self.alloc_reg()?;
                let site = self.add_prop_site(key)?;
                self.emit(Inst::abx(RegOp::LoadUpval, env_tmp, u16::from(*env_up)));
                self.emit_set_prop(env_tmp, val_r, site);
                self.cur()?.next_reg = saved;
                Ok(())
            }
        }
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

    pub fn compile_func_body(
        &mut self,
        params: &[String],
        body: &[RStmt],
        is_async: bool,
    ) -> Result<u32, JsTrap> {
        self.compile_method_body(params, body, is_async, None)
    }

    pub fn compile_arrow_body(
        &mut self,
        params: &[String],
        body: &[RStmt],
        is_async: bool,
    ) -> Result<u32, JsTrap> {
        self.compile_body_inner(params, body, is_async, None, true)
    }

    pub fn compile_method_body(
        &mut self,
        params: &[String],
        body: &[RStmt],
        is_async: bool,
        owner_class: Option<u32>,
    ) -> Result<u32, JsTrap> {
        self.compile_body_inner(params, body, is_async, owner_class, false)
    }

    fn compile_body_inner(
        &mut self,
        params: &[String],
        body: &[RStmt],
        is_async: bool,
        owner_class: Option<u32>,
        is_arrow: bool,
    ) -> Result<u32, JsTrap> {
        self.push_func(params.len() as u8, is_async, !is_arrow);
        let fb = self.cur()?;
        fb.is_arrow = is_arrow;
        fb.owner_class = owner_class;
        if is_arrow {
            fb.reg_floor = 1;
            fb.next_reg = 1;
        }
        for p in params {
            let _ = self.alloc_local_slot(p, false)?;
        }
        compile_body_hoisted(self, body)?;
        let undef = self.alloc_reg()?;
        self.emit(Inst::abc(RegOp::LoadSpec, undef, 0, 0));
        self.emit(Inst::abc(RegOp::Return, undef, 0, 0));
        self.pop_func()
    }
}

fn is_wide_op(op: RegOp) -> bool {
    matches!(
        op,
        RegOp::GetPropICWide
            | RegOp::SetPropICWide
            | RegOp::GetPropOptWide
            | RegOp::CallMethodWide
            | RegOp::SuperMethodWide
            | RegOp::CallMethodSpread
            | RegOp::DefineClassMethod
    )
}

impl Compiler<'_> {
    pub(crate) fn push_loop_ctx(&mut self) -> Result<(), JsTrap> {
        let fb = self.cur()?;
        let labels = std::mem::take(&mut fb.pending_labels);
        fb.loops.push(LoopCtx { labels, is_block: false, breaks: Vec::new(), continues: Vec::new() });
        Ok(())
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
        if RegOp::from_u8(inst.op_u8()).is_some_and(is_wide_op) {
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
            if is_wide_op(op) {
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
