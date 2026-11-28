//! Modern JavaScript/TypeScript lexer for the ZeroJS V2 register compiler.

use crate::zero_js_ast::JsTrap;

#[derive(Clone, Debug, PartialEq)]
pub enum TplPiece {
    Lit(String),
    Expr(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum RegTok {
    Let, Const, Var, Function, Return, If, Else, While, Do, For, Of, In,
    Switch, Case, Default, Break, Continue, Try, Catch, Finally, Throw,
    Class, Extends, Super, New, This, Async, Await, Typeof, True, False, Null, Undefined,
    Num(f64), Str(String), Template(Vec<TplPiece>), Ident(String),
    LParen, RParen, LBrace, RBrace, LBracket, RBracket,
    Semi, Comma, Dot, Colon, Question, QDot, QQuestion, Arrow, Spread,
    Plus, Minus, Star, StarStar, Slash, Percent,
    PlusEq, MinusEq, StarEq, SlashEq, PlusPlus, MinusMinus,
    Eq, EqEq, EqEqEq, Bang, BangEq, BangEqEq,
    Lt, LtEq, Gt, GtEq, AndAnd, OrOr,
    BitAnd, BitOr, BitXor, BitNot, Shl, Shr, Ushr,
    Eof,
}

pub fn lex_reg(src: &str) -> Result<Vec<RegTok>, JsTrap> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i: usize = 0;

    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c.is_ascii_whitespace() { i = i.saturating_add(1); continue; }
        if c == b'/' && b.get(i.saturating_add(1)).copied() == Some(b'/') {
            i = i.saturating_add(2);
            while i < b.len() && b.get(i).copied().unwrap_or(0) != b'\n' { i = i.saturating_add(1); }
            continue;
        }
        if c == b'/' && b.get(i.saturating_add(1)).copied() == Some(b'*') {
            i = skip_block_comment(b, i)?;
            continue;
        }
        if c == b'"' || c == b'\'' {
            let (s, next) = read_str(b, i, c)?;
            out.push(RegTok::Str(s));
            i = next;
            continue;
        }
        if c == b'`' {
            let (pieces, next) = read_template(src, b, i)?;
            out.push(RegTok::Template(pieces));
            i = next;
            continue;
        }
        if c.is_ascii_digit() {
            let (n, next) = read_num(src, b, i)?;
            out.push(RegTok::Num(n));
            i = next;
            continue;
        }
        if is_ident_start(c) {
            let start = i;
            while i < b.len() && is_ident_cont(b.get(i).copied().unwrap_or(0)) { i = i.saturating_add(1); }
            out.push(kw_or_ident(src.get(start..i).unwrap_or("")));
            continue;
        }
        let (tok, step) = read_op(b, i)?;
        out.push(tok);
        i = i.saturating_add(step);
    }
    out.push(RegTok::Eof);
    Ok(out)
}

fn skip_block_comment(b: &[u8], mut i: usize) -> Result<usize, JsTrap> {
    i = i.saturating_add(2);
    while i.saturating_add(1) < b.len() {
        if b.get(i).copied() == Some(b'*') && b.get(i.saturating_add(1)).copied() == Some(b'/') {
            return Ok(i.saturating_add(2));
        }
        i = i.saturating_add(1);
    }
    Err(JsTrap::ParseError("unclosed block comment".to_string()))
}

fn read_str(b: &[u8], start: usize, q: u8) -> Result<(String, usize), JsTrap> {
    let mut s = String::new();
    let mut i = start.saturating_add(1);
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == q { return Ok((s, i.saturating_add(1))); }
        if c == b'\\' {
            i = i.saturating_add(1);
            let e = b.get(i).copied().ok_or_else(|| JsTrap::ParseError("bad escape".to_string()))?;
            s.push(match e {
                b'n' => '\n', b'r' => '\r', b't' => '\t',
                b'\\' => '\\', b'"' => '"', b'\'' => '\'', b'`' => '`',
                other => char::from(other),
            });
            i = i.saturating_add(1);
            continue;
        }
        s.push(char::from(c));
        i = i.saturating_add(1);
    }
    Err(JsTrap::ParseError("unterminated string".to_string()))
}

fn read_template(src: &str, b: &[u8], start: usize) -> Result<(Vec<TplPiece>, usize), JsTrap> {
    let mut pieces = Vec::new();
    let mut lit = String::new();
    let mut i = start.saturating_add(1);
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == b'`' {
            if !lit.is_empty() || pieces.is_empty() { pieces.push(TplPiece::Lit(lit)); }
            return Ok((pieces, i.saturating_add(1)));
        }
        if c == b'\\' {
            i = i.saturating_add(1);
            let e = b.get(i).copied().unwrap_or(0);
            lit.push(match e { b'n' => '\n', b't' => '\t', b'r' => '\r', x => char::from(x) });
            i = i.saturating_add(1);
            continue;
        }
        if c == b'$' && b.get(i.saturating_add(1)).copied() == Some(b'{') {
            if !lit.is_empty() { pieces.push(TplPiece::Lit(std::mem::take(&mut lit))); }
            i = i.saturating_add(2);
            let expr_start = i;
            let mut depth: usize = 1;
            while i < b.len() && depth > 0 {
                match b.get(i).copied().unwrap_or(0) {
                    b'{' => depth = depth.saturating_add(1),
                    b'}' => depth = depth.saturating_sub(1),
                    _ => {}
                }
                if depth > 0 { i = i.saturating_add(1); }
            }
            if depth != 0 { return Err(JsTrap::ParseError("unterminated template expr".to_string())); }
            pieces.push(TplPiece::Expr(src.get(expr_start..i).unwrap_or("").to_string()));
            i = i.saturating_add(1);
            continue;
        }
        lit.push(char::from(c));
        i = i.saturating_add(1);
    }
    Err(JsTrap::ParseError("unterminated template literal".to_string()))
}

fn read_num(src: &str, b: &[u8], start: usize) -> Result<(f64, usize), JsTrap> {
    let mut i = start;
    if b.get(i).copied() == Some(b'0') && matches!(b.get(i.saturating_add(1)).copied(), Some(b'x' | b'X')) {
        i = i.saturating_add(2);
        let hex_start = i;
        while i < b.len() && (b.get(i).copied().unwrap_or(0).is_ascii_hexdigit() || b.get(i).copied() == Some(b'_')) {
            i = i.saturating_add(1);
        }
        let clean: String = src.get(hex_start..i).unwrap_or("0").chars().filter(|&c| c != '_').collect();
        let v = u64::from_str_radix(&clean, 16).map_err(|_| JsTrap::ParseError("bad hex".to_string()))?;
        return Ok((v as f64, i));
    }
    let mut saw_dot = false;
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c.is_ascii_digit() || c == b'_' { i = i.saturating_add(1); }
        else if c == b'.' && !saw_dot && b.get(i.saturating_add(1)).copied().is_some_and(|x| x.is_ascii_digit()) {
            saw_dot = true;
            i = i.saturating_add(1);
        } else if matches!(c, b'e' | b'E') {
            i = i.saturating_add(1);
            if matches!(b.get(i).copied(), Some(b'+' | b'-')) { i = i.saturating_add(1); }
        } else { break; }
    }
    let clean: String = src.get(start..i).unwrap_or("0").chars().filter(|&c| c != '_').collect();
    let n = clean.parse::<f64>().map_err(|_| JsTrap::ParseError(format!("bad num: {clean}")))?;
    Ok((n, i))
}

fn is_ident_start(c: u8) -> bool { c.is_ascii_alphabetic() || c == b'_' || c == b'$' }
fn is_ident_cont(c: u8) -> bool { is_ident_start(c) || c.is_ascii_digit() }

fn kw_or_ident(w: &str) -> RegTok {
    match w {
        "let" => RegTok::Let, "const" => RegTok::Const, "var" => RegTok::Var,
        "function" => RegTok::Function, "return" => RegTok::Return, "if" => RegTok::If,
        "else" => RegTok::Else, "while" => RegTok::While, "do" => RegTok::Do,
        "for" => RegTok::For, "of" => RegTok::Of, "in" => RegTok::In,
        "switch" => RegTok::Switch, "case" => RegTok::Case, "default" => RegTok::Default,
        "break" => RegTok::Break, "continue" => RegTok::Continue,
        "try" => RegTok::Try, "catch" => RegTok::Catch, "finally" => RegTok::Finally,
        "throw" => RegTok::Throw, "class" => RegTok::Class, "extends" => RegTok::Extends,
        "super" => RegTok::Super, "new" => RegTok::New,
        "this" => RegTok::This, "async" => RegTok::Async, "await" => RegTok::Await,
        "typeof" => RegTok::Typeof, "true" => RegTok::True, "false" => RegTok::False,
        "null" => RegTok::Null, "undefined" => RegTok::Undefined,
        _ => RegTok::Ident(w.to_string()),
    }
}

fn read_op(b: &[u8], i: usize) -> Result<(RegTok, usize), JsTrap> {
    let b0 = b.get(i).copied().unwrap_or(0);
    let b1 = b.get(i.saturating_add(1)).copied().unwrap_or(0);
    let b2 = b.get(i.saturating_add(2)).copied().unwrap_or(0);
    let hit = match (b0, b1, b2) {
        (b'=', b'=', b'=') => Some((RegTok::EqEqEq, 3)), (b'!', b'=', b'=') => Some((RegTok::BangEqEq, 3)),
        (b'>', b'>', b'>') => Some((RegTok::Ushr, 3)), (b'.', b'.', b'.') => Some((RegTok::Spread, 3)),
        (b'=', b'=', _) => Some((RegTok::EqEq, 2)), (b'!', b'=', _) => Some((RegTok::BangEq, 2)),
        (b'<', b'=', _) => Some((RegTok::LtEq, 2)), (b'>', b'=', _) => Some((RegTok::GtEq, 2)),
        (b'&', b'&', _) => Some((RegTok::AndAnd, 2)), (b'|', b'|', _) => Some((RegTok::OrOr, 2)),
        (b'?', b'?', _) => Some((RegTok::QQuestion, 2)), (b'?', b'.', _) => Some((RegTok::QDot, 2)),
        (b'*', b'*', _) => Some((RegTok::StarStar, 2)), (b'<', b'<', _) => Some((RegTok::Shl, 2)),
        (b'>', b'>', _) => Some((RegTok::Shr, 2)), (b'+', b'=', _) => Some((RegTok::PlusEq, 2)),
        (b'-', b'=', _) => Some((RegTok::MinusEq, 2)), (b'*', b'=', _) => Some((RegTok::StarEq, 2)),
        (b'/', b'=', _) => Some((RegTok::SlashEq, 2)), (b'+', b'+', _) => Some((RegTok::PlusPlus, 2)),
        (b'-', b'-', _) => Some((RegTok::MinusMinus, 2)), (b'=', b'>', _) => Some((RegTok::Arrow, 2)),
        (b'(', _, _) => Some((RegTok::LParen, 1)), (b')', _, _) => Some((RegTok::RParen, 1)),
        (b'{', _, _) => Some((RegTok::LBrace, 1)), (b'}', _, _) => Some((RegTok::RBrace, 1)),
        (b'[', _, _) => Some((RegTok::LBracket, 1)), (b']', _, _) => Some((RegTok::RBracket, 1)),
        (b';', _, _) => Some((RegTok::Semi, 1)), (b',', _, _) => Some((RegTok::Comma, 1)),
        (b'.', _, _) => Some((RegTok::Dot, 1)), (b':', _, _) => Some((RegTok::Colon, 1)),
        (b'?', _, _) => Some((RegTok::Question, 1)), (b'+', _, _) => Some((RegTok::Plus, 1)),
        (b'-', _, _) => Some((RegTok::Minus, 1)), (b'*', _, _) => Some((RegTok::Star, 1)),
        (b'/', _, _) => Some((RegTok::Slash, 1)), (b'%', _, _) => Some((RegTok::Percent, 1)),
        (b'=', _, _) => Some((RegTok::Eq, 1)), (b'!', _, _) => Some((RegTok::Bang, 1)),
        (b'<', _, _) => Some((RegTok::Lt, 1)), (b'>', _, _) => Some((RegTok::Gt, 1)),
        (b'&', _, _) => Some((RegTok::BitAnd, 1)), (b'|', _, _) => Some((RegTok::BitOr, 1)),
        (b'^', _, _) => Some((RegTok::BitXor, 1)), (b'~', _, _) => Some((RegTok::BitNot, 1)),
        _ => None,
    };
    hit.ok_or_else(|| JsTrap::ParseError(format!("unexpected byte: {}", char::from(b0))))
}
