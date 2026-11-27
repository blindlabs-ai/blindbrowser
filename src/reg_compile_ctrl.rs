//! Loop compilation for ZeroJS/ZeroTS V2: while, do-while, for, ForLoopRange, and for..of.

use crate::reg_ast::{Pattern, RBinOp, RExpr, RStmt, RTarget};
use crate::reg_bytecode::{Inst, RegOp};
use crate::reg_compile_ctx::{Compiler, LoopCtx};
use crate::reg_compile_expr::compile_expr;
use crate::reg_compiler::{compile_block_scoped, compile_stmt};
use crate::zero_js_ast::JsTrap;

pub(crate) fn compile_while(
    c: &mut Compiler<'_>,
    cond: &RExpr,
    body: &[RStmt],
    saved_reg: u8,
) -> Result<u8, JsTrap> {
    let start = c.cur()?.ops.len();
    c.cur()?.loops.push(LoopCtx::default());
    let cr = compile_expr(c, cond, None)?;
    let j_exit = c.emit_jump(RegOp::JumpIfFalse, cr)?;
    c.cur()?.next_reg = saved_reg;
    compile_block_scoped(c, body)?;
    let lp = c.cur()?.loops.pop().unwrap_or_default();
    for cont in lp.continues { c.patch_jump_to(cont, start)?; }
    let back = (start as i32) - (c.cur()?.ops.len() as i32) - 1;
    c.emit(Inst::asbx(RegOp::Jump, 0, back as i16));
    c.patch_jump(j_exit)?;
    for brk in lp.breaks { c.patch_jump(brk)?; }
    Ok(0)
}

pub(crate) fn compile_do_while(
    c: &mut Compiler<'_>,
    body: &[RStmt],
    cond: &RExpr,
    saved_reg: u8,
) -> Result<u8, JsTrap> {
    let start = c.cur()?.ops.len();
    c.cur()?.loops.push(LoopCtx::default());
    compile_block_scoped(c, body)?;
    let cond_pos = c.cur()?.ops.len();
    let cr = compile_expr(c, cond, None)?;
    let back = (start as i32) - (c.cur()?.ops.len() as i32) - 1;
    c.emit(Inst::asbx(RegOp::JumpIfTrue, cr, back as i16));
    c.cur()?.next_reg = saved_reg;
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
    let prev_reg = c.cur()?.next_reg;
    c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_add(1);
    if let Some(i_stmt) = init { let _ = compile_stmt(c, i_stmt)?; }
    if try_compile_for_range(c, init, cond, step, body)? {
        let fb = c.cur()?;
        fb.scope_depth = fb.scope_depth.saturating_sub(1);
        fb.locals.truncate(prev_locals);
        fb.next_reg = prev_reg;
        return Ok(0);
    }
    let loop_start = c.cur()?.ops.len();
    c.cur()?.loops.push(LoopCtx::default());
    let j_exit = if let Some(ce) = cond {
        let cr = compile_expr(c, ce, None)?;
        Some(c.emit_jump(RegOp::JumpIfFalse, cr)?)
    } else { None };
    compile_block_scoped(c, body)?;
    let step_pos = c.cur()?.ops.len();
    if let Some(se) = step { let _ = compile_expr(c, se, None)?; }
    let back = (loop_start as i32) - (c.cur()?.ops.len() as i32) - 1;
    c.emit(Inst::asbx(RegOp::Jump, 0, back as i16));
    if let Some(je) = j_exit { c.patch_jump(je)?; }
    let lp = c.cur()?.loops.pop().unwrap_or_default();
    for cont in lp.continues { c.patch_jump_to(cont, step_pos)?; }
    for brk in lp.breaks { c.patch_jump(brk)?; }
    let fb = c.cur()?;
    fb.scope_depth = fb.scope_depth.saturating_sub(1);
    let any_cap = fb.locals.get(prev_locals..).is_some_and(|sl| sl.iter().any(|l| l.captured));
    fb.locals.truncate(prev_locals);
    if !any_cap { fb.next_reg = prev_reg; }
    Ok(0)
}

fn try_compile_for_range(
    c: &mut Compiler<'_>,
    init: Option<&RStmt>,
    cond: Option<&RExpr>,
    step: Option<&RExpr>,
    body: &[RStmt],
) -> Result<bool, JsTrap> {
    let Some(RStmt::VarDecl { pat: Pattern::Ident(var), .. }) = init else { return Ok(false); };
    let Some(RExpr::Binary { op: RBinOp::Lt, left, right }) = cond else { return Ok(false); };
    let RExpr::Ident(lhs) = left.as_ref() else { return Ok(false); };
    if lhs != var { return Ok(false); }
    let is_unit_inc = matches!(
        step,
        Some(RExpr::Compound { target: RTarget::Var(v), op: RBinOp::Add, value })
            if v == var && matches!(value.as_ref(), RExpr::Num(n) if (*n - 1.0).abs() == 0.0)
    );
    if !is_unit_inc { return Ok(false); }
    let fi = c.stack.len().saturating_sub(1);
    let Some((i_reg, _)) = c.resolve_local(fi, var) else { return Ok(false); };
    let lim_r = compile_expr(c, right, None)?;
    let cmp_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::Lt, cmp_r, i_reg, lim_r));
    let j_skip = c.emit_jump(RegOp::JumpIfFalse, cmp_r)?;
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
        c.emit(Inst::abc(RegOp::Lt, cmp_r, i_reg, lim_r));
        let back = (body_start as i32) - (c.cur()?.ops.len() as i32) - 1;
        c.emit(Inst::asbx(RegOp::JumpIfTrue, cmp_r, back as i16));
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
    let prev_reg = c.cur()?.next_reg;
    c.cur()?.scope_depth = c.cur()?.scope_depth.saturating_add(1);
    let arr_r = compile_expr(c, iter, None)?;
    let len_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::IterLen, len_r, arr_r, 0));
    let idx_r = c.alloc_reg()?;
    c.emit(Inst::asbx(RegOp::LoadInt, idx_r, 0));
    let elem_r = c.alloc_local(var, false)?;
    let cmp_r = c.alloc_reg()?;
    let loop_start = c.cur()?.ops.len();
    c.cur()?.loops.push(LoopCtx::default());
    c.emit(Inst::abc(RegOp::Lt, cmp_r, idx_r, len_r));
    let j_exit = c.emit_jump(RegOp::JumpIfFalse, cmp_r)?;
    c.emit(Inst::abc(RegOp::GetIndex, elem_r, arr_r, idx_r));
    compile_block_scoped(c, body)?;
    let step_pos = c.cur()?.ops.len();
    let one = c.alloc_reg()?;
    c.emit(Inst::asbx(RegOp::LoadInt, one, 1));
    c.emit(Inst::abc(RegOp::AddInt, idx_r, idx_r, one));
    let back = (loop_start as i32) - (c.cur()?.ops.len() as i32) - 1;
    c.emit(Inst::asbx(RegOp::Jump, 0, back as i16));
    c.patch_jump(j_exit)?;
    let lp = c.cur()?.loops.pop().unwrap_or_default();
    for cont in lp.continues { c.patch_jump_to(cont, step_pos)?; }
    for brk in lp.breaks { c.patch_jump(brk)?; }
    let fb = c.cur()?;
    fb.scope_depth = fb.scope_depth.saturating_sub(1);
    fb.locals.truncate(prev_locals);
    fb.next_reg = prev_reg;
    Ok(0)
}
