//! Heap allocation, Hidden-Class Inline Cache property access, and closure capture.

use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, ShapeObj, SymId};
use crate::reg_vm::{Microtask, NativeFn, PromHandler, RegClosure, RegPromise, RegVm};
use crate::zero_js_ast::{is_forbidden_global, is_forbidden_prop, JsTrap};

impl RegVm {
    pub(crate) fn check_heap(&self) -> Result<(), JsTrap> {
        if self.heap_len() >= self.policy.max_heap_objects {
            return Err(JsTrap::HeapLimitExceeded);
        }
        Ok(())
    }

    pub(crate) fn alloc_str(&mut self, s: String) -> JsWord {
        let id = self.strings.len() as u32;
        self.strings.push(s);
        JsWord::from_str_id(id)
    }

    pub(crate) fn alloc_obj(&mut self, class_id: Option<u32>) -> Result<JsWord, JsTrap> {
        self.check_heap()?;
        let id = self.objects.len() as u32;
        self.objects.push(ShapeObj {
            shape: self.shapes.empty_shape(),
            slots: Vec::new(),
            frozen: false,
            class_id,
        });
        Ok(JsWord::from_obj_id(id))
    }

    pub(crate) fn alloc_arr(&mut self, items: Vec<JsWord>) -> Result<JsWord, JsTrap> {
        self.check_heap()?;
        let id = self.arrays.len() as u32;
        self.arrays.push(items);
        Ok(JsWord::from_arr_id(id))
    }

    pub(crate) fn alloc_native(&mut self, nf: NativeFn) -> Result<JsWord, JsTrap> {
        self.check_heap()?;
        let id = self.native_fns.len() as u32;
        self.native_fns.push(nf);
        Ok(JsWord::from_nat_id(id))
    }

    pub(crate) fn make_pending_promise(&mut self) -> Result<u32, JsTrap> {
        self.check_heap()?;
        let id = self.promises.len() as u32;
        self.promises.push(RegPromise {
            settled: false,
            rejected: false,
            value: JsWord::UNDEFINED,
            handlers: Vec::new(),
        });
        Ok(id)
    }

    pub(crate) fn make_resolved_promise(&mut self, val: JsWord) -> Result<JsWord, JsTrap> {
        self.check_heap()?;
        let id = self.promises.len() as u32;
        self.promises.push(RegPromise {
            settled: true,
            rejected: false,
            value: val,
            handlers: Vec::new(),
        });
        Ok(JsWord::from_prom_id(id))
    }

    pub(crate) fn make_rejected_promise(&mut self, val: JsWord) -> Result<JsWord, JsTrap> {
        self.check_heap()?;
        let id = self.promises.len() as u32;
        self.promises.push(RegPromise {
            settled: true,
            rejected: true,
            value: val,
            handlers: Vec::new(),
        });
        Ok(JsWord::from_prom_id(id))
    }

    pub(crate) fn settle_promise(&mut self, pid: u32, rejected: bool, val: JsWord) -> Result<(), JsTrap> {
        self.settle_promise_depth(pid, rejected, val, 0)
    }

    fn settle_promise_depth(
        &mut self,
        pid: u32,
        rejected: bool,
        val: JsWord,
        depth: usize,
    ) -> Result<(), JsTrap> {
        if depth > 16 {
            return Err(JsTrap::CallDepthExceeded);
        }
        if self.promises.get(pid as usize).is_none_or(|p| p.settled) {
            return Ok(());
        }
        if !rejected {
            if let Some(inner_pid) = val.as_prom_id() {
                if inner_pid != pid {
                    let inner_state = self
                        .promises
                        .get(inner_pid as usize)
                        .map(|p| (p.settled, p.rejected, p.value));
                    if let Some((settled, inner_rej, inner_val)) = inner_state {
                        if settled {
                            return self.settle_promise_depth(
                                pid,
                                inner_rej,
                                inner_val,
                                depth.saturating_add(1),
                            );
                        }
                        if let Some(ip) = self.promises.get_mut(inner_pid as usize) {
                            ip.handlers.push(PromHandler {
                                on_fulfilled: None,
                                on_rejected: None,
                                target_prom: pid,
                            });
                        }
                        return Ok(());
                    }
                }
            }
        }
        let handlers = if let Some(p) = self.promises.get_mut(pid as usize) {
            p.settled = true;
            p.rejected = rejected;
            p.value = val;
            std::mem::take(&mut p.handlers)
        } else {
            Vec::new()
        };
        for h in handlers {
            let cb = if rejected { h.on_rejected } else { h.on_fulfilled };
            self.microtasks.push_back(Microtask {
                cb,
                arg: val,
                is_reject: rejected,
                target_prom: Some(h.target_prom),
            });
        }
        Ok(())
    }

    pub(crate) fn alloc_closure(
        &mut self,
        proto_id: u32,
        regs: &[JsWord; 256],
        parent_up: &[u32],
        open_upvals: &mut Vec<(u8, u32)>,
    ) -> Result<JsWord, JsTrap> {
        self.check_heap()?;
        let descs = self.protos.get(proto_id as usize)
            .map(|p| p.code.upvals.clone())
            .unwrap_or_default();
        let mut ups = Vec::with_capacity(descs.len());
        for d in descs {
            if d.is_local {
                let uid = if let Some(&(_, existing)) = open_upvals.iter().find(|&&(r, _)| r == d.index) {
                    if let Some(slot) = self.upvals.get_mut(existing as usize) {
                        *slot = regs.get(usize::from(d.index)).copied().unwrap_or(JsWord::UNDEFINED);
                    }
                    existing
                } else {
                    let uid = self.upvals.len() as u32;
                    self.upvals.push(regs.get(usize::from(d.index)).copied().unwrap_or(JsWord::UNDEFINED));
                    open_upvals.push((d.index, uid));
                    uid
                };
                ups.push(uid);
            } else {
                ups.push(parent_up.get(usize::from(d.index)).copied().unwrap_or(0));
            }
        }
        let id = self.closures.len() as u32;
        self.closures.push(RegClosure { proto_id, upvals: ups });
        Ok(JsWord::from_func_id(id))
    }

    pub(crate) fn flush_open_upvals(&mut self, regs: &[JsWord; 256], open_upvals: &[(u8, u32)]) {
        for &(r, uid) in open_upvals {
            if let Some(slot) = self.upvals.get_mut(uid as usize) {
                *slot = regs.get(usize::from(r)).copied().unwrap_or(JsWord::UNDEFINED);
            }
        }
    }

    pub(crate) fn reload_open_upvals(&self, regs: &mut [JsWord; 256], open_upvals: &[(u8, u32)]) {
        for &(r, uid) in open_upvals {
            if let Some(slot) = regs.get_mut(usize::from(r)) {
                *slot = self.upvals.get(uid as usize).copied().unwrap_or(JsWord::UNDEFINED);
            }
        }
    }

    pub(crate) fn get_prop_ic(
        &mut self,
        obj: JsWord,
        proto_id: u32,
        site_idx: usize,
        optional: bool,
        doc: Option<&Document>,
    ) -> Result<JsWord, JsTrap> {
        if optional && obj.is_nullish() { return Ok(JsWord::UNDEFINED); }
        let (sym, ic_shape, ic_slot) = self.protos.get(proto_id as usize)
            .and_then(|p| p.prop_sites.get(site_idx))
            .map(|s| (s.sym, s.ic.shape, s.ic.slot))
            .ok_or_else(|| JsTrap::RuntimeError("bad prop site".to_string()))?;
        if let Some(oid) = obj.as_obj_id() {
            if let Some(o) = self.objects.get(oid as usize) {
                if o.shape.0 == ic_shape && ic_shape != 0 {
                    if let Some(&v) = o.slots.get(usize::from(ic_slot)) {
                        if let Some(s) = self.protos.get_mut(proto_id as usize).and_then(|p| p.prop_sites.get_mut(site_idx)) {
                            s.ic.hits = s.ic.hits.saturating_add(1);
                        }
                        return Ok(v);
                    }
                }
                let shape = o.shape;
                if let Some(slot) = self.shapes.lookup(shape, sym) {
                    if let Some(s) = self.protos.get_mut(proto_id as usize).and_then(|p| p.prop_sites.get_mut(site_idx)) {
                        s.ic.shape = shape.0;
                        s.ic.slot = slot;
                        s.ic.misses = s.ic.misses.saturating_add(1);
                    }
                    return Ok(self.objects.get(oid as usize)
                        .and_then(|ob| ob.slots.get(usize::from(slot)))
                        .copied()
                        .unwrap_or(JsWord::UNDEFINED));
                }
            }
            return Ok(JsWord::UNDEFINED);
        }
        self.get_prop_non_obj(obj, sym, doc)
    }

    pub(crate) fn set_window_prop(&mut self, sym: SymId, val: JsWord) -> Result<(), JsTrap> {
        let name = self.syms.resolve(sym).to_string();
        if is_forbidden_prop(&name) { return Err(JsTrap::PrototypePollutionBlocked); }
        if is_forbidden_global(&name) { return Err(JsTrap::DynamicCodeForbidden); }
        if self.const_globals.contains(&sym) {
            return Err(JsTrap::TypeError(format!("cannot reassign const {name}")));
        }
        self.globals.insert(sym, val);
        Ok(())
    }

    pub(crate) fn set_elem_prop(
        &self,
        eid: usize,
        prop: &str,
        val: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        if is_forbidden_prop(prop) { return Err(JsTrap::PrototypePollutionBlocked); }
        let Some(d) = doc else { return Ok(()); };
        let s = self.format_word(val);
        match prop {
            "textContent" => { let _ = d.set_text_content(eid, &s); Ok(()) }
            "value" => { let _ = d.set_value(eid, &s); Ok(()) }
            "id" => { let _ = d.set_attr(eid, "id", &s); Ok(()) }
            "className" => { let _ = d.set_attr(eid, "class", &s); Ok(()) }
            "src" => { let _ = d.set_attr(eid, "src", &s); Ok(()) }
            _ => Err(JsTrap::TypeError(format!("unsupported element property: {prop}"))),
        }
    }

    pub(crate) fn set_prop_ic(
        &mut self,
        obj: JsWord,
        val: JsWord,
        proto_id: u32,
        site_idx: usize,
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        let (sym, ic_shape, ic_slot) = self.protos.get(proto_id as usize)
            .and_then(|p| p.prop_sites.get(site_idx))
            .map(|s| (s.sym, s.ic.shape, s.ic.slot))
            .ok_or_else(|| JsTrap::RuntimeError("bad prop site".to_string()))?;
        if obj.as_host() == Some(HostBuiltin::Window) {
            return self.set_window_prop(sym, val);
        }
        if let Some(eid) = obj.as_elem_id() {
            let prop = self.syms.resolve(sym).to_string();
            return self.set_elem_prop(eid as usize, &prop, val, doc);
        }
        if obj.as_obj_id().is_none()
            && crate::reg_intrinsics::set_non_obj_prop(self, obj, sym, val)?
        {
            return Ok(());
        }
        let Some(oid) = obj.as_obj_id() else {
            return Err(JsTrap::TypeError("cannot set property on non-object".to_string()));
        };
        if let Some(o) = self.objects.get_mut(oid as usize) {
            if o.frozen { return Ok(()); }
            if o.shape.0 == ic_shape && ic_shape != 0 {
                if let Some(slot) = o.slots.get_mut(usize::from(ic_slot)) {
                    *slot = val;
                    if let Some(s) = self.protos.get_mut(proto_id as usize).and_then(|p| p.prop_sites.get_mut(site_idx)) {
                        s.ic.hits = s.ic.hits.saturating_add(1);
                    }
                    return Ok(());
                }
            }
        }
        let shape = self.objects.get(oid as usize).map_or(self.shapes.empty_shape(), |o| o.shape);
        let (next_shape, slot_idx) = self.shapes.transition(shape, sym, &self.syms)?;
        if let Some(o) = self.objects.get_mut(oid as usize) {
            o.shape = next_shape;
            let idx = usize::from(slot_idx);
            if idx == o.slots.len() { o.slots.push(val); }
            else if let Some(s) = o.slots.get_mut(idx) { *s = val; }
        }
        if let Some(s) = self.protos.get_mut(proto_id as usize).and_then(|p| p.prop_sites.get_mut(site_idx)) {
            s.ic.shape = next_shape.0;
            s.ic.slot = slot_idx;
            s.ic.misses = s.ic.misses.saturating_add(1);
        }
        Ok(())
    }

    pub(crate) fn set_obj_prop_name(&mut self, obj: JsWord, name: &str, val: JsWord) -> Result<(), JsTrap> {
        if is_forbidden_prop(name) { return Err(JsTrap::PrototypePollutionBlocked); }
        if obj.as_host() == Some(HostBuiltin::Window) {
            let sym = self.syms.intern(name);
            return self.set_window_prop(sym, val);
        }
        let Some(oid) = obj.as_obj_id() else { return Ok(()); };
        if self.objects.get(oid as usize).is_some_and(|o| o.frozen) {
            return Ok(());
        }
        let sym = self.syms.intern(name);
        let shape = self.objects.get(oid as usize).map_or(self.shapes.empty_shape(), |o| o.shape);
        let (next, slot) = self.shapes.transition(shape, sym, &self.syms)?;
        if let Some(o) = self.objects.get_mut(oid as usize) {
            o.shape = next;
            let idx = usize::from(slot);
            if idx == o.slots.len() { o.slots.push(val); }
            else if let Some(s) = o.slots.get_mut(idx) { *s = val; }
        }
        Ok(())
    }

    pub(crate) fn delete_prop_name(&mut self, obj: JsWord, name: &str) -> Result<bool, JsTrap> {
        if is_forbidden_prop(name) {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        if obj.as_host() == Some(HostBuiltin::Window) {
            if is_forbidden_global(name) {
                return Err(JsTrap::DynamicCodeForbidden);
            }
            if let Some(sym) = self.syms.get(name) {
                if self.const_globals.contains(&sym) {
                    return Ok(false);
                }
                self.globals.remove(&sym);
            }
            return Ok(true);
        }
        if let Some(oid) = obj.as_obj_id() {
            let Some(sym) = self.syms.get(name) else {
                return Ok(true);
            };
            let Some(o) = self.objects.get(oid as usize) else {
                return Ok(true);
            };
            if o.frozen {
                return Ok(false);
            }
            if self.shapes.lookup(o.shape, sym).is_none() {
                return Ok(true);
            }
            let kept: Vec<(SymId, JsWord)> = self
                .shapes
                .prop_syms(o.shape)
                .iter()
                .enumerate()
                .filter(|(_, &k)| k != sym)
                .map(|(idx, &k)| (k, o.slots.get(idx).copied().unwrap_or(JsWord::UNDEFINED)))
                .collect();
            let mut new_shape = self.shapes.empty_shape();
            let mut new_slots = Vec::with_capacity(kept.len());
            for (k, v) in kept {
                let (next_shape, slot_idx) = self.shapes.transition(new_shape, k, &self.syms)?;
                new_shape = next_shape;
                let idx = usize::from(slot_idx);
                if idx == new_slots.len() {
                    new_slots.push(v);
                } else if let Some(slot) = new_slots.get_mut(idx) {
                    *slot = v;
                }
            }
            if let Some(o_mut) = self.objects.get_mut(oid as usize) {
                o_mut.shape = new_shape;
                o_mut.slots = new_slots;
            }
            return Ok(true);
        }
        if let Some(aid) = obj.as_arr_id() {
            if let Ok(idx) = name.parse::<usize>() {
                if let Some(arr) = self.arrays.get_mut(aid as usize) {
                    if let Some(slot) = arr.get_mut(idx) {
                        *slot = JsWord::UNDEFINED;
                    }
                }
            }
            return Ok(true);
        }
        Ok(true)
    }

    pub(crate) fn alloc_regexp(&mut self, pattern: &str, flags: &str) -> Result<JsWord, JsTrap> {
        let obj = self.alloc_obj(None)?;
        let oid = obj.as_obj_id().unwrap_or(0);
        let src_w = self.alloc_str(pattern.to_string());
        let flg_w = self.alloc_str(flags.to_string());
        let test_w = self.alloc_native(NativeFn::RegExpTest(oid))?;
        let exec_w = self.alloc_native(NativeFn::RegExpExec(oid))?;
        self.set_obj_prop_name(obj, "source", src_w)?;
        self.set_obj_prop_name(obj, "flags", flg_w)?;
        self.set_obj_prop_name(obj, "global", JsWord::from_bool(flags.contains('g')))?;
        self.set_obj_prop_name(obj, "ignoreCase", JsWord::from_bool(flags.contains('i')))?;
        self.set_obj_prop_name(obj, "multiline", JsWord::from_bool(flags.contains('m')))?;
        self.set_obj_prop_name(obj, "lastIndex", JsWord::from_int(0))?;
        self.set_obj_prop_name(obj, "test", test_w)?;
        self.set_obj_prop_name(obj, "exec", exec_w)?;
        Ok(obj)
    }
}

const REGEX_MAX_STEPS: usize = 50_000;
const REGEX_MAX_OPS: usize = 4_096;
const REGEX_MAX_DEPTH: usize = 64;
const REGEX_MAX_UNROLL: usize = 64;

#[derive(Clone, Debug)]
enum ReClassItem {
    Single(char),
    Range(char, char),
    Digit(bool),
    Word(bool),
    Space(bool),
}

#[derive(Clone, Debug)]
enum ReOp {
    Char(char),
    Any,
    Class { negated: bool, items: Vec<ReClassItem> },
    AnchorStart,
    AnchorEnd,
    WordBound(bool),
    Split(usize, usize),
    Jump(usize),
    SaveStart(usize),
    SaveEnd(usize),
    Mark(usize),
    CheckProgress(usize),
    Lookahead { positive: bool, ops: Vec<ReOp>, num_marks: usize },
    Match,
}

#[derive(Clone, Copy)]
struct ReFlags {
    ignore_case: bool,
    multiline: bool,
    dot_all: bool,
}

struct ReCompiler {
    chars: Vec<char>,
    pos: usize,
    num_groups: usize,
    num_marks: usize,
    depth: usize,
}

impl ReCompiler {
    fn new(pattern: &str) -> Self {
        Self {
            chars: pattern.chars().collect(),
            pos: 0,
            num_groups: 0,
            num_marks: 0,
            depth: 0,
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

    fn compile(&mut self) -> Option<(Vec<ReOp>, usize, usize)> {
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
                for _ in 0..extra {
                    let base = out.len();
                    let body_pc = base.saturating_add(1);
                    let exit_pc = body_pc.saturating_add(atom.len());
                    if lazy {
                        out.push(ReOp::Split(exit_pc, body_pc));
                    } else {
                        out.push(ReOp::Split(body_pc, exit_pc));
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

fn is_word_ch(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn ch_eq(a: char, b: char, icase: bool) -> bool {
    if !icase {
        a == b
    } else if a.is_ascii() && b.is_ascii() {
        a.eq_ignore_ascii_case(&b)
    } else {
        a.to_lowercase().eq(b.to_lowercase())
    }
}

fn match_class_item(c: char, item: &ReClassItem, icase: bool) -> bool {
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

struct ReState {
    pc: usize,
    pos: usize,
    starts: Vec<Option<usize>>,
    ends: Vec<Option<usize>>,
    marks: Vec<usize>,
}

type ReRunMatch = (usize, Vec<Option<usize>>, Vec<Option<usize>>);
type ReFindMatch = (usize, usize, Vec<Option<String>>);

fn run_re_at(
    ops: &[ReOp],
    chars: &[char],
    start_pos: usize,
    num_groups: usize,
    num_marks: usize,
    flags: ReFlags,
    steps: &mut usize,
) -> Option<ReRunMatch> {
    let mut stack = Vec::with_capacity(64);
    stack.push(ReState {
        pc: 0,
        pos: start_pos,
        starts: vec![None; num_groups],
        ends: vec![None; num_groups],
        marks: vec![usize::MAX; num_marks],
    });
    while let Some(mut st) = stack.pop() {
        loop {
            if *steps >= REGEX_MAX_STEPS {
                return None;
            }
            *steps = steps.saturating_add(1);
            let Some(op) = ops.get(st.pc) else {
                break;
            };
            match op {
                ReOp::Match => return Some((st.pos, st.starts, st.ends)),
                ReOp::Char(target) => {
                    if chars.get(st.pos).is_some_and(|&c| ch_eq(c, *target, flags.ignore_case)) {
                        st.pos = st.pos.saturating_add(1);
                        st.pc = st.pc.saturating_add(1);
                    } else {
                        break;
                    }
                }
                ReOp::Any => {
                    let ok = chars
                        .get(st.pos)
                        .is_some_and(|&c| flags.dot_all || (c != '\n' && c != '\r'));
                    if ok {
                        st.pos = st.pos.saturating_add(1);
                        st.pc = st.pc.saturating_add(1);
                    } else {
                        break;
                    }
                }
                ReOp::Class { negated, items } => {
                    let Some(&c) = chars.get(st.pos) else {
                        break;
                    };
                    let hit = items.iter().any(|it| match_class_item(c, it, flags.ignore_case));
                    if hit ^ *negated {
                        st.pos = st.pos.saturating_add(1);
                        st.pc = st.pc.saturating_add(1);
                    } else {
                        break;
                    }
                }
                ReOp::AnchorStart => {
                    let ok = st.pos == 0
                        || (flags.multiline
                            && chars.get(st.pos.saturating_sub(1)) == Some(&'\n'));
                    if ok {
                        st.pc = st.pc.saturating_add(1);
                    } else {
                        break;
                    }
                }
                ReOp::AnchorEnd => {
                    let ok = st.pos == chars.len()
                        || (flags.multiline && chars.get(st.pos) == Some(&'\n'));
                    if ok {
                        st.pc = st.pc.saturating_add(1);
                    } else {
                        break;
                    }
                }
                ReOp::WordBound(want_bound) => {
                    let prev_w = st.pos > 0
                        && chars.get(st.pos.saturating_sub(1)).is_some_and(|&c| is_word_ch(c));
                    let next_w = chars.get(st.pos).is_some_and(|&c| is_word_ch(c));
                    if (prev_w != next_w) == *want_bound {
                        st.pc = st.pc.saturating_add(1);
                    } else {
                        break;
                    }
                }
                ReOp::Split(a, b) => {
                    stack.push(ReState {
                        pc: *b,
                        pos: st.pos,
                        starts: st.starts.clone(),
                        ends: st.ends.clone(),
                        marks: st.marks.clone(),
                    });
                    st.pc = *a;
                }
                ReOp::Jump(target) => {
                    st.pc = *target;
                }
                ReOp::SaveStart(g) => {
                    if let Some(slot) = st.starts.get_mut(*g) {
                        *slot = Some(st.pos);
                    }
                    st.pc = st.pc.saturating_add(1);
                }
                ReOp::SaveEnd(g) => {
                    if let Some(slot) = st.ends.get_mut(*g) {
                        *slot = Some(st.pos);
                    }
                    st.pc = st.pc.saturating_add(1);
                }
                ReOp::Mark(m) => {
                    if let Some(slot) = st.marks.get_mut(*m) {
                        *slot = st.pos;
                    }
                    st.pc = st.pc.saturating_add(1);
                }
                ReOp::CheckProgress(m) => {
                    let prev = st.marks.get(*m).copied().unwrap_or(usize::MAX);
                    if st.pos == prev {
                        break;
                    }
                    st.pc = st.pc.saturating_add(1);
                }
                ReOp::Lookahead { positive, ops: sub_ops, num_marks: sub_marks } => {
                    let matched = run_re_at(
                        sub_ops,
                        chars,
                        st.pos,
                        num_groups,
                        *sub_marks,
                        flags,
                        steps,
                    )
                    .is_some();
                    if matched == *positive {
                        st.pc = st.pc.saturating_add(1);
                    } else {
                        break;
                    }
                }
            }
        }
    }
    None
}

pub(crate) fn regex_find(
    pattern: &str,
    flags_str: &str,
    text: &str,
    start_char: usize,
) -> Option<ReFindMatch> {
    let mut comp = ReCompiler::new(pattern);
    let (ops, num_groups, num_marks) = comp.compile()?;
    let flags = ReFlags {
        ignore_case: flags_str.contains('i'),
        multiline: flags_str.contains('m'),
        dot_all: flags_str.contains('s'),
    };
    let chars: Vec<char> = text.chars().collect();
    if start_char > chars.len() {
        return None;
    }
    let mut steps: usize = 0;
    for pos in start_char..=chars.len() {
        if steps >= REGEX_MAX_STEPS {
            return None;
        }
        if let Some((end_pos, starts, ends)) =
            run_re_at(&ops, &chars, pos, num_groups, num_marks, flags, &mut steps)
        {
            let mut groups = Vec::with_capacity(num_groups);
            for g in 0..num_groups {
                let cap = match (
                    starts.get(g).copied().flatten(),
                    ends.get(g).copied().flatten(),
                ) {
                    (Some(s), Some(e)) if s <= e && e <= chars.len() => {
                        chars.get(s..e).map(|sl| sl.iter().collect())
                    }
                    _ => None,
                };
                groups.push(cap);
            }
            return Some((pos, end_pos, groups));
        }
    }
    None
}
