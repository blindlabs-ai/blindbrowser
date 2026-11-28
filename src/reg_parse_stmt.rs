//! Statement parser for ZeroJS/ZeroTS V2 (classes, for..of, switch, try/catch, destructuring).

use crate::reg_ast::{ClassMethod, Pattern, RExpr, RParser, RStmt, SwitchCase};
use crate::reg_lex::RegTok;
use crate::reg_parse_expr::parse_reg_expr;
use crate::zero_js_ast::JsTrap;

pub fn parse_reg_stmt(p: &mut RParser) -> Result<RStmt, JsTrap> {
    p.enter()?;
    let res = parse_stmt_inner(p);
    p.leave();
    res
}

fn parse_stmt_inner(p: &mut RParser) -> Result<RStmt, JsTrap> {
    match p.peek() {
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
        RegTok::Break => { let _ = p.bump(); let _ = p.eat(&RegTok::Semi); Ok(RStmt::Break) }
        RegTok::Continue => { let _ = p.bump(); let _ = p.eat(&RegTok::Semi); Ok(RStmt::Continue) }
        RegTok::LBrace => Ok(RStmt::Block(p.parse_block()?)),
        RegTok::Semi => { let _ = p.bump(); Ok(RStmt::Block(Vec::new())) }
        _ => {
            let expr = parse_reg_expr(p)?;
            let _ = p.eat(&RegTok::Semi);
            Ok(RStmt::Expr(expr))
        }
    }
}

fn parse_pattern(p: &mut RParser) -> Result<Pattern, JsTrap> {
    if p.eat(&RegTok::LBracket) {
        let mut names = Vec::new();
        while !matches!(p.peek(), RegTok::RBracket | RegTok::Eof) {
            names.push(p.expect_ident()?);
            if !p.eat(&RegTok::Comma) { break; }
        }
        p.req_tok(&RegTok::RBracket)?;
        return Ok(Pattern::Array(names));
    }
    if p.eat(&RegTok::LBrace) {
        let mut pairs = Vec::new();
        while !matches!(p.peek(), RegTok::RBrace | RegTok::Eof) {
            let key = p.expect_ident()?;
            let alias = if p.eat(&RegTok::Colon) { p.expect_ident()? } else { key.clone() };
            pairs.push((key, alias));
            if !p.eat(&RegTok::Comma) { break; }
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
        let init = if p.eat(&RegTok::Eq) { parse_reg_expr(p)? } else { RExpr::Undefined };
        decls.push(RStmt::VarDecl { pat, is_const, init });
        if !p.eat(&RegTok::Comma) { break; }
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
    let name = p.expect_ident()?;
    let params = p.parse_params()?;
    let body = p.parse_block()?;
    Ok(RStmt::FuncDecl { name, params, body, is_async })
}

fn parse_class_decl(p: &mut RParser) -> Result<RStmt, JsTrap> {
    p.req_tok(&RegTok::Class)?;
    let name = p.expect_ident()?;
    let parent = if p.eat(&RegTok::Extends) { Some(p.expect_ident()?) } else { None };
    p.req_tok(&RegTok::LBrace)?;
    let mut methods = Vec::new();
    while !matches!(p.peek(), RegTok::RBrace | RegTok::Eof) {
        if p.eat(&RegTok::Semi) { continue; }
        let is_async = matches!(p.peek(), RegTok::Async) && !matches!(p.peek_n(1), RegTok::LParen);
        if is_async { let _ = p.bump(); }
        let mname = p.expect_ident()?;
        if matches!(p.peek(), RegTok::LParen) {
            let params = p.parse_params()?;
            let body = p.parse_block()?;
            methods.push(ClassMethod { name: mname, params, body, is_async });
        } else {
            if p.eat(&RegTok::Eq) { let _ = parse_reg_expr(p)?; }
            let _ = p.eat(&RegTok::Semi);
        }
    }
    p.req_tok(&RegTok::RBrace)?;
    Ok(RStmt::ClassDecl { name, parent, methods })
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

fn parse_for(p: &mut RParser) -> Result<RStmt, JsTrap> {
    p.req_tok(&RegTok::For)?;
    p.req_tok(&RegTok::LParen)?;
    let is_decl = matches!(p.peek(), RegTok::Let | RegTok::Const | RegTok::Var);
    if is_decl && matches!(p.peek_n(2), RegTok::Of) {
        let _ = p.bump();
        let var = p.expect_ident()?;
        p.req_tok(&RegTok::Of)?;
        let iter = parse_reg_expr(p)?;
        p.req_tok(&RegTok::RParen)?;
        let body = parse_stmt_or_block(p)?;
        return Ok(RStmt::ForOf { var, iter, body });
    }
    let init = if p.eat(&RegTok::Semi) {
        None
    } else if is_decl {
        Some(Box::new(parse_var_decl(p)?))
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
