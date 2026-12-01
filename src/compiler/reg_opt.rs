//! Dominator-CFG + coarse EffectMask in-place scoped GVN pass over register bytecode.

use crate::reg_bytecode::{Inst, RegOp};
use std::collections::HashMap;

const EFF_GLOBALS: u8 = 1 << 0;
const EFF_UPVAL: u8 = 1 << 1;
const EFF_HEAP: u8 = 1 << 2;
const EFF_EXC: u8 = 1 << 3;
const EFF_DOM_ASYNC: u8 = 1 << 4;
const EFF_COERCE: u8 = 1 << 5;
const EFF_CONTROL: u8 = 1 << 6;
const EFF_CALL: u8 = 1 << 7;
const EFF_CALL_ALL: u8 = EFF_GLOBALS | EFF_UPVAL | EFF_HEAP | EFF_DOM_ASYNC | EFF_COERCE | EFF_CALL;

const F_GVN: u8 = 1 << 0;
const F_NODST: u8 = 1 << 1;
const F_REENT: u8 = 1 << 2;
const F_WIDE: u8 = 1 << 3;
const F_R0: u8 = 1 << 4;
const F_WR: u8 = F_WIDE | F_REENT;
const F_NR: u8 = F_NODST | F_REENT;

const MK_LEADER: u8 = 1 << 0;
const MK_CATCH: u8 = 1 << 1;
const MK_LOOP: u8 = 1 << 2;

#[derive(Clone, Copy)]
struct OpDesc { op: u8, read_mask: u8, write_mask: u8, flags: u8 }

const fn d(op: u8, read_mask: u8, write_mask: u8, flags: u8) -> OpDesc {
    OpDesc { op, read_mask, write_mask, flags }
}

const OP_TABLE: [OpDesc; 96] = [
    d(0, 0, 0, F_GVN), d(1, 0, 0, F_GVN), d(2, 0, 0, F_GVN), d(3, 0, 0, F_GVN),
    d(4, EFF_GLOBALS, 0, F_GVN), d(5, 0, EFF_GLOBALS, F_NODST), d(6, EFF_UPVAL, 0, F_GVN), d(7, 0, EFF_UPVAL, F_NODST),
    d(8, EFF_COERCE, EFF_CALL_ALL, F_REENT), d(9, EFF_COERCE, EFF_CALL_ALL, F_REENT), d(10, EFF_COERCE, EFF_CALL_ALL, F_REENT), d(11, EFF_COERCE, EFF_CALL_ALL, F_REENT),
    d(12, EFF_COERCE, EFF_CALL_ALL, F_REENT), d(13, EFF_COERCE, EFF_CALL_ALL, F_REENT), d(14, EFF_COERCE, EFF_CALL_ALL, F_REENT), d(15, EFF_COERCE, EFF_CALL_ALL, F_REENT),
    d(16, EFF_COERCE, EFF_CALL_ALL, F_REENT), d(17, EFF_COERCE, EFF_CALL_ALL, F_REENT), d(18, EFF_COERCE, EFF_CALL_ALL, F_REENT), d(19, EFF_COERCE, EFF_CALL_ALL, F_REENT),
    d(20, EFF_COERCE, EFF_CALL_ALL, F_REENT), d(21, EFF_COERCE, EFF_CALL_ALL, F_REENT), d(22, EFF_COERCE, EFF_CALL_ALL, F_REENT), d(23, EFF_COERCE, EFF_CALL_ALL, F_REENT),
    d(24, 0, 0, F_GVN), d(25, 0, 0, F_GVN), d(26, EFF_COERCE, EFF_CALL_ALL, F_REENT), d(27, EFF_COERCE, EFF_CALL_ALL, F_REENT),
    d(28, EFF_COERCE, EFF_CALL_ALL, F_REENT), d(29, EFF_COERCE, EFF_CALL_ALL, F_REENT), d(30, EFF_COERCE, EFF_CALL_ALL, F_REENT), d(31, 0, 0, F_GVN),
    d(32, EFF_COERCE, EFF_CALL_ALL, F_REENT), d(33, 0, 0, F_GVN), d(34, EFF_CONTROL, 0, F_NODST), d(35, EFF_CONTROL, 0, F_NODST),
    d(36, EFF_CONTROL, 0, F_NODST), d(37, EFF_CONTROL, 0, F_NODST), d(38, EFF_CONTROL, EFF_CONTROL, 0), d(39, 0, EFF_HEAP, 0),
    d(40, 0, EFF_HEAP, 0), d(41, EFF_HEAP, EFF_CALL_ALL, F_REENT), d(42, 0, EFF_CALL_ALL, F_NR), d(43, EFF_HEAP, EFF_CALL_ALL, F_REENT),
    d(44, EFF_HEAP, EFF_CALL_ALL, F_REENT), d(45, 0, EFF_CALL_ALL, F_NR), d(46, EFF_HEAP, EFF_CALL_ALL, F_REENT), d(47, EFF_UPVAL, EFF_HEAP, 0),
    d(48, EFF_UPVAL | EFF_GLOBALS, EFF_CALL_ALL, F_REENT), d(49, EFF_CALL_ALL, EFF_CALL_ALL, F_REENT), d(50, EFF_CALL_ALL, EFF_CALL_ALL, F_REENT), d(51, EFF_CALL_ALL, EFF_CALL_ALL, F_REENT),
    d(52, EFF_CONTROL, 0, F_NODST), d(53, EFF_EXC, EFF_EXC, F_NODST), d(54, EFF_EXC, EFF_EXC, F_NODST), d(55, EFF_EXC, EFF_EXC, F_NODST),
    d(56, EFF_EXC, EFF_EXC, 0), d(57, EFF_CALL_ALL, EFF_CALL_ALL, F_REENT), d(58, EFF_COERCE, EFF_CALL_ALL, F_REENT), d(59, EFF_HEAP | EFF_COERCE, EFF_HEAP, 0),
    d(60, EFF_HEAP, 0, 0), d(61, EFF_HEAP, EFF_CALL_ALL, F_REENT), d(62, EFF_CALL_ALL, EFF_CALL_ALL, F_REENT | F_R0), d(63, EFF_CALL_ALL, EFF_CALL_ALL, F_REENT),
    d(64, 0, EFF_GLOBALS, F_NODST), d(65, EFF_GLOBALS | EFF_COERCE, EFF_CALL_ALL, F_REENT), d(66, EFF_HEAP, EFF_CALL_ALL, F_WR), d(67, 0, EFF_CALL_ALL, F_WIDE | F_NR),
    d(68, EFF_HEAP, EFF_CALL_ALL, F_WR), d(69, EFF_CALL_ALL, EFF_CALL_ALL, F_WR), d(70, EFF_CALL_ALL, EFF_CALL_ALL, F_WR), d(71, 0, EFF_HEAP, 0),
    d(72, EFF_COERCE, EFF_HEAP, 0), d(73, EFF_HEAP, EFF_HEAP, 0), d(74, EFF_HEAP, EFF_GLOBALS | EFF_HEAP, 0), d(75, EFF_HEAP, EFF_GLOBALS | EFF_HEAP, 0),
    d(76, EFF_HEAP, EFF_CALL_ALL, F_REENT), d(77, EFF_HEAP, EFF_HEAP, F_NODST), d(78, EFF_HEAP, EFF_CALL_ALL, F_REENT), d(79, EFF_HEAP, EFF_CALL_ALL, F_REENT),
    d(80, EFF_HEAP, 0, 0), d(81, 0, 0, 0), d(82, EFF_HEAP, EFF_CALL_ALL, F_NR), d(83, EFF_HEAP, EFF_CALL_ALL, F_NR),
    d(84, EFF_CALL_ALL, EFF_CALL_ALL, F_REENT), d(85, EFF_CALL_ALL, EFF_CALL_ALL, F_WR), d(86, EFF_CALL_ALL, EFF_CALL_ALL, F_REENT), d(87, EFF_UPVAL, EFF_HEAP, F_WIDE | F_NODST),
    d(88, 0, EFF_UPVAL, F_NODST), d(89, EFF_CALL_ALL, EFF_CALL_ALL, F_REENT | F_R0), d(90, EFF_CALL_ALL, EFF_CALL_ALL, F_WR), d(91, EFF_DOM_ASYNC, EFF_CALL_ALL, F_REENT),
    d(92, 0, EFF_DOM_ASYNC | EFF_HEAP, F_NODST), d(93, EFF_HEAP, EFF_DOM_ASYNC | EFF_HEAP, F_NODST), d(94, EFF_DOM_ASYNC | EFF_COERCE, EFF_CALL_ALL, F_REENT), d(95, 0, EFF_HEAP | EFF_GLOBALS, F_NODST),
];

struct Block { start: usize, end: usize, last_pc: usize, preds: Vec<usize>, succs: Vec<usize>, flags: u8 }

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GvnKey { op: u8, a0: u32, a1: u64, a2: u64, epoch_sig: u64 }

#[repr(C, align(64))]
struct DfsFrame { block: usize, child_idx: usize, gvn_mark: usize, ver_mark: usize, prev_epochs: [u32; 8] }

fn rel_target(pc: usize, sbx: i32) -> Option<usize> {
    usize::try_from((pc as isize) + 1 + (sbx as isize)).ok()
}

fn op_step(inst: Inst) -> usize {
    match RegOp::from_u8(inst.op_u8()) {
        Some(op) if op.is_wide_op() => 2,
        _ => 1,
    }
}

fn set_mark(marks: &mut [u8], idx: usize, bits: u8) {
    if let Some(m) = marks.get_mut(idx) { *m |= bits; }
}

fn add_edge(from: usize, target_pc: usize, pc_to_block: &[usize], blocks: &mut [Block]) {
    let Some(&to) = pc_to_block.get(target_pc) else { return };
    if to == usize::MAX { return; }
    if let Some(fb) = blocks.get_mut(from) { if !fb.succs.contains(&to) { fb.succs.push(to); } }
    if let Some(tb) = blocks.get_mut(to) { if !tb.preds.contains(&from) { tb.preds.push(from); } }
}

fn collect_marks(ops: &[Inst]) -> Vec<u8> {
    let n = ops.len();
    let mut marks = vec![0u8; n];
    set_mark(&mut marks, 0, MK_LEADER);
    let mut pc = 0usize;
    while pc < n {
        let Some(&inst) = ops.get(pc) else { break };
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
                if let Some(tgt) = rel_target(pc, inst.sbx()) { set_mark(&mut marks, tgt, MK_LEADER | MK_CATCH); }
                set_mark(&mut marks, next_pc, MK_LEADER);
            }
            Some(RegOp::Return | RegOp::Throw) => set_mark(&mut marks, next_pc, MK_LEADER),
            _ => {}
        }
        pc = next_pc;
    }
    marks
}

fn build_cfg(ops: &[Inst]) -> Vec<Block> {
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
        if let Some(slot) = pc_to_block.get_mut(start) { *slot = blocks.len(); }
        blocks.push(Block {
            start, end: cur.min(n), last_pc, preds: Vec::new(), succs: Vec::new(),
            flags: marks.get(start).copied().unwrap_or(0),
        });
    }
    for bi in 0..blocks.len() {
        let (last_pc, end) = blocks.get(bi).map_or((0, 0), |b| (b.last_pc, b.end));
        let Some(&inst) = ops.get(last_pc) else { continue };
        match RegOp::from_u8(inst.op_u8()) {
            Some(RegOp::Jump) => if let Some(tgt) = rel_target(last_pc, inst.sbx()) { add_edge(bi, tgt, &pc_to_block, &mut blocks); },
            Some(RegOp::JumpIfFalse | RegOp::JumpIfTrue | RegOp::JumpIfNullish | RegOp::TryPush) => {
                add_edge(bi, end, &pc_to_block, &mut blocks);
                if let Some(tgt) = rel_target(last_pc, inst.sbx()) { add_edge(bi, tgt, &pc_to_block, &mut blocks); }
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

fn compute_rpo(blocks: &[Block]) -> (Vec<usize>, Vec<usize>) {
    let nb = blocks.len();
    let (mut visited, mut post, mut stack) = (vec![false; nb], Vec::with_capacity(nb), Vec::with_capacity(nb));
    if let Some(v) = visited.get_mut(0) { *v = true; stack.push((0usize, 0usize)); }
    while let Some((b, ci)) = stack.last_mut() {
        let (cur_b, idx) = (*b, *ci);
        if let Some(s) = blocks.get(cur_b).and_then(|blk| blk.succs.get(idx).copied()) {
            *ci = idx.saturating_add(1);
            if !visited.get(s).copied().unwrap_or(true) {
                if let Some(v) = visited.get_mut(s) { *v = true; }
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
        if let Some(slot) = rpo_num.get_mut(b) { *slot = pos; }
    }
    (post, rpo_num)
}

fn intersect(mut b1: usize, mut b2: usize, idom: &[usize], rpo_num: &[usize]) -> usize {
    while b1 != b2 {
        while rpo_num.get(b1).copied().unwrap_or(usize::MAX) > rpo_num.get(b2).copied().unwrap_or(usize::MAX) {
            b1 = idom.get(b1).copied().unwrap_or(0);
        }
        while rpo_num.get(b2).copied().unwrap_or(usize::MAX) > rpo_num.get(b1).copied().unwrap_or(usize::MAX) {
            b2 = idom.get(b2).copied().unwrap_or(0);
        }
    }
    b1
}

fn compute_idom(blocks: &[Block], rpo: &[usize], rpo_num: &[usize]) -> Vec<usize> {
    let nb = blocks.len();
    let mut idom = vec![usize::MAX; nb];
    if let Some(slot) = idom.get_mut(0) { *slot = 0; }
    for _ in 0..nb.saturating_add(8) {
        let mut changed = false;
        for &b in rpo.iter().skip(1) {
            let Some(blk) = blocks.get(b) else { continue };
            let mut new_idom = usize::MAX;
            for &p in &blk.preds {
                if idom.get(p).copied().unwrap_or(usize::MAX) != usize::MAX {
                    new_idom = if new_idom == usize::MAX { p } else { intersect(p, new_idom, &idom, rpo_num) };
                }
            }
            if new_idom != usize::MAX && idom.get(b).copied().unwrap_or(usize::MAX) != new_idom {
                if let Some(slot) = idom.get_mut(b) { *slot = new_idom; }
                changed = true;
            }
        }
        if !changed { break; }
    }
    idom
}

fn build_gvn_key(inst: Inst, desc: OpDesc, epochs: &[u32; 8], reg_ver: &[u64; 256]) -> Option<GvnKey> {
    match desc.op {
        0 | 1 => Some(GvnKey { op: desc.op, a0: inst.bx() as u32, a1: 0, a2: 0, epoch_sig: 0 }),
        2 => Some(GvnKey { op: desc.op, a0: inst.b() as u32, a1: 0, a2: 0, epoch_sig: 0 }),
        3 | 31 | 33 => Some(GvnKey { op: desc.op, a0: inst.b() as u32, a1: reg_ver.get(inst.b()).copied().unwrap_or(0), a2: 0, epoch_sig: 0 }),
        4 | 6 => {
            let mut h = 0x517C_C1B7_2722_0A95u64;
            for (i, &ep) in epochs.iter().enumerate() {
                if (desc.read_mask & (1u8 << i)) != 0 {
                    h = h.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ u64::from(ep) ^ ((i as u64) << 48);
                }
            }
            Some(GvnKey { op: desc.op, a0: inst.bx() as u32, a1: 0, a2: 0, epoch_sig: h })
        }
        24 | 25 => {
            let (b, c) = (inst.b(), inst.c());
            let (vb, vc) = (reg_ver.get(b).copied().unwrap_or(0), reg_ver.get(c).copied().unwrap_or(0));
            let ((r0, v0), (r1, v1)) = if (b, vb) <= (c, vc) { ((b, vb), (c, vc)) } else { ((c, vc), (b, vb)) };
            Some(GvnKey { op: desc.op, a0: ((r0 as u32) << 8) | (r1 as u32), a1: v0, a2: v1, epoch_sig: 0 })
        }
        _ => None,
    }
}

struct OptState<'a> {
    ops: &'a mut [Inst],
    has_closure: bool,
    epochs: [u32; 8],
    reg_ver: [u64; 256],
    next_ver: u64,
    gvn: HashMap<GvnKey, (u8, u64)>,
    gvn_undo: Vec<(GvnKey, Option<(u8, u64)>)>,
    ver_undo: Vec<(u8, u64)>,
}

impl OptState<'_> {
    fn bump_reg(&mut self, reg: usize) {
        if let Some(slot) = self.reg_ver.get_mut(reg) {
            self.ver_undo.push((reg as u8, *slot));
            self.next_ver = self.next_ver.wrapping_add(1);
            *slot = self.next_ver;
        }
    }

    fn bump_epochs(&mut self, mask: u8) {
        for (i, ep) in self.epochs.iter_mut().enumerate() {
            if (mask & (1u8 << i)) != 0 { *ep = ep.wrapping_add(1); }
        }
    }

    fn try_gvn_hit(&self, key: Option<GvnKey>, dst: usize) -> Option<u8> {
        let (prev_reg, saved_ver) = *self.gvn.get(&key?)?;
        let live = self.reg_ver.get(usize::from(prev_reg)).copied().unwrap_or(0);
        (live == saved_ver && usize::from(prev_reg) != dst).then_some(prev_reg)
    }

    fn optimize_block(&mut self, blk: &Block) {
        let mut pc = blk.start;
        while pc < blk.end {
            let Some(&inst) = self.ops.get(pc) else { break };
            let Some(&desc) = OP_TABLE.get(usize::from(inst.op_u8())) else { pc = pc.saturating_add(1); continue; };
            let is_wide = (desc.flags & F_WIDE) != 0;
            let dst = inst.a();
            let key = (!is_wide && (desc.flags & F_GVN) != 0)
                .then(|| build_gvn_key(inst, desc, &self.epochs, &self.reg_ver))
                .flatten();
            if let Some(prev_reg) = self.try_gvn_hit(key, dst) {
                if let Some(slot) = self.ops.get_mut(pc) { *slot = Inst::abc(RegOp::Move, dst as u8, prev_reg, 0); }
                self.bump_reg(dst);
                pc = pc.saturating_add(1);
                continue;
            }
            self.bump_epochs(desc.write_mask);
            if self.has_closure && (desc.flags & F_REENT) != 0 {
                for r in 0..256 { self.bump_reg(r); }
            } else {
                if (desc.flags & F_R0) != 0 { self.bump_reg(0); }
                if (desc.flags & F_NODST) == 0 { self.bump_reg(dst); }
            }
            if let Some(k) = key {
                let prev = self.gvn.insert(k, (dst as u8, self.reg_ver.get(dst).copied().unwrap_or(0)));
                self.gvn_undo.push((k, prev));
            }
            pc = pc.saturating_add(if is_wide { 2 } else { 1 });
        }
    }

    fn rollback(&mut self, gvn_mark: usize, ver_mark: usize, prev_epochs: [u32; 8]) {
        self.epochs = prev_epochs;
        while self.gvn_undo.len() > gvn_mark {
            if let Some((k, old)) = self.gvn_undo.pop() {
                if let Some(v) = old { self.gvn.insert(k, v); } else { self.gvn.remove(&k); }
            }
        }
        while self.ver_undo.len() > ver_mark {
            if let Some((reg, old_v)) = self.ver_undo.pop() {
                if let Some(slot) = self.reg_ver.get_mut(usize::from(reg)) { *slot = old_v; }
            }
        }
    }
}

/// Runs Dominator-CFG + coarse EffectMask in-place scoped GVN on register bytecode.
pub(crate) fn optimize_func_ops(ops: &mut [Inst]) {
    if ops.len() < 2 { return; }
    let blocks = build_cfg(ops);
    if blocks.is_empty() { return; }
    let (rpo, rpo_num) = compute_rpo(&blocks);
    let idom = compute_idom(&blocks, &rpo, &rpo_num);
    let mut dom_children = vec![Vec::new(); blocks.len()];
    for (b, &d) in idom.iter().enumerate() {
        if b != 0 { if let Some(ch) = dom_children.get_mut(d) { ch.push(b); } }
    }
    let (mut has_closure, mut scan_pc) = (false, 0usize);
    while scan_pc < ops.len() {
        let Some(&inst) = ops.get(scan_pc) else { break };
        if matches!(RegOp::from_u8(inst.op_u8()), Some(RegOp::MakeClosure | RegOp::MakeClass | RegOp::DefineClassMethod)) {
            has_closure = true;
            break;
        }
        scan_pc = scan_pc.saturating_add(op_step(inst));
    }
    let mut state = OptState {
        ops, has_closure, epochs: [0u32; 8], reg_ver: [1u64; 256], next_ver: 1,
        gvn: HashMap::new(), gvn_undo: Vec::new(), ver_undo: Vec::new(),
    };
    let mut dfs = vec![DfsFrame { block: 0, child_idx: usize::MAX, gvn_mark: 0, ver_mark: 0, prev_epochs: [0u32; 8] }];
    while let Some(frame) = dfs.last_mut() {
        if frame.child_idx == usize::MAX {
            frame.child_idx = 0;
            frame.gvn_mark = state.gvn_undo.len();
            frame.ver_mark = state.ver_undo.len();
            frame.prev_epochs = state.epochs;
            if let Some(blk) = blocks.get(frame.block) {
                if frame.block != 0 && (blk.preds.len() > 1 || (blk.flags & (MK_CATCH | MK_LOOP)) != 0) {
                    state.bump_epochs(0xFF);
                    for r in 0..256 { state.bump_reg(r); }
                }
                state.optimize_block(blk);
            }
        }
        let ci = frame.child_idx;
        if let Some(child) = dom_children.get(frame.block).and_then(|v| v.get(ci).copied()) {
            frame.child_idx = ci.saturating_add(1);
            dfs.push(DfsFrame { block: child, child_idx: usize::MAX, gvn_mark: 0, ver_mark: 0, prev_epochs: [0u32; 8] });
        } else {
            let (gm, vm, pe) = (frame.gvn_mark, frame.ver_mark, frame.prev_epochs);
            state.rollback(gm, vm, pe);
            dfs.pop();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn op_table_indices_match_discriminants() {
        for (idx, entry) in OP_TABLE.iter().enumerate() { assert_eq!(usize::from(entry.op), idx); }
    }
}
