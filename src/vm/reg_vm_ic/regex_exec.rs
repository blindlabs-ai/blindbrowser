use super::regex_compile::{ch_eq, is_word_ch, match_class_item, ReCompiler};
use super::types::{ReDetailedMatch, ReFlags, ReOp};
use crate::constants::vm_sentinels::REGEX_MAX_STEPS;

struct ReFrame<'a> {
    ops: &'a [ReOp],
    positive: bool,
    stack_base: usize,
    pc: usize,
    pos: usize,
    num_marks: usize,
}

struct ReSaved {
    pc: usize,
    pos: usize,
}

struct ReScratch<'a> {
    cur_starts: Vec<Option<usize>>,
    cur_ends: Vec<Option<usize>>,
    cur_marks: Vec<usize>,
    starts_pool: Vec<Option<usize>>,
    ends_pool: Vec<Option<usize>>,
    marks_pool: Vec<usize>,
    stack: Vec<ReSaved>,
    frames: Vec<ReFrame<'a>>,
}

impl<'a> ReScratch<'a> {
    fn new(num_groups: usize, max_marks: usize) -> Self {
        Self {
            cur_starts: vec![None; num_groups],
            cur_ends: vec![None; num_groups],
            cur_marks: vec![usize::MAX; max_marks],
            starts_pool: Vec::with_capacity(64 * num_groups),
            ends_pool: Vec::with_capacity(64 * num_groups),
            marks_pool: Vec::with_capacity(64 * max_marks),
            stack: Vec::with_capacity(64),
            frames: Vec::with_capacity(16),
        }
    }

    fn reset(&mut self, num_marks: usize) {
        self.cur_starts.fill(None);
        self.cur_ends.fill(None);
        let active_m = num_marks.min(self.cur_marks.len());
        self.cur_marks[..active_m].fill(usize::MAX);
        self.starts_pool.clear();
        self.ends_pool.clear();
        self.marks_pool.clear();
        self.stack.clear();
        self.frames.clear();
    }

    fn push_state(&mut self, pc: usize, pos: usize, num_marks: usize) {
        self.starts_pool.extend_from_slice(&self.cur_starts);
        self.ends_pool.extend_from_slice(&self.cur_ends);
        let active_m = num_marks.min(self.cur_marks.len());
        self.marks_pool.extend_from_slice(&self.cur_marks[..active_m]);
        self.stack.push(ReSaved { pc, pos });
    }

    fn pop_state(&mut self, num_marks: usize) -> Option<ReSaved> {
        let saved = self.stack.pop()?;
        let g = self.cur_starts.len();
        let active_m = num_marks.min(self.cur_marks.len());
        let s_off = self.starts_pool.len().saturating_sub(g);
        if let Some(sl) = self.starts_pool.get(s_off..) {
            self.cur_starts.copy_from_slice(sl);
        }
        self.starts_pool.truncate(s_off);
        let e_off = self.ends_pool.len().saturating_sub(g);
        if let Some(sl) = self.ends_pool.get(e_off..) {
            self.cur_ends.copy_from_slice(sl);
        }
        self.ends_pool.truncate(e_off);
        let m_off = self.marks_pool.len().saturating_sub(active_m);
        if let Some(sl) = self.marks_pool.get(m_off..) {
            self.cur_marks[..active_m].copy_from_slice(sl);
        }
        self.marks_pool.truncate(m_off);
        Some(saved)
    }

    fn discard_to(&mut self, stack_base: usize, num_marks: usize) {
        let extra = self.stack.len().saturating_sub(stack_base);
        if extra == 0 {
            return;
        }
        let g = self.cur_starts.len();
        let active_m = num_marks.min(self.cur_marks.len());
        self.stack.truncate(stack_base);
        self.starts_pool
            .truncate(self.starts_pool.len().saturating_sub(extra.saturating_mul(g)));
        self.ends_pool
            .truncate(self.ends_pool.len().saturating_sub(extra.saturating_mul(g)));
        self.marks_pool.truncate(
            self.marks_pool
                .len()
                .saturating_sub(extra.saturating_mul(active_m)),
        );
    }
}

fn max_re_marks(root_ops: &[ReOp], root_marks: usize) -> usize {
    let mut best = root_marks;
    let mut work: Vec<&[ReOp]> = vec![root_ops];
    while let Some(ops) = work.pop() {
        for op in ops {
            if let ReOp::Lookahead { ops: sub_ops, num_marks, .. } = op {
                best = best.max(*num_marks);
                work.push(sub_ops);
            }
        }
    }
    best
}

type ReFindMatch = (usize, usize, Vec<Option<String>>);

fn run_re_at<'a>(
    ops: &'a [ReOp],
    chars: &[char],
    start_pos: usize,
    num_marks: usize,
    flags: ReFlags,
    steps: &mut usize,
    scratch: &mut ReScratch<'a>,
) -> Option<usize> {
    scratch.reset(num_marks);
    scratch.frames.push(ReFrame {
        ops,
        positive: true,
        stack_base: 0,
        pc: 0,
        pos: start_pos,
        num_marks,
    });
    while !scratch.frames.is_empty() {
        let frame_depth = scratch.frames.len();
        let Some(top) = scratch.frames.last_mut() else {
            break;
        };
        if *steps >= REGEX_MAX_STEPS {
            return None;
        }
        *steps = steps.saturating_add(1);
        let mut branch_failed = false;
        let mut frame_matched = false;
        let Some(op) = top.ops.get(top.pc) else {
            if handle_re_fail(scratch, true) {
                continue;
            }
            return None;
        };
        match op {
            ReOp::Match => {
                frame_matched = true;
            }
            ReOp::Char(target) => {
                if chars
                    .get(top.pos)
                    .is_some_and(|&c| ch_eq(c, *target, flags.ignore_case))
                {
                    top.pos = top.pos.saturating_add(1);
                    top.pc = top.pc.saturating_add(1);
                } else {
                    branch_failed = true;
                }
            }
            ReOp::Any => {
                let ok = chars
                    .get(top.pos)
                    .is_some_and(|&c| flags.dot_all || (c != '\n' && c != '\r'));
                if ok {
                    top.pos = top.pos.saturating_add(1);
                    top.pc = top.pc.saturating_add(1);
                } else {
                    branch_failed = true;
                }
            }
            ReOp::Class { negated, items } => {
                if let Some(&c) = chars.get(top.pos) {
                    let hit = items.iter().any(|it| match_class_item(c, it, flags.ignore_case));
                    if hit ^ *negated {
                        top.pos = top.pos.saturating_add(1);
                        top.pc = top.pc.saturating_add(1);
                    } else {
                        branch_failed = true;
                    }
                } else {
                    branch_failed = true;
                }
            }
            ReOp::AnchorStart => {
                let ok = top.pos == 0
                    || (flags.multiline
                        && chars.get(top.pos.saturating_sub(1)) == Some(&'\n'));
                if ok {
                    top.pc = top.pc.saturating_add(1);
                } else {
                    branch_failed = true;
                }
            }
            ReOp::AnchorEnd => {
                let ok = top.pos == chars.len()
                    || (flags.multiline && chars.get(top.pos) == Some(&'\n'));
                if ok {
                    top.pc = top.pc.saturating_add(1);
                } else {
                    branch_failed = true;
                }
            }
            ReOp::WordBound(want_bound) => {
                let prev_w = top.pos > 0
                    && chars.get(top.pos.saturating_sub(1)).is_some_and(|&c| is_word_ch(c));
                let next_w = chars.get(top.pos).is_some_and(|&c| is_word_ch(c));
                if (prev_w != next_w) == *want_bound {
                    top.pc = top.pc.saturating_add(1);
                } else {
                    branch_failed = true;
                }
            }
            ReOp::Split(a, b) => {
                let b_pc = *b;
                let a_pc = *a;
                let cur_pos = top.pos;
                let cur_marks = top.num_marks;
                top.pc = a_pc;
                scratch.push_state(b_pc, cur_pos, cur_marks);
            }
            ReOp::Jump(target) => {
                top.pc = *target;
            }
            ReOp::SaveStart(g) => {
                let cur_pos = top.pos;
                top.pc = top.pc.saturating_add(1);
                if let Some(slot) = scratch.cur_starts.get_mut(*g) {
                    *slot = Some(cur_pos);
                }
            }
            ReOp::SaveEnd(g) => {
                let cur_pos = top.pos;
                top.pc = top.pc.saturating_add(1);
                if let Some(slot) = scratch.cur_ends.get_mut(*g) {
                    *slot = Some(cur_pos);
                }
            }
            ReOp::Mark(m) => {
                let cur_pos = top.pos;
                top.pc = top.pc.saturating_add(1);
                if let Some(slot) = scratch.cur_marks.get_mut(*m) {
                    *slot = cur_pos;
                }
            }
            ReOp::CheckProgress(m) => {
                let prev = scratch.cur_marks.get(*m).copied().unwrap_or(usize::MAX);
                if top.pos == prev {
                    branch_failed = true;
                } else {
                    top.pc = top.pc.saturating_add(1);
                }
            }
            ReOp::Lookahead { positive, ops: sub_ops, num_marks: sub_marks } => {
                if frame_depth >= 16 {
                    return None;
                }
                let parent_pc = top.pc;
                let parent_pos = top.pos;
                let parent_marks = top.num_marks;
                scratch.push_state(parent_pc, parent_pos, parent_marks);
                let stack_base = scratch.stack.len();
                scratch.cur_starts.fill(None);
                scratch.cur_ends.fill(None);
                let active_sub = (*sub_marks).min(scratch.cur_marks.len());
                scratch.cur_marks[..active_sub].fill(usize::MAX);
                scratch.frames.push(ReFrame {
                    ops: sub_ops,
                    positive: *positive,
                    stack_base,
                    pc: 0,
                    pos: parent_pos,
                    num_marks: *sub_marks,
                });
            }
        }
        if frame_matched {
            if scratch.frames.len() == 1 {
                return scratch.frames.last().map(|f| f.pos);
            }
            let child = scratch.frames.pop()?;
            scratch.discard_to(child.stack_base, child.num_marks);
            let parent_marks = scratch.frames.last().map_or(0, |f| f.num_marks);
            let _ = scratch.pop_state(parent_marks);
            if child.positive {
                if let Some(parent) = scratch.frames.last_mut() {
                    parent.pc = parent.pc.saturating_add(1);
                }
            } else {
                branch_failed = true;
            }
        }
        if branch_failed && !handle_re_fail(scratch, true) {
            return None;
        }
    }
    None
}

fn handle_re_fail(
    scratch: &mut ReScratch<'_>,
    mut branch_failed: bool,
) -> bool {
    while branch_failed {
        let Some(top) = scratch.frames.last() else {
            return false;
        };
        let stack_base = top.stack_base;
        let top_marks = top.num_marks;
        if scratch.stack.len() > stack_base {
            if let Some(saved) = scratch.pop_state(top_marks) {
                if let Some(top_mut) = scratch.frames.last_mut() {
                    top_mut.pc = saved.pc;
                    top_mut.pos = saved.pos;
                }
                return true;
            }
        }
        if scratch.frames.len() == 1 {
            return false;
        }
        let Some(child) = scratch.frames.pop() else {
            return false;
        };
        let parent_marks = scratch.frames.last().map_or(0, |f| f.num_marks);
        let _ = scratch.pop_state(parent_marks);
        if !child.positive {
            if let Some(parent) = scratch.frames.last_mut() {
                parent.pc = parent.pc.saturating_add(1);
            }
            branch_failed = false;
        }
    }
    true
}


pub(crate) fn regex_find_detailed(
    pattern: &str,
    flags_str: &str,
    text: &str,
    start_char: usize,
) -> Option<ReDetailedMatch> {
    let mut comp = ReCompiler::new(pattern);
    let (ops, num_groups, num_marks) = comp.compile()?;
    let group_names = comp.group_names;
    let flags = ReFlags {
        ignore_case: flags_str.contains('i'),
        multiline: flags_str.contains('m'),
        dot_all: flags_str.contains('s'),
    };
    let chars: Vec<char> = text.chars().collect();
    if start_char > chars.len() {
        return None;
    }
    let max_marks = max_re_marks(&ops, num_marks);
    let mut scratch = ReScratch::new(num_groups, max_marks);
    let mut steps: usize = 0;
    let mut found_span: Option<(usize, usize)> = None;
    let max_start = if flags_str.contains('y') { start_char } else { chars.len() };
    for pos in start_char..=max_start {
        if steps >= REGEX_MAX_STEPS {
            return None;
        }
        if let Some(end_pos) = run_re_at(&ops, &chars, pos, num_marks, flags, &mut steps, &mut scratch) {
            found_span = Some((pos, end_pos));
            break;
        }
    }
    let (pos, end_pos) = found_span?;
    let mut groups = Vec::with_capacity(num_groups);
    for g in 0..num_groups {
        let cap = match (
            scratch.cur_starts.get(g).copied().flatten(),
            scratch.cur_ends.get(g).copied().flatten(),
        ) {
            (Some(s), Some(e)) if s <= e && e <= chars.len() => {
                chars.get(s..e).map(|sl| sl.iter().collect())
            }
            _ => None,
        };
        groups.push(cap);
    }
    Some((pos, end_pos, groups, group_names))
}

pub(crate) fn regex_find(
    pattern: &str,
    flags_str: &str,
    text: &str,
    start_char: usize,
) -> Option<ReFindMatch> {
    let (pos, end_pos, groups, _) = regex_find_detailed(pattern, flags_str, text, start_char)?;
    Some((pos, end_pos, groups))
}
