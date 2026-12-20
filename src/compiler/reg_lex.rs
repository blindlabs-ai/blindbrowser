//! Modern JavaScript/TypeScript lexer for the ZeroJS V2 register compiler.

use crate::zero_js_ast::JsTrap;

/// Plane-15 private-use base used to represent unpaired UTF-16 surrogates (`0xD800..=0xDFFF`)
/// losslessly inside Rust `String` literals (`0xF0000..=0xF07FF`), keeping `\u{FFFD}` distinct.
pub const LONE_SURROGATE_BASE: u32 = 0xF0000;

/// Encodes a Unicode scalar or lone UTF-16 surrogate (`0xD800..=0xDFFF`) into a lossless `char`.
pub fn encode_lone_surrogate(u: u32) -> char {
    if (0xD800..=0xDFFF).contains(&u) {
        char::from_u32(LONE_SURROGATE_BASE.saturating_add(u.saturating_sub(0xD800)))
            .unwrap_or('\u{FFFD}')
    } else {
        char::from_u32(u).unwrap_or('\u{FFFD}')
    }
}

/// Decodes a Plane-15 lone-surrogate sentinel (`0xF0000..=0xF07FF`) back to `0xD800..=0xDFFF`.
pub fn decode_lone_surrogate(ch: char) -> Option<u16> {
    let cp = ch as u32;
    if (LONE_SURROGATE_BASE..LONE_SURROGATE_BASE.saturating_add(0x800)).contains(&cp) {
        Some((0xD800 + (cp - LONE_SURROGATE_BASE)) as u16)
    } else {
        None
    }
}

fn push_escaped_js_char(out: &mut String, ch: char) {
    if let Some(lo) = decode_lone_surrogate(ch).filter(|u| (0xDC00..=0xDFFF).contains(u)) {
        if let Some(hi) = out
            .chars()
            .next_back()
            .and_then(decode_lone_surrogate)
            .filter(|u| (0xD800..=0xDBFF).contains(u))
        {
            let _ = out.pop();
            let cp = 0x10000_u32
                .saturating_add((u32::from(hi).saturating_sub(0xD800)) << 10)
                .saturating_add(u32::from(lo).saturating_sub(0xDC00));
            out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
            return;
        }
    }
    out.push(ch);
}

#[derive(Clone, Debug, PartialEq)]
pub enum TplPiece {
    Lit { cooked: String, raw: String },
    Expr(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum RegTok {
    Let, Const, Var, Function, Return, If, Else, While, Do, For, Of, In,
    Switch, Case, Default, Break, Continue, Try, Catch, Finally, Throw,
    Class, Extends, Super, New, This, Async, Await, Typeof, Delete, Void, Instanceof,
    True, False, Null, Undefined,
    Num(f64), BigInt(String), Str(String), Template(Vec<TplPiece>), Ident(String),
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

fn push_tok(out: &mut Vec<RegTok>, nl_out: &mut Vec<bool>, tok: RegTok, saw_nl: &mut bool) {
    out.push(tok);
    nl_out.push(*saw_nl);
    *saw_nl = false;
}

fn skip_line_comment(src: &str, b: &[u8], mut i: usize) -> usize {
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == b'\n' || c == b'\r' {
            break;
        }
        if c >= 0x80 {
            if let Some(ch) = src.get(i..).and_then(|s| s.chars().next()) {
                if ch == '\u{2028}' || ch == '\u{2029}' {
                    break;
                }
                i = i.saturating_add(ch.len_utf8().max(1));
                continue;
            }
        }
        i = i.saturating_add(1);
    }
    i
}

pub fn lex_reg(src: &str) -> Result<(Vec<RegTok>, Vec<bool>), JsTrap> {
    let b = src.as_bytes();
    let mut out = Vec::new();
    let mut nl_out = Vec::new();
    let mut i: usize = 0;
    let mut saw_nl = true;

    let mut paren_ctrl: Vec<bool> = Vec::new();
    let mut last_rparen_ctrl = false;
    let mut brace_expr: Vec<bool> = Vec::new();
    let mut last_rbrace_expr = false;

    if b.starts_with(b"\xef\xbb\xbf") {
        i = 3;
    }
    if b.get(i..).is_some_and(|s| s.starts_with(b"#!")) {
        i = skip_line_comment(src, b, i.saturating_add(2));
    }

    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == b'\n' || c == b'\r' {
            saw_nl = true;
            i = i.saturating_add(1);
            continue;
        }
        if c.is_ascii_whitespace() { i = i.saturating_add(1); continue; }
        if c >= 0x80 {
            let ch = src.get(i..).and_then(|s| s.chars().next()).unwrap_or('\0');
            let step = ch.len_utf8().max(1);
            if ch == '\u{2028}' || ch == '\u{2029}' {
                saw_nl = true;
                i = i.saturating_add(step);
                continue;
            }
            if ch.is_whitespace() || ch == '\u{feff}' { i = i.saturating_add(step); continue; }
            if is_ident_start_char(ch) {
                if let Some((tok, next)) = read_ident_tok(src, b, i)? {
                    push_tok(&mut out, &mut nl_out, tok, &mut saw_nl);
                    i = next;
                    continue;
                }
            }
            i = i.saturating_add(step);
            continue;
        }
        if c == b'/' && b.get(i.saturating_add(1)).copied() == Some(b'/') {
            i = skip_line_comment(src, b, i.saturating_add(2));
            continue;
        }
        if c == b'<' && b.get(i..i.saturating_add(4)) == Some(b"<!--") {
            i = skip_line_comment(src, b, i.saturating_add(4));
            continue;
        }
        if saw_nl && c == b'-' && b.get(i..i.saturating_add(3)) == Some(b"-->") {
            i = skip_line_comment(src, b, i.saturating_add(3));
            continue;
        }
        if c == b'/' && b.get(i.saturating_add(1)).copied() == Some(b'*') {
            let (next, had_nl) = skip_block_comment_nl(src, b, i)?;
            if had_nl { saw_nl = true; }
            i = next;
            continue;
        }
        if c == b'/' && !prev_ends_expr(out.last(), last_rparen_ctrl, last_rbrace_expr) {
            let (pat, flags, next) = read_regex(src, b, i)?;
            push_tok(&mut out, &mut nl_out, RegTok::Regex(pat, flags), &mut saw_nl);
            i = next;
            continue;
        }
        if c == b'#' {
            if let Some((ident, next)) = read_ident_slice(src, b, i.saturating_add(1))? {
                let name = match ident {
                    IdentSlice::Borrowed(w) => format!("#{}", w),
                    IdentSlice::Escaped(s) => format!("#{}", s),
                };
                push_tok(&mut out, &mut nl_out, RegTok::PrivateIdent(name), &mut saw_nl);
                i = next;
                continue;
            }
        }
        if c == b'"' || c == b'\'' {
            let (s, next) = read_str(src, b, i, c)?;
            push_tok(&mut out, &mut nl_out, RegTok::Str(s), &mut saw_nl);
            i = next;
            continue;
        }
        if c == b'`' {
            let (pieces, next) = read_template(src, b, i)?;
            push_tok(&mut out, &mut nl_out, RegTok::Template(pieces), &mut saw_nl);
            i = next;
            continue;
        }
        if c.is_ascii_digit()
            || (c == b'.' && b.get(i.saturating_add(1)).copied().is_some_and(|x| x.is_ascii_digit()))
        {
            let (tok, next) = read_num(src, b, i)?;
            push_tok(&mut out, &mut nl_out, tok, &mut saw_nl);
            i = next;
            continue;
        }
        if is_ident_start(c) || (c == b'\\' && b.get(i.saturating_add(1)).copied() == Some(b'u')) {
            if let Some((tok, next)) = read_ident_tok(src, b, i)? {
                push_tok(&mut out, &mut nl_out, tok, &mut saw_nl);
                i = next;
                continue;
            }
        }
        let (tok, step) = read_op(b, i)?;
        if tok == RegTok::LParen {
            let len = out.len();
            let is_for_await = matches!(out.last(), Some(RegTok::Await))
                && len >= 2
                && matches!(out.get(len.saturating_sub(2)), Some(RegTok::For));
            let is_ctrl = is_for_await
                || matches!(out.last(), Some(RegTok::If | RegTok::While | RegTok::For))
                || matches!(out.last(), Some(RegTok::Ident(s)) if s == "with");
            paren_ctrl.push(is_ctrl);
        } else if tok == RegTok::RParen {
            last_rparen_ctrl = paren_ctrl.pop().unwrap_or(false);
        } else if tok == RegTok::LBrace {
            brace_expr.push(prev_lbrace_is_expr(out.last()));
        } else if tok == RegTok::RBrace {
            last_rbrace_expr = brace_expr.pop().unwrap_or(false);
        }
        push_tok(&mut out, &mut nl_out, tok, &mut saw_nl);
        i = i.saturating_add(step);
    }
    push_tok(&mut out, &mut nl_out, RegTok::Eof, &mut true);
    Ok((out, nl_out))
}

fn prev_lbrace_is_expr(prev: Option<&RegTok>) -> bool {
    matches!(prev, Some(RegTok::Ident(s)) if s == "yield")
        || matches!(
            prev,
            Some(
                RegTok::Eq | RegTok::LParen | RegTok::LBracket | RegTok::Comma | RegTok::Colon
                    | RegTok::Question | RegTok::Return | RegTok::Throw | RegTok::Case
                    | RegTok::Await | RegTok::Typeof | RegTok::Void
                    | RegTok::Delete | RegTok::In | RegTok::Of | RegTok::Instanceof | RegTok::New
                    | RegTok::Arrow | RegTok::Plus | RegTok::Minus | RegTok::Star
                    | RegTok::StarStar | RegTok::Slash | RegTok::Percent | RegTok::Bang
                    | RegTok::BitNot | RegTok::BitAnd | RegTok::BitOr | RegTok::BitXor
                    | RegTok::Shl | RegTok::Shr | RegTok::Ushr | RegTok::Lt | RegTok::LtEq
                    | RegTok::Gt | RegTok::GtEq | RegTok::EqEq | RegTok::EqEqEq | RegTok::BangEq
                    | RegTok::BangEqEq | RegTok::AndAnd | RegTok::OrOr | RegTok::QQuestion
            )
        )
}

fn prev_ends_expr(prev: Option<&RegTok>, last_rparen_ctrl: bool, last_rbrace_expr: bool) -> bool {
    match prev {
        Some(RegTok::RParen) => !last_rparen_ctrl,
        Some(RegTok::RBrace) => last_rbrace_expr,
        Some(RegTok::Ident(s)) => s != "yield",
        Some(
            RegTok::PrivateIdent(_) | RegTok::Num(_) | RegTok::BigInt(_) | RegTok::Str(_)
            | RegTok::Template(_) | RegTok::Regex(_, _) | RegTok::True | RegTok::False | RegTok::Null
            | RegTok::Undefined | RegTok::This | RegTok::Super | RegTok::Async | RegTok::RBracket
            | RegTok::PlusPlus | RegTok::MinusMinus,
        ) => true,
        _ => false,
    }
}

enum IdentSlice<'a> {
    Borrowed(&'a str),
    Escaped(String),
}

fn is_ident_start_char(ch: char) -> bool {
    ch.is_alphabetic()
        || ch == '_'
        || ch == '$'
        || matches!(ch, '\u{2118}' | '\u{212E}' | '\u{309B}' | '\u{309C}')
}

fn is_ident_cont_char(ch: char) -> bool {
    ch.is_alphanumeric()
        || ch == '_'
        || ch == '$'
        || ch == '\u{200C}'
        || ch == '\u{200D}'
        || is_ident_start_char(ch)
        || super::unicode_ident::is_unicode_id_continue_extra(ch)
}

fn decode_ident_unicode_escape(
    src: &str,
    b: &[u8],
    esc_pos: usize,
) -> Result<Option<(char, usize)>, JsTrap> {
    if b.get(esc_pos).copied() != Some(b'\\') || b.get(esc_pos.saturating_add(1)).copied() != Some(b'u') {
        return Ok(None);
    }
    let next = esc_pos.saturating_add(2);
    if b.get(next).copied() == Some(b'{') {
        let hstart = next.saturating_add(1);
        let mut j = hstart;
        while j < b.len() && b.get(j).copied().unwrap_or(0) != b'}' {
            j = j.saturating_add(1);
        }
        if j == hstart || b.get(j).copied() != Some(b'}') {
            return Err(JsTrap::ParseError("bad escape: invalid unicode escape in identifier".to_string()));
        }
        let hex = src.get(hstart..j).unwrap_or("");
        if !hex.bytes().all(|x| x.is_ascii_hexdigit()) {
            return Err(JsTrap::ParseError("bad escape: invalid unicode escape in identifier".to_string()));
        }
        let v = u32::from_str_radix(hex, 16)
            .map_err(|_| JsTrap::ParseError("bad escape: unicode escape overflow in identifier".to_string()))?;
        let ch = char::from_u32(v)
            .ok_or_else(|| JsTrap::ParseError("bad escape: invalid unicode codepoint in identifier".to_string()))?;
        return Ok(Some((ch, j.saturating_add(1))));
    }
    let hi = decode_hex_n(src, next, 4)
        .ok_or_else(|| JsTrap::ParseError("bad escape: invalid unicode escape in identifier".to_string()))?;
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
                let ch = char::from_u32(cp)
                    .ok_or_else(|| JsTrap::ParseError("invalid unicode pair in identifier".to_string()))?;
                return Ok(Some((ch, after_hi.saturating_add(6))));
            }
        }
    }
    let ch = char::from_u32(hi)
        .ok_or_else(|| JsTrap::ParseError("invalid unicode surrogate in identifier".to_string()))?;
    Ok(Some((ch, after_hi)))
}

fn read_ident_slice<'a>(
    src: &'a str,
    b: &[u8],
    start: usize,
) -> Result<Option<(IdentSlice<'a>, usize)>, JsTrap> {
    let c0 = match b.get(start).copied() {
        Some(c) => c,
        None => return Ok(None),
    };
    let mut i;
    let mut escaped: Option<String> = None;
    if is_ident_start(c0) {
        i = start.saturating_add(1);
    } else if c0 >= 0x80 {
        let ch = src.get(start..).and_then(|s| s.chars().next()).unwrap_or('\0');
        if !is_ident_start_char(ch) {
            return Ok(None);
        }
        i = start.saturating_add(ch.len_utf8().max(1));
    } else if c0 == b'\\' && b.get(start.saturating_add(1)).copied() == Some(b'u') {
        let Some((ch, next)) = decode_ident_unicode_escape(src, b, start)? else {
            return Ok(None);
        };
        if !is_ident_start_char(ch) {
            return Err(JsTrap::ParseError("invalid unicode identifier start".to_string()));
        }
        let mut s = String::new();
        s.push(ch);
        escaped = Some(s);
        i = next;
    } else {
        return Ok(None);
    }
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if is_ident_cont(c) {
            if let Some(ref mut s) = escaped {
                s.push(char::from(c));
            }
            i = i.saturating_add(1);
        } else if c >= 0x80 {
            let ch = src.get(i..).and_then(|s| s.chars().next()).unwrap_or('\0');
            if is_ident_cont_char(ch) {
                if let Some(ref mut s) = escaped {
                    s.push(ch);
                }
                i = i.saturating_add(ch.len_utf8().max(1));
            } else {
                break;
            }
        } else if c == b'\\' && b.get(i.saturating_add(1)).copied() == Some(b'u') {
            let Some((ch, next)) = decode_ident_unicode_escape(src, b, i)? else {
                break;
            };
            if !is_ident_cont_char(ch) {
                return Err(JsTrap::ParseError("invalid unicode identifier continue".to_string()));
            }
            let s = escaped.get_or_insert_with(|| src.get(start..i).unwrap_or("").to_string());
            s.push(ch);
            i = next;
        } else {
            break;
        }
    }
    match escaped {
        Some(s) => Ok(Some((IdentSlice::Escaped(s), i))),
        None => Ok(Some((IdentSlice::Borrowed(src.get(start..i).unwrap_or("")), i))),
    }
}

fn read_ident_tok(src: &str, b: &[u8], start: usize) -> Result<Option<(RegTok, usize)>, JsTrap> {
    let Some((slice, next)) = read_ident_slice(src, b, start)? else {
        return Ok(None);
    };
    let tok = match slice {
        IdentSlice::Borrowed(w) => kw_or_ident(w),
        IdentSlice::Escaped(s) => RegTok::Ident(s),
    };
    Ok(Some((tok, next)))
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

fn skip_block_comment_nl(src: &str, b: &[u8], mut i: usize) -> Result<(usize, bool), JsTrap> {
    let mut had_nl = false;
    i = i.saturating_add(2);
    while i.saturating_add(1) < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == b'*' && b.get(i.saturating_add(1)).copied() == Some(b'/') {
            return Ok((i.saturating_add(2), had_nl));
        }
        if c == b'\n' || c == b'\r' {
            had_nl = true;
        } else if c >= 0x80 {
            if let Some(ch) = src.get(i..).and_then(|s| s.chars().next()) {
                if ch == '\u{2028}' || ch == '\u{2029}' {
                    had_nl = true;
                }
                i = i.saturating_add(ch.len_utf8().max(1));
                continue;
            }
        }
        i = i.saturating_add(1);
    }
    Err(JsTrap::ParseError("unclosed block comment".to_string()))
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
        b'n' => Ok((Some('\n'), next)), b'r' => Ok((Some('\r'), next)),
        b't' => Ok((Some('\t'), next)), b'0' => Ok((Some('\0'), next)),
        b'b' => Ok((Some('\u{0008}'), next)), b'f' => Ok((Some('\u{000C}'), next)),
        b'v' => Ok((Some('\u{000B}'), next)), b'\\' => Ok((Some('\\'), next)),
        b'"' => Ok((Some('"'), next)), b'\'' => Ok((Some('\''), next)),
        b'`' => Ok((Some('`'), next)), b'/' => Ok((Some('/'), next)),
        b'\n' => Ok((None, next)),
        b'\r' => Ok((None, if b.get(next).copied() == Some(b'\n') { next.saturating_add(1) } else { next })),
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
                Ok((Some(encode_lone_surrogate(v)), after))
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
                Ok((Some(encode_lone_surrogate(hi)), after_hi))
            } else {
                Ok((Some('u'), next))
            }
        }
        _ => {
            let ch = src.get(esc_pos..).and_then(|s| s.chars().next()).unwrap_or('\0');
            let after = esc_pos.saturating_add(ch.len_utf8().max(1));
            if matches!(ch, '\u{2028}' | '\u{2029}') {
                Ok((None, after))
            } else {
                Ok((Some(ch), after))
            }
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
        if c == b'\n' || c == b'\r' {
            return Err(JsTrap::ParseError("unterminated string".to_string()));
        }
        if c == b'\\' {
            let (ch_opt, next) = read_escape(src, b, i.saturating_add(1))?;
            if let Some(ch) = ch_opt {
                push_escaped_js_char(&mut s, ch);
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
        if c == b'`' {
            return Ok(i.saturating_add(1));
        }
        if c == b'$' && b.get(i.saturating_add(1)).copied() == Some(b'{') {
            let expr_end = scan_template_expr_end(src, b, i.saturating_add(2), tpl_depth)?;
            i = expr_end.saturating_add(1);
            continue;
        }
        i = crate::ts_strip_scan::step_escaped_or_utf8(src, b, i);
    }
    Err(JsTrap::ParseError("unterminated template literal".to_string()))
}

fn scan_template_expr_end(
    src: &str,
    b: &[u8],
    start: usize,
    tpl_depth: usize,
) -> Result<usize, JsTrap> {
    use crate::ts_strip_scan::{is_brace_expr_start, is_ctrl_paren_kw, prev_can_precede_regex};

    let mut i = start;
    let mut depth: usize = 1;
    let mut prev_word = String::new();
    let mut prev_word_was_for = false;
    let mut prev_punct: u8 = 0;
    let mut prev_is_incdec = false;
    let mut paren_ctrl: Vec<bool> = Vec::new();
    let mut last_paren_ctrl = false;
    let mut brace_expr: Vec<bool> = Vec::new();
    let mut last_brace_expr = false;

    while i < b.len() && depth > 0 {
        let x = b.get(i).copied().unwrap_or(0);
        if x.is_ascii_whitespace() {
            i = i.saturating_add(1);
            continue;
        }
        if x >= 0x80 {
            let ch = src.get(i..).and_then(|s| s.chars().next()).unwrap_or('\0');
            if ch.is_whitespace() || matches!(ch, '\u{2028}' | '\u{2029}' | '\u{feff}') {
                i = i.saturating_add(ch.len_utf8().max(1));
                continue;
            }
            if is_ident_start_char(ch) {
                if let Some((ident, next)) = read_ident_slice(src, b, i)? {
                    prev_word_was_for = prev_word == "for";
                    prev_word = match ident {
                        IdentSlice::Borrowed(w) => w.to_string(),
                        IdentSlice::Escaped(s) => s,
                    };
                    prev_punct = 0;
                    prev_is_incdec = false;
                    i = next;
                    continue;
                }
            }
            prev_word.clear();
            prev_word_was_for = false;
            prev_punct = b'_';
            prev_is_incdec = false;
            i = i.saturating_add(ch.len_utf8().max(1));
            continue;
        }
        if x == b'/' && b.get(i.saturating_add(1)).copied() == Some(b'/') {
            i = skip_line_comment(src, b, i.saturating_add(2));
            continue;
        }
        if x == b'/' && b.get(i.saturating_add(1)).copied() == Some(b'*') {
            i = skip_block_comment(b, i)?;
            continue;
        }
        if x == b'/'
            && prev_can_precede_regex(
                &prev_word,
                prev_punct,
                prev_is_incdec,
                last_paren_ctrl,
                last_brace_expr,
            )
        {
            let (_, _, next) = read_regex(src, b, i)?;
            i = next;
            prev_word.clear();
            prev_word_was_for = false;
            prev_punct = b'/';
            prev_is_incdec = false;
            continue;
        }
        if x == b'"' || x == b'\'' {
            i = crate::ts_strip_scan::scan_quoted_end(src, i, x)
                .ok_or_else(|| JsTrap::ParseError("unterminated string".to_string()))?;
            prev_word.clear();
            prev_word_was_for = false;
            prev_punct = x;
            prev_is_incdec = false;
            continue;
        }
        if x == b'`' {
            i = skip_nested_template(src, b, i, tpl_depth.saturating_add(1))?;
            prev_word.clear();
            prev_word_was_for = false;
            prev_punct = b'`';
            prev_is_incdec = false;
            continue;
        }
        if x.is_ascii_digit()
            || (x == b'.'
                && b.get(i.saturating_add(1)).copied().is_some_and(|d| d.is_ascii_digit()))
        {
            let (_, next) = read_num(src, b, i)?;
            i = next;
            prev_word.clear();
            prev_word_was_for = false;
            prev_punct = b'0';
            prev_is_incdec = false;
            continue;
        }
        if is_ident_start(x) || (x == b'\\' && b.get(i.saturating_add(1)).copied() == Some(b'u')) {
            if let Some((ident, next)) = read_ident_slice(src, b, i)? {
                prev_word_was_for = prev_word == "for";
                prev_word = match ident {
                    IdentSlice::Borrowed(w) => w.to_string(),
                    IdentSlice::Escaped(s) => s,
                };
                prev_punct = 0;
                prev_is_incdec = false;
                i = next;
                continue;
            }
        }
        if matches!(x, b'+' | b'-') && b.get(i.saturating_add(1)).copied() == Some(x) {
            prev_word.clear();
            prev_word_was_for = false;
            prev_punct = x;
            prev_is_incdec = true;
            i = i.saturating_add(2);
            continue;
        }
        if x == b'{' {
            brace_expr.push(is_brace_expr_start(&prev_word, prev_punct));
            depth = depth.saturating_add(1);
        } else if x == b'}' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Ok(i);
            }
            last_brace_expr = brace_expr.pop().unwrap_or(false);
        } else if x == b'(' {
            let is_ctrl = prev_punct == 0 && is_ctrl_paren_kw(&prev_word, prev_word_was_for);
            paren_ctrl.push(is_ctrl);
        } else if x == b')' {
            last_paren_ctrl = paren_ctrl.pop().unwrap_or(false);
        }
        prev_word.clear();
        prev_word_was_for = false;
        prev_punct = x;
        prev_is_incdec = false;
        i = i.saturating_add(1);
    }
    Err(JsTrap::ParseError("unterminated template expr".to_string()))
}

fn read_template(src: &str, b: &[u8], start: usize) -> Result<(Vec<TplPiece>, usize), JsTrap> {
    let mut pieces = Vec::new();
    let mut lit = String::new();
    let mut raw_lit = String::new();
    let mut i = start.saturating_add(1);
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == b'`' {
            pieces.push(TplPiece::Lit { cooked: lit, raw: raw_lit });
            return Ok((pieces, i.saturating_add(1)));
        }
        if c == b'\\' {
            let (ch_opt, next) = read_escape(src, b, i.saturating_add(1))?;
            if let Some(ch) = ch_opt {
                push_escaped_js_char(&mut lit, ch);
            }
            if let Some(slice) = src.get(i..next) {
                let mut chars = slice.chars().peekable();
                while let Some(rc) = chars.next() {
                    if rc == '\r' {
                        if chars.peek() == Some(&'\n') {
                            let _ = chars.next();
                        }
                        raw_lit.push('\n');
                    } else {
                        raw_lit.push(rc);
                    }
                }
            }
            i = next;
            continue;
        }
        if c == b'\r' {
            lit.push('\n');
            raw_lit.push('\n');
            i = if b.get(i.saturating_add(1)).copied() == Some(b'\n') {
                i.saturating_add(2)
            } else {
                i.saturating_add(1)
            };
            continue;
        }
        if c == b'$' && b.get(i.saturating_add(1)).copied() == Some(b'{') {
            pieces.push(TplPiece::Lit {
                cooked: std::mem::take(&mut lit),
                raw: std::mem::take(&mut raw_lit),
            });
            let expr_start = i.saturating_add(2);
            let expr_end = scan_template_expr_end(src, b, expr_start, 0)?;
            pieces.push(TplPiece::Expr(src.get(expr_start..expr_end).unwrap_or("").to_string()));
            i = expr_end.saturating_add(1);
            continue;
        }
        let ch = src.get(i..).and_then(|t| t.chars().next()).unwrap_or('\0');
        lit.push(ch);
        raw_lit.push(ch);
        i = i.saturating_add(ch.len_utf8().max(1));
    }
    Err(JsTrap::ParseError("unterminated template literal".to_string()))
}

fn read_num(src: &str, b: &[u8], start: usize) -> Result<(RegTok, usize), JsTrap> {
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
            let clean: String = src.get(dstart..i).unwrap_or("").chars().filter(|&c| c != '_').collect();
            if clean.is_empty() {
                return Err(JsTrap::ParseError("bad radix num".to_string()));
            }
            if b.get(i).copied() == Some(b'n') {
                let pfx = match p {
                    Some(b'x' | b'X') => "0x",
                    Some(b'b' | b'B') => "0b",
                    _ => "0o",
                };
                return Ok((RegTok::BigInt(format!("{pfx}{clean}")), i.saturating_add(1)));
            }
            if let Ok(v) = u64::from_str_radix(&clean, radix) {
                return Ok((RegTok::Num(v as f64), i));
            }
            let (mut acc, base) = (0.0_f64, f64::from(radix));
            for ch in clean.chars() {
                let d = ch.to_digit(radix).ok_or_else(|| JsTrap::ParseError("bad radix num".to_string()))?;
                acc = acc * base + f64::from(d);
            }
            return Ok((RegTok::Num(acc), i));
        }
    }
    let mut saw_dot = false;
    let mut saw_exp = false;
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c.is_ascii_digit() || c == b'_' {
            i = i.saturating_add(1);
        } else if c == b'.' && !saw_dot {
            let nxt = b.get(i.saturating_add(1)).copied().unwrap_or(0);
            let exp_after_dot = matches!(nxt, b'e' | b'E') && {
                let d = b.get(i.saturating_add(2)).copied().unwrap_or(0);
                d.is_ascii_digit()
                    || (matches!(d, b'+' | b'-')
                        && b.get(i.saturating_add(3)).copied().is_some_and(|x| x.is_ascii_digit()))
            };
            if nxt.is_ascii_digit() || exp_after_dot || (i > start && !is_ident_start(nxt)) {
                saw_dot = true;
                i = i.saturating_add(1);
            } else {
                break;
            }
        } else if matches!(c, b'e' | b'E') {
            saw_exp = true;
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
        if saw_dot || saw_exp {
            return Err(JsTrap::ParseError(format!("bad bigint: {clean}n")));
        }
        return Ok((RegTok::BigInt(clean), i.saturating_add(1)));
    }
    let n = clean.parse::<f64>().map_err(|_| JsTrap::ParseError(format!("bad num: {clean}")))?;
    Ok((RegTok::Num(n), i))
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
        (b'=', b'=', b'=') => Some((RegTok::EqEqEq, 3)), (b'!', b'=', b'=') => Some((RegTok::BangEqEq, 3)),
        (b'>', b'>', b'>') => Some((RegTok::Ushr, 3)), (b'.', b'.', b'.') => Some((RegTok::Spread, 3)),
        (b'<', b'<', b'=') => Some((RegTok::ShlEq, 3)), (b'>', b'>', b'=') => Some((RegTok::ShrEq, 3)),
        (b'*', b'*', b'=') => Some((RegTok::StarStarEq, 3)), (b'&', b'&', b'=') => Some((RegTok::AndAndEq, 3)),
        (b'|', b'|', b'=') => Some((RegTok::OrOrEq, 3)), (b'?', b'?', b'=') => Some((RegTok::QQuestionEq, 3)),
        (b'=', b'=', _) => Some((RegTok::EqEq, 2)), (b'!', b'=', _) => Some((RegTok::BangEq, 2)),
        (b'<', b'=', _) => Some((RegTok::LtEq, 2)), (b'>', b'=', _) => Some((RegTok::GtEq, 2)),
        (b'&', b'&', _) => Some((RegTok::AndAnd, 2)), (b'|', b'|', _) => Some((RegTok::OrOr, 2)),
        (b'?', b'?', _) => Some((RegTok::QQuestion, 2)),
        (b'?', b'.', c) if !c.is_ascii_digit() => Some((RegTok::QDot, 2)),
        (b'*', b'*', _) => Some((RegTok::StarStar, 2)), (b'<', b'<', _) => Some((RegTok::Shl, 2)),
        (b'>', b'>', _) => Some((RegTok::Shr, 2)), (b'+', b'=', _) => Some((RegTok::PlusEq, 2)),
        (b'-', b'=', _) => Some((RegTok::MinusEq, 2)), (b'*', b'=', _) => Some((RegTok::StarEq, 2)),
        (b'/', b'=', _) => Some((RegTok::SlashEq, 2)), (b'%', b'=', _) => Some((RegTok::PercentEq, 2)),
        (b'&', b'=', _) => Some((RegTok::BitAndEq, 2)), (b'|', b'=', _) => Some((RegTok::BitOrEq, 2)),
        (b'^', b'=', _) => Some((RegTok::BitXorEq, 2)), (b'+', b'+', _) => Some((RegTok::PlusPlus, 2)),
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
