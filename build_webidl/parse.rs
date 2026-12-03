//! Recursive-descent WebIDL parser for interfaces, mixins, includes, and [Reflect*] tags.

use super::ast::{
    AttrDef, BodyMembers, ConstDef, IfaceDef, IncludesDef, MixinDef, OpDef, ParsedIdl,
    ReflectKind, ReflectSpec, SourceLoc,
};
use super::lex::{TokKind, Token};

struct Parser<'a> {
    file: &'a str,
    toks: &'a [Token],
    pos: usize,
}

impl<'a> Parser<'a> {
    fn new(file: &'a str, toks: &'a [Token]) -> Self {
        Self { file, toks, pos: 0 }
    }

    fn peek(&self) -> Option<&Token> {
        self.toks.get(self.pos)
    }

    fn loc_here(&self) -> SourceLoc {
        match self.peek() {
            Some(t) => SourceLoc { file: self.file.to_string(), line: t.line, col: t.col },
            None => SourceLoc { file: self.file.to_string(), line: 1, col: 1 },
        }
    }

    fn fail(&self, msg: &str) -> ! {
        let loc = self.loc_here();
        panic!("{}:{}:{}: {msg}", loc.file, loc.line, loc.col);
    }

    fn next(&mut self) -> &Token {
        let idx = self.pos;
        if idx >= self.toks.len() {
            self.fail("unexpected end of file");
        }
        self.pos += 1;
        &self.toks[idx]
    }

    fn is_sym(&self, c: char) -> bool {
        matches!(self.peek().map(|t| &t.kind), Some(TokKind::Sym(ch)) if *ch == c)
    }

    fn is_ident(&self, s: &str) -> bool {
        matches!(self.peek().map(|t| &t.kind), Some(TokKind::Ident(id)) if id == s)
    }

    fn eat_sym(&mut self, c: char) -> bool {
        if self.is_sym(c) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn expect_sym(&mut self, c: char) {
        if !self.eat_sym(c) {
            self.fail(&format!("expected '{c}'"));
        }
    }

    fn expect_ident(&mut self) -> String {
        match self.next().kind.clone() {
            TokKind::Ident(s) => s,
            other => self.fail(&format!("expected identifier, got {other:?}")),
        }
    }

    fn skip_balanced(&mut self, open: char, close: char) {
        self.expect_sym(open);
        let mut depth = 1usize;
        while depth > 0 {
            match self.next().kind {
                TokKind::Sym(c) if c == open => depth += 1,
                TokKind::Sym(c) if c == close => depth -= 1,
                _ => {}
            }
        }
    }

    fn skip_until_semi(&mut self) {
        while let Some(t) = self.peek() {
            match t.kind {
                TokKind::Sym('{') => self.skip_balanced('{', '}'),
                TokKind::Sym('(') => self.skip_balanced('(', ')'),
                TokKind::Sym('[') => self.skip_balanced('[', ']'),
                TokKind::Sym(';') => {
                    self.pos += 1;
                    return;
                }
                _ => self.pos += 1,
            }
        }
        self.fail("expected ';' before EOF");
    }

    fn parse_ext_attrs(&mut self) -> Option<ReflectSpec> {
        let mut reflect: Option<ReflectSpec> = None;
        while self.is_sym('[') {
            self.pos += 1;
            while !self.is_sym(']') {
                let name = self.expect_ident();
                let mut rhs = String::new();
                if self.eat_sym('=') {
                    while let Some(tok) = self.peek() {
                        if matches!(tok.kind, TokKind::Sym(',') | TokKind::Sym(']')) {
                            break;
                        }
                        match &self.next().kind {
                            TokKind::Sym('(') => {
                                self.pos -= 1;
                                self.skip_balanced('(', ')');
                            }
                            TokKind::Ident(s) | TokKind::Str(s) => rhs.push_str(s),
                            TokKind::Int(n) => rhs.push_str(&n.to_string()),
                            TokKind::Sym(c) => rhs.push(*c),
                            TokKind::Ellipsis => rhs.push_str("..."),
                        }
                    }
                } else if self.is_sym('(') {
                    self.skip_balanced('(', ')');
                }
                if let Some(spec) = decode_reflect_ext(&name, &rhs) {
                    reflect = Some(spec);
                }
                let _ = self.eat_sym(',');
            }
            self.expect_sym(']');
        }
        reflect
    }

    fn skip_type(&mut self) {
        let _ = self.parse_ext_attrs();
        if self.is_sym('(') {
            self.skip_balanced('(', ')');
        } else if self.is_ident("unsigned") || self.is_ident("unrestricted") {
            self.pos += 1;
            if matches!(self.peek().map(|t| &t.kind), Some(TokKind::Ident(_))) {
                self.pos += 1;
            }
            if self.is_ident("long") {
                self.pos += 1;
            }
        } else if self.is_ident("long") {
            self.pos += 1;
            if self.is_ident("long") {
                self.pos += 1;
            }
        } else {
            let _ = self.expect_ident();
            if self.is_sym('<') {
                self.skip_balanced('<', '>');
            }
        }
        let _ = self.eat_sym('?');
    }

    fn parse_body(&mut self) -> BodyMembers {
        self.expect_sym('{');
        let mut body = BodyMembers::empty();
        while !self.is_sym('}') {
            let reflect = self.parse_ext_attrs();
            if self.is_ident("const") {
                self.pos += 1;
                self.skip_type();
                let name = self.expect_ident();
                self.expect_sym('=');
                let value = match self.next().kind.clone() {
                    TokKind::Int(v) => v,
                    other => self.fail(&format!("expected int const, got {other:?}")),
                };
                self.expect_sym(';');
                body.consts.push(ConstDef { name, value });
                continue;
            }
            if self.is_ident("constructor")
                || self.is_ident("iterable")
                || self.is_ident("maplike")
                || self.is_ident("setlike")
            {
                self.skip_until_semi();
                continue;
            }
            if self.is_ident("async") {
                self.pos += 1;
                if self.is_ident("iterable") {
                    self.skip_until_semi();
                    continue;
                }
            }
            if self.is_ident("stringifier") {
                self.pos += 1;
                if self.eat_sym(';') {
                    continue;
                }
            }
            let mut writable = true;
            while self.is_ident("inherit")
                || self.is_ident("readonly")
                || self.is_ident("static")
                || self.is_ident("getter")
                || self.is_ident("setter")
                || self.is_ident("deleter")
            {
                if self.is_ident("readonly") {
                    writable = false;
                }
                self.pos += 1;
            }
            if self.is_ident("attribute") {
                self.pos += 1;
                self.skip_type();
                let name = self.expect_ident();
                self.expect_sym(';');
                let resolved_reflect = reflect.map(|mut spec| {
                    if spec.attr_name.is_empty() {
                        spec.attr_name = name.to_ascii_lowercase();
                    }
                    spec
                });
                body.attrs.push(AttrDef { name, writable, reflect: resolved_reflect });
                continue;
            }
            self.skip_type();
            if let Some(TokKind::Ident(op_name)) = self.peek().map(|t| t.kind.clone()) {
                self.pos += 1;
                body.ops.push(OpDef { name: op_name });
            }
            self.skip_until_semi();
        }
        self.expect_sym('}');
        self.expect_sym(';');
        body
    }
}

fn decode_reflect_ext(name: &str, rhs: &str) -> Option<ReflectSpec> {
    let parse_i32 = |s: &str, default: i32| -> i32 {
        if s.is_empty() {
            default
        } else {
            s.parse::<i32>().unwrap_or_else(|_| panic!("invalid [ReflectLong={s}]"))
        }
    };
    let parse_u32 = |s: &str, default: u32| -> u32 {
        if s.is_empty() {
            default
        } else {
            s.parse::<u32>().unwrap_or_else(|_| panic!("invalid [ReflectULong={s}]"))
        }
    };
    match name {
        "Reflect" => Some(ReflectSpec {
            attr_name: rhs.to_string(),
            kind: ReflectKind::String,
        }),
        "ReflectBoolean" => Some(ReflectSpec {
            attr_name: rhs.to_string(),
            kind: ReflectKind::Boolean,
        }),
        "ReflectLong" => Some(ReflectSpec {
            attr_name: String::new(),
            kind: ReflectKind::Long(parse_i32(rhs, 0)),
        }),
        "ReflectULong" => Some(ReflectSpec {
            attr_name: String::new(),
            kind: ReflectKind::ULong(parse_u32(rhs, 0)),
        }),
        "ReflectURL" => Some(ReflectSpec {
            attr_name: rhs.to_string(),
            kind: ReflectKind::Url,
        }),
        _ => None,
    }
}

pub fn parse_file(file: &str, toks: &[Token], out: &mut ParsedIdl) {
    let mut p = Parser::new(file, toks);
    while p.peek().is_some() {
        let _ = p.parse_ext_attrs();
        if p.peek().is_none() {
            break;
        }
        if p.is_ident("partial") {
            p.pos += 1;
            if p.is_ident("interface") {
                p.pos += 1;
                if p.is_ident("mixin") {
                    p.pos += 1;
                    let loc = p.loc_here();
                    let name = p.expect_ident();
                    let body = p.parse_body();
                    out.partial_mixins.push((name, body, loc));
                } else {
                    let loc = p.loc_here();
                    let name = p.expect_ident();
                    let body = p.parse_body();
                    out.partial_interfaces.push((name, body, loc));
                }
            } else {
                p.skip_until_semi();
            }
            continue;
        }
        if p.is_ident("interface") {
            p.pos += 1;
            if p.is_ident("mixin") {
                p.pos += 1;
                let loc = p.loc_here();
                let name = p.expect_ident();
                let members = p.parse_body();
                out.mixins.push(MixinDef { name, members, loc });
            } else {
                let loc = p.loc_here();
                let name = p.expect_ident();
                let parent = if p.eat_sym(':') { Some(p.expect_ident()) } else { None };
                let members = p.parse_body();
                out.interfaces.push(IfaceDef { name, parent, members, loc });
            }
            continue;
        }
        if p.is_ident("dictionary")
            || p.is_ident("enum")
            || p.is_ident("namespace")
            || p.is_ident("callback")
            || p.is_ident("typedef")
        {
            p.skip_until_semi();
            continue;
        }
        let loc = p.loc_here();
        let target = p.expect_ident();
        if p.is_ident("includes") {
            p.pos += 1;
            let mixin = p.expect_ident();
            p.expect_sym(';');
            out.includes.push(IncludesDef { target, mixin, loc });
            continue;
        }
        p.fail(&format!("unexpected top-level declaration starting with '{target}'"));
    }
}
