//! Lexer for the ZeroJS capability-safe JavaScript subset.

use crate::zero_js_ast::JsTrap;

#[derive(Clone, Debug, PartialEq)]
pub enum Token {
    Let,
    Const,
    Function,
    Return,
    If,
    Else,
    While,
    For,
    True,
    False,
    Null,
    New,
    Num(f64),
    Str(String),
    Ident(String),
    LParen,
    RParen,
    LBrace,
    RBrace,
    LBracket,
    RBracket,
    Semi,
    Comma,
    Dot,
    Colon,
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    PlusEq,
    MinusEq,
    PlusPlus,
    MinusMinus,
    Eq,
    EqEq,
    EqEqEq,
    Bang,
    BangEq,
    BangEqEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    AndAnd,
    OrOr,
    Arrow,
    Eof,
}

pub fn tokenize(src: &str) -> Result<Vec<Token>, JsTrap> {
    let bytes = src.as_bytes();
    let mut out = Vec::new();
    let mut i: usize = 0;

    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if b.is_ascii_whitespace() {
            i = i.saturating_add(1);
            continue;
        }
        if b == b'/' && bytes.get(i.saturating_add(1)).copied() == Some(b'/') {
            i = i.saturating_add(2);
            while i < bytes.len() && bytes.get(i).copied().unwrap_or(0) != b'\n' {
                i = i.saturating_add(1);
            }
            continue;
        }
        if b == b'/' && bytes.get(i.saturating_add(1)).copied() == Some(b'*') {
            i = i.saturating_add(2);
            let mut closed = false;
            while i.saturating_add(1) < bytes.len() {
                if bytes.get(i).copied() == Some(b'*')
                    && bytes.get(i.saturating_add(1)).copied() == Some(b'/')
                {
                    i = i.saturating_add(2);
                    closed = true;
                    break;
                }
                i = i.saturating_add(1);
            }
            if !closed {
                return Err(JsTrap::ParseError("unclosed block comment".to_string()));
            }
            continue;
        }
        if b == b'"' || b == b'\'' {
            let (s, next_i) = read_string(bytes, i, b)?;
            out.push(Token::Str(s));
            i = next_i;
            continue;
        }
        if b.is_ascii_digit() {
            let (n, next_i) = read_number(src, bytes, i)?;
            out.push(Token::Num(n));
            i = next_i;
            continue;
        }
        if is_ident_start(b) {
            let start = i;
            while i < bytes.len() && is_ident_cont(bytes.get(i).copied().unwrap_or(0)) {
                i = i.saturating_add(1);
            }
            let word = src.get(start..i).unwrap_or("");
            out.push(keyword_or_ident(word));
            continue;
        }
        let (tok, step) = read_punct(bytes, i)?;
        out.push(tok);
        i = i.saturating_add(step);
    }

    out.push(Token::Eof);
    Ok(out)
}

fn read_string(bytes: &[u8], start: usize, quote: u8) -> Result<(String, usize), JsTrap> {
    let mut out = String::new();
    let mut i = start.saturating_add(1);
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if b == quote {
            return Ok((out, i.saturating_add(1)));
        }
        if b == b'\\' {
            i = i.saturating_add(1);
            let esc = bytes
                .get(i)
                .copied()
                .ok_or_else(|| JsTrap::ParseError("unterminated escape".to_string()))?;
            match esc {
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'\\' => out.push('\\'),
                b'"' => out.push('"'),
                b'\'' => out.push('\''),
                other => out.push(char::from(other)),
            }
            i = i.saturating_add(1);
            continue;
        }
        out.push(char::from(b));
        i = i.saturating_add(1);
    }
    Err(JsTrap::ParseError("unterminated string literal".to_string()))
}

fn read_number(src: &str, bytes: &[u8], start: usize) -> Result<(f64, usize), JsTrap> {
    let mut i = start;
    let mut saw_dot = false;
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if b.is_ascii_digit() {
            i = i.saturating_add(1);
        } else if b == b'.' && !saw_dot {
            saw_dot = true;
            i = i.saturating_add(1);
        } else {
            break;
        }
    }
    let slice = src.get(start..i).unwrap_or("0");
    let num = slice
        .parse::<f64>()
        .map_err(|_| JsTrap::ParseError(format!("invalid number: {slice}")))?;
    Ok((num, i))
}

fn is_ident_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b == b'$'
}

fn is_ident_cont(b: u8) -> bool {
    is_ident_start(b) || b.is_ascii_digit()
}

fn keyword_or_ident(word: &str) -> Token {
    match word {
        "let" | "var" => Token::Let,
        "const" => Token::Const,
        "function" => Token::Function,
        "return" => Token::Return,
        "if" => Token::If,
        "else" => Token::Else,
        "while" => Token::While,
        "for" => Token::For,
        "true" => Token::True,
        "false" => Token::False,
        "null" => Token::Null,
        "new" => Token::New,
        _ => Token::Ident(word.to_string()),
    }
}

fn read_punct(bytes: &[u8], i: usize) -> Result<(Token, usize), JsTrap> {
    let b0 = bytes.get(i).copied().unwrap_or(0);
    let b1 = bytes.get(i.saturating_add(1)).copied().unwrap_or(0);
    let b2 = bytes.get(i.saturating_add(2)).copied().unwrap_or(0);
    let hit = match (b0, b1, b2) {
        (b'=', b'=', b'=') => Some((Token::EqEqEq, 3)),
        (b'!', b'=', b'=') => Some((Token::BangEqEq, 3)),
        (b'=', b'=', _) => Some((Token::EqEq, 2)),
        (b'!', b'=', _) => Some((Token::BangEq, 2)),
        (b'<', b'=', _) => Some((Token::LtEq, 2)),
        (b'>', b'=', _) => Some((Token::GtEq, 2)),
        (b'&', b'&', _) => Some((Token::AndAnd, 2)),
        (b'|', b'|', _) => Some((Token::OrOr, 2)),
        (b'+', b'=', _) => Some((Token::PlusEq, 2)),
        (b'-', b'=', _) => Some((Token::MinusEq, 2)),
        (b'+', b'+', _) => Some((Token::PlusPlus, 2)),
        (b'-', b'-', _) => Some((Token::MinusMinus, 2)),
        (b'=', b'>', _) => Some((Token::Arrow, 2)),
        (b'(', _, _) => Some((Token::LParen, 1)),
        (b')', _, _) => Some((Token::RParen, 1)),
        (b'{', _, _) => Some((Token::LBrace, 1)),
        (b'}', _, _) => Some((Token::RBrace, 1)),
        (b'[', _, _) => Some((Token::LBracket, 1)),
        (b']', _, _) => Some((Token::RBracket, 1)),
        (b';', _, _) => Some((Token::Semi, 1)),
        (b',', _, _) => Some((Token::Comma, 1)),
        (b'.', _, _) => Some((Token::Dot, 1)),
        (b':', _, _) => Some((Token::Colon, 1)),
        (b'+', _, _) => Some((Token::Plus, 1)),
        (b'-', _, _) => Some((Token::Minus, 1)),
        (b'*', _, _) => Some((Token::Star, 1)),
        (b'/', _, _) => Some((Token::Slash, 1)),
        (b'%', _, _) => Some((Token::Percent, 1)),
        (b'=', _, _) => Some((Token::Eq, 1)),
        (b'!', _, _) => Some((Token::Bang, 1)),
        (b'<', _, _) => Some((Token::Lt, 1)),
        (b'>', _, _) => Some((Token::Gt, 1)),
        _ => None,
    };
    hit.ok_or_else(|| JsTrap::ParseError(format!("unexpected byte: {}", char::from(b0))))
}
