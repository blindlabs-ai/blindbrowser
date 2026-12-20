use super::types::{ReClassItem, ReOp, ReUnicodeProp};
use crate::constants::vm_sentinels::{REGEX_MAX_DEPTH, REGEX_MAX_OPS, REGEX_MAX_UNROLL};

pub(super) struct ReCompiler {
    chars: Vec<char>,
    pos: usize,
    num_groups: usize,
    total_captures: usize,
    prescan_names: Vec<(String, usize)>,
    num_marks: usize,
    depth: usize,
    unicode_sets: bool,
    pub(super) group_names: Vec<(String, usize)>,
}

impl ReCompiler {
    pub(super) fn new(pattern: &str, unicode_sets: bool) -> Self {
        let chars: Vec<char> = pattern.chars().collect();
        let (total_captures, prescan_names) = prescan_captures(&chars, unicode_sets);
        Self {
            chars,
            pos: 0,
            num_groups: 0,
            total_captures,
            prescan_names,
            num_marks: 0,
            depth: 0,
            unicode_sets,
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
        let num_branches = branches.len();
        if num_branches == 1 {
            return branches.pop();
        }
        let total_len: usize = branches
            .iter()
            .map(|b| b.len())
            .sum::<usize>()
            .saturating_add(num_branches.saturating_sub(1).saturating_mul(2));
        if total_len > REGEX_MAX_OPS {
            return None;
        }
        let mut out = Vec::with_capacity(total_len);
        let end_pc = total_len;
        for (idx, branch) in branches.into_iter().enumerate() {
            if idx.saturating_add(1) < num_branches {
                let b_start = out.len().saturating_add(1);
                let next_alt = b_start.saturating_add(branch.len()).saturating_add(1);
                out.push(ReOp::Split(b_start, next_alt));
                append_shifted(&mut out, &branch, b_start);
                out.push(ReOp::Jump(end_pc));
            } else {
                let b_start = out.len();
                append_shifted(&mut out, &branch, b_start);
            }
        }
        Some(out)
    }

    fn parse_seq(&mut self) -> Option<Vec<ReOp>> {
        let mut out = Vec::new();
        let mut lit_buf: Vec<char> = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ')' || ch == '|' {
                break;
            }
            let atom = self.parse_atom()?;
            let quantified = self.apply_quantifier(atom)?;
            if let [ReOp::Char(c)] = quantified.as_slice() {
                lit_buf.push(*c);
            } else {
                flush_lit_buf(&mut out, &mut lit_buf);
                let base = out.len();
                append_shifted(&mut out, &quantified, base);
            }
            let pending = usize::from(!lit_buf.is_empty());
            if out.len().saturating_add(pending) > REGEX_MAX_OPS {
                return None;
            }
        }
        flush_lit_buf(&mut out, &mut lit_buf);
        if out.len() > REGEX_MAX_OPS {
            return None;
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
                        let positive = self.bump() == Some('=');
                        let saved_marks = self.num_marks;
                        self.num_marks = 0;
                        let mut inner = self.parse_alt()?;
                        let sub_marks = self.num_marks;
                        self.num_marks = saved_marks;
                        if self.peek() == Some(')') { self.bump(); }
                        inner.push(ReOp::Match);
                        return Some(vec![ReOp::Lookbehind {
                            positive,
                            ops: inner,
                            num_marks: sub_marks,
                        }]);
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
            '1'..='9' => {
                let save = self.pos;
                let mut n = ch.to_digit(10).map(|d| d as usize);
                while let Some(d) = self.peek().and_then(|c| c.to_digit(10)) {
                    n = n.and_then(|v| v.checked_mul(10)?.checked_add(d as usize));
                    self.bump();
                }
                if let Some(idx) = n.filter(|&v| v > 0 && v <= self.total_captures) {
                    Some(vec![ReOp::BackRef(idx.saturating_sub(1))])
                } else {
                    self.pos = save;
                    Some(vec![ReOp::Char(ch)])
                }
            }
            'k' => self.parse_named_backref(),
            'p' => match self.parse_unicode_prop_item(false) {
                Some(it) => Some(vec![ReOp::Class { negated: false, items: vec![it] }]),
                None => Some(vec![ReOp::Char('p')]),
            },
            'P' => match self.parse_unicode_prop_item(true) {
                Some(it) => Some(vec![ReOp::Class { negated: false, items: vec![it] }]),
                None => Some(vec![ReOp::Char('P')]),
            },
            'x' => match self.read_hex_u32(2) {
                Some(v) => Some(self.code_unit_op(v)),
                None => Some(vec![ReOp::Char('x')]),
            },
            'u' => match self.read_braced_or_hex4() {
                Some(v) => Some(self.code_unit_op(v)),
                None => Some(vec![ReOp::Char('u')]),
            },
            other => Some(vec![ReOp::Char(other)]),
        }
    }

    fn parse_named_backref(&mut self) -> Option<Vec<ReOp>> {
        if self.peek() != Some('<') {
            return Some(vec![ReOp::Char('k')]);
        }
        let save = self.pos;
        self.bump();
        let mut name = String::new();
        while let Some(c) = self.bump() {
            if c == '>' {
                if let Some(&(_, gidx)) = self.prescan_names.iter().find(|(n, _)| n == &name) {
                    return Some(vec![ReOp::BackRef(gidx)]);
                }
                break;
            }
            if c == ')' || name.len() >= 128 {
                break;
            }
            name.push(c);
        }
        self.pos = save;
        Some(vec![ReOp::Char('k')])
    }

    fn read_braced_or_hex4(&mut self) -> Option<u32> {
        if self.peek() == Some('{') {
            let save = self.pos;
            self.bump();
            let mut val: u32 = 0;
            let mut has_digit = false;
            while let Some(c) = self.peek() {
                if c == '}' {
                    self.bump();
                    return if has_digit { Some(val) } else { self.pos = save; None };
                }
                let Some(d) = c.to_digit(16) else {
                    self.pos = save;
                    return None;
                };
                has_digit = true;
                val = val.saturating_mul(16).saturating_add(d);
                self.bump();
            }
            self.pos = save;
            return None;
        }
        self.read_hex_u32(4)
    }

    fn parse_unicode_prop_item(&mut self, negated: bool) -> Option<ReClassItem> {
        if self.peek() != Some('{') {
            return None;
        }
        let save = self.pos;
        self.bump();
        let mut name = String::new();
        while let Some(c) = self.bump() {
            if c == '}' {
                let prop = map_unicode_prop(&name)?;
                return Some(ReClassItem::UnicodeProp { prop, negated });
            }
            if name.len() >= 64 {
                break;
            }
            name.push(c);
        }
        self.pos = save;
        None
    }

    fn code_unit_op(&self, val: u32) -> Vec<ReOp> {
        if val <= 0x10_FFFF {
            return vec![ReOp::Char(crate::compiler::reg_lex::encode_lone_surrogate(val))];
        }
        vec![ReOp::Class {
            negated: false,
            items: vec![ReClassItem::Single(val)],
        }]
    }

    fn read_hex_u32(&mut self, count: usize) -> Option<u32> {
        let save = self.pos;
        let mut val: u32 = 0;
        for _ in 0..count {
            let Some(d) = self.bump().and_then(|c| c.to_digit(16)) else {
                self.pos = save;
                return None;
            };
            val = val.saturating_mul(16).saturating_add(d);
        }
        Some(val)
    }

    fn parse_class_atom(&mut self) -> Option<ReClassItem> {
        let ch = self.bump()?;
        if ch != '\\' {
            return Some(ReClassItem::Single(ch as u32));
        }
        let esc = self.bump()?;
        match esc {
            'd' => Some(ReClassItem::Digit(false)),
            'D' => Some(ReClassItem::Digit(true)),
            'w' => Some(ReClassItem::Word(false)),
            'W' => Some(ReClassItem::Word(true)),
            's' => Some(ReClassItem::Space(false)),
            'S' => Some(ReClassItem::Space(true)),
            'n' => Some(ReClassItem::Single('\n' as u32)),
            'r' => Some(ReClassItem::Single('\r' as u32)),
            't' => Some(ReClassItem::Single('\t' as u32)),
            'f' => Some(ReClassItem::Single('\x0C' as u32)),
            'v' => Some(ReClassItem::Single('\x0B' as u32)),
            '0'..='7' => {
                let mut val = esc.to_digit(8).unwrap_or(0);
                for _ in 0..2 {
                    let Some(d) = self.peek().and_then(|c| c.to_digit(8)) else {
                        break;
                    };
                    let next = val.saturating_mul(8).saturating_add(d);
                    if next <= 0o377 {
                        val = next;
                        self.bump();
                    } else {
                        break;
                    }
                }
                Some(ReClassItem::Single(val))
            }
            'p' => Some(self.parse_unicode_prop_item(false).unwrap_or(ReClassItem::Single('p' as u32))),
            'P' => Some(self.parse_unicode_prop_item(true).unwrap_or(ReClassItem::Single('P' as u32))),
            'x' => Some(ReClassItem::Single(self.read_hex_u32(2).unwrap_or('x' as u32))),
            'u' => Some(ReClassItem::Single(self.read_braced_or_hex4().unwrap_or('u' as u32))),
            other => Some(ReClassItem::Single(other as u32)),
        }
    }

    fn parse_class(&mut self) -> Option<Vec<ReOp>> {
        let negated = if self.peek() == Some('^') {
            self.bump();
            true
        } else {
            false
        };
        let items = if self.unicode_sets {
            self.parse_v_class_items()?
        } else {
            self.parse_legacy_class_items()?
        };
        Some(vec![ReOp::Class { negated, items }])
    }

    fn parse_legacy_class_items(&mut self) -> Option<Vec<ReClassItem>> {
        let mut items = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ']' {
                self.bump();
                break;
            }
            let first = self.parse_class_atom()?;
            let has_range = self.peek() == Some('-')
                && self.chars.get(self.pos.saturating_add(1)) != Some(&']');
            if has_range {
                if let ReClassItem::Single(lo) = first {
                    self.bump();
                    if let Some(ReClassItem::Single(hi)) = self.parse_class_atom() {
                        items.push(ReClassItem::Range(lo, hi));
                        continue;
                    }
                    items.push(ReClassItem::Single(lo));
                    items.push(ReClassItem::Single('-' as u32));
                    continue;
                }
            }
            items.push(first);
        }
        Some(items)
    }

    fn parse_v_class_operand(&mut self) -> Option<Vec<ReClassItem>> {
        let mut items = Vec::new();
        while let Some(ch) = self.peek() {
            if ch == ']' {
                break;
            }
            let next2 = self.chars.get(self.pos..self.pos.saturating_add(2));
            if next2 == Some(&['-', '-']) || next2 == Some(&['&', '&']) {
                break;
            }
            if ch == '[' {
                self.bump();
                let sub_neg = if self.peek() == Some('^') {
                    self.bump();
                    true
                } else {
                    false
                };
                let sub_items = self.parse_v_class_items()?;
                items.push(ReClassItem::SubClass {
                    negated: sub_neg,
                    items: sub_items,
                });
                continue;
            }
            let first = self.parse_class_atom()?;
            let is_range = self.peek() == Some('-')
                && self.chars.get(self.pos.saturating_add(1)) != Some(&']')
                && self.chars.get(self.pos.saturating_add(1)) != Some(&'-');
            if is_range {
                if let ReClassItem::Single(lo) = first {
                    self.bump();
                    if let Some(ReClassItem::Single(hi)) = self.parse_class_atom() {
                        items.push(ReClassItem::Range(lo, hi));
                        continue;
                    }
                    items.push(ReClassItem::Single(lo));
                    items.push(ReClassItem::Single('-' as u32));
                    continue;
                }
            }
            items.push(first);
        }
        Some(items)
    }

    fn parse_v_class_items(&mut self) -> Option<Vec<ReClassItem>> {
        let mut lhs = self.parse_v_class_operand()?;
        loop {
            let pair = self.chars.get(self.pos..self.pos.saturating_add(2));
            if pair == Some(&['-', '-']) || pair == Some(&['&', '&']) {
                let op = pair?[0];
                self.bump();
                self.bump();
                let rhs = self.parse_v_class_operand()?;
                lhs = vec![ReClassItem::SetOp { op, lhs, rhs }];
            } else {
                break;
            }
        }
        if self.peek() == Some(']') {
            self.bump();
        }
        Some(lhs)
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

fn prescan_captures(chars: &[char], unicode_sets: bool) -> (usize, Vec<(String, usize)>) {
    let mut count: usize = 0;
    let mut names: Vec<(String, usize)> = Vec::new();
    let mut i: usize = 0;
    let mut class_depth: usize = 0;
    while i < chars.len() {
        let ch = chars[i];
        i = i.saturating_add(1);
        if ch == '\\' {
            i = i.saturating_add(1);
            continue;
        }
        if class_depth > 0 {
            if ch == ']' {
                class_depth = class_depth.saturating_sub(1);
            } else if ch == '[' && unicode_sets {
                class_depth = class_depth.saturating_add(1);
            }
            continue;
        }
        if ch == '[' {
            class_depth = 1;
            continue;
        }
        if ch == '(' {
            if chars.get(i) == Some(&'?') {
                let next = chars.get(i.saturating_add(1)).copied();
                if next == Some('<')
                    && !matches!(chars.get(i.saturating_add(2)), Some('=' | '!'))
                {
                    let gidx = count;
                    count = count.saturating_add(1);
                    let mut j = i.saturating_add(2);
                    let mut name = String::new();
                    while let Some(&nc) = chars.get(j) {
                        if nc == '>' || nc == ')' {
                            break;
                        }
                        if name.len() < 128 {
                            name.push(nc);
                        }
                        j = j.saturating_add(1);
                    }
                    if !name.is_empty() && chars.get(j) == Some(&'>') {
                        names.push((name, gidx));
                    }
                }
            } else {
                count = count.saturating_add(1);
            }
        }
    }
    (count, names)
}

fn flush_lit_buf(out: &mut Vec<ReOp>, lit_buf: &mut Vec<char>) {
    match lit_buf.len() {
        0 => {}
        1 => {
            if let Some(c) = lit_buf.pop() {
                out.push(ReOp::Char(c));
            }
        }
        _ => {
            let boxed = std::mem::take(lit_buf).into_boxed_slice();
            out.push(ReOp::Lit(boxed));
        }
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
    let cu_unit = crate::compiler::reg_lex::decode_lone_surrogate(c).map(u32::from);
    match item {
        ReClassItem::Single(t) => {
            if let Some(cu) = cu_unit {
                cu == *t
            } else {
                char::from_u32(*t).is_some_and(|tc| ch_eq(c, tc, icase))
            }
        }
        ReClassItem::Range(lo, hi) => {
            let cu = cu_unit.unwrap_or(c as u32);
            if !icase {
                cu >= *lo && cu <= *hi
            } else {
                let in_raw = cu >= *lo && cu <= *hi;
                let cl = c.to_ascii_lowercase() as u32;
                let ll = char::from_u32(*lo).map_or(*lo, |x| x.to_ascii_lowercase() as u32);
                let hl = char::from_u32(*hi).map_or(*hi, |x| x.to_ascii_lowercase() as u32);
                in_raw || (cl >= ll && cl <= hl)
            }
        }
        ReClassItem::Digit(neg) => c.is_ascii_digit() ^ *neg,
        ReClassItem::Word(neg) => is_word_ch(c) ^ *neg,
        ReClassItem::Space(neg) => c.is_whitespace() ^ *neg,
        ReClassItem::UnicodeProp { prop, negated } => {
            match_unicode_prop(c, *prop, icase) ^ *negated
        }
        ReClassItem::SubClass { negated, items } => {
            items.iter().any(|it| match_class_item(c, it, icase)) ^ *negated
        }
        ReClassItem::SetOp { op, lhs, rhs } => {
            let l = lhs.iter().any(|it| match_class_item(c, it, icase));
            let r = rhs.iter().any(|it| match_class_item(c, it, icase));
            match op {
                '-' => l && !r,
                '&' => l && r,
                _ => false,
            }
        }
    }
}

fn map_unicode_prop(raw: &str) -> Option<ReUnicodeProp> {
    match raw {
        "L" | "Letter" | "General_Category=L" | "General_Category=Letter" | "gc=L"
        | "gc=Letter" | "Lm" | "Modifier_Letter" | "Lo" | "Other_Letter" => {
            Some(ReUnicodeProp::Letter)
        }
        "Lu" | "Uppercase_Letter" | "General_Category=Lu" | "gc=Lu" | "Uppercase" => {
            Some(ReUnicodeProp::Upper)
        }
        "Ll" | "Lowercase_Letter" | "General_Category=Ll" | "gc=Ll" | "Lowercase" => {
            Some(ReUnicodeProp::Lower)
        }
        "Lt" | "Titlecase_Letter" | "General_Category=Lt" | "gc=Lt" => Some(ReUnicodeProp::Title),
        "M" | "Mark" | "Mn" | "Mc" | "Me" | "General_Category=M" | "gc=M" => {
            Some(ReUnicodeProp::Mark)
        }
        "N" | "Number" | "General_Category=N" | "gc=N" | "Nl" | "No" => {
            Some(ReUnicodeProp::Number)
        }
        "Nd" | "Decimal_Number" | "digit" | "General_Category=Nd" | "gc=Nd" => {
            Some(ReUnicodeProp::Decimal)
        }
        "P" | "Punctuation" | "General_Category=P" | "gc=P" | "Pc" | "Pd" | "Ps" | "Pe"
        | "Pi" | "Pf" | "Po" => Some(ReUnicodeProp::Punct),
        "S" | "Symbol" | "General_Category=S" | "gc=S" | "Sm" | "Sc" | "Sk" | "So" => {
            Some(ReUnicodeProp::Symbol)
        }
        "Z" | "Separator" | "General_Category=Z" | "gc=Z" | "Zs" | "Zl" | "Zp" => {
            Some(ReUnicodeProp::Separator)
        }
        "C" | "Other" | "Cc" | "Control" | "Cf" | "Format" | "Co" | "Cs" => {
            Some(ReUnicodeProp::Control)
        }
        "ASCII" => Some(ReUnicodeProp::Ascii),
        "Alphabetic" | "Alpha" | "ID_Start" | "IDS" => Some(ReUnicodeProp::Alphabetic),
        "White_Space" | "space" | "WSpace" => Some(ReUnicodeProp::WhiteSpace),
        "Any" | "Assigned" => Some(ReUnicodeProp::Any),
        "Script=Han" | "sc=Han" | "Script_Extensions=Han" | "scx=Han" | "Han" => {
            Some(ReUnicodeProp::ScriptHan)
        }
        "Script=Hiragana" | "sc=Hiragana" | "Script_Extensions=Hiragana" | "Hiragana" => {
            Some(ReUnicodeProp::ScriptHiragana)
        }
        "Script=Katakana" | "sc=Katakana" | "Script_Extensions=Katakana" | "Katakana" => {
            Some(ReUnicodeProp::ScriptKatakana)
        }
        "Script=Latin" | "sc=Latin" | "Script_Extensions=Latin" | "scx=Latin" | "Latin" => {
            Some(ReUnicodeProp::ScriptLatin)
        }
        "Script=Greek" | "sc=Greek" | "Script_Extensions=Greek" | "Greek" => {
            Some(ReUnicodeProp::ScriptGreek)
        }
        "Script=Cyrillic" | "sc=Cyrillic" | "Script_Extensions=Cyrillic" | "Cyrillic" => {
            Some(ReUnicodeProp::ScriptCyrillic)
        }
        "Script=Arabic" | "sc=Arabic" | "Script_Extensions=Arabic" | "Arabic" => {
            Some(ReUnicodeProp::ScriptArabic)
        }
        "Script=Hebrew" | "sc=Hebrew" | "Script_Extensions=Hebrew" | "Hebrew" => {
            Some(ReUnicodeProp::ScriptHebrew)
        }
        "Script=Hangul" | "sc=Hangul" | "Script_Extensions=Hangul" | "Hangul" => {
            Some(ReUnicodeProp::ScriptHangul)
        }
        _ => None,
    }
}

fn is_ascii_symbol_ch(c: char) -> bool {
    matches!(c, '$' | '+' | '<' | '=' | '>' | '^' | '`' | '|' | '~')
}

fn match_unicode_prop(c: char, prop: ReUnicodeProp, icase: bool) -> bool {
    let cu = c as u32;
    match prop {
        ReUnicodeProp::Letter => c.is_alphabetic() && !(0x2160..=0x2188).contains(&cu),
        ReUnicodeProp::Upper => {
            if icase {
                c.is_alphabetic() && !(0x2160..=0x2188).contains(&cu)
            } else {
                c.is_uppercase()
            }
        }
        ReUnicodeProp::Lower => {
            if icase {
                c.is_alphabetic() && !(0x2160..=0x2188).contains(&cu)
            } else {
                c.is_lowercase()
            }
        }
        ReUnicodeProp::Title => {
            if icase {
                c.is_alphabetic()
            } else {
                matches!(
                    cu,
                    0x01C5 | 0x01C8 | 0x01CB | 0x01F2 | 0x1F88..=0x1F8F | 0x1F98..=0x1F9F
                        | 0x1FA8..=0x1FAF | 0x1FBC | 0x1FCC | 0x1FFC
                )
            }
        }
        ReUnicodeProp::Mark => {
            crate::compiler::unicode_ident::is_unicode_id_continue_extra(c)
                && !matches!(cu, 0x203F | 0x2040 | 0x2054 | 0xFE33 | 0xFE34 | 0xFE4D..=0xFE4F | 0xFF3F)
        }
        ReUnicodeProp::Number => c.is_numeric(),
        ReUnicodeProp::Decimal => {
            c.is_ascii_digit()
                || (c.is_numeric()
                    && (0x0660..=0x0669).contains(&cu)
                    || (0x06F0..=0x06F9).contains(&cu)
                    || (0x0966..=0x096F).contains(&cu)
                    || (0xFF10..=0xFF19).contains(&cu))
        }
        ReUnicodeProp::Punct => {
            (c.is_ascii_punctuation() && !is_ascii_symbol_ch(c))
                || matches!(
                    cu,
                    0x00A1 | 0x00AB | 0x00B7 | 0x00BB | 0x00BF | 0x2010..=0x2027
                        | 0x2030..=0x205E | 0x3001..=0x3003 | 0x3008..=0x3011
                        | 0x3014..=0x301F | 0xFF01..=0xFF0F | 0xFF1A..=0xFF20
                        | 0xFF3B..=0xFF40 | 0xFF5B..=0xFF65
                )
        }
        ReUnicodeProp::Symbol => {
            is_ascii_symbol_ch(c)
                || matches!(
                    cu,
                    0x00A2..=0x00A9 | 0x00AC | 0x00AE..=0x00B1 | 0x00B4 | 0x00B6 | 0x00B8
                        | 0x00D7 | 0x00F7 | 0x20AC | 0x2100..=0x27BF | 0x1F300..=0x1FAFF
                )
        }
        ReUnicodeProp::Separator => {
            c == ' '
                || matches!(
                    cu,
                    0x00A0 | 0x1680 | 0x2000..=0x200A | 0x2028 | 0x2029 | 0x202F | 0x205F | 0x3000
                )
        }
        ReUnicodeProp::Control => {
            c.is_control()
                || matches!(cu, 0x200B..=0x200F | 0x202A..=0x202E | 0x2060..=0x206F | 0xFEFF)
        }
        ReUnicodeProp::Ascii => c.is_ascii(),
        ReUnicodeProp::Alphabetic => c.is_alphabetic(),
        ReUnicodeProp::WhiteSpace => c.is_whitespace(),
        ReUnicodeProp::ScriptHan => matches!(
            cu,
            0x4E00..=0x9FFF | 0x3400..=0x4DBF | 0xF900..=0xFAFF | 0x20000..=0x2EBEF
        ),
        ReUnicodeProp::ScriptHiragana => (0x3040..=0x309F).contains(&cu),
        ReUnicodeProp::ScriptKatakana => {
            matches!(cu, 0x30A0..=0x30FF | 0x31F0..=0x31FF | 0xFF65..=0xFF9F)
        }
        ReUnicodeProp::ScriptLatin => {
            c.is_ascii_alphabetic()
                || (0x00C0..=0x024F).contains(&cu)
                || (0x1E00..=0x1EFF).contains(&cu)
        }
        ReUnicodeProp::ScriptGreek => {
            matches!(cu, 0x0370..=0x03FF | 0x1F00..=0x1FFF)
        }
        ReUnicodeProp::ScriptCyrillic => (0x0400..=0x052F).contains(&cu),
        ReUnicodeProp::ScriptArabic => {
            matches!(cu, 0x0600..=0x06FF | 0x0750..=0x077F | 0x08A0..=0x08FF)
        }
        ReUnicodeProp::ScriptHebrew => (0x0590..=0x05FF).contains(&cu),
        ReUnicodeProp::ScriptHangul => {
            matches!(cu, 0xAC00..=0xD7AF | 0x1100..=0x11FF | 0x3130..=0x318F)
        }
        ReUnicodeProp::Any => true,
    }
}
