//! Primary literal, template, array, object, and function expression parsers.

use crate::reg_ast::{parse_reg_program, RExpr, RParser, RStmt, TplAst};
use crate::reg_lex::{RegTok, TplPiece};
use crate::reg_parse_expr::parse_reg_expr;
use crate::zero_js_ast::JsTrap;

pub(crate) fn parse_args(p: &mut RParser) -> Result<Vec<RExpr>, JsTrap> {
    p.req_tok(&RegTok::LParen)?;
    let mut args = Vec::new();
    while !matches!(p.peek(), RegTok::RParen | RegTok::Eof) {
        args.push(parse_reg_expr(p)?);
        if !p.eat(&RegTok::Comma) { break; }
    }
    p.req_tok(&RegTok::RParen)?;
    Ok(args)
}

pub(crate) fn parse_primary(p: &mut RParser) -> Result<RExpr, JsTrap> {
    match p.bump() {
        RegTok::Undefined => Ok(RExpr::Undefined),
        RegTok::Null => Ok(RExpr::Null),
        RegTok::True => Ok(RExpr::Bool(true)),
        RegTok::False => Ok(RExpr::Bool(false)),
        RegTok::Num(n) => Ok(RExpr::Num(n)),
        RegTok::Str(s) => Ok(RExpr::Str(s)),
        RegTok::Template(pieces) => parse_tpl_pieces(pieces),
        RegTok::Ident(s) => Ok(RExpr::Ident(s)),
        RegTok::This => Ok(RExpr::This),
        RegTok::Super => {
            if matches!(p.peek(), RegTok::LParen) {
                Ok(RExpr::SuperCall(parse_args(p)?))
            } else if p.eat(&RegTok::Dot) {
                let method = p.expect_ident()?;
                let args = parse_args(p)?;
                Ok(RExpr::SuperMethod { method, args })
            } else {
                Err(JsTrap::ParseError("expected super(...) or super.method(...)".to_string()))
            }
        }
        RegTok::LParen => {
            let e = parse_reg_expr(p)?;
            p.req_tok(&RegTok::RParen)?;
            Ok(e)
        }
        RegTok::LBracket => {
            let mut items = Vec::new();
            while !matches!(p.peek(), RegTok::RBracket | RegTok::Eof) {
                items.push(parse_reg_expr(p)?);
                if !p.eat(&RegTok::Comma) { break; }
            }
            p.req_tok(&RegTok::RBracket)?;
            Ok(RExpr::Array(items))
        }
        RegTok::LBrace => parse_object_lit(p),
        RegTok::Function => {
            if matches!(p.peek(), RegTok::Ident(_)) { let _ = p.bump(); }
            let params = p.parse_params()?;
            let body = p.parse_block()?;
            Ok(RExpr::Func { params, body, is_async: false })
        }
        RegTok::Async => {
            p.req_tok(&RegTok::Function)?;
            if matches!(p.peek(), RegTok::Ident(_)) { let _ = p.bump(); }
            let params = p.parse_params()?;
            let body = p.parse_block()?;
            Ok(RExpr::Func { params, body, is_async: true })
        }
        other => Err(JsTrap::ParseError(format!("unexpected token: {other:?}"))),
    }
}

fn parse_tpl_pieces(pieces: Vec<TplPiece>) -> Result<RExpr, JsTrap> {
    let mut out = Vec::with_capacity(pieces.len());
    for piece in pieces {
        match piece {
            TplPiece::Lit(s) => out.push(TplAst::Lit(s)),
            TplPiece::Expr(code) => {
                let prog = parse_reg_program(&code)?;
                if let Some(RStmt::Expr(e)) = prog.stmts.into_iter().next() {
                    out.push(TplAst::Expr(e));
                } else {
                    out.push(TplAst::Lit(String::new()));
                }
            }
        }
    }
    Ok(RExpr::Template(out))
}

fn parse_object_lit(p: &mut RParser) -> Result<RExpr, JsTrap> {
    let mut entries = Vec::new();
    while !matches!(p.peek(), RegTok::RBrace | RegTok::Eof) {
        let key = match p.bump() {
            RegTok::Ident(s) | RegTok::Str(s) => s,
            RegTok::Num(n) => format!("{n}"),
            other => return Err(JsTrap::ParseError(format!("bad obj key: {other:?}"))),
        };
        let val = if p.eat(&RegTok::Colon) {
            parse_reg_expr(p)?
        } else {
            RExpr::Ident(key.clone())
        };
        entries.push((key, val));
        if !p.eat(&RegTok::Comma) { break; }
    }
    p.req_tok(&RegTok::RBrace)?;
    Ok(RExpr::Object(entries))
}
