//! ECMA-262 syntax, parameter uniqueness, private brand check, and OrdinarySet laws.

use crate::constants::vm_sentinels::PREFIX_PRIV;
use crate::reg_ast::{RExpr, RParser, RStmt, RTarget, RichPat};
use crate::reg_bytecode::{Inst, RegOp};
use crate::reg_compile_ctx::Compiler;
use crate::reg_compile_expr::compile_expr_into;
use crate::zero_js_ast::JsTrap;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ParamCheckInfo {
    pub has_dup_param: bool,
    pub has_non_simple: bool,
}

pub(crate) fn collect_pat_names(
    pat: &RichPat,
    mut out: Option<&mut Vec<String>>,
    mut check: Option<(&mut HashSet<String>, &mut ParamCheckInfo)>,
) {
    match pat {
        RichPat::Ident(name) => {
            if let Some(names) = out.as_deref_mut() {
                names.push(name.clone());
            }
            if let Some((seen, info)) = check.as_mut() {
                if !seen.insert(name.clone()) {
                    info.has_dup_param = true;
                }
            }
        }
        RichPat::Target(_) | RichPat::Hole => {
            if let Some((_, info)) = check.as_mut() {
                info.has_non_simple = true;
            }
        }
        RichPat::Array { elems, rest } => {
            if let Some((_, info)) = check.as_mut() {
                info.has_non_simple = true;
            }
            for (el, _) in elems {
                collect_pat_names(
                    el,
                    out.as_deref_mut(),
                    check.as_mut().map(|(s, i)| (&mut **s, &mut **i)),
                );
            }
            if let Some(r) = rest {
                collect_pat_names(
                    r,
                    out.as_deref_mut(),
                    check.as_mut().map(|(s, i)| (&mut **s, &mut **i)),
                );
            }
        }
        RichPat::Object { props, rest } => {
            if let Some((_, info)) = check.as_mut() {
                info.has_non_simple = true;
            }
            for (_, val_pat, _) in props {
                collect_pat_names(
                    val_pat,
                    out.as_deref_mut(),
                    check.as_mut().map(|(s, i)| (&mut **s, &mut **i)),
                );
            }
            if let Some(r) = rest {
                collect_pat_names(
                    r,
                    out.as_deref_mut(),
                    check.as_mut().map(|(s, i)| (&mut **s, &mut **i)),
                );
            }
        }
    }
}

/// Parses a formal parameter list while recording duplicate bound names and non-simple forms.
pub(crate) fn parse_params_info(
    p: &mut RParser,
) -> Result<(Vec<String>, Vec<RStmt>, ParamCheckInfo), JsTrap> {
    use crate::reg_ast::RBinOp;
    use crate::reg_lex::RegTok;
    p.req_tok(&RegTok::LParen)?;
    let mut params = Vec::new();
    let mut prologue = Vec::new();
    let mut seen = HashSet::new();
    let mut info = ParamCheckInfo::default();
    p.with_in(|p| -> Result<(), JsTrap> {
        while !matches!(p.peek(), RegTok::RParen | RegTok::Eof) {
            if p.eat(&RegTok::Spread) {
                info.has_non_simple = true;
                let pat = crate::reg_parse_stmt::parse_pattern_rich(p)?;
                collect_pat_names(&pat, None, Some((&mut seen, &mut info)));
                let rest_idx = params.len();
                let slice_fn = RExpr::Prop {
                    obj: Box::new(RExpr::Prop {
                        obj: Box::new(RExpr::Ident("Array".to_string())),
                        prop: "prototype".to_string(),
                        optional: false,
                    }),
                    prop: "slice".to_string(),
                    optional: false,
                };
                let rest_init = RExpr::Call {
                    callee: Box::new(RExpr::Prop {
                        obj: Box::new(slice_fn),
                        prop: "call".to_string(),
                        optional: false,
                    }),
                    args: vec![RExpr::Ident("arguments".to_string()), RExpr::Num(rest_idx as f64)],
                    optional: false,
                };
                crate::reg_parse_stmt::lower_pat(p, pat, true, false, rest_init, &mut prologue);
                let _ = p.eat(&RegTok::Comma);
                break;
            }
            let pat = crate::reg_parse_stmt::parse_pattern_rich(p)?;
            collect_pat_names(&pat, None, Some((&mut seen, &mut info)));
            let def = if p.eat(&RegTok::Eq) {
                info.has_non_simple = true;
                Some(crate::reg_parse_expr::parse_assign_expr(p)?)
            } else {
                None
            };
            let pname = match pat {
                RichPat::Ident(ref name) => name.clone(),
                _ => p.next_tmp("__p"),
            };
            params.push(pname.clone());
            if let Some(def_expr) = def {
                prologue.push(RStmt::If {
                    cond: RExpr::Binary {
                        op: RBinOp::StrictEq,
                        left: Box::new(RExpr::Ident(pname.clone())),
                        right: Box::new(RExpr::Undefined),
                    },
                    then_b: vec![RStmt::Expr(RExpr::Assign {
                        target: RTarget::Var(pname.clone()),
                        value: Box::new(def_expr),
                    })],
                    else_b: Vec::new(),
                });
            }
            if !matches!(pat, RichPat::Ident(_)) {
                crate::reg_parse_stmt::lower_pat(
                    p,
                    pat,
                    true,
                    false,
                    RExpr::Ident(pname),
                    &mut prologue,
                );
            }
            if !p.eat(&RegTok::Comma) {
                break;
            }
        }
        Ok(())
    })?;
    p.req_tok(&RegTok::RParen)?;
    Ok((params, prologue, info))
}

/// Enforces ECMA-262 parameter uniqueness and strict directive prologue laws.
pub(crate) fn validate_func_params(
    is_strict_ctx: bool,
    is_arrow: bool,
    is_method: bool,
    raw_body: &[RStmt],
    info: &ParamCheckInfo,
) -> Result<(), JsTrap> {
    let has_use_strict = crate::reg_compiler::has_use_strict_directive(raw_body);
    if has_use_strict && info.has_non_simple {
        return Err(JsTrap::ParseError(
            "SyntaxError: Illegal 'use strict' directive in function with non-simple parameter list"
                .to_string(),
        ));
    }
    if (is_strict_ctx || is_arrow || is_method || info.has_non_simple || has_use_strict)
        && info.has_dup_param
    {
        return Err(JsTrap::ParseError(
            "SyntaxError: Duplicate parameter name not allowed in this context".to_string(),
        ));
    }
    Ok(())
}

/// Validates parameter uniqueness when compile-time strictness (e.g. ES modules) is active.
pub(crate) fn validate_compiled_strict_params(params: &[String]) -> Result<(), JsTrap> {
    let mut seen = HashSet::with_capacity(params.len());
    for name in params {
        if !name.starts_with("__p") && !seen.insert(name.as_str()) {
            return Err(JsTrap::ParseError(
                "SyntaxError: Duplicate parameter name not allowed in strict mode".to_string(),
            ));
        }
    }
    Ok(())
}

/// Parses a function/method/arrow block while propagating a `'use strict'` directive prologue.
pub(crate) fn parse_func_block(p: &mut RParser) -> Result<Vec<RStmt>, JsTrap> {
    use crate::reg_lex::RegTok;
    p.req_tok(&RegTok::LBrace)?;
    let prev_strict = p.in_strict;
    let mut in_prologue = true;
    let mut stmts = Vec::new();
    let res = p.with_in(|p| -> Result<(), JsTrap> {
        while !matches!(p.peek(), RegTok::RBrace | RegTok::Eof) {
            let stmt = crate::reg_parse_stmt::parse_reg_stmt(p)?;
            if in_prologue {
                match &stmt {
                    RStmt::Expr(RExpr::Str(s)) => {
                        if s == "use strict" {
                            p.in_strict = true;
                        }
                    }
                    _ => in_prologue = false,
                }
            }
            stmts.push(stmt);
        }
        Ok(())
    });
    p.in_strict = prev_strict;
    res?;
    p.req_tok(&RegTok::RBrace)?;
    Ok(stmts)
}

/// Parses `(params) { body }` and validates parameter/strictness invariants.
pub(crate) fn parse_checked_func(
    p: &mut RParser,
    is_method: bool,
) -> Result<(Vec<String>, Vec<RStmt>), JsTrap> {
    let (params, prologue, info) = parse_params_info(p)?;
    let raw_body = parse_func_block(p)?;
    validate_func_params(p.in_strict, false, is_method, &raw_body, &info)?;
    Ok((params, crate::reg_parse_stmt::prepend_stmts(prologue, raw_body)))
}

/// Compiles `#priv in obj` (ECMA-262 RelationalExpression brand check).
pub(crate) fn compile_private_in(
    c: &mut Compiler<'_>,
    name: &str,
    obj: &RExpr,
    hint: Option<u8>,
) -> Result<u8, JsTrap> {
    let prop_key = c.resolve_prop_name(&format!("{PREFIX_PRIV}{name}"))?;
    let saved = c.cur()?.next_reg;
    let obj_r = crate::reg_compile_expr::compile_expr(c, obj, None)?;
    let key_r = c.alloc_reg()?;
    let k = c.add_str_const(&prop_key)?;
    c.emit(Inst::abx(RegOp::LoadConst, key_r, k));
    let dst = hint.unwrap_or(saved);
    c.emit(Inst::abc(RegOp::InOp, dst, key_r, obj_r));
    c.cur()?.next_reg = if hint.is_some() { saved } else { saved.saturating_add(1) };
    Ok(dst)
}

fn emit_define_prop_call(
    c: &mut Compiler<'_>,
    prop: &str,
    val_r: u8,
    full_attrs: bool,
) -> Result<(), JsTrap> {
    let mark = c.cur()?.next_reg;
    let desc = if full_attrs {
        RExpr::Object(vec![
            ("value".to_string(), RExpr::Undefined),
            ("writable".to_string(), RExpr::Bool(true)),
            ("enumerable".to_string(), RExpr::Bool(true)),
            ("configurable".to_string(), RExpr::Bool(true)),
        ])
    } else {
        RExpr::Object(vec![("value".to_string(), RExpr::Undefined)])
    };
    let obj_r = c.alloc_reg()?;
    let obj_sym = c.add_sym("Object")?;
    c.emit(Inst::abx(RegOp::LoadGlobal, obj_r, obj_sym));
    let this_r = c.alloc_reg()?;
    compile_expr_into(c, &RExpr::This, this_r)?;
    let key_r = c.alloc_reg()?;
    let key_k = c.add_str_const(prop)?;
    c.emit(Inst::abx(RegOp::LoadConst, key_r, key_k));
    let desc_r = c.alloc_reg()?;
    compile_expr_into(c, &desc, desc_r)?;
    let val_site = c.add_prop_site("value")?;
    c.emit_set_prop(desc_r, val_r, val_site);
    let dp_site = c.add_call_site("defineProperty", 3, false)?;
    let dp_dst = c.alloc_reg()?;
    c.emit_call_method(dp_dst, obj_r, dp_site);
    c.cur()?.next_reg = mark;
    Ok(())
}

/// Emits ECMA-262 OrdinarySetWithOwnDescriptor fallback for `super.prop = val`.
pub(crate) fn emit_super_own_desc_set(
    c: &mut Compiler<'_>,
    prop: &str,
    val_r: u8,
) -> Result<(), JsTrap> {
    let mark = c.cur()?.next_reg;
    let obj_r = c.alloc_reg()?;
    let obj_sym = c.add_sym("Object")?;
    c.emit(Inst::abx(RegOp::LoadGlobal, obj_r, obj_sym));
    let this_r = c.alloc_reg()?;
    compile_expr_into(c, &RExpr::This, this_r)?;
    let key_r = c.alloc_reg()?;
    let key_k = c.add_str_const(prop)?;
    c.emit(Inst::abx(RegOp::LoadConst, key_r, key_k));
    let gopd_site = c.add_call_site("getOwnPropertyDescriptor", 2, false)?;
    let own_r = c.alloc_reg()?;
    c.emit_call_method(own_r, obj_r, gopd_site);

    let undef_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::LoadSpec, undef_r, 0, 0));
    let has_own_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::StrictNeq, has_own_r, own_r, undef_r));
    let j_has_own = c.emit_jump(RegOp::JumpIfTrue, has_own_r)?;

    emit_define_prop_call(c, prop, val_r, true)?;
    let j_done_new = c.emit_jump(RegOp::Jump, 0)?;

    c.patch_jump(j_has_own)?;
    let set_fn_r = c.alloc_reg()?;
    let set_site = c.add_prop_site("set")?;
    c.emit_get_prop(set_fn_r, own_r, set_site, false);
    let has_set_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::StrictNeq, has_set_r, set_fn_r, undef_r));
    let j_no_set = c.emit_jump(RegOp::JumpIfFalse, has_set_r)?;

    let call_recv_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::Move, call_recv_r, set_fn_r, 0));
    let call_this_r = c.alloc_reg()?;
    compile_expr_into(c, &RExpr::This, call_this_r)?;
    let call_val_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::Move, call_val_r, val_r, 0));
    let call_site = c.add_call_site("call", 2, false)?;
    let call_dst = c.alloc_reg()?;
    c.emit_call_method(call_dst, call_recv_r, call_site);
    let j_done_acc = c.emit_jump(RegOp::Jump, 0)?;

    c.patch_jump(j_no_set)?;
    let wr_r = c.alloc_reg()?;
    let wr_site = c.add_prop_site("writable")?;
    c.emit_get_prop(wr_r, own_r, wr_site, false);
    let true_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::LoadSpec, true_r, 3, 0));
    let is_wr_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::StrictEq, is_wr_r, wr_r, true_r));
    let j_not_wr = c.emit_jump(RegOp::JumpIfFalse, is_wr_r)?;

    emit_define_prop_call(c, prop, val_r, false)?;
    let j_done_wr = c.emit_jump(RegOp::Jump, 0)?;

    c.patch_jump(j_not_wr)?;
    let err_ctor_r = c.alloc_reg()?;
    let err_sym = c.add_sym("TypeError")?;
    c.emit(Inst::abx(RegOp::LoadGlobal, err_ctor_r, err_sym));
    let msg_r = c.alloc_reg()?;
    let msg_k = c.add_str_const("Cannot assign to read only property")?;
    c.emit(Inst::abx(RegOp::LoadConst, msg_r, msg_k));
    let err_r = c.alloc_reg()?;
    c.emit(Inst::abc(RegOp::NewCall, err_r, err_ctor_r, 1));
    c.emit(Inst::abc(RegOp::Throw, err_r, 0, 0));

    c.patch_jump(j_done_new)?;
    c.patch_jump(j_done_acc)?;
    c.patch_jump(j_done_wr)?;
    c.cur()?.next_reg = mark;
    Ok(())
}
