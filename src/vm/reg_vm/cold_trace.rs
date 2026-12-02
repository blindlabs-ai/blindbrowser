use crate::nanbox::{JsWord, SymId};
use crate::reg_bytecode::RegOp;

use super::types::{FuelExhaustTrace, RegVm};

impl RegVm {
    #[cold]
    #[inline(never)]
    pub(crate) fn record_cold_drain_trace(&mut self, cb: Option<JsWord>, label: &str) {
        if self.fuel_trace.is_some() {
            return;
        }
        let pid = cb
            .and_then(|w| w.as_func_id())
            .and_then(|fid| self.closures.get(fid as usize))
            .map_or(0, |cl| cl.proto_id);
        let op_summary = self
            .protos
            .get(pid as usize)
            .map(|p| {
                Self::format_cold_loop_summary(
                    &p.code.ops,
                    0,
                    p.code.ops.len().saturating_sub(1),
                    0,
                )
            })
            .unwrap_or_default();
        self.fuel_trace = Some(FuelExhaustTrace {
            proto_id: pid,
            last_backedge_pc: 0,
            hot_op_tag: RegOp::Call as u8,
            last_global_or_prop: label.to_string(),
            loop_summary: op_summary,
        });
    }

    #[cold]
    #[inline(never)]
    pub(super) fn record_cold_fuel_trace(
        &mut self,
        proto_id: u32,
        code: &crate::reg_bytecode::RegProtoCode,
        head_hint_pc: usize,
        trap_pc: usize,
        op_u8: u8,
    ) {
        if self.fuel_trace.is_some() {
            return;
        }
        let ops = code.ops.as_slice();
        let (loop_head, backedge_pc) = Self::find_cold_loop_bounds(ops, head_hint_pc, trap_pc);
        let last_global_or_prop =
            self.extract_cold_symbol(proto_id, code, loop_head, backedge_pc, trap_pc);
        let loop_summary = Self::format_cold_loop_summary(ops, loop_head, backedge_pc, trap_pc);
        self.fuel_trace = Some(FuelExhaustTrace {
            proto_id,
            last_backedge_pc: backedge_pc,
            hot_op_tag: op_u8,
            last_global_or_prop,
            loop_summary,
        });
    }

    pub(super) fn backedge_target(ops: &[crate::reg_bytecode::Inst], pc: usize) -> Option<usize> {
        let inst = ops.get(pc)?;
        let op = RegOp::from_u8(inst.op_u8())?;
        if op == RegOp::ForLoopRange {
            let next_pc = pc.saturating_add(1);
            return Some(next_pc.saturating_sub(inst.c().saturating_add(1)));
        }
        if matches!(
            op,
            RegOp::Jump | RegOp::JumpIfFalse | RegOp::JumpIfTrue | RegOp::JumpIfNullish
        ) && inst.sbx() < 0
        {
            let target = ((pc.saturating_add(1) as i32) + inst.sbx()).max(0) as usize;
            return Some(target);
        }
        None
    }

    pub(super) fn find_cold_loop_bounds(
        ops: &[crate::reg_bytecode::Inst],
        head_hint_pc: usize,
        trap_pc: usize,
    ) -> (usize, usize) {
        if let Some(target) = Self::backedge_target(ops, trap_pc) {
            return (target, trap_pc);
        }
        let mut i = trap_pc;
        while i < ops.len() {
            if let Some(target) = Self::backedge_target(ops, i) {
                if target <= trap_pc {
                    return (target, i);
                }
            }
            let step = ops
                .get(i)
                .and_then(|inst| RegOp::from_u8(inst.op_u8()))
                .map_or(1, |op| if op.is_wide_op() { 2 } else { 1 });
            i = i.saturating_add(step);
        }
        (head_hint_pc.min(trap_pc), trap_pc)
    }

    pub(crate) fn cold_inst_symbol(
        &self,
        proto_id: u32,
        code: &crate::reg_bytecode::RegProtoCode,
        pc: usize,
    ) -> Option<SymId> {
        let inst = code.ops.get(pc)?;
        let op = RegOp::from_u8(inst.op_u8())?;
        match op {
            RegOp::LoadGlobal
            | RegOp::StoreGlobal
            | RegOp::StoreGlobalConst
            | RegOp::ExportProp => code.syms.get(inst.bx()).copied(),
            RegOp::AddGlobal => code.syms.get(inst.c()).copied(),
            RegOp::GetPropIC | RegOp::GetPropOpt | RegOp::SetPropIC => self
                .protos
                .get(proto_id as usize)
                .and_then(|p| p.prop_sites.get(inst.c()))
                .map(|s| s.sym),
            RegOp::GetPropICWide | RegOp::GetPropOptWide | RegOp::SetPropICWide => {
                let site = code
                    .ops
                    .get(pc.saturating_add(1))
                    .map_or(0, |w| w.0 as usize);
                self.protos
                    .get(proto_id as usize)
                    .and_then(|p| p.prop_sites.get(site))
                    .map(|s| s.sym)
            }
            RegOp::CallMethod | RegOp::SuperMethod => {
                code.call_sites.get(inst.c()).map(|s| s.sym)
            }
            RegOp::CallMethodWide
            | RegOp::SuperMethodWide
            | RegOp::CallMethodSpread
            | RegOp::SuperMethodSpread => {
                let site = code
                    .ops
                    .get(pc.saturating_add(1))
                    .map_or(0, |w| w.0 as usize);
                code.call_sites.get(site).map(|s| s.sym)
            }
            _ => None,
        }
    }

    pub(super) fn extract_cold_symbol(
        &self,
        proto_id: u32,
        code: &crate::reg_bytecode::RegProtoCode,
        loop_head: usize,
        backedge_pc: usize,
        trap_pc: usize,
    ) -> String {
        let hi = trap_pc.min(code.ops.len().saturating_sub(1));
        for pc in (loop_head..=hi).rev() {
            if let Some(sym) = self.cold_inst_symbol(proto_id, code, pc) {
                return self.syms.resolve(sym).to_string();
            }
        }
        let end = backedge_pc.min(code.ops.len().saturating_sub(1));
        for pc in trap_pc.saturating_add(1)..=end {
            if let Some(sym) = self.cold_inst_symbol(proto_id, code, pc) {
                return self.syms.resolve(sym).to_string();
            }
        }
        String::new()
    }

    pub(super) fn format_cold_loop_summary(
        ops: &[crate::reg_bytecode::Inst],
        loop_head: usize,
        backedge_pc: usize,
        trap_pc: usize,
    ) -> String {
        let mut out = String::new();
        let end = backedge_pc.min(ops.len().saturating_sub(1));
        let mut i = loop_head;
        let mut count = 0usize;
        while i <= end && count < 24 {
            if let Some(inst) = ops.get(i) {
                if !out.is_empty() {
                    out.push(' ');
                }
                let mark = if i == trap_pc { "*" } else { "" };
                if let Some(op) = RegOp::from_u8(inst.op_u8()) {
                    out.push_str(&format!("{mark}{i}:{op:?}"));
                    let step = if op.is_wide_op() { 2 } else { 1 };
                    i = i.saturating_add(step);
                } else {
                    out.push_str(&format!("{mark}{i}:?"));
                    i = i.saturating_add(1);
                }
                count = count.saturating_add(1);
            } else {
                break;
            }
        }
        out
    }
}
