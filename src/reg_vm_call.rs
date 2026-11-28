//! Register VM function/method/constructor invocation and deterministic microtask draining.

use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_intrinsics::{call_method_builtin, new_builtin_ctor};
use crate::reg_json::json_parse;
use crate::reg_vm::{is_catchable, Microtask, NativeFn, RegEventBinding, RegVm, TimerEntry};
use crate::reg_vm_ic::regex_find;
use crate::zero_js_ast::{is_forbidden_global, is_forbidden_prop, JsTrap};
use std::time::{SystemTime, UNIX_EPOCH};

const FIELDS_INIT_KEY: &str = "\x01__fields__";

fn is_obj_override(w: JsWord) -> bool {
    w.as_obj_id().is_some()
        || w.as_arr_id().is_some()
        || w.as_func_id().is_some()
        || w.as_map_id().is_some()
        || w.as_set_id().is_some()
        || w.as_u8a_id().is_some()
        || w.as_prom_id().is_some()
        || w.as_nat_id().is_some()
}

fn epoch_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

fn format_iso_ms(ms_f: f64) -> String {
    if !ms_f.is_finite() {
        return "Invalid Date".to_string();
    }
    let ms_i = ms_f.trunc() as i64;
    let total_secs = ms_i.div_euclid(1000);
    let rem_ms = ms_i.rem_euclid(1000);
    let days = total_secs.div_euclid(86_400);
    let day_secs = total_secs.rem_euclid(86_400);
    let hour = day_secs / 3600;
    let min = (day_secs % 3600) / 60;
    let sec = day_secs % 60;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = if month <= 2 { y + 1 } else { y };
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.{rem_ms:03}Z")
}

fn js_parse_int(raw: &str, radix_opt: Option<f64>) -> f64 {
    let s = raw.trim_start();
    let (neg, mut rest) = if let Some(r) = s.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (false, r)
    } else {
        (false, s)
    };
    let mut radix = radix_opt.map_or(0i32, |v| if v.is_finite() { v as i32 } else { 0 });
    if radix == 0 {
        if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
            radix = 16;
            rest = hex;
        } else {
            radix = 10;
        }
    } else if radix == 16 {
        if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
            rest = hex;
        }
    } else if !(2..=36).contains(&radix) {
        return f64::NAN;
    }
    let mut acc = 0.0f64;
    let mut count = 0usize;
    let rad_u32 = radix as u32;
    let rad_f64 = f64::from(radix);
    for ch in rest.chars() {
        let Some(d) = ch.to_digit(rad_u32) else { break; };
        acc = acc * rad_f64 + f64::from(d);
        count = count.saturating_add(1);
    }
    if count == 0 {
        return f64::NAN;
    }
    if neg { -acc } else { acc }
}

fn js_parse_float(raw: &str) -> f64 {
    let s = raw.trim_start();
    if s.starts_with("Infinity") || s.starts_with("+Infinity") {
        return f64::INFINITY;
    }
    if s.starts_with("-Infinity") {
        return f64::NEG_INFINITY;
    }
    let bytes = s.as_bytes();
    let mut i = 0usize;
    if matches!(bytes.get(i), Some(b'+' | b'-')) {
        i = i.saturating_add(1);
    }
    let mut digits = 0usize;
    while bytes.get(i).is_some_and(u8::is_ascii_digit) {
        i = i.saturating_add(1);
        digits = digits.saturating_add(1);
    }
    if bytes.get(i) == Some(&b'.') {
        i = i.saturating_add(1);
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i = i.saturating_add(1);
            digits = digits.saturating_add(1);
        }
    }
    if digits == 0 {
        return f64::NAN;
    }
    let mut end = i;
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        let mut j = i.saturating_add(1);
        if matches!(bytes.get(j), Some(b'+' | b'-')) {
            j = j.saturating_add(1);
        }
        let exp_start = j;
        while bytes.get(j).is_some_and(u8::is_ascii_digit) {
            j = j.saturating_add(1);
        }
        if j > exp_start {
            end = j;
        }
    }
    s.get(..end)
        .and_then(|sub| sub.parse::<f64>().ok())
        .unwrap_or(f64::NAN)
}

fn js_encode_uri_component(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        let keep = b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')');
        if keep {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(b >> 4)]));
            out.push(char::from(HEX[usize::from(b & 0x0F)]));
        }
    }
    out
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn js_decode_uri_component(s: &str) -> Result<String, JsTrap> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if b == b'%' {
            let hi = bytes.get(i.saturating_add(1)).copied().and_then(hex_val);
            let lo = bytes.get(i.saturating_add(2)).copied().and_then(hex_val);
            let (Some(h), Some(l)) = (hi, lo) else {
                return Err(JsTrap::TypeError("URIError: malformed URI sequence".to_string()));
            };
            out.push((h << 4) | l);
            i = i.saturating_add(3);
        } else {
            out.push(b);
            i = i.saturating_add(1);
        }
    }
    String::from_utf8(out)
        .map_err(|_| JsTrap::TypeError("URIError: invalid UTF-8 sequence".to_string()))
}

impl RegVm {
    pub(crate) fn resolve_parent_class(&self, cid: u32) -> Option<u32> {
        let parent_sym = self.classes.get(cid as usize)?.parent_name?;
        self.globals.get(&parent_sym).and_then(|w| w.as_class_id())
    }

    pub(crate) fn lookup_class_method(&self, start_cid: u32, sym: SymId) -> Option<u32> {
        let mut cur = Some(start_cid);
        for _ in 0..16 {
            let cid = cur?;
            let cls = self.classes.get(cid as usize)?;
            if let Some((_, pid)) = cls.methods.iter().find(|(s, _)| *s == sym) {
                return Some(*pid);
            }
            cur = self.resolve_parent_class(cid);
        }
        None
    }

    fn lookup_own_class_method(&self, cid: u32, name: &str) -> Option<u32> {
        let sym = self.syms.get(name)?;
        let cls = self.classes.get(cid as usize)?;
        cls.methods.iter().find(|(s, _)| *s == sym).map(|(_, pid)| *pid)
    }

    fn init_class_fields(
        &mut self,
        cid: u32,
        inst: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        if let Some(pid) = self.lookup_own_class_method(cid, FIELDS_INIT_KEY) {
            let _ = self.exec_frame(pid, inst, &[], &[], doc)?;
        }
        Ok(())
    }

    fn construct_class_in_place(
        &mut self,
        cid: u32,
        inst: JsWord,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<JsWord, JsTrap> {
        if depth > 16 {
            return Err(JsTrap::CallDepthExceeded);
        }
        let own_ctor = self.classes.get(cid as usize).and_then(|c| c.ctor_proto);
        let parent_cid = self.resolve_parent_class(cid);
        if let Some(pcid) = parent_cid {
            if let Some(pid) = own_ctor {
                let ret = self.exec_frame(pid, inst, args, &[], doc)?;
                return Ok(if is_obj_override(ret) { ret } else { inst });
            }
            let _ = self.construct_class_in_place(
                pcid,
                inst,
                args,
                doc.as_deref_mut(),
                depth.saturating_add(1),
            )?;
            self.init_class_fields(cid, inst, doc)?;
            return Ok(inst);
        }
        self.init_class_fields(cid, inst, doc.as_deref_mut())?;
        if let Some(pid) = own_ctor {
            let ret = self.exec_frame(pid, inst, args, &[], doc)?;
            if is_obj_override(ret) {
                return Ok(ret);
            }
        }
        Ok(inst)
    }

    pub(crate) fn call_super_ctor(
        &mut self,
        owner_cid: u32,
        this_val: JsWord,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        let parent_cid = self
            .resolve_parent_class(owner_cid)
            .ok_or_else(|| JsTrap::TypeError("no parent class for super()".to_string()))?;
        let _ = self.construct_class_in_place(parent_cid, this_val, args, doc.as_deref_mut(), 0)?;
        self.init_class_fields(owner_cid, this_val, doc)?;
        Ok(())
    }

    pub(crate) fn call_super_method(
        &mut self,
        owner_cid: u32,
        sym: SymId,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let parent_cid = self
            .resolve_parent_class(owner_cid)
            .ok_or_else(|| JsTrap::TypeError("no parent class for super".to_string()))?;
        let pid = self
            .lookup_class_method(parent_cid, sym)
            .ok_or_else(|| JsTrap::TypeError(format!("unknown super method {}", self.syms.resolve(sym))))?;
        self.exec_frame(pid, this_val, args, &[], doc)
    }

    fn alloc_date_obj(&mut self, args: &[JsWord]) -> Result<JsWord, JsTrap> {
        let ms = match args.first().copied() {
            None | Some(JsWord::UNDEFINED) => epoch_ms(),
            Some(w) if w.is_number() => w.to_num_lossy(),
            Some(w) => {
                let s = self.format_word(w);
                s.trim().parse::<f64>().unwrap_or_else(|_| epoch_ms())
            }
        };
        let obj = self.alloc_obj(None)?;
        let ms_w = JsWord::from_f64(ms);
        let iso_w = self.alloc_str(format_iso_ms(ms));
        let get_time = self.alloc_native(NativeFn::ConstReturn(ms_w))?;
        let value_of = self.alloc_native(NativeFn::ConstReturn(ms_w))?;
        let to_iso = self.alloc_native(NativeFn::ConstReturn(iso_w))?;
        let to_str = self.alloc_native(NativeFn::ConstReturn(iso_w))?;
        self.set_obj_prop_name(obj, "__date_ms", ms_w)?;
        self.set_obj_prop_name(obj, "getTime", get_time)?;
        self.set_obj_prop_name(obj, "valueOf", value_of)?;
        self.set_obj_prop_name(obj, "toISOString", to_iso)?;
        self.set_obj_prop_name(obj, "toString", to_str)?;
        Ok(obj)
    }

    fn alloc_error_obj(&mut self, kind: &str, args: &[JsWord]) -> Result<JsWord, JsTrap> {
        let obj = self.alloc_obj(None)?;
        let msg = args
            .first()
            .copied()
            .filter(|&w| w != JsWord::UNDEFINED)
            .map(|w| self.format_word(w))
            .unwrap_or_default();
        let name_w = self.alloc_str(kind.to_string());
        let msg_w = self.alloc_str(msg);
        let stack_w = self.alloc_str(String::new());
        self.set_obj_prop_name(obj, "name", name_w)?;
        self.set_obj_prop_name(obj, "message", msg_w)?;
        self.set_obj_prop_name(obj, "stack", stack_w)?;
        Ok(obj)
    }

    fn alloc_image_obj(&mut self) -> Result<JsWord, JsTrap> {
        let obj = self.alloc_obj(None)?;
        let empty = self.alloc_str(String::new());
        self.set_obj_prop_name(obj, "src", empty)?;
        self.set_obj_prop_name(obj, "width", JsWord::from_int(0))?;
        self.set_obj_prop_name(obj, "height", JsWord::from_int(0))?;
        Ok(obj)
    }

    fn get_obj_prop_by_name(&self, oid: u32, name: &str) -> Option<JsWord> {
        let sym = self.syms.get(name)?;
        let o = self.objects.get(oid as usize)?;
        let slot = self.shapes.lookup(o.shape, sym)?;
        o.slots.get(usize::from(slot)).copied()
    }

    fn exec_regexp(&mut self, oid: u32, args: &[JsWord], return_arr: bool) -> Result<JsWord, JsTrap> {
        let pat = self
            .get_obj_prop_by_name(oid, "source")
            .map(|w| self.format_word(w))
            .unwrap_or_default();
        let flg = self
            .get_obj_prop_by_name(oid, "flags")
            .map(|w| self.format_word(w))
            .unwrap_or_default();
        let is_global = flg.contains('g');
        let start_idx = if is_global {
            self.get_obj_prop_by_name(oid, "lastIndex")
                .map_or(0usize, |w| self.to_num(w).max(0.0) as usize)
        } else {
            0
        };
        let text = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
        let obj_w = JsWord::from_obj_id(oid);
        if let Some((start, end, groups)) = regex_find(&pat, &flg, &text, start_idx) {
            if is_global {
                let next_idx = if end == start { end.saturating_add(1) } else { end };
                self.set_obj_prop_name(obj_w, "lastIndex", JsWord::from_int(next_idx as i32))?;
            }
            if !return_arr {
                return Ok(JsWord::TRUE);
            }
            let full: String = text.chars().skip(start).take(end.saturating_sub(start)).collect();
            let mut items = Vec::with_capacity(groups.len().saturating_add(1));
            items.push(self.alloc_str(full));
            for g in groups {
                match g {
                    Some(s) => items.push(self.alloc_str(s)),
                    None => items.push(JsWord::UNDEFINED),
                }
            }
            return self.alloc_arr(items);
        }
        if is_global {
            self.set_obj_prop_name(obj_w, "lastIndex", JsWord::from_int(0))?;
        }
        Ok(if return_arr { JsWord::NULL } else { JsWord::FALSE })
    }

    pub(crate) fn call_word(
        &mut self,
        callee: JsWord,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if let Some(fid) = callee.as_func_id() {
            let cl = self
                .closures
                .get(fid as usize)
                .cloned()
                .ok_or_else(|| JsTrap::TypeError("bad func".to_string()))?;
            return self.exec_frame(cl.proto_id, this_val, args, &cl.upvals, doc);
        }
        if let Some(nid) = callee.as_nat_id() {
            let nf = self
                .native_fns
                .get(nid as usize)
                .cloned()
                .ok_or_else(|| JsTrap::TypeError("bad native fn".to_string()))?;
            return match nf {
                NativeFn::PromiseResolve(pid) => {
                    let v = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    self.settle_promise(pid, false, v)?;
                    Ok(JsWord::UNDEFINED)
                }
                NativeFn::PromiseReject(pid) => {
                    let v = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    self.settle_promise(pid, true, v)?;
                    Ok(JsWord::UNDEFINED)
                }
                NativeFn::RespText(sid) => self.make_resolved_promise(JsWord::from_str_id(sid)),
                NativeFn::RespJson(sid) => {
                    let body = self.strings.get(sid as usize).cloned().unwrap_or_default();
                    let parsed = json_parse(self, &body)?;
                    self.make_resolved_promise(parsed)
                }
                NativeFn::DateCtor => Ok(self.alloc_str(format_iso_ms(epoch_ms()))),
                NativeFn::ErrorCtor(kind) => self.alloc_error_obj(kind, args),
                NativeFn::ImageCtor => self.alloc_image_obj(),
                NativeFn::RegExpCtor => {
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
                    self.alloc_regexp(&pat, &flg)
                }
                NativeFn::StringCtor => {
                    let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                    Ok(self.alloc_str(s))
                }
                NativeFn::NumberCtor => {
                    let n = args.first().map_or(0.0, |&w| self.to_num(w));
                    Ok(JsWord::from_num(n))
                }
                NativeFn::BooleanCtor => {
                    let b = args.first().is_some_and(|&w| self.is_truthy(w));
                    Ok(JsWord::from_bool(b))
                }
                NativeFn::IsNaN => {
                    let is_n = args.first().is_none_or(|&w| self.to_num(w).is_nan());
                    Ok(JsWord::from_bool(is_n))
                }
                NativeFn::IsFinite => {
                    let is_f = args.first().is_some_and(|&w| self.to_num(w).is_finite());
                    Ok(JsWord::from_bool(is_f))
                }
                NativeFn::ParseInt => {
                    let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                    let rad = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map(|w| self.to_num(w));
                    Ok(JsWord::from_num(js_parse_int(&s, rad)))
                }
                NativeFn::ParseFloat => {
                    let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                    Ok(JsWord::from_num(js_parse_float(&s)))
                }
                NativeFn::EncodeUriComponent => {
                    let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                    Ok(self.alloc_str(js_encode_uri_component(&s)))
                }
                NativeFn::DecodeUriComponent => {
                    let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                    let dec = js_decode_uri_component(&s)?;
                    Ok(self.alloc_str(dec))
                }
                NativeFn::Noop => Ok(JsWord::UNDEFINED),
                NativeFn::ConstReturn(w) => Ok(w),
                NativeFn::RegExpTest(oid) => self.exec_regexp(oid, args, false),
                NativeFn::RegExpExec(oid) => self.exec_regexp(oid, args, true),
                NativeFn::BoundFn { func, this_val: bound_this, bound_args } => {
                    let mut combined = bound_args;
                    combined.extend_from_slice(args);
                    self.call_word(func, bound_this, &combined, doc)
                }
            };
        }
        if let Some(host) = callee.as_host() {
            return match host {
                HostBuiltin::BlindFetch => crate::reg_intrinsics_std::eval_reg_fetch(self, args),
                HostBuiltin::Fetch => crate::reg_intrinsics_std::eval_reg_fetch_async(self, args),
                HostBuiltin::SetTimeout => {
                    let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let delay_ms = args.get(1).map_or(0u64, |&w| self.to_num(w).max(0.0) as u64);
                    let seq = self.next_timer_seq;
                    self.next_timer_seq = self.next_timer_seq.saturating_add(1);
                    self.timers.push(TimerEntry { delay_ms, seq, cb });
                    Ok(JsWord::from_int(seq as i32))
                }
                HostBuiltin::QueueMicrotask => {
                    let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    self.microtasks.push_back(Microtask {
                        cb: Some(cb),
                        arg: JsWord::UNDEFINED,
                        is_reject: false,
                        target_prom: None,
                    });
                    Ok(JsWord::UNDEFINED)
                }
                _ => Err(JsTrap::TypeError(format!("not callable: {}", self.format_word(callee)))),
            };
        }
        if callee.as_obj_id().is_some() {
            return call_method_builtin(self, callee, "__call__", args, doc);
        }
        Err(JsTrap::TypeError(format!("not callable: {}", self.format_word(callee))))
    }

    pub(crate) fn call_method_sym(
        &mut self,
        recv: JsWord,
        sym: SymId,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if let Some(oid) = recv.as_obj_id() {
            if let Some(o) = self.objects.get(oid as usize) {
                if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                    let f = o.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED);
                    return self.call_word(f, recv, args, doc);
                }
                if let Some(cid) = o.class_id {
                    if let Some(pid) = self.lookup_class_method(cid, sym) {
                        return self.exec_frame(pid, recv, args, &[], doc);
                    }
                }
            }
        }
        if recv.as_func_id().is_some() || recv.as_nat_id().is_some() {
            let name = self.syms.resolve(sym).to_string();
            match name.as_str() {
                "call" => {
                    let this_arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let rest = args.get(1..).unwrap_or(&[]);
                    return self.call_word(recv, this_arg, rest, doc);
                }
                "apply" => {
                    let this_arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let arr_args = args
                        .get(1)
                        .and_then(|&w| w.as_arr_id())
                        .and_then(|aid| self.arrays.get(aid as usize).cloned())
                        .unwrap_or_default();
                    return self.call_word(recv, this_arg, &arr_args, doc);
                }
                "bind" => {
                    let this_arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let bound_args = args.get(1..).unwrap_or(&[]).to_vec();
                    return self.alloc_native(NativeFn::BoundFn {
                        func: recv,
                        this_val: this_arg,
                        bound_args,
                    });
                }
                _ => {}
            }
            if let Some(nid) = recv.as_nat_id() {
                match self.native_fns.get(nid as usize) {
                    Some(NativeFn::DateCtor) if name == "now" => {
                        return Ok(JsWord::from_num(epoch_ms()));
                    }
                    Some(NativeFn::NumberCtor) => match name.as_str() {
                        "isNaN" => {
                            let res = args.first().and_then(|&w| w.as_f64()).is_some_and(f64::is_nan);
                            return Ok(JsWord::from_bool(res));
                        }
                        "isFinite" => {
                            let res = args.first().and_then(|&w| w.as_f64()).is_some_and(f64::is_finite);
                            return Ok(JsWord::from_bool(res));
                        }
                        "isInteger" => {
                            let res = args
                                .first()
                                .and_then(|&w| w.as_f64())
                                .is_some_and(|n| n.is_finite() && n.fract() == 0.0);
                            return Ok(JsWord::from_bool(res));
                        }
                        "parseInt" => {
                            let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                            let rad = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map(|w| self.to_num(w));
                            return Ok(JsWord::from_num(js_parse_int(&s, rad)));
                        }
                        "parseFloat" => {
                            let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                            return Ok(JsWord::from_num(js_parse_float(&s)));
                        }
                        _ => {}
                    },
                    Some(NativeFn::StringCtor) if name == "fromCharCode" => {
                        let mut out = String::with_capacity(args.len());
                        for &w in args {
                            let code = (self.to_num(w) as u32) & 0xFFFF;
                            if let Some(ch) = char::from_u32(code) {
                                out.push(ch);
                            }
                        }
                        return Ok(self.alloc_str(out));
                    }
                    _ => {}
                }
            }
        }
        if recv.as_host() == Some(HostBuiltin::Window) {
            let name = self.syms.resolve(sym).to_string();
            if is_forbidden_prop(&name) { return Err(JsTrap::PrototypePollutionBlocked); }
            if is_forbidden_global(&name) { return Err(JsTrap::DynamicCodeForbidden); }
            if name == "addEventListener" {
                let ev = args.first().map(|&w| self.format_word(w)).unwrap_or_default().to_ascii_lowercase();
                if let Some(&h) = args.get(1) {
                    let root = doc.as_deref().map_or(0, |d| d.root);
                    self.listeners.push(RegEventBinding { node_id: root, event: ev, handler: h });
                }
                return Ok(JsWord::TRUE);
            }
            if name == "removeEventListener" {
                return Ok(JsWord::UNDEFINED);
            }
            if let Some(&f) = self.globals.get(&sym) {
                return self.call_word(f, recv, args, doc);
            }
            return call_method_builtin(self, recv, &name, args, doc);
        }
        let name = self.syms.resolve(sym).to_string();
        call_method_builtin(self, recv, &name, args, doc)
    }

    pub(crate) fn new_call(
        &mut self,
        ctor: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if let Some(fid) = ctor.as_func_id() {
            let cl = self
                .closures
                .get(fid as usize)
                .cloned()
                .ok_or_else(|| JsTrap::TypeError("bad func".to_string()))?;
            let inst = self.alloc_obj(None)?;
            let ret = self.exec_frame(cl.proto_id, inst, args, &cl.upvals, doc)?;
            return Ok(if is_obj_override(ret) { ret } else { inst });
        }
        if let Some(cid) = ctor.as_class_id() {
            let inst = self.alloc_obj(Some(cid))?;
            return self.construct_class_in_place(cid, inst, args, doc, 0);
        }
        if let Some(nid) = ctor.as_nat_id() {
            let nf = self
                .native_fns
                .get(nid as usize)
                .cloned()
                .ok_or_else(|| JsTrap::TypeError("bad native ctor".to_string()))?;
            return match nf {
                NativeFn::DateCtor => self.alloc_date_obj(args),
                NativeFn::ErrorCtor(kind) => self.alloc_error_obj(kind, args),
                NativeFn::ImageCtor => self.alloc_image_obj(),
                NativeFn::RegExpCtor => {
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
                    self.alloc_regexp(&pat, &flg)
                }
                NativeFn::StringCtor => {
                    let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                    Ok(self.alloc_str(s))
                }
                NativeFn::NumberCtor => {
                    let n = args.first().map_or(0.0, |&w| self.to_num(w));
                    Ok(JsWord::from_num(n))
                }
                NativeFn::BooleanCtor => {
                    let b = args.first().is_some_and(|&w| self.is_truthy(w));
                    Ok(JsWord::from_bool(b))
                }
                NativeFn::BoundFn { func, bound_args, .. } => {
                    let mut combined = bound_args;
                    combined.extend_from_slice(args);
                    self.new_call(func, &combined, doc)
                }
                _ => Err(JsTrap::TypeError("not a constructor".to_string())),
            };
        }
        if let Some(host) = ctor.as_host() {
            return new_builtin_ctor(self, host, args, doc);
        }
        if ctor.as_obj_id().is_some() {
            return call_method_builtin(self, ctor, "__new__", args, doc);
        }
        Err(JsTrap::TypeError("not a constructor".to_string()))
    }

    pub(crate) fn drain_microtasks(&mut self, mut doc: Option<&mut Document>) -> Result<(), JsTrap> {
        let mut guard: usize = 0;
        loop {
            while let Some(task) = self.microtasks.pop_front() {
                guard = guard.saturating_add(1);
                self.fuel_used = self.fuel_used.saturating_add(1);
                if guard > 4_096 || self.fuel_used >= self.policy.max_fuel {
                    return Err(JsTrap::FuelExhausted);
                }
                if let Some(cb) = task.cb {
                    self.last_exc = JsWord::UNDEFINED;
                    match self.call_word(cb, JsWord::UNDEFINED, &[task.arg], doc.as_deref_mut()) {
                        Ok(out) => {
                            if let Some(tp) = task.target_prom {
                                self.settle_promise(tp, false, out)?;
                            }
                        }
                        Err(trap) => {
                            if is_catchable(&trap) {
                                if let Some(tp) = task.target_prom {
                                    let err_w = if self.last_exc != JsWord::UNDEFINED {
                                        self.last_exc
                                    } else {
                                        self.alloc_str(format!("{trap:?}"))
                                    };
                                    self.settle_promise(tp, true, err_w)?;
                                    continue;
                                }
                            }
                            return Err(trap);
                        }
                    }
                } else if let Some(tp) = task.target_prom {
                    self.settle_promise(tp, task.is_reject, task.arg)?;
                }
            }
            if self.timers.is_empty() {
                break;
            }
            let best_idx = self
                .timers
                .iter()
                .enumerate()
                .min_by_key(|(_, t)| (t.delay_ms, t.seq))
                .map(|(i, _)| i)
                .unwrap_or(0);
            let timer = self.timers.remove(best_idx);
            guard = guard.saturating_add(1);
            self.fuel_used = self.fuel_used.saturating_add(1);
            if guard > 4_096 || self.fuel_used >= self.policy.max_fuel {
                return Err(JsTrap::FuelExhausted);
            }
            let _ = self.call_word(timer.cb, JsWord::UNDEFINED, &[], doc.as_deref_mut())?;
        }
        Ok(())
    }
}
