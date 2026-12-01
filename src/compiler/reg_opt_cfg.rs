//! Control-flow graph, Cooper-Harvey-Kennedy dominator tree, and TryRange sidetable builder.

use crate::reg_bytecode::{Inst, RegOp};

pub(crate) const MK_LEADER: u8 = 1 << 0;
pub(crate) const MK_CATCH: u8 = 1 << 1;
pub(crate) const MK_LOOP: u8 = 1 << 2;

pub(crate) struct Block {
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) last_pc: usize,
    pub(crate) preds: Vec<usize>,
    pub(crate) succs: Vec<usize>,
    pub(crate) flags: u8,
}

#[repr(C)]
struct TryNode {
    push_pc: u32,
    handler_pc: u32,
    parent: u32,
    _pad: u32,
}

pub(crate) fn rel_target(pc: usize, sbx: i32) -> Option<usize> {
    usize::try_from((pc as isize) + 1 + (sbx as isize)).ok()
}

fn op_step(inst: Inst) -> usize {
    match RegOp::from_u8(inst.op_u8()) {
        Some(op) if op.is_wide_op() => 2,
        _ => 1,
    }
}

fn set_mark(marks: &mut [u8], idx: usize, bits: u8) {
    if let Some(m) = marks.get_mut(idx) {
        *m |= bits;
    }
}

fn add_edge(from: usize, target_pc: usize, pc_to_block: &[usize], blocks: &mut [Block]) {
    let Some(&to) = pc_to_block.get(target_pc) else { return };
    if to == usize::MAX {
        return;
    }
    if let Some(fb) = blocks.get_mut(from) {
        if !fb.succs.contains(&to) {
            fb.succs.push(to);
        }
    }
    if let Some(tb) = blocks.get_mut(to) {
        if !tb.preds.contains(&from) {
            tb.preds.push(from);
        }
    }
}

fn collect_marks(ops: &[Inst]) -> Vec<u8> {
    let mut marks = vec![0u8; ops.len()];
    set_mark(&mut marks, 0, MK_LEADER);
    let mut pc = 0usize;
    while let Some(&inst) = ops.get(pc) {
        let next_pc = pc.saturating_add(op_step(inst));
        match RegOp::from_u8(inst.op_u8()) {
            Some(RegOp::Jump | RegOp::JumpIfFalse | RegOp::JumpIfTrue | RegOp::JumpIfNullish) => {
                if let Some(tgt) = rel_target(pc, inst.sbx()) {
                    set_mark(&mut marks, tgt, MK_LEADER | if tgt <= pc { MK_LOOP } else { 0 });
                }
                set_mark(&mut marks, next_pc, MK_LEADER);
            }
            Some(RegOp::ForLoopRange) => {
                set_mark(&mut marks, pc.saturating_sub(inst.c()), MK_LEADER | MK_LOOP);
                set_mark(&mut marks, next_pc, MK_LEADER);
            }
            Some(RegOp::TryPush) => {
                if let Some(tgt) = rel_target(pc, inst.sbx()) {
                    set_mark(&mut marks, tgt, MK_LEADER | MK_CATCH);
                }
                set_mark(&mut marks, next_pc, MK_LEADER);
            }
            Some(RegOp::Return | RegOp::Throw) => set_mark(&mut marks, next_pc, MK_LEADER),
            _ => {}
        }
        pc = next_pc;
    }
    marks
}

pub(crate) fn build_cfg(ops: &[Inst]) -> Vec<Block> {
    let n = ops.len();
    let marks = collect_marks(ops);
    let (mut pc_to_block, mut blocks, mut cur) = (vec![usize::MAX; n], Vec::new(), 0usize);
    while cur < n {
        let (start, mut last_pc) = (cur, cur);
        cur = cur.saturating_add(ops.get(cur).copied().map_or(1, op_step));
        while cur < n && (marks.get(cur).copied().unwrap_or(0) & MK_LEADER) == 0 {
            last_pc = cur;
            cur = cur.saturating_add(ops.get(cur).copied().map_or(1, op_step));
        }
        if let Some(slot) = pc_to_block.get_mut(start) {
            *slot = blocks.len();
        }
        blocks.push(Block {
            start,
            end: cur.min(n),
            last_pc,
            preds: Vec::new(),
            succs: Vec::new(),
            flags: marks.get(start).copied().unwrap_or(0),
        });
    }
    for bi in 0..blocks.len() {
        let (last_pc, end) = blocks.get(bi).map_or((0, 0), |b| (b.last_pc, b.end));
        let Some(&inst) = ops.get(last_pc) else { continue };
        match RegOp::from_u8(inst.op_u8()) {
            Some(RegOp::Jump) => {
                if let Some(tgt) = rel_target(last_pc, inst.sbx()) {
                    add_edge(bi, tgt, &pc_to_block, &mut blocks);
                }
            }
            Some(RegOp::JumpIfFalse | RegOp::JumpIfTrue | RegOp::JumpIfNullish | RegOp::TryPush) => {
                add_edge(bi, end, &pc_to_block, &mut blocks);
                if let Some(tgt) = rel_target(last_pc, inst.sbx()) {
                    add_edge(bi, tgt, &pc_to_block, &mut blocks);
                }
            }
            Some(RegOp::ForLoopRange) => {
                add_edge(bi, end, &pc_to_block, &mut blocks);
                add_edge(bi, last_pc.saturating_sub(inst.c()), &pc_to_block, &mut blocks);
            }
            Some(RegOp::Return | RegOp::Throw) => {}
            _ => add_edge(bi, end, &pc_to_block, &mut blocks),
        }
    }
    blocks
}

pub(crate) fn compute_rpo(blocks: &[Block]) -> (Vec<usize>, Vec<usize>) {
    let nb = blocks.len();
    let (mut visited, mut post, mut stack) =
        (vec![false; nb], Vec::with_capacity(nb), Vec::with_capacity(nb));
    if let Some(v) = visited.get_mut(0) {
        *v = true;
        stack.push((0usize, 0usize));
    }
    while let Some((b, ci)) = stack.last_mut() {
        let (cur_b, idx) = (*b, *ci);
        if let Some(s) = blocks.get(cur_b).and_then(|blk| blk.succs.get(idx).copied()) {
            *ci = idx.saturating_add(1);
            if !visited.get(s).copied().unwrap_or(true) {
                if let Some(v) = visited.get_mut(s) {
                    *v = true;
                }
                stack.push((s, 0));
            }
        } else {
            post.push(cur_b);
            stack.pop();
        }
    }
    post.reverse();
    let mut rpo_num = vec![usize::MAX; nb];
    for (pos, &b) in post.iter().enumerate() {
        if let Some(slot) = rpo_num.get_mut(b) {
            *slot = pos;
        }
    }
    (post, rpo_num)
}

fn intersect(mut b1: usize, mut b2: usize, idom: &[usize], rpo_num: &[usize]) -> usize {
    while b1 != b2 {
        while rpo_num.get(b1).copied().unwrap_or(usize::MAX)
            > rpo_num.get(b2).copied().unwrap_or(usize::MAX)
        {
            b1 = idom.get(b1).copied().unwrap_or(0);
        }
        while rpo_num.get(b2).copied().unwrap_or(usize::MAX)
            > rpo_num.get(b1).copied().unwrap_or(usize::MAX)
        {
            b2 = idom.get(b2).copied().unwrap_or(0);
        }
    }
    b1
}

pub(crate) fn compute_idom(blocks: &[Block], rpo: &[usize], rpo_num: &[usize]) -> Vec<usize> {
    let nb = blocks.len();
    let mut idom = vec![usize::MAX; nb];
    if let Some(slot) = idom.get_mut(0) {
        *slot = 0;
    }
    for _ in 0..nb.saturating_add(8) {
        let mut changed = false;
        for &b in rpo.iter().skip(1) {
            let Some(blk) = blocks.get(b) else { continue };
            let mut new_idom = usize::MAX;
            for &p in &blk.preds {
                if idom.get(p).copied().unwrap_or(usize::MAX) != usize::MAX {
                    new_idom = if new_idom == usize::MAX {
                        p
                    } else {
                        intersect(p, new_idom, &idom, rpo_num)
                    };
                }
            }
            if new_idom != usize::MAX && idom.get(b).copied().unwrap_or(usize::MAX) != new_idom {
                if let Some(slot) = idom.get_mut(b) {
                    *slot = new_idom;
                }
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    idom
}

/// Computes sorted `(start_pc, end_pc, handler_pc)` exception ranges statically from `TryPush`/`TryPop` pairs.
pub fn build_try_sidetable(ops: &[Inst]) -> Vec<(usize, usize, usize)> {
    if ops.is_empty() || !ops.iter().any(|i| i.op_u8() == RegOp::TryPush as u8) {
        return Vec::new();
    }
    let mut in_node = vec![u32::MAX; ops.len()];
    let mut nodes: Vec<TryNode> = Vec::new();
    let mut work: Vec<usize> = vec![0];
    in_node[0] = 0;
    while let Some(pc) = work.pop() {
        let Some(&inst) = ops.get(pc) else { continue };
        let cur = in_node[pc];
        let next_pc = pc.saturating_add(op_step(inst));
        match RegOp::from_u8(inst.op_u8()) {
            Some(RegOp::TryPush) => {
                if let Some(h) = rel_target(pc, inst.sbx()) {
                    push_try_edge(h, cur, &mut in_node, &mut work);
                    nodes.push(TryNode { push_pc: pc as u32, handler_pc: h as u32, parent: cur, _pad: 0 });
                    push_try_edge(next_pc, nodes.len() as u32, &mut in_node, &mut work);
                }
            }
            Some(RegOp::TryPop) => {
                let popped = nodes.get(cur.wrapping_sub(1) as usize).map_or(0, |n| n.parent);
                push_try_edge(next_pc, popped, &mut in_node, &mut work);
            }
            Some(RegOp::Jump) => {
                if let Some(t) = rel_target(pc, inst.sbx()) {
                    push_try_edge(t, cur, &mut in_node, &mut work);
                }
            }
            Some(RegOp::JumpIfFalse | RegOp::JumpIfTrue | RegOp::JumpIfNullish) => {
                push_try_edge(next_pc, cur, &mut in_node, &mut work);
                if let Some(t) = rel_target(pc, inst.sbx()) {
                    push_try_edge(t, cur, &mut in_node, &mut work);
                }
            }
            Some(RegOp::ForLoopRange) => {
                push_try_edge(next_pc, cur, &mut in_node, &mut work);
                push_try_edge(pc.saturating_sub(inst.c()), cur, &mut in_node, &mut work);
            }
            Some(RegOp::Return | RegOp::Throw) => {}
            _ => push_try_edge(next_pc, cur, &mut in_node, &mut work),
        }
    }
    extract_try_ranges(ops, &in_node, &nodes)
}

fn push_try_edge(tgt: usize, node: u32, in_node: &mut [u32], work: &mut Vec<usize>) {
    if let Some(slot) = in_node.get_mut(tgt) {
        if *slot == u32::MAX {
            *slot = node;
            work.push(tgt);
        }
    }
}

fn extract_try_ranges(ops: &[Inst], in_node: &[u32], nodes: &[TryNode]) -> Vec<(usize, usize, usize)> {
    let mut open: Vec<(usize, usize, usize, usize)> = Vec::new();
    let mut out: Vec<(usize, usize, usize)> = Vec::new();
    let mut pc = 0usize;
    while let Some(&inst) = ops.get(pc) {
        let step = op_step(inst);
        let next_pc = pc.saturating_add(step).min(ops.len());
        let mut cur = in_node.get(pc).copied().unwrap_or(u32::MAX);
        if cur != u32::MAX && inst.op_u8() == RegOp::TryPop as u8 && cur != 0 {
            cur = nodes.get(cur.wrapping_sub(1) as usize).map_or(0, |n| n.parent);
        }
        while cur != 0 && cur != u32::MAX {
            let Some(nd) = nodes.get(cur.wrapping_sub(1) as usize) else { break };
            let (push_pc, handler_pc) = (nd.push_pc as usize, nd.handler_pc as usize);
            if let Some(r) = open.iter_mut().find(|r| r.0 == push_pc && r.3 == handler_pc && r.2 == pc) {
                r.2 = next_pc;
            } else {
                open.push((push_pc, pc, next_pc, handler_pc));
            }
            cur = nd.parent;
        }
        let mut i = 0usize;
        while i < open.len() {
            if open[i].2 != next_pc {
                let (_, s, e, h) = open.swap_remove(i);
                out.push((s, e, h));
            } else {
                i = i.saturating_add(1);
            }
        }
        pc = next_pc;
    }
    for (_, s, e, h) in open {
        out.push((s, e, h));
    }
    out.sort_unstable();
    out
}
