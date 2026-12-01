//! Statement parser for ZeroJS/ZeroTS V2 (classes, for..of, for..in, switch, try/catch, modules).

use crate::reg_ast::{
    ClassField, ClassMethod, ClassMethodKind, PatKey, Pattern, RBinOp, RExpr, RParser, RStmt,
    RTarget, RUnOp, RichPat, SwitchCase,
};
use crate::reg_lex::RegTok;
use crate::reg_parse_expr::{desugar_destr_assign, parse_assign_expr, parse_reg_expr, to_target};
use crate::zero_js_ast::JsTrap;

pub fn parse_reg_stmt(p: &mut RParser) -> Result<RStmt, JsTrap> {
    p.enter()?;
    let res = parse_stmt_inner(p);
    p.leave();
    res
}

fn parse_stmt_inner(p: &mut RParser) -> Result<RStmt, JsTrap> {
    match p.peek() {
        RegTok::Ident(s) if s == "import" && is_import_decl_start(p.peek_n(1)) => {
            skip_import_decl(p)
        }
        RegTok::Ident(s) if s == "export" && is_export_decl_start(p.peek_n(1)) => {
            parse_export_decl(p)
        }
        RegTok::Ident(_) if matches!(p.peek_n(1), RegTok::Colon) => {
            let label = p.expect_ident()?;
            let _ = p.bump();
            let stmt = parse_stmt_inner(p)?;
            Ok(RStmt::Labeled { label, stmt: Box::new(stmt) })
        }
        RegTok::Let | RegTok::Const | RegTok::Var => parse_var_decl(p),
        RegTok::Async if matches!(p.peek_n(1), RegTok::Function) => {
            let _ = p.bump();
            parse_func_decl(p, true)
        }
        RegTok::Function => parse_func_decl(p, false),
        RegTok::Class => parse_class_decl(p),
        RegTok::Return => {
            let _ = p.bump();
            if p.eat(&RegTok::Semi) || p.nl_before() || matches!(p.peek(), RegTok::RBrace | RegTok::Eof) {
                Ok(RStmt::Return(None))
            } else {
                let expr = parse_reg_expr(p)?;
                let _ = p.eat(&RegTok::Semi);
                Ok(RStmt::Return(Some(expr)))
            }
        }
        RegTok::If => parse_if(p),
        RegTok::Switch => parse_switch(p),
        RegTok::While => {
            let _ = p.bump();
            p.req_tok(&RegTok::LParen)?;
            let cond = parse_reg_expr(p)?;
            p.req_tok(&RegTok::RParen)?;
            let body = parse_stmt_or_block(p)?;
            Ok(RStmt::While { cond, body })
        }
        RegTok::Do => {
            let _ = p.bump();
            let body = parse_stmt_or_block(p)?;
            p.req_tok(&RegTok::While)?;
            p.req_tok(&RegTok::LParen)?;
            let cond = parse_reg_expr(p)?;
            p.req_tok(&RegTok::RParen)?;
            let _ = p.eat(&RegTok::Semi);
            Ok(RStmt::DoWhile { body, cond })
        }
        RegTok::For => parse_for(p),
        RegTok::Try => parse_try(p),
        RegTok::Throw => {
            let _ = p.bump();
            let expr = parse_reg_expr(p)?;
            let _ = p.eat(&RegTok::Semi);
            Ok(RStmt::Throw(expr))
        }
        RegTok::Break | RegTok::Continue => {
            let is_break = matches!(p.bump(), RegTok::Break);
            let label = if !p.nl_before() && matches!(p.peek(), RegTok::Ident(_)) {
                Some(p.expect_ident()?)
            } else {
                None
            };
            let _ = p.eat(&RegTok::Semi);
            Ok(if is_break { RStmt::Break(label) } else { RStmt::Continue(label) })
        }
        RegTok::LBrace => Ok(RStmt::Block(p.parse_block()?)),
        RegTok::Semi => {
            let _ = p.bump();
            Ok(RStmt::Block(Vec::new()))
        }
        _ => {
            let expr = parse_reg_expr(p)?;
            let _ = p.eat(&RegTok::Semi);
            Ok(RStmt::Expr(expr))
        }
    }
}

fn is_import_decl_start(tok: &RegTok) -> bool {
    matches!(tok, RegTok::LBrace | RegTok::Star | RegTok::Str(_) | RegTok::Ident(_))
}

fn is_export_decl_start(tok: &RegTok) -> bool {
    matches!(
        tok,
        RegTok::LBrace | RegTok::Star | RegTok::Default | RegTok::Let | RegTok::Const
            | RegTok::Var | RegTok::Function | RegTok::Class | RegTok::Async
    )
}

fn eat_from_str(p: &mut RParser) -> bool {
    if matches!(p.peek(), RegTok::Ident(s) if s == "from") {
        let _ = p.bump();
        if matches!(p.peek(), RegTok::Str(_)) { let _ = p.bump(); }
        true
    } else {
        false
    }
}

fn skip_import_decl(p: &mut RParser) -> Result<RStmt, JsTrap> {
    let _ = p.bump();
    if matches!(p.peek(), RegTok::Str(_)) {
        let _ = p.bump();
        let _ = p.eat(&RegTok::Semi);
        return Ok(RStmt::Block(Vec::new()));
    }
    while !matches!(p.peek(), RegTok::Semi | RegTok::Eof) {
        if eat_from_str(p) { break; }
        let _ = p.bump();
    }
    let _ = p.eat(&RegTok::Semi);
    Ok(RStmt::Block(Vec::new()))
}

fn parse_export_decl(p: &mut RParser) -> Result<RStmt, JsTrap> {
    let _ = p.bump();
    if p.eat(&RegTok::Default) {
        if matches!(p.peek(), RegTok::Function | RegTok::Class | RegTok::Async) {
            return parse_stmt_inner(p);
        }
        let expr = parse_reg_expr(p)?;
        let _ = p.eat(&RegTok::Semi);
        return Ok(RStmt::Expr(expr));
    }
    if matches!(p.peek(), RegTok::LBrace | RegTok::Star) {
        while !matches!(p.peek(), RegTok::Semi | RegTok::Eof) {
            if p.eat(&RegTok::RBrace) { let _ = eat_from_str(p); break; }
            if eat_from_str(p) { break; }
            let _ = p.bump();
        }
        let _ = p.eat(&RegTok::Semi);
        return Ok(RStmt::Block(Vec::new()));
    }
    parse_stmt_inner(p)
}

pub(crate) fn prepend_stmts(mut prefix: Vec<RStmt>, body: Vec<RStmt>) -> Vec<RStmt> {
    if prefix.is_empty() {
        return body;
    }
    prefix.extend(body);
    prefix
}

pub(crate) fn parse_pattern_rich(p: &mut RParser) -> Result<RichPat, JsTrap> {
    parse_pattern_rich_mode(p, false)
}

pub(crate) fn parse_assign_pattern_rich(p: &mut RParser) -> Result<RichPat, JsTrap> {
    parse_pattern_rich_mode(p, true)
}

fn parse_pattern_rich_mode(p: &mut RParser, allow_targets: bool) -> Result<RichPat, JsTrap> {
    if p.eat(&RegTok::LBracket) {
        let mut elems = Vec::new();
        let mut rest = None;
        while !matches!(p.peek(), RegTok::RBracket | RegTok::Eof) {
            if p.eat(&RegTok::Comma) {
                elems.push((RichPat::Hole, None));
                continue;
            }
            if p.eat(&RegTok::Spread) {
                rest = Some(Box::new(parse_pattern_rich_mode(p, allow_targets)?));
                let _ = p.eat(&RegTok::Comma);
                break;
            }
            let sub = parse_pattern_rich_mode(p, allow_targets)?;
            let def = if p.eat(&RegTok::Eq) { Some(parse_assign_expr(p)?) } else { None };
            elems.push((sub, def));
            if !p.eat(&RegTok::Comma) {
                break;
            }
        }
        p.req_tok(&RegTok::RBracket)?;
        return Ok(RichPat::Array { elems, rest });
    }
    if p.eat(&RegTok::LBrace) {
        let mut props = Vec::new();
        let mut rest = None;
        while !matches!(p.peek(), RegTok::RBrace | RegTok::Eof) {
            if p.eat(&RegTok::Spread) {
                rest = Some(Box::new(parse_pattern_rich_mode(p, allow_targets)?));
                let _ = p.eat(&RegTok::Comma);
                break;
            }
            let (key, shorthand) = if p.eat(&RegTok::LBracket) {
                let kexpr = parse_assign_expr(p)?;
                p.req_tok(&RegTok::RBracket)?;
                let pk = match kexpr {
                    RExpr::Str(s) => PatKey::Static(s),
                    RExpr::Num(n) => PatKey::Static(format!("{n}")),
                    RExpr::BigInt(s) => PatKey::Static(s),
                    other => PatKey::Dyn(other),
                };
                (pk, None)
            } else {
                match p.peek().clone() {
                    RegTok::Str(s) => { let _ = p.bump(); (PatKey::Static(s), None) }
                    RegTok::Num(n) => { let _ = p.bump(); (PatKey::Static(format!("{n}")), None) }
                    RegTok::BigInt(s) => { let _ = p.bump(); (PatKey::Static(s), None) }
                    RegTok::Ident(_) | RegTok::Default | RegTok::Of | RegTok::In | RegTok::Async => {
                        let k = p.expect_ident()?;
                        (PatKey::Static(k.clone()), Some(k))
                    }
                    _ => (PatKey::Static(p.expect_prop_name()?), None),
                }
            };
            let sub = if p.eat(&RegTok::Colon) {
                parse_pattern_rich_mode(p, allow_targets)?
            } else if let Some(ident) = shorthand {
                RichPat::Ident(ident)
            } else {
                return Err(JsTrap::ParseError("expected ':' in object pattern".to_string()));
            };
            let def = if p.eat(&RegTok::Eq) { Some(parse_assign_expr(p)?) } else { None };
            props.push((key, sub, def));
            if !p.eat(&RegTok::Comma) {
                break;
            }
        }
        p.req_tok(&RegTok::RBrace)?;
        return Ok(RichPat::Object { props, rest });
    }
    if allow_targets {
        let lhs = crate::reg_parse_expr::parse_postfix(p)?;
        return match to_target(lhs)? {
            RTarget::Var(name) => Ok(RichPat::Ident(name)),
            target => Ok(RichPat::Target(target)),
        };
    }
    Ok(RichPat::Ident(p.expect_ident()?))
}

fn bind_pat_src(p: &mut RParser, init: RExpr, out: &mut Vec<RStmt>) -> String {
    if let RExpr::Ident(ref s) = init {
        if s.starts_with("__") {
            return s.clone();
        }
    }
    let tmp = p.next_tmp("__pat");
    out.push(RStmt::VarDecl { pat: Pattern::Ident(tmp.clone()), is_const: false, init });
    tmp
}

fn apply_pat_default(
    p: &mut RParser,
    raw: RExpr,
    def: Option<RExpr>,
    out: &mut Vec<RStmt>,
) -> RExpr {
    let Some(def_expr) = def else {
        return raw;
    };
    let dtmp = p.next_tmp("__def");
    out.push(RStmt::VarDecl { pat: Pattern::Ident(dtmp.clone()), is_const: false, init: raw });
    RExpr::Ternary {
        cond: Box::new(RExpr::Binary {
            op: RBinOp::StrictEq,
            left: Box::new(RExpr::Ident(dtmp.clone())),
            right: Box::new(RExpr::Undefined),
        }),
        then_e: Box::new(def_expr),
        else_e: Box::new(RExpr::Ident(dtmp)),
    }
}

pub(crate) fn lower_pat(
    p: &mut RParser,
    pat: RichPat,
    is_decl: bool,
    is_const: bool,
    init: RExpr,
    out: &mut Vec<RStmt>,
) {
    lower_pat_scoped(p, pat, is_decl, is_const, false, true, init, out);
}

fn encode_var_name(name: &str, has_init: bool) -> String {
    let tag = if has_init {
        crate::constants::vm_sentinels::PREFIX_VAR1
    } else {
        crate::constants::vm_sentinels::PREFIX_VAR0
    };
    format!("{tag}{name}")
}

fn lower_pat_scoped(
    p: &mut RParser,
    pat: RichPat,
    is_decl: bool,
    is_const: bool,
    is_var: bool,
    has_init: bool,
    init: RExpr,
    out: &mut Vec<RStmt>,
) {
    match pat {
        RichPat::Ident(name) => {
            if is_decl {
                let stored_name = if is_var { encode_var_name(&name, has_init) } else { name };
                out.push(RStmt::VarDecl { pat: Pattern::Ident(stored_name), is_const, init });
            } else {
                out.push(RStmt::Expr(RExpr::Assign {
                    target: RTarget::Var(name),
                    value: Box::new(init),
                }));
            }
        }
        RichPat::Target(target) => {
            out.push(RStmt::Expr(RExpr::Assign {
                target,
                value: Box::new(init),
            }));
        }
        RichPat::Hole => {
            if !matches!(init, RExpr::Ident(_) | RExpr::Undefined) {
                out.push(RStmt::Expr(init));
            }
        }
        RichPat::Array { elems, rest } => {
            let src = bind_pat_src(p, init, out);
            let rest_idx = elems.len();
            for (idx, (sub, def)) in elems.into_iter().enumerate() {
                if matches!(sub, RichPat::Hole) && def.is_none() {
                    continue;
                }
                let raw = RExpr::Index {
                    obj: Box::new(RExpr::Ident(src.clone())),
                    idx: Box::new(RExpr::Num(idx as f64)),
                    optional: false,
                };
                let eff = apply_pat_default(p, raw, def, out);
                lower_pat_scoped(p, sub, is_decl, is_const, is_var, true, eff, out);
            }
            if let Some(rpat) = rest {
                let rinit = RExpr::Call {
                    callee: Box::new(RExpr::Prop {
                        obj: Box::new(RExpr::Ident(src)),
                        prop: "slice".to_string(),
                        optional: false,
                    }),
                    args: vec![RExpr::Num(rest_idx as f64)],
                    optional: false,
                };
                lower_pat_scoped(p, *rpat, is_decl, is_const, is_var, true, rinit, out);
            }
        }
        RichPat::Object { props, rest } => {
            let src = bind_pat_src(p, init, out);
            let has_rest = rest.is_some();
            let mut excl_keys: Vec<PatKey> = Vec::new();
            for (key, sub, def) in props {
                let (raw, tracked) = match key {
                    PatKey::Static(k) => {
                        let r = RExpr::Prop {
                            obj: Box::new(RExpr::Ident(src.clone())),
                            prop: k.clone(),
                            optional: false,
                        };
                        (r, PatKey::Static(k))
                    }
                    PatKey::Dyn(ke) if has_rest => {
                        let ktmp = p.next_tmp("__pk");
                        out.push(RStmt::VarDecl {
                            pat: Pattern::Ident(ktmp.clone()),
                            is_const: false,
                            init: ke,
                        });
                        let r = RExpr::Index {
                            obj: Box::new(RExpr::Ident(src.clone())),
                            idx: Box::new(RExpr::Ident(ktmp.clone())),
                            optional: false,
                        };
                        (r, PatKey::Dyn(RExpr::Ident(ktmp)))
                    }
                    PatKey::Dyn(ke) => {
                        let r = RExpr::Index {
                            obj: Box::new(RExpr::Ident(src.clone())),
                            idx: Box::new(ke),
                            optional: false,
                        };
                        (r, PatKey::Static(String::new()))
                    }
                };
                if has_rest {
                    excl_keys.push(tracked);
                }
                let eff = apply_pat_default(p, raw, def, out);
                lower_pat_scoped(p, sub, is_decl, is_const, is_var, true, eff, out);
            }
            if let Some(rpat) = rest {
                let orest = p.next_tmp("__orest");
                let assign_call = RExpr::Call {
                    callee: Box::new(RExpr::Prop {
                        obj: Box::new(RExpr::Ident("Object".to_string())),
                        prop: "assign".to_string(),
                        optional: false,
                    }),
                    args: vec![RExpr::Object(Vec::new()), RExpr::Ident(src)],
                    optional: false,
                };
                out.push(RStmt::VarDecl {
                    pat: Pattern::Ident(orest.clone()),
                    is_const: false,
                    init: assign_call,
                });
                for ek in excl_keys {
                    let del_target = match ek {
                        PatKey::Static(k) if k != "__proto__" => RExpr::Prop {
                            obj: Box::new(RExpr::Ident(orest.clone())),
                            prop: k,
                            optional: false,
                        },
                        PatKey::Dyn(ke) => RExpr::Index {
                            obj: Box::new(RExpr::Ident(orest.clone())),
                            idx: Box::new(ke),
                            optional: false,
                        },
                        PatKey::Static(_) => continue,
                    };
                    out.push(RStmt::Expr(RExpr::Unary {
                        op: RUnOp::Delete,
                        expr: Box::new(del_target),
                    }));
                }
                lower_pat_scoped(p, *rpat, is_decl, is_const, is_var, true, RExpr::Ident(orest), out);
            }
        }
    }
}

fn parse_var_decl(p: &mut RParser) -> Result<RStmt, JsTrap> {
    let kw = p.bump();
    let is_const = matches!(kw, RegTok::Const);
    let is_var = matches!(kw, RegTok::Var);
    let mut decls = Vec::new();
    loop {
        let pat = parse_pattern_rich(p)?;
        let (init, has_init) = if p.eat(&RegTok::Eq) {
            (parse_assign_expr(p)?, true)
        } else {
            (RExpr::Undefined, false)
        };
        lower_pat_scoped(p, pat, true, is_const, is_var, has_init, init, &mut decls);
        if !p.eat(&RegTok::Comma) {
            break;
        }
    }
    let _ = p.eat(&RegTok::Semi);
    if decls.len() == 1 {
        Ok(decls.pop().unwrap_or(RStmt::Block(Vec::new())))
    } else {
        Ok(RStmt::Seq(decls))
    }
}

fn parse_func_decl(p: &mut RParser, is_async: bool) -> Result<RStmt, JsTrap> {
    p.req_tok(&RegTok::Function)?;
    let _ = p.eat(&RegTok::Star);
    let name = p.expect_ident()?;
    let (params, prologue) = p.parse_params()?;
    let body = prepend_stmts(prologue, p.parse_block()?);
    Ok(RStmt::FuncDecl { name, params, body, is_async })
}

pub(crate) fn parse_class_body(p: &mut RParser) -> Result<(Vec<ClassField>, Vec<ClassMethod>), JsTrap> {
    p.req_tok(&RegTok::LBrace)?;
    let mut fields = Vec::new();
    let mut methods = Vec::new();
    while !matches!(p.peek(), RegTok::RBrace | RegTok::Eof) {
        if p.eat(&RegTok::Semi) {
            continue;
        }
        let is_static = matches!(p.peek(), RegTok::Ident(s) if s == "static")
            && !matches!(p.peek_n(1), RegTok::LParen | RegTok::Eq | RegTok::Semi | RegTok::RBrace);
        if is_static {
            let _ = p.bump();
            if matches!(p.peek(), RegTok::LBrace) {
                let _ = p.parse_block()?;
                continue;
            }
        }
        let is_async = matches!(p.peek(), RegTok::Async)
            && !matches!(p.peek_n(1), RegTok::LParen | RegTok::Eq | RegTok::Semi | RegTok::RBrace);
        if is_async {
            let _ = p.bump();
        }
        let kind = if !matches!(p.peek_n(1), RegTok::LParen | RegTok::Eq | RegTok::Semi | RegTok::RBrace) {
            match p.peek() {
                RegTok::Ident(s) if s == "get" => { let _ = p.bump(); ClassMethodKind::Getter }
                RegTok::Ident(s) if s == "set" => { let _ = p.bump(); ClassMethodKind::Setter }
                _ => ClassMethodKind::Normal,
            }
        } else {
            ClassMethodKind::Normal
        };
        let _ = p.eat(&RegTok::Star);
        let (mname, computed_key) = p.parse_class_prop_key()?;
        if matches!(p.peek(), RegTok::LParen) {
            let (params, prologue) = p.parse_params()?;
            let body = prepend_stmts(prologue, p.parse_block()?);
            methods.push(ClassMethod { name: mname, computed_key, params, body, is_async, is_static, kind });
        } else {
            let init = if p.eat(&RegTok::Eq) { Some(parse_assign_expr(p)?) } else { None };
            let _ = p.eat(&RegTok::Semi);
            fields.push(ClassField { name: mname, init, is_static });
        }
    }
    p.req_tok(&RegTok::RBrace)?;
    Ok((fields, methods))
}

fn parse_class_decl(p: &mut RParser) -> Result<RStmt, JsTrap> {
    p.req_tok(&RegTok::Class)?;
    let name = p.expect_ident()?;
    let ext_expr = if p.eat(&RegTok::Extends) { Some(parse_assign_expr(p)?) } else { None };
    let (fields, methods) = parse_class_body(p)?;
    if let Some(ext) = ext_expr {
        let base_global = RParser::next_cls_base();
        let bind_base = RStmt::Expr(RExpr::Assign {
            target: RTarget::Var(base_global.clone()),
            value: Box::new(ext),
        });
        let cls = RStmt::ClassDecl { name, parent: Some(base_global), fields, methods };
        Ok(RStmt::Seq(vec![bind_base, cls]))
    } else {
        Ok(RStmt::ClassDecl { name, parent: None, fields, methods })
    }
}

fn parse_if(p: &mut RParser) -> Result<RStmt, JsTrap> {
    p.req_tok(&RegTok::If)?;
    p.req_tok(&RegTok::LParen)?;
    let first_cond = parse_reg_expr(p)?;
    p.req_tok(&RegTok::RParen)?;
    let first_then = parse_stmt_or_block(p)?;
    let mut branches = vec![(first_cond, first_then)];
    let mut tail_else = Vec::new();
    while p.eat(&RegTok::Else) {
        if p.eat(&RegTok::If) {
            p.req_tok(&RegTok::LParen)?;
            let cond = parse_reg_expr(p)?;
            p.req_tok(&RegTok::RParen)?;
            let then_b = parse_stmt_or_block(p)?;
            branches.push((cond, then_b));
        } else {
            tail_else = parse_stmt_or_block(p)?;
            break;
        }
    }
    let mut out_else = tail_else;
    for (cond, then_b) in branches.into_iter().rev() {
        out_else = vec![RStmt::If { cond, then_b, else_b: out_else }];
    }
    Ok(out_else.pop().unwrap_or(RStmt::Block(Vec::new())))
}

fn parse_switch(p: &mut RParser) -> Result<RStmt, JsTrap> {
    p.req_tok(&RegTok::Switch)?;
    p.req_tok(&RegTok::LParen)?;
    let disc = parse_reg_expr(p)?;
    p.req_tok(&RegTok::RParen)?;
    p.req_tok(&RegTok::LBrace)?;
    let mut cases = Vec::new();
    while !matches!(p.peek(), RegTok::RBrace | RegTok::Eof) {
        let test = if p.eat(&RegTok::Case) {
            let e = parse_reg_expr(p)?;
            p.req_tok(&RegTok::Colon)?;
            Some(e)
        } else if p.eat(&RegTok::Default) {
            p.req_tok(&RegTok::Colon)?;
            None
        } else {
            return Err(JsTrap::ParseError("expected case or default".to_string()));
        };
        let mut body = Vec::new();
        while !matches!(p.peek(), RegTok::Case | RegTok::Default | RegTok::RBrace | RegTok::Eof) {
            body.push(parse_reg_stmt(p)?);
        }
        cases.push(SwitchCase { test, body });
    }
    p.req_tok(&RegTok::RBrace)?;
    Ok(RStmt::Switch { disc, cases })
}

fn desugar_for_of(
    p: &mut RParser,
    pat: RichPat,
    is_const: bool,
    is_var: bool,
    iter: RExpr,
    body: Vec<RStmt>,
) -> RStmt {
    match pat {
        RichPat::Ident(var) if is_var => {
            let hoist = RStmt::VarDecl {
                pat: Pattern::Ident(encode_var_name(&var, false)),
                is_const: false,
                init: RExpr::Undefined,
            };
            let tmp = p.next_tmp("__for_item");
            let assign = RStmt::Expr(RExpr::Assign {
                target: RTarget::Var(var),
                value: Box::new(RExpr::Ident(tmp.clone())),
            });
            let full = prepend_stmts(vec![assign], body);
            RStmt::Seq(vec![hoist, RStmt::ForOf { var: tmp, iter, body: full }])
        }
        RichPat::Ident(var) => RStmt::ForOf { var, iter, body },
        other => {
            let tmp = p.next_tmp("__for_item");
            let mut full = Vec::with_capacity(body.len().saturating_add(1));
            lower_pat_scoped(p, other, true, is_const, is_var, true, RExpr::Ident(tmp.clone()), &mut full);
            full.extend(body);
            RStmt::ForOf { var: tmp, iter, body: full }
        }
    }
}

fn desugar_for_in(
    p: &mut RParser,
    pat: RichPat,
    is_const: bool,
    is_var: bool,
    obj: RExpr,
    body: Vec<RStmt>,
) -> RStmt {
    match pat {
        RichPat::Ident(var) if is_var => {
            let hoist = RStmt::VarDecl {
                pat: Pattern::Ident(encode_var_name(&var, false)),
                is_const: false,
                init: RExpr::Undefined,
            };
            RStmt::Seq(vec![
                hoist,
                RStmt::ForIn { var, is_decl: false, is_const: false, obj, body },
            ])
        }
        RichPat::Ident(var) => RStmt::ForIn { var, is_decl: true, is_const, obj, body },
        other => {
            let k = p.next_tmp("__for_key");
            let mut pre = Vec::new();
            lower_pat_scoped(p, other, true, is_const, is_var, true, RExpr::Ident(k.clone()), &mut pre);
            RStmt::ForIn { var: k, is_decl: true, is_const, obj, body: prepend_stmts(pre, body) }
        }
    }
}

fn assign_for_lhs(p: &mut RParser, lhs: RExpr, val: RExpr) -> Result<RStmt, JsTrap> {
    if matches!(lhs, RExpr::Array(_) | RExpr::Object(_)) {
        Ok(RStmt::Expr(desugar_destr_assign(p, lhs, val)?))
    } else {
        Ok(RStmt::Expr(RExpr::Assign { target: to_target(lhs)?, value: Box::new(val) }))
    }
}

fn desugar_for_lhs(
    p: &mut RParser,
    is_of: bool,
    lhs: RExpr,
    expr: RExpr,
    body: Vec<RStmt>,
) -> Result<RStmt, JsTrap> {
    let (var, is_decl, body) = if let RExpr::Ident(v) = lhs {
        (v, false, body)
    } else {
        let tmp = p.next_tmp("__for_lhs");
        let assign = assign_for_lhs(p, lhs, RExpr::Ident(tmp.clone()))?;
        (tmp, true, prepend_stmts(vec![assign], body))
    };
    if is_of {
        Ok(RStmt::ForOf { var, iter: expr, body })
    } else {
        Ok(RStmt::ForIn { var, is_decl, is_const: false, obj: expr, body })
    }
}

fn parse_for(p: &mut RParser) -> Result<RStmt, JsTrap> {
    p.req_tok(&RegTok::For)?;
    let _ = p.eat(&RegTok::Await);
    p.req_tok(&RegTok::LParen)?;
    let is_decl = matches!(p.peek(), RegTok::Let | RegTok::Const | RegTok::Var);
    let init = if p.eat(&RegTok::Semi) {
        None
    } else if is_decl {
        let kw = p.bump();
        let is_const = matches!(kw, RegTok::Const);
        let is_var = matches!(kw, RegTok::Var);
        let first_pat = parse_pattern_rich(p)?;
        if p.eat(&RegTok::Of) {
            let iter = parse_reg_expr(p)?;
            p.req_tok(&RegTok::RParen)?;
            let body = parse_stmt_or_block(p)?;
            return Ok(desugar_for_of(p, first_pat, is_const, is_var, iter, body));
        }
        if p.eat(&RegTok::In) {
            let obj = parse_reg_expr(p)?;
            p.req_tok(&RegTok::RParen)?;
            let body = parse_stmt_or_block(p)?;
            return Ok(desugar_for_in(p, first_pat, is_const, is_var, obj, body));
        }
        let mut first_opt = Some(first_pat);
        let mut decls = Vec::new();
        loop {
            let pat = match first_opt.take() {
                Some(fp) => fp,
                None => parse_pattern_rich(p)?,
            };
            let (val, has_init) = if p.eat(&RegTok::Eq) {
                (parse_assign_expr(p)?, true)
            } else {
                (RExpr::Undefined, false)
            };
            lower_pat_scoped(p, pat, true, is_const, is_var, has_init, val, &mut decls);
            if !p.eat(&RegTok::Comma) {
                break;
            }
        }
        p.req_tok(&RegTok::Semi)?;
        let stmt = if decls.len() == 1 {
            decls.pop().unwrap_or(RStmt::Block(Vec::new()))
        } else {
            RStmt::Seq(decls)
        };
        Some(Box::new(stmt))
    } else {
        if matches!(p.peek(), RegTok::LBracket | RegTok::LBrace) {
            let saved = p.pos;
            if let Ok(pat) = parse_assign_pattern_rich(p) {
                if p.eat(&RegTok::Of) {
                    let iter = parse_reg_expr(p)?;
                    p.req_tok(&RegTok::RParen)?;
                    let body = parse_stmt_or_block(p)?;
                    let tmp = p.next_tmp("__for_lhs");
                    let mut pre = Vec::new();
                    lower_pat(p, pat, false, false, RExpr::Ident(tmp.clone()), &mut pre);
                    return Ok(RStmt::ForOf { var: tmp, iter, body: prepend_stmts(pre, body) });
                }
            }
            p.pos = saved;
        }
        let prev_in = p.allow_in;
        p.allow_in = false;
        let lhs_res = parse_reg_expr(p);
        p.allow_in = prev_in;
        let lhs = lhs_res?;
        if p.eat(&RegTok::In) {
            let obj = parse_reg_expr(p)?;
            p.req_tok(&RegTok::RParen)?;
            let body = parse_stmt_or_block(p)?;
            return desugar_for_lhs(p, false, lhs, obj, body);
        }
        if p.eat(&RegTok::Of) {
            let iter = parse_reg_expr(p)?;
            p.req_tok(&RegTok::RParen)?;
            let body = parse_stmt_or_block(p)?;
            return desugar_for_lhs(p, true, lhs, iter, body);
        }
        p.req_tok(&RegTok::Semi)?;
        Some(Box::new(RStmt::Expr(lhs)))
    };
    let cond = if matches!(p.peek(), RegTok::Semi) { None } else { Some(parse_reg_expr(p)?) };
    p.req_tok(&RegTok::Semi)?;
    let step = if matches!(p.peek(), RegTok::RParen) { None } else { Some(parse_reg_expr(p)?) };
    p.req_tok(&RegTok::RParen)?;
    let body = parse_stmt_or_block(p)?;
    Ok(RStmt::For { init, cond, step, body })
}

fn parse_try(p: &mut RParser) -> Result<RStmt, JsTrap> {
    p.req_tok(&RegTok::Try)?;
    let try_b = p.parse_block()?;
    let (has_catch, catch_var, catch_b) = if p.eat(&RegTok::Catch) {
        let (var, catch_pat) = if p.eat(&RegTok::LParen) {
            let pat = parse_pattern_rich(p)?;
            p.req_tok(&RegTok::RParen)?;
            match pat {
                RichPat::Ident(name) => (Some(name), None),
                other => (Some(p.next_tmp("__err")), Some(other)),
            }
        } else {
            (None, None)
        };
        let mut blk = p.parse_block()?;
        if let (Some(ref ev), Some(pat)) = (&var, catch_pat) {
            let mut pre = Vec::new();
            lower_pat(p, pat, true, false, RExpr::Ident(ev.clone()), &mut pre);
            blk = prepend_stmts(pre, blk);
        }
        (true, var, blk)
    } else {
        (false, None, Vec::new())
    };
    let finally_b = if p.eat(&RegTok::Finally) { p.parse_block()? } else { Vec::new() };
    Ok(RStmt::Try { try_b, has_catch, catch_var, catch_b, finally_b })
}

fn parse_stmt_or_block(p: &mut RParser) -> Result<Vec<RStmt>, JsTrap> {
    if matches!(p.peek(), RegTok::LBrace) {
        p.parse_block()
    } else {
        Ok(vec![parse_reg_stmt(p)?])
    }
}
