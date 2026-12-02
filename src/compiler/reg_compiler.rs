//! Lexical register compiler: compiles JS/TS AST statements into 32-bit register bytecode
//! with flat r0..r255 local slots, closure upvalues, switch, for..in, classes, and try/catch.

use crate::constants::vm_sentinels::{
    KEY_CLASS_FIELDS, PREFIX_GET, PREFIX_PRIV, PREFIX_PRIV_FMT, PREFIX_SET, PREFIX_VAR0,
    PREFIX_VAR1,
};
use crate::nanbox::SymbolTable;
use crate::reg_ast::{ClassMethodKind, Pattern, RExpr, RProgram, RStmt, RTarget, SwitchCase};
use crate::reg_bytecode::{ClassSpec, CompiledUnit, Inst, RegOp};
use crate::reg_compile_ctx::{Compiler, FinallyCtx, FinallyExit, LocalSlot, TryScopeCtx};
use crate::reg_compile_ctrl::{compile_cond_loop, compile_for, compile_for_iter, ForIterKind};
use crate::reg_compile_expr::compile_expr;
use crate::zero_js_ast::JsTrap;

pub(crate) use super::reg_lazy;
pub use super::reg_opt::build_try_sidetable;
pub(crate) use reg_lazy::{ensure_proto_compiled, LazyFnBody};

/// Compilation metrics comparing eager and lazy bytecode emission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CompileStats {
    pub protos: usize,
    pub stubs: usize,
    pub ops: usize,
    pub parse_us: u128,
    pub compile_us: u128,
}

/// Measures parse and compile cost for eager vs lazy compilation modes.
pub fn measure_compile(src: &str, lazy: bool) -> Result<CompileStats, JsTrap> {
    let t_parse = std::time::Instant::now();
    let prog = crate::reg_ast::parse_reg_program(src)?;
    let parse_us = t_parse.elapsed().as_micros();
    let mut syms = SymbolTable::default();
    let mut strings = Vec::new();
    let mut bigints = Vec::new();
    let t_cmp = std::time::Instant::now();
    let unit = compile_reg_program_with_mode(&prog, &mut syms, &mut strings, &mut bigints, 0, 0, lazy, false)?;
    let compile_us = t_cmp.elapsed().as_micros();
    let protos = unit.protos.len();
    let stubs = unit.protos.iter().filter(|p| p.code.ops.is_empty()).count();
    let ops = unit.protos.iter().map(|p| p.code.ops.len()).sum();
    Ok(CompileStats { protos, stubs, ops, parse_us, compile_us })
}

pub fn compile_reg_program(
    prog: &RProgram,
    syms: &mut SymbolTable,
    strings: &mut Vec<String>,
    bigints: &mut Vec<i128>,
    proto_base: u32,
    class_base: u32,
) -> Result<CompiledUnit, JsTrap> {
    compile_reg_program_with_mode(prog, syms, strings, bigints, proto_base, class_base, true, false)
}

pub(crate) fn has_use_strict_directive(stmts: &[RStmt]) -> bool {
    for stmt in stmts {
        match stmt {
            RStmt::Expr(RExpr::Str(s)) => {
                if s == "use strict" {
                    return true;
                }
            }
            _ => break,
        }
    }
    false
}

pub(crate) fn compile_reg_program_with_mode(
    prog: &RProgram,
    syms: &mut SymbolTable,
    strings: &mut Vec<String>,
    bigints: &mut Vec<i128>,
    proto_base: u32,
    class_base: u32,
    lazy: bool,
    is_module: bool,
) -> Result<CompiledUnit, JsTrap> {
    let mut c = Compiler {
        syms, strings, bigints, proto_base, class_base,
        protos: Vec::new(), classes: Vec::new(), lazy_fns: Vec::new(),
        defer_inner: lazy, stack: Vec::new(),
    };
    c.push_func(0, false, false);
    c.cur()?.is_strict = is_module || has_use_strict_directive(&prog.stmts);
    if is_module {
        c.push_func(0, false, false);
        c.cur()?.is_strict = true;
        let mod_ret = compile_body_hoisted_inner(&mut c, &prog.stmts, true)?;
        let ret_r = match mod_ret {
            Some(r) => r,
            None => {
                let u = c.alloc_reg()?;
                c.emit(Inst::abc(RegOp::LoadSpec, u, 0, 0));
                u
            }
        };
        c.emit(Inst::abc(RegOp::Return, ret_r, 0, 0));
        let mod_pid = c.pop_func()?;
        let fn_r = c.alloc_reg()?;
        c.emit(Inst::abx(RegOp::MakeClosure, fn_r, mod_pid as u16));
        c.emit(Inst::abc(RegOp::Call, fn_r, fn_r, 0));
        c.emit(Inst::abc(RegOp::Return, fn_r, 0, 0));
    } else {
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
    }
    let main_id = c.pop_func()?;
    Ok(CompiledUnit {
        main_proto: main_id,
        protos: c.protos,
        classes: c.classes,
        lazy_fns: c.lazy_fns,
    })
}

struct HoistedFn<'a> {
    params: &'a [String],
    body: &'a [RStmt],
    is_async: bool,
    is_generator: bool,
    pc: usize,
    dst_reg: u8,
}

pub(crate) fn strip_var_pat(raw: &str) -> (&str, bool, bool) {
    if let Some(name) = raw.strip_prefix(PREFIX_VAR1) {
        (name, true, true)
    } else if let Some(name) = raw.strip_prefix(PREFIX_VAR0) {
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
                RStmt::ExportDecl { stmt: Some(inner), .. } => {
                    work.push(std::slice::from_ref(inner.as_ref()));
                }
                RStmt::ImportDecl { .. }
                | RStmt::ExportDecl { .. }
                | RStmt::FuncDecl { .. }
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

fn predeclare_one_lexical(
    c: &mut Compiler<'_>,
    name: &str,
    is_const: bool,
    scope_start: usize,
) -> Result<(), JsTrap> {
    let exists = c
        .cur()?
        .locals
        .get(scope_start..)
        .is_some_and(|sl| sl.iter().any(|l| l.name == name));
    if !exists {
        c.ensure_env_if_at_limit()?;
        let slot = c.alloc_local_slot(name, is_const)?;
        init_local_undef(c, &slot)?;
    }
    Ok(())
}

pub(crate) fn for_each_lexical_binding<'a>(
    root: &'a [RStmt],
    mut visit: impl FnMut(&'a str, bool) -> Result<(), JsTrap>,
) -> Result<(), JsTrap> {
    let mut work: Vec<&'a [RStmt]> = vec![root];
    while let Some(stmts) = work.pop() {
        for s in stmts {
            match s {
                RStmt::ClassDecl { name, .. } => visit(name.as_str(), false)?,
                RStmt::VarDecl { pat, is_const, .. } => match pat {
                    Pattern::Ident(raw) => {
                        let (name, is_var, _) = strip_var_pat(raw);
                        if !is_var {
                            visit(name, *is_const)?;
                        }
                    }
                    Pattern::Array(names) => {
                        for name in names {
                            visit(name.as_str(), *is_const)?;
                        }
                    }
                    Pattern::Object(pairs) => {
                        for (_, alias) in pairs {
                            visit(alias.as_str(), *is_const)?;
                        }
                    }
                },
                RStmt::Seq(inner) => work.push(inner),
                RStmt::Labeled { stmt, .. } => work.push(std::slice::from_ref(stmt.as_ref())),
                RStmt::ExportDecl { stmt: Some(inner), .. } => {
                    work.push(std::slice::from_ref(inner.as_ref()));
                }
                _ => {}
            }
        }
    }
    Ok(())
}

pub(crate) fn predeclare_lexical_slots(
    c: &mut Compiler<'_>,
    root: &[RStmt],
    scope_start: usize,
) -> Result<(), JsTrap> {
    for_each_lexical_binding(root, |name, is_const| predeclare_one_lexical(c, name, is_const, scope_start))
}

fn alloc_or_reuse_lexical_slot(
    c: &mut Compiler<'_>,
    name: &str,
    is_const: bool,
) -> Result<(LocalSlot, bool), JsTrap> {
    if let Some((existing, _)) = c.resolve_current_scope_slot(name) {
        return Ok((existing, true));
    }
    c.ensure_env_if_at_limit()?;
    Ok((c.alloc_local_slot(name, is_const)?, false))
}

fn is_hoisted_func_stmt(s: &RStmt) -> bool {
    match s {
        RStmt::FuncDecl { .. } => true,
        RStmt::ExportDecl { stmt: Some(inner), .. } => matches!(inner.as_ref(), RStmt::FuncDecl { .. }),
        _ => false,
    }
}

pub(crate) fn compile_body_hoisted(c: &mut Compiler<'_>, body: &[RStmt]) -> Result<(), JsTrap> {
    let _ = compile_body_hoisted_inner(c, body, false)?;
    Ok(())
}

pub(crate) fn compile_body_hoisted_inner(
    c: &mut Compiler<'_>,
    body: &[RStmt],
    return_last: bool,
) -> Result<Option<u8>, JsTrap> {
    let mut hoisted: Vec<HoistedFn<'_>> = Vec::new();
    let mut hoisted_exports: Vec<(LocalSlot, &[crate::reg_ast::ExportSpec])> = Vec::new();
    for s in body {
        let (fn_parts, exp_specs) = match s {
            RStmt::FuncDecl { name, params, body: fbody, is_async, is_generator } => {
                (Some((name, params, fbody, *is_async, *is_generator)), None)
            }
            RStmt::ExportDecl { stmt: Some(inner), specs, .. } => match inner.as_ref() {
                RStmt::FuncDecl { name, params, body: fbody, is_async, is_generator } => {
                    (Some((name, params, fbody, *is_async, *is_generator)), Some(specs.as_slice()))
                }
                _ => (None, None),
            },
            _ => (None, None),
        };
        if let Some((name, params, fbody, is_async, is_generator)) = fn_parts {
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
            hoisted.push(HoistedFn { params, body: fbody, is_async, is_generator, pc, dst_reg });
            if let Some(specs) = exp_specs {
                hoisted_exports.push((slot, specs));
            }
        }
    }
    for (slot, specs) in hoisted_exports {
        let r = c.load_local_slot(&slot, None)?;
        for sp in specs {
            emit_export_prop(c, &sp.exported, r)?;
        }
        c.rewind_scratch();
    }
    hoist_var_decls(c, body)?;
    predeclare_lexical_slots(c, body, 0)?;
    let total = body.len();
    let mut last_reg: Option<u8> = None;
    for (idx, s) in body.iter().enumerate() {
        if !is_hoisted_func_stmt(s) {
            let is_last = return_last && idx.saturating_add(1) == total;
            let r = compile_stmt(c, s)?;
            if is_last && matches!(s, RStmt::Expr(_)) {
                last_reg = Some(r);
            } else {
                c.rewind_scratch();
            }
        }
    }
    for h in hoisted {
        let pid = c.compile_func_body(h.params, h.body, h.is_async, h.is_generator)?;
        if let Some(op) = c.cur()?.ops.get_mut(h.pc) {
            *op = Inst::abx(RegOp::MakeClosure, h.dst_reg, pid as u16);
        }
    }
    Ok(last_reg)
}

fn emit_export_prop(c: &mut Compiler<'_>, exported: &str, src_r: u8) -> Result<(), JsTrap> {
    let sym = c.add_sym(exported)?;
    c.emit(Inst::abx(RegOp::ExportProp, src_r, sym));
    Ok(())
}

pub(crate) fn emit_global_store(c: &mut Compiler<'_>, name: &str, src_r: u8, is_const: bool) -> Result<(), JsTrap> {
    let sym = c.add_sym(name)?;
    let op = if is_const { RegOp::StoreGlobalConst } else { RegOp::StoreGlobal };
    c.emit(Inst::abx(op, src_r, sym));
    Ok(())
}

pub(crate) fn compile_stmt(c: &mut Compiler<'_>, stmt: &RStmt) -> Result<u8, JsTrap> {
    let top_level = c.is_top_level();
    match stmt {
        RStmt::ImportDecl { specifier, specs } => {
            let spec_idx = c.add_str_const(specifier)?;
            let ns_tmp = c.alloc_reg()?;
            c.emit(Inst::abx(RegOp::LoadModuleNs, ns_tmp, spec_idx));
            if specs.is_empty() {
                c.rewind_scratch();
                return Ok(0);
            }
            let ns_slot = c.pin_temp(ns_tmp)?;
            c.rewind_scratch();
            for sp in specs {
                let ns_r = c.load_local_slot(&ns_slot, None)?;
                let val_r = if sp.imported == "*" {
                    ns_r
                } else {
                    let out_r = c.alloc_reg()?;
                    let site = c.add_prop_site(&sp.imported)?;
                    c.emit_get_prop(out_r, ns_r, site, true);
                    out_r
                };
                if top_level {
                    emit_global_store(c, &sp.local, val_r, true)?;
                } else {
                    c.ensure_env_if_at_limit()?;
                    let slot = c.alloc_local_slot(&sp.local, true)?;
                    c.store_local_slot(&slot, val_r)?;
                }
                c.rewind_scratch();
            }
            Ok(0)
        }
        RStmt::ExportDecl { stmt, default_expr, specs, from, star_ns } => {
            if let Some(from_spec) = from {
                let spec_idx = c.add_str_const(from_spec)?;
                let ns_tmp = c.alloc_reg()?;
                c.emit(Inst::abx(RegOp::LoadModuleNs, ns_tmp, spec_idx));
                if let Some(opt_ns) = star_ns {
                    if let Some(ns_name) = opt_ns {
                        emit_export_prop(c, ns_name, ns_tmp)?;
                    } else {
                        c.emit(Inst::abc(RegOp::ExportStar, ns_tmp, 0, 0));
                    }
                } else {
                    for sp in specs {
                        let val_r = c.alloc_reg()?;
                        let site = c.add_prop_site(&sp.local)?;
                        c.emit_get_prop(val_r, ns_tmp, site, true);
                        emit_export_prop(c, &sp.exported, val_r)?;
                    }
                }
                c.rewind_scratch();
                return Ok(0);
            }
            if let Some(expr) = default_expr {
                let r = compile_expr(c, expr, None)?;
                emit_export_prop(c, "default", r)?;
                c.rewind_scratch();
                return Ok(0);
            }
            if let Some(inner) = stmt {
                let _ = compile_stmt(c, inner)?;
                c.rewind_scratch();
            }
            for sp in specs {
                let val_r = compile_expr(c, &RExpr::Ident(sp.local.clone()), None)?;
                emit_export_prop(c, &sp.exported, val_r)?;
                c.rewind_scratch();
            }
            Ok(0)
        }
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
                        let (slot, predeclared) = alloc_or_reuse_lexical_slot(c, name, *is_const)?;
                        if !predeclared {
                            init_local_undef(c, &slot)?;
                        }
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
                            let (slot, _) = alloc_or_reuse_lexical_slot(c, name, *is_const)?;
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
                        let floor = base_floor.max(c.cur()?.captured_reg_floor);
                        c.cur()?.reg_floor = floor;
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
                            let (slot, _) = alloc_or_reuse_lexical_slot(c, alias, *is_const)?;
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
                        let floor = base_floor.max(c.cur()?.captured_reg_floor);
                        c.cur()?.reg_floor = floor;
                        c.rewind_scratch();
                    }
                }
            }
            Ok(0)
        }
        RStmt::FuncDecl { name, params, body, is_async, is_generator } => {
            if top_level {
                let r = c.alloc_reg()?;
                let pid = c.compile_func_body(params, body, *is_async, *is_generator)?;
                c.emit(Inst::abx(RegOp::MakeClosure, r, pid as u16));
                emit_global_store(c, name, r, false)?;
                c.rewind_scratch();
                return Ok(0);
            }
            c.ensure_env_if_at_limit()?;
            let slot = c.alloc_local_slot(name, false)?;
            let pid = c.compile_func_body(params, body, *is_async, *is_generator)?;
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
                Some(alloc_or_reuse_lexical_slot(c, name, false)?.0)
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
                let stmt = if let Some(ref block) = f.block {
                    RStmt::Block(block.clone())
                } else {
                    let val = f.init.clone().unwrap_or(RExpr::Undefined);
                    RStmt::Expr(RExpr::Assign {
                        target: RTarget::Prop { obj: Box::new(RExpr::This), prop: f.name.clone() },
                        value: Box::new(val),
                    })
                };
                if f.is_static {
                    static_field_stmts.push(stmt);
                } else {
                    field_stmts.push(stmt);
                }
            }
            if !field_stmts.is_empty() {
                let init_pid = c.compile_method_body(&[], &field_stmts, false, false, Some(cid))?;
                meth_list.push((c.syms.intern(KEY_CLASS_FIELDS), init_pid));
            }
            let static_fields_init = if static_field_stmts.is_empty() {
                None
            } else {
                Some(c.compile_method_body(&[], &static_field_stmts, false, false, Some(cid))?)
            };
            for m in methods {
                let pid = c.compile_method_body(
                    &m.params, &m.body, m.is_async, m.is_generator, Some(cid),
                )?;
                if let Some(ref key_expr) = m.computed_key {
                    dyn_methods.push((key_expr, pid, m.is_static, m.kind));
                } else if m.name == "constructor" && !m.is_static && m.kind == ClassMethodKind::Normal {
                    ctor_proto = Some(pid);
                } else {
                    let base = if let Some(priv_name) = m.name.strip_prefix(PREFIX_PRIV) {
                        format!("{PREFIX_PRIV_FMT}{cid}:{priv_name}")
                    } else {
                        m.name.clone()
                    };
                    let key = match m.kind {
                        ClassMethodKind::Normal => base,
                        ClassMethodKind::Getter => format!("{PREFIX_GET}{base}"),
                        ClassMethodKind::Setter => format!("{PREFIX_SET}{base}"),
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
                emit_global_store(c, name, r, false)?;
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
            emit_return_with_finally(c, r)?;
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
        RStmt::While { cond, body } => compile_cond_loop(c, cond, body, false),
        RStmt::DoWhile { body, cond } => compile_cond_loop(c, cond, body, true),
        RStmt::For { init, cond, step, body } => {
            compile_for(c, init.as_deref(), cond.as_ref(), step.as_ref(), body)
        }
        RStmt::ForOf { var, iter, body } => {
            compile_for_iter(c, var, ForIterKind::Of, iter, body)
        }
        RStmt::ForIn { var, is_decl, is_const, obj, body } => {
            compile_for_iter(c, var, ForIterKind::In { is_decl: *is_decl, is_const: *is_const }, obj, body)
        }
        RStmt::Switch { disc, cases } => compile_switch(c, disc, cases),
        RStmt::Try { try_b, has_catch, catch_var, catch_b, finally_b } => {
            compile_try(c, try_b, *has_catch, catch_var.as_deref(), catch_b, finally_b)
        }
        RStmt::Throw(expr) => {
            let r = compile_expr(c, expr, None)?;
            c.emit(Inst::abc(RegOp::Throw, r, 0, 0));
            c.rewind_scratch();
            Ok(0)
        }
        RStmt::Break(label) => {
            let target_id = {
                let loops = &c.cur()?.loops;
                let lp = if let Some(lbl) = label {
                    loops.iter().rev().find(|lp| lp.labels.iter().any(|l| l == lbl))
                } else {
                    loops.iter().rev().find(|lp| !lp.is_block)
                };
                lp.map(|l| l.loop_id)
            };
            if let Some(lid) = target_id {
                emit_loop_jump_by_id(c, lid, false)?;
            }
            Ok(0)
        }
        RStmt::Continue(label) => {
            let target_id = {
                let loops = &c.cur()?.loops;
                let lp = if let Some(lbl) = label {
                    loops.iter().rev().find(|lp| !lp.is_block && !lp.is_switch && lp.labels.iter().any(|l| l == lbl))
                } else {
                    loops.iter().rev().find(|lp| !lp.is_block && !lp.is_switch)
                };
                lp.map(|l| l.loop_id)
            };
            if let Some(lid) = target_id {
                emit_loop_jump_by_id(c, lid, true)?;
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
                c.push_labeled_block_ctx(labels)?;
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

pub(crate) fn compile_block_body(
    c: &mut Compiler<'_>,
    stmts: &[RStmt],
    prev_locals: usize,
) -> Result<(), JsTrap> {
    predeclare_lexical_slots(c, stmts, prev_locals)?;
    for s in stmts {
        let _ = compile_stmt(c, s)?;
        c.rewind_scratch();
    }
    Ok(())
}

pub(crate) fn compile_block_scoped(c: &mut Compiler<'_>, stmts: &[RStmt]) -> Result<(), JsTrap> {
    let prev_locals = c.cur()?.locals.len();
    let prev_floor = c.cur()?.reg_floor;
    c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_add(1);
    compile_block_body(c, stmts, prev_locals)?;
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
    c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_add(1);
    for cs in cases {
        predeclare_lexical_slots(c, &cs.body, prev_locals)?;
    }
    c.push_switch_ctx()?;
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
    c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_sub(1);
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

fn emit_try_pops(c: &mut Compiler<'_>, from_idx: usize) -> Result<(), JsTrap> {
    let pops = c.cur()?.try_scopes.get(from_idx..).map_or(0, |sl| {
        sl.iter().filter(|s| s.has_try_handler).count()
    });
    for _ in 0..pops {
        c.emit(Inst::abc(RegOp::TryPop, 0, 0, 0));
    }
    Ok(())
}

fn emit_return_with_finally(c: &mut Compiler<'_>, val_r: u8) -> Result<(), JsTrap> {
    let fin_info = c.cur()?.try_scopes.iter().enumerate().rev().find_map(|(i, s)| {
        s.finally_ctx.as_ref().map(|f| (i, f.kind_slot.clone(), f.val_slot.clone()))
    });
    let Some((fin_idx, kind_slot, val_slot)) = fin_info else {
        c.emit(Inst::abc(RegOp::Return, val_r, 0, 0));
        return Ok(());
    };
    c.store_local_slot(&val_slot, val_r)?;
    emit_try_pops(c, fin_idx)?;
    let k_r = c.alloc_reg()?;
    c.emit(Inst::asbx(RegOp::LoadInt, k_r, 2));
    c.store_local_slot(&kind_slot, k_r)?;
    c.rewind_scratch();
    let j = c.emit_jump(RegOp::Jump, 0)?;
    if let Some(fin) = c.cur()?.try_scopes.get_mut(fin_idx).and_then(|s| s.finally_ctx.as_mut()) {
        fin.has_return = true;
        fin.to_finally_jumps.push(j);
    }
    Ok(())
}

fn emit_loop_jump_by_id(c: &mut Compiler<'_>, target_loop_id: usize, is_continue: bool) -> Result<(), JsTrap> {
    let Some((target_idx, target_try_len)) = c
        .cur()?
        .loops
        .iter()
        .enumerate()
        .rev()
        .find(|(_, lp)| lp.loop_id == target_loop_id)
        .map(|(i, lp)| (i, lp.try_scope_len))
    else {
        return Ok(());
    };
    let fin_idx = c
        .cur()?
        .try_scopes
        .get(target_try_len..)
        .and_then(|sl| sl.iter().rposition(|s| s.finally_ctx.is_some()))
        .map(|rel| target_try_len + rel);
    let Some(fidx) = fin_idx else {
        emit_try_pops(c, target_try_len)?;
        let j = c.emit_jump(RegOp::Jump, 0)?;
        if let Some(lp) = c.cur()?.loops.get_mut(target_idx) {
            if is_continue {
                lp.continues.push(j);
            } else {
                lp.breaks.push(j);
            }
        }
        return Ok(());
    };
    emit_try_pops(c, fidx)?;
    let (kind_slot, kind_code) = {
        let fin = c.cur()?.try_scopes[fidx]
            .finally_ctx
            .as_mut()
            .ok_or_else(|| JsTrap::RuntimeError("missing finally ctx".to_string()))?;
        let code = if let Some(existing) = fin.exits.iter().find(|e| e.loop_id == target_loop_id && e.is_continue == is_continue) {
            existing.kind_code
        } else {
            let code = i16::try_from(fin.exits.len().saturating_add(3))
                .map_err(|_| JsTrap::RuntimeError("too many finally exits".to_string()))?;
            fin.exits.push(FinallyExit { loop_id: target_loop_id, is_continue, kind_code: code });
            code
        };
        (fin.kind_slot.clone(), code)
    };
    let k_r = c.alloc_reg()?;
    c.emit(Inst::asbx(RegOp::LoadInt, k_r, kind_code));
    c.store_local_slot(&kind_slot, k_r)?;
    c.rewind_scratch();
    let j = c.emit_jump(RegOp::Jump, 0)?;
    if let Some(fin) = c.cur()?.try_scopes.get_mut(fidx).and_then(|s| s.finally_ctx.as_mut()) {
        fin.to_finally_jumps.push(j);
    }
    Ok(())
}

fn bind_catch_var(c: &mut Compiler<'_>, catch_var: Option<&str>) -> Result<(), JsTrap> {
    if let Some(cv) = catch_var {
        c.ensure_env_if_at_limit()?;
        let slot = c.alloc_local_slot(cv, false)?;
        match &slot {
            LocalSlot::Reg(er) => {
                c.emit(Inst::abc(RegOp::LoadExc, *er, 0, 0));
            }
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
    Ok(())
}

fn emit_finally_postlude(c: &mut Compiler<'_>, fin_ctx: FinallyCtx) -> Result<(), JsTrap> {
    let kind_r = c.load_local_slot(&fin_ctx.kind_slot, None)?;
    let j_normal = c.emit_jump(RegOp::JumpIfFalse, kind_r)?;
    c.rewind_scratch();

    let emit_code_cmp = |c: &mut Compiler<'_>, code: i16| -> Result<usize, JsTrap> {
        let kr = c.load_local_slot(&fin_ctx.kind_slot, None)?;
        let cr = c.alloc_reg()?;
        c.emit(Inst::asbx(RegOp::LoadInt, cr, code));
        let cmp = c.alloc_reg()?;
        c.emit(Inst::abc(RegOp::StrictEq, cmp, kr, cr));
        c.emit_jump(RegOp::JumpIfFalse, cmp)
    };

    let j_not_throw = emit_code_cmp(c, 1)?;
    let exc_r = c.load_local_slot(&fin_ctx.val_slot, None)?;
    c.emit(Inst::abc(RegOp::Throw, exc_r, 0, 0));
    c.patch_jump(j_not_throw)?;
    c.rewind_scratch();

    if fin_ctx.has_return {
        let j_not_ret = emit_code_cmp(c, 2)?;
        let ret_r = c.load_local_slot(&fin_ctx.val_slot, None)?;
        emit_return_with_finally(c, ret_r)?;
        c.patch_jump(j_not_ret)?;
        c.rewind_scratch();
    }

    for exit in fin_ctx.exits {
        let j_not_exit = emit_code_cmp(c, exit.kind_code)?;
        emit_loop_jump_by_id(c, exit.loop_id, exit.is_continue)?;
        c.patch_jump(j_not_exit)?;
        c.rewind_scratch();
    }

    c.patch_jump(j_normal)?;
    Ok(())
}

fn compile_try(
    c: &mut Compiler<'_>,
    try_b: &[RStmt],
    has_catch: bool,
    catch_var: Option<&str>,
    catch_b: &[RStmt],
    finally_b: &[RStmt],
) -> Result<u8, JsTrap> {
    if finally_b.is_empty() {
        let j_push = c.emit_jump(RegOp::TryPush, 1)?;
        c.cur()?.try_scopes.push(TryScopeCtx { has_try_handler: true, finally_ctx: None });
        compile_block_scoped(c, try_b)?;
        let _ = c.cur()?.try_scopes.pop();
        c.emit(Inst::abc(RegOp::TryPop, 0, 0, 0));
        let j_after_catch = c.emit_jump(RegOp::Jump, 0)?;
        c.patch_jump(j_push)?;
        let prev_locals = c.cur()?.locals.len();
        let prev_floor = c.cur()?.reg_floor;
        bind_catch_var(c, catch_var)?;
        compile_block_scoped(c, catch_b)?;
        c.release_scope(prev_locals, prev_floor)?;
        c.patch_jump(j_after_catch)?;
        return Ok(0);
    }

    let outer_floor = c.cur()?.reg_floor;
    c.ensure_env_if_at_limit()?;
    let kind_slot = c.alloc_pinned_temp()?;
    let val_slot = c.alloc_pinned_temp()?;
    let floor_after_alloc = c.cur()?.reg_floor;

    let z_r = c.alloc_reg()?;
    c.emit(Inst::asbx(RegOp::LoadInt, z_r, 0));
    c.store_local_slot(&kind_slot, z_r)?;
    let u_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::LoadSpec, u_r, 0, 0));
    c.store_local_slot(&val_slot, u_r)?;
    c.rewind_scratch();

    let j_push = c.emit_jump(RegOp::TryPush, u8::from(has_catch))?;
    c.cur()?.try_scopes.push(TryScopeCtx {
        has_try_handler: true,
        finally_ctx: Some(FinallyCtx {
            kind_slot: kind_slot.clone(),
            val_slot: val_slot.clone(),
            to_finally_jumps: Vec::new(),
            has_return: false,
            exits: Vec::new(),
        }),
    });
    compile_block_scoped(c, try_b)?;
    let mut fin_ctx = c
        .cur()?
        .try_scopes
        .pop()
        .and_then(|s| s.finally_ctx)
        .ok_or_else(|| JsTrap::RuntimeError("missing try_b finally ctx".to_string()))?;
    c.emit(Inst::abc(RegOp::TryPop, 0, 0, 0));
    let j_try_ok = c.emit_jump(RegOp::Jump, 0)?;
    c.patch_jump(j_push)?;
    let j_catch_ok = if has_catch {
        let j_push_catch = c.emit_jump(RegOp::TryPush, 0)?;
        let prev_locals = c.cur()?.locals.len();
        let prev_floor = c.cur()?.reg_floor;
        bind_catch_var(c, catch_var)?;
        c.cur()?.try_scopes.push(TryScopeCtx {
            has_try_handler: true,
            finally_ctx: Some(fin_ctx),
        });
        compile_block_scoped(c, catch_b)?;
        fin_ctx = c
            .cur()?
            .try_scopes
            .pop()
            .and_then(|s| s.finally_ctx)
            .ok_or_else(|| JsTrap::RuntimeError("missing catch_b finally ctx".to_string()))?;
        c.release_scope(prev_locals, prev_floor)?;
        c.emit(Inst::abc(RegOp::TryPop, 0, 0, 0));
        let j_ok = c.emit_jump(RegOp::Jump, 0)?;
        c.patch_jump(j_push_catch)?;
        let e_r = c.alloc_reg()?;
        c.emit(Inst::abc(RegOp::LoadExc, e_r, 0, 0));
        c.store_local_slot(&val_slot, e_r)?;
        let k_r = c.alloc_reg()?;
        c.emit(Inst::asbx(RegOp::LoadInt, k_r, 1));
        c.store_local_slot(&kind_slot, k_r)?;
        c.rewind_scratch();
        Some(j_ok)
    } else {
        let e_r = c.alloc_reg()?;
        c.emit(Inst::abc(RegOp::LoadExc, e_r, 0, 0));
        c.store_local_slot(&val_slot, e_r)?;
        let k_r = c.alloc_reg()?;
        c.emit(Inst::asbx(RegOp::LoadInt, k_r, 1));
        c.store_local_slot(&kind_slot, k_r)?;
        c.rewind_scratch();
        None
    };
    c.patch_jump(j_try_ok)?;
    if let Some(j_ok) = j_catch_ok {
        c.patch_jump(j_ok)?;
    }
    for j in &fin_ctx.to_finally_jumps {
        c.patch_jump(*j)?;
    }
    compile_block_scoped(c, finally_b)?;
    emit_finally_postlude(c, fin_ctx)?;
    if c.cur()?.reg_floor == floor_after_alloc {
        let fb = c.cur()?;
        let next = outer_floor.max(fb.captured_reg_floor);
        fb.reg_floor = next;
        fb.next_reg = next;
    }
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

    fn eval_str(src: &str) -> String { crate::reg_vm::eval_ts_str(src) }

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
