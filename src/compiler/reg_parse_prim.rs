//! Primary literal, template, array, object, and function expression parsers.

use crate::reg_ast::{RExpr, RParser, RStmt, TplAst};
use crate::reg_lex::{RegTok, TplPiece};
use crate::reg_parse_expr::{parse_assign_expr, parse_reg_expr_in};
use crate::reg_parse_stmt::parse_class_body;
use crate::zero_js_ast::JsTrap;

pub(crate) fn parse_args(p: &mut RParser) -> Result<Vec<RExpr>, JsTrap> {
    p.req_tok(&RegTok::LParen)?;
    p.with_in(|p| {
        let mut args = Vec::new();
        while !matches!(p.peek(), RegTok::RParen | RegTok::Eof) {
            let is_spread = p.eat(&RegTok::Spread);
            let expr = parse_assign_expr(p)?;
            args.push(if is_spread { RExpr::Spread(Box::new(expr)) } else { expr });
            if !p.eat(&RegTok::Comma) {
                break;
            }
        }
        p.req_tok(&RegTok::RParen)?;
        Ok(args)
    })
}

fn finish_super_member(p: &mut RParser, method: String) -> Result<RExpr, JsTrap> {
    if matches!(p.peek(), RegTok::LParen) {
        Ok(RExpr::SuperMethod { method, args: parse_args(p)? })
    } else {
        Ok(RExpr::SuperMethod {
            method: format!("{}{method}", crate::constants::vm_sentinels::PREFIX_PROP),
            args: Vec::new(),
        })
    }
}

pub(crate) fn parse_primary(p: &mut RParser) -> Result<RExpr, JsTrap> {
    match p.bump() {
        RegTok::Undefined => Ok(RExpr::Ident("undefined".to_string())),
        RegTok::Null => Ok(RExpr::Null),
        RegTok::True => Ok(RExpr::Bool(true)),
        RegTok::False => Ok(RExpr::Bool(false)),
        RegTok::Num(n) => Ok(RExpr::Num(n)),
        RegTok::BigInt(s) => Ok(RExpr::BigInt(s)),
        RegTok::Str(s) => Ok(RExpr::Str(s)),
        RegTok::Regex(pattern, flags) => Ok(RExpr::Regex { pattern, flags }),
        RegTok::Template(pieces) => parse_tpl_pieces(p, pieces),
        RegTok::Ident(s) => Ok(RExpr::Ident(s)),
        RegTok::PrivateIdent(s) => {
            Err(JsTrap::ParseError(format!("unexpected private identifier {s}")))
        }
        RegTok::Of => Ok(RExpr::Ident("of".to_string())),
        RegTok::This => Ok(RExpr::This),
        RegTok::Super => {
            if matches!(p.peek(), RegTok::LParen) {
                Ok(RExpr::SuperCall(parse_args(p)?))
            } else if p.eat(&RegTok::Dot) {
                let method = p.expect_prop_name()?;
                finish_super_member(p, method)
            } else if p.eat(&RegTok::LBracket) {
                let idx = parse_reg_expr_in(p)?;
                p.req_tok(&RegTok::RBracket)?;
                let key = match &idx {
                    RExpr::Str(s) => Some(s.clone()),
                    RExpr::Num(n) => Some(format!("{n}")),
                    RExpr::BigInt(s) => Some(s.clone()),
                    _ => None,
                };
                if let Some(method) = key {
                    finish_super_member(p, method)
                } else {
                    Ok(RExpr::Index {
                        obj: Box::new(RExpr::This),
                        idx: Box::new(idx),
                        optional: false,
                    })
                }
            } else {
                Ok(RExpr::This)
            }
        }
        RegTok::LParen => {
            let e = parse_reg_expr_in(p)?;
            p.req_tok(&RegTok::RParen)?;
            Ok(e)
        }
        RegTok::LBracket => {
            p.with_in(|p| {
                let mut items = Vec::new();
                while !matches!(p.peek(), RegTok::RBracket | RegTok::Eof) {
                    if p.eat(&RegTok::Comma) {
                        items.push(RExpr::Hole);
                        continue;
                    }
                    let is_spread = p.eat(&RegTok::Spread);
                    let expr = parse_assign_expr(p)?;
                    items.push(if is_spread { RExpr::Spread(Box::new(expr)) } else { expr });
                    if !p.eat(&RegTok::Comma) {
                        break;
                    }
                }
                p.req_tok(&RegTok::RBracket)?;
                Ok(RExpr::Array(items))
            })
        }
        RegTok::LBrace => p.with_in(parse_object_lit),
        RegTok::Function => {
            let is_generator = p.eat(&RegTok::Star);
            let opt_name = if RParser::is_ident_tok(p.peek()) {
                Some(p.expect_ident()?)
            } else {
                None
            };
            let (params, body) = p.with_generator(is_generator, |p| {
                super::reg_syntax_laws::parse_checked_func(p, false)
            })?;
            Ok(RExpr::Func {
                name: opt_name, params, body, is_async: false, is_generator, is_arrow: false,
            })
        }
        RegTok::Async => {
            if p.eat(&RegTok::Function) {
                let is_generator = p.eat(&RegTok::Star);
                let opt_name = if RParser::is_ident_tok(p.peek()) {
                    Some(p.expect_ident()?)
                } else {
                    None
                };
                let (params, body) = p.with_generator(is_generator, |p| {
                    super::reg_syntax_laws::parse_checked_func(p, false)
                })?;
                Ok(RExpr::Func {
                    name: opt_name, params, body, is_async: true, is_generator, is_arrow: false,
                })
            } else {
                Ok(RExpr::Ident("async".to_string()))
            }
        }
        RegTok::Class => {
            let opt_name = if RParser::is_ident_tok(p.peek()) {
                Some(p.expect_ident()?)
            } else {
                None
            };
            let ext_expr = if p.eat(&RegTok::Extends) {
                Some(parse_assign_expr(p)?)
            } else {
                None
            };
            let (fields, methods) = parse_class_body(p)?;
            let cls_name = opt_name.unwrap_or_else(|| p.next_tmp("__cls"));
            if let Some(ext) = ext_expr {
                let cb_param = p.next_tmp("__cb");
                let body = vec![
                    RStmt::ClassDecl {
                        name: cls_name.clone(),
                        parent: Some(RExpr::Ident(cb_param.clone())),
                        fields,
                        methods,
                    },
                    RStmt::Return(Some(RExpr::Ident(cls_name))),
                ];
                Ok(RExpr::Call {
                    callee: Box::new(RExpr::Func {
                        name: None,
                        params: vec![cb_param],
                        body,
                        is_async: false,
                        is_generator: false,
                        is_arrow: false,
                    }),
                    args: vec![ext],
                    optional: false,
                })
            } else {
                let body = vec![
                    RStmt::ClassDecl {
                        name: cls_name.clone(),
                        parent: None,
                        fields,
                        methods,
                    },
                    RStmt::Return(Some(RExpr::Ident(cls_name))),
                ];
                Ok(RExpr::Call {
                    callee: Box::new(RExpr::Func {
                        name: None,
                        params: Vec::new(),
                        body,
                        is_async: false,
                        is_generator: false,
                        is_arrow: false,
                    }),
                    args: Vec::new(),
                    optional: false,
                })
            }
        }
        other => Err(JsTrap::ParseError(format!("unexpected token: {other:?}"))),
    }
}

pub(crate) fn split_tagged_template(p: &mut RParser, pieces: Vec<TplPiece>) -> Result<Vec<RExpr>, JsTrap> {
    let mut cooked = Vec::new();
    let mut raw = Vec::new();
    let mut vals = Vec::new();
    let mut cur_cooked = String::new();
    let mut cur_raw = String::new();
    for piece in pieces {
        match piece {
            TplPiece::Lit { cooked: c, raw: r } => {
                cur_cooked.push_str(&c);
                cur_raw.push_str(&r);
            }
            TplPiece::Expr(code) => {
                cooked.push(std::mem::take(&mut cur_cooked));
                raw.push(std::mem::take(&mut cur_raw));
                vals.push(p.parse_sub_expr_in_ctx(&code)?);
            }
        }
    }
    cooked.push(cur_cooked);
    raw.push(cur_raw);
    let mut args = Vec::with_capacity(vals.len().saturating_add(1));
    args.push(RExpr::TaggedStrings { cooked, raw });
    args.extend(vals);
    Ok(args)
}

fn parse_tpl_pieces(p: &mut RParser, pieces: Vec<TplPiece>) -> Result<RExpr, JsTrap> {
    let mut out = Vec::with_capacity(pieces.len());
    for piece in pieces {
        match piece {
            TplPiece::Lit { cooked, .. } => {
                if !cooked.is_empty() {
                    out.push(TplAst::Lit(cooked));
                }
            }
            TplPiece::Expr(code) => {
                out.push(TplAst::Expr(p.parse_sub_expr_in_ctx(&code)?));
            }
        }
    }
    Ok(RExpr::Template(out))
}

fn dyn_set_stmt(idx: RExpr, val: RExpr) -> RStmt {
    let def_fn = RExpr::Prop {
        obj: Box::new(RExpr::Ident("Object".to_string())),
        prop: "defineProperty".to_string(),
        optional: false,
    };
    let desc = RExpr::Object(vec![
        ("value".to_string(), val),
        ("writable".to_string(), RExpr::Bool(true)),
        ("enumerable".to_string(), RExpr::Bool(true)),
        ("configurable".to_string(), RExpr::Bool(true)),
    ]);
    RStmt::Expr(RExpr::Call {
        callee: Box::new(def_fn),
        args: vec![RExpr::Ident("__co".to_string()), idx, desc],
        optional: false,
    })
}

fn parse_object_lit(p: &mut RParser) -> Result<RExpr, JsTrap> {
    let mut entries = Vec::new();
    let mut dyn_stmts: Vec<RStmt> = Vec::new();
    while !matches!(p.peek(), RegTok::RBrace | RegTok::Eof) {
        if p.eat(&RegTok::Spread) {
            let spread_e = parse_assign_expr(p)?;
            if dyn_stmts.is_empty() {
                entries.push(("__spread__".to_string(), spread_e));
            } else {
                let assign_fn = RExpr::Prop {
                    obj: Box::new(RExpr::Ident("Object".to_string())),
                    prop: "assign".to_string(),
                    optional: false,
                };
                dyn_stmts.push(RStmt::Expr(RExpr::Call {
                    callee: Box::new(assign_fn),
                    args: vec![RExpr::Ident("__co".to_string()), spread_e],
                    optional: false,
                }));
            }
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
        let accessor_kind = match p.peek() {
            RegTok::Ident(s)
                if (s == "get" || s == "set")
                    && !matches!(p.peek_n(1), RegTok::Colon | RegTok::Comma | RegTok::RBrace | RegTok::LParen) =>
            {
                let k = s.clone();
                let _ = p.bump();
                Some(k)
            }
            _ => None,
        };
        let is_generator = p.eat(&RegTok::Star);
        let dyn_key = if p.eat(&RegTok::LBracket) {
            let k_expr = parse_assign_expr(p)?;
            p.req_tok(&RegTok::RBracket)?;
            Some(k_expr)
        } else {
            None
        };
        let static_key = match &dyn_key {
            Some(RExpr::Str(s)) if s != "__proto__" => Some(s.clone()),
            Some(RExpr::Num(n)) => Some(format!("{n}")),
            Some(RExpr::BigInt(s)) => Some(s.clone()),
            Some(_) => None,
            None => Some(p.parse_static_prop_key()?),
        };
        let is_colon = p.eat(&RegTok::Colon);
        let val = if is_colon {
            if accessor_kind.is_some() {
                return Err(JsTrap::ParseError("expected '(' for object accessor".to_string()));
            }
            parse_assign_expr(p)?
        } else if matches!(p.peek(), RegTok::LParen) {
            let (params, body) = p.with_generator(is_generator, |p| {
                super::reg_syntax_laws::parse_checked_func(p, true)
            })?;
            RExpr::Func { name: None, params, body, is_async, is_generator, is_arrow: false }
        } else if let Some(ref k) = static_key {
            if accessor_kind.is_some() {
                return Err(JsTrap::ParseError("expected '(' for object accessor".to_string()));
            }
            RExpr::Ident(k.clone())
        } else {
            return Err(JsTrap::ParseError("expected ':' or '(' after computed key".to_string()));
        };
        if let Some(acc_kind) = accessor_kind {
            let key_expr = dyn_key.unwrap_or_else(|| RExpr::Str(static_key.unwrap_or_default()));
            let desc = RExpr::Object(vec![
                (acc_kind, val),
                ("enumerable".to_string(), RExpr::Bool(true)),
                ("configurable".to_string(), RExpr::Bool(true)),
            ]);
            let def_fn = RExpr::Prop {
                obj: Box::new(RExpr::Ident("Object".to_string())),
                prop: "defineProperty".to_string(),
                optional: false,
            };
            dyn_stmts.push(RStmt::Expr(RExpr::Call {
                callee: Box::new(def_fn),
                args: vec![RExpr::Ident("__co".to_string()), key_expr, desc],
                optional: false,
            }));
        } else if let Some(k_expr) = dyn_key.filter(|_| static_key.is_none() || !dyn_stmts.is_empty()) {
            dyn_stmts.push(dyn_set_stmt(k_expr, val));
        } else if let Some(k) = static_key {
            if k == "__proto__" && is_colon && dyn_stmts.is_empty() {
                entries.push(("\x01__proto_lit__".to_string(), val));
            } else if k == "__proto__" && is_colon {
                let set_proto_fn = RExpr::Prop {
                    obj: Box::new(RExpr::Ident("Object".to_string())),
                    prop: "setPrototypeOf".to_string(),
                    optional: false,
                };
                dyn_stmts.push(RStmt::Expr(RExpr::Call {
                    callee: Box::new(set_proto_fn),
                    args: vec![RExpr::Ident("__co".to_string()), val],
                    optional: false,
                }));
            } else if dyn_stmts.is_empty() {
                entries.push((k, val));
            } else {
                dyn_stmts.push(dyn_set_stmt(RExpr::Str(k), val));
            }
        }
        if !p.eat(&RegTok::Comma) {
            break;
        }
    }
    p.req_tok(&RegTok::RBrace)?;
    if dyn_stmts.is_empty() {
        return Ok(RExpr::Object(entries));
    }
    dyn_stmts.push(RStmt::Return(Some(RExpr::Ident("__co".to_string()))));
    let helper = RExpr::Func {
        name: None,
        params: vec!["__co".to_string()],
        body: dyn_stmts,
        is_async: false,
        is_generator: false,
        is_arrow: false,
    };
    let call_fn = RExpr::Prop { obj: Box::new(helper), prop: "call".to_string(), optional: false };
    Ok(RExpr::Call {
        callee: Box::new(call_fn),
        args: vec![RExpr::This, RExpr::Object(entries)],
        optional: false,
    })
}
