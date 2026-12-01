//! Expression, assignment, and call bytecode emission for ZeroJS.

use crate::zero_js_ast::{
    is_forbidden_global, is_forbidden_prop, AssignTarget, BinOp, Expr, JsTrap,
};
use crate::zero_js_bytecode::{Compiler, Op};

pub fn compile_expr(c: &mut Compiler, expr: &Expr) -> Result<(), JsTrap> {
    match expr {
        Expr::Null => c.ops.push(Op::PushNull),
        Expr::Bool(b) => c.ops.push(Op::PushBool(*b)),
        Expr::Num(n) => c.ops.push(Op::PushNum(*n)),
        Expr::Str(s) => c.ops.push(Op::PushStr(s.clone())),
        Expr::Ident(name) => {
            if is_forbidden_global(name) {
                return Err(JsTrap::DynamicCodeForbidden);
            }
            c.ops.push(Op::LoadVar(name.clone()));
        }
        Expr::Array(items) => {
            for item in items {
                compile_expr(c, item)?;
            }
            c.ops.push(Op::MakeArray(items.len()));
        }
        Expr::Object(fields) => {
            let mut keys = Vec::with_capacity(fields.len());
            for (k, v) in fields {
                if is_forbidden_prop(k) {
                    return Err(JsTrap::PrototypePollutionBlocked);
                }
                keys.push(k.clone());
                compile_expr(c, v)?;
            }
            c.ops.push(Op::MakeObj(keys));
        }
        Expr::Func { params, body } => {
            let fid = c.compile_func(params, body)?;
            c.ops.push(Op::MakeClosure(fid));
        }
        Expr::Unary { op, expr } => {
            compile_expr(c, expr)?;
            c.ops.push(Op::UnOp(*op));
        }
        Expr::Binary { op: BinOp::And, left, right } => {
            compile_expr(c, left)?;
            c.ops.push(Op::Dup);
            let jmp = c.emit_placeholder(Op::JumpIfFalse(0));
            c.ops.push(Op::Pop);
            compile_expr(c, right)?;
            c.patch_jump(jmp, c.ops.len());
        }
        Expr::Binary { op: BinOp::Or, left, right } => {
            compile_expr(c, left)?;
            c.ops.push(Op::Dup);
            let jmp = c.emit_placeholder(Op::JumpIfTrue(0));
            c.ops.push(Op::Pop);
            compile_expr(c, right)?;
            c.patch_jump(jmp, c.ops.len());
        }
        Expr::Binary { op, left, right } => {
            compile_expr(c, left)?;
            compile_expr(c, right)?;
            c.ops.push(Op::BinOp(*op));
        }
        Expr::Assign { target, value } => compile_assign(c, target, None, value)?,
        Expr::CompoundAssign { target, op, value } => compile_assign(c, target, Some(*op), value)?,
        Expr::Prop { object, prop } => {
            if is_forbidden_prop(prop) {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            compile_expr(c, object)?;
            c.ops.push(Op::GetProp(prop.clone()));
        }
        Expr::Index { object, index } => {
            compile_expr(c, object)?;
            compile_expr(c, index)?;
            c.ops.push(Op::GetIndex);
        }
        Expr::Call { callee, args } => compile_call(c, callee, args)?,
    }
    Ok(())
}

fn compile_assign(
    c: &mut Compiler,
    target: &AssignTarget,
    compound: Option<BinOp>,
    value: &Expr,
) -> Result<(), JsTrap> {
    match target {
        AssignTarget::Var(name) => {
            if let Some(op) = compound {
                c.ops.push(Op::LoadVar(name.clone()));
                compile_expr(c, value)?;
                c.ops.push(Op::BinOp(op));
            } else {
                compile_expr(c, value)?;
            }
            c.ops.push(Op::StoreVar(name.clone()));
        }
        AssignTarget::Prop { object, prop } => {
            if is_forbidden_prop(prop) {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            compile_expr(c, object)?;
            if let Some(op) = compound {
                c.ops.push(Op::Dup);
                c.ops.push(Op::GetProp(prop.clone()));
                compile_expr(c, value)?;
                c.ops.push(Op::BinOp(op));
            } else {
                compile_expr(c, value)?;
            }
            c.ops.push(Op::SetProp(prop.clone()));
        }
        AssignTarget::Index { object, index } => {
            compile_expr(c, object)?;
            compile_expr(c, index)?;
            if let Some(op) = compound {
                compile_expr(c, object)?;
                compile_expr(c, index)?;
                c.ops.push(Op::GetIndex);
                compile_expr(c, value)?;
                c.ops.push(Op::BinOp(op));
            } else {
                compile_expr(c, value)?;
            }
            c.ops.push(Op::SetIndex);
        }
    }
    Ok(())
}

fn compile_call(c: &mut Compiler, callee: &Expr, args: &[Expr]) -> Result<(), JsTrap> {
    if let Expr::Prop { object, prop } = callee {
        if is_forbidden_prop(prop) {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        compile_expr(c, object)?;
        for a in args {
            compile_expr(c, a)?;
        }
        c.ops.push(Op::CallMethod { name: prop.clone(), argc: args.len() });
        return Ok(());
    }
    compile_expr(c, callee)?;
    for a in args {
        compile_expr(c, a)?;
    }
    c.ops.push(Op::Call(args.len()));
    Ok(())
}
