//! Binary operations, assignments, compound operators, and call sites for ZeroJS/ZeroTS V2.

use crate::reg_ast::{RBinOp, RExpr, RTarget};
use crate::reg_bytecode::{Inst, RegOp};
use crate::reg_compile_ctx::Compiler;
use crate::reg_compile_expr::{compile_expr, compile_expr_into, dst_or_alloc};
use crate::zero_js_ast::{is_forbidden_global, JsTrap};

pub(crate) fn compile_binary(
    c: &mut Compiler<'_>,
    op: RBinOp,
    left: &RExpr,
    right: &RExpr,
    hint: Option<u8>,
) -> Result<u8, JsTrap> {
    let dst = dst_or_alloc(c, hint)?;
    if matches!(op, RBinOp::And | RBinOp::Or | RBinOp::Nullish) {
        let _ = compile_expr(c, left, Some(dst))?;
        let jop = match op {
            RBinOp::And => RegOp::JumpIfFalse,
            RBinOp::Or => RegOp::JumpIfTrue,
            _ => RegOp::JumpIfNullish,
        };
        if op == RBinOp::Nullish {
            let j_use_rhs = c.emit_jump(jop, dst)?;
            let j_done = c.emit_jump(RegOp::Jump, 0)?;
            c.patch_jump(j_use_rhs)?;
            let _ = compile_expr(c, right, Some(dst))?;
            c.patch_jump(j_done)?;
        } else {
            let j_short = c.emit_jump(jop, dst)?;
            let _ = compile_expr(c, right, Some(dst))?;
            c.patch_jump(j_short)?;
        }
        return Ok(dst);
    }
    let saved = c.cur()?.next_reg;
    let lr = compile_expr(c, left, None)?;
    let rr = compile_expr(c, right, None)?;
    let rop = match op {
        RBinOp::Add => {
            if matches!(left, RExpr::Num(_)) || matches!(right, RExpr::Num(_)) {
                RegOp::AddNum
            } else {
                RegOp::Add
            }
        }
        RBinOp::Sub => RegOp::Sub,
        RBinOp::Mul => RegOp::Mul,
        RBinOp::Div => RegOp::Div,
        RBinOp::Mod => RegOp::Mod,
        RBinOp::Pow => RegOp::Pow,
        RBinOp::BitAnd => RegOp::BitAnd,
        RBinOp::BitOr => RegOp::BitOr,
        RBinOp::BitXor => RegOp::BitXor,
        RBinOp::Shl => RegOp::Shl,
        RBinOp::Shr => RegOp::Shr,
        RBinOp::Ushr => RegOp::Ushr,
        RBinOp::Eq => RegOp::Eq,
        RBinOp::Neq => RegOp::Neq,
        RBinOp::StrictEq => RegOp::StrictEq,
        RBinOp::StrictNeq => RegOp::StrictNeq,
        RBinOp::Lt => RegOp::Lt,
        RBinOp::Le => RegOp::Le,
        RBinOp::Gt => RegOp::Gt,
        RBinOp::Ge => RegOp::Ge,
        RBinOp::In => RegOp::InOp,
        RBinOp::Instanceof => RegOp::Instanceof,
        _ => RegOp::Add,
    };
    c.emit(Inst::abc(rop, dst, lr, rr));
    c.cur()?.next_reg = saved;
    Ok(dst)
}

fn apply_compound(
    c: &mut Compiler<'_>,
    op: RBinOp,
    dst: u8,
    cur: u8,
    value: &RExpr,
) -> Result<(), JsTrap> {
    if matches!(op, RBinOp::And | RBinOp::Or | RBinOp::Nullish) {
        if dst != cur {
            c.emit(Inst::abc(RegOp::Move, dst, cur, 0));
        }
        if op == RBinOp::Nullish {
            let j_rhs = c.emit_jump(RegOp::JumpIfNullish, dst)?;
            let j_done = c.emit_jump(RegOp::Jump, 0)?;
            c.patch_jump(j_rhs)?;
            let _ = compile_expr(c, value, Some(dst))?;
            c.patch_jump(j_done)?;
        } else {
            let jop = if op == RBinOp::And { RegOp::JumpIfFalse } else { RegOp::JumpIfTrue };
            let j_skip = c.emit_jump(jop, dst)?;
            let _ = compile_expr(c, value, Some(dst))?;
            c.patch_jump(j_skip)?;
        }
        return Ok(());
    }
    let saved = c.cur()?.next_reg;
    let rr = compile_expr(c, value, None)?;
    c.emit(Inst::abc(compound_op(op), dst, cur, rr));
    c.cur()?.next_reg = saved;
    Ok(())
}

pub(crate) fn compile_assign(
    c: &mut Compiler<'_>,
    target: &RTarget,
    value: &RExpr,
    compound: Option<RBinOp>,
    hint: Option<u8>,
) -> Result<u8, JsTrap> {
    match target {
        RTarget::Var(name) => {
            if is_forbidden_global(name) {
                return Err(JsTrap::DynamicCodeForbidden);
            }
            let fi = c.stack.len().saturating_sub(1);
            if let Some((reg, is_const)) = c.resolve_local(fi, name) {
                if is_const {
                    return Err(JsTrap::TypeError(format!("cannot reassign const {name}")));
                }
                if let Some(op) = compound {
                    apply_compound(c, op, reg, reg, value)?;
                } else {
                    let _ = compile_expr(c, value, Some(reg))?;
                }
                if let Some(d) = hint {
                    if d != reg {
                        c.emit(Inst::abc(RegOp::Move, d, reg, 0));
                    }
                    return Ok(d);
                }
                return Ok(reg);
            }
            if compound == Some(RBinOp::Add) && c.resolve_upval(fi, name).is_none() {
                let sym = c.add_sym(name)?;
                if let Ok(sym8) = u8::try_from(sym) {
                    let dst = dst_or_alloc(c, hint)?;
                    let saved = c.cur()?.next_reg;
                    let rr = compile_expr(c, value, None)?;
                    c.emit(Inst::abc(RegOp::AddGlobal, dst, rr, sym8));
                    c.cur()?.next_reg = saved;
                    return Ok(dst);
                }
            }
            let vr = if let Some(op) = compound {
                let cur = compile_expr(c, &RExpr::Ident(name.clone()), None)?;
                let dst = dst_or_alloc(c, hint)?;
                apply_compound(c, op, dst, cur, value)?;
                dst
            } else {
                compile_expr(c, value, hint)?
            };
            if let Some(up) = c.resolve_upval(fi, name) {
                c.emit(Inst::abx(RegOp::StoreUpval, vr, u16::from(up)));
            } else {
                let sym = c.add_sym(name)?;
                c.emit(Inst::abx(RegOp::StoreGlobal, vr, sym));
            }
            Ok(vr)
        }
        RTarget::Prop { obj, prop } => {
            let or = compile_expr(c, obj, None)?;
            let site = c.add_prop_site(prop)?;
            let vr = if let Some(op) = compound {
                let cur = c.alloc_reg()?;
                c.emit_get_prop(cur, or, site, false);
                let dst = dst_or_alloc(c, hint)?;
                apply_compound(c, op, dst, cur, value)?;
                dst
            } else {
                compile_expr(c, value, hint)?
            };
            c.emit_set_prop(or, vr, site);
            Ok(vr)
        }
        RTarget::Index { obj, idx } => {
            let or = compile_expr(c, obj, None)?;
            let ir = compile_expr(c, idx, None)?;
            let vr = if let Some(op) = compound {
                let cur = c.alloc_reg()?;
                c.emit(Inst::abc(RegOp::GetIndex, cur, or, ir));
                let dst = dst_or_alloc(c, hint)?;
                apply_compound(c, op, dst, cur, value)?;
                dst
            } else {
                compile_expr(c, value, hint)?
            };
            c.emit(Inst::abc(RegOp::SetIndex, or, ir, vr));
            Ok(vr)
        }
    }
}

fn compound_op(op: RBinOp) -> RegOp {
    match op {
        RBinOp::Add => RegOp::AddInt,
        RBinOp::Sub => RegOp::Sub,
        RBinOp::Mul => RegOp::Mul,
        RBinOp::Div => RegOp::Div,
        RBinOp::Mod => RegOp::Mod,
        RBinOp::Pow => RegOp::Pow,
        RBinOp::BitAnd => RegOp::BitAnd,
        RBinOp::BitOr => RegOp::BitOr,
        RBinOp::BitXor => RegOp::BitXor,
        RBinOp::Shl => RegOp::Shl,
        RBinOp::Shr => RegOp::Shr,
        RBinOp::Ushr => RegOp::Ushr,
        _ => RegOp::Add,
    }
}

pub(crate) fn compile_call(
    c: &mut Compiler<'_>,
    callee: &RExpr,
    args: &[RExpr],
    optional: bool,
    hint: Option<u8>,
) -> Result<u8, JsTrap> {
    let dst = dst_or_alloc(c, hint)?;
    let base = c.cur()?.next_reg;
    if let RExpr::Prop { obj, prop, optional: prop_opt } = callee {
        let obj_r = c.alloc_reg()?;
        for _ in args {
            let _ = c.alloc_reg()?;
        }
        compile_expr_into(c, obj, obj_r)?;
        for (i, a) in args.iter().enumerate() {
            compile_expr_into(c, a, obj_r.saturating_add((i + 1) as u8))?;
        }
        let site = c.add_call_site(prop, args.len() as u8, optional || *prop_opt)?;
        c.emit_call_method(dst, obj_r, site);
        c.cur()?.next_reg = base;
        return Ok(dst);
    }
    let fn_r = c.alloc_reg()?;
    for _ in args {
        let _ = c.alloc_reg()?;
    }
    compile_expr_into(c, callee, fn_r)?;
    for (i, a) in args.iter().enumerate() {
        compile_expr_into(c, a, fn_r.saturating_add((i + 1) as u8))?;
    }
    c.emit(Inst::abc(RegOp::Call, dst, fn_r, args.len() as u8));
    c.cur()?.next_reg = base;
    Ok(dst)
}
