//! Pratt expression parser for ZeroJS with parse-time security guards.

use crate::zero_js_ast::{
    is_forbidden_global, is_forbidden_prop, AssignTarget, BinOp, Expr, JsTrap, Parser, UnOp,
};
use crate::zero_js_lex::Token;
use crate::zero_js_primary::parse_primary;

pub fn parse_expr(p: &mut Parser) -> Result<Expr, JsTrap> {
    parse_assign(p)
}

fn parse_assign(p: &mut Parser) -> Result<Expr, JsTrap> {
    let lhs = parse_binary_chain(p)?;
    if p.eat(&Token::Eq) {
        let target = expr_to_target(lhs)?;
        let value = Box::new(parse_assign(p)?);
        return Ok(Expr::Assign { target, value });
    }
    if p.eat(&Token::PlusEq) {
        let target = expr_to_target(lhs)?;
        let value = Box::new(parse_assign(p)?);
        return Ok(Expr::CompoundAssign { target, op: BinOp::Add, value });
    }
    if p.eat(&Token::MinusEq) {
        let target = expr_to_target(lhs)?;
        let value = Box::new(parse_assign(p)?);
        return Ok(Expr::CompoundAssign { target, op: BinOp::Sub, value });
    }
    Ok(lhs)
}

fn expr_to_target(expr: Expr) -> Result<AssignTarget, JsTrap> {
    match expr {
        Expr::Ident(name) => {
            if is_forbidden_global(&name) {
                return Err(JsTrap::DynamicCodeForbidden);
            }
            Ok(AssignTarget::Var(name))
        }
        Expr::Prop { object, prop } => {
            if is_forbidden_prop(&prop) {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            Ok(AssignTarget::Prop { object, prop })
        }
        Expr::Index { object, index } => Ok(AssignTarget::Index { object, index }),
        _ => Err(JsTrap::ParseError("invalid assignment target".to_string())),
    }
}

fn match_binary_op(tok: &Token) -> Option<(BinOp, u8)> {
    match tok {
        Token::OrOr => Some((BinOp::Or, 0)),
        Token::AndAnd => Some((BinOp::And, 1)),
        Token::EqEqEq => Some((BinOp::StrictEq, 2)),
        Token::BangEqEq => Some((BinOp::StrictNeq, 2)),
        Token::EqEq => Some((BinOp::Eq, 2)),
        Token::BangEq => Some((BinOp::Neq, 2)),
        Token::Lt => Some((BinOp::Lt, 3)),
        Token::LtEq => Some((BinOp::Le, 3)),
        Token::Gt => Some((BinOp::Gt, 3)),
        Token::GtEq => Some((BinOp::Ge, 3)),
        Token::Plus => Some((BinOp::Add, 4)),
        Token::Minus => Some((BinOp::Sub, 4)),
        Token::Star => Some((BinOp::Mul, 5)),
        Token::Slash => Some((BinOp::Div, 5)),
        Token::Percent => Some((BinOp::Mod, 5)),
        _ => None,
    }
}

fn reduce_binary_ops(
    vals: &mut Vec<Expr>,
    ops: &mut Vec<(BinOp, u8)>,
    min_prec: u8,
) -> Result<(), JsTrap> {
    while let Some(&(op, prec)) = ops.last() {
        if prec < min_prec {
            break;
        }
        let _ = ops.pop();
        let right = vals.pop().ok_or_else(|| JsTrap::ParseError("missing rhs".to_string()))?;
        let left = vals.pop().ok_or_else(|| JsTrap::ParseError("missing lhs".to_string()))?;
        vals.push(Expr::Binary { op, left: Box::new(left), right: Box::new(right) });
    }
    Ok(())
}

fn parse_binary_chain(p: &mut Parser) -> Result<Expr, JsTrap> {
    let mut vals = vec![parse_unary(p)?];
    let mut ops = Vec::new();
    while let Some((op, prec)) = match_binary_op(p.peek()) {
        let _ = p.bump();
        reduce_binary_ops(&mut vals, &mut ops, prec)?;
        ops.push((op, prec));
        vals.push(parse_unary(p)?);
    }
    reduce_binary_ops(&mut vals, &mut ops, 0)?;
    vals.pop().ok_or_else(|| JsTrap::ParseError("missing expr".to_string()))
}

fn parse_unary(p: &mut Parser) -> Result<Expr, JsTrap> {
    if p.eat(&Token::Bang) {
        return Ok(Expr::Unary { op: UnOp::Not, expr: Box::new(parse_unary(p)?) });
    }
    if p.eat(&Token::Minus) {
        return Ok(Expr::Unary { op: UnOp::Neg, expr: Box::new(parse_unary(p)?) });
    }
    if p.eat(&Token::Plus) {
        return parse_unary(p);
    }
    if p.eat(&Token::New) {
        if let Token::Ident(name) = p.peek() {
            if is_forbidden_global(name) {
                return Err(JsTrap::DynamicCodeForbidden);
            }
        }
        return Err(JsTrap::ParseError("new operator is unsupported in ZeroJS".to_string()));
    }
    parse_postfix(p)
}

fn parse_postfix(p: &mut Parser) -> Result<Expr, JsTrap> {
    let mut expr = parse_primary(p)?;
    loop {
        if p.eat(&Token::Dot) {
            let prop = p.expect_ident()?;
            if is_forbidden_prop(&prop) {
                return Err(JsTrap::PrototypePollutionBlocked);
            }
            expr = Expr::Prop { object: Box::new(expr), prop };
        } else if p.eat(&Token::LBracket) {
            let index = parse_expr(p)?;
            p.expect_tok(&Token::RBracket)?;
            expr = Expr::Index { object: Box::new(expr), index: Box::new(index) };
        } else if p.eat(&Token::LParen) {
            if let Expr::Ident(ref name) = expr {
                if is_forbidden_global(name) {
                    return Err(JsTrap::DynamicCodeForbidden);
                }
            }
            let args = p.parse_delimited_body(&Token::RParen, Some(&Token::Comma), parse_expr)?;
            expr = Expr::Call { callee: Box::new(expr), args };
        } else if p.eat(&Token::PlusPlus) {
            return Ok(Expr::CompoundAssign {
                target: expr_to_target(expr)?,
                op: BinOp::Add,
                value: Box::new(Expr::Num(1.0)),
            });
        } else if p.eat(&Token::MinusMinus) {
            return Ok(Expr::CompoundAssign {
                target: expr_to_target(expr)?,
                op: BinOp::Sub,
                value: Box::new(Expr::Num(1.0)),
            });
        } else {
            break;
        }
    }
    Ok(expr)
}
