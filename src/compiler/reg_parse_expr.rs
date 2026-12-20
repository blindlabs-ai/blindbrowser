//! Expression parser for ZeroJS/ZeroTS V2 (precedence climbing, arrows, ?., ??, ternary, comma).

use crate::reg_ast::{PatKey, Pattern, RBinOp, RExpr, RParser, RStmt, RTarget, RUnOp, RichPat};
use crate::reg_lex::RegTok;
use crate::reg_parse_prim::{parse_args, parse_primary, split_tagged_template};
use crate::reg_parse_stmt::{lower_pat, parse_assign_pattern_rich, prepend_stmts};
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

pub(crate) fn parse_reg_expr_in(p: &mut RParser) -> Result<RExpr, JsTrap> {
    let prev = p.allow_in;
    p.allow_in = true;
    let res = parse_reg_expr(p);
    p.allow_in = prev;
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
        RegTok::PlusEq => Some(RBinOp::Add), RegTok::MinusEq => Some(RBinOp::Sub),
        RegTok::StarEq => Some(RBinOp::Mul), RegTok::SlashEq => Some(RBinOp::Div),
        RegTok::PercentEq => Some(RBinOp::Mod), RegTok::StarStarEq => Some(RBinOp::Pow),
        RegTok::BitAndEq => Some(RBinOp::BitAnd), RegTok::BitOrEq => Some(RBinOp::BitOr),
        RegTok::BitXorEq => Some(RBinOp::BitXor), RegTok::ShlEq => Some(RBinOp::Shl),
        RegTok::ShrEq => Some(RBinOp::Shr), RegTok::UshrEq => Some(RBinOp::Ushr),
        RegTok::AndAndEq => Some(RBinOp::And), RegTok::OrOrEq => Some(RBinOp::Or),
        RegTok::QQuestionEq => Some(RBinOp::Nullish),
        _ => None,
    }
}

fn target_to_rich_pat(target: RTarget) -> RichPat {
    match target {
        RTarget::Var(name) => RichPat::Ident(name),
        other => RichPat::Target(other),
    }
}

fn expr_to_rich_pat(expr: RExpr) -> Result<RichPat, JsTrap> {
    match expr {
        RExpr::Array(items) => {
            let mut elems = Vec::new();
            let mut rest = None;
            let len = items.len();
            for (idx, item) in items.into_iter().enumerate() {
                match item {
                    RExpr::Spread(inner) => {
                        if idx + 1 != len {
                            return Err(JsTrap::ParseError("rest element must be last".to_string()));
                        }
                        rest = Some(Box::new(expr_to_rich_pat(*inner)?));
                    }
                    RExpr::Undefined | RExpr::Hole => elems.push((RichPat::Hole, None)),
                    RExpr::Assign { target, value } => {
                        elems.push((target_to_rich_pat(target), Some(*value)));
                    }
                    other => elems.push((expr_to_rich_pat(other)?, None)),
                }
            }
            Ok(RichPat::Array { elems, rest })
        }
        RExpr::Object(entries) => {
            let mut props = Vec::new();
            let mut rest = None;
            for (prop, item) in entries {
                if prop == "__spread__" {
                    rest = Some(Box::new(expr_to_rich_pat(item)?));
                } else {
                    let (sub, def) = match item {
                        RExpr::Assign { target, value } => (target_to_rich_pat(target), Some(*value)),
                        other => (expr_to_rich_pat(other)?, None),
                    };
                    props.push((PatKey::Static(prop), sub, def));
                }
            }
            Ok(RichPat::Object { props, rest })
        }
        other => Ok(target_to_rich_pat(to_target(other)?)),
    }
}

pub(crate) fn lower_destr_assign(p: &mut RParser, pat: RichPat, val: RExpr) -> RExpr {
    let da = p.next_tmp("__da");
    let mut stmts = vec![RStmt::VarDecl {
        pat: Pattern::Ident(da.clone()),
        is_const: false,
        init: val,
    }];
    lower_pat(p, pat, false, false, RExpr::Ident(da.clone()), &mut stmts);
    RExpr::Block { stmts, value: Box::new(RExpr::Ident(da)) }
}

pub(crate) fn desugar_destr_assign(p: &mut RParser, left: RExpr, val: RExpr) -> Result<RExpr, JsTrap> {
    if !matches!(left, RExpr::Array(_) | RExpr::Object(_)) {
        return Err(JsTrap::ParseError("invalid assignment target".to_string()));
    }
    let pat = expr_to_rich_pat(left)?;
    Ok(lower_destr_assign(p, pat, val))
}

pub(crate) fn scan_balanced_delim_end(toks: &[RegTok], start: usize) -> Option<usize> {
    let open = toks.get(start)?;
    let (mut paren, mut bracket, mut brace) = match open {
        RegTok::LParen => (1usize, 0usize, 0usize),
        RegTok::LBracket => (0, 1, 0),
        RegTok::LBrace => (0, 0, 1),
        _ => return None,
    };
    let mut i = start.saturating_add(1);
    while i < toks.len() {
        match &toks[i] {
            RegTok::LParen => paren = paren.saturating_add(1),
            RegTok::RParen => {
                paren = paren.checked_sub(1)?;
                if paren == 0 && bracket == 0 && brace == 0 {
                    return matches!(open, RegTok::LParen).then_some(i);
                }
            }
            RegTok::LBracket => bracket = bracket.saturating_add(1),
            RegTok::RBracket => {
                bracket = bracket.checked_sub(1)?;
                if paren == 0 && bracket == 0 && brace == 0 {
                    return matches!(open, RegTok::LBracket).then_some(i);
                }
            }
            RegTok::LBrace => brace = brace.saturating_add(1),
            RegTok::RBrace => {
                brace = brace.checked_sub(1)?;
                if paren == 0 && bracket == 0 && brace == 0 {
                    return matches!(open, RegTok::LBrace).then_some(i);
                }
            }
            RegTok::Eof => return None,
            _ => {}
        }
        i = i.saturating_add(1);
    }
    None
}

fn can_be_arrow_params(p: &RParser, start: usize) -> bool {
    let Some(end) = scan_balanced_delim_end(&p.toks, start) else {
        return false;
    };
    let arrow_pos = end.saturating_add(1);
    matches!(p.toks.get(arrow_pos), Some(RegTok::Arrow))
        && !p.nl.get(arrow_pos).copied().unwrap_or(true)
}

fn try_parse_destr_assign(p: &mut RParser) -> Result<Option<RExpr>, JsTrap> {
    if !matches!(p.peek(), RegTok::LBracket | RegTok::LBrace)
        || !scan_balanced_delim_end(&p.toks, p.pos)
            .and_then(|end| p.toks.get(end.saturating_add(1)))
            .is_some_and(|tok| matches!(tok, RegTok::Eq))
    {
        return Ok(None);
    }
    let saved = p.pos;
    if let Ok(pat) = parse_assign_pattern_rich(p) {
        if p.eat(&RegTok::Eq) {
            let val = parse_assign(p)?;
            return Ok(Some(lower_destr_assign(p, pat, val)));
        }
    }
    p.pos = saved;
    Ok(None)
}

fn is_yield_arg_start(tok: &RegTok) -> bool {
    matches!(
        tok,
        RegTok::Ident(_) | RegTok::PrivateIdent(_) | RegTok::Num(_) | RegTok::BigInt(_)
            | RegTok::Str(_) | RegTok::Template(_) | RegTok::Regex(_, _) | RegTok::True
            | RegTok::False | RegTok::Null | RegTok::Undefined | RegTok::This | RegTok::Super
            | RegTok::LParen | RegTok::LBracket | RegTok::LBrace | RegTok::Function
            | RegTok::Async | RegTok::Class | RegTok::New | RegTok::Await
            | RegTok::Typeof | RegTok::Void | RegTok::Delete | RegTok::Bang
            | RegTok::BitNot | RegTok::Plus | RegTok::Minus | RegTok::PlusPlus
            | RegTok::MinusMinus
    )
}

fn try_parse_yield(p: &mut RParser) -> Result<Option<RExpr>, JsTrap> {
    if !p.in_generator || !matches!(p.peek(), RegTok::Ident(s) if s == "yield") {
        return Ok(None);
    }
    let _ = p.bump();
    if !p.nl_before() && p.eat(&RegTok::Star) {
        let expr = parse_assign(p)?;
        return Ok(Some(RExpr::Yield { expr: Some(Box::new(expr)), delegate: true }));
    }
    if !p.nl_before() && is_yield_arg_start(p.peek()) {
        let expr = parse_assign(p)?;
        return Ok(Some(RExpr::Yield { expr: Some(Box::new(expr)), delegate: false }));
    }
    Ok(Some(RExpr::Yield { expr: None, delegate: false }))
}

fn parse_assign(p: &mut RParser) -> Result<RExpr, JsTrap> {
    enum AssignKind {
        Plain,
        Compound(RBinOp),
    }
    let mut chain: Vec<(RExpr, AssignKind)> = Vec::new();
    let mut rhs = loop {
        if let Some(y_expr) = try_parse_yield(p)? {
            break y_expr;
        }
        if let Some(arrow) = try_parse_arrow(p)? {
            break arrow;
        }
        if let Some(destr) = try_parse_destr_assign(p)? {
            break destr;
        }
        let left = parse_ternary(p)?;
        if matches!(p.peek(), RegTok::Eq) {
            let _ = p.bump();
            chain.push((left, AssignKind::Plain));
        } else if let Some(op) = compound_bin_op(p.peek()) {
            let _ = p.bump();
            chain.push((left, AssignKind::Compound(op)));
        } else {
            break left;
        }
    };
    for (left, kind) in chain.into_iter().rev() {
        rhs = match kind {
            AssignKind::Plain => {
                if matches!(left, RExpr::Array(_) | RExpr::Object(_)) {
                    desugar_destr_assign(p, left, rhs)?
                } else {
                    RExpr::Assign { target: to_target(left)?, value: Box::new(rhs) }
                }
            }
            AssignKind::Compound(op) => {
                RExpr::Compound { target: to_target(left)?, op, value: Box::new(rhs) }
            }
        };
    }
    Ok(rhs)
}

fn try_parse_arrow(p: &mut RParser) -> Result<Option<RExpr>, JsTrap> {
    let saved = p.pos;
    let is_async = matches!(p.peek(), RegTok::Async)
        && !matches!(p.peek_n(1), RegTok::Arrow)
        && p.eat(&RegTok::Async);
    if matches!(p.peek_n(1), RegTok::Arrow) && !p.nl_before_n(1) {
        if let Ok(single) = p.expect_ident() {
            let _ = p.bump();
            let info = super::reg_syntax_laws::ParamCheckInfo::default();
            return Ok(Some(finish_arrow(p, vec![single], Vec::new(), info, is_async)?));
        }
        p.pos = saved;
        return Ok(None);
    }
    if matches!(p.peek(), RegTok::LParen) && !(is_async && p.nl_before()) && can_be_arrow_params(p, p.pos) {
        if let Ok((params, prologue, info)) = super::reg_syntax_laws::parse_params_info(p) {
            if !p.nl_before() && p.eat(&RegTok::Arrow) {
                return Ok(Some(finish_arrow(p, params, prologue, info, is_async)?));
            }
        }
    }
    p.pos = saved;
    Ok(None)
}

fn finish_arrow(
    p: &mut RParser,
    params: Vec<String>,
    prologue: Vec<RStmt>,
    info: super::reg_syntax_laws::ParamCheckInfo,
    is_async: bool,
) -> Result<RExpr, JsTrap> {
    let raw_body = p.with_generator(false, |p| {
        if matches!(p.peek(), RegTok::LBrace) {
            super::reg_syntax_laws::parse_func_block(p)
        } else {
            Ok(vec![RStmt::Return(Some(p.with_in(parse_assign)?))])
        }
    })?;
    super::reg_syntax_laws::validate_func_params(p.in_strict, true, false, &raw_body, &info)?;
    let body = prepend_stmts(prologue, raw_body);
    Ok(RExpr::Func { name: None, params, body, is_async, is_generator: false, is_arrow: true })
}

pub(crate) fn to_target(expr: RExpr) -> Result<RTarget, JsTrap> {
    match expr {
        RExpr::Ident(n) => Ok(RTarget::Var(n)),
        RExpr::Prop { obj, prop, optional: false } => Ok(RTarget::Prop { obj, prop }),
        RExpr::Index { obj, idx, optional: false } => Ok(RTarget::Index { obj, idx }),
        RExpr::SuperMethod { method, args } if args.is_empty() => {
            if let Some(prop) = method.strip_prefix(crate::constants::vm_sentinels::PREFIX_PROP) {
                Ok(RTarget::SuperProp { prop: prop.to_string() })
            } else {
                Err(JsTrap::ParseError("invalid assignment target".to_string()))
            }
        }
        _ => Err(JsTrap::ParseError("invalid assignment target".to_string())),
    }
}

fn parse_ternary(p: &mut RParser) -> Result<RExpr, JsTrap> {
    let cond = parse_bin(p, 1)?;
    if !p.eat(&RegTok::Question) {
        return Ok(cond);
    }
    let mut chain: Vec<(RExpr, RExpr)> = Vec::new();
    let mut cur_cond = cond;
    let mut tail = loop {
        let then_e = p.with_in(parse_assign)?;
        p.req_tok(&RegTok::Colon)?;
        chain.push((cur_cond, then_e));
        if let Some(y_expr) = try_parse_yield(p)? {
            break y_expr;
        }
        if let Some(arrow) = try_parse_arrow(p)? {
            break arrow;
        }
        if let Some(destr) = try_parse_destr_assign(p)? {
            break destr;
        }
        let next_cond = parse_bin(p, 1)?;
        if p.eat(&RegTok::Question) {
            cur_cond = next_cond;
            continue;
        }
        if matches!(p.peek(), RegTok::Eq) {
            let _ = p.bump();
            let val = parse_assign(p)?;
            if matches!(next_cond, RExpr::Array(_) | RExpr::Object(_)) {
                break desugar_destr_assign(p, next_cond, val)?;
            }
            break RExpr::Assign { target: to_target(next_cond)?, value: Box::new(val) };
        }
        if let Some(op) = compound_bin_op(p.peek()) {
            let _ = p.bump();
            let val = parse_assign(p)?;
            break RExpr::Compound { target: to_target(next_cond)?, op, value: Box::new(val) };
        }
        break next_cond;
    };
    for (c, t) in chain.into_iter().rev() {
        tail = RExpr::Ternary { cond: Box::new(c), then_e: Box::new(t), else_e: Box::new(tail) };
    }
    Ok(tail)
}

fn bin_prec(tok: &RegTok) -> Option<(u8, RBinOp)> {
    match tok {
        RegTok::QQuestion => Some((1, RBinOp::Nullish)), RegTok::OrOr => Some((2, RBinOp::Or)),
        RegTok::AndAnd => Some((3, RBinOp::And)), RegTok::BitOr => Some((4, RBinOp::BitOr)),
        RegTok::BitXor => Some((5, RBinOp::BitXor)), RegTok::BitAnd => Some((6, RBinOp::BitAnd)),
        RegTok::EqEq => Some((7, RBinOp::Eq)), RegTok::BangEq => Some((7, RBinOp::Neq)),
        RegTok::EqEqEq => Some((7, RBinOp::StrictEq)), RegTok::BangEqEq => Some((7, RBinOp::StrictNeq)),
        RegTok::Lt => Some((8, RBinOp::Lt)), RegTok::LtEq => Some((8, RBinOp::Le)),
        RegTok::Gt => Some((8, RBinOp::Gt)), RegTok::GtEq => Some((8, RBinOp::Ge)),
        RegTok::In => Some((8, RBinOp::In)), RegTok::Instanceof => Some((8, RBinOp::Instanceof)),
        RegTok::Shl => Some((9, RBinOp::Shl)), RegTok::Shr => Some((9, RBinOp::Shr)),
        RegTok::Ushr => Some((9, RBinOp::Ushr)), RegTok::Plus => Some((10, RBinOp::Add)),
        RegTok::Minus => Some((10, RBinOp::Sub)), RegTok::Star => Some((11, RBinOp::Mul)),
        RegTok::Slash => Some((11, RBinOp::Div)), RegTok::Percent => Some((11, RBinOp::Mod)),
        RegTok::StarStar => Some((12, RBinOp::Pow)),
        _ => None,
    }
}

fn parse_bin_operand(p: &mut RParser, min_prec: u8) -> Result<RExpr, JsTrap> {
    if min_prec <= 8
        && p.allow_in
        && matches!(p.peek(), RegTok::PrivateIdent(_))
        && matches!(p.peek_n(1), RegTok::In)
    {
        if let RegTok::PrivateIdent(name) = p.bump() {
            let _ = p.bump();
            let obj = parse_bin(p, 9)?;
            return Ok(RExpr::PrivateIn { name, obj: Box::new(obj) });
        }
    }
    parse_unary(p)
}

fn parse_bin(p: &mut RParser, min_prec: u8) -> Result<RExpr, JsTrap> {
    let mut stack: Vec<(RExpr, RBinOp, u8)> = Vec::new();
    let mut left = parse_bin_operand(p, min_prec)?;
    let mut cur_min = min_prec;
    loop {
        if let Some((prec, op)) = bin_prec(p.peek()) {
            if prec >= cur_min && (op != RBinOp::In || p.allow_in) {
                let _ = p.bump();
                let next_min = if op == RBinOp::Pow { prec } else { prec.saturating_add(1) };
                stack.push((left, op, cur_min));
                cur_min = next_min;
                left = parse_bin_operand(p, cur_min)?;
                continue;
            }
        }
        let Some((prev_left, prev_op, prev_min)) = stack.pop() else {
            break;
        };
        left = RExpr::Binary { op: prev_op, left: Box::new(prev_left), right: Box::new(left) };
        cur_min = prev_min;
    }
    Ok(left)
}

fn parse_unary(p: &mut RParser) -> Result<RExpr, JsTrap> {
    enum PrefixOp {
        Simple(RUnOp),
        Await,
    }
    let mut ops: Vec<PrefixOp> = Vec::new();
    let mut expr = loop {
        let simple_op = match p.peek() {
            RegTok::Plus => Some(RUnOp::Plus),
            RegTok::Minus => Some(RUnOp::Neg), RegTok::Bang => Some(RUnOp::Not),
            RegTok::BitNot => Some(RUnOp::BitNot), RegTok::Typeof => Some(RUnOp::Typeof),
            RegTok::Void => Some(RUnOp::Void), RegTok::Delete => Some(RUnOp::Delete),
            _ => None,
        };
        if let Some(op) = simple_op {
            let _ = p.bump();
            ops.push(PrefixOp::Simple(op));
            continue;
        }
        match p.peek() {
            RegTok::Await => {
                let _ = p.bump();
                ops.push(PrefixOp::Await);
            }
            RegTok::PlusPlus | RegTok::MinusMinus => {
                let is_inc = matches!(p.bump(), RegTok::PlusPlus);
                break RExpr::Update { target: to_target(parse_postfix(p)?)?, is_inc, is_prefix: true };
            }
            _ => break parse_postfix(p)?,
        }
    };
    for op in ops.into_iter().rev() {
        expr = match op {
            PrefixOp::Simple(u) => RExpr::Unary { op: u, expr: Box::new(expr) },
            PrefixOp::Await => RExpr::Await(Box::new(expr)),
        };
    }
    Ok(expr)
}

fn parse_new_expr(p: &mut RParser) -> Result<RExpr, JsTrap> {
    if p.eat(&RegTok::Dot) {
        let prop = p.expect_prop_name()?;
        if prop == "target" {
            return Ok(RExpr::NewTarget);
        }
        return Ok(RExpr::Object(Vec::new()));
    }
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
            let idx = parse_reg_expr_in(p)?;
            p.req_tok(&RegTok::RBracket)?;
            callee = RExpr::Index { obj: Box::new(callee), idx: Box::new(idx), optional: false };
        } else {
            break;
        }
    }
    let args = if matches!(p.peek(), RegTok::LParen) { parse_args(p)? } else { Vec::new() };
    Ok(RExpr::New { callee: Box::new(callee), args })
}

pub(crate) fn parse_postfix(p: &mut RParser) -> Result<RExpr, JsTrap> {
    let mut expr = if p.eat(&RegTok::New) {
        parse_new_expr(p)?
    } else {
        parse_primary(p)?
    };
    let mut has_opt = false;
    loop {
        if p.eat(&RegTok::Dot) {
            let prop = p.expect_prop_name()?;
            if prop == "meta" && !has_opt && matches!(&expr, RExpr::Ident(s) if s == "import") {
                expr = RExpr::ImportMeta;
            } else {
                expr = RExpr::Prop { obj: Box::new(expr), prop, optional: false };
            }
        } else if p.eat(&RegTok::QDot) {
            has_opt = true;
            if p.eat(&RegTok::LBracket) {
                let idx = parse_reg_expr_in(p)?;
                p.req_tok(&RegTok::RBracket)?;
                expr = RExpr::Index { obj: Box::new(expr), idx: Box::new(idx), optional: true };
            } else if matches!(p.peek(), RegTok::LParen) {
                expr = RExpr::Call { callee: Box::new(expr), args: parse_args(p)?, optional: true };
            } else {
                let prop = p.expect_prop_name()?;
                expr = RExpr::Prop { obj: Box::new(expr), prop, optional: true };
            }
        } else if p.eat(&RegTok::LBracket) {
            let idx = parse_reg_expr_in(p)?;
            p.req_tok(&RegTok::RBracket)?;
            expr = RExpr::Index { obj: Box::new(expr), idx: Box::new(idx), optional: false };
        } else if matches!(p.peek(), RegTok::LParen) {
            let args = parse_args(p)?;
            if !has_opt && matches!(&expr, RExpr::Ident(s) if s == "import") {
                if args.is_empty() || args.len() > 2 {
                    return Err(JsTrap::ParseError("import() requires 1 or 2 arguments".to_string()));
                }
                let spec = args.into_iter().next().unwrap_or(RExpr::Undefined);
                expr = RExpr::DynamicImport(Box::new(spec));
            } else {
                expr = RExpr::Call { callee: Box::new(expr), args, optional: false };
            }
        } else if matches!(p.peek(), RegTok::Template(_)) {
            if has_opt {
                return Err(JsTrap::ParseError("tagged template in optional chain".to_string()));
            }
            if let RegTok::Template(pieces) = p.bump() {
                let args = split_tagged_template(p, pieces)?;
                expr = RExpr::Call { callee: Box::new(expr), args, optional: false };
            }
        } else if !p.nl_before() && matches!(p.peek(), RegTok::PlusPlus | RegTok::MinusMinus) {
            if has_opt {
                return Err(JsTrap::ParseError("invalid update target".to_string()));
            }
            let is_inc = matches!(p.bump(), RegTok::PlusPlus);
            expr = RExpr::Update { target: to_target(expr)?, is_inc, is_prefix: false };
        } else {
            break;
        }
    }
    if has_opt {
        Ok(RExpr::Seq(vec![expr]))
    } else {
        Ok(expr)
    }
}

#[cfg(test)]
mod tests {
    use crate::{JsPolicy, JsTrap, JsWord, RegVm};

    #[test]
    fn k1_lex_parse_and_reg_vm_eval_counterfactual() {
        let mut vm = RegVm::new(JsPolicy::default());
        assert_eq!(vm.eval_ts("\u{feff}#!/usr/bin/env node\nlet ok = false; if (true) /#ok/.test('#ok') && (ok = true); ok;").unwrap(), JsWord::from_bool(true));
        let hex256 = format!("const h = 0x{}; h > 1e100;", "1".repeat(256));
        assert_eq!(vm.eval_ts(&hex256).unwrap(), JsWord::from_bool(true));
        assert!(vm.eval_ts("0x").is_err(), "empty 0x must fail closed");
        let computed = "const k = 'ans'; const o = { a: 1, [k]: 41 }; o.a + o.ans;";
        assert_eq!(vm.eval_ts(computed).unwrap(), JsWord::from_num(42.0));
        assert_ne!(vm.eval_ts(computed).unwrap(), JsWord::from_num(1.0));
        let proto_res = vm.eval_ts(
            "const k = '__proto__'; const o = { [k]: { p: 1 } }; \
             Object.hasOwn(o, '__proto__') && o['__proto__'].p === 1 && o.p === undefined;",
        );
        assert_eq!(proto_res, Ok(JsWord::TRUE));
        assert!(matches!(
            vm.eval_ts("const k = '__proto__'; Object.prototype[k] = { p: 1 };"),
            Err(JsTrap::PrototypePollutionBlocked)
        ));
        let es_features = "\
            const tag = (s, v) => s[0] + v + s[1];\
            const arrow = of => of + 1;\
            let a = 0, b = 0; ({x: a} = {x: 10}); [b] = [5];\
            const g = function*(n) { yield n; };\
            const nt = new.target?.x; const im = import.meta.url;\
            const {['k']: v} = {k: 3};\
            const c = class { static { } ['m']() { return super.x; } };\
            const q = true ? .5 : .8; const q2 = false?.8:.25;\
            tag`v=${arrow(a + b + v)}` + '|' + (q + q2) + '|' + typeof nt + '|' + typeof im;\
        ";
        let w = vm.eval_ts(es_features).unwrap();
        assert_eq!(vm.format_word(w), "v=19|0.75|undefined|string");
    }

    #[test]
    fn falsifier_class_expr_destructuring_defaults_rest_holes() {
        let mut vm = RegVm::new(JsPolicy::default());
        let cls_script = "\
            class Base { constructor(x) { this.x = x; } }\
            const ns = { Base };\
            const C = class extends Base {\
                constructor(x) { super(x); this.y = 2; }\
                m() { return this.x + this.y; }\
            };\
            const D = class extends ns.Base {\
                constructor(x) { super(x); }\
                k() { return this.x * 3; }\
            };\
            const Named = class InnerCls {\
                m() { return 55; }\
            };\
            const Anon = class { a = 1; m() { return this.a + 41; } };\
            function makeSub() {\
                class LocalBase { constructor(v) { this.v = v; } }\
                return class extends LocalBase { getV() { return this.v * 2; } };\
            }\
            const Sub = makeSub();\
            [\
                (new C(5)).m() === 7,\
                (new D(4)).k() === 12,\
                typeof Named === 'function' && (new Named()).m() === 55,\
                typeof InnerCls === 'undefined',\
                (new Anon()).m() === 42,\
                (new Sub(21)).getV() === 42,\
            ].join(',');\
        ";
        let cw = vm.eval_ts(cls_script).unwrap();
        assert_eq!(vm.format_word(cw), "true,true,true,true,true,true");
        let seq_cls = "\
            class Base2 { constructor(z) { this.z = z; } }\
            const E = class extends Base2 { m() { return this.z + 1; } };\
            (new E(9)).m();\
        ";
        assert_eq!(vm.eval_ts(seq_cls).unwrap(), JsWord::from_num(10.0));

        let destr_script = "\
            let [,,e,h] = [1,2,3,4];\
            let d = 5, [,,e2,h2] = [10,20,30,40];\
            let [a = 1, ...r] = [undefined, 8, 9];\
            let {x: {y = 9}, ...orest} = {x: {}, z: 4, w: 5};\
            let ax = 0, bx = 0, rx = [];\
            [ax = 5, , bx, ...rx] = [undefined, 99, 7, 8, 9];\
            let sum = 0;\
            for (const {v = 2} of [{v: 3}, {}]) { sum += v; }\
            let caught = '';\
            try { throw {msg: 'ok'}; } catch ({msg}) { caught = msg; }\
            function f({a=10, b=20} = {}, ...rest) { return a + b + rest.length; }\
            const arrFn = (p, ...q) => q.length;\
            const arrDef = (p = 4, q = p + 6) => p + q;\
            [\
                e + h === 7,\
                d === 5,\
                e2 + h2 === 70,\
                a === 1,\
                r.length === 2 && r[0] === 8 && r[1] === 9,\
                y === 9,\
                orest.z === 4 && orest.w === 5 && orest.x === undefined,\
                ax === 5 && bx === 7 && rx.length === 2 && rx[1] === 9,\
                sum === 5,\
                caught === 'ok',\
                f() === 30,\
                f({a: 1}, 7, 8) === 23,\
                arrFn(1, 2, 3) === 2,\
                arrDef() === 14,\
            ].join(',');\
        ";
        let dw = vm.eval_ts(destr_script).unwrap();
        assert_eq!(
            vm.format_word(dw),
            "true,true,true,true,true,true,true,true,true,true,true,true,true,true"
        );
    }

    #[test]
    fn ec13_3_9_optional_chain_short_circuit_and_parens() {
        let mut vm = RegVm::new(JsPolicy::default());
        let ok_script = "\
            let hits = 0;\
            const boom = () => { hits++; return 0; };\
            const getNull = () => { hits++; return null; };\
            const n = null;\
            const u = undefined;\
            const r1 = n?.classList.toggle('active', true);\
            const r2 = u?.classList.toggle('active', false);\
            const r3 = n?.b[boom()].c(boom());\
            const r4 = n?.[boom()](boom()).x;\
            const r5 = n?.(boom()).x;\
            const obj = { v: 40, m(d) { return this.v + d; }, nil: null };\
            const r6 = obj.m?.(2);\
            const r7 = obj.nil?.(boom());\
            const r8 = obj.missing?.(boom());\
            const fn = (x) => x + 1;\
            const r9 = fn?.(41);\
            const r10 = (null)?.b?.c();\
            const r11 = (null?.b)?.c();\
            const deep = { b: [{ x: 10, c(y) { return this.x + y; } }] };\
            const r12 = deep?.b[0].c(5);\
            const r13 = delete n?.b.c;\
            const r14 = delete n?.b[boom()];\
            const d = { b: { c: 1 } };\
            const r15 = delete d?.b.c;\
            const baseHitsBefore = hits;\
            const r16 = getNull()?.a.b(boom());\
            const baseHits = hits - baseHitsBefore;\
            [\
                r1 === undefined, r2 === undefined, r3 === undefined, r4 === undefined,\
                r5 === undefined, r6 === 42, r7 === undefined, r8 === undefined,\
                r9 === 42, r10 === undefined, r11 === undefined, r12 === 15,\
                r13 === true, r14 === true, r15 === true && !('c' in d.b),\
                r16 === undefined, baseHits === 1, hits === 1,\
            ].join(',');\
        ";
        let out = vm.eval_ts(ok_script).unwrap();
        assert_eq!(
            vm.format_word(out),
            "true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,true"
        );
        assert!(matches!(vm.eval_ts("let a = null; (a?.b).c();"), Err(JsTrap::TypeError(_))));
        let out_inc = vm
            .eval_ts("let k = 0, caught = false; const inc = () => { k++; return 'c'; }; let a = undefined; try { (a?.b)[inc()]; } catch (e) { caught = e instanceof TypeError; } caught + '|' + k;")
            .unwrap();
        assert_eq!(vm.format_word(out_inc), "true|1");
        assert!(matches!(vm.eval_ts("({}).b.c();"), Err(JsTrap::TypeError(_))));
        assert!(matches!(vm.eval_ts("({ b: null })?.b.c();"), Err(JsTrap::TypeError(_))));
        assert!(matches!(vm.eval_ts("let a = {}; a?.b.c = 1;"), Err(JsTrap::ParseError(_))));
        assert!(matches!(vm.eval_ts("let a = {}; a?.b.c++;"), Err(JsTrap::ParseError(_))));
    }

    #[test]
    fn counterfactual_k1_lex_parse_generalization() {
        let mut vm = RegVm::new(JsPolicy::default());
        let trailing = "1..toString() + '|' + 1..valueOf() + '|' + 0..toPrecision(2) + '|' + (1.e2 === 100);";
        let tw = vm.eval_ts(trailing).unwrap();
        assert_eq!(vm.format_word(tw), "1|1|0.0|true");
        assert_ne!(vm.format_word(tw), "1|1|0|false");

        let asi_src = "\
            function f(x){ return\n if (x) {} for (;false;) {} return 7; }\n\
            function g(){ if (false) { return\n for (;false;) {} } return 7; }\n\
            let sum = 0;\n\
            outer: for (let i = 0; i < 3; i++) { sum += i; continue\n outer; }\n\
            let a = 1; a\n++a;\n\
            (f(true) === undefined ? 1 : 0) + g() + sum + a;\n\
        ";
        assert_eq!(vm.eval_ts(asi_src), Ok(JsWord::from_num(13.0)));
        assert!(matches!(vm.eval_ts("const g = (x\n => x);"), Err(JsTrap::ParseError(_))));

        let annex_b = "<!-- html open\nlet v = 10;\n--> html close\nlet n = 4;\nwhile (n-- > 2) { v += 16; }\nv;";
        assert_eq!(vm.eval_ts(annex_b), Ok(JsWord::from_num(42.0)));

        let tpl = "\
            const tag = (s, x) => s[0] + x;\n\
            `${function(){ return 20; }()}#${({a: 22}).a}#${tag`t=${function(){ return 9; }()}`}`;\n\
        ";
        let tpl_w = vm.eval_ts(tpl).unwrap();
        assert_eq!(vm.format_word(tpl_w), "20#22#t=9");

        let for_in_of = "\
            const a = ['x']; const o = { k: '' };\n\
            const seen = [];\n\
            for (a[0] in { p: 1, q: 2 }) { seen.push(a[0]); }\n\
            for (o.k of [3, 4]) { seen.push(o.k); }\n\
            const fn = v => v;\n\
            for (fn('p' in { p: 1 }); false; ) {}\n\
            for (['p' in { p: 1 }]; false; ) {}\n\
            for (true ? ('p' in { p: 1 }) : 0; false; ) {}\n\
            for ({ z: 'p' in { p: 1 } }; false; ) {}\n\
            for ((() => { return 'p' in { p: 1 }; })(); false; ) {}\n\
            seen.join(',') + '|' + a[0] + '|' + o.k;\n\
        ";
        let fw = vm.eval_ts(for_in_of).unwrap();
        assert_eq!(vm.format_word(fw), "p,q,3,4|q|4");

        let hash_ok = vm.eval_ts("const o = {\"#COMMENT\": 42}; o['#COMMENT'];").unwrap();
        assert_eq!(hash_ok, JsWord::from_num(42.0));
        assert!(matches!(vm.eval_ts("const o = {}; o.#priv;"), Err(JsTrap::ParseError(_))));

        assert_eq!(
            vm.eval_ts("const k = '__proto__'; const o = {}; o[k] = { p: 1 }; o.p;"),
            Ok(JsWord::from_num(1.0))
        );
        assert!(matches!(
            vm.eval_ts("const k = '__proto__'; Element.prototype[k] = { p: 1 };"),
            Err(JsTrap::PrototypePollutionBlocked)
        ));
        assert!(matches!(vm.eval_ts("eval('1+1');"), Err(JsTrap::DynamicCodeForbidden)));
        assert!(matches!(vm.eval_ts("Function('return 1');"), Err(JsTrap::DynamicCodeForbidden)));
        assert!(matches!(vm.eval_ts("window.import('/mod.js');"), Err(JsTrap::DynamicCodeForbidden)));
        let dyn_imp = vm.eval_ts("import('/mod.js');").expect("dynamic import returns rejected Promise");
        assert!(dyn_imp.as_prom_id().is_some());
        assert_eq!(vm.drain_requested_modules(), vec!["/mod.js".to_string()]);
        assert!(vm.eval_ts("if (false) import('/mod.js'); 7;").is_ok());
        assert!(matches!(vm.eval_ts("(0, eval)('1+1');"), Err(JsTrap::DynamicCodeForbidden)));
    }

    #[test]
    fn counterfactual_computed_member_call_this_and_once() {
        let mut vm = RegVm::new(JsPolicy::default());
        let src = "\
            const x = [1, 2, 3];\n\
            x['push'](x['shift']());\n\
            let objHits = 0, keyHits = 0;\n\
            const box = { base: 40, add(d) { return this.base + d; } };\n\
            const getBox = () => { objHits++; return box; };\n\
            const getKey = () => { keyHits++; return 'add'; };\n\
            const r1 = getBox()[getKey()](2);\n\
            const r2 = getBox()?.[getKey()](2);\n\
            const r3 = box[getKey()]?.(2);\n\
            let boomHits = 0;\n\
            const boom = () => { boomHits++; return 'add'; };\n\
            const r4 = null?.[boom()](boom());\n\
            const bound = box.add.bind({ base: 100 });\n\
            const holder = { base: 1, b: bound };\n\
            const r5 = holder['b'](5);\n\
            [x.join(','), objHits, keyHits, r1, r2, r3, r4 === undefined, boomHits, r5].join('|');\n\
        ";
        let w = vm.eval_ts(src).unwrap();
        assert_eq!(vm.format_word(w), "2,3,1|2|3|42|42|42|true|0|105");
        assert!(matches!(vm.eval_ts("const o = { a: 123 }; o['a']();"), Err(JsTrap::TypeError(_))));
    }

    #[test]
    fn counterfactual_postfix_vs_prefix_update() {
        let mut vm = RegVm::new(JsPolicy::default());
        let src = "\
            let x = 0; const postX = x++;\n\
            const s = 'ab'; let D = 0; const c0 = s.charAt(D++); const c1 = s.charAt(D++);\n\
            let y = 5; y = y++;\n\
            let baseHits = 0;\n\
            const arr = [10, 20];\n\
            const getArr = () => { baseHits++; return arr; };\n\
            let k = 0; const postElem = getArr()[k++]++;\n\
            let strN = '0'; const postStr = strN++;\n\
            let preStr = '5'; const preVal = ++preStr;\n\
            let obj = { c: 3 }; const postProp = obj.c--;\n\
            let ox = { p: 1 }; ox = ox.p++;\n\
            gUp = 10; const postG = gUp++;\n\
            let closed = 7; const incUp = () => closed++; const postUp = incUp();\n\
            let forSum = 0; for (let i = 0; i < 5; i++) { forSum += i; }\n\
            [postX, x, c0, c1, D, y, postElem, arr[0], k, baseHits, postStr, strN, preVal, preStr, postProp, obj.c, ox, postG, gUp, postUp, closed, forSum].join('|');\n\
        ";
        let w = vm.eval_ts(src).unwrap();
        assert_eq!(
            vm.format_word(w),
            "0|1|a|b|2|5|10|11|1|1|0|1|6|6|3|2|1|10|11|7|8|10"
        );
        assert_ne!(vm.format_word(w), "1|1|b|b|2|6|11|11|1|1|01|01|51|51|2|2|2|11|11|8|8|10");
        assert!(matches!(vm.eval_ts("const z = 1; z++;"), Err(JsTrap::TypeError(_))));
    }
}
