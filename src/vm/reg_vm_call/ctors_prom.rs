use crate::constants::vm_sentinels::KEY_PRIM_VAL;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::{
    NativeFn, PromCombKind, RegVm,
};
use crate::reg_vm_ic::regex_find_detailed;
use crate::zero_js_ast::JsTrap;
use super::parse_date_uri::*;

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
        let msg = args
            .first()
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
        let pat = args
            .first()
            .copied()
            .filter(|&w| w != JsWord::UNDEFINED)
            .map(|w| self.format_word(w))
            .unwrap_or_default();
        let flg = args
            .get(1)
            .copied()
            .filter(|&w| w != JsWord::UNDEFINED)
            .map(|w| self.format_word(w))
            .unwrap_or_default();
        (pat, flg)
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
        Ok(proxy)
    }

    pub(super) fn init_prim_wrapper(
        &mut self,
        obj: JsWord,
        prim: JsWord,
    ) -> Result<JsWord, JsTrap> {
        let val_fn = self.alloc_native(NativeFn::ConstReturn(prim))?;
        let str_w = self.alloc_str(self.format_word(prim));
        let str_fn = self.alloc_native(NativeFn::ConstReturn(str_w))?;
        self.set_obj_prop_name(obj, KEY_PRIM_VAL, prim)?;
        self.set_obj_prop_name(obj, "valueOf", val_fn)?;
        self.set_obj_prop_name(obj, "toString", str_fn)?;
        Ok(obj)
    }

    pub(crate) fn get_obj_prop_by_name(&self, oid: u32, name: &str) -> Option<JsWord> {
        self.syms.get(name).and_then(|sym| self.get_obj_slot_sym(oid, sym))
    }

    pub(super) fn exec_regexp(
        &mut self,
        oid: u32,
        args: &[JsWord],
        return_arr: bool,
    ) -> Result<JsWord, JsTrap> {
        let pat = self
            .get_obj_prop_by_name(oid, "source")
            .map(|w| self.format_word(w))
            .unwrap_or_default();
        let flg = self
            .get_obj_prop_by_name(oid, "flags")
            .map(|w| self.format_word(w))
            .unwrap_or_default();
        let is_global = flg.contains('g') || flg.contains('y');
        let start_idx = if is_global {
            self.get_obj_prop_by_name(oid, "lastIndex")
                .map_or(0usize, |w| self.to_num(w).max(0.0) as usize)
        } else {
            0
        };
        let text = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
        let obj_w = JsWord::from_obj_id(oid);
        if let Some((start, end, groups, group_names)) = regex_find_detailed(&pat, &flg, &text, start_idx) {
            if is_global {
                let next_idx = if end == start { end.saturating_add(1) } else { end };
                self.set_obj_prop_name(obj_w, "lastIndex", JsWord::from_int(next_idx as i32))?;
            }
            if !return_arr {
                return Ok(JsWord::TRUE);
            }
            let chars: Vec<char> = text.chars().collect();
            return self.build_regex_match_array(&text, &chars, start, end, &groups, &group_names);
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
    ) -> Result<JsWord, JsTrap> {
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
        self.set_obj_prop_name(arr, "index", JsWord::from_int(start as i32))?;
        let inp_w = self.alloc_str(text.to_string());
        self.set_obj_prop_name(arr, "input", inp_w)?;
        if !group_names.is_empty() {
            let gobj = self.alloc_obj(None)?;
            for (gname, gidx) in group_names {
                let gval = match groups.get(*gidx).and_then(|o| o.as_ref()) {
                    Some(s) => self.alloc_str(s.clone()),
                    None => JsWord::UNDEFINED,
                };
                self.set_obj_prop_name(gobj, gname, gval)?;
            }
            self.set_obj_prop_name(arr, "groups", gobj)?;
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
                let arr = self.alloc_arr(items)?;
                self.settle_promise(pid, false, arr)?;
            }
            Action::RejectAgg(pid, errs) => {
                let msg = self.alloc_str("All promises were rejected".to_string());
                let agg = self.alloc_error_obj("AggregateError", &[msg])?;
                let arr = self.alloc_arr(errs)?;
                self.set_obj_prop_name(agg, "errors", arr)?;
                self.settle_promise(pid, true, agg)?;
            }
        }
        Ok(JsWord::UNDEFINED)
    }
}
