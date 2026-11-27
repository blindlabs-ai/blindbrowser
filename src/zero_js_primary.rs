//! Primary expression parser for ZeroJS (literals, arrays, objects, functions, arrows).

use crate::zero_js_ast::{is_forbidden_prop, Expr, JsTrap, Parser, Stmt};
use crate::zero_js_expr::parse_expr;
use crate::zero_js_lex::Token;

pub fn parse_primary(p: &mut Parser) -> Result<Expr, JsTrap> {
    p.enter_depth()?;
    let res = match p.peek().clone() {
        Token::Null => {
            let _ = p.bump();
            Ok(Expr::Null)
        }
        Token::True => {
            let _ = p.bump();
            Ok(Expr::Bool(true))
        }
        Token::False => {
            let _ = p.bump();
            Ok(Expr::Bool(false))
        }
        Token::Num(n) => {
            let _ = p.bump();
            Ok(Expr::Num(n))
        }
        Token::Str(s) => {
            let _ = p.bump();
            Ok(Expr::Str(s))
        }
        Token::Ident(name) => {
            let _ = p.bump();
            if p.eat(&Token::Arrow) {
                let body = parse_arrow_body(p)?;
                Ok(Expr::Func { params: vec![name], body })
            } else {
                Ok(Expr::Ident(name))
            }
        }
        Token::Function => {
            let _ = p.bump();
            let params = p.parse_param_list()?;
            let body = p.parse_block()?;
            Ok(Expr::Func { params, body })
        }
        Token::LBracket => parse_array(p),
        Token::LBrace => parse_object(p),
        Token::LParen => parse_paren_or_arrow(p),
        other => Err(JsTrap::ParseError(format!("unexpected token: {other:?}"))),
    };
    p.leave_depth();
    res
}

fn parse_array(p: &mut Parser) -> Result<Expr, JsTrap> {
    let _ = p.bump();
    let mut items = Vec::new();
    while !matches!(p.peek(), Token::RBracket | Token::Eof) {
        items.push(parse_expr(p)?);
        if !p.eat(&Token::Comma) {
            break;
        }
    }
    p.expect_tok(&Token::RBracket)?;
    Ok(Expr::Array(items))
}

fn parse_object(p: &mut Parser) -> Result<Expr, JsTrap> {
    let _ = p.bump();
    let mut fields = Vec::new();
    while !matches!(p.peek(), Token::RBrace | Token::Eof) {
        let key = match p.bump() {
            Token::Ident(k) | Token::Str(k) => k,
            other => return Err(JsTrap::ParseError(format!("expected object key, got {other:?}"))),
        };
        if is_forbidden_prop(&key) {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        p.expect_tok(&Token::Colon)?;
        let val = parse_expr(p)?;
        fields.push((key, val));
        if !p.eat(&Token::Comma) {
            break;
        }
    }
    p.expect_tok(&Token::RBrace)?;
    Ok(Expr::Object(fields))
}

fn parse_paren_or_arrow(p: &mut Parser) -> Result<Expr, JsTrap> {
    let saved = p.pos;
    if let Ok(params) = p.parse_param_list() {
        if p.eat(&Token::Arrow) {
            let body = parse_arrow_body(p)?;
            return Ok(Expr::Func { params, body });
        }
    }
    p.pos = saved;
    p.expect_tok(&Token::LParen)?;
    let inner = parse_expr(p)?;
    p.expect_tok(&Token::RParen)?;
    Ok(inner)
}

fn parse_arrow_body(p: &mut Parser) -> Result<Vec<Stmt>, JsTrap> {
    if matches!(p.peek(), Token::LBrace) {
        p.parse_block()
    } else {
        Ok(vec![Stmt::Return(Some(parse_expr(p)?))])
    }
}
