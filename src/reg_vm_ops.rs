//! Register VM slow-path opcode dispatch with live open-upvalue synchronization.

use crate::html_dom::Document;
use crate::nanbox::{JsWord, SymId};
use crate::reg_bytecode::{Inst, RegOp, RegProtoCode};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

pub(crate) struct FrameExec<'a> {
    pub proto_id: u32,
    pub code: &'a RegProtoCode,
    pub regs: &'a mut [JsWord; 256],
    pub upvals: &'a [u32],
    pub open_upvals: &'a mut Vec<(u8, u32)>,
    pub pc: &'a mut usize,
    pub try_stack: &'a mut Vec<usize>,
}

impl RegVm {
    pub(crate) fn exec_slow_op(
        &mut self,
        inst: Inst,
        fx: &mut FrameExec<'_>,
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        let Some(op) = RegOp::from_u8(inst.op_u8()) else {
            return Err(JsTrap::RuntimeError("bad opcode".to_string()));
        };
        let (a, b, c) = (inst.a(), inst.b(), inst.c());
        let rb = fx.regs.get(b).copied().unwrap_or(JsWord::UNDEFINED);
        let rc = fx.regs.get(c).copied().unwrap_or(JsWord::UNDEFINED);
        match op {
            RegOp::LoadConst => set_r(fx.regs, a, fx.code.consts.get(inst.bx()).copied().unwrap_or(JsWord::UNDEFINED)),
            RegOp::LoadInt => set_r(fx.regs, a, JsWord::from_int(inst.sbx())),
            RegOp::LoadSpec => set_r(fx.regs, a, match b { 1 => JsWord::NULL, 2 => JsWord::FALSE, 3 => JsWord::TRUE, _ => JsWord::UNDEFINED }),
            RegOp::Move => set_r(fx.regs, a, rb),
            RegOp::LoadGlobal => {
                let sym = fx.code.syms.get(inst.bx()).copied().unwrap_or(SymId(0));
                set_r(fx.regs, a, self.globals.get(&sym).copied().unwrap_or(JsWord::UNDEFINED));
            }
            RegOp::StoreGlobal => {
                let sym = fx.code.syms.get(inst.bx()).copied().unwrap_or(SymId(0));
                let va = fx.regs.get(a).copied().unwrap_or(JsWord::UNDEFINED);
                self.globals.insert(sym, va);
            }
            RegOp::LoadUpval => {
                let uid = fx.upvals.get(inst.bx()).copied().unwrap_or(0);
                set_r(fx.regs, a, self.upvals.get(uid as usize).copied().unwrap_or(JsWord::UNDEFINED));
            }
            RegOp::StoreUpval => {
                let uid = fx.upvals.get(inst.bx()).copied().unwrap_or(0);
                let va = fx.regs.get(a).copied().unwrap_or(JsWord::UNDEFINED);
                if let Some(slot) = self.upvals.get_mut(uid as usize) { *slot = va; }
            }
            RegOp::Add | RegOp::AddInt | RegOp::AddNum => {
                let v = if rb.as_str_id().is_some() || rc.as_str_id().is_some() {
                    let mut s = self.format_word(rb);
                    s.push_str(&self.format_word(rc));
                    self.alloc_str(s)
                } else {
                    JsWord::from_num(self.to_num(rb) + self.to_num(rc))
                };
                set_r(fx.regs, a, v);
            }
            RegOp::Sub => set_r(fx.regs, a, JsWord::from_num(self.to_num(rb) - self.to_num(rc))),
            RegOp::Mul => set_r(fx.regs, a, JsWord::from_num(self.to_num(rb) * self.to_num(rc))),
            RegOp::Div => {
                let r = self.to_num(rc);
                set_r(fx.regs, a, JsWord::from_f64(if r == 0.0 { f64::NAN } else { self.to_num(rb) / r }));
            }
            RegOp::Mod => {
                let r = self.to_num(rc);
                set_r(fx.regs, a, JsWord::from_f64(if r == 0.0 { f64::NAN } else { self.to_num(rb) % r }));
            }
            RegOp::Pow => set_r(fx.regs, a, JsWord::from_num(self.to_num(rb).powf(self.to_num(rc)))),
            RegOp::BitAnd => set_r(fx.regs, a, JsWord::from_int((self.to_num(rb) as i32) & (self.to_num(rc) as i32))),
            RegOp::BitOr => set_r(fx.regs, a, JsWord::from_int((self.to_num(rb) as i32) | (self.to_num(rc) as i32))),
            RegOp::BitXor => set_r(fx.regs, a, JsWord::from_int((self.to_num(rb) as i32) ^ (self.to_num(rc) as i32))),
            RegOp::Shl => set_r(fx.regs, a, JsWord::from_int((self.to_num(rb) as i32).wrapping_shl(self.to_num(rc) as u32 & 31))),
            RegOp::Shr => set_r(fx.regs, a, JsWord::from_int((self.to_num(rb) as i32).wrapping_shr(self.to_num(rc) as u32 & 31))),
            RegOp::Ushr => set_r(fx.regs, a, JsWord::from_num(((self.to_num(rb) as u32).wrapping_shr(self.to_num(rc) as u32 & 31)) as f64)),
            RegOp::Eq => set_r(fx.regs, a, JsWord::from_bool(self.loose_eq(rb, rc))),
            RegOp::Neq => set_r(fx.regs, a, JsWord::from_bool(!self.loose_eq(rb, rc))),
            RegOp::StrictEq => set_r(fx.regs, a, JsWord::from_bool(self.strict_eq(rb, rc))),
            RegOp::StrictNeq => set_r(fx.regs, a, JsWord::from_bool(!self.strict_eq(rb, rc))),
            RegOp::Lt => set_r(fx.regs, a, JsWord::from_bool(self.to_num(rb) < self.to_num(rc))),
            RegOp::Le => set_r(fx.regs, a, JsWord::from_bool(self.to_num(rb) <= self.to_num(rc))),
            RegOp::Gt => set_r(fx.regs, a, JsWord::from_bool(self.to_num(rb) > self.to_num(rc))),
            RegOp::Ge => set_r(fx.regs, a, JsWord::from_bool(self.to_num(rb) >= self.to_num(rc))),
            RegOp::Neg => set_r(fx.regs, a, JsWord::from_num(-self.to_num(rb))),
            RegOp::Not => set_r(fx.regs, a, JsWord::from_bool(!self.is_truthy(rb))),
            RegOp::BitNot => set_r(fx.regs, a, JsWord::from_int(!(self.to_num(rb) as i32))),
            RegOp::Typeof => { let s = self.typeof_word(rb); let w = self.alloc_str(s.to_string()); set_r(fx.regs, a, w); }
            RegOp::Jump => *fx.pc = ((*fx.pc as i32) + inst.sbx()) as usize,
            RegOp::JumpIfFalse => if !self.is_truthy(fx.regs.get(a).copied().unwrap_or(JsWord::UNDEFINED)) { *fx.pc = ((*fx.pc as i32) + inst.sbx()) as usize; },
            RegOp::JumpIfTrue => if self.is_truthy(fx.regs.get(a).copied().unwrap_or(JsWord::UNDEFINED)) { *fx.pc = ((*fx.pc as i32) + inst.sbx()) as usize; },
            RegOp::JumpIfNullish => if fx.regs.get(a).copied().unwrap_or(JsWord::UNDEFINED).is_nullish() { *fx.pc = ((*fx.pc as i32) + inst.sbx()) as usize; },
            RegOp::NewObj => { let o = self.alloc_obj(None)?; set_r(fx.regs, a, o); }
            RegOp::NewArr => {
                let mut items = Vec::with_capacity(c);
                for idx in b..b.saturating_add(c) { items.push(fx.regs.get(idx).copied().unwrap_or(JsWord::UNDEFINED)); }
                let arr = self.alloc_arr(items)?;
                set_r(fx.regs, a, arr);
            }
            RegOp::GetPropIC => { let v = self.get_prop_ic(rb, fx.proto_id, c, false)?; set_r(fx.regs, a, v); }
            RegOp::GetPropOpt => { let v = self.get_prop_ic(rb, fx.proto_id, c, true)?; set_r(fx.regs, a, v); }
            RegOp::SetPropIC => {
                let obj = fx.regs.get(a).copied().unwrap_or(JsWord::UNDEFINED);
                self.set_prop_ic(obj, rb, fx.proto_id, c)?;
            }
            RegOp::GetIndex => { let v = self.get_index_word(rb, rc, false)?; set_r(fx.regs, a, v); }
            RegOp::GetIndexOpt => { let v = self.get_index_word(rb, rc, true)?; set_r(fx.regs, a, v); }
            RegOp::SetIndex => {
                let obj = fx.regs.get(a).copied().unwrap_or(JsWord::UNDEFINED);
                self.set_index_word(obj, rb, rc)?;
            }
            RegOp::MakeClosure => {
                let cl = self.alloc_closure(inst.bx() as u32, fx.regs, fx.upvals, fx.open_upvals)?;
                set_r(fx.regs, a, cl);
            }
            RegOp::MakeClass => set_r(fx.regs, a, JsWord::from_class_id(inst.bx() as u32)),
            RegOp::Call => {
                let mut args = Vec::with_capacity(c);
                for i in 1..=c { args.push(fx.regs.get(b.saturating_add(i)).copied().unwrap_or(JsWord::UNDEFINED)); }
                if !fx.open_upvals.is_empty() { self.flush_open_upvals(fx.regs, fx.open_upvals); }
                let out = self.call_word(rb, JsWord::UNDEFINED, &args, doc)?;
                if !fx.open_upvals.is_empty() { self.reload_open_upvals(fx.regs, fx.open_upvals); }
                set_r(fx.regs, a, out);
            }
            RegOp::CallMethod => {
                let site = fx.code.call_sites.get(c).copied().ok_or_else(|| JsTrap::RuntimeError("bad call site".to_string()))?;
                if site.optional && rb.is_nullish() { set_r(fx.regs, a, JsWord::UNDEFINED); return Ok(()); }
                let mut args = Vec::with_capacity(usize::from(site.argc));
                for i in 1..=usize::from(site.argc) { args.push(fx.regs.get(b.saturating_add(i)).copied().unwrap_or(JsWord::UNDEFINED)); }
                if !fx.open_upvals.is_empty() { self.flush_open_upvals(fx.regs, fx.open_upvals); }
                let out = self.call_method_sym(rb, site.sym, &args, doc)?;
                if !fx.open_upvals.is_empty() { self.reload_open_upvals(fx.regs, fx.open_upvals); }
                set_r(fx.regs, a, out);
            }
            RegOp::NewCall => {
                let mut args = Vec::with_capacity(c);
                for i in 1..=c { args.push(fx.regs.get(b.saturating_add(i)).copied().unwrap_or(JsWord::UNDEFINED)); }
                if !fx.open_upvals.is_empty() { self.flush_open_upvals(fx.regs, fx.open_upvals); }
                let out = self.new_call(rb, &args, doc)?;
                if !fx.open_upvals.is_empty() { self.reload_open_upvals(fx.regs, fx.open_upvals); }
                set_r(fx.regs, a, out);
            }
            RegOp::TryPush => fx.try_stack.push(((*fx.pc as i32) + inst.sbx()) as usize),
            RegOp::TryPop => { let _ = fx.try_stack.pop(); }
            RegOp::Throw => {
                let exc = fx.regs.get(a).copied().unwrap_or(JsWord::UNDEFINED);
                self.last_exc = exc;
                return Err(JsTrap::RuntimeError(self.format_word(exc)));
            }
            RegOp::LoadExc => set_r(fx.regs, a, self.last_exc),
            RegOp::Await => {
                if !fx.open_upvals.is_empty() { self.flush_open_upvals(fx.regs, fx.open_upvals); }
                self.drain_microtasks(doc)?;
                if !fx.open_upvals.is_empty() { self.reload_open_upvals(fx.regs, fx.open_upvals); }
                let val = if let Some(pid) = rb.as_prom_id() {
                    self.promises.get(pid as usize).map_or(JsWord::UNDEFINED, |p| p.value)
                } else { rb };
                set_r(fx.regs, a, val);
            }
            RegOp::ToStr => { let s = self.format_word(rb); let w = self.alloc_str(s); set_r(fx.regs, a, w); }
            RegOp::Concat => {
                let mut s = self.format_word(rb);
                s.push_str(&self.format_word(rc));
                let w = self.alloc_str(s);
                set_r(fx.regs, a, w);
            }
            RegOp::IterLen => {
                let n = if let Some(aid) = rb.as_arr_id() { self.arrays.get(aid as usize).map_or(0, Vec::len) }
                else if let Some(sid) = rb.as_str_id() { self.strings.get(sid as usize).map_or(0, |s| s.chars().count()) }
                else if let Some(uid) = rb.as_u8a_id() { self.u8arrays.get(uid as usize).map_or(0, Vec::len) }
                else { 0 };
                set_r(fx.regs, a, JsWord::from_int(n as i32));
            }
            RegOp::ForLoopRange | RegOp::Return => {}
        }
        Ok(())
    }
}

#[inline]
fn set_r(regs: &mut [JsWord; 256], idx: usize, val: JsWord) {
    if let Some(slot) = regs.get_mut(idx) { *slot = val; }
}
