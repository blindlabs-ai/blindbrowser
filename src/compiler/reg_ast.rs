//! AST definitions and parser core for the ZeroJS/ZeroTS V2 register compiler.

use crate::reg_lex::{lex_reg, RegTok};
use crate::reg_parse_expr::parse_reg_expr;
use crate::reg_parse_stmt::parse_reg_stmt;
use crate::zero_js_ast::JsTrap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RBinOp {
    Add, Sub, Mul, Div, Mod, Pow,
    BitAnd, BitOr, BitXor, Shl, Shr, Ushr,
    Eq, Neq, StrictEq, StrictNeq, Lt, Le, Gt, Ge, In, Instanceof,
    And, Or, Nullish,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RUnOp {
    Plus, Neg, Not, BitNot, Typeof, Void, Delete,
}

#[derive(Clone, Debug)]
pub enum Pattern {
    Ident(String),
    Array(Vec<String>),
    Object(Vec<(String, String)>),
}

#[derive(Clone, Debug)]
pub(crate) enum PatKey {
    Static(String),
    Dyn(RExpr),
}

#[derive(Clone, Debug)]
pub(crate) enum RichPat {
    Ident(String),
    Target(RTarget),
    Hole,
    Array {
        elems: Vec<(RichPat, Option<RExpr>)>,
        rest: Option<Box<RichPat>>,
    },
    Object {
        props: Vec<(PatKey, RichPat, Option<RExpr>)>,
        rest: Option<Box<RichPat>>,
    },
}

#[derive(Clone, Debug)]
pub enum RTarget {
    Var(String),
    Prop { obj: Box<RExpr>, prop: String },
    Index { obj: Box<RExpr>, idx: Box<RExpr> },
    SuperProp { prop: String },
}

#[derive(Clone, Debug)]
pub enum TplAst {
    Lit(String),
    Expr(RExpr),
}

#[derive(Clone, Debug)]
pub enum RExpr {
    Undefined,
    Hole,
    Null,
    Bool(bool),
    Num(f64),
    BigInt(String),
    Str(String),
    Regex { pattern: String, flags: String },
    Template(Vec<TplAst>),
    TaggedStrings { cooked: Vec<String>, raw: Vec<String> },
    Ident(String),
    This,
    NewTarget,
    ImportMeta,
    Spread(Box<RExpr>),
    Array(Vec<RExpr>),
    Object(Vec<(String, RExpr)>),
    Func {
        name: Option<String>,
        params: Vec<String>,
        body: Vec<RStmt>,
        is_async: bool,
        is_generator: bool,
        is_arrow: bool,
    },
    Unary { op: RUnOp, expr: Box<RExpr> },
    Await(Box<RExpr>),
    Yield { expr: Option<Box<RExpr>>, delegate: bool },
    Binary { op: RBinOp, left: Box<RExpr>, right: Box<RExpr> },
    Seq(Vec<RExpr>),
    Block { stmts: Vec<RStmt>, value: Box<RExpr> },
    Ternary { cond: Box<RExpr>, then_e: Box<RExpr>, else_e: Box<RExpr> },
    Assign { target: RTarget, value: Box<RExpr> },
    Compound { target: RTarget, op: RBinOp, value: Box<RExpr> },
    Update { target: RTarget, is_inc: bool, is_prefix: bool },
    Prop { obj: Box<RExpr>, prop: String, optional: bool },
    Index { obj: Box<RExpr>, idx: Box<RExpr>, optional: bool },
    Call { callee: Box<RExpr>, args: Vec<RExpr>, optional: bool },
    New { callee: Box<RExpr>, args: Vec<RExpr> },
    SuperCall(Vec<RExpr>),
    SuperMethod { method: String, args: Vec<RExpr> },
    PrivateIn { name: String, obj: Box<RExpr> },
    DynamicImport(Box<RExpr>),
}

#[derive(Clone, Debug)]
pub struct SwitchCase {
    pub test: Option<RExpr>,
    pub body: Vec<RStmt>,
}

#[derive(Clone, Debug)]
pub struct ClassField {
    pub name: String,
    pub init: Option<RExpr>,
    pub is_static: bool,
    pub block: Option<Vec<RStmt>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClassMethodKind {
    Normal,
    Getter,
    Setter,
}

#[derive(Clone, Debug)]
pub struct ClassMethod {
    pub name: String,
    pub computed_key: Option<RExpr>,
    pub params: Vec<String>,
    pub body: Vec<RStmt>,
    pub is_async: bool,
    pub is_generator: bool,
    pub is_static: bool,
    pub kind: ClassMethodKind,
}

#[derive(Clone, Debug)]
pub struct ImportSpec {
    pub imported: String,
    pub local: String,
}

#[derive(Clone, Debug)]
pub struct ExportSpec {
    pub local: String,
    pub exported: String,
}

#[derive(Clone, Debug)]
pub enum RStmt {
    ImportDecl {
        specifier: String,
        specs: Vec<ImportSpec>,
    },
    ExportDecl {
        stmt: Option<Box<RStmt>>,
        default_expr: Option<RExpr>,
        specs: Vec<ExportSpec>,
        from: Option<String>,
        star_ns: Option<Option<String>>,
    },
    VarDecl { pat: Pattern, is_const: bool, init: RExpr },
    FuncDecl {
        name: String,
        params: Vec<String>,
        body: Vec<RStmt>,
        is_async: bool,
        is_generator: bool,
    },
    ClassDecl {
        name: String,
        parent: Option<RExpr>,
        fields: Vec<ClassField>,
        methods: Vec<ClassMethod>,
    },
    Return(Option<RExpr>),
    If { cond: RExpr, then_b: Vec<RStmt>, else_b: Vec<RStmt> },
    Switch { disc: RExpr, cases: Vec<SwitchCase> },
    While { cond: RExpr, body: Vec<RStmt> },
    DoWhile { body: Vec<RStmt>, cond: RExpr },
    For { init: Option<Box<RStmt>>, cond: Option<RExpr>, step: Option<RExpr>, body: Vec<RStmt> },
    ForOf { var: String, iter: RExpr, body: Vec<RStmt> },
    ForIn { var: String, is_decl: bool, is_const: bool, obj: RExpr, body: Vec<RStmt> },
    Try { try_b: Vec<RStmt>, has_catch: bool, catch_var: Option<String>, catch_b: Vec<RStmt>, finally_b: Vec<RStmt> },
    Throw(RExpr),
    Break(Option<String>),
    Continue(Option<String>),
    Labeled { label: String, stmt: Box<RStmt> },
    Block(Vec<RStmt>),
    Seq(Vec<RStmt>),
    Expr(RExpr),
}

#[derive(Clone, Debug)]
pub struct RProgram {
    pub stmts: Vec<RStmt>,
}

pub struct RParser {
    pub toks: Vec<RegTok>,
    pub nl: Vec<bool>,
    pub pos: usize,
    pub depth: usize,
    pub gen_seq: u32,
    pub allow_in: bool,
    pub in_generator: bool,
    pub in_strict: bool,
}

pub fn parse_reg_program(src: &str) -> Result<RProgram, JsTrap> {
    let (toks, nl) = lex_reg(src)?;
    let mut p = RParser {
        toks,
        nl,
        pos: 0,
        depth: 0,
        gen_seq: 0,
        allow_in: true,
        in_generator: false,
        in_strict: false,
    };
    let mut in_prologue = true;
    let mut stmts = Vec::new();
    while !matches!(p.peek(), RegTok::Eof) {
        let stmt = parse_reg_stmt(&mut p)?;
        if in_prologue {
            match &stmt {
                RStmt::Expr(RExpr::Str(s)) => {
                    if s == "use strict" {
                        p.in_strict = true;
                    }
                }
                _ => in_prologue = false,
            }
        }
        stmts.push(stmt);
    }
    Ok(RProgram { stmts })
}

pub(crate) const MAX_PARSE_DEPTH: usize = 512;

impl RParser {
    pub(crate) fn parse_sub_expr_in_ctx(&mut self, code: &str) -> Result<RExpr, JsTrap> {
        let next_depth = self.depth.saturating_add(1);
        if next_depth > MAX_PARSE_DEPTH {
            return Err(JsTrap::ParseError("max nesting depth exceeded".to_string()));
        }
        let (toks, nl) = lex_reg(code)?;
        let mut p = RParser {
            toks,
            nl,
            pos: 0,
            depth: next_depth,
            gen_seq: self.gen_seq,
            allow_in: true,
            in_generator: self.in_generator,
            in_strict: self.in_strict,
        };
        let e = parse_reg_expr(&mut p)?;
        self.gen_seq = p.gen_seq;
        if !matches!(p.peek(), RegTok::Eof) {
            return Err(JsTrap::ParseError(format!("unexpected token: {:?}", p.peek())));
        }
        Ok(e)
    }
    pub fn peek(&self) -> &RegTok { self.toks.get(self.pos).unwrap_or(&RegTok::Eof) }
    pub fn peek_n(&self, n: usize) -> &RegTok { self.toks.get(self.pos.saturating_add(n)).unwrap_or(&RegTok::Eof) }
    pub fn nl_before(&self) -> bool { self.nl.get(self.pos).copied().unwrap_or(true) }
    pub fn nl_before_n(&self, n: usize) -> bool { self.nl.get(self.pos.saturating_add(n)).copied().unwrap_or(true) }
    pub fn with_in<T>(&mut self, f: impl FnOnce(&mut Self) -> T) -> T {
        let prev = self.allow_in;
        self.allow_in = true;
        let res = f(self);
        self.allow_in = prev;
        res
    }
    pub fn with_generator<T>(&mut self, is_gen: bool, f: impl FnOnce(&mut Self) -> T) -> T {
        let prev = self.in_generator;
        self.in_generator = is_gen;
        let res = f(self);
        self.in_generator = prev;
        res
    }
    pub fn with_strict<T>(&mut self, is_strict: bool, f: impl FnOnce(&mut Self) -> T) -> T {
        let prev = self.in_strict;
        self.in_strict = is_strict;
        let res = f(self);
        self.in_strict = prev;
        res
    }
    pub fn leave(&mut self) { self.depth = self.depth.saturating_sub(1); }

    pub fn bump(&mut self) -> RegTok {
        crate::constants::codec_util::bump_slice(&self.toks, &mut self.pos, RegTok::Eof)
    }

    pub fn eat(&mut self, want: &RegTok) -> bool {
        if self.peek() == want { let _ = self.bump(); true } else { false }
    }

    pub fn req_tok(&mut self, want: &RegTok) -> Result<(), JsTrap> {
        if self.eat(want) { Ok(()) } else { Err(JsTrap::ParseError(format!("expected {want:?}, got {:?}", self.peek()))) }
    }

    pub fn enter(&mut self) -> Result<(), JsTrap> {
        self.depth = self.depth.saturating_add(1);
        if self.depth > MAX_PARSE_DEPTH {
            return Err(JsTrap::ParseError("max nesting depth exceeded".to_string()));
        }
        Ok(())
    }

    pub(crate) fn is_ident_tok(tok: &RegTok) -> bool {
        matches!(tok, RegTok::Ident(_) | RegTok::Undefined)
    }

    pub fn expect_ident(&mut self) -> Result<String, JsTrap> {
        match self.bump() {
            RegTok::Ident(s) => Ok(s), RegTok::Default => Ok("default".to_string()),
            RegTok::Of => Ok("of".to_string()), RegTok::In => Ok("in".to_string()),
            RegTok::Async => Ok("async".to_string()),
            RegTok::Undefined => Ok("undefined".to_string()),
            other => Err(JsTrap::ParseError(format!("expected ident, got {other:?}"))),
        }
    }

    pub fn expect_prop_name(&mut self) -> Result<String, JsTrap> {
        let tok = self.bump();
        let kw = match tok {
            RegTok::Ident(s) => return Ok(s),
            RegTok::PrivateIdent(s) => {
                return Ok(format!("{}{s}", crate::constants::vm_sentinels::PREFIX_PRIV));
            }
            RegTok::Let => "let", RegTok::Const => "const", RegTok::Var => "var",
            RegTok::Function => "function", RegTok::Return => "return",
            RegTok::If => "if", RegTok::Else => "else", RegTok::While => "while",
            RegTok::Do => "do", RegTok::For => "for", RegTok::Of => "of", RegTok::In => "in",
            RegTok::Switch => "switch", RegTok::Case => "case", RegTok::Default => "default",
            RegTok::Break => "break", RegTok::Continue => "continue",
            RegTok::Try => "try", RegTok::Catch => "catch", RegTok::Finally => "finally",
            RegTok::Throw => "throw", RegTok::Class => "class", RegTok::Extends => "extends",
            RegTok::Super => "super", RegTok::New => "new", RegTok::This => "this",
            RegTok::Async => "async", RegTok::Await => "await", RegTok::Typeof => "typeof",
            RegTok::Delete => "delete", RegTok::Void => "void", RegTok::Instanceof => "instanceof",
            RegTok::True => "true", RegTok::False => "false",
            RegTok::Null => "null", RegTok::Undefined => "undefined",
            other => return Err(JsTrap::ParseError(format!("expected property name, got {other:?}"))),
        };
        Ok(kw.to_string())
    }

    pub(crate) fn next_tmp(&mut self, prefix: &str) -> String {
        let n = self.gen_seq;
        self.gen_seq = self.gen_seq.saturating_add(1);
        format!("{prefix}{n}")
    }

    pub(crate) fn parse_class_prop_key(&mut self) -> Result<(String, Option<RExpr>), JsTrap> {
        if self.eat(&RegTok::LBracket) {
            let expr = self.with_in(|p| crate::reg_parse_expr::parse_assign_expr(p))?;
            self.req_tok(&RegTok::RBracket)?;
            return Ok(match expr {
                RExpr::Str(s) => (s, None),
                RExpr::Num(n) => (format!("{n}"), None),
                RExpr::BigInt(s) => (s, None),
                other => ("__computed__".to_string(), Some(other)),
            });
        }
        Ok((self.parse_static_prop_key()?, None))
    }

    pub(crate) fn parse_static_prop_key(&mut self) -> Result<String, JsTrap> {
        if self.eat(&RegTok::LBracket) {
            let expr = self.with_in(|p| crate::reg_parse_expr::parse_assign_expr(p))?;
            self.req_tok(&RegTok::RBracket)?;
            return Ok(match expr {
                RExpr::Str(s) => s,
                RExpr::Num(n) => format!("{n}"),
                RExpr::BigInt(s) => s,
                _ => "__computed__".to_string(),
            });
        }
        match self.peek().clone() {
            RegTok::Str(s) => { let _ = self.bump(); Ok(s) }
            RegTok::Num(n) => { let _ = self.bump(); Ok(format!("{n}")) }
            RegTok::BigInt(s) => { let _ = self.bump(); Ok(s) }
            _ => self.expect_prop_name(),
        }
    }

    pub fn parse_block(&mut self) -> Result<Vec<RStmt>, JsTrap> {
        self.req_tok(&RegTok::LBrace)?;
        self.with_in(|p| {
            let mut stmts = Vec::new();
            while !matches!(p.peek(), RegTok::RBrace | RegTok::Eof) {
                stmts.push(parse_reg_stmt(p)?);
            }
            p.req_tok(&RegTok::RBrace)?;
            Ok(stmts)
        })
    }
}
