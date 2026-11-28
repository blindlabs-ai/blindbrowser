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
    Class, Extends, Super, New, This, Async, Await, Typeof, Delete, Void, Instanceof,
    True, False, Null, Undefined,
    Num(f64), Str(String), Template(Vec<TplPiece>), Ident(String),
    PrivateIdent(String), Regex(String, String),
    LParen, RParen, LBrace, RBrace, LBracket, RBracket,
    Semi, Comma, Dot, Colon, Question, QDot, QQuestion, Arrow, Spread,
    Plus, Minus, Star, StarStar, Slash, Percent,
    PlusEq, MinusEq, StarEq, SlashEq, PercentEq, StarStarEq,
    BitAndEq, BitOrEq, BitXorEq, ShlEq, ShrEq, UshrEq,
    AndAndEq, OrOrEq, QQuestionEq,
    PlusPlus, MinusMinus,
    Eq, EqEq, EqEqEq, Bang, BangEq, BangEqEq,
    Lt, LtEq, Gt, GtEq, AndAnd, OrOr,
    BitAnd, BitOr, BitXor, BitNot, Shl, Shr, Ushr,
    Eof,
}

pub fn lex_reg(src: &str) -> Result<Vec<RegTok>, JsTrap> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut i: usize = 0;

    if b.starts_with(b"#!") {
        while i < b.len() && b.get(i).copied().unwrap_or(0) != b'\n' {
            i = i.saturating_add(1);
        }
    }

    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c.is_ascii_whitespace() {
            i = i.saturating_add(1);
            continue;
        }
        if c >= 0x80 {
            let ch = src.get(i..).and_then(|s| s.chars().next()).unwrap_or('\0');
            let step = ch.len_utf8().max(1);
            if ch.is_whitespace() || ch == '\u{feff}' {
                i = i.saturating_add(step);
                continue;
            }
            if ch.is_alphabetic() || ch == '_' || ch == '$' {
                let start = i;
                i = read_utf8_ident(src, b, i);
                out.push(kw_or_ident(src.get(start..i).unwrap_or("")));
                continue;
            }
            i = i.saturating_add(step);
            continue;
        }
        if c == b'/' && b.get(i.saturating_add(1)).copied() == Some(b'/') {
            i = i.saturating_add(2);
            while i < b.len() && b.get(i).copied().unwrap_or(0) != b'\n' {
                i = i.saturating_add(1);
            }
            continue;
        }
        if c == b'/' && b.get(i.saturating_add(1)).copied() == Some(b'*') {
            i = skip_block_comment(b, i)?;
            continue;
        }
        if c == b'/' && !prev_ends_expr(out.last()) {
            let (pat, flags, next) = read_regex(src, b, i)?;
            out.push(RegTok::Regex(pat, flags));
            i = next;
            continue;
        }
        if c == b'#' && b.get(i.saturating_add(1)).copied().is_some_and(is_ident_start) {
            let start = i;
            i = i.saturating_add(1);
            i = read_utf8_ident(src, b, i);
            out.push(RegTok::PrivateIdent(src.get(start..i).unwrap_or("#").to_string()));
            continue;
        }
        if c == b'"' || c == b'\'' {
            let (s, next) = read_str(src, b, i, c)?;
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
        if c.is_ascii_digit()
            || (c == b'.' && b.get(i.saturating_add(1)).copied().is_some_and(|x| x.is_ascii_digit()))
        {
            let (n, next) = read_num(src, b, i)?;
            out.push(RegTok::Num(n));
            i = next;
            continue;
        }
        if is_ident_start(c) {
            let start = i;
            i = read_utf8_ident(src, b, i);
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

fn prev_ends_expr(prev: Option<&RegTok>) -> bool {
    matches!(
        prev,
        Some(
            RegTok::Ident(_)
                | RegTok::PrivateIdent(_)
                | RegTok::Num(_)
                | RegTok::Str(_)
                | RegTok::Template(_)
                | RegTok::Regex(_, _)
                | RegTok::True
                | RegTok::False
                | RegTok::Null
                | RegTok::Undefined
                | RegTok::This
                | RegTok::Super
                | RegTok::RParen
                | RegTok::RBracket
                | RegTok::PlusPlus
                | RegTok::MinusMinus
        )
    )
}

fn read_utf8_ident(src: &str, b: &[u8], mut i: usize) -> usize {
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if is_ident_cont(c) {
            i = i.saturating_add(1);
        } else if c >= 0x80 {
            let ch = src.get(i..).and_then(|s| s.chars().next()).unwrap_or('\0');
            if ch.is_alphanumeric() || ch == '_' || ch == '$' {
                i = i.saturating_add(ch.len_utf8().max(1));
            } else {
                break;
            }
        } else {
            break;
        }
    }
    i
}

fn read_regex(src: &str, b: &[u8], start: usize) -> Result<(String, String, usize), JsTrap> {
    let mut pat = String::new();
    let mut i = start.saturating_add(1);
    let mut in_class = false;
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == b'\\' {
            pat.push('\\');
            i = i.saturating_add(1);
            if i >= b.len() {
                return Err(JsTrap::ParseError("unterminated regex escape".to_string()));
            }
            let ch = src.get(i..).and_then(|s| s.chars().next()).unwrap_or('\0');
            if ch == '\n' || ch == '\r' {
                return Err(JsTrap::ParseError("unterminated regex".to_string()));
            }
            pat.push(ch);
            i = i.saturating_add(ch.len_utf8().max(1));
            continue;
        }
        if c == b'[' {
            in_class = true;
            pat.push('[');
            i = i.saturating_add(1);
            continue;
        }
        if c == b']' {
            in_class = false;
            pat.push(']');
            i = i.saturating_add(1);
            continue;
        }
        if c == b'/' && !in_class {
            i = i.saturating_add(1);
            let fstart = i;
            while i < b.len() && b.get(i).copied().unwrap_or(0).is_ascii_alphabetic() {
                i = i.saturating_add(1);
            }
            let flags = src.get(fstart..i).unwrap_or("").to_string();
            return Ok((pat, flags, i));
        }
        if c == b'\n' || c == b'\r' {
            return Err(JsTrap::ParseError("unterminated regex".to_string()));
        }
        let ch = src.get(i..).and_then(|s| s.chars().next()).unwrap_or('\0');
        pat.push(ch);
        i = i.saturating_add(ch.len_utf8().max(1));
    }
    Err(JsTrap::ParseError("unterminated regex".to_string()))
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

fn decode_hex_n(src: &str, start: usize, len: usize) -> Option<u32> {
    let slice = src.get(start..start.saturating_add(len))?;
    if slice.len() == len && slice.bytes().all(|x| x.is_ascii_hexdigit()) {
        u32::from_str_radix(slice, 16).ok()
    } else {
        None
    }
}

fn read_escape(src: &str, b: &[u8], esc_pos: usize) -> Result<(Option<char>, usize), JsTrap> {
    let e = b.get(esc_pos).copied().ok_or_else(|| JsTrap::ParseError("bad escape".to_string()))?;
    let next = esc_pos.saturating_add(1);
    match e {
        b'n' => Ok((Some('\n'), next)),
        b'r' => Ok((Some('\r'), next)),
        b't' => Ok((Some('\t'), next)),
        b'0' => Ok((Some('\0'), next)),
        b'b' => Ok((Some('\u{0008}'), next)),
        b'f' => Ok((Some('\u{000C}'), next)),
        b'v' => Ok((Some('\u{000B}'), next)),
        b'\\' => Ok((Some('\\'), next)),
        b'"' => Ok((Some('"'), next)),
        b'\'' => Ok((Some('\''), next)),
        b'`' => Ok((Some('`'), next)),
        b'/' => Ok((Some('/'), next)),
        b'\n' => Ok((None, next)),
        b'\r' => {
            if b.get(next).copied() == Some(b'\n') {
                Ok((None, next.saturating_add(1)))
            } else {
                Ok((None, next))
            }
        }
        b'x' => {
            if let Some(v) = decode_hex_n(src, next, 2) {
                Ok((char::from_u32(v), next.saturating_add(2)))
            } else {
                Ok((Some('x'), next))
            }
        }
        b'u' => {
            if b.get(next).copied() == Some(b'{') {
                let mut j = next.saturating_add(1);
                let hstart = j;
                while j < b.len() && b.get(j).copied().unwrap_or(0) != b'}' {
                    j = j.saturating_add(1);
                }
                let hex = src.get(hstart..j).unwrap_or("0");
                let v = u32::from_str_radix(hex, 16).unwrap_or(0xFFFD);
                let after = if b.get(j).copied() == Some(b'}') { j.saturating_add(1) } else { j };
                Ok((Some(char::from_u32(v).unwrap_or('\u{FFFD}')), after))
            } else if let Some(hi) = decode_hex_n(src, next, 4) {
                let after_hi = next.saturating_add(4);
                if (0xD800..=0xDBFF).contains(&hi)
                    && b.get(after_hi).copied() == Some(b'\\')
                    && b.get(after_hi.saturating_add(1)).copied() == Some(b'u')
                {
                    if let Some(lo) = decode_hex_n(src, after_hi.saturating_add(2), 4) {
                        if (0xDC00..=0xDFFF).contains(&lo) {
                            let cp = 0x10000_u32
                                .saturating_add((hi.saturating_sub(0xD800)) << 10)
                                .saturating_add(lo.saturating_sub(0xDC00));
                            return Ok((
                                Some(char::from_u32(cp).unwrap_or('\u{FFFD}')),
                                after_hi.saturating_add(6),
                            ));
                        }
                    }
                }
                Ok((Some(char::from_u32(hi).unwrap_or('\u{FFFD}')), after_hi))
            } else {
                Ok((Some('u'), next))
            }
        }
        _ => {
            let ch = src.get(esc_pos..).and_then(|s| s.chars().next()).unwrap_or('\0');
            Ok((Some(ch), esc_pos.saturating_add(ch.len_utf8().max(1))))
        }
    }
}

fn read_str(src: &str, b: &[u8], start: usize, q: u8) -> Result<(String, usize), JsTrap> {
    let mut s = String::new();
    let mut i = start.saturating_add(1);
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == q {
            return Ok((s, i.saturating_add(1)));
        }
        if c == b'\\' {
            let (ch_opt, next) = read_escape(src, b, i.saturating_add(1))?;
            if let Some(ch) = ch_opt {
                s.push(ch);
            }
            i = next;
            continue;
        }
        let ch = src.get(i..).and_then(|t| t.chars().next()).unwrap_or('\0');
        s.push(ch);
        i = i.saturating_add(ch.len_utf8().max(1));
    }
    Err(JsTrap::ParseError("unterminated string".to_string()))
}

fn skip_nested_template(
    src: &str,
    b: &[u8],
    start: usize,
    tpl_depth: usize,
) -> Result<usize, JsTrap> {
    if tpl_depth > 64 {
        return Err(JsTrap::ParseError("template nesting too deep".to_string()));
    }
    let mut i = start.saturating_add(1);
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == b'\\' {
            i = i.saturating_add(1);
            if let Some(ch) = src.get(i..).and_then(|s| s.chars().next()) {
                i = i.saturating_add(ch.len_utf8().max(1));
            }
            continue;
        }
        if c == b'`' {
            return Ok(i.saturating_add(1));
        }
        if c == b'$' && b.get(i.saturating_add(1)).copied() == Some(b'{') {
            let expr_end = scan_template_expr_end(src, b, i.saturating_add(2), tpl_depth)?;
            i = expr_end.saturating_add(1);
            continue;
        }
        if c >= 0x80 {
            let step = src.get(i..).and_then(|s| s.chars().next()).map_or(1, |ch| ch.len_utf8().max(1));
            i = i.saturating_add(step);
        } else {
            i = i.saturating_add(1);
        }
    }
    Err(JsTrap::ParseError("unterminated template literal".to_string()))
}

fn scan_template_expr_end(
    src: &str,
    b: &[u8],
    start: usize,
    tpl_depth: usize,
) -> Result<usize, JsTrap> {
    let mut i = start;
    let mut depth: usize = 1;
    let mut prev_non_ws: u8 = 0;
    while i < b.len() && depth > 0 {
        let x = b.get(i).copied().unwrap_or(0);
        if x.is_ascii_whitespace() {
            i = i.saturating_add(1);
            continue;
        }
        if x == b'/' && b.get(i.saturating_add(1)).copied() == Some(b'/') {
            i = i.saturating_add(2);
            while i < b.len() && b.get(i).copied().unwrap_or(0) != b'\n' {
                i = i.saturating_add(1);
            }
            continue;
        }
        if x == b'/' && b.get(i.saturating_add(1)).copied() == Some(b'*') {
            i = skip_block_comment(b, i)?;
            continue;
        }
        if x == b'/'
            && !prev_non_ws.is_ascii_alphanumeric()
            && !matches!(prev_non_ws, b'_' | b'$' | b')' | b']' | b'"' | b'\'' | b'`' | b'/')
        {
            if let Ok((_, _, next)) = read_regex(src, b, i) {
                i = next;
                prev_non_ws = b'/';
                continue;
            }
        }
        if x == b'"' || x == b'\'' {
            let q = x;
            i = i.saturating_add(1);
            while i < b.len() {
                let c = b.get(i).copied().unwrap_or(0);
                if c == b'\\' {
                    i = i.saturating_add(1);
                    if let Some(ch) = src.get(i..).and_then(|s| s.chars().next()) {
                        i = i.saturating_add(ch.len_utf8().max(1));
                    }
                    continue;
                }
                if c == q {
                    i = i.saturating_add(1);
                    break;
                }
                let step = if c >= 0x80 {
                    src.get(i..).and_then(|s| s.chars().next()).map_or(1, |ch| ch.len_utf8().max(1))
                } else {
                    1
                };
                i = i.saturating_add(step);
            }
            prev_non_ws = q;
            continue;
        }
        if x == b'`' {
            i = skip_nested_template(src, b, i, tpl_depth.saturating_add(1))?;
            prev_non_ws = b'`';
            continue;
        }
        if x == b'{' {
            depth = depth.saturating_add(1);
            prev_non_ws = b'{';
            i = i.saturating_add(1);
            continue;
        }
        if x == b'}' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Ok(i);
            }
            prev_non_ws = b'}';
            i = i.saturating_add(1);
            continue;
        }
        if x >= 0x80 {
            let step = src.get(i..).and_then(|s| s.chars().next()).map_or(1, |ch| ch.len_utf8().max(1));
            prev_non_ws = b'_';
            i = i.saturating_add(step);
        } else {
            prev_non_ws = x;
            i = i.saturating_add(1);
        }
    }
    Err(JsTrap::ParseError("unterminated template expr".to_string()))
}

fn read_template(src: &str, b: &[u8], start: usize) -> Result<(Vec<TplPiece>, usize), JsTrap> {
    let mut pieces = Vec::new();
    let mut lit = String::new();
    let mut i = start.saturating_add(1);
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == b'`' {
            if !lit.is_empty() || pieces.is_empty() {
                pieces.push(TplPiece::Lit(lit));
            }
            return Ok((pieces, i.saturating_add(1)));
        }
        if c == b'\\' {
            let (ch_opt, next) = read_escape(src, b, i.saturating_add(1))?;
            if let Some(ch) = ch_opt {
                lit.push(ch);
            }
            i = next;
            continue;
        }
        if c == b'$' && b.get(i.saturating_add(1)).copied() == Some(b'{') {
            if !lit.is_empty() {
                pieces.push(TplPiece::Lit(std::mem::take(&mut lit)));
            }
            let expr_start = i.saturating_add(2);
            let expr_end = scan_template_expr_end(src, b, expr_start, 0)?;
            pieces.push(TplPiece::Expr(src.get(expr_start..expr_end).unwrap_or("").to_string()));
            i = expr_end.saturating_add(1);
            continue;
        }
        let ch = src.get(i..).and_then(|t| t.chars().next()).unwrap_or('\0');
        lit.push(ch);
        i = i.saturating_add(ch.len_utf8().max(1));
    }
    Err(JsTrap::ParseError("unterminated template literal".to_string()))
}

fn read_num(src: &str, b: &[u8], start: usize) -> Result<(f64, usize), JsTrap> {
    let mut i = start;
    if b.get(i).copied() == Some(b'0') {
        let p = b.get(i.saturating_add(1)).copied();
        if let Some((radix, pred)) = match p {
            Some(b'x' | b'X') => Some((16_u32, (|c: u8| c.is_ascii_hexdigit()) as fn(u8) -> bool)),
            Some(b'b' | b'B') => Some((2_u32, (|c: u8| c == b'0' || c == b'1') as fn(u8) -> bool)),
            Some(b'o' | b'O') => Some((8_u32, (|c: u8| (b'0'..=b'7').contains(&c)) as fn(u8) -> bool)),
            _ => None,
        } {
            i = i.saturating_add(2);
            let dstart = i;
            while i < b.len() && (pred(b.get(i).copied().unwrap_or(0)) || b.get(i).copied() == Some(b'_')) {
                i = i.saturating_add(1);
            }
            let clean: String = src.get(dstart..i).unwrap_or("0").chars().filter(|&c| c != '_').collect();
            if b.get(i).copied() == Some(b'n') {
                i = i.saturating_add(1);
            }
            let v = u64::from_str_radix(&clean, radix)
                .map_err(|_| JsTrap::ParseError("bad radix num".to_string()))?;
            return Ok((v as f64, i));
        }
    }
    let mut saw_dot = false;
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c.is_ascii_digit() || c == b'_' {
            i = i.saturating_add(1);
        } else if c == b'.' && !saw_dot {
            let nxt = b.get(i.saturating_add(1)).copied().unwrap_or(0);
            if nxt.is_ascii_digit() || (i > start && !is_ident_start(nxt) && nxt != b'.') {
                saw_dot = true;
                i = i.saturating_add(1);
            } else {
                break;
            }
        } else if matches!(c, b'e' | b'E') {
            i = i.saturating_add(1);
            if matches!(b.get(i).copied(), Some(b'+' | b'-')) {
                i = i.saturating_add(1);
            }
        } else {
            break;
        }
    }
    let clean: String = src.get(start..i).unwrap_or("0").chars().filter(|&c| c != '_').collect();
    if b.get(i).copied() == Some(b'n') {
        i = i.saturating_add(1);
    }
    let n = clean.parse::<f64>().map_err(|_| JsTrap::ParseError(format!("bad num: {clean}")))?;
    Ok((n, i))
}

fn is_ident_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c == b'$'
}

fn is_ident_cont(c: u8) -> bool {
    is_ident_start(c) || c.is_ascii_digit()
}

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
        "typeof" => RegTok::Typeof, "delete" => RegTok::Delete, "void" => RegTok::Void,
        "instanceof" => RegTok::Instanceof,
        "true" => RegTok::True, "false" => RegTok::False,
        "null" => RegTok::Null, "undefined" => RegTok::Undefined,
        _ => RegTok::Ident(w.to_string()),
    }
}

fn read_op(b: &[u8], i: usize) -> Result<(RegTok, usize), JsTrap> {
    let b0 = b.get(i).copied().unwrap_or(0);
    let b1 = b.get(i.saturating_add(1)).copied().unwrap_or(0);
    let b2 = b.get(i.saturating_add(2)).copied().unwrap_or(0);
    let b3 = b.get(i.saturating_add(3)).copied().unwrap_or(0);
    if (b0, b1, b2, b3) == (b'>', b'>', b'>', b'=') {
        return Ok((RegTok::UshrEq, 4));
    }
    let hit = match (b0, b1, b2) {
        (b'=', b'=', b'=') => Some((RegTok::EqEqEq, 3)),
        (b'!', b'=', b'=') => Some((RegTok::BangEqEq, 3)),
        (b'>', b'>', b'>') => Some((RegTok::Ushr, 3)),
        (b'.', b'.', b'.') => Some((RegTok::Spread, 3)),
        (b'<', b'<', b'=') => Some((RegTok::ShlEq, 3)),
        (b'>', b'>', b'=') => Some((RegTok::ShrEq, 3)),
        (b'*', b'*', b'=') => Some((RegTok::StarStarEq, 3)),
        (b'&', b'&', b'=') => Some((RegTok::AndAndEq, 3)),
        (b'|', b'|', b'=') => Some((RegTok::OrOrEq, 3)),
        (b'?', b'?', b'=') => Some((RegTok::QQuestionEq, 3)),
        (b'=', b'=', _) => Some((RegTok::EqEq, 2)),
        (b'!', b'=', _) => Some((RegTok::BangEq, 2)),
        (b'<', b'=', _) => Some((RegTok::LtEq, 2)),
        (b'>', b'=', _) => Some((RegTok::GtEq, 2)),
        (b'&', b'&', _) => Some((RegTok::AndAnd, 2)),
        (b'|', b'|', _) => Some((RegTok::OrOr, 2)),
        (b'?', b'?', _) => Some((RegTok::QQuestion, 2)),
        (b'?', b'.', _) => Some((RegTok::QDot, 2)),
        (b'*', b'*', _) => Some((RegTok::StarStar, 2)),
        (b'<', b'<', _) => Some((RegTok::Shl, 2)),
        (b'>', b'>', _) => Some((RegTok::Shr, 2)),
        (b'+', b'=', _) => Some((RegTok::PlusEq, 2)),
        (b'-', b'=', _) => Some((RegTok::MinusEq, 2)),
        (b'*', b'=', _) => Some((RegTok::StarEq, 2)),
        (b'/', b'=', _) => Some((RegTok::SlashEq, 2)),
        (b'%', b'=', _) => Some((RegTok::PercentEq, 2)),
        (b'&', b'=', _) => Some((RegTok::BitAndEq, 2)),
        (b'|', b'=', _) => Some((RegTok::BitOrEq, 2)),
        (b'^', b'=', _) => Some((RegTok::BitXorEq, 2)),
        (b'+', b'+', _) => Some((RegTok::PlusPlus, 2)),
        (b'-', b'-', _) => Some((RegTok::MinusMinus, 2)),
        (b'=', b'>', _) => Some((RegTok::Arrow, 2)),
        (b'(', _, _) => Some((RegTok::LParen, 1)),
        (b')', _, _) => Some((RegTok::RParen, 1)),
        (b'{', _, _) => Some((RegTok::LBrace, 1)),
        (b'}', _, _) => Some((RegTok::RBrace, 1)),
        (b'[', _, _) => Some((RegTok::LBracket, 1)),
        (b']', _, _) => Some((RegTok::RBracket, 1)),
        (b';', _, _) => Some((RegTok::Semi, 1)),
        (b',', _, _) => Some((RegTok::Comma, 1)),
        (b'.', _, _) => Some((RegTok::Dot, 1)),
        (b':', _, _) => Some((RegTok::Colon, 1)),
        (b'?', _, _) => Some((RegTok::Question, 1)),
        (b'+', _, _) => Some((RegTok::Plus, 1)),
        (b'-', _, _) => Some((RegTok::Minus, 1)),
        (b'*', _, _) => Some((RegTok::Star, 1)),
        (b'/', _, _) => Some((RegTok::Slash, 1)),
        (b'%', _, _) => Some((RegTok::Percent, 1)),
        (b'=', _, _) => Some((RegTok::Eq, 1)),
        (b'!', _, _) => Some((RegTok::Bang, 1)),
        (b'<', _, _) => Some((RegTok::Lt, 1)),
        (b'>', _, _) => Some((RegTok::Gt, 1)),
        (b'&', _, _) => Some((RegTok::BitAnd, 1)),
        (b'|', _, _) => Some((RegTok::BitOr, 1)),
        (b'^', _, _) => Some((RegTok::BitXor, 1)),
        (b'~', _, _) => Some((RegTok::BitNot, 1)),
        _ => None,
    };
    hit.ok_or_else(|| JsTrap::ParseError(format!("unexpected byte: {}", char::from(b0))))
}
