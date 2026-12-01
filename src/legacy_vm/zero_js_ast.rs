//! ZeroJS AST definitions, security traps, and parser state.

use crate::zero_js_lex::{tokenize, Token};
use crate::zero_js_stmt::parse_stmt;

const MAX_PARSER_DEPTH: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JsTrap {
    ParseError(String),
    DynamicCodeForbidden,
    PrototypePollutionBlocked,
    FuelExhausted,
    HeapLimitExceeded,
    EgressBlocked(String),
    CallDepthExceeded,
    TypeError(String),
    RuntimeError(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Eq,
    Neq,
    StrictEq,
    StrictNeq,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Not,
}

#[derive(Clone, Debug)]
pub enum Expr {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Ident(String),
    Array(Vec<Expr>),
    Object(Vec<(String, Expr)>),
    Func { params: Vec<String>, body: Vec<Stmt> },
    Unary { op: UnOp, expr: Box<Expr> },
    Binary { op: BinOp, left: Box<Expr>, right: Box<Expr> },
    Assign { target: AssignTarget, value: Box<Expr> },
    CompoundAssign { target: AssignTarget, op: BinOp, value: Box<Expr> },
    Prop { object: Box<Expr>, prop: String },
    Index { object: Box<Expr>, index: Box<Expr> },
    Call { callee: Box<Expr>, args: Vec<Expr> },
}

#[derive(Clone, Debug)]
pub enum AssignTarget {
    Var(String),
    Prop { object: Box<Expr>, prop: String },
    Index { object: Box<Expr>, index: Box<Expr> },
}

#[derive(Clone, Debug)]
pub enum Stmt {
    VarDecl { name: String, is_const: bool, init: Expr },
    FuncDecl { name: String, params: Vec<String>, body: Vec<Stmt> },
    Return(Option<Expr>),
    If { cond: Expr, then_branch: Vec<Stmt>, else_branch: Vec<Stmt> },
    While { cond: Expr, body: Vec<Stmt> },
    For { init: Option<Box<Stmt>>, cond: Option<Expr>, step: Option<Expr>, body: Vec<Stmt> },
    Block(Vec<Stmt>),
    Expr(Expr),
}

#[derive(Clone, Debug)]
pub struct Program {
    pub stmts: Vec<Stmt>,
}

pub struct Parser {
    pub tokens: Vec<Token>,
    pub pos: usize,
    pub depth: usize,
}

pub fn is_forbidden_prop(name: &str) -> bool {
    matches!(name, "__proto__" | "prototype" | "constructor")
}

pub fn is_forbidden_global(name: &str) -> bool {
    matches!(name, "eval" | "Function")
}

pub fn parse_program(src: &str) -> Result<Program, JsTrap> {
    let tokens = tokenize(src)?;
    let mut parser = Parser { tokens, pos: 0, depth: 0 };
    let mut stmts = Vec::new();
    while !matches!(parser.peek(), Token::Eof) {
        stmts.push(parse_stmt(&mut parser)?);
    }
    Ok(Program { stmts })
}

impl Parser {
    pub fn peek(&self) -> &Token {
        self.tokens.get(self.pos).unwrap_or(&Token::Eof)
    }

    pub fn bump(&mut self) -> Token {
        crate::constants::codec_util::bump_slice(&self.tokens, &mut self.pos, Token::Eof)
    }

    pub fn eat(&mut self, want: &Token) -> bool {
        if self.peek() == want {
            let _ = self.bump();
            true
        } else {
            false
        }
    }

    pub fn expect_tok(&mut self, want: &Token) -> Result<(), JsTrap> {
        if self.eat(want) {
            Ok(())
        } else {
            Err(JsTrap::ParseError(format!("expected {want:?}, got {:?}", self.peek())))
        }
    }

    pub fn enter_depth(&mut self) -> Result<(), JsTrap> {
        self.depth = self.depth.saturating_add(1);
        if self.depth > MAX_PARSER_DEPTH {
            return Err(JsTrap::ParseError("max nesting depth exceeded".to_string()));
        }
        Ok(())
    }

    pub fn leave_depth(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    pub fn expect_ident(&mut self) -> Result<String, JsTrap> {
        match self.bump() {
            Token::Ident(name) => Ok(name),
            other => Err(JsTrap::ParseError(format!("expected ident, got {other:?}"))),
        }
    }

    pub(crate) fn parse_delimited_body<T, F>(
        &mut self,
        close: &Token,
        sep: Option<&Token>,
        mut item: F,
    ) -> Result<Vec<T>, JsTrap>
    where
        F: FnMut(&mut Self) -> Result<T, JsTrap>,
    {
        let mut items = Vec::new();
        while self.peek() != close && !matches!(self.peek(), Token::Eof) {
            items.push(item(self)?);
            if let Some(s) = sep {
                if !self.eat(s) {
                    break;
                }
            }
        }
        self.expect_tok(close)?;
        Ok(items)
    }

    pub(crate) fn parse_delimited<T, F>(
        &mut self,
        open: &Token,
        close: &Token,
        sep: Option<&Token>,
        item: F,
    ) -> Result<Vec<T>, JsTrap>
    where
        F: FnMut(&mut Self) -> Result<T, JsTrap>,
    {
        self.expect_tok(open)?;
        self.parse_delimited_body(close, sep, item)
    }

    pub fn parse_param_list(&mut self) -> Result<Vec<String>, JsTrap> {
        self.parse_delimited(&Token::LParen, &Token::RParen, Some(&Token::Comma), Self::expect_ident)
    }

    pub fn parse_block(&mut self) -> Result<Vec<Stmt>, JsTrap> {
        self.parse_delimited(&Token::LBrace, &Token::RBrace, None, parse_stmt)
    }
}
