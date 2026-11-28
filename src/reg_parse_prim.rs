//! Primary literal, template, array, object, and function expression parsers.

use crate::reg_ast::{parse_reg_program, RExpr, RParser, RStmt, TplAst};
use crate::reg_lex::{RegTok, TplPiece};
use crate::reg_parse_expr::{parse_assign_expr, parse_reg_expr};
use crate::zero_js_ast::JsTrap;

pub(crate) fn parse_args(p: &mut RParser) -> Result<Vec<RExpr>, JsTrap> {
    p.req_tok(&RegTok::LParen)?;
    let mut args = Vec::new();
    while !matches!(p.peek(), RegTok::RParen | RegTok::Eof) {
        let _ = p.eat(&RegTok::Spread);
        args.push(parse_assign_expr(p)?);
        if !p.eat(&RegTok::Comma) {
            break;
        }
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
        RegTok::Regex(pattern, flags) => Ok(RExpr::Regex { pattern, flags }),
        RegTok::Template(pieces) => parse_tpl_pieces(pieces),
        RegTok::Ident(s) => Ok(RExpr::Ident(s)),
        RegTok::PrivateIdent(s) => Ok(RExpr::Ident(s)),
        RegTok::This => Ok(RExpr::This),
        RegTok::Super => {
            if matches!(p.peek(), RegTok::LParen) {
                Ok(RExpr::SuperCall(parse_args(p)?))
            } else if p.eat(&RegTok::Dot) {
                let method = p.expect_prop_name()?;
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
                if p.eat(&RegTok::Comma) {
                    items.push(RExpr::Undefined);
                    continue;
                }
                let _ = p.eat(&RegTok::Spread);
                items.push(parse_assign_expr(p)?);
                if !p.eat(&RegTok::Comma) {
                    break;
                }
            }
            p.req_tok(&RegTok::RBracket)?;
            Ok(RExpr::Array(items))
        }
        RegTok::LBrace => parse_object_lit(p),
        RegTok::Function => {
            let _ = p.eat(&RegTok::Star);
            if matches!(p.peek(), RegTok::Ident(_)) {
                let _ = p.bump();
            }
            let params = p.parse_params()?;
            let body = p.parse_block()?;
            Ok(RExpr::Func { params, body, is_async: false })
        }
        RegTok::Async => {
            if p.eat(&RegTok::Function) {
                let _ = p.eat(&RegTok::Star);
                if matches!(p.peek(), RegTok::Ident(_)) {
                    let _ = p.bump();
                }
                let params = p.parse_params()?;
                let body = p.parse_block()?;
                Ok(RExpr::Func { params, body, is_async: true })
            } else {
                Ok(RExpr::Ident("async".to_string()))
            }
        }
        RegTok::Class => {
            if matches!(p.peek(), RegTok::Ident(_)) {
                let _ = p.bump();
            }
            if p.eat(&RegTok::Extends) {
                let _ = parse_assign_expr(p)?;
            }
            let _ = p.parse_block()?;
            Ok(RExpr::Func { params: Vec::new(), body: Vec::new(), is_async: false })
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
        if p.eat(&RegTok::Spread) {
            let spread_e = parse_assign_expr(p)?;
            entries.push(("__spread__".to_string(), spread_e));
            if !p.eat(&RegTok::Comma) {
                break;
            }
            continue;
        }
        let is_async = matches!(p.peek(), RegTok::Async)
            && !matches!(p.peek_n(1), RegTok::Colon | RegTok::Comma | RegTok::RBrace | RegTok::LParen);
        if is_async {
            let _ = p.bump();
        }
        let is_accessor = matches!(p.peek(), RegTok::Ident(s) if s == "get" || s == "set")
            && !matches!(p.peek_n(1), RegTok::Colon | RegTok::Comma | RegTok::RBrace | RegTok::LParen);
        if is_accessor {
            let _ = p.bump();
        }
        let _ = p.eat(&RegTok::Star);
        let key = if p.eat(&RegTok::LBracket) {
            let k_expr = parse_assign_expr(p)?;
            p.req_tok(&RegTok::RBracket)?;
            match k_expr {
                RExpr::Str(s) => s,
                RExpr::Num(n) => format!("{n}"),
                _ => "__computed__".to_string(),
            }
        } else {
            match p.peek().clone() {
                RegTok::Str(s) => {
                    let _ = p.bump();
                    s
                }
                RegTok::Num(n) => {
                    let _ = p.bump();
                    format!("{n}")
                }
                _ => p.expect_prop_name()?,
            }
        };
        let val = if p.eat(&RegTok::Colon) {
            parse_assign_expr(p)?
        } else if matches!(p.peek(), RegTok::LParen) {
            let params = p.parse_params()?;
            let body = p.parse_block()?;
            RExpr::Func { params, body, is_async }
        } else {
            RExpr::Ident(key.clone())
        };
        entries.push((key, val));
        if !p.eat(&RegTok::Comma) {
            break;
        }
    }
    p.req_tok(&RegTok::RBrace)?;
    Ok(RExpr::Object(entries))
}
