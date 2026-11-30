//! Lexical register compiler: compiles JS/TS AST statements into 32-bit register bytecode
//! with flat r0..r255 local slots, closure upvalues, switch, for..in, classes, and try/catch.

use crate::nanbox::SymbolTable;
use crate::reg_ast::{ClassMethodKind, Pattern, RExpr, RProgram, RStmt, RTarget, SwitchCase};
use crate::reg_bytecode::{ClassSpec, CompiledUnit, Inst, RegOp};
use crate::reg_compile_ctx::{Compiler, LocalSlot, LoopCtx};
use crate::reg_compile_ctrl::{compile_do_while, compile_for, compile_for_of, compile_while};
use crate::reg_compile_expr::compile_expr;
use crate::zero_js_ast::{is_forbidden_global, JsTrap};

pub fn compile_reg_program(
    prog: &RProgram,
    syms: &mut SymbolTable,
    strings: &mut Vec<String>,
    bigints: &mut Vec<i128>,
    proto_base: u32,
    class_base: u32,
) -> Result<CompiledUnit, JsTrap> {
    let mut c = Compiler {
        syms, strings, bigints, proto_base, class_base,
        protos: Vec::new(), classes: Vec::new(), stack: Vec::new(),
    };
    c.push_func(0, false, false);
    let ret_r = c.alloc_pinned_reg()?;
    c.emit(Inst::abc(RegOp::LoadSpec, ret_r, 0, 0));
    let mut last_reg: u8 = ret_r;
    let total = prog.stmts.len();
    for stmt in &prog.stmts {
        if matches!(stmt, RStmt::FuncDecl { .. }) {
            let _ = compile_stmt(&mut c, stmt)?;
            c.rewind_scratch();
        }
    }
    for (idx, stmt) in prog.stmts.iter().enumerate() {
        let is_last = idx.saturating_add(1) == total;
        if !matches!(stmt, RStmt::FuncDecl { .. }) {
            last_reg = compile_stmt(&mut c, stmt)?;
            if !is_last {
                c.rewind_scratch();
            }
        }
    }
    c.emit(Inst::abc(RegOp::Return, last_reg, 0, 0));
    let main_id = c.pop_func()?;
    Ok(CompiledUnit { main_proto: main_id, protos: c.protos, classes: c.classes })
}

struct HoistedFn<'a> {
    params: &'a [String],
    body: &'a [RStmt],
    is_async: bool,
    pc: usize,
    dst_reg: u8,
}

pub(crate) fn strip_var_pat(raw: &str) -> (&str, bool, bool) {
    if let Some(name) = raw.strip_prefix("\x01var1:") {
        (name, true, true)
    } else if let Some(name) = raw.strip_prefix("\x01var0:") {
        (name, true, false)
    } else {
        (raw, false, true)
    }
}

fn init_local_undef(c: &mut Compiler<'_>, slot: &LocalSlot) -> Result<(), JsTrap> {
    match slot {
        LocalSlot::Reg(r) => {
            c.emit(Inst::abc(RegOp::LoadSpec, *r, 0, 0));
        }
        LocalSlot::Env(_) => {
            let u = c.alloc_reg()?;
            c.emit(Inst::abc(RegOp::LoadSpec, u, 0, 0));
            c.store_local_slot(slot, u)?;
            c.rewind_scratch();
        }
    }
    Ok(())
}

fn hoist_var_decls(c: &mut Compiler<'_>, root: &[RStmt]) -> Result<(), JsTrap> {
    let mut work: Vec<&[RStmt]> = vec![root];
    while let Some(stmts) = work.pop() {
        for s in stmts {
            match s {
                RStmt::VarDecl { pat: Pattern::Ident(raw), .. } => {
                    let (name, is_var, _) = strip_var_pat(raw);
                    if is_var {
                        let fi = c.stack.len().saturating_sub(1);
                        if c.resolve_local_slot(fi, name).is_none() {
                            c.ensure_env_if_at_limit()?;
                            let slot = c.alloc_local_slot(name, false)?;
                            init_local_undef(c, &slot)?;
                        }
                    }
                }
                RStmt::Block(inner) | RStmt::Seq(inner) => work.push(inner),
                RStmt::If { then_b, else_b, .. } => {
                    work.push(else_b);
                    work.push(then_b);
                }
                RStmt::While { body, .. }
                | RStmt::DoWhile { body, .. }
                | RStmt::ForOf { body, .. }
                | RStmt::ForIn { body, .. } => work.push(body),
                RStmt::For { init, body, .. } => {
                    work.push(body);
                    if let Some(i_stmt) = init {
                        work.push(std::slice::from_ref(i_stmt.as_ref()));
                    }
                }
                RStmt::Switch { cases, .. } => {
                    for cs in cases.iter().rev() {
                        work.push(&cs.body);
                    }
                }
                RStmt::Try { try_b, catch_b, finally_b, .. } => {
                    work.push(finally_b);
                    work.push(catch_b);
                    work.push(try_b);
                }
                RStmt::Labeled { stmt, .. } => work.push(std::slice::from_ref(stmt.as_ref())),
                RStmt::FuncDecl { .. }
                | RStmt::ClassDecl { .. }
                | RStmt::VarDecl { .. }
                | RStmt::Return(_)
                | RStmt::Throw(_)
                | RStmt::Break(_)
                | RStmt::Continue(_)
                | RStmt::Expr(_) => {}
            }
        }
    }
    Ok(())
}

fn predeclare_class_slots(
    c: &mut Compiler<'_>,
    root: &[RStmt],
    scope_start: usize,
) -> Result<(), JsTrap> {
    let mut work: Vec<&[RStmt]> = vec![root];
    while let Some(stmts) = work.pop() {
        for s in stmts {
            match s {
                RStmt::ClassDecl { name, .. } => {
                    let exists = c.cur()?.locals.get(scope_start..)
                        .is_some_and(|sl| sl.iter().any(|l| l.name == *name));
                    if !exists {
                        c.ensure_env_if_at_limit()?;
                        let slot = c.alloc_local_slot(name, true)?;
                        init_local_undef(c, &slot)?;
                    }
                }
                RStmt::Seq(inner) | RStmt::Block(inner) => work.push(inner),
                RStmt::Labeled { stmt, .. } => work.push(std::slice::from_ref(stmt.as_ref())),
                _ => {}
            }
        }
    }
    Ok(())
}

pub(crate) fn compile_body_hoisted(c: &mut Compiler<'_>, body: &[RStmt]) -> Result<(), JsTrap> {
    let mut hoisted: Vec<HoistedFn<'_>> = Vec::new();
    for s in body {
        if let RStmt::FuncDecl { name, params, body: fbody, is_async } = s {
            c.ensure_env_if_at_limit()?;
            let slot = c.alloc_local_slot(name, false)?;
            let (pc, dst_reg) = match &slot {
                LocalSlot::Reg(r) => {
                    let pc = c.cur()?.ops.len();
                    c.emit(Inst::abc(RegOp::LoadSpec, *r, 0, 0));
                    (pc, *r)
                }
                LocalSlot::Env(key) => {
                    let tmp = c.alloc_reg()?;
                    let site = c.add_prop_site(key)?;
                    let env_r = c.ensure_env_reg()?;
                    let pc = c.cur()?.ops.len();
                    c.emit(Inst::abc(RegOp::LoadSpec, tmp, 0, 0));
                    c.emit_set_prop(env_r, tmp, site);
                    c.rewind_scratch();
                    (pc, tmp)
                }
            };
            hoisted.push(HoistedFn { params, body: fbody, is_async: *is_async, pc, dst_reg });
        }
    }
    hoist_var_decls(c, body)?;
    predeclare_class_slots(c, body, 0)?;
    for s in body {
        if !matches!(s, RStmt::FuncDecl { .. }) {
            let _ = compile_stmt(c, s)?;
            c.rewind_scratch();
        }
    }
    for h in hoisted {
        let pid = c.compile_func_body(h.params, h.body, h.is_async)?;
        if let Some(op) = c.cur()?.ops.get_mut(h.pc) {
            *op = Inst::abx(RegOp::MakeClosure, h.dst_reg, pid as u16);
        }
    }
    Ok(())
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
    let top_level = c.is_top_level();
    match stmt {
        RStmt::VarDecl { pat, is_const, init } => {
            match pat {
                Pattern::Ident(raw_name) => {
                    let (name, is_var, has_init) = strip_var_pat(raw_name);
                    if is_var {
                        if c.stack.len() == 1 {
                            if has_init {
                                let val_r = compile_expr(c, init, None)?;
                                emit_global_store(c, name, val_r, false)?;
                                c.rewind_scratch();
                            }
                        } else if has_init {
                            let fi = c.stack.len().saturating_sub(1);
                            let slot = if let Some((s, _)) = c.resolve_local_slot(fi, name) {
                                s
                            } else {
                                c.ensure_env_if_at_limit()?;
                                c.alloc_local_slot(name, false)?
                            };
                            let val_r = compile_expr(c, init, None)?;
                            c.store_local_slot(&slot, val_r)?;
                            c.rewind_scratch();
                        }
                    } else if top_level {
                        let val_r = compile_expr(c, init, None)?;
                        emit_global_store(c, name, val_r, *is_const)?;
                        c.rewind_scratch();
                    } else {
                        c.ensure_env_if_at_limit()?;
                        let slot = c.alloc_local_slot(name, *is_const)?;
                        init_local_undef(c, &slot)?;
                        let val_r = compile_expr(c, init, None)?;
                        c.store_local_slot(&slot, val_r)?;
                        c.rewind_scratch();
                    }
                }
                Pattern::Array(names) => {
                    if !top_level {
                        c.ensure_env_if_at_limit()?;
                    }
                    let base_floor = c.cur()?.reg_floor;
                    let locals_before = c.cur()?.locals.len();
                    let val_r = compile_expr(c, init, None)?;
                    let held_slot = c.pin_temp(val_r)?;
                    c.rewind_scratch();
                    for (idx, name) in names.iter().enumerate() {
                        let held_val = c.load_local_slot(&held_slot, None)?;
                        let idx_r = c.alloc_reg()?;
                        c.emit(Inst::asbx(RegOp::LoadInt, idx_r, idx as i16));
                        if top_level {
                            let tmp = c.alloc_reg()?;
                            c.emit(Inst::abc(RegOp::GetIndex, tmp, held_val, idx_r));
                            emit_global_store(c, name, tmp, *is_const)?;
                        } else {
                            let slot = c.alloc_local_slot(name, *is_const)?;
                            match &slot {
                                LocalSlot::Reg(r) => {
                                    c.emit(Inst::abc(RegOp::GetIndex, *r, held_val, idx_r));
                                }
                                LocalSlot::Env(_) => {
                                    let tmp = c.alloc_reg()?;
                                    c.emit(Inst::abc(RegOp::GetIndex, tmp, held_val, idx_r));
                                    c.store_local_slot(&slot, tmp)?;
                                }
                            }
                        }
                        c.rewind_scratch();
                    }
                    let reg_pinned_after = c.cur()?.locals.get(locals_before..).is_some_and(|sl| {
                        sl.iter().any(|l| matches!(l.slot, LocalSlot::Reg(_)))
                    });
                    if top_level || !reg_pinned_after {
                        c.cur()?.reg_floor = base_floor;
                        c.rewind_scratch();
                    }
                }
                Pattern::Object(pairs) => {
                    if !top_level {
                        c.ensure_env_if_at_limit()?;
                    }
                    let base_floor = c.cur()?.reg_floor;
                    let locals_before = c.cur()?.locals.len();
                    let val_r = compile_expr(c, init, None)?;
                    let held_slot = c.pin_temp(val_r)?;
                    c.rewind_scratch();
                    for (key, alias) in pairs {
                        let held_val = c.load_local_slot(&held_slot, None)?;
                        let site = c.add_prop_site(key)?;
                        if top_level {
                            let tmp = c.alloc_reg()?;
                            c.emit_get_prop(tmp, held_val, site, false);
                            emit_global_store(c, alias, tmp, *is_const)?;
                        } else {
                            let slot = c.alloc_local_slot(alias, *is_const)?;
                            match &slot {
                                LocalSlot::Reg(r) => {
                                    c.emit_get_prop(*r, held_val, site, false);
                                }
                                LocalSlot::Env(_) => {
                                    let tmp = c.alloc_reg()?;
                                    c.emit_get_prop(tmp, held_val, site, false);
                                    c.store_local_slot(&slot, tmp)?;
                                }
                            }
                        }
                        c.rewind_scratch();
                    }
                    let reg_pinned_after = c.cur()?.locals.get(locals_before..).is_some_and(|sl| {
                        sl.iter().any(|l| matches!(l.slot, LocalSlot::Reg(_)))
                    });
                    if top_level || !reg_pinned_after {
                        c.cur()?.reg_floor = base_floor;
                        c.rewind_scratch();
                    }
                }
            }
            Ok(0)
        }
        RStmt::FuncDecl { name, params, body, is_async } => {
            if top_level {
                let r = c.alloc_reg()?;
                let pid = c.compile_func_body(params, body, *is_async)?;
                c.emit(Inst::abx(RegOp::MakeClosure, r, pid as u16));
                emit_global_store(c, name, r, false)?;
                c.rewind_scratch();
                return Ok(0);
            }
            c.ensure_env_if_at_limit()?;
            let slot = c.alloc_local_slot(name, false)?;
            let pid = c.compile_func_body(params, body, *is_async)?;
            match &slot {
                LocalSlot::Reg(r) => {
                    c.emit(Inst::abx(RegOp::MakeClosure, *r, pid as u16));
                    Ok(*r)
                }
                LocalSlot::Env(_) => {
                    let tmp = c.alloc_reg()?;
                    c.emit(Inst::abx(RegOp::MakeClosure, tmp, pid as u16));
                    c.store_local_slot(&slot, tmp)?;
                    c.rewind_scratch();
                    Ok(0)
                }
            }
        }
        RStmt::ClassDecl { name, parent, fields, methods } => {
            let slot = if top_level {
                None
            } else {
                let fi = c.stack.len().saturating_sub(1);
                if let Some((existing, _)) = c.resolve_local_slot(fi, name) {
                    Some(existing)
                } else {
                    c.ensure_env_if_at_limit()?;
                    Some(c.alloc_local_slot(name, true)?)
                }
            };
            let sym = c.syms.intern(name);
            let parent_name = parent.as_ref().map(|p| c.syms.intern(p));
            let local_idx = c.classes.len();
            let cid = c.class_base.saturating_add(local_idx as u32);
            c.classes.push(ClassSpec {
                name: sym,
                parent_name,
                ctor_proto: None,
                methods: Vec::new(),
                static_methods: Vec::new(),
                static_fields_init: None,
            });
            let mut ctor_proto = None;
            let mut meth_list = Vec::new();
            let mut static_meth_list = Vec::new();
            let mut dyn_methods: Vec<(&RExpr, u32, bool, ClassMethodKind)> = Vec::new();
            let mut field_stmts = Vec::new();
            let mut static_field_stmts = Vec::new();
            for f in fields {
                let val = f.init.clone().unwrap_or(RExpr::Undefined);
                let stmt = RStmt::Expr(RExpr::Assign {
                    target: RTarget::Prop { obj: Box::new(RExpr::This), prop: f.name.clone() },
                    value: Box::new(val),
                });
                if f.is_static {
                    static_field_stmts.push(stmt);
                } else {
                    field_stmts.push(stmt);
                }
            }
            if !field_stmts.is_empty() {
                let init_pid = c.compile_method_body(&[], &field_stmts, false, Some(cid))?;
                meth_list.push((c.syms.intern("\x01__fields__"), init_pid));
            }
            let static_fields_init = if static_field_stmts.is_empty() {
                None
            } else {
                Some(c.compile_method_body(&[], &static_field_stmts, false, Some(cid))?)
            };
            for m in methods {
                let pid = c.compile_method_body(&m.params, &m.body, m.is_async, Some(cid))?;
                if let Some(ref key_expr) = m.computed_key {
                    dyn_methods.push((key_expr, pid, m.is_static, m.kind));
                } else if m.name == "constructor" && !m.is_static && m.kind == ClassMethodKind::Normal {
                    ctor_proto = Some(pid);
                } else {
                    let base = if let Some(priv_name) = m.name.strip_prefix("\x01priv:") {
                        format!("\x01p{cid}:{priv_name}")
                    } else {
                        m.name.clone()
                    };
                    let key = match m.kind {
                        ClassMethodKind::Normal => base,
                        ClassMethodKind::Getter => format!("\x01get:{base}"),
                        ClassMethodKind::Setter => format!("\x01set:{base}"),
                    };
                    let msym = c.syms.intern(&key);
                    if m.is_static {
                        static_meth_list.push((msym, pid));
                    } else {
                        meth_list.push((msym, pid));
                    }
                }
            }
            if let Some(cslot) = c.classes.get_mut(local_idx) {
                cslot.ctor_proto = ctor_proto;
                cslot.methods = meth_list;
                cslot.static_methods = static_meth_list;
                cslot.static_fields_init = static_fields_init;
            }
            if top_level {
                let r = c.alloc_reg()?;
                c.emit(Inst::abx(RegOp::MakeClass, r, cid as u16));
                emit_computed_class_methods(c, r, &dyn_methods)?;
                emit_global_store(c, name, r, true)?;
                c.rewind_scratch();
                return Ok(0);
            }
            if let Some(slot) = slot {
                match &slot {
                    LocalSlot::Reg(r) => {
                        c.emit(Inst::abx(RegOp::MakeClass, *r, cid as u16));
                        emit_computed_class_methods(c, *r, &dyn_methods)?;
                        return Ok(*r);
                    }
                    LocalSlot::Env(_) => {
                        let tmp = c.alloc_reg()?;
                        c.emit(Inst::abx(RegOp::MakeClass, tmp, cid as u16));
                        emit_computed_class_methods(c, tmp, &dyn_methods)?;
                        c.store_local_slot(&slot, tmp)?;
                        c.rewind_scratch();
                    }
                }
            }
            Ok(0)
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
            c.rewind_scratch();
            Ok(0)
        }
        RStmt::If { cond, then_b, else_b } => {
            let cr = compile_expr(c, cond, None)?;
            let j_else = c.emit_jump(RegOp::JumpIfFalse, cr)?;
            c.rewind_scratch();
            compile_block_scoped(c, then_b)?;
            if else_b.is_empty() {
                c.patch_jump(j_else)?;
            } else {
                let j_end = c.emit_jump(RegOp::Jump, 0)?;
                c.patch_jump(j_else)?;
                compile_block_scoped(c, else_b)?;
                c.patch_jump(j_end)?;
            }
            c.rewind_scratch();
            Ok(0)
        }
        RStmt::While { cond, body } => compile_while(c, cond, body, 0),
        RStmt::DoWhile { body, cond } => compile_do_while(c, body, cond, 0),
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
            c.rewind_scratch();
            Ok(0)
        }
        RStmt::Break(label) => {
            let j = c.emit_jump(RegOp::Jump, 0)?;
            let loops = &mut c.cur()?.loops;
            let target = if let Some(lbl) = label {
                loops.iter_mut().rev().find(|lp| lp.labels.iter().any(|l| l == lbl))
            } else {
                loops.iter_mut().rev().find(|lp| !lp.is_block)
            };
            if let Some(lp) = target {
                lp.breaks.push(j);
            }
            Ok(0)
        }
        RStmt::Continue(label) => {
            let j = c.emit_jump(RegOp::Jump, 0)?;
            let loops = &mut c.cur()?.loops;
            let target = if let Some(lbl) = label {
                loops.iter_mut().rev().find(|lp| !lp.is_block && lp.labels.iter().any(|l| l == lbl))
            } else {
                loops.iter_mut().rev().find(|lp| !lp.is_block)
            };
            if let Some(lp) = target {
                lp.continues.push(j);
            }
            Ok(0)
        }
        RStmt::Labeled { label, stmt } => {
            if matches!(
                stmt.as_ref(),
                RStmt::While { .. }
                    | RStmt::DoWhile { .. }
                    | RStmt::For { .. }
                    | RStmt::ForOf { .. }
                    | RStmt::ForIn { .. }
                    | RStmt::Switch { .. }
                    | RStmt::Labeled { .. }
            ) {
                c.cur()?.pending_labels.push(label.clone());
                let res = compile_stmt(c, stmt);
                c.cur()?.pending_labels.clear();
                res
            } else {
                let mut labels = std::mem::take(&mut c.cur()?.pending_labels);
                labels.push(label.clone());
                c.cur()?.loops.push(LoopCtx { labels, is_block: true, breaks: Vec::new(), continues: Vec::new() });
                let res = compile_stmt(c, stmt);
                let lp = c.cur()?.loops.pop().unwrap_or_default();
                for brk in lp.breaks {
                    c.patch_jump(brk)?;
                }
                res
            }
        }
        RStmt::Block(stmts) => {
            compile_block_scoped(c, stmts)?;
            Ok(0)
        }
        RStmt::Seq(stmts) => {
            for s in stmts {
                let _ = compile_stmt(c, s)?;
                c.rewind_scratch();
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
    let prev_floor = c.cur()?.reg_floor;
    c.ensure_env_if_at_limit()?;
    let obj_r = compile_expr(c, obj, None)?;
    let keys_tmp = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::ObjKeys, keys_tmp, obj_r, 0));
    let keys_slot = c.pin_temp(keys_tmp)?;
    c.rewind_scratch();
    let len_slot = c.alloc_pinned_temp()?;
    let keys_init_r = c.load_local_slot(&keys_slot, None)?;
    let len_tmp = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::IterLen, len_tmp, keys_init_r, 0));
    c.store_local_slot(&len_slot, len_tmp)?;
    c.rewind_scratch();
    let idx_slot = c.alloc_pinned_temp()?;
    let zero_tmp = c.alloc_reg()?;
    c.emit(Inst::asbx(RegOp::LoadInt, zero_tmp, 0));
    c.store_local_slot(&idx_slot, zero_tmp)?;
    c.rewind_scratch();
    let local_slot = if is_decl && !c.is_top_level() {
        Some(c.alloc_local_slot(var, is_const)?)
    } else {
        None
    };
    let head = c.cur()?.ops.len();
    c.push_loop_ctx()?;
    let idx_cmp_r = c.load_local_slot(&idx_slot, None)?;
    let len_cmp_r = c.load_local_slot(&len_slot, None)?;
    let cmp_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::Lt, cmp_r, idx_cmp_r, len_cmp_r));
    let j_exit = c.emit_jump(RegOp::JumpIfFalse, cmp_r)?;
    c.rewind_scratch();
    let keys_body_r = c.load_local_slot(&keys_slot, None)?;
    let idx_body_r = c.load_local_slot(&idx_slot, None)?;
    if let Some(ref slot) = local_slot {
        match slot {
            LocalSlot::Reg(elem_r) => {
                c.emit(Inst::abc(RegOp::GetIndex, *elem_r, keys_body_r, idx_body_r));
            }
            LocalSlot::Env(_) => {
                let tmp = c.alloc_reg()?;
                c.emit(Inst::abc(RegOp::GetIndex, tmp, keys_body_r, idx_body_r));
                c.store_local_slot(slot, tmp)?;
            }
        }
        c.rewind_scratch();
    } else {
        let elem_r = c.alloc_reg()?;
        c.emit(Inst::abc(RegOp::GetIndex, elem_r, keys_body_r, idx_body_r));
        let fi = c.stack.len().saturating_sub(1);
        if !is_decl {
            if let Some((slot, _)) = c.resolve_local_slot(fi, var) {
                c.store_local_slot(&slot, elem_r)?;
            } else if let Some(acc) = c.resolve_upval_access(fi, var) {
                c.store_upval_access(&acc, elem_r)?;
            } else {
                emit_global_store(c, var, elem_r, false)?;
            }
        } else {
            emit_global_store(c, var, elem_r, is_const)?;
        }
        c.rewind_scratch();
    }
    compile_block_scoped(c, body)?;
    let cont_pos = c.cur()?.ops.len();
    let one = c.alloc_reg()?;
    c.emit(Inst::asbx(RegOp::LoadInt, one, 1));
    let idx_step_r = c.load_local_slot(&idx_slot, None)?;
    match &idx_slot {
        LocalSlot::Reg(ir) => {
            c.emit(Inst::abc(RegOp::AddInt, *ir, idx_step_r, one));
        }
        LocalSlot::Env(_) => {
            let next_idx = c.alloc_reg()?;
            c.emit(Inst::abc(RegOp::AddInt, next_idx, idx_step_r, one));
            c.store_local_slot(&idx_slot, next_idx)?;
        }
    }
    c.rewind_scratch();
    let j_back = c.emit_jump(RegOp::Jump, 0)?;
    c.patch_jump_to(j_back, head)?;
    c.patch_jump(j_exit)?;
    let lp = c.cur()?.loops.pop().unwrap_or_default();
    for brk in lp.breaks {
        c.patch_jump(brk)?;
    }
    for cnt in lp.continues {
        c.patch_jump_to(cnt, cont_pos)?;
    }
    c.release_scope(prev_locals, prev_floor)?;
    Ok(0)
}

pub(crate) fn compile_block_scoped(c: &mut Compiler<'_>, stmts: &[RStmt]) -> Result<(), JsTrap> {
    let prev_locals = c.cur()?.locals.len();
    let prev_floor = c.cur()?.reg_floor;
    c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_add(1);
    predeclare_class_slots(c, stmts, prev_locals)?;
    for s in stmts {
        let _ = compile_stmt(c, s)?;
        c.rewind_scratch();
    }
    c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_sub(1);
    c.release_scope(prev_locals, prev_floor)?;
    Ok(())
}

fn compile_switch(c: &mut Compiler<'_>, disc: &RExpr, cases: &[SwitchCase]) -> Result<u8, JsTrap> {
    let prev_locals = c.cur()?.locals.len();
    let prev_floor = c.cur()?.reg_floor;
    let disc_raw = compile_expr(c, disc, None)?;
    let disc_slot = c.pin_temp(disc_raw)?;
    c.rewind_scratch();
    c.push_loop_ctx()?;
    let mut j_bodies = Vec::new();
    let mut def_idx = None;
    for (idx, cs) in cases.iter().enumerate() {
        if let Some(ref test) = cs.test {
            let dr = c.load_local_slot(&disc_slot, None)?;
            let tr = compile_expr(c, test, None)?;
            let eq = c.alloc_reg()?;
            c.emit(Inst::abc(RegOp::StrictEq, eq, dr, tr));
            j_bodies.push((idx, c.emit_jump(RegOp::JumpIfTrue, eq)?));
            c.rewind_scratch();
        } else {
            def_idx = Some(idx);
        }
    }
    c.cur()?.reg_floor = prev_floor;
    c.rewind_scratch();
    let j_def = c.emit_jump(RegOp::Jump, 0)?;
    let mut body_pos = Vec::new();
    for cs in cases {
        body_pos.push(c.cur()?.ops.len());
        for s in &cs.body {
            let _ = compile_stmt(c, s)?;
            c.rewind_scratch();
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
    c.release_scope(prev_locals, prev_floor)?;
    Ok(0)
}

fn emit_computed_class_methods(
    c: &mut Compiler<'_>,
    cls_r: u8,
    dyn_methods: &[(&RExpr, u32, bool, ClassMethodKind)],
) -> Result<(), JsTrap> {
    for &(key_expr, pid, is_static, kind) in dyn_methods {
        let saved = c.cur()?.next_reg;
        let kr = compile_expr(c, key_expr, None)?;
        let kbyte = match kind {
            ClassMethodKind::Normal => 0u8,
            ClassMethodKind::Getter => 1u8,
            ClassMethodKind::Setter => 2u8,
        };
        let flags = u8::from(is_static) | (kbyte << 1);
        c.emit(Inst::abc(RegOp::DefineClassMethod, cls_r, kr, flags));
        c.emit(Inst(pid));
        c.cur()?.next_reg = saved;
    }
    Ok(())
}

fn compile_try(
    c: &mut Compiler<'_>,
    try_b: &[RStmt],
    catch_var: Option<&str>,
    catch_b: &[RStmt],
    finally_b: &[RStmt],
) -> Result<u8, JsTrap> {
    if finally_b.is_empty() {
        let j_push = c.emit_jump(RegOp::TryPush, 0)?;
        compile_block_scoped(c, try_b)?;
        c.emit(Inst::abc(RegOp::TryPop, 0, 0, 0));
        let j_after_catch = c.emit_jump(RegOp::Jump, 0)?;
        c.patch_jump(j_push)?;
        let prev_locals = c.cur()?.locals.len();
        let prev_floor = c.cur()?.reg_floor;
        if let Some(cv) = catch_var {
            c.ensure_env_if_at_limit()?;
            let slot = c.alloc_local_slot(cv, false)?;
            match &slot {
                LocalSlot::Reg(er) => { c.emit(Inst::abc(RegOp::LoadExc, *er, 0, 0)); }
                LocalSlot::Env(_) => {
                    let tmp = c.alloc_reg()?;
                    c.emit(Inst::abc(RegOp::LoadExc, tmp, 0, 0));
                    c.store_local_slot(&slot, tmp)?;
                    c.rewind_scratch();
                }
            }
        } else {
            let tmp = c.alloc_reg()?;
            c.emit(Inst::abc(RegOp::LoadExc, tmp, 0, 0));
            c.rewind_scratch();
        }
        compile_block_scoped(c, catch_b)?;
        c.release_scope(prev_locals, prev_floor)?;
        c.patch_jump(j_after_catch)?;
        return Ok(0);
    }
    let has_exc_r = c.alloc_pinned_reg()?;
    let exc_r = c.alloc_pinned_reg()?;
    c.emit(Inst::abc(RegOp::LoadSpec, has_exc_r, 2, 0));
    c.emit(Inst::abc(RegOp::LoadSpec, exc_r, 0, 0));
    let j_push = c.emit_jump(RegOp::TryPush, 0)?;
    compile_block_scoped(c, try_b)?;
    c.emit(Inst::abc(RegOp::TryPop, 0, 0, 0));
    let j_try_ok = c.emit_jump(RegOp::Jump, 0)?;
    c.patch_jump(j_push)?;
    let has_catch = catch_var.is_some() || !catch_b.is_empty();
    let j_catch_ok = if has_catch {
        let j_push_catch = c.emit_jump(RegOp::TryPush, 0)?;
        let prev_locals = c.cur()?.locals.len();
        let prev_floor = c.cur()?.reg_floor;
        if let Some(cv) = catch_var {
            c.ensure_env_if_at_limit()?;
            let slot = c.alloc_local_slot(cv, false)?;
            match &slot {
                LocalSlot::Reg(er) => { c.emit(Inst::abc(RegOp::LoadExc, *er, 0, 0)); }
                LocalSlot::Env(_) => {
                    let tmp = c.alloc_reg()?;
                    c.emit(Inst::abc(RegOp::LoadExc, tmp, 0, 0));
                    c.store_local_slot(&slot, tmp)?;
                    c.rewind_scratch();
                }
            }
        } else {
            let tmp = c.alloc_reg()?;
            c.emit(Inst::abc(RegOp::LoadExc, tmp, 0, 0));
            c.rewind_scratch();
        }
        compile_block_scoped(c, catch_b)?;
        c.release_scope(prev_locals, prev_floor)?;
        c.emit(Inst::abc(RegOp::TryPop, 0, 0, 0));
        let j_ok = c.emit_jump(RegOp::Jump, 0)?;
        c.patch_jump(j_push_catch)?;
        c.emit(Inst::abc(RegOp::LoadExc, exc_r, 0, 0));
        c.emit(Inst::abc(RegOp::LoadSpec, has_exc_r, 3, 0));
        Some(j_ok)
    } else {
        c.emit(Inst::abc(RegOp::LoadExc, exc_r, 0, 0));
        c.emit(Inst::abc(RegOp::LoadSpec, has_exc_r, 3, 0));
        None
    };
    c.patch_jump(j_try_ok)?;
    if let Some(j_ok) = j_catch_ok {
        c.patch_jump(j_ok)?;
    }
    compile_block_scoped(c, finally_b)?;
    let j_done = c.emit_jump(RegOp::JumpIfFalse, has_exc_r)?;
    c.emit(Inst::abc(RegOp::Throw, exc_r, 0, 0));
    c.patch_jump(j_done)?;
    Ok(0)
}

#[cfg(test)]
mod tests {
    use crate::reg_vm::RegVm;
    use crate::JsPolicy;

    fn eval_int(src: &str) -> i32 {
        let mut vm = RegVm::new(JsPolicy::default());
        let w = vm.eval_ts(src).expect("eval_ts should succeed");
        w.as_int().expect("expected int result")
    }

    fn eval_str(src: &str) -> String {
        let mut vm = RegVm::new(JsPolicy::default());
        let w = vm.eval_ts(src).expect("eval_ts should succeed");
        vm.format_word(w)
    }

    #[test]
    fn for_var_hoisting_and_let_block_scope() {
        assert_eq!(
            eval_str("(function(){ for (var c=[],e=0;e<0;++e){} c.length = 0; return typeof c; })()"),
            "object"
        );
        assert_eq!(
            eval_str("for (var c=[],e=0;e<0;++e){} c.length = 0; typeof c;"),
            "object"
        );
        assert_eq!(
            eval_str("(function(){ for (let c=[],e=0;e<0;++e){} return typeof c; })()"),
            "undefined"
        );
        assert_eq!(
            eval_int("(function(){ for (var k in {a:1,b:2}) {} return k === 'b' ? 1 : 0; })()"),
            1
        );
        assert_eq!(
            eval_int("(function(){ for (var v of [10, 42]) {} return v; })()"),
            42
        );
        assert_eq!(
            eval_int("for (var g = 0; g < 5; ++g) {} g;"),
            5
        );
    }

    #[test]
    fn late_var_closure_capture_and_spilled_hoist() {
        assert_eq!(
            eval_str(
                "(function(){ var f = function(){ return typeof Ma; }; var Ma; Ma = function(x){ return x + 10; }; return f(); })()"
            ),
            "function"
        );
        assert_eq!(
            eval_str(
                "(function(){ var f = function(){ return typeof Ma; }; if (true) { try { var Ma; Ma = function(){}; } catch (e) {} } return f(); })()"
            ),
            "function"
        );
        assert_eq!(
            eval_str(
                "(function(){ var f = function(){ return typeof inner_only; }; function g(){ var inner_only = 1; return inner_only; } g(); return f(); })()"
            ),
            "undefined"
        );
        assert_eq!(
            eval_int("(function(a){ var a; return a; })(42)"),
            42
        );
        assert_eq!(
            eval_int("(function(){ for (var i = 0; i < 3; i++) { var acc; acc = (acc || 0) + 1; } return acc; })()"),
            3
        );
        assert_eq!(
            eval_int("(function(){ var x = 42; var x; return x; })()"),
            42
        );

        let mut spilled_late_var = String::from("(function(){ var f = function(){ return v196; }; ");
        for i in 0..196 {
            spilled_late_var.push_str(&format!("var v{i} = {i}; "));
        }
        spilled_late_var.push_str("if (true) { var v196 = 42; } return f(); })()");
        assert_eq!(eval_int(&spilled_late_var), 42);
    }

    #[test]
    fn hoisted_func_decl_closure_and_spilled_env_frame() {
        assert_eq!(
            eval_int("(function(){ function a(){return b();} function b(){return 42;} return a(); })()"),
            42
        );
        assert_eq!(
            eval_int("(function(){ let s = 40; const r = a(); function a(){return b();} function b(){return s + 2;} return r; })()"),
            42
        );
        assert_eq!(
            eval_int("(function(){ function a(){return b();} var x = 42; function b(){return x;} return a(); })()"),
            42
        );
        assert_eq!(
            eval_int("a(); function a(){return b();} function b(){return 42;}"),
            42
        );

        let mut many_fns = String::from("(function(){ return f0(); ");
        for i in 0..197 {
            if i == 0 {
                many_fns.push_str("function f0(){ return f195(); } ");
            } else if i == 195 {
                many_fns.push_str("function f195(){ return f196(); } ");
            } else if i == 196 {
                many_fns.push_str("function f196(){ return 42; } ");
            } else {
                many_fns.push_str(&format!("function f{i}(){{ return {i}; }} "));
            }
        }
        many_fns.push_str("})()");
        assert_eq!(eval_int(&many_fns), 42);

        let mut spilled_vars = String::from("(function(){ ");
        for i in 0..196 {
            spilled_vars.push_str(&format!("let v{i} = {i}; "));
        }
        spilled_vars.push_str("const r = a(); function a(){return b();} function b(){return v195 - 153;} return r; })()");
        assert_eq!(eval_int(&spilled_vars), 42);
    }

    #[test]
    fn counterfactual_spill_200_hoisted_and_deep_arrays() {
        let mut src = String::from("(function(){ ");
        for i in 0..215 {
            src.push_str(&format!("var h{i} = {i}; "));
        }
        src.push_str("var deep = [[");
        for i in 0..24 {
            if i > 0 {
                src.push(',');
            }
            src.push_str(&format!("[h{i}, h{}]", i + 10));
        }
        src.push_str("]]; return deep[0][23][1] + h214 - h205; })()");
        assert_eq!(eval_int(&src), 42);
    }

    #[test]
    fn counterfactual_wide_jump_trampoline_32k() {
        let mut fwd = String::from("let acc = 0; if (false) { ");
        for _ in 0..11_500 {
            fwd.push_str("acc += 1; ");
        }
        fwd.push_str("} else { acc = 42; } acc;");
        assert_eq!(eval_int(&fwd), 42);

        let mut bwd = String::from("let sum = 0; for (let i = 0; i < 2; i++) { ");
        bwd.push_str("if (false) { ");
        for _ in 0..11_500 {
            bwd.push_str("sum += 1; ");
        }
        bwd.push_str("} sum += 21; } sum;");
        assert_eq!(eval_int(&bwd), 42);
    }

    #[test]
    fn counterfactual_nfe_self_binding_and_semantics() {
        let apnews = "\
            var outerFn = function outerTag() { return 1; };\n\
            var e = outerFn, n = {};\n\
            var fExpr = function e(t) { n.source = e; n.arg = t; n.thisOk = (this === n); return n; };\n\
            var t = fExpr.call(n, e);\n\
            var n2 = {}, e2 = Math.random;\n\
            var t2 = function e2(t) { n2.source = e2; n2.arg = t; return n2; }(e2);\n\
            (n.source === fExpr) + '|' + (n.arg === outerFn) + '|' + (e === outerFn) + '|' + (t === n) + '|' + n.thisOk\n\
              + '|' + (typeof n2.source === 'function' && n2.source !== e2 && typeof n2.arg() === 'number' && t2 === n2);\n\
        ";
        assert_eq!(eval_str(apnews), "true|true|true|true|true|true");

        let ctor_args = "\
            const C = function Self(a, b) {\n\
                this.sum = a + b;\n\
                this.argc = arguments.length;\n\
                this.isSelf = (typeof Self === 'function');\n\
                this.ref = Self;\n\
            };\n\
            const inst = new C(20, 22);\n\
            inst.sum + '|' + inst.argc + '|' + inst.isSelf + '|' + (inst.ref === C) + '|' + (inst instanceof C);\n\
        ";
        assert_eq!(eval_str(ctor_args), "42|2|true|true|true");

        let shadow_and_nest = "\
            const pShadow = (function e(e){ return e; })(99);\n\
            const vShadow = (function e(){ var e = 88; return e; })();\n\
            const sloppyAssign = (function e(){ e = 12; return typeof e; })();\n\
            const nested = (function fact(k){ return () => k <= 1 ? 1 : k * fact(k - 1)(); })(5)();\n\
            const outerCheck = (function selfOnly(){ return typeof selfOnly; })();\n\
            [pShadow, vShadow, sloppyAssign, nested, outerCheck, typeof selfOnly].join('|');\n\
        ";
        assert_eq!(eval_str(shadow_and_nest), "99|88|function|120|function|undefined");
    }
}
