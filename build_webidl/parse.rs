//! Recursive-descent WebIDL parser for W3C webref `.idl` files.

use super::ast::{
    ArgDef, AttrDef, BodyMembers, ConstDef, IfaceDef, IncludesDef, MixinDef, NamespaceDef, OpDef,
    ParsedIdl, PartialIfaceDef, ReflectKind, ReflectSpec, SourceLoc, TypeSpec, WebIdlArgKind,
};
use super::lex::{TokKind, Token};

#[derive(Default)]
struct ExtAttrInfo {
    has_reflect: bool,
    has_reflect_url: bool,
    has_reflect_non_neg: bool,
    has_reflect_pos: bool,
    has_reflect_setter: bool,
    reflect_attr: Option<String>,
    reflect_default: Option<String>,
    legacy_null_to_empty: bool,
    is_global: bool,
    is_unscopable: bool,
    is_same_object: bool,
    put_forwards: Option<String>,
    legacy_window_aliases: Vec<String>,
}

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

    fn eat_ident(&mut self, s: &str) -> bool {
        if self.is_ident(s) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_ellipsis(&mut self) -> bool {
        if matches!(self.peek().map(|t| &t.kind), Some(TokKind::Ellipsis)) {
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

    fn skip_until(&mut self, for_default: bool) {
        while let Some(t) = self.peek() {
            match t.kind {
                TokKind::Sym('{') => self.skip_balanced('{', '}'),
                TokKind::Sym('(') => self.skip_balanced('(', ')'),
                TokKind::Sym('[') => self.skip_balanced('[', ']'),
                TokKind::Sym(';') if !for_default => {
                    self.pos += 1;
                    return;
                }
                TokKind::Sym(',' | ')') if for_default => return,
                _ => self.pos += 1,
            }
        }
        self.fail("unexpected EOF while skipping declaration");
    }

    fn skip_until_semi(&mut self) {
        self.skip_until(false);
    }

    fn skip_default_expr(&mut self) {
        self.skip_until(true);
    }

    fn collect_balanced_parens(&mut self, out: &mut String) {
        self.expect_sym('(');
        out.push('(');
        let mut depth = 1usize;
        while depth > 0 {
            match self.next().kind.clone() {
                TokKind::Sym('(') => {
                    depth += 1;
                    out.push('(');
                }
                TokKind::Sym(')') => {
                    depth -= 1;
                    out.push(')');
                }
                TokKind::Ident(s) | TokKind::Str(s) | TokKind::Float(s) => out.push_str(&s),
                TokKind::Int(n) => out.push_str(&n.to_string()),
                TokKind::Sym(c) => out.push(c),
                TokKind::Ellipsis => out.push_str("..."),
            }
        }
    }

    fn parse_ext_attrs(&mut self) -> ExtAttrInfo {
        let mut info = ExtAttrInfo::default();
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
                        if matches!(tok.kind, TokKind::Sym('(')) {
                            self.collect_balanced_parens(&mut rhs);
                            continue;
                        }
                        match &self.next().kind {
                            TokKind::Ident(s) | TokKind::Str(s) | TokKind::Float(s) => {
                                rhs.push_str(s);
                            }
                            TokKind::Int(n) => rhs.push_str(&n.to_string()),
                            TokKind::Sym(c) => rhs.push(*c),
                            TokKind::Ellipsis => rhs.push_str("..."),
                        }
                    }
                } else if self.is_sym('(') {
                    self.skip_balanced('(', ')');
                }
                match name.as_str() {
                    "Reflect" => {
                        info.has_reflect = true;
                        if !rhs.is_empty() {
                            info.reflect_attr = Some(rhs);
                        }
                    }
                    "ReflectURL" => {
                        info.has_reflect_url = true;
                        if !rhs.is_empty() {
                            info.reflect_attr = Some(rhs);
                        }
                    }
                    "ReflectNonNegative" => info.has_reflect_non_neg = true,
                    "ReflectPositive" | "ReflectPositiveWithFallback" => {
                        info.has_reflect_pos = true;
                    }
                    "ReflectDefault" => {
                        if !rhs.is_empty() {
                            info.reflect_default = Some(rhs);
                        }
                    }
                    "ReflectSetter" => info.has_reflect_setter = true,
                    "LegacyNullToEmptyString" => info.legacy_null_to_empty = true,
                    "Global" => info.is_global = true,
                    "Unscopable" => info.is_unscopable = true,
                    "SameObject" => info.is_same_object = true,
                    "PutForwards" if !rhs.is_empty() => info.put_forwards = Some(rhs),
                    "LegacyWindowAlias" if !rhs.is_empty() => {
                        let inner = rhs.trim_matches(|c| c == '(' || c == ')');
                        for part in inner.split(',') {
                            let alias = part.trim();
                            if !alias.is_empty() {
                                info.legacy_window_aliases.push(alias.to_string());
                            }
                        }
                    }
                    _ => {}
                }
                let _ = self.eat_sym(',');
            }
            self.expect_sym(']');
        }
        info
    }

    fn parse_type(&mut self) -> TypeSpec {
        let ext = self.parse_ext_attrs();
        let mut spec = if self.is_sym('(') {
            self.skip_balanced('(', ')');
            let mut s = TypeSpec::simple("(union)");
            s.is_union = true;
            s
        } else if self.eat_ident("unsigned") {
            if self.eat_ident("short") {
                TypeSpec::simple("unsigned short")
            } else if self.eat_ident("long") {
                if self.eat_ident("long") {
                    TypeSpec::simple("unsigned long long")
                } else {
                    TypeSpec::simple("unsigned long")
                }
            } else {
                self.fail("expected short or long after unsigned")
            }
        } else if self.eat_ident("unrestricted") {
            let inner = self.expect_ident();
            TypeSpec::simple(&format!("unrestricted {inner}"))
        } else if self.eat_ident("long") {
            if self.eat_ident("long") {
                TypeSpec::simple("long long")
            } else {
                TypeSpec::simple("long")
            }
        } else {
            let ident = self.expect_ident();
            let mut s = TypeSpec::simple(&ident);
            if self.is_sym('<') {
                self.skip_balanced('<', '>');
                match ident.as_str() {
                    "sequence" => s.is_sequence = true,
                    "Promise" => s.is_promise = true,
                    "FrozenArray" => s.is_frozen_array = true,
                    "ObservableArray" => s.is_observable_array = true,
                    "record" => s.is_record = true,
                    _ => {}
                }
            }
            s
        };
        if self.eat_sym('?') {
            spec.is_nullable = true;
        }
        spec.legacy_null_to_empty = ext.legacy_null_to_empty;
        spec
    }

    fn parse_arg_list(&mut self) -> Vec<ArgDef> {
        self.expect_sym('(');
        let mut args = Vec::new();
        while !self.is_sym(')') {
            let ext = self.parse_ext_attrs();
            let optional = self.eat_ident("optional");
            let mut ty = self.parse_type();
            ty.legacy_null_to_empty |= ext.legacy_null_to_empty;
            let variadic = self.eat_ellipsis();
            let _arg_name = self.expect_ident();
            if self.eat_sym('=') {
                self.skip_default_expr();
            }
            args.push(ArgDef {
                type_spec: ty,
                kind: WebIdlArgKind::Any,
                optional,
                variadic,
            });
            let _ = self.eat_sym(',');
        }
        self.expect_sym(')');
        args
    }

    fn parse_const_val(&mut self) -> i64 {
        let neg = self.eat_sym('-');
        match self.next().kind.clone() {
            TokKind::Int(v) => {
                if neg { -v } else { v }
            }
            other => self.fail(&format!("expected int const, got {other:?}")),
        }
    }

    fn parse_body(&mut self, owner_name: &str) -> BodyMembers {
        self.expect_sym('{');
        let mut body = BodyMembers::empty();
        while !self.is_sym('}') {
            let ext = self.parse_ext_attrs();
            if self.eat_ident("const") {
                let _ty = self.parse_type();
                let name = self.expect_ident();
                self.expect_sym('=');
                let value = self.parse_const_val();
                self.expect_sym(';');
                body.consts.push(ConstDef { name, value });
                continue;
            }
            if self.eat_ident("constructor") {
                let args = self.parse_arg_list();
                self.expect_sym(';');
                let min_arity = args.iter().filter(|a| !a.optional && !a.variadic).count() as u8;
                body.ops.push(OpDef {
                    name: "constructor".to_string(),
                    is_static: false,
                    is_ctor: true,
                    is_unscopable: false,
                    min_arity,
                    args,
                    ret_type: TypeSpec::simple(owner_name),
                    ret_kind: WebIdlArgKind::Interface,
                });
                continue;
            }
            if self.eat_ident("iterable") {
                if self.eat_sym('<') {
                    let _first = self.parse_type();
                    if self.eat_sym('>') {
                        body.is_value_iterable = true;
                    }
                }
                self.skip_until_semi();
                continue;
            }
            if self.is_ident("maplike")
                || self.is_ident("setlike")
                || self.is_ident("async_iterable")
            {
                self.skip_until_semi();
                continue;
            }
            let mut is_stringifier = false;
            if self.eat_ident("stringifier") {
                if self.eat_sym(';') {
                    body.ops.push(OpDef {
                        name: "toString".to_string(),
                        is_static: false,
                        is_ctor: false,
                        is_unscopable: ext.is_unscopable,
                        min_arity: 0,
                        args: Vec::new(),
                        ret_type: TypeSpec::simple("DOMString"),
                        ret_kind: WebIdlArgKind::DomString,
                    });
                    continue;
                }
                is_stringifier = true;
            }
            let mut writable = true;
            let mut is_static = false;
            while self.is_ident("inherit")
                || self.is_ident("readonly")
                || self.is_ident("static")
                || self.is_ident("getter")
                || self.is_ident("setter")
                || self.is_ident("deleter")
                || self.is_ident("stringifier")
            {
                if self.is_ident("readonly") {
                    writable = false;
                }
                if self.is_ident("static") {
                    is_static = true;
                }
                if self.is_ident("stringifier") {
                    is_stringifier = true;
                }
                self.pos += 1;
            }
            if self.eat_ident("attribute") {
                let ty = self.parse_type();
                let raw_name = self.expect_ident();
                let name = raw_name.strip_prefix('_').unwrap_or(&raw_name).to_string();
                self.expect_sym(';');
                let reflect = resolve_reflect_spec(&ext, &ty, &name);
                body.attrs.push(AttrDef {
                    name,
                    writable,
                    type_spec: ty,
                    arg_kind: WebIdlArgKind::Any,
                    reflect,
                    is_unscopable: ext.is_unscopable,
                    is_same_object: ext.is_same_object,
                    put_forwards: ext.put_forwards.clone(),
                });
                if is_stringifier {
                    body.ops.push(OpDef {
                        name: "toString".to_string(),
                        is_static: false,
                        is_ctor: false,
                        is_unscopable: ext.is_unscopable,
                        min_arity: 0,
                        args: Vec::new(),
                        ret_type: TypeSpec::simple("DOMString"),
                        ret_kind: WebIdlArgKind::DomString,
                    });
                }
                continue;
            }
            let ret_type = self.parse_type();
            if let Some(TokKind::Ident(raw_op_name)) = self.peek().map(|t| t.kind.clone()) {
                self.pos += 1;
                let op_name = raw_op_name.strip_prefix('_').unwrap_or(&raw_op_name).to_string();
                let args = self.parse_arg_list();
                self.expect_sym(';');
                let min_arity = args.iter().filter(|a| !a.optional && !a.variadic).count() as u8;
                body.ops.push(OpDef {
                    name: op_name,
                    is_static,
                    is_ctor: false,
                    is_unscopable: ext.is_unscopable,
                    min_arity,
                    args,
                    ret_type,
                    ret_kind: WebIdlArgKind::Any,
                });
            } else {
                self.skip_until_semi();
            }
        }
        self.expect_sym('}');
        self.expect_sym(';');
        body
    }
}

fn resolve_reflect_spec(ext: &ExtAttrInfo, ty: &TypeSpec, prop_name: &str) -> Option<ReflectSpec> {
    let any_reflect = ext.has_reflect
        || ext.has_reflect_url
        || ext.has_reflect_non_neg
        || ext.has_reflect_pos
        || ext.has_reflect_setter;
    if !any_reflect {
        return None;
    }
    let kind = match ty.raw_name.as_str() {
        "boolean" if !ext.has_reflect_setter || ext.has_reflect => ReflectKind::Boolean,
        "long" => {
            let def = ext
                .reflect_default
                .as_deref()
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(if ext.has_reflect_non_neg { -1 } else { 0 });
            ReflectKind::Long(def)
        }
        "unsigned long" => {
            let def = ext
                .reflect_default
                .as_deref()
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(if ext.has_reflect_pos { 1 } else { 0 });
            ReflectKind::ULong(def)
        }
        "DOMString" | "USVString" => {
            if ext.has_reflect_url || (ext.has_reflect_setter && prop_name == "formAction") {
                ReflectKind::Url
            } else if ext.has_reflect {
                ReflectKind::String
            } else {
                return None;
            }
        }
        _ => return None,
    };
    let attr_name = ext
        .reflect_attr
        .clone()
        .unwrap_or_else(|| prop_name.to_ascii_lowercase());
    Some(ReflectSpec { attr_name, kind })
}

pub fn parse_file(file: &str, toks: &[Token], out: &mut ParsedIdl) {
    let mut p = Parser::new(file, toks);
    while p.peek().is_some() {
        let ext = p.parse_ext_attrs();
        if p.peek().is_none() {
            break;
        }
        if p.eat_ident("partial") {
            if p.eat_ident("interface") {
                if p.eat_ident("mixin") {
                    let loc = p.loc_here();
                    let name = p.expect_ident();
                    let body = p.parse_body(&name);
                    out.partial_mixins.push((name, body, loc));
                } else {
                    let loc = p.loc_here();
                    let name = p.expect_ident();
                    let body = p.parse_body(&name);
                    out.partial_interfaces.push(PartialIfaceDef {
                        name,
                        is_global: ext.is_global,
                        legacy_aliases: ext.legacy_window_aliases,
                        members: body,
                        loc,
                    });
                }
            } else if p.eat_ident("dictionary") {
                let name = p.expect_ident();
                out.dictionaries.insert(name);
                p.skip_until_semi();
            } else if p.eat_ident("namespace") {
                let loc = p.loc_here();
                let name = p.expect_ident();
                let body = p.parse_body(&name);
                out.partial_namespaces.push((name, body, loc));
            } else {
                p.skip_until_semi();
            }
            continue;
        }
        if p.eat_ident("callback") {
            if p.eat_ident("interface") {
                let loc = p.loc_here();
                let name = p.expect_ident();
                let parent = if p.eat_sym(':') { Some(p.expect_ident()) } else { None };
                let members = p.parse_body(&name);
                let is_value_iterable = members.is_value_iterable;
                out.interfaces.push(IfaceDef {
                    name,
                    parent,
                    is_global: ext.is_global,
                    has_ctor: false,
                    ctor_min_arity: 0,
                    is_value_iterable,
                    legacy_aliases: ext.legacy_window_aliases,
                    unscopables: Vec::new(),
                    members,
                    loc,
                });
            } else {
                let name = p.expect_ident();
                out.callbacks.insert(name);
                p.skip_until_semi();
            }
            continue;
        }
        if p.eat_ident("interface") {
            if p.eat_ident("mixin") {
                let loc = p.loc_here();
                let name = p.expect_ident();
                let members = p.parse_body(&name);
                out.mixins.push(MixinDef { name, members, loc });
            } else {
                let loc = p.loc_here();
                let name = p.expect_ident();
                let parent = if p.eat_sym(':') { Some(p.expect_ident()) } else { None };
                let members = p.parse_body(&name);
                let is_value_iterable = members.is_value_iterable;
                out.interfaces.push(IfaceDef {
                    name,
                    parent,
                    is_global: ext.is_global,
                    has_ctor: false,
                    ctor_min_arity: 0,
                    is_value_iterable,
                    legacy_aliases: ext.legacy_window_aliases,
                    unscopables: Vec::new(),
                    members,
                    loc,
                });
            }
            continue;
        }
        if p.eat_ident("namespace") {
            let loc = p.loc_here();
            let name = p.expect_ident();
            let members = p.parse_body(&name);
            out.namespaces.push(NamespaceDef { name, members, loc });
            continue;
        }
        if p.eat_ident("dictionary") {
            let name = p.expect_ident();
            out.dictionaries.insert(name);
            p.skip_until_semi();
            continue;
        }
        if p.eat_ident("enum") {
            let name = p.expect_ident();
            out.enums.insert(name);
            p.skip_until_semi();
            continue;
        }
        if p.eat_ident("typedef") {
            let ty = p.parse_type();
            let name = p.expect_ident();
            p.expect_sym(';');
            out.typedefs.insert(name, ty);
            continue;
        }
        let loc = p.loc_here();
        let target = p.expect_ident();
        if p.eat_ident("includes") {
            let mixin = p.expect_ident();
            p.expect_sym(';');
            out.includes.push(IncludesDef { target, mixin, loc });
            continue;
        }
        p.fail(&format!("unexpected top-level declaration starting with '{target}'"));
    }
}
