//! Recursive-descent statement parser for ZeroJS.

use crate::zero_js_ast::{is_forbidden_global, Expr, JsTrap, Parser, Stmt};
use crate::zero_js_expr::parse_expr;
use crate::zero_js_lex::Token;

pub fn parse_stmt(p: &mut Parser) -> Result<Stmt, JsTrap> {
    p.enter_depth()?;
    let res = match p.peek() {
        Token::Let => parse_var_decl(p, false, true),
        Token::Const => parse_var_decl(p, true, true),
        Token::Function => parse_func_decl(p),
        Token::Return => parse_return(p),
        Token::If => parse_if(p),
        Token::While => parse_while(p),
        Token::For => parse_for(p),
        Token::LBrace => p.parse_block().map(Stmt::Block),
        _ => {
            let expr = parse_expr(p)?;
            let _ = p.eat(&Token::Semi);
            Ok(Stmt::Expr(expr))
        }
    };
    p.leave_depth();
    res
}

fn parse_var_decl(p: &mut Parser, is_const: bool, eat_semi: bool) -> Result<Stmt, JsTrap> {
    let _ = p.bump();
    let name = p.expect_ident()?;
    if is_forbidden_global(&name) {
        return Err(JsTrap::DynamicCodeForbidden);
    }
    let init = if p.eat(&Token::Eq) {
        parse_expr(p)?
    } else {
        Expr::Null
    };
    if eat_semi {
        let _ = p.eat(&Token::Semi);
    }
    Ok(Stmt::VarDecl { name, is_const, init })
}

fn parse_func_decl(p: &mut Parser) -> Result<Stmt, JsTrap> {
    let _ = p.bump();
    let name = p.expect_ident()?;
    if is_forbidden_global(&name) {
        return Err(JsTrap::DynamicCodeForbidden);
    }
    let params = p.parse_param_list()?;
    let body = p.parse_block()?;
    Ok(Stmt::FuncDecl { name, params, body })
}

fn parse_return(p: &mut Parser) -> Result<Stmt, JsTrap> {
    let _ = p.bump();
    if matches!(p.peek(), Token::Semi | Token::RBrace | Token::Eof) {
        let _ = p.eat(&Token::Semi);
        return Ok(Stmt::Return(None));
    }
    let expr = parse_expr(p)?;
    let _ = p.eat(&Token::Semi);
    Ok(Stmt::Return(Some(expr)))
}

fn parse_if(p: &mut Parser) -> Result<Stmt, JsTrap> {
    let _ = p.bump();
    p.expect_tok(&Token::LParen)?;
    let cond = parse_expr(p)?;
    p.expect_tok(&Token::RParen)?;
    let then_branch = parse_branch(p)?;
    let else_branch = if p.eat(&Token::Else) {
        parse_branch(p)?
    } else {
        Vec::new()
    };
    Ok(Stmt::If { cond, then_branch, else_branch })
}

fn parse_while(p: &mut Parser) -> Result<Stmt, JsTrap> {
    let _ = p.bump();
    p.expect_tok(&Token::LParen)?;
    let cond = parse_expr(p)?;
    p.expect_tok(&Token::RParen)?;
    let body = parse_branch(p)?;
    Ok(Stmt::While { cond, body })
}

fn parse_for(p: &mut Parser) -> Result<Stmt, JsTrap> {
    let _ = p.bump();
    p.expect_tok(&Token::LParen)?;
    let init = if p.eat(&Token::Semi) {
        None
    } else if matches!(p.peek(), Token::Let) {
        let s = parse_var_decl(p, false, false)?;
        p.expect_tok(&Token::Semi)?;
        Some(Box::new(s))
    } else {
        let e = parse_expr(p)?;
        p.expect_tok(&Token::Semi)?;
        Some(Box::new(Stmt::Expr(e)))
    };
    let cond = if p.eat(&Token::Semi) {
        None
    } else {
        let e = parse_expr(p)?;
        p.expect_tok(&Token::Semi)?;
        Some(e)
    };
    let step = if p.eat(&Token::RParen) {
        None
    } else {
        let e = parse_expr(p)?;
        p.expect_tok(&Token::RParen)?;
        Some(e)
    };
    let body = parse_branch(p)?;
    Ok(Stmt::For { init, cond, step, body })
}

fn parse_branch(p: &mut Parser) -> Result<Vec<Stmt>, JsTrap> {
    if matches!(p.peek(), Token::LBrace) {
        p.parse_block()
    } else {
        Ok(vec![parse_stmt(p)?])
    }
}
