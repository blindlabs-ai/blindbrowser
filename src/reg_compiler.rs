//! Lexical register compiler: compiles JS/TS AST statements into 32-bit register bytecode
//! with flat r0..r255 local slots, closure upvalues, switch, for..in, classes, and try/catch.

use crate::nanbox::SymbolTable;
use crate::reg_ast::{Pattern, RExpr, RProgram, RStmt, RTarget, SwitchCase};
use crate::reg_bytecode::{ClassSpec, CompiledUnit, Inst, RegOp};
use crate::reg_compile_ctx::{Compiler, LoopCtx};
use crate::reg_compile_ctrl::{compile_do_while, compile_for, compile_for_of, compile_while};
use crate::reg_compile_expr::compile_expr;
use crate::zero_js_ast::{is_forbidden_global, JsTrap};

pub fn compile_reg_program(
    prog: &RProgram,
    syms: &mut SymbolTable,
    strings: &mut Vec<String>,
    proto_base: u32,
    class_base: u32,
) -> Result<CompiledUnit, JsTrap> {
    let mut c = Compiler {
        syms, strings, proto_base, class_base,
        protos: Vec::new(), classes: Vec::new(), stack: Vec::new(),
    };
    c.push_func(0, false, false);
    let ret_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::LoadSpec, ret_r, 0, 0));
    let mut last_reg: u8 = ret_r;
    let total = prog.stmts.len();
    for (idx, stmt) in prog.stmts.iter().enumerate() {
        let is_last = idx.saturating_add(1) == total;
        let saved = c.cur()?.next_reg;
        last_reg = compile_stmt(&mut c, stmt)?;
        if !is_last {
            c.cur()?.next_reg = saved;
        }
    }
    c.emit(Inst::abc(RegOp::Return, last_reg, 0, 0));
    let main_id = c.pop_func()?;
    Ok(CompiledUnit { main_proto: main_id, protos: c.protos, classes: c.classes })
}

fn emit_global_store(c: &mut Compiler<'_>, name: &str, src_r: u8, is_const: bool) -> Result<(), JsTrap> {
    if is_forbidden_global(name) {
        return Err(JsTrap::DynamicCodeForbidden);
    }
    let sym = c.add_sym(name)?;
    let op = if is_const { RegOp::StoreGlobalConst } else { RegOp::StoreGlobal };
    c.emit(Inst::abx(op, src_r, sym));
    Ok(())
}

pub(crate) fn compile_stmt(c: &mut Compiler<'_>, stmt: &RStmt) -> Result<u8, JsTrap> {
    let saved_reg = c.cur()?.next_reg;
    let top_level = c.is_top_level();
    match stmt {
        RStmt::VarDecl { pat, is_const, init } => {
            let val_r = compile_expr(c, init, None)?;
            match pat {
                Pattern::Ident(name) => {
                    if top_level {
                        emit_global_store(c, name, val_r, *is_const)?;
                        c.cur()?.next_reg = saved_reg;
                    } else {
                        let r = c.alloc_local(name, *is_const)?;
                        if r != val_r {
                            c.emit(Inst::abc(RegOp::Move, r, val_r, 0));
                        }
                    }
                }
                Pattern::Array(names) => {
                    for (idx, name) in names.iter().enumerate() {
                        let tmp = if top_level { c.alloc_reg()? } else { c.alloc_local(name, *is_const)? };
                        let idx_r = c.alloc_reg()?;
                        c.emit(Inst::asbx(RegOp::LoadInt, idx_r, idx as i16));
                        c.emit(Inst::abc(RegOp::GetIndex, tmp, val_r, idx_r));
                        if top_level {
                            emit_global_store(c, name, tmp, *is_const)?;
                        }
                    }
                    if top_level {
                        c.cur()?.next_reg = saved_reg;
                    }
                }
                Pattern::Object(pairs) => {
                    for (key, alias) in pairs {
                        let tmp = if top_level { c.alloc_reg()? } else { c.alloc_local(alias, *is_const)? };
                        let site = c.add_prop_site(key)?;
                        c.emit_get_prop(tmp, val_r, site, false);
                        if top_level {
                            emit_global_store(c, alias, tmp, *is_const)?;
                        }
                    }
                    if top_level {
                        c.cur()?.next_reg = saved_reg;
                    }
                }
            }
            Ok(0)
        }
        RStmt::FuncDecl { name, params, body, is_async } => {
            let r = if top_level { c.alloc_reg()? } else { c.alloc_local(name, false)? };
            let pid = c.compile_func_body(params, body, *is_async)?;
            c.emit(Inst::abx(RegOp::MakeClosure, r, pid as u16));
            if top_level {
                emit_global_store(c, name, r, false)?;
                c.cur()?.next_reg = saved_reg;
                return Ok(0);
            }
            Ok(r)
        }
        RStmt::ClassDecl { name, parent, fields, methods } => {
            let r = if top_level { c.alloc_reg()? } else { c.alloc_local(name, true)? };
            let sym = c.syms.intern(name);
            let parent_name = parent.as_ref().map(|p| c.syms.intern(p));
            let local_idx = c.classes.len();
            let cid = c.class_base.saturating_add(local_idx as u32);
            c.classes.push(ClassSpec { name: sym, parent_name, ctor_proto: None, methods: Vec::new() });
            let mut ctor_proto = None;
            let mut meth_list = Vec::new();
            let mut field_stmts = Vec::new();
            for f in fields {
                if !f.is_static {
                    let val = f.init.clone().unwrap_or(RExpr::Undefined);
                    field_stmts.push(RStmt::Expr(RExpr::Assign {
                        target: RTarget::Prop { obj: Box::new(RExpr::This), prop: f.name.clone() },
                        value: Box::new(val),
                    }));
                }
            }
            if !field_stmts.is_empty() {
                let init_pid = c.compile_method_body(&[], &field_stmts, false, Some(cid))?;
                meth_list.push((c.syms.intern("\x01__fields__"), init_pid));
            }
            for m in methods {
                let pid = c.compile_method_body(&m.params, &m.body, m.is_async, Some(cid))?;
                if m.name == "constructor" && !m.is_static {
                    ctor_proto = Some(pid);
                } else {
                    let msym = if m.name.starts_with('#') {
                        c.syms.intern(&format!("\x01p{cid}:{}", m.name))
                    } else {
                        c.syms.intern(&m.name)
                    };
                    meth_list.push((msym, pid));
                }
            }
            if let Some(slot) = c.classes.get_mut(local_idx) {
                slot.ctor_proto = ctor_proto;
                slot.methods = meth_list;
            }
            c.emit(Inst::abx(RegOp::MakeClass, r, cid as u16));
            if top_level {
                emit_global_store(c, name, r, true)?;
                c.cur()?.next_reg = saved_reg;
                return Ok(0);
            }
            Ok(r)
        }
        RStmt::Return(expr) => {
            let r = if let Some(e) = expr {
                compile_expr(c, e, None)?
            } else {
                let u = c.alloc_reg()?;
                c.emit(Inst::abc(RegOp::LoadSpec, u, 0, 0));
                u
            };
            c.emit(Inst::abc(RegOp::Return, r, 0, 0));
            c.cur()?.next_reg = saved_reg;
            Ok(0)
        }
        RStmt::If { cond, then_b, else_b } => {
            let cr = compile_expr(c, cond, None)?;
            let j_else = c.emit_jump(RegOp::JumpIfFalse, cr)?;
            c.cur()?.next_reg = saved_reg;
            compile_block_scoped(c, then_b)?;
            if else_b.is_empty() {
                c.patch_jump(j_else)?;
            } else {
                let j_end = c.emit_jump(RegOp::Jump, 0)?;
                c.patch_jump(j_else)?;
                compile_block_scoped(c, else_b)?;
                c.patch_jump(j_end)?;
            }
            Ok(0)
        }
        RStmt::While { cond, body } => compile_while(c, cond, body, saved_reg),
        RStmt::DoWhile { body, cond } => compile_do_while(c, body, cond, saved_reg),
        RStmt::For { init, cond, step, body } => {
            compile_for(c, init.as_deref(), cond.as_ref(), step.as_ref(), body)
        }
        RStmt::ForOf { var, iter, body } => compile_for_of(c, var, iter, body),
        RStmt::ForIn { var, is_decl, is_const, obj, body } => {
            compile_for_in(c, var, *is_decl, *is_const, obj, body)
        }
        RStmt::Switch { disc, cases } => compile_switch(c, disc, cases),
        RStmt::Try { try_b, catch_var, catch_b, finally_b } => {
            compile_try(c, try_b, catch_var.as_deref(), catch_b, finally_b)
        }
        RStmt::Throw(expr) => {
            let r = compile_expr(c, expr, None)?;
            c.emit(Inst::abc(RegOp::Throw, r, 0, 0));
            c.cur()?.next_reg = saved_reg;
            Ok(0)
        }
        RStmt::Break => {
            let j = c.emit_jump(RegOp::Jump, 0)?;
            if let Some(lp) = c.cur()?.loops.last_mut() {
                lp.breaks.push(j);
            }
            Ok(0)
        }
        RStmt::Continue => {
            let j = c.emit_jump(RegOp::Jump, 0)?;
            if let Some(lp) = c.cur()?.loops.last_mut() {
                lp.continues.push(j);
            }
            Ok(0)
        }
        RStmt::Block(stmts) => {
            compile_block_scoped(c, stmts)?;
            Ok(0)
        }
        RStmt::Seq(stmts) => {
            for s in stmts {
                let _ = compile_stmt(c, s)?;
            }
            Ok(0)
        }
        RStmt::Expr(e) => compile_expr(c, e, None),
    }
}

fn compile_for_in(
    c: &mut Compiler<'_>,
    var: &str,
    is_decl: bool,
    is_const: bool,
    obj: &RExpr,
    body: &[RStmt],
) -> Result<u8, JsTrap> {
    let prev_locals = c.cur()?.locals.len();
    let prev_reg = c.cur()?.next_reg;
    let obj_r = compile_expr(c, obj, None)?;
    let keys_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::ObjKeys, keys_r, obj_r, 0));
    let len_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::IterLen, len_r, keys_r, 0));
    let idx_r = c.alloc_reg()?;
    c.emit(Inst::asbx(RegOp::LoadInt, idx_r, 0));
    let local_var_r = if is_decl && !c.is_top_level() {
        Some(c.alloc_local(var, is_const)?)
    } else {
        None
    };
    let head = c.cur()?.ops.len();
    c.cur()?.loops.push(LoopCtx::default());
    let cmp_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::Lt, cmp_r, idx_r, len_r));
    let j_exit = c.emit_jump(RegOp::JumpIfFalse, cmp_r)?;
    let elem_r = local_var_r.unwrap_or(c.alloc_reg()?);
    c.emit(Inst::abc(RegOp::GetIndex, elem_r, keys_r, idx_r));
    if local_var_r.is_none() {
        let fi = c.stack.len().saturating_sub(1);
        if !is_decl {
            if let Some((lr, _)) = c.resolve_local(fi, var) {
                if lr != elem_r {
                    c.emit(Inst::abc(RegOp::Move, lr, elem_r, 0));
                }
            } else if let Some(up) = c.resolve_upval(fi, var) {
                c.emit(Inst::abx(RegOp::StoreUpval, elem_r, u16::from(up)));
            } else {
                emit_global_store(c, var, elem_r, false)?;
            }
        } else {
            emit_global_store(c, var, elem_r, is_const)?;
        }
    }
    compile_block_scoped(c, body)?;
    let cont_pos = c.cur()?.ops.len();
    let one = c.alloc_reg()?;
    c.emit(Inst::asbx(RegOp::LoadInt, one, 1));
    c.emit(Inst::abc(RegOp::AddInt, idx_r, idx_r, one));
    let back = (head as i32) - (c.cur()?.ops.len() as i32) - 1;
    let back_i16 = i16::try_from(back).map_err(|_| JsTrap::RuntimeError("jump overflow".to_string()))?;
    c.emit(Inst::asbx(RegOp::Jump, 0, back_i16));
    c.patch_jump(j_exit)?;
    let lp = c.cur()?.loops.pop().unwrap_or_default();
    for brk in lp.breaks {
        c.patch_jump(brk)?;
    }
    for cnt in lp.continues {
        c.patch_jump_to(cnt, cont_pos)?;
    }
    let fb = c.cur()?;
    let any_cap = fb.locals.get(prev_locals..).is_some_and(|sl| sl.iter().any(|l| l.captured));
    fb.locals.truncate(prev_locals);
    if !any_cap {
        fb.next_reg = prev_reg;
    }
    Ok(0)
}

pub(crate) fn compile_block_scoped(c: &mut Compiler<'_>, stmts: &[RStmt]) -> Result<(), JsTrap> {
    let prev_locals = c.cur()?.locals.len();
    let prev_reg = c.cur()?.next_reg;
    c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_add(1);
    for s in stmts {
        let saved = c.cur()?.next_reg;
        let _ = compile_stmt(c, s)?;
        if matches!(s, RStmt::Expr(_)) {
            c.cur()?.next_reg = saved;
        }
    }
    let fb = c.cur()?;
    fb.scope_depth = fb.scope_depth.saturating_sub(1);
    let any_cap = fb.locals.get(prev_locals..).is_some_and(|sl| sl.iter().any(|l| l.captured));
    fb.locals.truncate(prev_locals);
    if !any_cap {
        fb.next_reg = prev_reg;
    }
    Ok(())
}

fn compile_switch(c: &mut Compiler<'_>, disc: &RExpr, cases: &[SwitchCase]) -> Result<u8, JsTrap> {
    let dr = compile_expr(c, disc, None)?;
    c.cur()?.loops.push(LoopCtx::default());
    let mut j_bodies = Vec::new();
    let mut def_idx = None;
    for (idx, cs) in cases.iter().enumerate() {
        if let Some(ref test) = cs.test {
            let tr = compile_expr(c, test, None)?;
            let eq = c.alloc_reg()?;
            c.emit(Inst::abc(RegOp::StrictEq, eq, dr, tr));
            j_bodies.push((idx, c.emit_jump(RegOp::JumpIfTrue, eq)?));
        } else {
            def_idx = Some(idx);
        }
    }
    let j_def = c.emit_jump(RegOp::Jump, 0)?;
    let mut body_pos = Vec::new();
    for cs in cases {
        body_pos.push(c.cur()?.ops.len());
        for s in &cs.body {
            let _ = compile_stmt(c, s)?;
        }
    }
    for (idx, j) in j_bodies {
        if let Some(&pos) = body_pos.get(idx) {
            c.patch_jump_to(j, pos)?;
        }
    }
    if let Some(di) = def_idx {
        if let Some(&pos) = body_pos.get(di) {
            c.patch_jump_to(j_def, pos)?;
        }
    } else {
        c.patch_jump(j_def)?;
    }
    let lp = c.cur()?.loops.pop().unwrap_or_default();
    for brk in lp.breaks {
        c.patch_jump(brk)?;
    }
    Ok(0)
}

fn compile_try(
    c: &mut Compiler<'_>,
    try_b: &[RStmt],
    catch_var: Option<&str>,
    catch_b: &[RStmt],
    finally_b: &[RStmt],
) -> Result<u8, JsTrap> {
    let j_push = c.emit_jump(RegOp::TryPush, 0)?;
    compile_block_scoped(c, try_b)?;
    c.emit(Inst::abc(RegOp::TryPop, 0, 0, 0));
    let j_after_catch = c.emit_jump(RegOp::Jump, 0)?;
    c.patch_jump(j_push)?;
    let prev_locals = c.cur()?.locals.len();
    let prev_reg = c.cur()?.next_reg;
    if let Some(cv) = catch_var {
        let er = c.alloc_local(cv, false)?;
        c.emit(Inst::abc(RegOp::LoadExc, er, 0, 0));
    }
    compile_block_scoped(c, catch_b)?;
    let fb = c.cur()?;
    fb.locals.truncate(prev_locals);
    fb.next_reg = prev_reg;
    c.patch_jump(j_after_catch)?;
    if !finally_b.is_empty() {
        compile_block_scoped(c, finally_b)?;
    }
    Ok(0)
}
