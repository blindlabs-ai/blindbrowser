//! Expression parser for ZeroJS/ZeroTS V2 (precedence climbing, arrows, ?., ??, ternary, comma).

use crate::reg_ast::{RBinOp, RExpr, RParser, RStmt, RTarget, RUnOp};
use crate::reg_lex::RegTok;
use crate::reg_parse_prim::{parse_args, parse_primary};
use crate::zero_js_ast::JsTrap;

pub fn parse_assign_expr(p: &mut RParser) -> Result<RExpr, JsTrap> {
    p.enter()?;
    let res = parse_assign(p);
    p.leave();
    res
}

pub fn parse_reg_expr(p: &mut RParser) -> Result<RExpr, JsTrap> {
    p.enter()?;
    let res = parse_comma(p);
    p.leave();
    res
}

fn parse_comma(p: &mut RParser) -> Result<RExpr, JsTrap> {
    let first = parse_assign(p)?;
    if !p.eat(&RegTok::Comma) {
        return Ok(first);
    }
    let mut items = vec![first];
    loop {
        items.push(parse_assign(p)?);
        if !p.eat(&RegTok::Comma) {
            break;
        }
    }
    Ok(RExpr::Seq(items))
}

fn compound_bin_op(tok: &RegTok) -> Option<RBinOp> {
    match tok {
        RegTok::PlusEq => Some(RBinOp::Add),
        RegTok::MinusEq => Some(RBinOp::Sub),
        RegTok::StarEq => Some(RBinOp::Mul),
        RegTok::SlashEq => Some(RBinOp::Div),
        RegTok::PercentEq => Some(RBinOp::Mod),
        RegTok::StarStarEq => Some(RBinOp::Pow),
        RegTok::BitAndEq => Some(RBinOp::BitAnd),
        RegTok::BitOrEq => Some(RBinOp::BitOr),
        RegTok::BitXorEq => Some(RBinOp::BitXor),
        RegTok::ShlEq => Some(RBinOp::Shl),
        RegTok::ShrEq => Some(RBinOp::Shr),
        RegTok::UshrEq => Some(RBinOp::Ushr),
        RegTok::AndAndEq => Some(RBinOp::And),
        RegTok::OrOrEq => Some(RBinOp::Or),
        RegTok::QQuestionEq => Some(RBinOp::Nullish),
        _ => None,
    }
}

fn parse_assign(p: &mut RParser) -> Result<RExpr, JsTrap> {
    if let Some(arrow) = try_parse_arrow(p)? {
        return Ok(arrow);
    }
    let left = parse_ternary(p)?;
    if matches!(p.peek(), RegTok::Eq) {
        let _ = p.bump();
        let val = parse_assign(p)?;
        return Ok(RExpr::Assign { target: to_target(left)?, value: Box::new(val) });
    }
    if let Some(op) = compound_bin_op(p.peek()) {
        let _ = p.bump();
        let val = parse_assign(p)?;
        return Ok(RExpr::Compound { target: to_target(left)?, op, value: Box::new(val) });
    }
    Ok(left)
}

fn try_parse_arrow(p: &mut RParser) -> Result<Option<RExpr>, JsTrap> {
    let saved = p.pos;
    let is_async = p.eat(&RegTok::Async);
    if let RegTok::Ident(single) = p.peek().clone() {
        if matches!(p.peek_n(1), RegTok::Arrow) {
            let _ = p.bump();
            let _ = p.bump();
            return Ok(Some(finish_arrow(p, vec![single], is_async)?));
        }
    }
    if matches!(p.peek(), RegTok::LParen) {
        if let Ok(params) = p.parse_params() {
            if p.eat(&RegTok::Arrow) {
                return Ok(Some(finish_arrow(p, params, is_async)?));
            }
        }
    }
    p.pos = saved;
    Ok(None)
}

fn finish_arrow(p: &mut RParser, params: Vec<String>, is_async: bool) -> Result<RExpr, JsTrap> {
    let body = if matches!(p.peek(), RegTok::LBrace) {
        p.parse_block()?
    } else {
        vec![RStmt::Return(Some(parse_assign(p)?))]
    };
    Ok(RExpr::Func { params, body, is_async })
}

fn to_target(expr: RExpr) -> Result<RTarget, JsTrap> {
    match expr {
        RExpr::Ident(n) => Ok(RTarget::Var(n)),
        RExpr::Prop { obj, prop, optional: false } => Ok(RTarget::Prop { obj, prop }),
        RExpr::Index { obj, idx, optional: false } => Ok(RTarget::Index { obj, idx }),
        _ => Err(JsTrap::ParseError("invalid assignment target".to_string())),
    }
}

fn parse_ternary(p: &mut RParser) -> Result<RExpr, JsTrap> {
    let cond = parse_bin(p, 1)?;
    if p.eat(&RegTok::Question) {
        let then_e = parse_assign(p)?;
        p.req_tok(&RegTok::Colon)?;
        let else_e = parse_assign(p)?;
        return Ok(RExpr::Ternary {
            cond: Box::new(cond),
            then_e: Box::new(then_e),
            else_e: Box::new(else_e),
        });
    }
    Ok(cond)
}

fn bin_prec(tok: &RegTok) -> Option<(u8, RBinOp)> {
    match tok {
        RegTok::QQuestion => Some((1, RBinOp::Nullish)),
        RegTok::OrOr => Some((2, RBinOp::Or)),
        RegTok::AndAnd => Some((3, RBinOp::And)),
        RegTok::BitOr => Some((4, RBinOp::BitOr)),
        RegTok::BitXor => Some((5, RBinOp::BitXor)),
        RegTok::BitAnd => Some((6, RBinOp::BitAnd)),
        RegTok::EqEq => Some((7, RBinOp::Eq)),
        RegTok::BangEq => Some((7, RBinOp::Neq)),
        RegTok::EqEqEq => Some((7, RBinOp::StrictEq)),
        RegTok::BangEqEq => Some((7, RBinOp::StrictNeq)),
        RegTok::Lt => Some((8, RBinOp::Lt)),
        RegTok::LtEq => Some((8, RBinOp::Le)),
        RegTok::Gt => Some((8, RBinOp::Gt)),
        RegTok::GtEq => Some((8, RBinOp::Ge)),
        RegTok::In => Some((8, RBinOp::In)),
        RegTok::Instanceof => Some((8, RBinOp::Instanceof)),
        RegTok::Shl => Some((9, RBinOp::Shl)),
        RegTok::Shr => Some((9, RBinOp::Shr)),
        RegTok::Ushr => Some((9, RBinOp::Ushr)),
        RegTok::Plus => Some((10, RBinOp::Add)),
        RegTok::Minus => Some((10, RBinOp::Sub)),
        RegTok::Star => Some((11, RBinOp::Mul)),
        RegTok::Slash => Some((11, RBinOp::Div)),
        RegTok::Percent => Some((11, RBinOp::Mod)),
        RegTok::StarStar => Some((12, RBinOp::Pow)),
        _ => None,
    }
}

fn parse_bin(p: &mut RParser, min_prec: u8) -> Result<RExpr, JsTrap> {
    let mut left = parse_unary(p)?;
    while let Some((prec, op)) = bin_prec(p.peek()) {
        if prec < min_prec {
            break;
        }
        let _ = p.bump();
        let next_min = if op == RBinOp::Pow { prec } else { prec.saturating_add(1) };
        let right = parse_bin(p, next_min)?;
        left = RExpr::Binary { op, left: Box::new(left), right: Box::new(right) };
    }
    Ok(left)
}

fn parse_unary(p: &mut RParser) -> Result<RExpr, JsTrap> {
    match p.peek() {
        RegTok::Minus => {
            let _ = p.bump();
            Ok(RExpr::Unary { op: RUnOp::Neg, expr: Box::new(parse_unary(p)?) })
        }
        RegTok::Plus => {
            let _ = p.bump();
            parse_unary(p)
        }
        RegTok::Bang => {
            let _ = p.bump();
            Ok(RExpr::Unary { op: RUnOp::Not, expr: Box::new(parse_unary(p)?) })
        }
        RegTok::BitNot => {
            let _ = p.bump();
            Ok(RExpr::Unary { op: RUnOp::BitNot, expr: Box::new(parse_unary(p)?) })
        }
        RegTok::Typeof => {
            let _ = p.bump();
            Ok(RExpr::Unary { op: RUnOp::Typeof, expr: Box::new(parse_unary(p)?) })
        }
        RegTok::Void => {
            let _ = p.bump();
            Ok(RExpr::Unary { op: RUnOp::Void, expr: Box::new(parse_unary(p)?) })
        }
        RegTok::Delete => {
            let _ = p.bump();
            Ok(RExpr::Unary { op: RUnOp::Delete, expr: Box::new(parse_unary(p)?) })
        }
        RegTok::Await => {
            let _ = p.bump();
            Ok(RExpr::Await(Box::new(parse_unary(p)?)))
        }
        RegTok::PlusPlus | RegTok::MinusMinus => {
            let is_inc = matches!(p.bump(), RegTok::PlusPlus);
            let target = to_target(parse_postfix(p)?)?;
            let op = if is_inc { RBinOp::Add } else { RBinOp::Sub };
            Ok(RExpr::Compound { target, op, value: Box::new(RExpr::Num(1.0)) })
        }
        _ => parse_postfix(p),
    }
}

fn parse_new_expr(p: &mut RParser) -> Result<RExpr, JsTrap> {
    let mut callee = if p.eat(&RegTok::New) {
        parse_new_expr(p)?
    } else {
        parse_primary(p)?
    };
    loop {
        if p.eat(&RegTok::Dot) {
            let prop = p.expect_prop_name()?;
            callee = RExpr::Prop { obj: Box::new(callee), prop, optional: false };
        } else if p.eat(&RegTok::LBracket) {
            let idx = parse_reg_expr(p)?;
            p.req_tok(&RegTok::RBracket)?;
            callee = RExpr::Index { obj: Box::new(callee), idx: Box::new(idx), optional: false };
        } else {
            break;
        }
    }
    let args = if matches!(p.peek(), RegTok::LParen) { parse_args(p)? } else { Vec::new() };
    Ok(RExpr::New { callee: Box::new(callee), args })
}

fn parse_postfix(p: &mut RParser) -> Result<RExpr, JsTrap> {
    let mut expr = if p.eat(&RegTok::New) {
        parse_new_expr(p)?
    } else {
        parse_primary(p)?
    };
    loop {
        if p.eat(&RegTok::Dot) {
            let prop = p.expect_prop_name()?;
            expr = RExpr::Prop { obj: Box::new(expr), prop, optional: false };
        } else if p.eat(&RegTok::QDot) {
            if p.eat(&RegTok::LBracket) {
                let idx = parse_reg_expr(p)?;
                p.req_tok(&RegTok::RBracket)?;
                expr = RExpr::Index { obj: Box::new(expr), idx: Box::new(idx), optional: true };
            } else if matches!(p.peek(), RegTok::LParen) {
                expr = RExpr::Call { callee: Box::new(expr), args: parse_args(p)?, optional: true };
            } else {
                let prop = p.expect_prop_name()?;
                expr = RExpr::Prop { obj: Box::new(expr), prop, optional: true };
            }
        } else if p.eat(&RegTok::LBracket) {
            let idx = parse_reg_expr(p)?;
            p.req_tok(&RegTok::RBracket)?;
            expr = RExpr::Index { obj: Box::new(expr), idx: Box::new(idx), optional: false };
        } else if matches!(p.peek(), RegTok::LParen) {
            expr = RExpr::Call { callee: Box::new(expr), args: parse_args(p)?, optional: false };
        } else if matches!(p.peek(), RegTok::PlusPlus | RegTok::MinusMinus) {
            let op = if matches!(p.bump(), RegTok::PlusPlus) { RBinOp::Add } else { RBinOp::Sub };
            expr = RExpr::Compound { target: to_target(expr)?, op, value: Box::new(RExpr::Num(1.0)) };
        } else {
            break;
        }
    }
    Ok(expr)
}
