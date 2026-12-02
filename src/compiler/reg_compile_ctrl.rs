//! Loop compilation for ZeroJS/ZeroTS V2: while, do-while, for, ForLoopRange, and for..of.

use crate::reg_ast::{Pattern, RBinOp, RExpr, RStmt, RTarget, TplAst};
use crate::reg_bytecode::{Inst, RegOp};
use crate::reg_compile_ctx::{Compiler, LocalSlot};
use crate::reg_compile_expr::compile_expr;
use crate::reg_compiler::{compile_block_scoped, compile_stmt, emit_global_store, strip_var_pat};
use crate::zero_js_ast::JsTrap;

pub(crate) fn expr_may_capture(root: &RExpr) -> bool {
    let mut work = vec![root];
    while let Some(e) = work.pop() {
        match e {
            RExpr::Func { .. } => return true,
            RExpr::Spread(x) | RExpr::Await(x) | RExpr::Unary { expr: x, .. }
            | RExpr::DynamicImport(x) => work.push(x),
            RExpr::Yield { expr: Some(x), .. } => work.push(x),
            RExpr::Array(xs) | RExpr::Seq(xs) | RExpr::SuperCall(xs) => work.extend(xs.iter()),
            RExpr::Block { stmts, value } => {
                if body_may_capture(stmts) {
                    return true;
                }
                work.push(value);
            }
            RExpr::Object(entries) => work.extend(entries.iter().map(|(_, v)| v)),
            RExpr::Template(parts) => {
                for p in parts {
                    if let TplAst::Expr(ex) = p { work.push(ex); }
                }
            }
            RExpr::Binary { left, right, .. } => { work.push(left); work.push(right); }
            RExpr::Ternary { cond, then_e, else_e } => {
                work.push(cond); work.push(then_e); work.push(else_e);
            }
            RExpr::Assign { target, value } | RExpr::Compound { target, value, .. } => {
                push_target_exprs(target, &mut work);
                work.push(value);
            }
            RExpr::Update { target, .. } => push_target_exprs(target, &mut work),
            RExpr::Prop { obj, .. } => work.push(obj),
            RExpr::Index { obj, idx, .. } => { work.push(obj); work.push(idx); }
            RExpr::Call { callee, args, .. } | RExpr::New { callee, args } => {
                work.push(callee);
                work.extend(args.iter());
            }
            RExpr::SuperMethod { args, .. } => work.extend(args.iter()),
            _ => {}
        }
    }
    false
}

fn push_target_exprs<'a>(t: &'a RTarget, work: &mut Vec<&'a RExpr>) {
    match t {
        RTarget::Var(_) => {}
        RTarget::Prop { obj, .. } => work.push(obj),
        RTarget::Index { obj, idx } => { work.push(obj); work.push(idx); }
    }
}

pub(crate) fn body_may_capture(root: &[RStmt]) -> bool {
    let mut work: Vec<&[RStmt]> = vec![root];
    while let Some(stmts) = work.pop() {
        for s in stmts {
            match s {
                RStmt::FuncDecl { .. } | RStmt::ClassDecl { .. } => return true,
                RStmt::VarDecl { init, .. } | RStmt::Throw(init) | RStmt::Expr(init) => {
                    if expr_may_capture(init) { return true; }
                }
                RStmt::Return(Some(e)) => if expr_may_capture(e) { return true; },
                RStmt::If { cond, then_b, else_b } => {
                    if expr_may_capture(cond) { return true; }
                    work.push(then_b);
                    work.push(else_b);
                }
                RStmt::While { cond, body } | RStmt::DoWhile { body, cond } => {
                    if expr_may_capture(cond) { return true; }
                    work.push(body);
                }
                RStmt::For { init, cond, step, body } => {
                    if let Some(ce) = cond { if expr_may_capture(ce) { return true; } }
                    if let Some(se) = step { if expr_may_capture(se) { return true; } }
                    if let Some(is) = init { work.push(std::slice::from_ref(is.as_ref())); }
                    work.push(body);
                }
                RStmt::ForOf { iter: e, body, .. } | RStmt::ForIn { obj: e, body, .. } => {
                    if expr_may_capture(e) { return true; }
                    work.push(body);
                }
                RStmt::Switch { disc, cases } => {
                    if expr_may_capture(disc) { return true; }
                    for cs in cases {
                        if let Some(t) = &cs.test { if expr_may_capture(t) { return true; } }
                        work.push(&cs.body);
                    }
                }
                RStmt::Try { try_b, catch_b, finally_b, .. } => {
                    work.push(try_b); work.push(catch_b); work.push(finally_b);
                }
                RStmt::Labeled { stmt, .. } => work.push(std::slice::from_ref(stmt.as_ref())),
                RStmt::Block(inner) | RStmt::Seq(inner) => work.push(inner),
                RStmt::ExportDecl { stmt, default_expr, .. } => {
                    if let Some(e) = default_expr {
                        if expr_may_capture(e) { return true; }
                    }
                    if let Some(inner) = stmt {
                        work.push(std::slice::from_ref(inner.as_ref()));
                    }
                }
                RStmt::ImportDecl { .. }
                | RStmt::Return(None)
                | RStmt::Break(_)
                | RStmt::Continue(_) => {}
            }
        }
    }
    false
}

pub(crate) fn compile_cond_loop(
    c: &mut Compiler<'_>,
    cond: &RExpr,
    body: &[RStmt],
    is_do_while: bool,
) -> Result<u8, JsTrap> {
    let prev_floor = c.cur()?.reg_floor;
    let close_ups = body_may_capture(body);
    let start = c.cur()?.ops.len();
    if !is_do_while && close_ups {
        c.emit(Inst::abc(RegOp::CloseUpval, prev_floor, 0, 0));
    }
    c.push_loop_ctx()?;
    let j_exit = if !is_do_while {
        let cr = compile_expr(c, cond, None)?;
        let j = c.emit_jump(RegOp::JumpIfFalse, cr)?;
        c.rewind_scratch();
        Some(j)
    } else {
        None
    };
    compile_block_scoped(c, body)?;
    let cont_pos = if is_do_while {
        let pos = c.cur()?.ops.len();
        if close_ups {
            c.emit(Inst::abc(RegOp::CloseUpval, prev_floor, 0, 0));
        }
        let cr = compile_expr(c, cond, None)?;
        let j_back = c.emit_jump(RegOp::JumpIfTrue, cr)?;
        c.patch_jump_to(j_back, start)?;
        c.rewind_scratch();
        pos
    } else {
        let j_back = c.emit_jump(RegOp::Jump, 0)?;
        c.patch_jump_to(j_back, start)?;
        start
    };
    if let Some(je) = j_exit {
        c.patch_jump(je)?;
    }
    let lp = c.cur()?.loops.pop().unwrap_or_default();
    for cont in lp.continues { c.patch_jump_to(cont, cont_pos)?; }
    for brk in lp.breaks { c.patch_jump(brk)?; }
    if close_ups {
        c.emit(Inst::abc(RegOp::CloseUpval, prev_floor, 0, 0));
    }
    Ok(0)
}

pub(crate) fn compile_for(
    c: &mut Compiler<'_>,
    init: Option<&RStmt>,
    cond: Option<&RExpr>,
    step: Option<&RExpr>,
    body: &[RStmt],
) -> Result<u8, JsTrap> {
    let prev_locals = c.cur()?.locals.len();
    let prev_floor = c.cur()?.reg_floor;
    c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_add(1);
    if let Some(i_stmt) = init {
        crate::reg_compiler::predeclare_lexical_slots(c, std::slice::from_ref(i_stmt), prev_locals)?;
        let _ = compile_stmt(c, i_stmt)?;
        c.rewind_scratch();
    }
    let has_let_init = matches!(
        init,
        Some(RStmt::VarDecl { pat: Pattern::Ident(raw), .. }) if !strip_var_pat(raw).1
    ) || matches!(
        init,
        Some(RStmt::Seq(ds)) if ds.iter().any(|d| matches!(d, RStmt::VarDecl { pat: Pattern::Ident(raw), .. } if !strip_var_pat(raw).1))
    );
    let close_ups = body_may_capture(body);
    let close_let_upvals = has_let_init && close_ups;
    if !close_let_upvals && !close_ups && try_compile_for_range(c, init, cond, step, body)? {
        c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_sub(1);
        c.release_scope(prev_locals, prev_floor)?;
        return Ok(0);
    }
    let loop_start = c.cur()?.ops.len();
    c.push_loop_ctx()?;
    let j_exit = if let Some(ce) = cond {
        let cr = compile_expr(c, ce, None)?;
        let j = c.emit_jump(RegOp::JumpIfFalse, cr)?;
        c.rewind_scratch();
        Some(j)
    } else { None };
    compile_block_scoped(c, body)?;
    let step_pos = c.cur()?.ops.len();
    if close_ups {
        c.emit(Inst::abc(RegOp::CloseUpval, prev_floor, 0, 0));
    }
    if let Some(se) = step {
        let _ = compile_expr(c, se, None)?;
        c.rewind_scratch();
    }
    let j_back = c.emit_jump(RegOp::Jump, 0)?;
    c.patch_jump_to(j_back, loop_start)?;
    if let Some(je) = j_exit { c.patch_jump(je)?; }
    let lp = c.cur()?.loops.pop().unwrap_or_default();
    for cont in lp.continues { c.patch_jump_to(cont, step_pos)?; }
    for brk in lp.breaks { c.patch_jump(brk)?; }
    if close_ups {
        c.emit(Inst::abc(RegOp::CloseUpval, prev_floor, 0, 0));
    }
    c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_sub(1);
    c.release_scope(prev_locals, prev_floor)?;
    Ok(0)
}

fn try_compile_for_range(
    c: &mut Compiler<'_>,
    init: Option<&RStmt>,
    cond: Option<&RExpr>,
    step: Option<&RExpr>,
    body: &[RStmt],
) -> Result<bool, JsTrap> {
    let Some(RStmt::VarDecl { pat: Pattern::Ident(raw_var), .. }) = init else { return Ok(false); };
    let (var, _, _) = strip_var_pat(raw_var);
    let Some(RExpr::Binary { op: RBinOp::Lt, left, right }) = cond else { return Ok(false); };
    let RExpr::Ident(lhs) = left.as_ref() else { return Ok(false); };
    if lhs != var { return Ok(false); }
    let is_unit_inc = matches!(
        step,
        Some(RExpr::Update { target: RTarget::Var(v), is_inc: true, .. }) if v == var
    ) || matches!(
        step,
        Some(RExpr::Compound { target: RTarget::Var(v), op: RBinOp::Add, value })
            if v == var && matches!(value.as_ref(), RExpr::Num(n) if (*n - 1.0).abs() == 0.0)
    );
    if !is_unit_inc { return Ok(false); }
    let fi = c.stack.len().saturating_sub(1);
    if c.cur()?.reg_floor >= 192 {
        return Ok(false);
    }
    let Some((LocalSlot::Reg(i_reg), _)) = c.resolve_local_slot(fi, var) else { return Ok(false); };
    let lim_raw = compile_expr(c, right, None)?;
    let lim_r = c.pin_reg(lim_raw)?;
    let cmp_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::Lt, cmp_r, i_reg, lim_r));
    let j_skip = c.emit_jump(RegOp::JumpIfFalse, cmp_r)?;
    c.rewind_scratch();
    let body_start = c.cur()?.ops.len();
    c.push_loop_ctx()?;
    compile_block_scoped(c, body)?;
    let step_pos = c.cur()?.ops.len();
    let back_u8 = step_pos.saturating_sub(body_start);
    if back_u8 <= 250 {
        c.emit(Inst::abc(RegOp::ForLoopRange, i_reg, lim_r, back_u8 as u8));
    } else {
        let one = c.alloc_reg()?;
        c.emit(Inst::asbx(RegOp::LoadInt, one, 1));
        c.emit(Inst::abc(RegOp::AddInt, i_reg, i_reg, one));
        let cmp2 = c.alloc_reg()?;
        c.emit(Inst::abc(RegOp::Lt, cmp2, i_reg, lim_r));
        let j_back = c.emit_jump(RegOp::JumpIfTrue, cmp2)?;
        c.patch_jump_to(j_back, body_start)?;
        c.rewind_scratch();
    }
    c.patch_jump(j_skip)?;
    let lp = c.cur()?.loops.pop().unwrap_or_default();
    for cont in lp.continues { c.patch_jump_to(cont, step_pos)?; }
    for brk in lp.breaks { c.patch_jump(brk)?; }
    Ok(true)
}

#[derive(Clone, Copy)]
pub(crate) enum ForIterKind {
    Of,
    In { is_decl: bool, is_const: bool },
}

pub(crate) fn compile_for_iter(
    c: &mut Compiler<'_>,
    var: &str,
    kind: ForIterKind,
    iter_or_obj: &RExpr,
    body: &[RStmt],
) -> Result<u8, JsTrap> {
    let is_of = matches!(kind, ForIterKind::Of);
    let prev_locals = c.cur()?.locals.len();
    let prev_floor = c.cur()?.reg_floor;
    if is_of {
        c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_add(1);
    }
    c.ensure_env_if_at_limit()?;
    let src_raw = compile_expr(c, iter_or_obj, None)?;
    let (iter_slot, len_slot) = if is_of {
        let iter_slot = c.alloc_pinned_temp()?;
        let iter_init_tmp = c.alloc_reg()?;
        c.emit(Inst::abc(RegOp::IterInit, iter_init_tmp, src_raw, 0));
        c.store_local_slot(&iter_slot, iter_init_tmp)?;
        c.rewind_scratch();
        (iter_slot, None)
    } else {
        let keys_tmp = c.alloc_reg()?;
        c.emit(Inst::abc(RegOp::ObjKeys, keys_tmp, src_raw, 0));
        let keys_slot = c.pin_temp(keys_tmp)?;
        c.rewind_scratch();
        let len_s = c.alloc_pinned_temp()?;
        let keys_init_r = c.load_local_slot(&keys_slot, None)?;
        let len_tmp = c.alloc_reg()?;
        c.emit(Inst::abc(RegOp::IterLen, len_tmp, keys_init_r, 0));
        c.store_local_slot(&len_s, len_tmp)?;
        c.rewind_scratch();
        (keys_slot, Some(len_s))
    };
    let idx_slot = c.alloc_pinned_temp()?;
    let zero_tmp = c.alloc_reg()?;
    c.emit(Inst::asbx(RegOp::LoadInt, zero_tmp, 0));
    c.store_local_slot(&idx_slot, zero_tmp)?;
    c.rewind_scratch();
    let local_slot = match kind {
        ForIterKind::Of => Some(c.alloc_local_slot(var, false)?),
        ForIterKind::In { is_decl, is_const } if is_decl && !c.is_top_level() => {
            Some(c.alloc_local_slot(var, is_const)?)
        }
        ForIterKind::In { .. } => None,
    };
    let close_ups = is_of && body_may_capture(body);
    let loop_start = c.cur()?.ops.len();
    c.push_loop_ctx()?;
    let cmp_r = if let Some(ref ls) = len_slot {
        let idx_cmp_r = c.load_local_slot(&idx_slot, None)?;
        let len_cmp_r = c.load_local_slot(ls, None)?;
        let r = c.alloc_reg()?;
        c.emit(Inst::abc(RegOp::Lt, r, idx_cmp_r, len_cmp_r));
        r
    } else {
        let iter_cmp_r = c.load_local_slot(&iter_slot, None)?;
        let idx_cmp_r = c.load_local_slot(&idx_slot, None)?;
        let r = c.alloc_reg()?;
        c.emit(Inst::abc(RegOp::IterStep, r, iter_cmp_r, idx_cmp_r));
        r
    };
    let j_exit = c.emit_jump(RegOp::JumpIfFalse, cmp_r)?;
    c.rewind_scratch();
    match (kind, local_slot.as_ref()) {
        (ForIterKind::Of, Some(slot)) => {
            let dst = match slot {
                LocalSlot::Reg(r) => *r,
                LocalSlot::Env(_) => c.alloc_reg()?,
            };
            c.emit(Inst::abc(RegOp::IterVal, dst, 0, 0));
            if matches!(slot, LocalSlot::Env(_)) {
                c.store_local_slot(slot, dst)?;
            }
        }
        (ForIterKind::In { is_decl, is_const }, maybe_slot) => {
            let keys_body_r = c.load_local_slot(&iter_slot, None)?;
            let idx_body_r = c.load_local_slot(&idx_slot, None)?;
            if let Some(slot) = maybe_slot {
                let dst = match slot {
                    LocalSlot::Reg(r) => *r,
                    LocalSlot::Env(_) => c.alloc_reg()?,
                };
                c.emit(Inst::abc(RegOp::GetIndex, dst, keys_body_r, idx_body_r));
                if matches!(slot, LocalSlot::Env(_)) {
                    c.store_local_slot(slot, dst)?;
                }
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
            }
        }
        (ForIterKind::Of, None) => {}
    }
    c.rewind_scratch();
    compile_block_scoped(c, body)?;
    let step_pos = c.cur()?.ops.len();
    if close_ups {
        c.emit(Inst::abc(RegOp::CloseUpval, prev_floor, 0, 0));
    }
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
    c.patch_jump_to(j_back, loop_start)?;
    c.patch_jump(j_exit)?;
    let lp = c.cur()?.loops.pop().unwrap_or_default();
    for cont in lp.continues { c.patch_jump_to(cont, step_pos)?; }
    for brk in lp.breaks { c.patch_jump(brk)?; }
    if is_of {
        c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_sub(1);
    }
    c.release_scope(prev_locals, prev_floor)?;
    Ok(0)
}
