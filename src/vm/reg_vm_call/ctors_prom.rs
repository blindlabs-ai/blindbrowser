use crate::compiler::reg_lex::{decode_lone_surrogate, encode_lone_surrogate};
use crate::constants::vm_sentinels::{KEY_PRIM_VAL, SENTINEL_PROTO};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::nanbox_shape::OBJ_IC_IS_PROXY;
use crate::reg_vm::{
    NativeFn, PromCombKind, RegVm,
};
use crate::reg_vm_ic::{regex_find_with_spans, string_utf16, ReGroupSpan};
use crate::zero_js_ast::JsTrap;
use super::parse_date_uri::*;

#[derive(Clone, Copy)]
pub(super) enum PrimBrand {
    String,
    Number,
    Boolean,
}

impl RegVm {
    pub(super) fn init_date_obj(&mut self, obj: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
        let ms = if args.len() >= 2 {
            date_parts_to_ms(self, args)
        } else {
            match args.first().copied() {
                None | Some(JsWord::UNDEFINED) => epoch_ms(),
                Some(JsWord::NULL) => 0.0,
                Some(w) if w.is_number() => time_clip(w.to_num_lossy()),
                Some(JsWord::TRUE) => 1.0,
                Some(JsWord::FALSE) => 0.0,
                Some(w) => {
                    if let Some(d_ms) = w.as_obj_id().and_then(|oid| {
                        self.get_obj_prop_by_name(oid, crate::constants::webapi::KEY_DATE_MS)
                            .or_else(|| self.get_obj_prop_by_name(oid, "__date_ms"))
                            .filter(|v| v.is_number())
                            .map(|v| v.to_num_lossy())
                    }) {
                        time_clip(d_ms)
                    } else {
                        let s = self.format_word(w);
                        parse_date_ms(&s)
                    }
                }
            }
        };
        let ms_w = JsWord::from_f64(ms);
        self.set_obj_prop_name(obj, "__date_ms", ms_w)?;
        Ok(obj)
    }

    pub(super) fn alloc_date_obj(&mut self, args: &[JsWord]) -> Result<JsWord, JsTrap> {
        let obj = self.alloc_ctor_instance("Date")?;
        self.init_date_obj(obj, args)
    }

    pub(super) fn init_error_obj(
        &mut self,
        obj: JsWord,
        kind: &str,
        args: &[JsWord],
    ) -> Result<JsWord, JsTrap> {
        let is_agg_with_list = kind == "AggregateError"
            && args.first().is_some_and(|w| w.as_arr_id().is_some());
        let msg_arg = if is_agg_with_list { args.get(1) } else { args.first() };
        let msg = msg_arg
            .copied()
            .filter(|&w| w != JsWord::UNDEFINED)
            .map(|w| self.format_word(w))
            .unwrap_or_default();
        let stack = if msg.is_empty() {
            kind.to_string()
        } else {
            format!("{kind}: {msg}")
        };
        let name_w = self.alloc_str(kind.to_string());
        let msg_w = self.alloc_str(msg);
        let stack_w = self.alloc_str(stack);
        self.set_obj_prop_name(obj, "name", name_w)?;
        self.set_obj_prop_name(obj, "message", msg_w)?;
        self.set_obj_prop_name(obj, "stack", stack_w)?;
        if is_agg_with_list {
            if let Some(&errs) = args.first() {
                self.set_obj_prop_name(obj, "errors", errs)?;
            }
        }
        let opts_arg = if kind == "AggregateError" { args.get(2) } else { args.get(1) };
        if let Some(&opts) = opts_arg {
            if !opts.is_nullish()
                && !opts.is_bool()
                && !opts.is_number()
                && opts.as_str_id().is_none()
                && opts.as_bigint_id().is_none()
            {
                let has_cause = self.has_own_prop_name(opts, "cause")?
                    || self.get_prop_by_name_val(opts, "cause", None)? != JsWord::UNDEFINED;
                if has_cause {
                    let cause = self.get_prop_by_name_val(opts, "cause", None)?;
                    self.set_obj_prop_name(obj, "cause", cause)?;
                    if let Some(oid) = obj.as_obj_id() {
                        let csym = self.syms.intern("cause");
                        self.set_prop_flags(oid, csym, 2);
                    }
                }
            }
        }
        Ok(obj)
    }

    pub(crate) fn alloc_error_obj(&mut self, kind: &str, args: &[JsWord]) -> Result<JsWord, JsTrap> {
        let obj = self.alloc_ctor_instance(kind)?;
        self.init_error_obj(obj, kind, args)
    }

    pub(super) fn init_image_obj(&mut self, obj: JsWord) -> Result<JsWord, JsTrap> {
        let empty = self.alloc_str(String::new());
        self.set_obj_prop_name(obj, "src", empty)?;
        self.set_obj_prop_name(obj, "width", JsWord::from_int(0))?;
        self.set_obj_prop_name(obj, "height", JsWord::from_int(0))?;
        Ok(obj)
    }

    pub(super) fn alloc_image_obj(&mut self) -> Result<JsWord, JsTrap> {
        let obj = self.alloc_obj(None)?;
        self.init_image_obj(obj)
    }

    pub(super) fn regexp_args(&self, args: &[JsWord]) -> (String, String) {
        let first = args.first().copied().filter(|&w| w != JsWord::UNDEFINED);
        let second = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED);
        if let Some(oid) = first.and_then(|w| w.as_obj_id()) {
            if let (Some(src), Some(flg_w)) = (
                self.get_obj_prop_by_name(oid, "source"),
                self.get_obj_prop_by_name(oid, "flags"),
            ) {
                let pat = self.format_word(src);
                let flg = second.map_or_else(|| self.format_word(flg_w), |w| self.format_word(w));
                return (pat, flg);
            }
        }
        let pat = first.map(|w| self.format_word(w)).unwrap_or_default();
        let flg = second.map(|w| self.format_word(w)).unwrap_or_default();
        (pat, flg)
    }

    pub(crate) fn alloc_null_proto_obj(&mut self) -> Result<JsWord, JsTrap> {
        let obj = self.alloc_obj_with_proto(None, None, false, false)?;
        self.set_obj_prop_name(obj, SENTINEL_PROTO, JsWord::NULL)?;
        Ok(obj)
    }

    pub(crate) fn unwrap_symbol_value(&self, w: JsWord) -> Option<JsWord> {
        if w.as_str_id().is_some_and(|sid| self.sym_descs.contains_key(&sid)) {
            return Some(w);
        }
        w.as_obj_id()
            .and_then(|oid| self.get_obj_prop_by_name(oid, KEY_PRIM_VAL))
            .filter(|pv| pv.as_str_id().is_some_and(|sid| self.sym_descs.contains_key(&sid)))
    }

    pub(super) fn unwrap_prim_brand(&self, w: JsWord, brand: PrimBrand) -> Result<JsWord, JsTrap> {
        let matches = |v: JsWord| match brand {
            PrimBrand::String => v.as_str_id().is_some_and(|sid| !self.sym_descs.contains_key(&sid)),
            PrimBrand::Number => v.is_number(),
            PrimBrand::Boolean => v == JsWord::TRUE || v == JsWord::FALSE,
        };
        if matches(w) {
            return Ok(w);
        }
        if let Some(pv) = w.as_obj_id().and_then(|oid| self.get_obj_prop_by_name(oid, KEY_PRIM_VAL)) {
            if matches(pv) {
                return Ok(pv);
            }
        }
        let label = match brand {
            PrimBrand::String => "String",
            PrimBrand::Number => "Number",
            PrimBrand::Boolean => "Boolean",
        };
        Err(JsTrap::TypeError(format!("{label}.prototype method requires a {label}")))
    }

    pub(crate) fn to_object_word(&mut self, arg: JsWord) -> Result<JsWord, JsTrap> {
        if !arg.is_nullish() && Self::is_non_prim(arg) {
            return Ok(arg);
        }
        if arg.is_nullish() {
            return self.alloc_obj(None);
        }
        let ctor_w = if arg.as_str_id().is_some_and(|sid| self.sym_descs.contains_key(&sid)) {
            self.find_nat_ctor_word("Symbol", |f| matches!(f, NativeFn::SymbolCtor))
        } else if arg.as_str_id().is_some() {
            self.find_nat_ctor_word("String", |f| matches!(f, NativeFn::StringCtor))
        } else if arg.is_number() {
            self.find_nat_ctor_word("Number", |f| matches!(f, NativeFn::NumberCtor))
        } else if arg == JsWord::TRUE || arg == JsWord::FALSE {
            self.find_nat_ctor_word("Boolean", |f| matches!(f, NativeFn::BooleanCtor))
        } else if arg.is_bigint() {
            self.find_nat_ctor_word("BigInt", |f| matches!(f, NativeFn::BigIntCtor))
        } else {
            None
        };
        let Some(cw) = ctor_w else {
            return self.alloc_obj(None);
        };
        let proto_oid = self.resolve_proto_prop_mut(cw)?.and_then(|w| w.as_obj_id());
        let inst = self.alloc_obj_with_proto(None, proto_oid, false, false)?;
        self.init_prim_wrapper(inst, arg)
    }

    pub(super) fn eval_string_ctor_arg(
        &mut self,
        args: &[JsWord],
        allow_symbol: bool,
        doc: Option<&mut Document>,
    ) -> Result<String, JsTrap> {
        let Some(w) = args.first().copied() else {
            return Ok(String::new());
        };
        if allow_symbol {
            if let Some(d) = w.as_str_id().and_then(|sid| self.sym_descs.get(&sid)) {
                return Ok(format!("Symbol({})", d.as_deref().unwrap_or("")));
            }
        }
        self.to_string_word(w, doc)
    }

    pub(super) fn eval_number_ctor_arg(
        &mut self,
        args: &[JsWord],
        is_construct: bool,
        mut doc: Option<&mut Document>,
    ) -> Result<f64, JsTrap> {
        let Some(mut w) = args.first().copied() else {
            return Ok(0.0);
        };
        if Self::is_non_prim(w) {
            if let Some(prim) = self.try_symbol_to_primitive(w, "number", doc.as_deref_mut())? {
                w = prim;
            } else {
                let mut conv = None;
                for method in ["valueOf", "toString"] {
                    let fn_w = self.get_prop_by_name_val(w, method, doc.as_deref_mut())?;
                    if self.is_callable_word(fn_w) {
                        let res = self.call_word(fn_w, w, &[], doc.as_deref_mut())?;
                        if !Self::is_non_prim(res) {
                            conv = Some(res);
                            break;
                        }
                    }
                }
                w = conv.ok_or_else(|| {
                    JsTrap::TypeError("Cannot convert object to primitive value".to_string())
                })?;
            }
        }
        if w.as_str_id().is_some_and(|sid| self.sym_descs.contains_key(&sid)) {
            return Err(JsTrap::TypeError(
                "Cannot convert a Symbol value to a number".to_string(),
            ));
        }
        if let Some(bid) = w.as_bigint_id() {
            if is_construct {
                return Err(JsTrap::TypeError(
                    "Cannot convert a BigInt value to a number".to_string(),
                ));
            }
            return Ok(self.bigint_val(bid) as f64);
        }
        Ok(self.to_num(w))
    }

    pub(super) fn alloc_prim_wrapper_for_ctor(
        &mut self,
        ctor: JsWord,
        nt_proto_oid: Option<u32>,
        prim: JsWord,
        alloc_site: u32,
    ) -> Result<JsWord, JsTrap> {
        let proto_oid = if let Some(p) = nt_proto_oid {
            Some(p)
        } else {
            self.resolve_proto_prop_mut(ctor)?.and_then(|w| w.as_obj_id())
        };
        let inst = self.alloc_obj_with_proto_at_site(None, proto_oid, false, false, alloc_site)?;
        self.init_prim_wrapper(inst, prim)
    }

    pub(super) fn alloc_proxy_obj(&mut self, args: &[JsWord]) -> Result<JsWord, JsTrap> {
        let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
        if !Self::is_non_prim(target) || !Self::is_non_prim(handler) {
            return Err(JsTrap::TypeError(
                "Cannot create proxy with a non-object as target or handler".to_string(),
            ));
        }
        let proxy = self.alloc_obj(None)?;
        let poid = proxy.as_obj_id().unwrap_or(0);
        self.proxy_targets.insert(poid, (target, handler));
        if let Some(o) = self.objects.get_mut(poid as usize) {
            o.ic_flags |= OBJ_IC_IS_PROXY;
        }
        Ok(proxy)
    }

    fn set_str_unit_prop(
        &mut self,
        obj: JsWord,
        oid: Option<u32>,
        idx: usize,
        unit: u16,
    ) -> Result<(), JsTrap> {
        let k = idx.to_string();
        let ch = encode_lone_surrogate(u32::from(unit));
        let cw = self.alloc_str(ch.to_string());
        self.set_obj_prop_name(obj, &k, cw)?;
        if let Some(id) = oid {
            let sym = self.syms.intern(&k);
            self.set_prop_flags(id, sym, 1 | 4);
        }
        Ok(())
    }

    pub(super) fn init_prim_wrapper(
        &mut self,
        obj: JsWord,
        prim: JsWord,
    ) -> Result<JsWord, JsTrap> {
        self.set_obj_prop_name(obj, KEY_PRIM_VAL, prim)?;
        if let Some(sid) = prim.as_str_id().filter(|id| !self.sym_descs.contains_key(id)) {
            let s = self.strings.get(sid as usize).cloned().unwrap_or_default();
            let oid = obj.as_obj_id();
            let mut idx = 0usize;
            for ch in s.chars() {
                if let Some(u) = decode_lone_surrogate(ch) {
                    self.set_str_unit_prop(obj, oid, idx, u)?;
                    idx = idx.saturating_add(1);
                } else {
                    let mut buf = [0u16; 2];
                    for &mut u in ch.encode_utf16(&mut buf) {
                        self.set_str_unit_prop(obj, oid, idx, u)?;
                        idx = idx.saturating_add(1);
                    }
                }
            }
            self.set_obj_prop_name(obj, "length", JsWord::from_num(idx as f64))?;
            if let Some(id) = oid {
                let lsym = self.syms.intern("length");
                self.set_prop_flags(id, lsym, 1 | 2 | 4);
            }
        }
        Ok(obj)
    }

    pub(crate) fn get_obj_prop_by_name(&self, oid: u32, name: &str) -> Option<JsWord> {
        self.syms.get(name).and_then(|sym| self.get_obj_slot_sym(oid, sym))
    }

    pub(crate) fn exec_regexp(
        &mut self,
        oid: u32,
        args: &[JsWord],
        return_arr: bool,
    ) -> Result<JsWord, JsTrap> {
        let (Some(src_w), Some(flg_w)) = (
            self.get_obj_prop_by_name(oid, "source"),
            self.get_obj_prop_by_name(oid, "flags"),
        ) else {
            return Err(JsTrap::TypeError(
                "RegExp.prototype method requires a RegExp".to_string(),
            ));
        };
        let pat = self.format_word(src_w);
        let flg = self.format_word(flg_w);
        let is_global = flg.contains('g') || flg.contains('y');
        let start_idx = if is_global {
            self.get_obj_prop_by_name(oid, "lastIndex")
                .map_or(0usize, |w| self.to_num(w).max(0.0) as usize)
        } else {
            0
        };
        let text = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
        let chars: Vec<char> = text.chars().collect();
        let utf16_len = string_utf16::js_str_utf16_len(&text);
        let start_char = string_utf16::js_utf16_idx_to_char_pos(&chars, start_idx);
        let obj_w = JsWord::from_obj_id(oid);
        if start_idx <= utf16_len {
            if let Some((start, end, groups, spans, group_names)) =
                regex_find_with_spans(&pat, &flg, &text, start_char)
            {
                if is_global {
                    let end_u16 = string_utf16::js_utf16_char_pos_to_utf16_idx(&chars, end);
                    self.set_obj_prop_name(obj_w, "lastIndex", JsWord::from_int(end_u16 as i32))?;
                }
                if !return_arr {
                    return Ok(JsWord::TRUE);
                }
                let sp = flg.contains('d').then_some(spans.as_slice());
                return self.build_regex_match_array(
                    &text,
                    &chars,
                    start,
                    end,
                    &groups,
                    &group_names,
                    sp,
                );
            }
        }
        if is_global {
            self.set_obj_prop_name(obj_w, "lastIndex", JsWord::from_int(0))?;
        }
        Ok(if return_arr { JsWord::NULL } else { JsWord::FALSE })
    }

    pub(crate) fn build_regex_match_array(
        &mut self,
        text: &str,
        chars: &[char],
        start: usize,
        end: usize,
        groups: &[Option<String>],
        group_names: &[(String, usize)],
        spans: Option<&[ReGroupSpan]>,
    ) -> Result<JsWord, JsTrap> {
        let to_u16 = |cpos: usize| string_utf16::js_utf16_char_pos_to_utf16_idx(chars, cpos) as i32;
        let start_u16 = to_u16(start);
        let full: String = chars.get(start..end).unwrap_or(&[]).iter().collect();
        let mut items = Vec::with_capacity(groups.len().saturating_add(1));
        items.push(self.alloc_str(full));
        for g in groups {
            items.push(match g {
                Some(s) => self.alloc_str(s.clone()),
                None => JsWord::UNDEFINED,
            });
        }
        let arr = self.alloc_arr(items)?;
        self.set_obj_prop_name(arr, "index", JsWord::from_int(start_u16))?;
        let inp_w = self.alloc_str(text.to_string());
        self.set_obj_prop_name(arr, "input", inp_w)?;
        if !group_names.is_empty() {
            let gobj = self.alloc_null_proto_obj()?;
            for (gname, gidx) in group_names {
                let gval = match groups.get(*gidx).and_then(|o| o.as_ref()) {
                    Some(s) => self.alloc_str(s.clone()),
                    None => JsWord::UNDEFINED,
                };
                self.set_obj_prop_name(gobj, gname, gval)?;
            }
            self.set_obj_prop_name(arr, "groups", gobj)?;
        }
        if let Some(spans) = spans {
            let mut idx_items = Vec::with_capacity(spans.len().saturating_add(1));
            let pair0 = vec![JsWord::from_int(start_u16), JsWord::from_int(to_u16(end))];
            idx_items.push(self.alloc_arr(pair0)?);
            for sp in spans {
                idx_items.push(match sp {
                    Some((gs, ge)) => {
                        let p = vec![JsWord::from_int(to_u16(*gs)), JsWord::from_int(to_u16(*ge))];
                        self.alloc_arr(p)?
                    }
                    None => JsWord::UNDEFINED,
                });
            }
            let idx_arr = self.alloc_arr(idx_items)?;
            if !group_names.is_empty() {
                let ig = self.alloc_null_proto_obj()?;
                for (gname, gidx) in group_names {
                    let iv = match spans.get(*gidx).copied().flatten() {
                        Some((gs, ge)) => {
                            let p = vec![
                                JsWord::from_int(to_u16(gs)),
                                JsWord::from_int(to_u16(ge)),
                            ];
                            self.alloc_arr(p)?
                        }
                        None => JsWord::UNDEFINED,
                    };
                    self.set_obj_prop_name(ig, gname, iv)?;
                }
                self.set_obj_prop_name(idx_arr, "groups", ig)?;
            }
            self.set_obj_prop_name(arr, "indices", idx_arr)?;
        }
        Ok(arr)
    }

    pub(super) fn exec_prom_comb_step(
        &mut self,
        comb_id: u32,
        idx: usize,
        is_reject: bool,
        val: JsWord,
    ) -> Result<JsWord, JsTrap> {
        enum Action {
            None,
            Resolve(u32, JsWord),
            Reject(u32, JsWord),
            ResolveArr(u32, Vec<JsWord>),
            RejectAgg(u32, Vec<JsWord>),
        }
        let settled_entry = if let Some(comb) = self.prom_combinators.get(comb_id as usize) {
            if comb.settled_out {
                return Ok(JsWord::UNDEFINED);
            }
            if comb.kind == PromCombKind::AllSettled {
                let entry = self.alloc_obj(None)?;
                let st_w = self.alloc_str(if is_reject { "rejected" } else { "fulfilled" }.to_string());
                self.set_obj_prop_name(entry, "status", st_w)?;
                let field = if is_reject { "reason" } else { "value" };
                self.set_obj_prop_name(entry, field, val)?;
                Some(entry)
            } else {
                None
            }
        } else {
            return Ok(JsWord::UNDEFINED);
        };
        let act = if let Some(comb) = self.prom_combinators.get_mut(comb_id as usize) {
            if comb.settled_out {
                Action::None
            } else {
                match (comb.kind, is_reject) {
                    (PromCombKind::All, false) => {
                        if let Some(slot) = comb.results.get_mut(idx) {
                            *slot = val;
                        }
                        comb.remaining = comb.remaining.saturating_sub(1);
                        if comb.remaining == 0 {
                            comb.settled_out = true;
                            Action::ResolveArr(comb.target_pid, std::mem::take(&mut comb.results))
                        } else {
                            Action::None
                        }
                    }
                    (PromCombKind::All, true) => {
                        comb.settled_out = true;
                        Action::Reject(comb.target_pid, val)
                    }
                    (PromCombKind::AllSettled, _) => {
                        if let Some(slot) = comb.results.get_mut(idx) {
                            *slot = settled_entry.unwrap_or(JsWord::UNDEFINED);
                        }
                        comb.remaining = comb.remaining.saturating_sub(1);
                        if comb.remaining == 0 {
                            comb.settled_out = true;
                            Action::ResolveArr(comb.target_pid, std::mem::take(&mut comb.results))
                        } else {
                            Action::None
                        }
                    }
                    (PromCombKind::Any, false) => {
                        comb.settled_out = true;
                        Action::Resolve(comb.target_pid, val)
                    }
                    (PromCombKind::Any, true) => {
                        if let Some(slot) = comb.results.get_mut(idx) {
                            *slot = val;
                        }
                        comb.remaining = comb.remaining.saturating_sub(1);
                        if comb.remaining == 0 {
                            comb.settled_out = true;
                            Action::RejectAgg(comb.target_pid, std::mem::take(&mut comb.results))
                        } else {
                            Action::None
                        }
                    }
                }
            }
        } else {
            Action::None
        };
        match act {
            Action::None => {}
            Action::Resolve(pid, v) => self.settle_promise(pid, false, v)?,
            Action::Reject(pid, r) => self.settle_promise(pid, true, r)?,
            Action::ResolveArr(pid, items) => {
                self.pin_prom(pid);
                for &w in &items {
                    self.pin_word(w);
                }
                let res = self.alloc_arr(items.clone()).and_then(|arr| self.settle_promise(pid, false, arr));
                for &w in &items {
                    self.unpin_word(w);
                }
                self.unpin_prom(pid);
                res?;
            }
            Action::RejectAgg(pid, errs) => {
                self.pin_prom(pid);
                for &w in &errs {
                    self.pin_word(w);
                }
                let res = (|| -> Result<(), JsTrap> {
                    let msg = self.alloc_str("All promises were rejected".to_string());
                    let agg = self.alloc_error_obj("AggregateError", &[msg])?;
                    let arr = self.alloc_arr(errs.clone())?;
                    self.set_obj_prop_name(agg, "errors", arr)?;
                    self.settle_promise(pid, true, agg)
                })();
                for &w in &errs {
                    self.unpin_word(w);
                }
                self.unpin_prom(pid);
                res?;
            }
        }
        Ok(JsWord::UNDEFINED)
    }
}
