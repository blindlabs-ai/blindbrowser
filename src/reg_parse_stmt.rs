//! Statement parser for ZeroJS/ZeroTS V2 (classes, for..of, for..in, switch, try/catch, modules).

use crate::reg_ast::{ClassField, ClassMethod, Pattern, RExpr, RParser, RStmt, SwitchCase};
use crate::reg_lex::RegTok;
use crate::reg_parse_expr::{parse_assign_expr, parse_reg_expr};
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
            let _ = p.bump();
            let _ = p.bump();
            parse_stmt_inner(p)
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
            if p.eat(&RegTok::Semi) || matches!(p.peek(), RegTok::RBrace | RegTok::Eof) {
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
        RegTok::Break => {
            let _ = p.bump();
            if matches!(p.peek(), RegTok::Ident(_))
                && matches!(p.peek_n(1), RegTok::Semi | RegTok::RBrace)
            {
                let _ = p.bump();
            }
            let _ = p.eat(&RegTok::Semi);
            Ok(RStmt::Break)
        }
        RegTok::Continue => {
            let _ = p.bump();
            if matches!(p.peek(), RegTok::Ident(_))
                && matches!(p.peek_n(1), RegTok::Semi | RegTok::RBrace)
            {
                let _ = p.bump();
            }
            let _ = p.eat(&RegTok::Semi);
            Ok(RStmt::Continue)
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
        RegTok::LBrace
            | RegTok::Star
            | RegTok::Default
            | RegTok::Let
            | RegTok::Const
            | RegTok::Var
            | RegTok::Function
            | RegTok::Class
            | RegTok::Async
    )
}

fn skip_import_decl(p: &mut RParser) -> Result<RStmt, JsTrap> {
    let _ = p.bump();
    if matches!(p.peek(), RegTok::Str(_)) {
        let _ = p.bump();
        let _ = p.eat(&RegTok::Semi);
        return Ok(RStmt::Block(Vec::new()));
    }
    while !matches!(p.peek(), RegTok::Semi | RegTok::Eof) {
        if matches!(p.peek(), RegTok::Ident(s) if s == "from") {
            let _ = p.bump();
            if matches!(p.peek(), RegTok::Str(_)) {
                let _ = p.bump();
            }
            break;
        }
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
            if p.eat(&RegTok::RBrace) {
                if matches!(p.peek(), RegTok::Ident(s) if s == "from") {
                    let _ = p.bump();
                    if matches!(p.peek(), RegTok::Str(_)) {
                        let _ = p.bump();
                    }
                }
                break;
            }
            if matches!(p.peek(), RegTok::Ident(s) if s == "from") {
                let _ = p.bump();
                if matches!(p.peek(), RegTok::Str(_)) {
                    let _ = p.bump();
                }
                break;
            }
            let _ = p.bump();
        }
        let _ = p.eat(&RegTok::Semi);
        return Ok(RStmt::Block(Vec::new()));
    }
    parse_stmt_inner(p)
}

fn parse_pattern(p: &mut RParser) -> Result<Pattern, JsTrap> {
    if p.eat(&RegTok::LBracket) {
        let mut names = Vec::new();
        while !matches!(p.peek(), RegTok::RBracket | RegTok::Eof) {
            if p.eat(&RegTok::Comma) {
                names.push(format!("__elide{}", names.len()));
                continue;
            }
            let _ = p.eat(&RegTok::Spread);
            names.push(p.expect_ident()?);
            if p.eat(&RegTok::Eq) {
                let _ = parse_assign_expr(p)?;
            }
            if !p.eat(&RegTok::Comma) {
                break;
            }
        }
        p.req_tok(&RegTok::RBracket)?;
        return Ok(Pattern::Array(names));
    }
    if p.eat(&RegTok::LBrace) {
        let mut pairs = Vec::new();
        while !matches!(p.peek(), RegTok::RBrace | RegTok::Eof) {
            let _ = p.eat(&RegTok::Spread);
            let key = p.expect_prop_name()?;
            let alias = if p.eat(&RegTok::Colon) { p.expect_ident()? } else { key.clone() };
            if p.eat(&RegTok::Eq) {
                let _ = parse_assign_expr(p)?;
            }
            pairs.push((key, alias));
            if !p.eat(&RegTok::Comma) {
                break;
            }
        }
        p.req_tok(&RegTok::RBrace)?;
        return Ok(Pattern::Object(pairs));
    }
    Ok(Pattern::Ident(p.expect_ident()?))
}

fn parse_var_decl(p: &mut RParser) -> Result<RStmt, JsTrap> {
    let is_const = matches!(p.bump(), RegTok::Const);
    let mut decls = Vec::new();
    loop {
        let pat = parse_pattern(p)?;
        let init = if p.eat(&RegTok::Eq) { parse_assign_expr(p)? } else { RExpr::Undefined };
        decls.push(RStmt::VarDecl { pat, is_const, init });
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
    let params = p.parse_params()?;
    let body = p.parse_block()?;
    Ok(RStmt::FuncDecl { name, params, body, is_async })
}

fn parse_class_decl(p: &mut RParser) -> Result<RStmt, JsTrap> {
    p.req_tok(&RegTok::Class)?;
    let name = p.expect_ident()?;
    let parent = if p.eat(&RegTok::Extends) {
        let base = p.expect_ident()?;
        while p.eat(&RegTok::Dot) {
            let _ = p.expect_prop_name()?;
        }
        Some(base)
    } else {
        None
    };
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
        }
        let is_async = matches!(p.peek(), RegTok::Async)
            && !matches!(p.peek_n(1), RegTok::LParen | RegTok::Eq | RegTok::Semi | RegTok::RBrace);
        if is_async {
            let _ = p.bump();
        }
        let is_accessor = matches!(p.peek(), RegTok::Ident(s) if s == "get" || s == "set")
            && !matches!(p.peek_n(1), RegTok::LParen | RegTok::Eq | RegTok::Semi | RegTok::RBrace);
        if is_accessor {
            let _ = p.bump();
        }
        let _ = p.eat(&RegTok::Star);
        let mname = p.expect_prop_name()?;
        if matches!(p.peek(), RegTok::LParen) {
            let params = p.parse_params()?;
            let body = p.parse_block()?;
            methods.push(ClassMethod { name: mname, params, body, is_async, is_static });
        } else {
            let init = if p.eat(&RegTok::Eq) { Some(parse_assign_expr(p)?) } else { None };
            let _ = p.eat(&RegTok::Semi);
            fields.push(ClassField { name: mname, init, is_static });
        }
    }
    p.req_tok(&RegTok::RBrace)?;
    Ok(RStmt::ClassDecl { name, parent, fields, methods })
}

fn parse_if(p: &mut RParser) -> Result<RStmt, JsTrap> {
    p.req_tok(&RegTok::If)?;
    p.req_tok(&RegTok::LParen)?;
    let cond = parse_reg_expr(p)?;
    p.req_tok(&RegTok::RParen)?;
    let then_b = parse_stmt_or_block(p)?;
    let else_b = if p.eat(&RegTok::Else) { parse_stmt_or_block(p)? } else { Vec::new() };
    Ok(RStmt::If { cond, then_b, else_b })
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

fn desugar_for_of(pat: Pattern, is_const: bool, iter: RExpr, body: Vec<RStmt>) -> RStmt {
    match pat {
        Pattern::Ident(var) => RStmt::ForOf { var, iter, body },
        other => {
            let tmp = "__for_item".to_string();
            let mut full = Vec::with_capacity(body.len().saturating_add(1));
            full.push(RStmt::VarDecl { pat: other, is_const, init: RExpr::Ident(tmp.clone()) });
            full.extend(body);
            RStmt::ForOf { var: tmp, iter, body: full }
        }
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
        let is_const = matches!(p.bump(), RegTok::Const);
        let first_pat = parse_pattern(p)?;
        if p.eat(&RegTok::Of) {
            let iter = parse_reg_expr(p)?;
            p.req_tok(&RegTok::RParen)?;
            let body = parse_stmt_or_block(p)?;
            return Ok(desugar_for_of(first_pat, is_const, iter, body));
        }
        if p.eat(&RegTok::In) {
            let obj = parse_reg_expr(p)?;
            p.req_tok(&RegTok::RParen)?;
            let body = parse_stmt_or_block(p)?;
            let var = match first_pat {
                Pattern::Ident(v) => v,
                _ => "__for_key".to_string(),
            };
            return Ok(RStmt::ForIn { var, is_decl: true, is_const, obj, body });
        }
        let first_init = if p.eat(&RegTok::Eq) { parse_assign_expr(p)? } else { RExpr::Undefined };
        let mut decls = vec![RStmt::VarDecl { pat: first_pat, is_const, init: first_init }];
        while p.eat(&RegTok::Comma) {
            let pat = parse_pattern(p)?;
            let val = if p.eat(&RegTok::Eq) { parse_assign_expr(p)? } else { RExpr::Undefined };
            decls.push(RStmt::VarDecl { pat, is_const, init: val });
        }
        p.req_tok(&RegTok::Semi)?;
        let stmt = if decls.len() == 1 {
            decls.pop().unwrap_or(RStmt::Block(Vec::new()))
        } else {
            RStmt::Seq(decls)
        };
        Some(Box::new(stmt))
    } else if matches!(p.peek(), RegTok::Ident(_)) && matches!(p.peek_n(1), RegTok::In | RegTok::Of) {
        let var = p.expect_ident()?;
        if p.eat(&RegTok::In) {
            let obj = parse_reg_expr(p)?;
            p.req_tok(&RegTok::RParen)?;
            let body = parse_stmt_or_block(p)?;
            return Ok(RStmt::ForIn { var, is_decl: false, is_const: false, obj, body });
        }
        p.req_tok(&RegTok::Of)?;
        let iter = parse_reg_expr(p)?;
        p.req_tok(&RegTok::RParen)?;
        let body = parse_stmt_or_block(p)?;
        return Ok(RStmt::ForOf { var, iter, body });
    } else {
        let e = parse_reg_expr(p)?;
        p.req_tok(&RegTok::Semi)?;
        Some(Box::new(RStmt::Expr(e)))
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
    let (catch_var, catch_b) = if p.eat(&RegTok::Catch) {
        let var = if p.eat(&RegTok::LParen) {
            let name = p.expect_ident()?;
            p.req_tok(&RegTok::RParen)?;
            Some(name)
        } else {
            None
        };
        (var, p.parse_block()?)
    } else {
        (None, Vec::new())
    };
    let finally_b = if p.eat(&RegTok::Finally) { p.parse_block()? } else { Vec::new() };
    Ok(RStmt::Try { try_b, catch_var, catch_b, finally_b })
}

fn parse_stmt_or_block(p: &mut RParser) -> Result<Vec<RStmt>, JsTrap> {
    if matches!(p.peek(), RegTok::LBrace) {
        p.parse_block()
    } else {
        Ok(vec![parse_reg_stmt(p)?])
    }
}
