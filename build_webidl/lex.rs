//! Zero-dependency WebIDL lexer tracking file, line, and column coordinates.

use super::ast::SourceLoc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TokKind {
    Ident(String),
    Int(i64),
    Str(String),
    Sym(char),
    Ellipsis,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub kind: TokKind,
    pub line: usize,
    pub col: usize,
}

pub fn tokenize(file: &str, src: &str) -> Vec<Token> {
    let bytes = src.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut col = 1usize;
    let mut out = Vec::new();

    while i < len {
        let b = bytes[i];
        if b == b'\n' {
            i += 1;
            line += 1;
            col = 1;
            continue;
        }
        if b.is_ascii_whitespace() {
            i += 1;
            col += 1;
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            i += 2;
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if b == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            i += 2;
            col += 2;
            while i + 1 < len && !(bytes[i] == b'*' && bytes[i + 1] == b'/') {
                if bytes[i] == b'\n' {
                    line += 1;
                    col = 1;
                } else {
                    col += 1;
                }
                i += 1;
            }
            if i + 1 < len {
                i += 2;
                col += 2;
            } else {
                panic!("{file}:{line}:{col}: unterminated block comment");
            }
            continue;
        }
        if b == b'"' {
            let start_col = col;
            i += 1;
            col += 1;
            let mut s = String::new();
            while i < len && bytes[i] != b'"' {
                if bytes[i] == b'\\' && i + 1 < len {
                    i += 1;
                    col += 1;
                }
                if bytes[i] == b'\n' {
                    panic!("{file}:{line}:{start_col}: unterminated string literal");
                }
                s.push(bytes[i] as char);
                i += 1;
                col += 1;
            }
            if i >= len {
                panic!("{file}:{line}:{start_col}: unterminated string literal");
            }
            i += 1;
            col += 1;
            out.push(Token { kind: TokKind::Str(s), line, col: start_col });
            continue;
        }
        if b == b'.' && i + 2 < len && bytes[i + 1] == b'.' && bytes[i + 2] == b'.' {
            out.push(Token { kind: TokKind::Ellipsis, line, col });
            i += 3;
            col += 3;
            continue;
        }
        let is_neg_digit = b == b'-' && i + 1 < len && bytes[i + 1].is_ascii_digit();
        if b.is_ascii_digit() || is_neg_digit {
            let start = i;
            let start_col = col;
            if is_neg_digit {
                i += 1;
                col += 1;
            }
            while i < len
                && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_' || bytes[i] == b'.')
            {
                i += 1;
                col += 1;
            }
            let raw = &src[start..i];
            let val = parse_int_literal(raw, &SourceLoc {
                file: file.to_string(),
                line,
                col: start_col,
            });
            out.push(Token { kind: TokKind::Int(val), line, col: start_col });
            continue;
        }
        if b.is_ascii_alphabetic() || b == b'_' {
            let start = i;
            let start_col = col;
            while i < len && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
                col += 1;
            }
            out.push(Token {
                kind: TokKind::Ident(src[start..i].to_string()),
                line,
                col: start_col,
            });
            continue;
        }
        out.push(Token { kind: TokKind::Sym(b as char), line, col });
        i += 1;
        col += 1;
    }
    out
}

fn parse_int_literal(raw: &str, loc: &SourceLoc) -> i64 {
    if let Some(hex) = raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
        return i64::from_str_radix(hex, 16)
            .unwrap_or_else(|_| panic!("{}:{}:{}: invalid hex {raw}", loc.file, loc.line, loc.col));
    }
    if let Some(neg_hex) = raw.strip_prefix("-0x").or_else(|| raw.strip_prefix("-0X")) {
        let v = i64::from_str_radix(neg_hex, 16)
            .unwrap_or_else(|_| panic!("{}:{}:{}: invalid hex {raw}", loc.file, loc.line, loc.col));
        return -v;
    }
    raw.parse::<i64>()
        .unwrap_or_else(|_| panic!("{}:{}:{}: invalid integer {raw}", loc.file, loc.line, loc.col))
}
