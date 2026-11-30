//! Loop compilation for ZeroJS/ZeroTS V2: while, do-while, for, ForLoopRange, and for..of.

use crate::reg_ast::{Pattern, RBinOp, RExpr, RStmt, RTarget};
use crate::reg_bytecode::{Inst, RegOp};
use crate::reg_compile_ctx::{Compiler, LocalSlot, LoopCtx};
use crate::reg_compile_expr::compile_expr;
use crate::reg_compiler::{compile_block_scoped, compile_stmt, strip_var_pat};
use crate::zero_js_ast::JsTrap;

pub(crate) fn compile_while(
    c: &mut Compiler<'_>,
    cond: &RExpr,
    body: &[RStmt],
    _saved_reg: u8,
) -> Result<u8, JsTrap> {
    let start = c.cur()?.ops.len();
    c.cur()?.loops.push(LoopCtx::default());
    let cr = compile_expr(c, cond, None)?;
    let j_exit = c.emit_jump(RegOp::JumpIfFalse, cr)?;
    c.rewind_scratch();
    compile_block_scoped(c, body)?;
    let lp = c.cur()?.loops.pop().unwrap_or_default();
    for cont in lp.continues { c.patch_jump_to(cont, start)?; }
    let j_back = c.emit_jump(RegOp::Jump, 0)?;
    c.patch_jump_to(j_back, start)?;
    c.patch_jump(j_exit)?;
    for brk in lp.breaks { c.patch_jump(brk)?; }
    Ok(0)
}

pub(crate) fn compile_do_while(
    c: &mut Compiler<'_>,
    body: &[RStmt],
    cond: &RExpr,
    _saved_reg: u8,
) -> Result<u8, JsTrap> {
    let start = c.cur()?.ops.len();
    c.cur()?.loops.push(LoopCtx::default());
    compile_block_scoped(c, body)?;
    let cond_pos = c.cur()?.ops.len();
    let cr = compile_expr(c, cond, None)?;
    let j_back = c.emit_jump(RegOp::JumpIfTrue, cr)?;
    c.patch_jump_to(j_back, start)?;
    c.rewind_scratch();
    let lp = c.cur()?.loops.pop().unwrap_or_default();
    for cont in lp.continues { c.patch_jump_to(cont, cond_pos)?; }
    for brk in lp.breaks { c.patch_jump(brk)?; }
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
        let _ = compile_stmt(c, i_stmt)?;
        c.rewind_scratch();
    }
    if try_compile_for_range(c, init, cond, step, body)? {
        c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_sub(1);
        c.release_scope(prev_locals, prev_floor)?;
        return Ok(0);
    }
    let loop_start = c.cur()?.ops.len();
    c.cur()?.loops.push(LoopCtx::default());
    let j_exit = if let Some(ce) = cond {
        let cr = compile_expr(c, ce, None)?;
        let j = c.emit_jump(RegOp::JumpIfFalse, cr)?;
        c.rewind_scratch();
        Some(j)
    } else { None };
    compile_block_scoped(c, body)?;
    let step_pos = c.cur()?.ops.len();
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
    let Some((LocalSlot::Reg(i_reg), _)) = c.resolve_local_slot(fi, var) else { return Ok(false); };
    let lim_raw = compile_expr(c, right, None)?;
    let lim_r = c.pin_reg(lim_raw)?;
    let cmp_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::Lt, cmp_r, i_reg, lim_r));
    let j_skip = c.emit_jump(RegOp::JumpIfFalse, cmp_r)?;
    c.rewind_scratch();
    let body_start = c.cur()?.ops.len();
    c.cur()?.loops.push(LoopCtx::default());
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

pub(crate) fn compile_for_of(
    c: &mut Compiler<'_>,
    var: &str,
    iter: &RExpr,
    body: &[RStmt],
) -> Result<u8, JsTrap> {
    let prev_locals = c.cur()?.locals.len();
    let prev_floor = c.cur()?.reg_floor;
    c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_add(1);
    c.ensure_env_if_at_limit()?;
    let arr_raw = compile_expr(c, iter, None)?;
    let arr_r = c.pin_reg(arr_raw)?;
    let len_r = c.alloc_pinned_reg()?;
    c.emit(Inst::abc(RegOp::IterLen, len_r, arr_r, 0));
    let idx_r = c.alloc_pinned_reg()?;
    c.emit(Inst::asbx(RegOp::LoadInt, idx_r, 0));
    let elem_slot = c.alloc_local_slot(var, false)?;
    let loop_start = c.cur()?.ops.len();
    c.cur()?.loops.push(LoopCtx::default());
    let cmp_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::Lt, cmp_r, idx_r, len_r));
    let j_exit = c.emit_jump(RegOp::JumpIfFalse, cmp_r)?;
    c.rewind_scratch();
    match &elem_slot {
        LocalSlot::Reg(elem_r) => {
            c.emit(Inst::abc(RegOp::GetIndex, *elem_r, arr_r, idx_r));
        }
        LocalSlot::Env(_) => {
            let tmp = c.alloc_reg()?;
            c.emit(Inst::abc(RegOp::GetIndex, tmp, arr_r, idx_r));
            c.store_local_slot(&elem_slot, tmp)?;
            c.rewind_scratch();
        }
    }
    compile_block_scoped(c, body)?;
    let step_pos = c.cur()?.ops.len();
    let one = c.alloc_reg()?;
    c.emit(Inst::asbx(RegOp::LoadInt, one, 1));
    c.emit(Inst::abc(RegOp::AddInt, idx_r, idx_r, one));
    c.rewind_scratch();
    let j_back = c.emit_jump(RegOp::Jump, 0)?;
    c.patch_jump_to(j_back, loop_start)?;
    c.patch_jump(j_exit)?;
    let lp = c.cur()?.loops.pop().unwrap_or_default();
    for cont in lp.continues { c.patch_jump_to(cont, step_pos)?; }
    for brk in lp.breaks { c.patch_jump(brk)?; }
    c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_sub(1);
    c.release_scope(prev_locals, prev_floor)?;
    Ok(0)
}
