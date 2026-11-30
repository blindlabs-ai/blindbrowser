//! Binary operations, assignments, compound operators, and call sites for ZeroJS/ZeroTS V2.

use crate::reg_ast::{RBinOp, RExpr, RTarget};
use crate::reg_bytecode::{Inst, RegOp};
use crate::reg_compile_ctx::{Compiler, LocalSlot, UpvalAccess};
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
        compile_expr_into(c, left, dst)?;
        let jop = match op {
            RBinOp::And => RegOp::JumpIfFalse,
            RBinOp::Or => RegOp::JumpIfTrue,
            _ => RegOp::JumpIfNullish,
        };
        if op == RBinOp::Nullish {
            let j_use_rhs = c.emit_jump(jop, dst)?;
            let j_done = c.emit_jump(RegOp::Jump, 0)?;
            c.patch_jump(j_use_rhs)?;
            compile_expr_into(c, right, dst)?;
            c.patch_jump(j_done)?;
        } else {
            let j_short = c.emit_jump(jop, dst)?;
            compile_expr_into(c, right, dst)?;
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
            compile_expr_into(c, value, dst)?;
            c.patch_jump(j_done)?;
        } else {
            let jop = if op == RBinOp::And { RegOp::JumpIfFalse } else { RegOp::JumpIfTrue };
            let j_skip = c.emit_jump(jop, dst)?;
            compile_expr_into(c, value, dst)?;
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
            if let Some((slot, is_const)) = c.resolve_local_slot(fi, name) {
                if is_const {
                    return Err(JsTrap::TypeError(format!("cannot reassign const {name}")));
                }
                match slot {
                    LocalSlot::Reg(reg) => {
                        if let Some(op) = compound {
                            apply_compound(c, op, reg, reg, value)?;
                        } else {
                            compile_expr_into(c, value, reg)?;
                        }
                        if let Some(d) = hint {
                            if d != reg {
                                c.emit(Inst::abc(RegOp::Move, d, reg, 0));
                            }
                            return Ok(d);
                        }
                        return Ok(reg);
                    }
                    LocalSlot::Env(_) => {
                        let dst = dst_or_alloc(c, hint)?;
                        let saved = c.cur()?.next_reg;
                        if let Some(op) = compound {
                            let cur = c.load_local_slot(&slot, None)?;
                            apply_compound(c, op, dst, cur, value)?;
                        } else {
                            compile_expr_into(c, value, dst)?;
                        }
                        c.store_local_slot(&slot, dst)?;
                        c.cur()?.next_reg = saved;
                        return Ok(dst);
                    }
                }
            }
            if compound == Some(RBinOp::Add) && c.resolve_upval_access(fi, name).is_none() {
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
            let dst = dst_or_alloc(c, hint)?;
            let saved = c.cur()?.next_reg;
            if let Some(op) = compound {
                let cur = compile_expr(c, &RExpr::Ident(name.clone()), None)?;
                apply_compound(c, op, dst, cur, value)?;
            } else {
                compile_expr_into(c, value, dst)?;
            }
            if let Some(acc) = c.resolve_upval_access(fi, name) {
                let is_nfe = matches!(&acc, UpvalAccess::EnvProp { key, .. } if key.starts_with("\x01nfe_"));
                if !is_nfe {
                    c.store_upval_access(&acc, dst)?;
                }
            } else {
                let sym = c.add_sym(name)?;
                c.emit(Inst::abx(RegOp::StoreGlobal, dst, sym));
            }
            c.cur()?.next_reg = saved;
            Ok(dst)
        }
        RTarget::Prop { obj, prop } => {
            let dst = dst_or_alloc(c, hint)?;
            let saved = c.cur()?.next_reg;
            let or = compile_expr(c, obj, None)?;
            let site = c.add_prop_site(prop)?;
            let vr = c.alloc_reg()?;
            if let Some(op) = compound {
                let cur = c.alloc_reg()?;
                c.emit_get_prop(cur, or, site, false);
                apply_compound(c, op, vr, cur, value)?;
            } else {
                compile_expr_into(c, value, vr)?;
            }
            c.emit_set_prop(or, vr, site);
            if dst != vr {
                c.emit(Inst::abc(RegOp::Move, dst, vr, 0));
            }
            c.cur()?.next_reg = saved;
            Ok(dst)
        }
        RTarget::Index { obj, idx } => {
            let dst = dst_or_alloc(c, hint)?;
            let saved = c.cur()?.next_reg;
            let or = compile_expr(c, obj, None)?;
            let ir = compile_expr(c, idx, None)?;
            let vr = c.alloc_reg()?;
            if let Some(op) = compound {
                let cur = c.alloc_reg()?;
                c.emit(Inst::abc(RegOp::GetIndex, cur, or, ir));
                apply_compound(c, op, vr, cur, value)?;
            } else {
                compile_expr_into(c, value, vr)?;
            }
            c.emit(Inst::abc(RegOp::SetIndex, or, ir, vr));
            if dst != vr {
                c.emit(Inst::abc(RegOp::Move, dst, vr, 0));
            }
            c.cur()?.next_reg = saved;
            Ok(dst)
        }
    }
}

fn emit_inc_dec_pair(c: &mut Compiler<'_>, cur_r: u8, is_inc: bool) -> Result<(u8, u8), JsTrap> {
    let zero_r = c.alloc_reg()?;
    c.emit(Inst::asbx(RegOp::LoadInt, zero_r, 0));
    let old_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::Sub, old_r, cur_r, zero_r));
    let one_r = c.alloc_reg()?;
    c.emit(Inst::asbx(RegOp::LoadInt, one_r, 1));
    let new_r = c.alloc_reg()?;
    c.emit(Inst::abc(if is_inc { RegOp::AddInt } else { RegOp::Sub }, new_r, old_r, one_r));
    Ok((old_r, new_r))
}

pub(crate) fn compile_update(
    c: &mut Compiler<'_>,
    target: &RTarget,
    is_inc: bool,
    is_prefix: bool,
    hint: Option<u8>,
) -> Result<u8, JsTrap> {
    match target {
        RTarget::Var(name) => {
            if is_forbidden_global(name) {
                return Err(JsTrap::DynamicCodeForbidden);
            }
            let fi = c.stack.len().saturating_sub(1);
            if let Some((slot, is_const)) = c.resolve_local_slot(fi, name) {
                if is_const {
                    return Err(JsTrap::TypeError(format!("cannot reassign const {name}")));
                }
                if let LocalSlot::Reg(r) = slot {
                    let dst = match hint {
                        Some(h) if h != r => h,
                        _ => c.alloc_reg()?,
                    };
                    let saved = c.cur()?.next_reg;
                    let (old_r, new_r) = emit_inc_dec_pair(c, r, is_inc)?;
                    c.emit(Inst::abc(RegOp::Move, r, new_r, 0));
                    let src_res = if is_prefix { new_r } else { old_r };
                    if dst != src_res {
                        c.emit(Inst::abc(RegOp::Move, dst, src_res, 0));
                    }
                    c.cur()?.next_reg = saved;
                    return Ok(dst);
                }
                let dst = dst_or_alloc(c, hint)?;
                let saved = c.cur()?.next_reg;
                let cur_r = c.load_local_slot(&slot, None)?;
                let (old_r, new_r) = emit_inc_dec_pair(c, cur_r, is_inc)?;
                c.store_local_slot(&slot, new_r)?;
                let src_res = if is_prefix { new_r } else { old_r };
                if dst != src_res {
                    c.emit(Inst::abc(RegOp::Move, dst, src_res, 0));
                }
                c.cur()?.next_reg = saved;
                return Ok(dst);
            }
            let dst = dst_or_alloc(c, hint)?;
            let saved = c.cur()?.next_reg;
            let cur_r = c.alloc_reg()?;
            if let Some(acc) = c.resolve_upval_access(fi, name) {
                c.load_upval_access(&acc, cur_r)?;
                let (old_r, new_r) = emit_inc_dec_pair(c, cur_r, is_inc)?;
                let is_nfe = matches!(&acc, UpvalAccess::EnvProp { key, .. } if key.starts_with("\x01nfe_"));
                if !is_nfe {
                    c.store_upval_access(&acc, new_r)?;
                }
                let src_res = if is_prefix { new_r } else { old_r };
                if dst != src_res {
                    c.emit(Inst::abc(RegOp::Move, dst, src_res, 0));
                }
            } else {
                let sym = c.add_sym(name)?;
                c.emit(Inst::abx(RegOp::LoadGlobal, cur_r, sym));
                let (old_r, new_r) = emit_inc_dec_pair(c, cur_r, is_inc)?;
                c.emit(Inst::abx(RegOp::StoreGlobal, new_r, sym));
                let src_res = if is_prefix { new_r } else { old_r };
                if dst != src_res {
                    c.emit(Inst::abc(RegOp::Move, dst, src_res, 0));
                }
            }
            c.cur()?.next_reg = saved;
            Ok(dst)
        }
        RTarget::Prop { obj, prop } => {
            let dst = dst_or_alloc(c, hint)?;
            let saved = c.cur()?.next_reg;
            let or = compile_expr(c, obj, None)?;
            let site = c.add_prop_site(prop)?;
            let cur_r = c.alloc_reg()?;
            c.emit_get_prop(cur_r, or, site, false);
            let (old_r, new_r) = emit_inc_dec_pair(c, cur_r, is_inc)?;
            c.emit_set_prop(or, new_r, site);
            let src_res = if is_prefix { new_r } else { old_r };
            if dst != src_res {
                c.emit(Inst::abc(RegOp::Move, dst, src_res, 0));
            }
            c.cur()?.next_reg = saved;
            Ok(dst)
        }
        RTarget::Index { obj, idx } => {
            let dst = dst_or_alloc(c, hint)?;
            let saved = c.cur()?.next_reg;
            let or = compile_expr(c, obj, None)?;
            let ir = compile_expr(c, idx, None)?;
            let cur_r = c.alloc_reg()?;
            c.emit(Inst::abc(RegOp::GetIndex, cur_r, or, ir));
            let (old_r, new_r) = emit_inc_dec_pair(c, cur_r, is_inc)?;
            c.emit(Inst::abc(RegOp::SetIndex, or, ir, new_r));
            let src_res = if is_prefix { new_r } else { old_r };
            if dst != src_res {
                c.emit(Inst::abc(RegOp::Move, dst, src_res, 0));
            }
            c.cur()?.next_reg = saved;
            Ok(dst)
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

enum OptStep<'a> {
    Prop { prop: &'a str, optional: bool },
    Index { idx: &'a RExpr, optional: bool },
    Call { args: &'a [RExpr], optional: bool },
}

pub(crate) fn has_opt_step(expr: &RExpr) -> bool {
    let mut cur = expr;
    for _ in 0..4096 {
        match cur {
            RExpr::Prop { obj, optional, .. } => {
                if *optional {
                    return true;
                }
                cur = obj;
            }
            RExpr::Index { obj, optional, .. } => {
                if *optional {
                    return true;
                }
                cur = obj;
            }
            RExpr::Call { callee, optional, .. } => {
                if *optional {
                    return true;
                }
                cur = callee;
            }
            _ => return false,
        }
    }
    false
}

fn flatten_opt_chain<'a>(expr: &'a RExpr) -> (&'a RExpr, Vec<OptStep<'a>>) {
    let mut steps = Vec::new();
    let mut base = expr;
    for _ in 0..4096 {
        match base {
            RExpr::Prop { obj, prop, optional } => {
                steps.push(OptStep::Prop { prop, optional: *optional });
                base = obj;
            }
            RExpr::Index { obj, idx, optional } => {
                steps.push(OptStep::Index { idx, optional: *optional });
                base = obj;
            }
            RExpr::Call { callee, args, optional } => {
                steps.push(OptStep::Call { args, optional: *optional });
                base = callee;
            }
            _ => break,
        }
    }
    steps.reverse();
    (base, steps)
}

fn compile_opt_steps(
    c: &mut Compiler<'_>,
    cur_r: u8,
    steps: &[OptStep<'_>],
    short_jumps: &mut Vec<usize>,
) -> Result<(), JsTrap> {
    let mut skip_next = false;
    for idx in 0..steps.len() {
        if skip_next {
            skip_next = false;
            continue;
        }
        let Some(step) = steps.get(idx) else {
            break;
        };
        if let OptStep::Prop { prop, optional: prop_opt } = step {
            if let Some(OptStep::Call { args, optional: call_opt }) = steps.get(idx + 1) {
                if *prop_opt {
                    short_jumps.push(c.emit_jump(RegOp::JumpIfNullish, cur_r)?);
                }
                if *call_opt {
                    let fn_r = c.alloc_reg()?;
                    let psite = c.add_prop_site(prop)?;
                    c.emit_get_prop(fn_r, cur_r, psite, false);
                    short_jumps.push(c.emit_jump(RegOp::JumpIfNullish, fn_r)?);
                    c.cur()?.next_reg = cur_r.saturating_add(1);
                }
                for _ in *args {
                    let _ = c.alloc_reg()?;
                }
                for (ai, a) in args.iter().enumerate() {
                    compile_expr_into(c, a, cur_r.saturating_add((ai + 1) as u8))?;
                }
                let csite = c.add_call_site(prop, args.len() as u8, false)?;
                c.emit_call_method(cur_r, cur_r, csite);
                c.cur()?.next_reg = cur_r.saturating_add(1);
                skip_next = true;
                continue;
            }
        }
        if let OptStep::Index { idx: key_expr, optional: idx_opt } = step {
            if let Some(OptStep::Call { args, optional: call_opt }) = steps.get(idx + 1) {
                let Ok(argc) = u8::try_from(args.len().saturating_add(1)) else {
                    return Err(JsTrap::RuntimeError("too many call args".to_string()));
                };
                if *idx_opt {
                    short_jumps.push(c.emit_jump(RegOp::JumpIfNullish, cur_r)?);
                }
                let this_r = c.alloc_reg()?;
                c.emit(Inst::abc(RegOp::Move, this_r, cur_r, 0));
                let ir = compile_expr(c, key_expr, None)?;
                c.emit(Inst::abc(RegOp::GetIndex, cur_r, this_r, ir));
                c.cur()?.next_reg = this_r.saturating_add(1);
                if *call_opt {
                    short_jumps.push(c.emit_jump(RegOp::JumpIfNullish, cur_r)?);
                }
                for _ in *args {
                    let _ = c.alloc_reg()?;
                }
                for (ai, a) in args.iter().enumerate() {
                    compile_expr_into(c, a, this_r.saturating_add((ai + 1) as u8))?;
                }
                let csite = c.add_call_site("call", argc, false)?;
                c.emit_call_method(cur_r, cur_r, csite);
                c.cur()?.next_reg = cur_r.saturating_add(1);
                skip_next = true;
                continue;
            }
        }
        match step {
            OptStep::Prop { prop, optional } => {
                if *optional {
                    short_jumps.push(c.emit_jump(RegOp::JumpIfNullish, cur_r)?);
                }
                let site = c.add_prop_site(prop)?;
                c.emit_get_prop(cur_r, cur_r, site, false);
            }
            OptStep::Index { idx: key_expr, optional } => {
                if *optional {
                    short_jumps.push(c.emit_jump(RegOp::JumpIfNullish, cur_r)?);
                }
                let ir = compile_expr(c, key_expr, None)?;
                c.emit(Inst::abc(RegOp::GetIndex, cur_r, cur_r, ir));
                c.cur()?.next_reg = cur_r.saturating_add(1);
            }
            OptStep::Call { args, optional } => {
                if *optional {
                    short_jumps.push(c.emit_jump(RegOp::JumpIfNullish, cur_r)?);
                }
                for _ in *args {
                    let _ = c.alloc_reg()?;
                }
                for (ai, a) in args.iter().enumerate() {
                    compile_expr_into(c, a, cur_r.saturating_add((ai + 1) as u8))?;
                }
                c.emit(Inst::abc(RegOp::Call, cur_r, cur_r, args.len() as u8));
                c.cur()?.next_reg = cur_r.saturating_add(1);
            }
        }
    }
    Ok(())
}

pub(crate) fn compile_opt_chain(
    c: &mut Compiler<'_>,
    expr: &RExpr,
    hint: Option<u8>,
) -> Result<u8, JsTrap> {
    let dst = dst_or_alloc(c, hint)?;
    let saved = c.cur()?.next_reg;
    let cur_r = c.alloc_reg()?;
    let (base, steps) = flatten_opt_chain(expr);
    compile_expr_into(c, base, cur_r)?;
    c.cur()?.next_reg = cur_r.saturating_add(1);
    let mut short_jumps = Vec::new();
    compile_opt_steps(c, cur_r, &steps, &mut short_jumps)?;
    if dst != cur_r {
        c.emit(Inst::abc(RegOp::Move, dst, cur_r, 0));
    }
    if !short_jumps.is_empty() {
        let j_done = c.emit_jump(RegOp::Jump, 0)?;
        for j in short_jumps {
            c.patch_jump(j)?;
        }
        c.emit(Inst::abc(RegOp::LoadSpec, dst, 0, 0));
        c.patch_jump(j_done)?;
    }
    c.cur()?.next_reg = saved;
    Ok(dst)
}

pub(crate) fn compile_opt_delete(
    c: &mut Compiler<'_>,
    expr: &RExpr,
    dst: u8,
) -> Result<u8, JsTrap> {
    let saved = c.cur()?.next_reg;
    let cur_r = c.alloc_reg()?;
    let (base, steps) = flatten_opt_chain(expr);
    compile_expr_into(c, base, cur_r)?;
    c.cur()?.next_reg = cur_r.saturating_add(1);
    let mut short_jumps = Vec::new();
    match steps.split_last() {
        Some((OptStep::Prop { prop, optional }, prefix)) => {
            compile_opt_steps(c, cur_r, prefix, &mut short_jumps)?;
            if *optional {
                short_jumps.push(c.emit_jump(RegOp::JumpIfNullish, cur_r)?);
            }
            let resolved = c.resolve_prop_name(prop)?;
            let kr = c.alloc_reg()?;
            let kk = c.add_str_const(&resolved)?;
            c.emit(Inst::abx(RegOp::LoadConst, kr, kk));
            c.emit(Inst::abc(RegOp::DeleteProp, dst, cur_r, kr));
        }
        Some((OptStep::Index { idx, optional }, prefix)) => {
            compile_opt_steps(c, cur_r, prefix, &mut short_jumps)?;
            if *optional {
                short_jumps.push(c.emit_jump(RegOp::JumpIfNullish, cur_r)?);
            }
            let ir = compile_expr(c, idx, None)?;
            c.emit(Inst::abc(RegOp::DeleteIndex, dst, cur_r, ir));
        }
        Some((OptStep::Call { .. }, _)) => {
            compile_opt_steps(c, cur_r, &steps, &mut short_jumps)?;
            c.emit(Inst::abc(RegOp::LoadSpec, dst, 3, 0));
        }
        None => {
            c.emit(Inst::abc(RegOp::LoadSpec, dst, 3, 0));
        }
    }
    if !short_jumps.is_empty() {
        let j_done = c.emit_jump(RegOp::Jump, 0)?;
        for j in short_jumps {
            c.patch_jump(j)?;
        }
        c.emit(Inst::abc(RegOp::LoadSpec, dst, 3, 0));
        c.patch_jump(j_done)?;
    }
    c.cur()?.next_reg = saved;
    Ok(dst)
}

pub(crate) fn compile_call(
    c: &mut Compiler<'_>,
    callee: &RExpr,
    args: &[RExpr],
    optional: bool,
    hint: Option<u8>,
) -> Result<u8, JsTrap> {
    if matches!(callee, RExpr::Ident(s) if s == "import") {
        return Err(JsTrap::DynamicCodeForbidden);
    }
    if optional {
        let synth = RExpr::Call {
            callee: Box::new(callee.clone()),
            args: args.to_vec(),
            optional: true,
        };
        return compile_opt_chain(c, &synth, hint);
    }
    let dst = dst_or_alloc(c, hint)?;
    let base = c.cur()?.next_reg;
    if let RExpr::Prop { obj, prop, optional: prop_opt } = callee {
        if *prop_opt {
            let synth = RExpr::Call {
                callee: Box::new(callee.clone()),
                args: args.to_vec(),
                optional: false,
            };
            c.cur()?.next_reg = base;
            return compile_opt_chain(c, &synth, Some(dst));
        }
        let obj_r = c.alloc_reg()?;
        for _ in args {
            let _ = c.alloc_reg()?;
        }
        compile_expr_into(c, obj, obj_r)?;
        for (i, a) in args.iter().enumerate() {
            compile_expr_into(c, a, obj_r.saturating_add((i + 1) as u8))?;
        }
        let site = c.add_call_site(prop, args.len() as u8, false)?;
        c.emit_call_method(dst, obj_r, site);
        c.cur()?.next_reg = base;
        return Ok(dst);
    }
    if let RExpr::Index { obj, idx, optional: idx_opt } = callee {
        if *idx_opt {
            let synth = RExpr::Call {
                callee: Box::new(callee.clone()),
                args: args.to_vec(),
                optional: false,
            };
            c.cur()?.next_reg = base;
            return compile_opt_chain(c, &synth, Some(dst));
        }
        let Ok(argc) = u8::try_from(args.len().saturating_add(1)) else {
            return Err(JsTrap::RuntimeError("too many call args".to_string()));
        };
        let fn_r = c.alloc_reg()?;
        let this_r = c.alloc_reg()?;
        for _ in args {
            let _ = c.alloc_reg()?;
        }
        let arg_end = c.cur()?.next_reg;
        compile_expr_into(c, obj, this_r)?;
        c.cur()?.next_reg = arg_end;
        let idx_r = compile_expr(c, idx, None)?;
        c.emit(Inst::abc(RegOp::GetIndex, fn_r, this_r, idx_r));
        c.cur()?.next_reg = arg_end;
        for (i, a) in args.iter().enumerate() {
            compile_expr_into(c, a, this_r.saturating_add((i + 1) as u8))?;
        }
        let site = c.add_call_site("call", argc, false)?;
        c.emit_call_method(dst, fn_r, site);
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
