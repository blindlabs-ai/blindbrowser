//! Register compiler context: lexical locals, upvalue resolution, constant/symbol/IC pools.

use crate::nanbox::{JsWord, PropIc, SymId, SymbolTable};
use crate::reg_ast::RStmt;
use crate::reg_bytecode::{
    CallSite, ClassSpec, Inst, PropSite, RegOp, RegProto, RegProtoCode, UpvalDesc,
};
use crate::reg_compiler::compile_stmt;
use crate::zero_js_ast::{is_forbidden_prop, JsTrap};
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct LocalVar {
    pub name: String,
    pub reg: u8,
    pub is_const: bool,
    pub captured: bool,
}

#[derive(Default)]
pub(crate) struct LoopCtx {
    pub breaks: Vec<usize>,
    pub continues: Vec<usize>,
}

pub(crate) struct FuncBuilder {
    pub ops: Vec<Inst>,
    pub consts: Vec<JsWord>,
    pub syms: Vec<SymId>,
    pub prop_sites: Vec<PropSite>,
    pub call_sites: Vec<CallSite>,
    pub upvals: Vec<UpvalDesc>,
    pub locals: Vec<LocalVar>,
    pub scope_depth: usize,
    pub next_reg: u8,
    pub loops: Vec<LoopCtx>,
    pub param_count: u8,
    pub is_async: bool,
    pub owner_class: Option<u32>,
}

pub(crate) struct Compiler<'a> {
    pub syms: &'a mut SymbolTable,
    pub strings: &'a mut Vec<String>,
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
        if name.starts_with('#') {
            let cid = self
                .enclosing_class()
                .ok_or_else(|| JsTrap::ParseError(format!("private field outside class: {name}")))?;
            Ok(format!("\x01p{cid}:{name}"))
        } else {
            Ok(name.to_string())
        }
    }

    pub fn push_func(&mut self, param_count: u8, is_async: bool, reserve_this: bool) {
        let mut fb = FuncBuilder {
            ops: Vec::new(), consts: Vec::new(), syms: Vec::new(), prop_sites: Vec::new(),
            call_sites: Vec::new(), upvals: Vec::new(), locals: Vec::new(), scope_depth: 0,
            next_reg: 0, loops: Vec::new(), param_count, is_async, owner_class: None,
        };
        if reserve_this {
            fb.locals.push(LocalVar {
                name: "this".to_string(), reg: 0, is_const: true, captured: false,
            });
            fb.next_reg = 1;
        }
        self.stack.push(fb);
    }

    pub fn pop_func(&mut self) -> Result<u32, JsTrap> {
        let fb = self.stack.pop().ok_or_else(|| JsTrap::RuntimeError("compiler stack".to_string()))?;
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
        let fb = self.cur()?;
        if fb.next_reg >= 250 {
            return Err(JsTrap::RuntimeError("register file overflow".to_string()));
        }
        let r = fb.next_reg;
        fb.next_reg = fb.next_reg.saturating_add(1);
        Ok(r)
    }

    pub fn alloc_local(&mut self, name: &str, is_const: bool) -> Result<u8, JsTrap> {
        let r = self.alloc_reg()?;
        let fb = self.cur()?;
        fb.locals.push(LocalVar { name: name.to_string(), reg: r, is_const, captured: false });
        Ok(r)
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
        let sbx = i16::try_from(delta).map_err(|_| JsTrap::RuntimeError("jump overflow".to_string()))?;
        if let Some(slot) = fb.ops.get_mut(pos) {
            let a = slot.a() as u8;
            if let Some(op) = RegOp::from_u8(slot.op_u8()) {
                *slot = Inst::asbx(op, a, sbx);
            }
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
        if is_forbidden_prop(&resolved) {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        let sym = self.syms.intern(&resolved);
        let fb = self.cur()?;
        if fb.prop_sites.len() >= 128 {
            if let Some(pos) = fb.prop_sites.iter().position(|s| s.sym == sym) {
                return Ok(pos as u16);
            }
        }
        let idx = fb.prop_sites.len();
        fb.prop_sites.push(PropSite { sym, ic: PropIc::default() });
        u16::try_from(idx).map_err(|_| JsTrap::RuntimeError("prop site overflow".to_string()))
    }

    pub fn add_call_site(&mut self, name: &str, argc: u8, optional: bool) -> Result<u16, JsTrap> {
        let resolved = self.resolve_prop_name(name)?;
        if is_forbidden_prop(&resolved) {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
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

    pub fn resolve_local(&self, func_idx: usize, name: &str) -> Option<(u8, bool)> {
        let fb = self.stack.get(func_idx)?;
        fb.locals.iter().rev().find(|l| l.name == name).map(|l| (l.reg, l.is_const))
    }

    pub fn resolve_upval(&mut self, func_idx: usize, name: &str) -> Option<u8> {
        if func_idx == 0 {
            return None;
        }
        let parent = func_idx.saturating_sub(1);
        if let Some((reg, _)) = self.resolve_local(parent, name) {
            if let Some(pfb) = self.stack.get_mut(parent) {
                if let Some(loc) = pfb.locals.iter_mut().rev().find(|l| l.name == name) {
                    loc.captured = true;
                }
            }
            return self.add_upval(func_idx, true, reg);
        }
        let up = self.resolve_upval(parent, name)?;
        self.add_upval(func_idx, false, up)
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

    pub fn compile_method_body(
        &mut self,
        params: &[String],
        body: &[RStmt],
        is_async: bool,
        owner_class: Option<u32>,
    ) -> Result<u32, JsTrap> {
        self.push_func(params.len() as u8, is_async, true);
        self.cur()?.owner_class = owner_class;
        for p in params {
            let _ = self.alloc_local(p, false)?;
        }
        for s in body {
            let saved = self.cur()?.next_reg;
            let _ = compile_stmt(self, s)?;
            if matches!(s, RStmt::Expr(_)) {
                self.cur()?.next_reg = saved;
            }
        }
        let undef = self.alloc_reg()?;
        self.emit(Inst::abc(RegOp::LoadSpec, undef, 0, 0));
        self.emit(Inst::abc(RegOp::Return, undef, 0, 0));
        self.pop_func()
    }
}
