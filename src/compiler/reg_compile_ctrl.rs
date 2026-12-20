//! Loop compilation for ZeroJS/ZeroTS V2: while, do-while, for, ForLoopRange, and for..of.

use crate::reg_ast::{Pattern, RBinOp, RExpr, RStmt, RTarget, RUnOp, TplAst};
use crate::reg_bytecode::{Inst, RegOp};
use crate::reg_compile_ctx::{Compiler, FinallyCtx, LocalSlot, LocalVar, TryScopeCtx};
use crate::reg_compile_expr::compile_expr;
use crate::reg_compiler::ctrl_try::emit_finally_postlude;
use crate::reg_compiler::{compile_block_scoped, compile_stmt, emit_global_store, strip_var_pat};
use crate::zero_js_ast::JsTrap;

fn any_in_expr(
    root: &RExpr,
    on_expr: &mut impl FnMut(&RExpr) -> bool,
    on_stmt: &mut impl FnMut(&RStmt) -> bool,
) -> bool {
    let mut work = vec![root];
    while let Some(e) = work.pop() {
        if on_expr(e) {
            return true;
        }
        match e {
            RExpr::Spread(x) | RExpr::Await(x) | RExpr::Unary { expr: x, .. }
            | RExpr::DynamicImport(x) => work.push(x),
            RExpr::Yield { expr: Some(x), .. } => work.push(x),
            RExpr::Array(xs) | RExpr::Seq(xs) | RExpr::SuperCall(xs) => work.extend(xs.iter()),
            RExpr::Block { stmts, value } => {
                if any_in_stmts(stmts, on_expr, on_stmt) {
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
            RExpr::Prop { obj, .. } | RExpr::PrivateIn { obj, .. } => work.push(obj),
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
        RTarget::Var(_) | RTarget::SuperProp { .. } => {}
        RTarget::Prop { obj, .. } => work.push(obj),
        RTarget::Index { obj, idx } => { work.push(obj); work.push(idx); }
    }
}

fn any_in_stmts(
    root: &[RStmt],
    on_expr: &mut impl FnMut(&RExpr) -> bool,
    on_stmt: &mut impl FnMut(&RStmt) -> bool,
) -> bool {
    let mut work: Vec<&[RStmt]> = vec![root];
    while let Some(stmts) = work.pop() {
        for s in stmts {
            if on_stmt(s) {
                return true;
            }
            match s {
                RStmt::VarDecl { init, .. } | RStmt::Throw(init) | RStmt::Expr(init) => {
                    if any_in_expr(init, on_expr, on_stmt) { return true; }
                }
                RStmt::Return(Some(e)) => if any_in_expr(e, on_expr, on_stmt) { return true; },
                RStmt::If { cond, then_b, else_b } => {
                    if any_in_expr(cond, on_expr, on_stmt) { return true; }
                    work.push(then_b);
                    work.push(else_b);
                }
                RStmt::While { cond, body } | RStmt::DoWhile { body, cond } => {
                    if any_in_expr(cond, on_expr, on_stmt) { return true; }
                    work.push(body);
                }
                RStmt::For { init, cond, step, body } => {
                    if let Some(ce) = cond { if any_in_expr(ce, on_expr, on_stmt) { return true; } }
                    if let Some(se) = step { if any_in_expr(se, on_expr, on_stmt) { return true; } }
                    if let Some(is) = init { work.push(std::slice::from_ref(is.as_ref())); }
                    work.push(body);
                }
                RStmt::ForOf { iter: e, body, .. } | RStmt::ForIn { obj: e, body, .. } => {
                    if any_in_expr(e, on_expr, on_stmt) { return true; }
                    work.push(body);
                }
                RStmt::Switch { disc, cases } => {
                    if any_in_expr(disc, on_expr, on_stmt) { return true; }
                    for cs in cases {
                        if let Some(t) = &cs.test { if any_in_expr(t, on_expr, on_stmt) { return true; } }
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
                        if any_in_expr(e, on_expr, on_stmt) { return true; }
                    }
                    if let Some(inner) = stmt {
                        work.push(std::slice::from_ref(inner.as_ref()));
                    }
                }
                RStmt::FuncDecl { .. }
                | RStmt::ClassDecl { .. }
                | RStmt::ImportDecl { .. }
                | RStmt::Return(None)
                | RStmt::Break(_)
                | RStmt::Continue(_) => {}
            }
        }
    }
    false
}

pub(crate) fn body_may_capture(root: &[RStmt]) -> bool {
    any_in_stmts(
        root,
        &mut |e| matches!(e, RExpr::Func { .. }),
        &mut |s| matches!(s, RStmt::FuncDecl { .. } | RStmt::ClassDecl { .. }),
    )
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

fn is_finite_num_lit(e: &RExpr) -> bool {
    match e {
        RExpr::Num(n) => n.is_finite(),
        RExpr::Unary { op: RUnOp::Neg, expr } => {
            matches!(expr.as_ref(), RExpr::Num(n) if n.is_finite())
        }
        _ => false,
    }
}

fn find_local_var<'a>(c: &'a Compiler<'_>, func_idx: usize, name: &str) -> Option<&'a LocalVar> {
    let fb = c.stack.get(func_idx)?;
    let idx = if !fb.local_head.is_empty() {
        fb.local_head.get(name).copied()
    } else {
        fb.locals.iter().rposition(|l| l.name == name)
    }?;
    fb.locals.get(idx)
}

fn body_mutates_or_escapes_var(body: &[RStmt], target: &str, reject_side_effects: bool) -> bool {
    any_in_stmts(
        body,
        &mut |e| match e {
            RExpr::Func { .. } => true,
            RExpr::Ident(id) if id == "eval" => true,
            RExpr::Assign { target: t, .. }
            | RExpr::Compound { target: t, .. }
            | RExpr::Update { target: t, .. } => {
                matches!(t, RTarget::Var(v) if v == target)
                    || (reject_side_effects && !matches!(t, RTarget::Var(_)))
            }
            RExpr::Call { .. }
            | RExpr::New { .. }
            | RExpr::SuperCall(_)
            | RExpr::SuperMethod { .. }
            | RExpr::DynamicImport(_)
            | RExpr::Await(_)
            | RExpr::Yield { .. }
            | RExpr::Prop { .. }
            | RExpr::Index { .. }
            | RExpr::PrivateIn { .. }
            | RExpr::Template(_)
            | RExpr::Spread(_) => reject_side_effects,
            _ => false,
        },
        &mut |s| match s {
            RStmt::FuncDecl { .. } | RStmt::ClassDecl { .. } => true,
            RStmt::VarDecl { pat, .. } => match pat {
                Pattern::Ident(raw) => {
                    let (n, is_v, has_init) = strip_var_pat(raw);
                    is_v && has_init && n == target
                }
                Pattern::Array(names) => names.iter().any(|raw| {
                    let (n, is_v, _) = strip_var_pat(raw);
                    is_v && n == target
                }),
                Pattern::Object(pairs) => pairs.iter().any(|(_, raw)| {
                    let (n, is_v, _) = strip_var_pat(raw);
                    is_v && n == target
                }),
            },
            RStmt::ForIn { var, is_decl, .. } => {
                let (n, is_v, _) = strip_var_pat(var);
                (!is_decl || is_v) && n == target
            }
            RStmt::ForOf { var, .. } => {
                let (n, is_v, _) = strip_var_pat(var);
                is_v && n == target
            }
            _ => false,
        },
    )
}

fn is_provably_loop_invariant_bound(
    c: &Compiler<'_>,
    fi: usize,
    loop_var: &str,
    right: &RExpr,
    body: &[RStmt],
) -> bool {
    match right {
        RExpr::Num(_) => true,
        RExpr::Unary { op: RUnOp::Neg, expr } => matches!(expr.as_ref(), RExpr::Num(_)),
        RExpr::Ident(name) => {
            if name == loop_var {
                return false;
            }
            let Some(loc) = find_local_var(c, fi, name) else {
                return false;
            };
            if !matches!(loc.slot, LocalSlot::Reg(_)) {
                return false;
            }
            if !loc.is_const && loc.captured {
                return false;
            }
            !body_mutates_or_escapes_var(body, name, !loc.is_const)
        }
        _ => false,
    }
}

fn try_compile_for_range(
    c: &mut Compiler<'_>,
    init: Option<&RStmt>,
    cond: Option<&RExpr>,
    step: Option<&RExpr>,
    body: &[RStmt],
) -> Result<bool, JsTrap> {
    let Some(RStmt::VarDecl { pat: Pattern::Ident(raw_var), is_const, init: init_expr }) = init else {
        return Ok(false);
    };
    if *is_const || !is_finite_num_lit(init_expr) {
        return Ok(false);
    }
    let (var, is_var, _) = strip_var_pat(raw_var);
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
    let Some(i_loc) = find_local_var(c, fi, var) else { return Ok(false); };
    let LocalSlot::Reg(i_reg) = i_loc.slot else { return Ok(false); };
    if i_loc.captured || body_mutates_or_escapes_var(body, var, is_var) {
        return Ok(false);
    }
    if !is_provably_loop_invariant_bound(c, fi, var, right, body) {
        return Ok(false);
    }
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
    let is_lexical_in = matches!(kind, ForIterKind::In { is_decl: true, .. });
    let prev_locals = c.cur()?.locals.len();
    let prev_floor = c.cur()?.reg_floor;
    if is_of || is_lexical_in {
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
    let of_guard = if is_of {
        let done_slot = c.alloc_pinned_temp()?;
        let kind_slot = c.alloc_pinned_temp()?;
        let val_slot = c.alloc_pinned_temp()?;
        let z0 = c.alloc_reg()?;
        c.emit(Inst::asbx(RegOp::LoadInt, z0, 0));
        c.store_local_slot(&done_slot, z0)?;
        c.store_local_slot(&kind_slot, z0)?;
        let u0 = c.alloc_reg()?;
        c.emit(Inst::abc(RegOp::LoadSpec, u0, 0, 0));
        c.store_local_slot(&val_slot, u0)?;
        c.rewind_scratch();
        let j_push = c.emit_jump(RegOp::TryPush, 0)?;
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
        Some((done_slot, kind_slot, val_slot, j_push))
    } else {
        None
    };
    let close_ups = (is_of || is_lexical_in) && body_may_capture(body);
    let local_slot = match kind {
        ForIterKind::Of => Some(c.alloc_loop_local_slot(var, false, close_ups)?),
        ForIterKind::In { is_decl, is_const } if is_decl && !c.is_top_level() => {
            Some(c.alloc_loop_local_slot(var, is_const, close_ups)?)
        }
        ForIterKind::In { .. } => None,
    };
    let loop_start = c.cur()?.ops.len();
    c.push_loop_ctx()?;
    let cmp_r = if let Some(ref ls) = len_slot {
        let idx_cmp_r = c.load_local_slot(&idx_slot, None)?;
        let len_cmp_r = c.load_local_slot(ls, None)?;
        let r = c.alloc_reg()?;
        c.emit(Inst::abc(RegOp::Lt, r, idx_cmp_r, len_cmp_r));
        r
    } else {
        if let Some((ref done_slot, _, _, _)) = of_guard {
            let one_r = c.alloc_reg()?;
            c.emit(Inst::asbx(RegOp::LoadInt, one_r, 1));
            c.store_local_slot(done_slot, one_r)?;
            c.rewind_scratch();
        }
        let iter_cmp_r = c.load_local_slot(&iter_slot, None)?;
        let idx_cmp_r = c.load_local_slot(&idx_slot, None)?;
        let r = c.alloc_reg()?;
        c.emit(Inst::abc(RegOp::IterStep, r, iter_cmp_r, idx_cmp_r));
        r
    };
    let j_exit = c.emit_jump(RegOp::JumpIfFalse, cmp_r)?;
    if let Some((ref done_slot, _, _, _)) = of_guard {
        let zero_r = c.alloc_reg()?;
        c.emit(Inst::asbx(RegOp::LoadInt, zero_r, 0));
        c.store_local_slot(done_slot, zero_r)?;
    }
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
    if close_ups {
        c.emit(Inst::abc(RegOp::CloseUpval, prev_floor, 0, 0));
    }
    if let Some((done_slot, kind_slot, val_slot, j_push)) = of_guard {
        let fin_ctx = c
            .cur()?
            .try_scopes
            .pop()
            .and_then(|s| s.finally_ctx)
            .ok_or_else(|| JsTrap::RuntimeError("missing for..of finally ctx".to_string()))?;
        c.emit(Inst::abc(RegOp::TryPop, 0, 0, 0));
        let j_try_ok = c.emit_jump(RegOp::Jump, 0)?;
        c.patch_jump(j_push)?;
        crate::reg_compiler::ctrl_try::emit_finally_entry_load(c, &val_slot, &kind_slot)?;
        c.patch_jump(j_try_ok)?;
        for j in &fin_ctx.to_finally_jumps {
            c.patch_jump(*j)?;
        }
        let done_r = c.load_local_slot(&done_slot, None)?;
        let j_skip_close = c.emit_jump(RegOp::JumpIfTrue, done_r)?;
        let iter_r = c.load_local_slot(&iter_slot, None)?;
        let kind_r = c.load_local_slot(&kind_slot, None)?;
        c.emit(Inst::abc(RegOp::IterClose, iter_r, kind_r, 0));
        c.patch_jump(j_skip_close)?;
        c.rewind_scratch();
        emit_finally_postlude(c, fin_ctx)?;
    }
    if is_of || is_lexical_in {
        c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_sub(1);
    }
    c.release_scope(prev_locals, prev_floor)?;
    Ok(0)
}
