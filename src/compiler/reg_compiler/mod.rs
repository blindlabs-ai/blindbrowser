//! Lexical register compiler: compiles JS/TS AST statements into 32-bit register bytecode
//! with flat r0..r255 local slots, closure upvalues, switch, for..in, classes, and try/catch.

pub(crate) mod ctrl_try;
mod scope_hoist;

use crate::nanbox::SymbolTable;
use crate::reg_ast::{Pattern, RExpr, RProgram, RStmt};
use crate::reg_bytecode::{CompiledUnit, Inst, RegOp};
use crate::reg_compile_ctx::{Compiler, LocalKind, LocalSlot};
use crate::reg_compile_ctrl::{compile_cond_loop, compile_for, compile_for_iter, ForIterKind};
use crate::reg_compile_expr::compile_expr;
use crate::zero_js_ast::JsTrap;
use std::borrow::Borrow;
use std::collections::{HashMap, HashSet};
use std::hash::Hash;

pub(crate) use super::reg_lazy;
pub use super::reg_opt::build_try_sidetable;
use ctrl_try::{
    compile_class_decl, compile_switch, compile_try, emit_loop_jump_by_id,
    emit_return_with_finally,
};
pub(crate) use reg_lazy::{ensure_proto_compiled, LazyFnBody};
pub(crate) use scope_hoist::{
    compile_body_hoisted, compile_body_hoisted_inner, for_each_block_func_decl,
    for_each_lexical_binding, predeclare_lexical_slots, strip_var_pat,
};
use scope_hoist::{
    alloc_or_reuse_lexical_slot, compile_block_stmt, finish_destr_scope, hoist_block_func_slices,
    init_local_undef,
};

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
    let unit = compile_reg_program_with_mode(
        &prog, &mut syms, &mut strings, &mut bigints, 0, 0, lazy, false,
    )?;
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
    let mut top_level_lexicals = HashSet::new();
    if !is_module {
        let _ = for_each_lexical_binding(&prog.stmts, |name, _| {
            top_level_lexicals.insert(name.to_string());
            Ok(())
        });
    }
    let mut c = Compiler {
        syms, strings, bigints, proto_base, class_base,
        protos: Vec::new(), classes: Vec::new(), lazy_fns: Vec::new(),
        defer_inner: lazy, stack: Vec::new(), top_level_lexicals,
        str_const_map: HashMap::new(), bigint_const_map: HashMap::new(),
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
        let mut hoisted_vars = HashSet::new();
        hoist_top_level_vars(&mut c, &prog.stmts, ret_r, &mut hoisted_vars)?;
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

#[cfg(test)]
mod const_pool_dedup_tests {
    use super::compile_reg_program_with_mode;
    use crate::nanbox::SymbolTable;
    use crate::reg_ast::parse_reg_program;

    #[test]
    fn repeated_70k_str_and_bigint_use_tiny_const_and_backing_pools() {
        let mut src = String::from("var s = [");
        for i in 0..70_000 {
            if i > 0 {
                src.push(',');
            }
            src.push_str("\"dup\"");
        }
        src.push_str("]; var b = [");
        for i in 0..70_000 {
            if i > 0 {
                src.push(',');
            }
            src.push_str("123456789012345678901234567890n");
        }
        src.push_str("];");
        let prog = parse_reg_program(&src).expect("parse");
        let mut syms = SymbolTable::default();
        let mut strings = Vec::new();
        let mut bigints = Vec::new();
        let unit = compile_reg_program_with_mode(
            &prog, &mut syms, &mut strings, &mut bigints, 0, 0, true, false,
        )
        .expect("compile");
        let main_consts = unit.protos[unit.main_proto as usize].code.consts.len();
        assert_eq!(strings.len(), 1, "expected 1 interned string, got {}", strings.len());
        assert_eq!(bigints.len(), 1, "expected 1 interned bigint, got {}", bigints.len());
        assert!(main_consts < 5, "expected < 5 const slots, got {main_consts}");
    }
}

pub(crate) fn intern_pool_u32<T, Q>(
    items: &mut Vec<T>,
    map: &mut HashMap<T, u32>,
    key: &Q,
    make: impl FnOnce() -> T,
    err_msg: &'static str,
) -> Result<u32, JsTrap>
where
    T: Eq + Hash + Clone + Borrow<Q>,
    Q: Eq + Hash + ?Sized,
{
    if let Some(&id) = map.get(key) {
        return Ok(id);
    }
    let id = u32::try_from(items.len())
        .map_err(|_| JsTrap::RuntimeError(err_msg.to_string()))?;
    let val = make();
    items.push(val.clone());
    map.insert(val, id);
    Ok(id)
}

pub(crate) fn emit_export_prop(
    c: &mut Compiler<'_>,
    exported: &str,
    src_r: u8,
) -> Result<(), JsTrap> {
    let sym = c.add_sym(exported)?;
    c.emit(Inst::abx(RegOp::ExportProp, src_r, sym));
    Ok(())
}

pub(crate) fn emit_global_store(
    c: &mut Compiler<'_>,
    name: &str,
    src_r: u8,
    is_const: bool,
) -> Result<(), JsTrap> {
    let sym = c.add_sym(name)?;
    let op = if is_const { RegOp::StoreGlobalConst } else { RegOp::StoreGlobal };
    c.emit(Inst::abx(op, src_r, sym));
    Ok(())
}

fn emit_top_level_var_init(
    c: &mut Compiler<'_>,
    raw: &str,
    undef_r: u8,
    seen: &mut HashSet<String>,
) -> Result<(), JsTrap> {
    let (name, is_var, _) = strip_var_pat(raw);
    if is_var && !c.top_level_lexicals.contains(name) && seen.insert(name.to_string()) {
        let mut key = String::with_capacity(crate::reg_vm::RegVm::PREFIX_VAR_INIT.len() + name.len());
        key.push_str(crate::reg_vm::RegVm::PREFIX_VAR_INIT);
        key.push_str(name);
        let sym = c.add_sym(&key)?;
        c.emit(Inst::abx(RegOp::StoreGlobal, undef_r, sym));
    }
    Ok(())
}

fn hoist_top_level_vars(
    c: &mut Compiler<'_>,
    stmts: &[RStmt],
    undef_r: u8,
    seen: &mut HashSet<String>,
) -> Result<(), JsTrap> {
    for stmt in stmts {
        match stmt {
            RStmt::VarDecl { pat: Pattern::Ident(raw), .. } => {
                emit_top_level_var_init(c, raw, undef_r, seen)?;
            }
            RStmt::Block(inner) | RStmt::Seq(inner) => {
                hoist_top_level_vars(c, inner, undef_r, seen)?;
            }
            RStmt::If { then_b, else_b, .. } => {
                hoist_top_level_vars(c, then_b, undef_r, seen)?;
                hoist_top_level_vars(c, else_b, undef_r, seen)?;
            }
            RStmt::While { body, .. } | RStmt::DoWhile { body, .. } => {
                hoist_top_level_vars(c, body, undef_r, seen)?;
            }
            RStmt::For { init, body, .. } => {
                if let Some(i_stmt) = init {
                    hoist_top_level_vars(c, std::slice::from_ref(i_stmt.as_ref()), undef_r, seen)?;
                }
                hoist_top_level_vars(c, body, undef_r, seen)?;
            }
            RStmt::ForOf { var, body, .. } => {
                emit_top_level_var_init(c, var, undef_r, seen)?;
                hoist_top_level_vars(c, body, undef_r, seen)?;
            }
            RStmt::ForIn { var, is_decl, body, .. } => {
                if *is_decl {
                    emit_top_level_var_init(c, var, undef_r, seen)?;
                }
                hoist_top_level_vars(c, body, undef_r, seen)?;
            }
            RStmt::Switch { cases, .. } => {
                for cs in cases {
                    hoist_top_level_vars(c, &cs.body, undef_r, seen)?;
                }
            }
            RStmt::Try { try_b, catch_b, finally_b, .. } => {
                hoist_top_level_vars(c, try_b, undef_r, seen)?;
                hoist_top_level_vars(c, catch_b, undef_r, seen)?;
                hoist_top_level_vars(c, finally_b, undef_r, seen)?;
            }
            RStmt::Labeled { stmt: inner, .. } => {
                hoist_top_level_vars(c, std::slice::from_ref(inner.as_ref()), undef_r, seen)?;
            }
            RStmt::ExportDecl { stmt: Some(inner), .. } => {
                hoist_top_level_vars(c, std::slice::from_ref(inner.as_ref()), undef_r, seen)?;
            }
            _ => {}
        }
    }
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
            compile_var_decl(c, top_level, pat, *is_const, init)
        }
        RStmt::FuncDecl { name, params, body, is_async, is_generator } => {
            if top_level {
                let r = c.alloc_reg()?;
                let pid = c.compile_func_body(params, body, *is_async, *is_generator)?;
                c.set_proto_name(pid, name);
                c.emit(Inst::abx(RegOp::MakeClosure, r, pid as u16));
                emit_global_store(c, name, r, false)?;
                c.rewind_scratch();
                return Ok(0);
            }
            c.ensure_env_if_at_limit()?;
            let kind = if c.cur()?.scope_depth > 0 { LocalKind::BlockFunc } else { LocalKind::Var };
            let slot = c.alloc_local_slot_kind(name, false, kind)?;
            let pid = c.compile_func_body(params, body, *is_async, *is_generator)?;
            c.set_proto_name(pid, name);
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
            compile_class_decl(c, top_level, name, parent.as_ref(), fields, methods)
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
            let kind = ForIterKind::In { is_decl: *is_decl, is_const: *is_const };
            compile_for_iter(c, var, kind, obj, body)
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
                    loops.iter().rev().find(|lp| {
                        !lp.is_block && !lp.is_switch && lp.labels.iter().any(|l| l == lbl)
                    })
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

fn compile_var_decl(
    c: &mut Compiler<'_>,
    top_level: bool,
    pat: &Pattern,
    is_const: bool,
    init: &RExpr,
) -> Result<u8, JsTrap> {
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
                        c.alloc_local_slot_kind(name, false, LocalKind::Var)?
                    };
                    let val_r = compile_expr(c, init, None)?;
                    c.store_local_slot(&slot, val_r)?;
                    c.rewind_scratch();
                }
            } else if top_level {
                let val_r = compile_expr(c, init, None)?;
                emit_global_store(c, name, val_r, is_const)?;
                c.rewind_scratch();
            } else {
                let (slot, predeclared) = alloc_or_reuse_lexical_slot(c, name, is_const)?;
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
                    emit_global_store(c, name, tmp, is_const)?;
                } else {
                    let (slot, _) = alloc_or_reuse_lexical_slot(c, name, is_const)?;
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
            finish_destr_scope(c, top_level, locals_before, base_floor)?;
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
                    emit_global_store(c, alias, tmp, is_const)?;
                } else {
                    let (slot, _) = alloc_or_reuse_lexical_slot(c, alias, is_const)?;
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
            finish_destr_scope(c, top_level, locals_before, base_floor)?;
        }
    }
    Ok(0)
}

pub(crate) fn compile_block_body(
    c: &mut Compiler<'_>,
    stmts: &[RStmt],
    prev_locals: usize,
) -> Result<(), JsTrap> {
    predeclare_lexical_slots(c, stmts, prev_locals)?;
    hoist_block_func_slices(c, &[stmts])?;
    for s in stmts {
        compile_block_stmt(c, s, prev_locals)?;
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
            eval_str(
                "(function(){ for (var c=[],e=0;e<0;++e){} c.length = 0; return typeof c; })()"
            ),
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
                "(function(){ var f = function(){ return typeof Ma; }; var Ma; \
                 Ma = function(x){ return x + 10; }; return f(); })()"
            ),
            "function"
        );
        assert_eq!(
            eval_str(
                "(function(){ var f = function(){ return typeof Ma; }; \
                 if (true) { try { var Ma; Ma = function(){}; } catch (e) {} } return f(); })()"
            ),
            "function"
        );
        assert_eq!(
            eval_str(
                "(function(){ var f = function(){ return typeof inner_only; }; \
                 function g(){ var inner_only = 1; return inner_only; } g(); return f(); })()"
            ),
            "undefined"
        );
        assert_eq!(eval_int("(function(a){ var a; return a; })(42)"), 42);
        assert_eq!(
            eval_int(
                "(function(){ for (var i = 0; i < 3; i++) { var acc; acc = (acc || 0) + 1; } \
                 return acc; })()"
            ),
            3
        );
        assert_eq!(eval_int("(function(){ var x = 42; var x; return x; })()"), 42);

        let mut spilled_late_var = String::from(
            "(function(){ var f = function(){ return v196; }; "
        );
        for i in 0..196 {
            spilled_late_var.push_str(&format!("var v{i} = {i}; "));
        }
        spilled_late_var.push_str("if (true) { var v196 = 42; } return f(); })()");
        assert_eq!(eval_int(&spilled_late_var), 42);
    }

    #[test]
    fn hoisted_func_decl_closure_and_spilled_env_frame() {
        assert_eq!(
            eval_int(
                "(function(){ function a(){return b();} function b(){return 42;} return a(); })()"
            ),
            42
        );
        assert_eq!(
            eval_int(
                "(function(){ let s = 40; const r = a(); function a(){return b();} \
                 function b(){return s + 2;} return r; })()"
            ),
            42
        );
        assert_eq!(
            eval_int(
                "(function(){ function a(){return b();} var x = 42; \
                 function b(){return x;} return a(); })()"
            ),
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
        spilled_vars.push_str(
            "const r = a(); function a(){return b();} \
             function b(){return v195 - 153;} return r; })()"
        );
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
            var fExpr = function e(t) { \
                n.source = e; n.arg = t; n.thisOk = (this === n); return n; \
            };\n\
            var t = fExpr.call(n, e);\n\
            var n2 = {}, e2 = Math.random;\n\
            var t2 = function e2(t) { n2.source = e2; n2.arg = t; return n2; }(e2);\n\
            (n.source === fExpr) + '|' + (n.arg === outerFn) + '|' + (e === outerFn)\n\
              + '|' + (t === n) + '|' + n.thisOk + '|' + (typeof n2.source === 'function'\n\
              && n2.source !== e2 && typeof n2.arg() === 'number' && t2 === n2);\n\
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
            inst.sum + '|' + inst.argc + '|' + inst.isSelf + '|' + (inst.ref === C)\n\
              + '|' + (inst instanceof C);\n\
        ";
        assert_eq!(eval_str(ctor_args), "42|2|true|true|true");

        let shadow_and_nest = "\
            const pShadow = (function e(e){ return e; })(99);\n\
            const vShadow = (function e(){ var e = 88; return e; })();\n\
            const sloppyAssign = (function e(){ e = 12; return typeof e; })();\n\
            const nested = (function fact(k){ \
                return () => k <= 1 ? 1 : k * fact(k - 1)(); \
            })(5)();\n\
            const outerCheck = (function selfOnly(){ return typeof selfOnly; })();\n\
            [pShadow, vShadow, sloppyAssign, nested, outerCheck, typeof selfOnly].join('|');\n\
        ";
        assert_eq!(eval_str(shadow_and_nest), "99|88|function|120|function|undefined");
    }
}
