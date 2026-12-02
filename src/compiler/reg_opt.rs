//! Dominator-CFG + guarded alias-slice GVN, direct operand copy-forwarding,
//! constant folding, fine-grained capture tracking, and TryRange sidetable re-export.

use super::reg_opt_cfg::{build_cfg, compute_idom, compute_rpo, Block, MK_CATCH, MK_LOOP};
pub use super::reg_opt_cfg::build_try_sidetable;
use crate::nanbox::JsWord;
use crate::reg_bytecode::{Inst, OpMeta, RegOp, OP_HAS_DST, OP_IS_GVN, OP_IS_WIDE, OP_MAY_REENTER, OP_R0};
use std::collections::HashMap;

const F_RB: u8 = 1 << 0;
const F_RC: u8 = 1 << 1;
const F_RBC: u8 = F_RB | F_RC;

const fn op_reg_reads(op: u8) -> u8 {
    match op {
        8..=29 | 44..=46 | 59 | 61 | 72 | 74..=76 | 79 | 84 | 86 => F_RBC,
        3 | 30..=33 | 41..=43 | 57 | 58 | 60 | 65 | 73 | 77 | 78 | 82 | 83 | 89 | 94 | 95 | 96 => {
            F_RB
        }
        _ => 0,
    }
}

fn op_is_reent(op: u8, meta: OpMeta) -> bool {
    (meta.flags & OP_MAY_REENTER) != 0 || matches!(op, 41..=46 | 66..=68)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ConstFact {
    Int(i16),
    Bool(bool),
    Null,
    Undef,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct GvnKey {
    op: u8,
    a0: u32,
    a1: u64,
    a2: u64,
    epoch_sig: u64,
}

#[repr(C, align(64))]
struct DfsFrame {
    block: usize,
    child_idx: usize,
    gvn_mark: usize,
    ver_mark: usize,
    alias_mark: usize,
    fact_mark: usize,
    key_mark: usize,
    prev_epochs: [u32; 8],
}

fn is_comm_binop(op: u8) -> bool {
    matches!(op, 8 | 9 | 10 | 12 | 16 | 17 | 18 | 22 | 23 | 24 | 25)
}

fn build_gvn_key(
    inst: Inst,
    meta: OpMeta,
    epochs: &[u32; 8],
    reg_ver: &[u64; 256],
    facts: &[Option<ConstFact>; 256],
    pure_prim: bool,
) -> Option<GvnKey> {
    match meta.op {
        0 | 1 => Some(GvnKey { op: meta.op, a0: inst.bx() as u32, a1: 0, a2: 0, epoch_sig: 0 }),
        3 | 31 | 33 => Some(GvnKey {
            op: meta.op,
            a0: inst.b() as u32,
            a1: reg_ver.get(inst.b()).copied().unwrap_or(0),
            a2: 0,
            epoch_sig: 0,
        }),
        4 | 6 => {
            let mut h = 0x517C_C1B7_2722_0A95u64;
            for (i, &ep) in epochs.iter().enumerate() {
                if (meta.read_mask & (1u8 << i)) != 0 {
                    h = h.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ u64::from(ep) ^ ((i as u64) << 48);
                }
            }
            Some(GvnKey { op: meta.op, a0: inst.bx() as u32, a1: 0, a2: 0, epoch_sig: h })
        }
        24 | 25 => Some(pair_gvn_key(meta.op, inst.b(), inst.c(), reg_ver, facts, true)),
        8..=23 | 26..=29 if pure_prim => {
            Some(pair_gvn_key(meta.op, inst.b(), inst.c(), reg_ver, facts, is_comm_binop(meta.op)))
        }
        _ => None,
    }
}

fn operand_key(r: usize, reg_ver: &[u64; 256], facts: &[Option<ConstFact>; 256]) -> (u32, u64) {
    match facts.get(r).copied().flatten() {
        Some(ConstFact::Int(v)) => (256, u64::from(v as u16)),
        Some(ConstFact::Bool(b)) => (257, u64::from(b)),
        Some(ConstFact::Null) => (258, 0),
        Some(ConstFact::Undef) => (259, 0),
        None => (r as u32, reg_ver.get(r).copied().unwrap_or(0)),
    }
}

fn pair_gvn_key(
    op: u8,
    b: usize,
    c: usize,
    reg_ver: &[u64; 256],
    facts: &[Option<ConstFact>; 256],
    comm: bool,
) -> GvnKey {
    let kb = operand_key(b, reg_ver, facts);
    let kc = operand_key(c, reg_ver, facts);
    let ((r0, v0), (r1, v1)) = if comm && kb > kc { (kc, kb) } else { (kb, kc) };
    GvnKey { op, a0: (r0 << 16) | r1, a1: v0, a2: v1, epoch_sig: 0 }
}

fn word_to_fact(w: JsWord) -> Option<ConstFact> {
    if w == JsWord::UNDEFINED { return Some(ConstFact::Undef); }
    if w == JsWord::NULL { return Some(ConstFact::Null); }
    if w == JsWord::TRUE { return Some(ConstFact::Bool(true)); }
    if w == JsWord::FALSE { return Some(ConstFact::Bool(false)); }
    w.as_int().and_then(|v| i16::try_from(v).ok()).map(ConstFact::Int)
}

fn const_truthy(f: ConstFact) -> bool {
    match f {
        ConstFact::Int(v) => v != 0,
        ConstFact::Bool(b) => b,
        ConstFact::Null | ConstFact::Undef => false,
    }
}

fn const_loose_eq(a: ConstFact, b: ConstFact) -> bool {
    match (a, b) {
        (ConstFact::Null | ConstFact::Undef, ConstFact::Null | ConstFact::Undef) => true,
        (ConstFact::Null | ConstFact::Undef, _) | (_, ConstFact::Null | ConstFact::Undef) => false,
        (ConstFact::Int(x), ConstFact::Int(y)) => x == y,
        (ConstFact::Int(x), ConstFact::Bool(y)) | (ConstFact::Bool(y), ConstFact::Int(x)) => x == i16::from(y),
        (ConstFact::Bool(x), ConstFact::Bool(y)) => x == y,
    }
}

fn fold_int_binop(op: u8, dst: u8, l: i16, r: i16) -> Option<(Inst, ConstFact)> {
    let (li, ri) = (i32::from(l), i32::from(r));
    let sh = (ri as u32) & 31;
    let iv = match op {
        8..=10 => li.checked_add(ri),
        11 => li.checked_sub(ri),
        12 if !((l == 0 && r < 0) || (r == 0 && l < 0)) => li.checked_mul(ri),
        16 => Some(li & ri),
        17 => Some(li | ri),
        18 => Some(li ^ ri),
        19 => Some(li.wrapping_shl(sh)),
        20 => Some(li.wrapping_shr(sh)),
        21 => i32::try_from((li as u32).wrapping_shr(sh)).ok(),
        26..=29 => {
            let res = match op { 26 => l < r, 27 => l <= r, 28 => l > r, _ => l >= r };
            return Some((Inst::abc(RegOp::LoadSpec, dst, if res { 3 } else { 2 }, 0), ConstFact::Bool(res)));
        }
        _ => None,
    };
    iv.and_then(|v| i16::try_from(v).ok())
        .map(|s| (Inst::asbx(RegOp::LoadInt, dst, s), ConstFact::Int(s)))
}

fn fold_const_op(op: u8, dst: u8, fb: Option<ConstFact>, fc: Option<ConstFact>) -> Option<(Inst, ConstFact)> {
    match (op, fb, fc) {
        (8..=21 | 26..=29, Some(ConstFact::Int(l)), Some(ConstFact::Int(r))) => fold_int_binop(op, dst, l, r),
        (22 | 23, Some(a), Some(b)) => {
            let eq = const_loose_eq(a, b);
            let res = if op == 22 { eq } else { !eq };
            Some((Inst::abc(RegOp::LoadSpec, dst, if res { 3 } else { 2 }, 0), ConstFact::Bool(res)))
        }
        (24 | 25, Some(a), Some(b)) => {
            let res = if op == 24 { a == b } else { a != b };
            Some((Inst::abc(RegOp::LoadSpec, dst, if res { 3 } else { 2 }, 0), ConstFact::Bool(res)))
        }
        (30, Some(ConstFact::Int(v)), _) if v != 0 && v != i16::MIN => {
            Some((Inst::asbx(RegOp::LoadInt, dst, -v), ConstFact::Int(-v)))
        }
        (31, Some(a), _) => {
            let res = !const_truthy(a);
            Some((Inst::abc(RegOp::LoadSpec, dst, if res { 3 } else { 2 }, 0), ConstFact::Bool(res)))
        }
        (32, Some(ConstFact::Int(v)), _) => Some((Inst::asbx(RegOp::LoadInt, dst, !v), ConstFact::Int(!v))),
        _ => None,
    }
}

fn is_pure_prim_op(op: u8, fb: Option<ConstFact>, fc: Option<ConstFact>) -> bool {
    match (op, fb, fc) {
        (8..=21 | 26..=29, Some(ConstFact::Int(_)), Some(ConstFact::Int(_))) => true,
        (22 | 23, Some(_), Some(_)) | (30 | 32, Some(ConstFact::Int(_)), _) => true,
        _ => false,
    }
}

struct OptState<'a> {
    ops: &'a mut [Inst],
    consts: &'a [JsWord],
    captured_regs: [u64; 4],
    epochs: [u32; 8],
    reg_ver: [u64; 256],
    copy_alias: [Option<(u8, u64)>; 256],
    const_facts: [Option<ConstFact>; 256],
    last_gvn_key: [Option<GvnKey>; 256],
    next_ver: u64,
    gvn: HashMap<GvnKey, (u8, u64)>,
    gvn_undo: Vec<(GvnKey, Option<(u8, u64)>)>,
    ver_undo: Vec<(u8, u64)>,
    alias_undo: Vec<(u8, Option<(u8, u64)>)>,
    fact_undo: Vec<(u8, Option<ConstFact>)>,
    key_undo: Vec<(u8, Option<GvnKey>)>,
}

fn set_reg_slot<T: Copy + PartialEq>(arr: &mut [T; 256], undo: &mut Vec<(u8, T)>, reg: usize, val: T) {
    if let Some(slot) = arr.get_mut(reg) {
        if *slot != val {
            undo.push((reg as u8, *slot));
            *slot = val;
        }
    }
}

impl OptState<'_> {
    fn set_alias(&mut self, reg: usize, val: Option<(u8, u64)>) {
        set_reg_slot(&mut self.copy_alias, &mut self.alias_undo, reg, val);
    }

    fn set_fact(&mut self, reg: usize, val: Option<ConstFact>) {
        set_reg_slot(&mut self.const_facts, &mut self.fact_undo, reg, val);
    }

    fn set_gvn_key(&mut self, reg: usize, val: Option<GvnKey>) {
        set_reg_slot(&mut self.last_gvn_key, &mut self.key_undo, reg, val);
    }

    fn bind_gvn(&mut self, k: GvnKey, reg: usize) {
        let ver = self.reg_ver.get(reg).copied().unwrap_or(0);
        let prev = self.gvn.insert(k, (reg as u8, ver));
        self.gvn_undo.push((k, prev));
        self.set_gvn_key(reg, Some(k));
    }

    fn retarget_move_gvn(&mut self, dst: usize, src: usize) {
        let Some(k) = self.last_gvn_key.get(src).copied().flatten() else { return };
        let Some(&(cur_r, cur_v)) = self.gvn.get(&k) else { return };
        let valid = self.reg_ver.get(usize::from(cur_r)).copied().unwrap_or(0) == cur_v;
        if !valid || (usize::from(cur_r) == src && dst < src) {
            self.bind_gvn(k, dst);
        }
    }

    fn bump_reg(&mut self, reg: usize) {
        self.set_alias(reg, None);
        self.set_fact(reg, None);
        self.set_gvn_key(reg, None);
        if let Some(slot) = self.reg_ver.get_mut(reg) {
            self.ver_undo.push((reg as u8, *slot));
            self.next_ver = self.next_ver.wrapping_add(1);
            *slot = self.next_ver;
        }
    }

    fn bump_epochs(&mut self, mask: u8) {
        for (i, ep) in self.epochs.iter_mut().enumerate() {
            if (mask & (1u8 << i)) != 0 {
                *ep = ep.wrapping_add(1);
            }
        }
    }

    fn resolve_alias(&self, mut r: u8) -> u8 {
        for _ in 0..8 {
            let Some((src, src_ver)) = self.copy_alias.get(usize::from(r)).copied().flatten() else { break };
            if self.reg_ver.get(usize::from(src)).copied().unwrap_or(0) != src_ver {
                break;
            }
            r = src;
        }
        r
    }

    fn try_gvn_hit(&self, key: Option<GvnKey>, dst: usize) -> Option<u8> {
        let (prev_reg, saved_ver) = *self.gvn.get(&key?)?;
        if self.reg_ver.get(usize::from(prev_reg)).copied().unwrap_or(0) != saved_ver {
            return None;
        }
        let eff = self.resolve_alias(prev_reg);
        (usize::from(eff) != dst).then_some(eff)
    }

    fn forward_operands(&mut self, pc: usize, inst: Inst, read_flags: u8) -> Inst {
        let old_b = inst.b() as u8;
        let old_c = inst.c() as u8;
        let new_b = if (read_flags & F_RB) != 0 { self.resolve_alias(old_b) } else { old_b };
        let new_c = if (read_flags & F_RC) != 0 { self.resolve_alias(old_c) } else { old_c };
        if new_b == old_b && new_c == old_c {
            return inst;
        }
        let next = Inst((inst.0 & 0xFFFF_0000) | (u32::from(new_b) << 8) | u32::from(new_c));
        if let Some(slot) = self.ops.get_mut(pc) {
            *slot = next;
        }
        next
    }

    fn inst_fact(&self, inst: Inst) -> Option<ConstFact> {
        match RegOp::from_u8(inst.op_u8()) {
            Some(RegOp::LoadInt) => Some(ConstFact::Int(inst.sbx() as i16)),
            Some(RegOp::LoadSpec) => match inst.b() {
                0 => Some(ConstFact::Undef),
                1 => Some(ConstFact::Null),
                2 => Some(ConstFact::Bool(false)),
                3 => Some(ConstFact::Bool(true)),
                _ => None,
            },
            Some(RegOp::LoadConst) => self.consts.get(inst.bx()).copied().and_then(word_to_fact),
            Some(RegOp::Move) => self.const_facts.get(inst.b()).copied().flatten(),
            _ => None,
        }
    }

    fn bump_captured(&mut self) {
        let regs = self.captured_regs;
        for (wi, &word_init) in regs.iter().enumerate() {
            let mut w = word_init;
            while w != 0 {
                let bit = w.trailing_zeros() as usize;
                self.bump_reg((wi << 6) | bit);
                w &= w - 1;
            }
        }
    }

    fn optimize_block(&mut self, blk: &Block) {
        let mut pc = blk.start;
        while pc < blk.end {
            let Some(&raw_inst) = self.ops.get(pc) else { break };
            let Some(raw_meta) = RegOp::meta_u8(raw_inst.op_u8()) else {
                pc = pc.saturating_add(1);
                continue;
            };
            let is_wide = (raw_meta.flags & OP_IS_WIDE) != 0;
            let mut inst = if is_wide { raw_inst } else { self.forward_operands(pc, raw_inst, op_reg_reads(raw_meta.op)) };
            let mut meta = raw_meta;
            let dst = inst.a();
            let fb = self.const_facts.get(inst.b()).copied().flatten();
            let fc = self.const_facts.get(inst.c()).copied().flatten();
            let pure_prim = !is_wide && is_pure_prim_op(meta.op, fb, fc);
            let mut folded_fact = None;
            if !is_wide {
                if let Some((folded, fval)) = fold_const_op(meta.op, dst as u8, fb, fc) {
                    inst = folded;
                    if let Some(slot) = self.ops.get_mut(pc) { *slot = folded; }
                    if let Some(nm) = RegOp::meta_u8(folded.op_u8()) { meta = nm; }
                    folded_fact = Some(fval);
                }
            }
            let key = (!is_wide && ((meta.flags & OP_IS_GVN) != 0 || pure_prim))
                .then(|| build_gvn_key(inst, meta, &self.epochs, &self.reg_ver, &self.const_facts, pure_prim))
                .flatten();
            if let Some(prev_reg) = self.try_gvn_hit(key, dst) {
                let src_ver = self.reg_ver.get(usize::from(prev_reg)).copied().unwrap_or(0);
                let src_fact = self.const_facts.get(usize::from(prev_reg)).copied().flatten();
                if let Some(slot) = self.ops.get_mut(pc) {
                    *slot = Inst::abc(RegOp::Move, dst as u8, prev_reg, 0);
                }
                self.bump_reg(dst);
                self.set_alias(dst, Some((prev_reg, src_ver)));
                self.set_fact(dst, src_fact);
                self.retarget_move_gvn(dst, usize::from(prev_reg));
                pc = pc.saturating_add(1);
                continue;
            }
            let eff_write = if pure_prim { 0 } else { meta.write_mask };
            let eff_reent = !pure_prim && op_is_reent(meta.op, meta);
            self.bump_epochs(eff_write);
            let mv_src = (meta.op == RegOp::Move as u8).then(|| inst.b());
            let mv_info = mv_src.map(|s| (s, self.reg_ver.get(s).copied().unwrap_or(0), self.const_facts.get(s).copied().flatten()));
            if eff_reent { self.bump_captured(); }
            if (meta.flags & OP_R0) != 0 { self.bump_reg(0); }
            let has_dst = (meta.flags & OP_HAS_DST) != 0;
            if has_dst && mv_src != Some(dst) { self.bump_reg(dst); }
            if has_dst {
                let fact = folded_fact.or_else(|| self.inst_fact(inst));
                self.set_fact(dst, fact);
                if let Some((s, sv, sf)) = mv_info {
                    if s != dst {
                        self.set_alias(dst, Some((s as u8, sv)));
                        self.set_fact(dst, sf);
                        self.retarget_move_gvn(dst, s);
                    }
                }
            }
            if let Some(k) = key {
                if mv_src.is_none() || self.last_gvn_key.get(dst).copied().flatten().is_none() {
                    self.bind_gvn(k, dst);
                }
            }
            pc = pc.saturating_add(if is_wide { 2 } else { 1 });
        }
    }

    fn rollback(&mut self, frame: &DfsFrame) {
        self.epochs = frame.prev_epochs;
        while self.gvn_undo.len() > frame.gvn_mark {
            if let Some((k, old)) = self.gvn_undo.pop() {
                if let Some(v) = old { self.gvn.insert(k, v); } else { self.gvn.remove(&k); }
            }
        }
        while self.ver_undo.len() > frame.ver_mark {
            if let Some((r, old_v)) = self.ver_undo.pop() {
                if let Some(slot) = self.reg_ver.get_mut(usize::from(r)) { *slot = old_v; }
            }
        }
        while self.alias_undo.len() > frame.alias_mark {
            if let Some((r, old_a)) = self.alias_undo.pop() {
                if let Some(slot) = self.copy_alias.get_mut(usize::from(r)) { *slot = old_a; }
            }
        }
        while self.fact_undo.len() > frame.fact_mark {
            if let Some((r, old_f)) = self.fact_undo.pop() {
                if let Some(slot) = self.const_facts.get_mut(usize::from(r)) { *slot = old_f; }
            }
        }
        while self.key_undo.len() > frame.key_mark {
            if let Some((r, old_k)) = self.key_undo.pop() {
                if let Some(slot) = self.last_gvn_key.get_mut(usize::from(r)) { *slot = old_k; }
            }
        }
    }
}

fn has_loop_op(ops: &[Inst]) -> bool {
    let mut pc = 0usize;
    while let Some(&inst) = ops.get(pc) {
        let op = RegOp::from_u8(inst.op_u8());
        let step = if op.is_some_and(RegOp::is_wide_op) { 2 } else { 1 };
        match op {
            Some(RegOp::ForLoopRange) => return true,
            Some(RegOp::Jump | RegOp::JumpIfFalse | RegOp::JumpIfTrue | RegOp::JumpIfNullish)
                if inst.sbx() < 0 =>
            {
                return true;
            }
            _ => {}
        }
        pc = pc.saturating_add(step);
    }
    false
}

/// Runs Dominator-CFG + guarded alias-slice GVN, copy-forwarding, constant folding, and fine-grained capture tracking.
pub(crate) fn optimize_func_ops_ctx(ops: &mut [Inst], consts: &[JsWord], captured_regs: [u64; 4]) {
    if ops.len() < 6 { return; }
    if !has_loop_op(ops) && ops.len() > 256 { return; }
    let blocks = build_cfg(ops);
    if blocks.is_empty() { return; }
    let mut state = OptState {
        ops, consts, captured_regs, epochs: [0u32; 8], reg_ver: [1u64; 256],
        copy_alias: [None; 256], const_facts: [None; 256], last_gvn_key: [None; 256], next_ver: 1,
        gvn: HashMap::new(), gvn_undo: Vec::new(), ver_undo: Vec::new(),
        alias_undo: Vec::new(), fact_undo: Vec::new(), key_undo: Vec::new(),
    };
    if blocks.len() == 1 {
        state.optimize_block(&blocks[0]);
        return;
    }
    let (rpo, rpo_num) = compute_rpo(&blocks);
    let idom = compute_idom(&blocks, &rpo, &rpo_num);
    let mut dom_children = vec![Vec::new(); blocks.len()];
    for (b, &d) in idom.iter().enumerate() {
        if b != 0 {
            if let Some(ch) = dom_children.get_mut(d) { ch.push(b); }
        }
    }
    let mut dfs = vec![DfsFrame {
        block: 0, child_idx: usize::MAX, gvn_mark: 0, ver_mark: 0, alias_mark: 0, fact_mark: 0, key_mark: 0, prev_epochs: [0u32; 8],
    }];
    while let Some(frame) = dfs.last_mut() {
        if frame.child_idx == usize::MAX {
            frame.child_idx = 0;
            frame.gvn_mark = state.gvn_undo.len();
            frame.ver_mark = state.ver_undo.len();
            frame.alias_mark = state.alias_undo.len();
            frame.fact_mark = state.fact_undo.len();
            frame.key_mark = state.key_undo.len();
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
            dfs.push(DfsFrame {
                block: child, child_idx: usize::MAX, gvn_mark: 0, ver_mark: 0, alias_mark: 0, fact_mark: 0, key_mark: 0, prev_epochs: [0u32; 8],
            });
        } else {
            state.rollback(frame);
            dfs.pop();
        }
    }
}
