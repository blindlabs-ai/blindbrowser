//! AST definitions and parser core for the ZeroJS/ZeroTS V2 register compiler.

use crate::reg_lex::{lex_reg, RegTok};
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
    Neg, Not, BitNot, Typeof, Void, Delete,
}

#[derive(Clone, Debug)]
pub enum Pattern {
    Ident(String),
    Array(Vec<String>),
    Object(Vec<(String, String)>),
}

#[derive(Clone, Debug)]
pub enum RTarget {
    Var(String),
    Prop { obj: Box<RExpr>, prop: String },
    Index { obj: Box<RExpr>, idx: Box<RExpr> },
}

#[derive(Clone, Debug)]
pub enum TplAst {
    Lit(String),
    Expr(RExpr),
}

#[derive(Clone, Debug)]
pub enum RExpr {
    Undefined,
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Regex { pattern: String, flags: String },
    Template(Vec<TplAst>),
    Ident(String),
    This,
    Array(Vec<RExpr>),
    Object(Vec<(String, RExpr)>),
    Func { params: Vec<String>, body: Vec<RStmt>, is_async: bool },
    Unary { op: RUnOp, expr: Box<RExpr> },
    Await(Box<RExpr>),
    Binary { op: RBinOp, left: Box<RExpr>, right: Box<RExpr> },
    Seq(Vec<RExpr>),
    Ternary { cond: Box<RExpr>, then_e: Box<RExpr>, else_e: Box<RExpr> },
    Assign { target: RTarget, value: Box<RExpr> },
    Compound { target: RTarget, op: RBinOp, value: Box<RExpr> },
    Prop { obj: Box<RExpr>, prop: String, optional: bool },
    Index { obj: Box<RExpr>, idx: Box<RExpr>, optional: bool },
    Call { callee: Box<RExpr>, args: Vec<RExpr>, optional: bool },
    New { callee: Box<RExpr>, args: Vec<RExpr> },
    SuperCall(Vec<RExpr>),
    SuperMethod { method: String, args: Vec<RExpr> },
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
}

#[derive(Clone, Debug)]
pub struct ClassMethod {
    pub name: String,
    pub params: Vec<String>,
    pub body: Vec<RStmt>,
    pub is_async: bool,
    pub is_static: bool,
}

#[derive(Clone, Debug)]
pub enum RStmt {
    VarDecl { pat: Pattern, is_const: bool, init: RExpr },
    FuncDecl { name: String, params: Vec<String>, body: Vec<RStmt>, is_async: bool },
    ClassDecl {
        name: String,
        parent: Option<String>,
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
    Try { try_b: Vec<RStmt>, catch_var: Option<String>, catch_b: Vec<RStmt>, finally_b: Vec<RStmt> },
    Throw(RExpr),
    Break,
    Continue,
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
    pub pos: usize,
    pub depth: usize,
}

pub fn parse_reg_program(src: &str) -> Result<RProgram, JsTrap> {
    let toks = lex_reg(src)?;
    let mut p = RParser { toks, pos: 0, depth: 0 };
    let mut stmts = Vec::new();
    while !matches!(p.peek(), RegTok::Eof) {
        stmts.push(parse_reg_stmt(&mut p)?);
    }
    Ok(RProgram { stmts })
}

impl RParser {
    pub fn peek(&self) -> &RegTok {
        self.toks.get(self.pos).unwrap_or(&RegTok::Eof)
    }

    pub fn peek_n(&self, n: usize) -> &RegTok {
        self.toks.get(self.pos.saturating_add(n)).unwrap_or(&RegTok::Eof)
    }

    pub fn bump(&mut self) -> RegTok {
        let tok = self.toks.get(self.pos).cloned().unwrap_or(RegTok::Eof);
        if self.pos < self.toks.len() {
            self.pos = self.pos.saturating_add(1);
        }
        tok
    }

    pub fn eat(&mut self, want: &RegTok) -> bool {
        if self.peek() == want {
            let _ = self.bump();
            true
        } else {
            false
        }
    }

    pub fn req_tok(&mut self, want: &RegTok) -> Result<(), JsTrap> {
        if self.eat(want) {
            Ok(())
        } else {
            Err(JsTrap::ParseError(format!("expected {want:?}, got {:?}", self.peek())))
        }
    }

    pub fn enter(&mut self) -> Result<(), JsTrap> {
        self.depth = self.depth.saturating_add(1);
        if self.depth > 64 {
            return Err(JsTrap::ParseError("max nesting depth exceeded".to_string()));
        }
        Ok(())
    }

    pub fn leave(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    pub fn expect_ident(&mut self) -> Result<String, JsTrap> {
        match self.bump() {
            RegTok::Ident(s) => Ok(s),
            RegTok::Default => Ok("default".to_string()),
            RegTok::Of => Ok("of".to_string()),
            RegTok::In => Ok("in".to_string()),
            RegTok::Async => Ok("async".to_string()),
            other => Err(JsTrap::ParseError(format!("expected ident, got {other:?}"))),
        }
    }

    pub fn expect_prop_name(&mut self) -> Result<String, JsTrap> {
        let tok = self.bump();
        let kw = match tok {
            RegTok::Ident(s) | RegTok::PrivateIdent(s) => return Ok(s),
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

    pub fn parse_params(&mut self) -> Result<Vec<String>, JsTrap> {
        self.req_tok(&RegTok::LParen)?;
        let mut params = Vec::new();
        while !matches!(self.peek(), RegTok::RParen | RegTok::Eof) {
            let _ = self.eat(&RegTok::Spread);
            if matches!(self.peek(), RegTok::LBracket | RegTok::LBrace) {
                self.skip_balanced_pat()?;
                params.push(format!("__p{}", params.len()));
            } else {
                params.push(self.expect_ident()?);
            }
            if self.eat(&RegTok::Eq) {
                let _ = crate::reg_parse_expr::parse_assign_expr(self)?;
            }
            if !self.eat(&RegTok::Comma) {
                break;
            }
        }
        self.req_tok(&RegTok::RParen)?;
        Ok(params)
    }

    fn skip_balanced_pat(&mut self) -> Result<(), JsTrap> {
        let (open, close) = match self.bump() {
            RegTok::LBracket => (RegTok::LBracket, RegTok::RBracket),
            RegTok::LBrace => (RegTok::LBrace, RegTok::RBrace),
            other => return Err(JsTrap::ParseError(format!("expected pattern, got {other:?}"))),
        };
        let mut depth: usize = 1;
        while depth > 0 && !matches!(self.peek(), RegTok::Eof) {
            let t = self.bump();
            if t == open {
                depth = depth.saturating_add(1);
            } else if t == close {
                depth = depth.saturating_sub(1);
            }
        }
        if depth != 0 {
            return Err(JsTrap::ParseError("unclosed destructuring pattern".to_string()));
        }
        Ok(())
    }

    pub fn parse_block(&mut self) -> Result<Vec<RStmt>, JsTrap> {
        self.req_tok(&RegTok::LBrace)?;
        let mut stmts = Vec::new();
        while !matches!(self.peek(), RegTok::RBrace | RegTok::Eof) {
            stmts.push(parse_reg_stmt(self)?);
        }
        self.req_tok(&RegTok::RBrace)?;
        Ok(stmts)
    }
}
