//! WHATWG XPath 1.0 tokenizer, AST, and recursive-descent parser.

#[derive(Clone, Debug, PartialEq, Eq)]
enum Tok {
    Slash,
    SlashSlash,
    Pipe,
    Plus,
    Minus,
    Eq,
    Neq,
    Lt,
    Le,
    Gt,
    Ge,
    LParen,
    RParen,
    LBracket,
    RBracket,
    At,
    Comma,
    Dot,
    DotDot,
    Star,
    And,
    Or,
    Div,
    Mod,
    Name(String),
    Func(String),
    Axis(String),
    NodeType(String),
    Str(String),
    Num(String),
}

fn is_name_start(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_' || b >= 0x80
}

fn is_name_cont(b: u8) -> bool {
    is_name_start(b) || b.is_ascii_digit() || b == b'-' || b == b'.'
}

fn prev_ends_expr(prev: Option<&Tok>) -> bool {
    matches!(
        prev,
        Some(
            Tok::RParen
                | Tok::RBracket
                | Tok::Dot
                | Tok::DotDot
                | Tok::Star
                | Tok::Name(_)
                | Tok::Str(_)
                | Tok::Num(_)
        )
    )
}

fn tokenize_xpath(src: &str) -> Result<Vec<Tok>, String> {
    let bytes = src.as_bytes();
    let (mut i, mut out) = (0usize, Vec::new());
    while i < bytes.len() {
        if bytes[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let (b, prev) = (bytes[i], out.last());
        let b2 = bytes.get(i + 1).copied();
        let tok = match b {
            b'/' if b2 == Some(b'/') => {
                i += 2;
                Tok::SlashSlash
            }
            b'/' => {
                i += 1;
                Tok::Slash
            }
            b'|' => {
                i += 1;
                Tok::Pipe
            }
            b'+' => {
                i += 1;
                Tok::Plus
            }
            b'-' => {
                i += 1;
                Tok::Minus
            }
            b'=' => {
                i += 1;
                Tok::Eq
            }
            b'!' if b2 == Some(b'=') => {
                i += 2;
                Tok::Neq
            }
            b'<' if b2 == Some(b'=') => {
                i += 2;
                Tok::Le
            }
            b'<' => {
                i += 1;
                Tok::Lt
            }
            b'>' if b2 == Some(b'=') => {
                i += 2;
                Tok::Ge
            }
            b'>' => {
                i += 1;
                Tok::Gt
            }
            b'(' => {
                i += 1;
                Tok::LParen
            }
            b')' => {
                i += 1;
                Tok::RParen
            }
            b'[' => {
                i += 1;
                Tok::LBracket
            }
            b']' => {
                i += 1;
                Tok::RBracket
            }
            b'@' => {
                i += 1;
                Tok::At
            }
            b',' => {
                i += 1;
                Tok::Comma
            }
            b'*' => {
                i += 1;
                Tok::Star
            }
            b'.' if b2 == Some(b'.') => {
                i += 2;
                Tok::DotDot
            }
            b'.' if b2.is_some_and(|c| c.is_ascii_digit()) => {
                let st = i;
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                Tok::Num(src[st..i].to_string())
            }
            b'.' => {
                i += 1;
                Tok::Dot
            }
            b'"' | b'\'' => {
                i += 1;
                let st = i;
                while i < bytes.len() && bytes[i] != b {
                    i += 1;
                }
                if i >= bytes.len() {
                    return Err("unterminated XPath string".to_string());
                }
                let s = src[st..i].to_string();
                i += 1;
                Tok::Str(s)
            }
            c if c.is_ascii_digit() => {
                let st = i;
                while i < bytes.len() && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                if bytes.get(i) == Some(&b'.') {
                    i += 1;
                    while i < bytes.len() && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                }
                Tok::Num(src[st..i].to_string())
            }
            c if is_name_start(c) => {
                let st = i;
                while i < bytes.len() && is_name_cont(bytes[i]) {
                    i += 1;
                }
                if bytes.get(i) == Some(&b':') && bytes.get(i + 1) != Some(&b':') {
                    i += 1;
                    if bytes.get(i) == Some(&b'*') {
                        i += 1;
                    } else {
                        while i < bytes.len() && is_name_cont(bytes[i]) {
                            i += 1;
                        }
                    }
                }
                let word = &src[st..i];
                let mut la = i;
                while la < bytes.len() && bytes[la].is_ascii_whitespace() {
                    la += 1;
                }
                if bytes.get(la) == Some(&b':') && bytes.get(la + 1) == Some(&b':') {
                    i = la + 2;
                    Tok::Axis(word.to_string())
                } else if bytes.get(la) == Some(&b'(') {
                    if matches!(word, "node" | "text" | "comment" | "processing-instruction") {
                        Tok::NodeType(word.to_string())
                    } else {
                        Tok::Func(word.to_string())
                    }
                } else if prev_ends_expr(prev) {
                    match word {
                        "and" => Tok::And,
                        "or" => Tok::Or,
                        "div" => Tok::Div,
                        "mod" => Tok::Mod,
                        _ => Tok::Name(word.to_string()),
                    }
                } else {
                    Tok::Name(word.to_string())
                }
            }
            _ => return Err(format!("unexpected XPath char '{}'", b as char)),
        };
        out.push(tok);
    }
    Ok(out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum AxisKind {
    Child,
    Descendant,
    Parent,
    Ancestor,
    FollowingSibling,
    PrecedingSibling,
    Following,
    Preceding,
    Attribute,
    SelfAxis,
    DescendantOrSelf,
    AncestorOrSelf,
}

#[derive(Clone)]
pub(super) enum NodeTest {
    Wildcard,
    Name(String),
    AnyNode,
    Text,
    Comment,
}

#[derive(Clone)]
pub(super) struct Step {
    pub(super) axis: AxisKind,
    pub(super) test: NodeTest,
    pub(super) preds: Vec<Expr>,
}

#[derive(Clone, Copy)]
pub(super) enum BinOp {
    Or,
    And,
    Eq,
    Neq,
    Lt,
    Le,
    Gt,
    Ge,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}

#[derive(Clone)]
pub(super) enum Expr {
    Str(String),
    Num(f64),
    Call(String, Vec<Expr>),
    Path { abs: bool, steps: Vec<Step> },
    Filter { base: Box<Expr>, preds: Vec<Expr>, tail: Option<Vec<Step>> },
    Union(Box<Expr>, Box<Expr>),
    UnaryNeg(Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
}

struct Parser {
    toks: Vec<Tok>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn bump(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned()?;
        self.pos += 1;
        Some(t)
    }

    fn parse_expr(&mut self) -> Result<Expr, String> {
        self.parse_prec(0)
    }

    fn parse_prec(&mut self, min_p: u8) -> Result<Expr, String> {
        let mut lhs = self.parse_unary()?;
        loop {
            let (p, op) = match self.peek() {
                Some(Tok::Or) => (1, BinOp::Or),
                Some(Tok::And) => (2, BinOp::And),
                Some(Tok::Eq) => (3, BinOp::Eq),
                Some(Tok::Neq) => (3, BinOp::Neq),
                Some(Tok::Lt) => (4, BinOp::Lt),
                Some(Tok::Le) => (4, BinOp::Le),
                Some(Tok::Gt) => (4, BinOp::Gt),
                Some(Tok::Ge) => (4, BinOp::Ge),
                Some(Tok::Plus) => (5, BinOp::Add),
                Some(Tok::Minus) => (5, BinOp::Sub),
                Some(Tok::Star) => (6, BinOp::Mul),
                Some(Tok::Div) => (6, BinOp::Div),
                Some(Tok::Mod) => (6, BinOp::Mod),
                _ => break,
            };
            if p < min_p {
                break;
            }
            self.bump();
            let rhs = self.parse_prec(p + 1)?;
            lhs = Expr::Binary(op, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<Expr, String> {
        if matches!(self.peek(), Some(Tok::Minus)) {
            self.bump();
            return Ok(Expr::UnaryNeg(Box::new(self.parse_unary()?)));
        }
        let mut lhs = self.parse_path_expr()?;
        while matches!(self.peek(), Some(Tok::Pipe)) {
            self.bump();
            lhs = Expr::Union(Box::new(lhs), Box::new(self.parse_path_expr()?));
        }
        Ok(lhs)
    }

    fn parse_path_expr(&mut self) -> Result<Expr, String> {
        if matches!(
            self.peek(),
            Some(Tok::LParen | Tok::Str(_) | Tok::Num(_) | Tok::Func(_))
        ) {
            let base = self.parse_primary()?;
            let preds = self.parse_preds()?;
            let tail = match self.peek() {
                Some(Tok::Slash) => {
                    self.bump();
                    Some(self.parse_rel_steps(false)?)
                }
                Some(Tok::SlashSlash) => {
                    self.bump();
                    Some(self.parse_rel_steps(true)?)
                }
                _ => None,
            };
            return Ok(if preds.is_empty() && tail.is_none() {
                base
            } else {
                Expr::Filter { base: Box::new(base), preds, tail }
            });
        }
        match self.peek() {
            Some(Tok::Slash) => {
                self.bump();
                let steps = if matches!(
                    self.peek(),
                    Some(
                        Tok::Dot
                            | Tok::DotDot
                            | Tok::At
                            | Tok::Star
                            | Tok::Name(_)
                            | Tok::Axis(_)
                            | Tok::NodeType(_)
                    )
                ) {
                    self.parse_rel_steps(false)?
                } else {
                    Vec::new()
                };
                Ok(Expr::Path { abs: true, steps })
            }
            Some(Tok::SlashSlash) => {
                self.bump();
                Ok(Expr::Path { abs: true, steps: self.parse_rel_steps(true)? })
            }
            _ => Ok(Expr::Path { abs: false, steps: self.parse_rel_steps(false)? }),
        }
    }

    fn parse_primary(&mut self) -> Result<Expr, String> {
        match self.bump() {
            Some(Tok::Str(s)) => Ok(Expr::Str(s)),
            Some(Tok::Num(n)) => Ok(Expr::Num(n.parse::<f64>().unwrap_or(f64::NAN))),
            Some(Tok::LParen) => {
                let e = self.parse_expr()?;
                if !matches!(self.bump(), Some(Tok::RParen)) {
                    return Err("expected ')'".to_string());
                }
                Ok(e)
            }
            Some(Tok::Func(name)) => {
                if !matches!(self.bump(), Some(Tok::LParen)) {
                    return Err("expected '('".to_string());
                }
                let mut args = Vec::new();
                if !matches!(self.peek(), Some(Tok::RParen)) {
                    loop {
                        args.push(self.parse_expr()?);
                        if matches!(self.peek(), Some(Tok::Comma)) {
                            self.bump();
                        } else {
                            break;
                        }
                    }
                }
                if !matches!(self.bump(), Some(Tok::RParen)) {
                    return Err("expected ')'".to_string());
                }
                Ok(Expr::Call(name, args))
            }
            other => Err(format!("unexpected token {other:?}")),
        }
    }

    fn parse_rel_steps(&mut self, leading_desc: bool) -> Result<Vec<Step>, String> {
        let mut steps = Vec::new();
        if leading_desc {
            steps.push(Step {
                axis: AxisKind::DescendantOrSelf,
                test: NodeTest::AnyNode,
                preds: Vec::new(),
            });
        }
        steps.push(self.parse_step()?);
        loop {
            match self.peek() {
                Some(Tok::Slash) => {
                    self.bump();
                    steps.push(self.parse_step()?);
                }
                Some(Tok::SlashSlash) => {
                    self.bump();
                    steps.push(Step {
                        axis: AxisKind::DescendantOrSelf,
                        test: NodeTest::AnyNode,
                        preds: Vec::new(),
                    });
                    steps.push(self.parse_step()?);
                }
                _ => break,
            }
        }
        Ok(steps)
    }

    fn parse_step(&mut self) -> Result<Step, String> {
        if matches!(self.peek(), Some(Tok::Dot)) {
            self.bump();
            return Ok(Step {
                axis: AxisKind::SelfAxis,
                test: NodeTest::AnyNode,
                preds: Vec::new(),
            });
        }
        if matches!(self.peek(), Some(Tok::DotDot)) {
            self.bump();
            return Ok(Step {
                axis: AxisKind::Parent,
                test: NodeTest::AnyNode,
                preds: Vec::new(),
            });
        }
        let axis = match self.peek() {
            Some(Tok::At) => {
                self.bump();
                AxisKind::Attribute
            }
            Some(Tok::Axis(_)) => match self.bump() {
                Some(Tok::Axis(ax)) => match ax.as_str() {
                    "child" => AxisKind::Child,
                    "descendant" => AxisKind::Descendant,
                    "parent" => AxisKind::Parent,
                    "ancestor" => AxisKind::Ancestor,
                    "following-sibling" => AxisKind::FollowingSibling,
                    "preceding-sibling" => AxisKind::PrecedingSibling,
                    "following" => AxisKind::Following,
                    "preceding" => AxisKind::Preceding,
                    "attribute" => AxisKind::Attribute,
                    "self" => AxisKind::SelfAxis,
                    "descendant-or-self" => AxisKind::DescendantOrSelf,
                    "ancestor-or-self" => AxisKind::AncestorOrSelf,
                    _ => return Err(format!("unknown axis '{ax}'")),
                },
                _ => unreachable!(),
            },
            _ => AxisKind::Child,
        };
        let test = match self.bump() {
            Some(Tok::Star) => NodeTest::Wildcard,
            Some(Tok::Name(n)) => {
                if n.ends_with(":*") {
                    NodeTest::Wildcard
                } else {
                    NodeTest::Name(n)
                }
            }
            Some(Tok::NodeType(kind)) => {
                if !matches!(self.bump(), Some(Tok::LParen)) {
                    return Err("expected '('".to_string());
                }
                if matches!(self.peek(), Some(Tok::Str(_))) {
                    self.bump();
                }
                if !matches!(self.bump(), Some(Tok::RParen)) {
                    return Err("expected ')'".to_string());
                }
                match kind.as_str() {
                    "text" => NodeTest::Text,
                    "comment" => NodeTest::Comment,
                    _ => NodeTest::AnyNode,
                }
            }
            other => return Err(format!("expected node test, got {other:?}")),
        };
        Ok(Step { axis, test, preds: self.parse_preds()? })
    }

    fn parse_preds(&mut self) -> Result<Vec<Expr>, String> {
        let mut preds = Vec::new();
        while matches!(self.peek(), Some(Tok::LBracket)) {
            self.bump();
            preds.push(self.parse_expr()?);
            if !matches!(self.bump(), Some(Tok::RBracket)) {
                return Err("expected ']'".to_string());
            }
        }
        Ok(preds)
    }
}

pub(super) fn parse_xpath(src: &str) -> Result<Expr, String> {
    let toks = tokenize_xpath(src)?;
    if toks.is_empty() {
        return Err("empty XPath".to_string());
    }
    let mut p = Parser { toks, pos: 0 };
    let e = p.parse_expr()?;
    if p.pos != p.toks.len() {
        return Err("trailing XPath tokens".to_string());
    }
    Ok(e)
}
