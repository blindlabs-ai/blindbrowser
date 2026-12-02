use super::types::{ReClassItem, ReOp};
use crate::constants::vm_sentinels::{REGEX_MAX_DEPTH, REGEX_MAX_OPS, REGEX_MAX_UNROLL};

pub(super) struct ReCompiler {
    chars: Vec<char>,
    pos: usize,
    num_groups: usize,
    num_marks: usize,
    depth: usize,
    pub(super) group_names: Vec<(String, usize)>,
}

impl ReCompiler {
    pub(super) fn new(pattern: &str) -> Self {
        Self {
            chars: pattern.chars().collect(),
            pos: 0,
            num_groups: 0,
            num_marks: 0,
            depth: 0,
            group_names: Vec::new(),
        }
    }

    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let ch = self.chars.get(self.pos).copied()?;
        self.pos = self.pos.saturating_add(1);
        Some(ch)
    }

    pub(super) fn compile(&mut self) -> Option<(Vec<ReOp>, usize, usize)> {
        let mut ops = self.parse_alt()?;
        if ops.len() >= REGEX_MAX_OPS {
            return None;
        }
        ops.push(ReOp::Match);
        Some((ops, self.num_groups, self.num_marks))
    }

    fn parse_alt(&mut self) -> Option<Vec<ReOp>> {
        if self.depth > REGEX_MAX_DEPTH {
            return None;
        }
        self.depth = self.depth.saturating_add(1);
        let mut branches = Vec::new();
        branches.push(self.parse_seq()?);
        while self.peek() == Some('|') {
            self.bump();
            branches.push(self.parse_seq()?);
        }
        self.depth = self.depth.saturating_sub(1);
        if branches.len() == 1 {
            return branches.pop();
        }
        let mut out = Vec::new();
        let mut iter = branches.into_iter().rev();
        if let Some(last) = iter.next() {
            out = last;
        }
        for branch in iter {
            let mut combined = Vec::with_capacity(branch.len().saturating_add(out.len()).saturating_add(2));
            let b_start = 1usize;
            let o_start = branch.len().saturating_add(2);
            combined.push(ReOp::Split(b_start, o_start));
            append_shifted(&mut combined, &branch, b_start);
            let end_pc = o_start.saturating_add(out.len());
            combined.push(ReOp::Jump(end_pc));
            append_shifted(&mut combined, &out, o_start);
            if combined.len() > REGEX_MAX_OPS {
                return None;
            }
            out = combined;
        }
        Some(out)
    }

    fn parse_seq(&mut self) -> Option<Vec<ReOp>> {
        let mut out = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ')' || ch == '|' {
                break;
            }
            let atom = self.parse_atom()?;
            let quantified = self.apply_quantifier(atom)?;
            let base = out.len();
            append_shifted(&mut out, &quantified, base);
            if out.len() > REGEX_MAX_OPS {
                return None;
            }
        }
        Some(out)
    }

    fn parse_atom(&mut self) -> Option<Vec<ReOp>> {
        let ch = self.bump()?;
        match ch {
            '^' => Some(vec![ReOp::AnchorStart]),
            '$' => Some(vec![ReOp::AnchorEnd]),
            '.' => Some(vec![ReOp::Any]),
            '[' => self.parse_class(),
            '\\' => self.parse_escape(),
            '(' => self.parse_group(),
            _ => Some(vec![ReOp::Char(ch)]),
        }
    }

    fn parse_group(&mut self) -> Option<Vec<ReOp>> {
        if self.peek() == Some('?') {
            self.bump();
            match self.bump() {
                Some(':') => {
                    let inner = self.parse_alt()?;
                    if self.peek() == Some(')') { self.bump(); }
                    return Some(inner);
                }
                Some('=') | Some('!') => {
                    let prev = self.chars.get(self.pos.saturating_sub(1)).copied();
                    let positive = prev == Some('=');
                    let saved_marks = self.num_marks;
                    self.num_marks = 0;
                    let mut inner = self.parse_alt()?;
                    let sub_marks = self.num_marks;
                    self.num_marks = saved_marks;
                    if self.peek() == Some(')') { self.bump(); }
                    inner.push(ReOp::Match);
                    return Some(vec![ReOp::Lookahead { positive, ops: inner, num_marks: sub_marks }]);
                }
                Some('<') => {
                    if matches!(self.peek(), Some('=') | Some('!')) {
                        let _ = self.bump();
                        let inner = self.parse_alt()?;
                        if self.peek() == Some(')') { self.bump(); }
                        return Some(inner);
                    }
                    let mut name = String::new();
                    while let Some(c) = self.peek() {
                        if c == '>' {
                            self.bump();
                            break;
                        }
                        if c == ')' {
                            break;
                        }
                        name.push(c);
                        self.bump();
                    }
                    let gidx = self.num_groups;
                    self.num_groups = self.num_groups.saturating_add(1);
                    if !name.is_empty() {
                        self.group_names.push((name, gidx));
                    }
                    let inner = self.parse_alt()?;
                    if self.peek() == Some(')') { self.bump(); }
                    let mut out = Vec::with_capacity(inner.len().saturating_add(2));
                    out.push(ReOp::SaveStart(gidx));
                    append_shifted(&mut out, &inner, 1);
                    out.push(ReOp::SaveEnd(gidx));
                    return Some(out);
                }
                _ => {
                    let inner = self.parse_alt()?;
                    if self.peek() == Some(')') { self.bump(); }
                    return Some(inner);
                }
            }
        }
        let gidx = self.num_groups;
        self.num_groups = self.num_groups.saturating_add(1);
        let inner = self.parse_alt()?;
        if self.peek() == Some(')') {
            self.bump();
        }
        let mut out = Vec::with_capacity(inner.len().saturating_add(2));
        out.push(ReOp::SaveStart(gidx));
        append_shifted(&mut out, &inner, 1);
        out.push(ReOp::SaveEnd(gidx));
        Some(out)
    }

    fn parse_escape(&mut self) -> Option<Vec<ReOp>> {
        let ch = self.bump()?;
        match ch {
            'd' => Some(vec![ReOp::Class { negated: false, items: vec![ReClassItem::Digit(false)] }]),
            'D' => Some(vec![ReOp::Class { negated: false, items: vec![ReClassItem::Digit(true)] }]),
            'w' => Some(vec![ReOp::Class { negated: false, items: vec![ReClassItem::Word(false)] }]),
            'W' => Some(vec![ReOp::Class { negated: false, items: vec![ReClassItem::Word(true)] }]),
            's' => Some(vec![ReOp::Class { negated: false, items: vec![ReClassItem::Space(false)] }]),
            'S' => Some(vec![ReOp::Class { negated: false, items: vec![ReClassItem::Space(true)] }]),
            'b' => Some(vec![ReOp::WordBound(true)]),
            'B' => Some(vec![ReOp::WordBound(false)]),
            'n' => Some(vec![ReOp::Char('\n')]),
            'r' => Some(vec![ReOp::Char('\r')]),
            't' => Some(vec![ReOp::Char('\t')]),
            'f' => Some(vec![ReOp::Char('\x0C')]),
            'v' => Some(vec![ReOp::Char('\x0B')]),
            '0' => Some(vec![ReOp::Char('\0')]),
            'x' => Some(vec![ReOp::Char(self.read_hex(2).unwrap_or('x'))]),
            'u' => Some(vec![ReOp::Char(self.read_hex(4).unwrap_or('u'))]),
            other => Some(vec![ReOp::Char(other)]),
        }
    }

    fn read_hex(&mut self, count: usize) -> Option<char> {
        let save = self.pos;
        let mut val: u32 = 0;
        for _ in 0..count {
            let d = self.bump()?.to_digit(16)?;
            val = val.saturating_mul(16).saturating_add(d);
        }
        char::from_u32(val).or_else(|| {
            self.pos = save;
            None
        })
    }

    fn parse_class_atom(&mut self) -> Option<ReClassItem> {
        let ch = self.bump()?;
        if ch != '\\' {
            return Some(ReClassItem::Single(ch));
        }
        let esc = self.bump()?;
        match esc {
            'd' => Some(ReClassItem::Digit(false)),
            'D' => Some(ReClassItem::Digit(true)),
            'w' => Some(ReClassItem::Word(false)),
            'W' => Some(ReClassItem::Word(true)),
            's' => Some(ReClassItem::Space(false)),
            'S' => Some(ReClassItem::Space(true)),
            'n' => Some(ReClassItem::Single('\n')),
            'r' => Some(ReClassItem::Single('\r')),
            't' => Some(ReClassItem::Single('\t')),
            'f' => Some(ReClassItem::Single('\x0C')),
            'v' => Some(ReClassItem::Single('\x0B')),
            '0' => Some(ReClassItem::Single('\0')),
            'x' => Some(ReClassItem::Single(self.read_hex(2).unwrap_or('x'))),
            'u' => Some(ReClassItem::Single(self.read_hex(4).unwrap_or('u'))),
            other => Some(ReClassItem::Single(other)),
        }
    }

    fn parse_class(&mut self) -> Option<Vec<ReOp>> {
        let negated = if self.peek() == Some('^') {
            self.bump();
            true
        } else {
            false
        };
        let mut items = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ']' && !items.is_empty() {
                self.bump();
                break;
            }
            if ch == ']' {
                self.bump();
                break;
            }
            let first = self.parse_class_atom()?;
            if self.peek() == Some('-') && self.chars.get(self.pos.saturating_add(1)) != Some(&']') {
                if let ReClassItem::Single(lo) = first {
                    self.bump();
                    if let Some(ReClassItem::Single(hi)) = self.parse_class_atom() {
                        items.push(ReClassItem::Range(lo, hi));
                        continue;
                    }
                    items.push(ReClassItem::Single(lo));
                    items.push(ReClassItem::Single('-'));
                    continue;
                }
            }
            items.push(first);
        }
        Some(vec![ReOp::Class { negated, items }])
    }

    fn parse_brace_quant(&mut self) -> Option<(usize, Option<usize>)> {
        let save = self.pos;
        if self.bump() != Some('{') {
            self.pos = save;
            return None;
        }
        let mut min_val: usize = 0;
        let mut has_min = false;
        while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) {
            has_min = true;
            min_val = min_val.saturating_mul(10).saturating_add(d as usize);
            self.bump();
        }
        if !has_min {
            self.pos = save;
            return None;
        }
        if self.peek() == Some('}') {
            self.bump();
            return Some((min_val, Some(min_val)));
        }
        if self.peek() != Some(',') {
            self.pos = save;
            return None;
        }
        self.bump();
        if self.peek() == Some('}') {
            self.bump();
            return Some((min_val, None));
        }
        let mut max_val: usize = 0;
        let mut has_max = false;
        while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) {
            has_max = true;
            max_val = max_val.saturating_mul(10).saturating_add(d as usize);
            self.bump();
        }
        if has_max && self.peek() == Some('}') {
            self.bump();
            return Some((min_val, Some(max_val)));
        }
        self.pos = save;
        None
    }

    fn apply_quantifier(&mut self, atom: Vec<ReOp>) -> Option<Vec<ReOp>> {
        let (min, max) = match self.peek() {
            Some('*') => { self.bump(); (0usize, None) }
            Some('+') => { self.bump(); (1usize, None) }
            Some('?') => { self.bump(); (0usize, Some(1)) }
            Some('{') => match self.parse_brace_quant() {
                Some(q) => q,
                None => return Some(atom),
            },
            _ => return Some(atom),
        };
        let lazy = if self.peek() == Some('?') {
            self.bump();
            true
        } else {
            false
        };
        if atom.is_empty() {
            return Some(atom);
        }
        let min_capped = min.min(REGEX_MAX_UNROLL);
        let mut out = Vec::new();
        for _ in 0..min_capped {
            let base = out.len();
            append_shifted(&mut out, &atom, base);
            if out.len() > REGEX_MAX_OPS {
                return None;
            }
        }
        match max {
            Some(mx) => {
                let extra = mx.saturating_sub(min_capped).min(REGEX_MAX_UNROLL);
                let step = atom.len().saturating_add(1);
                let after_extra = out.len().saturating_add(extra.saturating_mul(step));
                for _ in 0..extra {
                    let body_pc = out.len().saturating_add(1);
                    if lazy {
                        out.push(ReOp::Split(after_extra, body_pc));
                    } else {
                        out.push(ReOp::Split(body_pc, after_extra));
                    }
                    append_shifted(&mut out, &atom, body_pc);
                    if out.len() > REGEX_MAX_OPS {
                        return None;
                    }
                }
            }
            None => {
                let mark_id = self.num_marks;
                self.num_marks = self.num_marks.saturating_add(1);
                let split_pc = out.len();
                let body_pc = split_pc.saturating_add(1);
                let after_body = body_pc.saturating_add(1).saturating_add(atom.len());
                let exit_pc = after_body.saturating_add(2);
                if lazy {
                    out.push(ReOp::Split(exit_pc, body_pc));
                } else {
                    out.push(ReOp::Split(body_pc, exit_pc));
                }
                out.push(ReOp::Mark(mark_id));
                append_shifted(&mut out, &atom, body_pc.saturating_add(1));
                out.push(ReOp::CheckProgress(mark_id));
                out.push(ReOp::Jump(split_pc));
            }
        }
        Some(out)
    }
}

fn append_shifted(dst: &mut Vec<ReOp>, src: &[ReOp], offset: usize) {
    for op in src {
        let shifted = match op {
            ReOp::Split(a, b) => ReOp::Split(a.saturating_add(offset), b.saturating_add(offset)),
            ReOp::Jump(a) => ReOp::Jump(a.saturating_add(offset)),
            other => other.clone(),
        };
        dst.push(shifted);
    }
}

pub(super) fn is_word_ch(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

pub(super) fn ch_eq(a: char, b: char, icase: bool) -> bool {
    if !icase {
        a == b
    } else if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(&b)
    } else {
        a.to_lowercase().eq(b.to_lowercase())
    }
}

pub(super) fn match_class_item(c: char, item: &ReClassItem, icase: bool) -> bool {
    match *item {
        ReClassItem::Single(t) => ch_eq(c, t, icase),
        ReClassItem::Range(lo, hi) => {
            if !icase {
                c >= lo && c <= hi
            } else {
                let cl = c.to_ascii_lowercase();
                let ll = lo.to_ascii_lowercase();
                let hl = hi.to_ascii_lowercase();
                (c >= lo && c <= hi) || (cl >= ll && cl <= hl)
            }
        }
        ReClassItem::Digit(neg) => c.is_ascii_digit() ^ neg,
        ReClassItem::Word(neg) => is_word_ch(c) ^ neg,
        ReClassItem::Space(neg) => c.is_whitespace() ^ neg,
    }
}
