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
    let lhs = parse_or(p)?;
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

fn parse_or(p: &mut Parser) -> Result<Expr, JsTrap> {
    let mut left = parse_and(p)?;
    while p.eat(&Token::OrOr) {
        let right = parse_and(p)?;
        left = Expr::Binary { op: BinOp::Or, left: Box::new(left), right: Box::new(right) };
    }
    Ok(left)
}

fn parse_and(p: &mut Parser) -> Result<Expr, JsTrap> {
    let mut left = parse_equality(p)?;
    while p.eat(&Token::AndAnd) {
        let right = parse_equality(p)?;
        left = Expr::Binary { op: BinOp::And, left: Box::new(left), right: Box::new(right) };
    }
    Ok(left)
}

fn parse_equality(p: &mut Parser) -> Result<Expr, JsTrap> {
    let mut left = parse_comparison(p)?;
    loop {
        let op = match p.peek() {
            Token::EqEqEq => BinOp::StrictEq,
            Token::BangEqEq => BinOp::StrictNeq,
            Token::EqEq => BinOp::Eq,
            Token::BangEq => BinOp::Neq,
            _ => break,
        };
        let _ = p.bump();
        let right = parse_comparison(p)?;
        left = Expr::Binary { op, left: Box::new(left), right: Box::new(right) };
    }
    Ok(left)
}

fn parse_comparison(p: &mut Parser) -> Result<Expr, JsTrap> {
    let mut left = parse_additive(p)?;
    loop {
        let op = match p.peek() {
            Token::Lt => BinOp::Lt,
            Token::LtEq => BinOp::Le,
            Token::Gt => BinOp::Gt,
            Token::GtEq => BinOp::Ge,
            _ => break,
        };
        let _ = p.bump();
        let right = parse_additive(p)?;
        left = Expr::Binary { op, left: Box::new(left), right: Box::new(right) };
    }
    Ok(left)
}

fn parse_additive(p: &mut Parser) -> Result<Expr, JsTrap> {
    let mut left = parse_multiplicative(p)?;
    loop {
        let op = match p.peek() {
            Token::Plus => BinOp::Add,
            Token::Minus => BinOp::Sub,
            _ => break,
        };
        let _ = p.bump();
        let right = parse_multiplicative(p)?;
        left = Expr::Binary { op, left: Box::new(left), right: Box::new(right) };
    }
    Ok(left)
}

fn parse_multiplicative(p: &mut Parser) -> Result<Expr, JsTrap> {
    let mut left = parse_unary(p)?;
    loop {
        let op = match p.peek() {
            Token::Star => BinOp::Mul,
            Token::Slash => BinOp::Div,
            Token::Percent => BinOp::Mod,
            _ => break,
        };
        let _ = p.bump();
        let right = parse_unary(p)?;
        left = Expr::Binary { op, left: Box::new(left), right: Box::new(right) };
    }
    Ok(left)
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
            let mut args = Vec::new();
            while !matches!(p.peek(), Token::RParen | Token::Eof) {
                args.push(parse_expr(p)?);
                if !p.eat(&Token::Comma) {
                    break;
                }
            }
            p.expect_tok(&Token::RParen)?;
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
