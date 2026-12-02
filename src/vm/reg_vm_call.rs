//! Register VM function/method/constructor invocation and deterministic microtask draining.

use crate::constants::codec_util::{
    encode_percent, format_iso_ms, format_utc_ms, hex_val, is_uri_component_safe, is_uri_safe,
    ms_to_utc_parts,
};
use crate::constants::vm_sentinels::{
    CLS_ELEMENT, CLS_NODE, KEY_CLASS_FIELDS, KEY_ITER_DONE, KEY_ITER_IDX, KEY_ITER_ITEMS,
    KEY_PRIM_VAL, PREFIX_GET, PREFIX_HTML, PREFIX_PROP, PREFIX_SYM, PREFIX_SYM_FOR, SENTINEL_CHAR,
    SENTINEL_PROTO, SLOT_HIGH_BIT, U31_MAX,
};
use crate::constants::webapi::{DAYS, KEY_ABORT_LISTENERS, MONTHS, REFLECT_METHODS};
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_intrinsics::{call_method_builtin, call_method_builtin_native, new_builtin_ctor};
use crate::reg_intrinsics_std::{coll_live_pairs, ht_delete, ht_lookup, ht_upsert};
use crate::reg_json::json_parse;
use crate::reg_vm::{
    is_catchable, BuiltInProtoKind, Microtask, NativeFn, PromCombKind, RegVm,
    TimerEntry,
};
use crate::reg_vm_ic::regex_find_detailed;
use crate::zero_js_ast::{is_forbidden_global, JsTrap};
use std::borrow::Cow;
use std::time::{SystemTime, UNIX_EPOCH};

const FIELDS_INIT_KEY: &str = KEY_CLASS_FIELDS;

fn is_obj_override(w: JsWord) -> bool {
    w.as_obj_id().is_some()
        || w.as_elem_id().is_some()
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

fn time_clip(ms: f64) -> f64 {
    if !ms.is_finite() || ms.abs() > 8.64e15 {
        f64::NAN
    } else if ms == 0.0 {
        0.0
    } else {
        ms.trunc()
    }
}

fn civil_parts_to_ms_raw(mut y: i64, m0: i64, day: f64, hour: f64, min: f64, sec: f64, ms: f64) -> f64 {
    if !(day.is_finite() && hour.is_finite() && min.is_finite() && sec.is_finite() && ms.is_finite()) {
        return f64::NAN;
    }
    if day.abs() > 1e12 || hour.abs() > 1e12 || min.abs() > 1e12 || sec.abs() > 1e12 || ms.abs() > 8.65e15 {
        return f64::NAN;
    }
    y = y.saturating_add(m0.div_euclid(12));
    let m = (m0.rem_euclid(12) + 1) as u64;
    let y_adj = y - i64::from(m <= 2);
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = (y_adj - era * 400) as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + (doe as i64) - 719_468 + (day.trunc() as i64 - 1);
    time_clip(
        (days as f64) * 86_400_000.0
            + hour.trunc() * 3_600_000.0
            + min.trunc() * 60_000.0
            + sec.trunc() * 1_000.0
            + ms.trunc(),
    )
}

fn civil_parts_to_ms(mut y: i64, m0: i64, day: f64, hour: f64, min: f64, sec: f64, ms: f64) -> f64 {
    if (0..=99).contains(&y) {
        y += 1900;
    }
    civil_parts_to_ms_raw(y, m0, day, hour, min, sec, ms)
}

fn date_parts_to_ms(vm: &RegVm, args: &[JsWord]) -> f64 {
    let Some(&a0) = args.first() else { return f64::NAN; };
    let raw_y = vm.to_num(a0);
    let raw_m = args.get(1).map_or(0.0, |&w| vm.to_num(w));
    if !raw_y.is_finite() || !raw_m.is_finite() {
        return f64::NAN;
    }
    let y = raw_y.trunc() as i64;
    let m0 = raw_m.trunc() as i64;
    let day = args.get(2).map_or(1.0, |&w| vm.to_num(w));
    let hour = args.get(3).map_or(0.0, |&w| vm.to_num(w));
    let min = args.get(4).map_or(0.0, |&w| vm.to_num(w));
    let sec = args.get(5).map_or(0.0, |&w| vm.to_num(w));
    let ms = args.get(6).map_or(0.0, |&w| vm.to_num(w));
    civil_parts_to_ms(y, m0, day, hour, min, sec, ms)
}

fn parse_date_ms(raw: &str) -> f64 {
    let s = raw.trim();
    if s.is_empty() {
        return f64::NAN;
    }
    if let Ok(n) = s.parse::<f64>() {
        return n;
    }
    let (date_part, time_part) = match s.find(['T', 't', ' ']) {
        Some(idx) => (&s[..idx], Some(&s[idx + 1..])),
        None => (s, None),
    };
    let mut d_it = date_part.split('-');
    let Some(y_str) = d_it.next() else { return f64::NAN; };
    let Ok(year) = y_str.parse::<i64>() else { return f64::NAN; };
    let month: i64 = match d_it.next() {
        Some(ms) => match ms.parse::<i64>() {
            Ok(v) if (1..=12).contains(&v) => v,
            _ => return f64::NAN,
        },
        None => 1,
    };
    let day: f64 = match d_it.next() {
        Some(ds) => match ds.parse::<u32>() {
            Ok(v) if (1..=31).contains(&v) => f64::from(v),
            _ => return f64::NAN,
        },
        None => 1.0,
    };
    let mut hour = 0.0;
    let mut min = 0.0;
    let mut sec = 0.0;
    let mut ms = 0.0;
    let mut tz_offset_ms = 0.0;
    if let Some(mut tp) = time_part {
        if let Some(stripped) = tp.strip_suffix('Z').or_else(|| tp.strip_suffix('z')) {
            tp = stripped;
        } else if let Some(pos) = tp.rfind(['+', '-']).filter(|&p| p > 0) {
            let sign = if tp.as_bytes().get(pos) == Some(&b'-') { -1.0 } else { 1.0 };
            let off_str = &tp[pos + 1..];
            tp = &tp[..pos];
            let (oh, om) = if let Some((h, m)) = off_str.split_once(':') {
                (h.parse::<f64>().unwrap_or(0.0), m.parse::<f64>().unwrap_or(0.0))
            } else if off_str.len() == 4 {
                (
                    off_str[..2].parse::<f64>().unwrap_or(0.0),
                    off_str[2..].parse::<f64>().unwrap_or(0.0),
                )
            } else {
                (off_str.parse::<f64>().unwrap_or(0.0), 0.0)
            };
            tz_offset_ms = sign * (oh * 3_600_000.0 + om * 60_000.0);
        }
        let mut t_it = tp.split(':');
        hour = t_it.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        min = t_it.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        if let Some(sec_s) = t_it.next() {
            if let Some((ss, ms_s)) = sec_s.split_once('.') {
                sec = ss.parse::<f64>().unwrap_or(0.0);
                let mut padded = ms_s.chars().take(3).collect::<String>();
                while padded.len() < 3 {
                    padded.push('0');
                }
                ms = padded.parse::<f64>().unwrap_or(0.0);
            } else {
                sec = sec_s.parse::<f64>().unwrap_or(0.0);
            }
        }
    }
    let y_fix = if (0..=99).contains(&year) { year } else { year };
    let y_adj = y_fix - i64::from(month <= 2);
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = (y_adj - era * 400) as u64;
    let m_u = month as u64;
    let doy = (153 * (if m_u > 2 { m_u - 3 } else { m_u + 9 }) + 2) / 5;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + (doe as i64) - 719_468 + (day as i64 - 1);
    (days as f64) * 86_400_000.0
        + hour * 3_600_000.0
        + min * 60_000.0
        + sec * 1_000.0
        + ms
        - tz_offset_ms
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
    encode_percent(s, is_uri_component_safe, false)
}

fn js_encode_uri(s: &str) -> String {
    encode_percent(s, is_uri_safe, false)
}

fn js_decode_uri_inner(s: &str, preserve_reserved: bool) -> Result<String, JsTrap> {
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
            let decoded = (h << 4) | l;
            if preserve_reserved
                && matches!(
                    decoded,
                    b';' | b'/' | b'?' | b':' | b'@' | b'&' | b'=' | b'+' | b'$' | b',' | b'#'
                )
            {
                if let Some(sl) = bytes.get(i..i + 3) {
                    out.extend_from_slice(sl);
                }
            } else {
                out.push(decoded);
            }
            i = i.saturating_add(3);
        } else {
            out.push(b);
            i = i.saturating_add(1);
        }
    }
    String::from_utf8(out)
        .map_err(|_| JsTrap::TypeError("URIError: invalid UTF-8 sequence".to_string()))
}

fn js_decode_uri_component(s: &str) -> Result<String, JsTrap> {
    js_decode_uri_inner(s, false)
}

fn js_decode_uri(s: &str) -> Result<String, JsTrap> {
    js_decode_uri_inner(s, true)
}

fn is_escape_safe(cu: u16) -> bool {
    cu < 128
        && ((cu as u8).is_ascii_alphanumeric()
            || matches!(cu as u8, b'@' | b'*' | b'_' | b'+' | b'-' | b'.' | b'/'))
}

fn js_escape(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len());
    for cu in s.encode_utf16() {
        if is_escape_safe(cu) {
            out.push(char::from(cu as u8));
        } else if cu < 256 {
            out.push('%');
            out.push(char::from(HEX[((cu >> 4) & 0xF) as usize]));
            out.push(char::from(HEX[(cu & 0xF) as usize]));
        } else {
            out.push_str("%u");
            out.push(char::from(HEX[((cu >> 12) & 0xF) as usize]));
            out.push(char::from(HEX[((cu >> 8) & 0xF) as usize]));
            out.push(char::from(HEX[((cu >> 4) & 0xF) as usize]));
            out.push(char::from(HEX[(cu & 0xF) as usize]));
        }
    }
    out
}

fn js_unescape(s: &str) -> String {
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut out: Vec<u16> = Vec::with_capacity(units.len());
    let mut i = 0usize;
    let hex_u16 = |u: u16| -> Option<u16> {
        u8::try_from(u).ok().and_then(hex_val).map(u16::from)
    };
    while i < units.len() {
        if units[i] == u16::from(b'%') {
            if i.saturating_add(5) < units.len() && units[i + 1] == u16::from(b'u') {
                if let (Some(h0), Some(h1), Some(h2), Some(h3)) = (
                    hex_u16(units[i + 2]),
                    hex_u16(units[i + 3]),
                    hex_u16(units[i + 4]),
                    hex_u16(units[i + 5]),
                ) {
                    out.push((h0 << 12) | (h1 << 8) | (h2 << 4) | h3);
                    i = i.saturating_add(6);
                    continue;
                }
            }
            if i.saturating_add(2) < units.len() {
                if let (Some(hi), Some(lo)) = (hex_u16(units[i + 1]), hex_u16(units[i + 2])) {
                    out.push((hi << 4) | lo);
                    i = i.saturating_add(3);
                    continue;
                }
            }
        }
        out.push(units[i]);
        i = i.saturating_add(1);
    }
    String::from_utf16_lossy(&out)
}

fn is_callable_host(h: HostBuiltin) -> bool {
    matches!(
        h,
        HostBuiltin::Fetch
            | HostBuiltin::BlindFetch
            | HostBuiltin::SetTimeout
            | HostBuiltin::QueueMicrotask
            | HostBuiltin::Object
            | HostBuiltin::Array
            | HostBuiltin::Promise
            | HostBuiltin::MapCtor
            | HostBuiltin::SetCtor
            | HostBuiltin::Uint8ArrayCtor
    )
}

pub(crate) enum ClassStaticLookup {
    Prop(JsWord),
    Method(u32),
}

impl RegVm {
    pub(crate) fn unwrap_bound_target_ro(&self, mut w: JsWord) -> JsWord {
        for _ in 0..16 {
            if let Some(nid) = w.as_nat_id() {
                if let Some(NativeFn::BoundFn { func, .. }) = self.native_fns.get(nid as usize) {
                    w = *func;
                    continue;
                }
            }
            break;
        }
        w
    }

    fn unwrap_bound_ctor<'a>(&self, mut ctor: JsWord, args: &'a [JsWord]) -> (JsWord, Cow<'a, [JsWord]>) {
        let mut chunks: Vec<Vec<JsWord>> = Vec::new();
        for _ in 0..16 {
            if let Some(nid) = ctor.as_nat_id() {
                if let Some(NativeFn::BoundFn { func, bound_args, .. }) = self.native_fns.get(nid as usize) {
                    chunks.push(bound_args.clone());
                    ctor = *func;
                    continue;
                }
            }
            break;
        }
        if chunks.is_empty() {
            return (ctor, Cow::Borrowed(args));
        }
        let mut combined = Vec::new();
        for chunk in chunks.iter().rev() {
            combined.extend_from_slice(chunk);
        }
        combined.extend_from_slice(args);
        (ctor, Cow::Owned(combined))
    }

    pub(crate) fn resolve_parent_word(&self, cid: u32) -> Option<JsWord> {
        if let Some(&w) = self.class_parents.get(&cid) {
            return Some(w);
        }
        let parent_sym = self.classes.get(cid as usize)?.parent_name?;
        self.globals.get(&parent_sym).copied()
    }

    pub(crate) fn resolve_parent_class(&self, cid: u32) -> Option<u32> {
        self.resolve_parent_word(cid)
            .map(|w| self.unwrap_bound_target_ro(w))
            .and_then(|w| w.as_class_id())
    }

    pub(crate) fn lookup_class_method(&self, start_cid: u32, sym: SymId) -> Option<u32> {
        let mut cur = Some(start_cid);
        for _ in 0..64 {
            let cid = cur?;
            let cls = self.classes.get(cid as usize)?;
            if let Some((_, pid)) = cls.methods.iter().find(|(s, _)| *s == sym) {
                return Some(*pid);
            }
            cur = self.resolve_parent_class(cid);
        }
        None
    }

    pub(crate) fn lookup_class_static_prop(&self, start_cid: u32, sym: SymId) -> Option<ClassStaticLookup> {
        let mut cur = Some(JsWord::from_class_id(start_cid));
        for _ in 0..64 {
            let w = cur?;
            if let Some(oid) = self.get_callable_props_oid(w) {
                if let Some(o) = self.objects.get(oid as usize) {
                    if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                        let v = o.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED);
                        return Some(ClassStaticLookup::Prop(v));
                    }
                }
            }
            let Some(cid) = w.as_class_id() else {
                break;
            };
            let cls = self.classes.get(cid as usize)?;
            if let Some((_, pid)) = cls.static_methods.iter().find(|(s, _)| *s == sym) {
                return Some(ClassStaticLookup::Method(*pid));
            }
            cur = self.resolve_parent_word(cid).map(|pw| self.unwrap_bound_target_ro(pw));
        }
        None
    }

    pub(crate) fn lookup_own_class_sym(&self, cid: u32, sym: SymId, is_static: bool) -> Option<u32> {
        let cls = self.classes.get(cid as usize)?;
        let table = if is_static { &cls.static_methods } else { &cls.methods };
        table.iter().find(|(s, _)| *s == sym).map(|(_, pid)| *pid)
    }

    fn lookup_own_class_method(&self, cid: u32, name: &str) -> Option<u32> {
        self.syms.get(name).and_then(|sym| self.lookup_own_class_sym(cid, sym, false))
    }

    pub(crate) fn exec_class_frame(
        &mut self,
        pid: u32,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let ups = self.class_proto_upvals.get(&pid).cloned().unwrap_or_default();
        self.exec_frame(pid, this_val, args, &ups, doc)
    }

    fn init_class_fields(
        &mut self,
        cid: u32,
        inst: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<(), JsTrap> {
        if let Some(pid) = self.lookup_own_class_method(cid, FIELDS_INIT_KEY) {
            let _ = self.exec_class_frame(pid, inst, &[], doc)?;
        }
        Ok(())
    }

    fn construct_parent_in_place(
        &mut self,
        parent_w: JsWord,
        inst: JsWord,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<JsWord, JsTrap> {
        if depth > 16 {
            return Err(JsTrap::CallDepthExceeded);
        }
        if parent_w == JsWord::NULL {
            return Err(JsTrap::TypeError("cannot call super() when extending null".to_string()));
        }
        let (target, eff_args) = self.unwrap_bound_ctor(parent_w, args);
        if let Some(pcid) = target.as_class_id() {
            return self.construct_class_in_place(pcid, inst, &eff_args, doc, depth.saturating_add(1));
        }
        if let Some(pfid) = target.as_func_id() {
            let cl = self
                .closures
                .get(pfid as usize)
                .cloned()
                .ok_or_else(|| JsTrap::TypeError("bad parent constructor".to_string()))?;
            let ret = self.exec_frame(cl.proto_id, inst, &eff_args, &cl.upvals, doc)?;
            return Ok(if is_obj_override(ret) { ret } else { inst });
        }
        if let Some(nid) = target.as_nat_id() {
            let nf = self
                .native_fns
                .get(nid as usize)
                .cloned()
                .ok_or_else(|| JsTrap::TypeError("bad native parent constructor".to_string()))?;
            return match nf {
                NativeFn::ErrorCtor(kind) => self.init_error_obj(inst, kind, &eff_args),
                NativeFn::DateCtor => self.init_date_obj(inst, &eff_args),
                NativeFn::ImageCtor => self.init_image_obj(inst),
                NativeFn::RegExpCtor => {
                    let (pat, flg) = self.regexp_args(&eff_args);
                    self.init_regexp_obj(inst, &pat, &flg)
                }
                NativeFn::ProxyCtor => self.alloc_proxy_obj(&eff_args),
                NativeFn::StringCtor => {
                    let s = self.eval_string_ctor_arg(&eff_args, false, doc)?;
                    let sw = self.alloc_str(s);
                    self.init_prim_wrapper(inst, sw)
                }
                NativeFn::NumberCtor => {
                    let n = match eff_args.first().copied() {
                        Some(w) => {
                            let pw = self.try_symbol_to_primitive(w, "number", doc.as_deref_mut())?.unwrap_or(w);
                            self.to_num(pw)
                        }
                        None => 0.0,
                    };
                    self.init_prim_wrapper(inst, JsWord::from_num(n))
                }
                NativeFn::BooleanCtor => {
                    let b = eff_args.first().is_some_and(|&w| self.is_truthy(w));
                    self.init_prim_wrapper(inst, JsWord::from_bool(b))
                }
                _ => Err(JsTrap::TypeError("parent is not a constructor".to_string())),
            };
        }
        if let Some(host) = target.as_host() {
            return match host {
                HostBuiltin::Object => Ok(inst),
                HostBuiltin::Array
                | HostBuiltin::MapCtor
                | HostBuiltin::SetCtor
                | HostBuiltin::Uint8ArrayCtor
                | HostBuiltin::Promise => new_builtin_ctor(self, host, &eff_args, doc),
                _ => Err(JsTrap::TypeError("parent is not a constructor".to_string())),
            };
        }
        if let Some(oid) = target.as_obj_id() {
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&oid) {
                return self.proxy_construct_depth(oid, &eff_args, target, doc, 0);
            }
            let hook = self
                .get_obj_prop_by_name(oid, "__new__")
                .or_else(|| self.get_obj_prop_by_name(oid, "construct"))
                .or_else(|| self.get_obj_prop_by_name(oid, "__call__"));
            if let Some(f) = hook {
                if f.as_func_id().is_some() || f.as_nat_id().is_some() || f.as_class_id().is_some() {
                    let ret = self.call_word(f, inst, &eff_args, doc)?;
                    return Ok(if is_obj_override(ret) { ret } else { inst });
                }
            }
        }
        Err(JsTrap::TypeError("parent is not a constructor".to_string()))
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
        if self.is_web_element_class(cid) && self.ce_construct_stack.last().copied() == Some(inst) {
            self.ce_construct_stack.pop();
        }
        let own_ctor = self.classes.get(cid as usize).and_then(|c| c.ctor_proto);
        if let Some(parent_w) = self.resolve_parent_word(cid) {
            if let Some(pid) = own_ctor {
                let prev_override = self.last_super_override.take();
                let ret = self.exec_class_frame(pid, inst, args, doc)?;
                let super_ovr = self.last_super_override.take();
                self.last_super_override = prev_override;
                let out = if is_obj_override(ret) { ret } else { super_ovr.unwrap_or(inst) };
                if let Some(aid) = out.as_arr_id() {
                    self.arr_class_id.insert(aid, cid);
                }
                return Ok(out);
            }
            let out = self.construct_parent_in_place(
                parent_w,
                inst,
                args,
                doc.as_deref_mut(),
                depth.saturating_add(1),
            )?;
            if let Some(aid) = out.as_arr_id() {
                self.arr_class_id.insert(aid, cid);
            }
            self.init_class_fields(cid, out, doc)?;
            return Ok(out);
        }
        self.init_class_fields(cid, inst, doc.as_deref_mut())?;
        if let Some(pid) = own_ctor {
            let ret = self.exec_class_frame(pid, inst, args, doc)?;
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
    ) -> Result<JsWord, JsTrap> {
        let parent_w = self
            .resolve_parent_word(owner_cid)
            .ok_or_else(|| JsTrap::TypeError("no parent class for super()".to_string()))?;
        let out = self.construct_parent_in_place(parent_w, this_val, args, doc.as_deref_mut(), 0)?;
        if out != this_val && is_obj_override(out) {
            self.last_super_override = Some(out);
        }
        if let Some(aid) = out.as_arr_id() {
            self.arr_class_id.insert(aid, owner_cid);
        }
        self.init_class_fields(owner_cid, out, doc)?;
        Ok(out)
    }

    fn is_web_element_class(&self, cid: u32) -> bool {
        self.is_user_class(JsWord::from_class_id(cid)).is_none()
            && self.classes.get(cid as usize).is_some_and(|c| {
                let t = self.syms.resolve(c.name);
                t.starts_with(PREFIX_HTML) || matches!(t, CLS_ELEMENT | CLS_NODE)
            })
    }

    fn is_ce_lifecycle_base_proto(&self, poid: u32, prop: &str) -> bool {
        if !matches!(
            prop,
            "connectedCallback"
                | "disconnectedCallback"
                | "attributeChangedCallback"
                | "adoptedCallback"
        ) {
            return false;
        }
        matches!(
            self.builtin_proto_kinds.get(&poid),
            Some(&BuiltInProtoKind::WebClass(cid)) if self.is_web_element_class(cid)
        )
    }

    pub(crate) fn user_proto_class_id(&self, poid: u32) -> Option<u32> {
        self.objects
            .get(poid as usize)
            .and_then(|po| po.class_id)
            .or_else(|| {
                self.user_proto_owner
                    .get(&poid)
                    .copied()
                    .filter(|k| (k & SLOT_HIGH_BIT) != 0)
                    .map(|k| k & U31_MAX)
            })
    }

    fn finish_super_val(
        &mut self,
        val: JsWord,
        is_call: bool,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if is_call {
            self.call_word(val, this_val, args, doc)
        } else {
            Ok(val)
        }
    }

    fn finish_super_pid(
        &mut self,
        pid: u32,
        is_call: bool,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if is_call {
            self.exec_class_frame(pid, this_val, args, doc)
        } else {
            self.alloc_method_closure(pid)
        }
    }

    pub(crate) fn call_super_method(
        &mut self,
        owner_cid: u32,
        sym: SymId,
        this_val: JsWord,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let parent_w = self
            .resolve_parent_word(owner_cid)
            .map(|pw| self.unwrap_bound_target_ro(pw))
            .ok_or_else(|| JsTrap::TypeError("no parent class for super".to_string()))?;
        let full_name = self.syms.resolve(sym).to_string();
        let (is_call, prop_name) = match full_name.strip_prefix(PREFIX_PROP) {
            Some(raw) => (false, raw),
            None => (true, full_name.as_str()),
        };
        let raw_sym = if is_call { sym } else { self.syms.intern(prop_name) };
        let get_sym = self.syms.get(&format!("{PREFIX_GET}{prop_name}"));
        if this_val.as_class_id().is_some() {
            if let Some(pcid) = parent_w.as_class_id() {
                match self.lookup_class_static_prop(pcid, raw_sym) {
                    Some(ClassStaticLookup::Prop(f)) => {
                        return self.finish_super_val(f, is_call, this_val, args, doc);
                    }
                    Some(ClassStaticLookup::Method(pid)) => {
                        return self.finish_super_pid(pid, is_call, this_val, args, doc);
                    }
                    None => {}
                }
                if let Some(gs) = get_sym {
                    if let Some(ClassStaticLookup::Method(pid)) = self.lookup_class_static_prop(pcid, gs) {
                        let v = self.exec_class_frame(pid, this_val, &[], doc.as_deref_mut())?;
                        return self.finish_super_val(v, is_call, this_val, args, doc);
                    }
                }
            } else if let Some(oid) = self.get_callable_props_oid(parent_w) {
                if let Some(f) = self
                    .objects
                    .get(oid as usize)
                    .and_then(|o| self.shapes.lookup(o.shape, raw_sym).and_then(|s| o.slots.get(usize::from(s)).copied()))
                {
                    return self.finish_super_val(f, is_call, this_val, args, doc);
                }
            }
            if !is_call {
                return Ok(JsWord::UNDEFINED);
            }
            return Err(JsTrap::TypeError(format!("unknown super method {prop_name}")));
        }
        let mut cur_proto = self.resolve_proto_prop_mut(parent_w)?.and_then(|w| w.as_obj_id());
        for _ in 0..64 {
            let Some(poid) = cur_proto else { break; };
            let (slot_fn, is_sealed, next_proto) = match self.objects.get(poid as usize) {
                Some(po) => (
                    self.shapes
                        .lookup(po.shape, raw_sym)
                        .and_then(|slot| po.slots.get(usize::from(slot)).copied()),
                    po.sealed_proto,
                    po.proto,
                ),
                None => break,
            };
            if let Some(f) = slot_fn {
                return self.finish_super_val(f, is_call, this_val, args, doc);
            }
            if let Some(&(getter, _)) = self.accessors.get(&(poid, raw_sym.0)) {
                if getter == JsWord::UNDEFINED {
                    return self.finish_super_val(JsWord::UNDEFINED, is_call, this_val, args, doc);
                }
                let v = self.call_word(getter, this_val, &[], doc.as_deref_mut())?;
                return self.finish_super_val(v, is_call, this_val, args, doc);
            }
            if let Some(cid) = self.user_proto_class_id(poid) {
                if let Some(pid) = self.lookup_own_class_sym(cid, raw_sym, false) {
                    return self.finish_super_pid(pid, is_call, this_val, args, doc);
                }
                if let Some(pid) = get_sym.and_then(|gs| self.lookup_own_class_sym(cid, gs, false)) {
                    let v = self.exec_class_frame(pid, this_val, &[], doc.as_deref_mut())?;
                    return self.finish_super_val(v, is_call, this_val, args, doc);
                }
            }
            if is_sealed {
                if let Some(f) = self.get_builtin_proto_method_mut(poid, prop_name)? {
                    return self.finish_super_val(f, is_call, this_val, args, doc);
                }
                if is_call && self.is_ce_lifecycle_base_proto(poid, prop_name) {
                    return Ok(JsWord::UNDEFINED);
                }
            }
            cur_proto = next_proto;
        }
        if !is_call {
            return Ok(JsWord::UNDEFINED);
        }
        Err(JsTrap::TypeError(format!("unknown super method {prop_name}")))
    }

    fn init_date_obj(&mut self, obj: JsWord, args: &[JsWord]) -> Result<JsWord, JsTrap> {
        let ms = if args.len() >= 2 {
            date_parts_to_ms(self, args)
        } else {
            match args.first().copied() {
                None | Some(JsWord::UNDEFINED) => epoch_ms(),
                Some(w) if w.is_number() => w.to_num_lossy(),
                Some(w) => {
                    let s = self.format_word(w);
                    parse_date_ms(&s)
                }
            }
        };
        let ms_w = JsWord::from_f64(ms);
        self.set_obj_prop_name(obj, "__date_ms", ms_w)?;
        Ok(obj)
    }

    fn alloc_date_obj(&mut self, args: &[JsWord]) -> Result<JsWord, JsTrap> {
        let obj = self.alloc_ctor_instance("Date")?;
        self.init_date_obj(obj, args)
    }

    fn init_error_obj(&mut self, obj: JsWord, kind: &str, args: &[JsWord]) -> Result<JsWord, JsTrap> {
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

    fn init_image_obj(&mut self, obj: JsWord) -> Result<JsWord, JsTrap> {
        let empty = self.alloc_str(String::new());
        self.set_obj_prop_name(obj, "src", empty)?;
        self.set_obj_prop_name(obj, "width", JsWord::from_int(0))?;
        self.set_obj_prop_name(obj, "height", JsWord::from_int(0))?;
        Ok(obj)
    }

    fn alloc_image_obj(&mut self) -> Result<JsWord, JsTrap> {
        let obj = self.alloc_obj(None)?;
        self.init_image_obj(obj)
    }

    fn regexp_args(&self, args: &[JsWord]) -> (String, String) {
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

    fn eval_string_ctor_arg(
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

    fn alloc_proxy_obj(&mut self, args: &[JsWord]) -> Result<JsWord, JsTrap> {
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

    fn init_prim_wrapper(&mut self, obj: JsWord, prim: JsWord) -> Result<JsWord, JsTrap> {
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

    fn exec_regexp(&mut self, oid: u32, args: &[JsWord], return_arr: bool) -> Result<JsWord, JsTrap> {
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

    fn exec_prom_comb_step(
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

    pub(crate) fn call_word(
        &mut self,
        callee: JsWord,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        self.call_word_inner(callee, this_val, args, doc)
    }

    fn call_word_inner(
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
            return self.call_native_word(nid, this_val, args, doc);
        }
        self.call_host_or_obj_word(callee, this_val, args, doc)
    }

    #[inline(never)]
    fn call_native_word(
        &mut self,
        nid: u32,
        this_val: JsWord,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let nf = self
            .native_fns
            .get(nid as usize)
            .cloned()
            .ok_or_else(|| JsTrap::TypeError("bad native fn".to_string()))?;
        match nf {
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
                NativeFn::ResumeAsync { frame_id, is_reject } => {
                    let v = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    self.resume_suspended_frame(frame_id, is_reject, v, doc)?;
                    Ok(JsWord::UNDEFINED)
                }
                NativeFn::AbortRemoveListener { target, event, handler, capture } => {
                    let ev_w = self.alloc_str(event);
                    call_method_builtin(
                        self,
                        target,
                        "removeEventListener",
                        &[ev_w, handler, JsWord::from_bool(capture)],
                        doc,
                    )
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
                    let s = self.eval_string_ctor_arg(args, true, doc)?;
                    Ok(self.alloc_str(s))
                }
                NativeFn::NumberCtor => {
                    let n = match args.first().copied() {
                        Some(w) => {
                            let pw = self.try_symbol_to_primitive(w, "number", doc.as_deref_mut())?.unwrap_or(w);
                            if let Some(bid) = pw.as_bigint_id() {
                                self.bigint_val(bid) as f64
                            } else {
                                self.to_num(pw)
                            }
                        }
                        None => 0.0,
                    };
                    Ok(JsWord::from_num(n))
                }
                NativeFn::BooleanCtor => {
                    let b = args.first().is_some_and(|&w| self.is_truthy(w));
                    Ok(JsWord::from_bool(b))
                }
                NativeFn::BigIntCtor => self.eval_bigint_ctor(args.first().copied().unwrap_or(JsWord::UNDEFINED)),
                NativeFn::IterNext => self.eval_iter_next(this_val),
                NativeFn::ReturnThis => Ok(this_val),
                NativeFn::SymbolCtor => {
                    let desc = args.first().copied().filter(|&w| w != JsWord::UNDEFINED).map(|w| self.format_word(w));
                    self.alloc_symbol(desc)
                }
                NativeFn::FunctionCtor => return Err(JsTrap::DynamicCodeForbidden),
                NativeFn::SymbolFor => {
                    let key = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                    self.symbol_for(key)
                }
                NativeFn::SymbolKeyFor => {
                    let sym_w = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    self.symbol_key_for(sym_w)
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
                NativeFn::EncodeUri => {
                    let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                    Ok(self.alloc_str(js_encode_uri(&s)))
                }
                NativeFn::DecodeUri => {
                    let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                    let dec = js_decode_uri(&s)?;
                    Ok(self.alloc_str(dec))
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
                NativeFn::Escape => {
                    let s = match args.first().copied() {
                        Some(w) => self.to_string_word(w, doc)?,
                        None => "undefined".to_string(),
                    };
                    Ok(self.alloc_str(js_escape(&s)))
                }
                NativeFn::Unescape => {
                    let s = match args.first().copied() {
                        Some(w) => self.to_string_word(w, doc)?,
                        None => "undefined".to_string(),
                    };
                    Ok(self.alloc_str(js_unescape(&s)))
                }
                NativeFn::ProxyCtor => {
                    Err(JsTrap::TypeError("Constructor Proxy requires 'new'".to_string()))
                }
                NativeFn::ProxyRevoke(oid) => {
                    if self.proxy_targets.contains_key(&oid) {
                        self.proxy_targets.insert(oid, (JsWord::UNDEFINED, JsWord::UNDEFINED));
                    }
                    Ok(JsWord::UNDEFINED)
                }
                NativeFn::ReflectObj => {
                    Err(JsTrap::TypeError("Reflect is not a function".to_string()))
                }
                NativeFn::ReflectMethod(m) => self.exec_reflect_method(m, args, doc),
                NativeFn::Noop => {
                    if let Some(seq_w) = args.first().copied() {
                        if let Some(seq) = seq_w.as_int().filter(|&n| n >= 0) {
                            let sid = seq as u64;
                            self.timers.retain(|t| t.seq != sid);
                            self.timer_args.remove(&sid);
                        }
                    }
                    Ok(JsWord::UNDEFINED)
                }
                NativeFn::ConstReturn(w) => Ok(w),
                NativeFn::ProtoTearOff { kind, method } => {
                    self.exec_proto_tearoff(kind, method, this_val, args, doc)
                }
                NativeFn::RegExpTest(oid) => self.exec_regexp(oid, args, false),
                NativeFn::RegExpExec(oid) => self.exec_regexp(oid, args, true),
                NativeFn::PromCombStep { comb_id, idx, is_reject } => {
                    let v = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    self.exec_prom_comb_step(comb_id, idx, is_reject, v)
                }
                NativeFn::BoundFn { func, this_val: bound_this, bound_args } => {
                    let mut combined = bound_args;
                    combined.extend_from_slice(args);
                    self.call_word(func, bound_this, &combined, doc)
                }
                NativeFn::GenStep(k) => {
                    let arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    self.run_generator_step(this_val, k, arg, doc)
                }
        }
    }

    #[inline(never)]
    fn call_host_or_obj_word(
        &mut self,
        callee: JsWord,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if let Some(host) = callee.as_host() {
            return match host {
                HostBuiltin::BlindFetch => crate::reg_intrinsics_std::eval_reg_fetch(self, args),
                HostBuiltin::Fetch => crate::reg_intrinsics_std::eval_reg_fetch_async(self, args, doc),
                HostBuiltin::SetTimeout => {
                    let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    if cb.as_str_id().is_some() {
                        return Err(JsTrap::DynamicCodeForbidden);
                    }
                    let delay_ms = args.get(1).map_or(0u64, |&w| self.to_num(w).max(0.0) as u64);
                    let seq = self.next_timer_seq.saturating_add(1);
                    self.next_timer_seq = seq;
                    if args.len() > 2 {
                        self.timer_args.insert(seq, args[2..].to_vec());
                    }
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
                HostBuiltin::Object => {
                    let first = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    if !first.is_nullish() && Self::is_non_prim(first) {
                        Ok(first)
                    } else {
                        self.alloc_obj(None)
                    }
                }
                HostBuiltin::Array => new_builtin_ctor(self, HostBuiltin::Array, args, doc),
                _ => Err(JsTrap::TypeError(format!("not callable: {}", self.format_word(callee)))),
            };
        }
        if let Some(oid) = callee.as_obj_id() {
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&oid) {
                return self.proxy_apply_depth(oid, this_val, args, doc, 0);
            }
            if let Some(f) = self.get_obj_prop_by_name(oid, "__call__") {
                if f.as_func_id().is_some() || f.as_nat_id().is_some() || f.as_host().is_some() {
                    return self.call_word(f, this_val, args, doc);
                }
            }
            return call_method_builtin(self, callee, "__call__", args, doc);
        }
        Err(JsTrap::TypeError(format!("not callable: {}", self.format_word(callee))))
    }

    fn read_array_like_args(&self, w: JsWord) -> Result<Vec<JsWord>, JsTrap> {
        if let Some(aid) = w.as_arr_id() {
            return Ok(self.arrays.get(aid as usize).cloned().unwrap_or_default());
        }
        if let Some(oid) = w.as_obj_id() {
            let len = self
                .get_obj_prop_by_name(oid, "length")
                .map_or(0, |lw| (self.to_num(lw).max(0.0) as usize).min(4096));
            let mut out = Vec::with_capacity(len);
            for i in 0..len {
                out.push(
                    self.get_obj_prop_by_name(oid, &i.to_string())
                        .unwrap_or(JsWord::UNDEFINED),
                );
            }
            return Ok(out);
        }
        Err(JsTrap::TypeError("CreateListFromArrayLike called on non-object".to_string()))
    }

    fn proxy_call_or_construct(
        &mut self,
        oid: u32,
        this_or_nt: JsWord,
        args: &[JsWord],
        is_construct: bool,
        mut doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<JsWord, JsTrap> {
        use crate::reg_vm_ic::ProxyTrapLookup;
        let trap_name = if is_construct { "construct" } else { "apply" };
        match self.resolve_proxy_trap(oid, trap_name, None, doc.as_deref_mut(), depth)? {
            ProxyTrapLookup::NotProxy => Err(JsTrap::TypeError(
                if is_construct { "not a constructor" } else { "not callable" }.to_string(),
            )),
            ProxyTrapLookup::Trap { target, handler, trap } => {
                let args_arr = self.alloc_arr(args.to_vec())?;
                let trap_args = if is_construct {
                    [target, args_arr, this_or_nt]
                } else {
                    [target, this_or_nt, args_arr]
                };
                let res = self.call_word(trap, handler, &trap_args, doc)?;
                if is_construct && !Self::is_non_prim(res) {
                    return Err(JsTrap::TypeError("Proxy 'construct' trap must return an object".to_string()));
                }
                Ok(res)
            }
            ProxyTrapLookup::Forward(target) => {
                if let Some(t_oid) = target.as_obj_id() {
                    if self.proxy_targets.contains_key(&t_oid) {
                        return self.proxy_call_or_construct(
                            t_oid, this_or_nt, args, is_construct, doc, depth.saturating_add(1),
                        );
                    }
                }
                if is_construct {
                    self.new_call(target, args, doc)
                } else {
                    self.call_word(target, this_or_nt, args, doc)
                }
            }
        }
    }

    fn proxy_apply_depth(
        &mut self,
        oid: u32,
        this_val: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<JsWord, JsTrap> {
        self.proxy_call_or_construct(oid, this_val, args, false, doc, depth)
    }

    fn proxy_construct_depth(
        &mut self,
        oid: u32,
        args: &[JsWord],
        new_target: JsWord,
        doc: Option<&mut Document>,
        depth: usize,
    ) -> Result<JsWord, JsTrap> {
        self.proxy_call_or_construct(oid, new_target, args, true, doc, depth)
    }

    fn exec_reflect_method(
        &mut self,
        method: &str,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let target = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        if !matches!(method, "apply" | "construct") && !Self::is_non_prim(target) {
            return Err(JsTrap::TypeError(format!("Reflect.{method} called on non-object")));
        }
        match method {
            "get" => {
                let key = args.get(1).map(|&w| self.format_word(w)).unwrap_or_default();
                let receiver = args.get(2).copied().unwrap_or(target);
                self.check_prop_read_guard(target, &key)?;
                if !self.proxy_targets.is_empty() {
                    if let Some(oid) = target.as_obj_id() {
                        if self.proxy_targets.contains_key(&oid) {
                            return self.proxy_get_prop_depth(oid, &key, receiver, doc, 0);
                        }
                    }
                }
                if !self.accessors.is_empty() {
                    if let Some(oid) = target.as_obj_id().or_else(|| self.get_callable_props_oid(target)) {
                        let sym = self.syms.intern(&key);
                        if let Some(v) = self.try_get_accessor_prop(receiver, oid, sym, doc.as_deref_mut())? {
                            return Ok(v);
                        }
                    }
                }
                self.get_prop_by_name_val(target, &key, doc)
            }
            "set" => {
                let key = args.get(1).map(|&w| self.format_word(w)).unwrap_or_default();
                let val = args.get(2).copied().unwrap_or(JsWord::UNDEFINED);
                let receiver = args.get(3).copied().unwrap_or(target);
                if key == "__proto__" && self.try_write_user_ctor_super_proto(target, val)? {
                    return Ok(JsWord::TRUE);
                }
                self.check_prop_write_guard(target, &key)?;
                if !self.proxy_targets.is_empty() {
                    if let Some(oid) = target.as_obj_id() {
                        if self.proxy_targets.contains_key(&oid) {
                            let ok = self.proxy_set_prop_depth(oid, &key, val, receiver, doc, 0)?;
                            return Ok(JsWord::from_bool(ok));
                        }
                    }
                }
                self.check_prop_write_guard_val(target, &key, val)?;
                if let Some(oid) = target.as_obj_id() {
                    self.check_proto_write_policy(oid, &key, Some(val))?;
                    if self.objects.get(oid as usize).is_some_and(|o| o.frozen) {
                        return Ok(JsWord::FALSE);
                    }
                }
                if !self.accessors.is_empty() {
                    if let Some(oid) = target.as_obj_id().or_else(|| self.get_callable_props_oid(target)) {
                        let sym = self.syms.intern(&key);
                        if self.try_set_accessor_prop(receiver, oid, sym, val, doc.as_deref_mut())? {
                            return Ok(JsWord::TRUE);
                        }
                    }
                }
                self.set_obj_prop_name_doc(target, &key, val, doc)?;
                Ok(JsWord::TRUE)
            }
            "has" => {
                let key_w = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                let found = self.eval_in_op(key_w, target, doc)?;
                Ok(JsWord::from_bool(found))
            }
            "deleteProperty" => {
                let key = args.get(1).map(|&w| self.format_word(w)).unwrap_or_default();
                let ok = self.delete_prop_name(target, &key)?;
                Ok(JsWord::from_bool(ok))
            }
            "apply" => {
                if !self.is_callable_word(target) {
                    return Err(JsTrap::TypeError("Reflect.apply: target is not callable".to_string()));
                }
                let this_arg = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                let call_args = self.read_array_like_args(args.get(2).copied().unwrap_or(JsWord::UNDEFINED))?;
                self.call_word(target, this_arg, &call_args, doc)
            }
            "construct" => {
                if !self.is_callable_word(target) {
                    return Err(JsTrap::TypeError("Reflect.construct: target is not a constructor".to_string()));
                }
                let call_args = self.read_array_like_args(args.get(1).copied().unwrap_or(JsWord::UNDEFINED))?;
                let new_target = args.get(2).copied().unwrap_or(target);
                if args.len() >= 3 && !self.is_callable_word(new_target) {
                    return Err(JsTrap::TypeError("Reflect.construct: newTarget is not a constructor".to_string()));
                }
                let obj = self.new_call_with_target(target, &call_args, new_target, doc)?;
                if new_target != target {
                    if let (Some(oid), Some(proto_w)) = (obj.as_obj_id(), self.resolve_proto_prop_mut(new_target)?) {
                        if let Some(poid) = proto_w.as_obj_id() {
                            let is_locked = self.objects.get(oid as usize).is_some_and(|o| o.sealed_proto || o.frozen);
                            if !is_locked {
                                if let Some(o) = self.objects.get_mut(oid as usize) {
                                    o.proto = Some(poid);
                                }
                            }
                        }
                    }
                    if let (Some(aid), Some(nt_cid)) = (obj.as_arr_id(), new_target.as_class_id()) {
                        self.arr_class_id.insert(aid, nt_cid);
                    }
                }
                Ok(obj)
            }
            "ownKeys" => {
                let mut cur = target;
                if !self.proxy_targets.is_empty() {
                    if let Some(oid) = cur.as_obj_id() {
                        if let Some(&(t, handler)) = self.proxy_targets.get(&oid) {
                            if t == JsWord::UNDEFINED {
                                return Err(JsTrap::TypeError("Proxy revoked".to_string()));
                            }
                            let trap = self.get_prop_by_name_val(handler, "ownKeys", doc.as_deref_mut())?;
                            if self.is_callable_word(trap) {
                                return self.call_word(trap, handler, &[t], doc);
                            }
                            cur = t;
                        }
                    }
                }
                let mut out = Vec::new();
                let mut seen = std::collections::HashSet::new();
                if let Some(aid) = cur.as_arr_id() {
                    let len = self.arrays.get(aid as usize).map_or(0, Vec::len);
                    for i in 0..len {
                        let s = i.to_string();
                        seen.insert(s.clone());
                        out.push(self.alloc_str(s));
                    }
                    seen.insert("length".to_string());
                    out.push(self.alloc_str("length".to_string()));
                }
                let mut sym_keys = Vec::new();
                if let Some(oid) = cur.as_obj_id().or_else(|| self.get_callable_props_oid(cur)) {
                    let syms = self.objects.get(oid as usize).map(|o| self.shapes.prop_syms(o.shape).to_vec()).unwrap_or_default();
                    for s in syms {
                        let k = self.syms.resolve(s).to_string();
                        if k.starts_with(SENTINEL_CHAR) { continue; }
                        if k.starts_with(PREFIX_SYM) || k.starts_with(PREFIX_SYM_FOR) {
                            if let Some(&sw) = self.sym_by_tag.get(&k) { sym_keys.push(sw); }
                        } else if seen.insert(k.clone()) {
                            out.push(self.alloc_str(k));
                        }
                    }
                    if let Some(&key) = self.user_proto_owner.get(&oid) {
                        if (key & SLOT_HIGH_BIT) != 0 {
                            for k in self.collect_class_own_prop_names(key & U31_MAX, false, &mut seen) {
                                out.push(self.alloc_str(k));
                            }
                        }
                    }
                }
                if let Some(cid) = cur.as_class_id() {
                    for k in self.collect_class_own_prop_names(cid, true, &mut seen) {
                        out.push(self.alloc_str(k));
                    }
                }
                out.extend(sym_keys);
                self.alloc_arr(out)
            }
            "getPrototypeOf" => {
                let mut cur = target;
                if !self.proxy_targets.is_empty() {
                    if let Some(oid) = cur.as_obj_id() {
                        if let Some(&(t, handler)) = self.proxy_targets.get(&oid) {
                            if t == JsWord::UNDEFINED {
                                return Err(JsTrap::TypeError("Cannot perform 'getPrototypeOf' on a proxy that has been revoked".to_string()));
                            }
                            let trap = self.get_prop_by_name_val(handler, "getPrototypeOf", doc.as_deref_mut())?;
                            if !trap.is_nullish() {
                                return self.call_word(trap, handler, &[t], doc);
                            }
                            cur = t;
                        }
                    }
                }
                call_method_builtin(self, JsWord::from_host(HostBuiltin::Object), "getPrototypeOf", &[cur], doc)
            }
            "setPrototypeOf" => {
                let proto = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                if target.as_obj_id().is_some_and(|oid| self.objects.get(oid as usize).is_some_and(|o| (o.frozen || o.sealed || o.non_extensible) && !o.sealed_proto)) {
                    return Ok(JsWord::FALSE);
                }
                let _ = call_method_builtin(self, JsWord::from_host(HostBuiltin::Object), "setPrototypeOf", &[target, proto], None)?;
                Ok(JsWord::TRUE)
            }
            "defineProperty" => {
                let key = args.get(1).map(|&w| self.format_word(w)).unwrap_or_default();
                self.check_prop_write_guard(target, &key)?;
                let desc = args.get(2).copied().unwrap_or(JsWord::UNDEFINED);
                if !self.proxy_targets.is_empty() {
                    if let Some(oid) = target.as_obj_id() {
                        if let Some(&(t, handler)) = self.proxy_targets.get(&oid) {
                            if t == JsWord::UNDEFINED { return Ok(JsWord::FALSE); }
                            let trap = self.get_prop_by_name_val(handler, "defineProperty", doc.as_deref_mut())?;
                            if self.is_callable_word(trap) {
                                let kw = self.alloc_str(key);
                                let res = self.call_word(trap, handler, &[t, kw, desc], doc)?;
                                return Ok(JsWord::from_bool(self.is_truthy(res)));
                            }
                        }
                    }
                }
                if target.as_obj_id().is_some_and(|oid| self.objects.get(oid as usize).is_some_and(|o| o.frozen && !o.sealed_proto)) {
                    return Ok(JsWord::FALSE);
                }
                let kw = self.alloc_str(key);
                let _ = call_method_builtin(self, JsWord::from_host(HostBuiltin::Object), "defineProperty", &[target, kw, desc], None)?;
                Ok(JsWord::TRUE)
            }
            "getOwnPropertyDescriptor" => {
                let key = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
                if !self.proxy_targets.is_empty() {
                    if let Some(oid) = target.as_obj_id() {
                        if let Some(&(t, handler)) = self.proxy_targets.get(&oid) {
                            if t == JsWord::UNDEFINED { return Ok(JsWord::UNDEFINED); }
                            let trap = self.get_prop_by_name_val(handler, "getOwnPropertyDescriptor", doc.as_deref_mut())?;
                            if self.is_callable_word(trap) {
                                return self.call_word(trap, handler, &[t, key], doc);
                            }
                        }
                    }
                }
                call_method_builtin(self, JsWord::from_host(HostBuiltin::Object), "getOwnPropertyDescriptor", &[target, key], None)
            }
            "isExtensible" => Ok(JsWord::from_bool(self.is_extensible_word(target))),
            "preventExtensions" => {
                if let Some(oid) = target.as_obj_id().or_else(|| self.ensure_callable_props_oid(target).ok().flatten()) {
                    if let Some(o) = self.objects.get_mut(oid as usize) {
                        if o.sealed_proto {
                            return Err(JsTrap::PrototypePollutionBlocked);
                        }
                        o.non_extensible = true;
                        return Ok(JsWord::TRUE);
                    }
                }
                Ok(JsWord::FALSE)
            }
            _ => Err(JsTrap::TypeError(format!("unknown Reflect method {method}"))),
        }
    }

    fn sync_date_ms(&mut self, this_val: JsWord, oid: u32, next_ms: f64) -> Result<(), JsTrap> {
        let key_date_ms = crate::constants::webapi::KEY_DATE_MS;
        let has_key_ms = self.get_obj_prop_by_name(oid, key_date_ms).is_some();
        let has_dunder_ms = self.get_obj_prop_by_name(oid, "__date_ms").is_some();
        let ms_w = JsWord::from_f64(next_ms);
        if has_key_ms {
            self.set_obj_prop_name(this_val, key_date_ms, ms_w)?;
        }
        if has_dunder_ms || !has_key_ms {
            self.set_obj_prop_name(this_val, "__date_ms", ms_w)?;
        }
        if has_dunder_ms {
            let iso_w = self.alloc_str(format_iso_ms(next_ms));
            let utc_w = self.alloc_str(format_utc_ms(next_ms));
            for (prop, val) in [
                ("getTime", ms_w),
                ("valueOf", ms_w),
                ("toISOString", iso_w),
                ("toString", iso_w),
                ("toUTCString", utc_w),
                ("toGMTString", utc_w),
            ] {
                if let Some(cur_fn) = self.get_obj_prop_by_name(oid, prop) {
                    if let Some(nid) = cur_fn.as_nat_id() {
                        if matches!(self.native_fns.get(nid as usize), Some(NativeFn::ConstReturn(_))) {
                            let fn_w = self.alloc_native(NativeFn::ConstReturn(val))?;
                            self.set_obj_prop_name(this_val, prop, fn_w)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub(crate) fn exec_date_method(&mut self, this_val: JsWord, method: &str, args: &[JsWord]) -> Result<JsWord, JsTrap> {
        match method {
            "__static_now" => return Ok(JsWord::from_num(epoch_ms())),
            "__static_parse" => {
                let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                return Ok(JsWord::from_num(parse_date_ms(&s)));
            }
            "__static_utc" => return Ok(JsWord::from_num(date_parts_to_ms(self, args))),
            _ => {}
        }
        let oid = this_val.as_obj_id().ok_or_else(|| JsTrap::TypeError("not a Date".to_string()))?;
        let ms = self
            .get_obj_prop_by_name(oid, crate::constants::webapi::KEY_DATE_MS)
            .or_else(|| self.get_obj_prop_by_name(oid, "__date_ms"))
            .and_then(|w| w.as_f64())
            .unwrap_or(f64::NAN);
        match method {
            "getTime" | "valueOf" => Ok(JsWord::from_f64(ms)),
            "setTime" => {
                let next_ms = time_clip(args.first().map_or(f64::NAN, |&w| self.to_num(w)));
                self.sync_date_ms(this_val, oid, next_ms)?;
                Ok(JsWord::from_f64(next_ms))
            }
            "setMilliseconds" | "setUTCMilliseconds"
            | "setSeconds" | "setUTCSeconds"
            | "setMinutes" | "setUTCMinutes"
            | "setHours" | "setUTCHours"
            | "setDate" | "setUTCDate"
            | "setMonth" | "setUTCMonth"
            | "setFullYear" | "setUTCFullYear"
            | "setYear" => {
                let is_full_year = matches!(method, "setFullYear" | "setUTCFullYear" | "setYear");
                let base_ms = if is_full_year && !ms.is_finite() { 0.0 } else { ms };
                let Some((y, m, d, h, min, sec, rem_ms, _)) = ms_to_utc_parts(base_ms) else {
                    self.sync_date_ms(this_val, oid, f64::NAN)?;
                    return Ok(JsWord::from_f64(f64::NAN));
                };
                let arg_n = |idx: usize| -> Option<f64> {
                    args.get(idx).map(|&w| self.to_num(w))
                };
                let Some(a0) = arg_n(0) else {
                    self.sync_date_ms(this_val, oid, f64::NAN)?;
                    return Ok(JsWord::from_f64(f64::NAN));
                };
                let (mut ny, mut nm0, mut nd, mut nh, mut nmin, mut nsec, mut nms) = (
                    y,
                    i64::from(m) - 1,
                    f64::from(d),
                    h as f64,
                    min as f64,
                    sec as f64,
                    rem_ms as f64,
                );
                let next_ms = match method {
                    "setMilliseconds" | "setUTCMilliseconds" => {
                        nms = a0;
                        civil_parts_to_ms_raw(ny, nm0, nd, nh, nmin, nsec, nms)
                    }
                    "setSeconds" | "setUTCSeconds" => {
                        nsec = a0;
                        if let Some(v) = arg_n(1) { nms = v; }
                        civil_parts_to_ms_raw(ny, nm0, nd, nh, nmin, nsec, nms)
                    }
                    "setMinutes" | "setUTCMinutes" => {
                        nmin = a0;
                        if let Some(v) = arg_n(1) { nsec = v; }
                        if let Some(v) = arg_n(2) { nms = v; }
                        civil_parts_to_ms_raw(ny, nm0, nd, nh, nmin, nsec, nms)
                    }
                    "setHours" | "setUTCHours" => {
                        nh = a0;
                        if let Some(v) = arg_n(1) { nmin = v; }
                        if let Some(v) = arg_n(2) { nsec = v; }
                        if let Some(v) = arg_n(3) { nms = v; }
                        civil_parts_to_ms_raw(ny, nm0, nd, nh, nmin, nsec, nms)
                    }
                    "setDate" | "setUTCDate" => {
                        nd = a0;
                        civil_parts_to_ms_raw(ny, nm0, nd, nh, nmin, nsec, nms)
                    }
                    "setMonth" | "setUTCMonth" => {
                        if !a0.is_finite() || a0.abs() > 1e12 {
                            f64::NAN
                        } else {
                            nm0 = a0.trunc() as i64;
                            if let Some(v) = arg_n(1) { nd = v; }
                            civil_parts_to_ms_raw(ny, nm0, nd, nh, nmin, nsec, nms)
                        }
                    }
                    "setFullYear" | "setUTCFullYear" => {
                        if !a0.is_finite() || a0.abs() > 1e12 {
                            f64::NAN
                        } else {
                            ny = a0.trunc() as i64;
                            if let Some(v) = arg_n(1) {
                                if !v.is_finite() || v.abs() > 1e12 {
                                    f64::NAN
                                } else {
                                    nm0 = v.trunc() as i64;
                                    if let Some(dv) = arg_n(2) { nd = dv; }
                                    civil_parts_to_ms_raw(ny, nm0, nd, nh, nmin, nsec, nms)
                                }
                            } else {
                                civil_parts_to_ms_raw(ny, nm0, nd, nh, nmin, nsec, nms)
                            }
                        }
                    }
                    _ => {
                        if !a0.is_finite() || a0.abs() > 1e12 {
                            f64::NAN
                        } else {
                            let yi = a0.trunc() as i64;
                            ny = if (0..=99).contains(&yi) { 1900 + yi } else { yi };
                            civil_parts_to_ms_raw(ny, nm0, nd, nh, nmin, nsec, nms)
                        }
                    }
                };
                self.sync_date_ms(this_val, oid, next_ms)?;
                Ok(JsWord::from_f64(next_ms))
            }
            "getTimezoneOffset" => Ok(if ms.is_finite() { JsWord::from_int(0) } else { JsWord::from_f64(f64::NAN) }),
            "toISOString" | "toJSON" => Ok(self.alloc_str(format_iso_ms(ms))),
            "toUTCString" | "toGMTString" => Ok(self.alloc_str(format_utc_ms(ms))),
            "toString" => Ok(self.alloc_str(format_iso_ms(ms))),
            "toDateString" => {
                let s = match ms_to_utc_parts(ms) {
                    Some((year, month, day, _, _, _, _, dow)) => {
                        let dn = DAYS.get(dow).copied().unwrap_or("Thu");
                        let mn = MONTHS.get((month as usize).saturating_sub(1)).copied().unwrap_or("Jan");
                        format!("{dn} {mn} {day:02} {year:04}")
                    }
                    None => "Invalid Date".to_string(),
                };
                Ok(self.alloc_str(s))
            }
            "toTimeString" => {
                let s = match ms_to_utc_parts(ms) {
                    Some((_, _, _, h, m, sec, _, _)) => format!("{h:02}:{m:02}:{sec:02} GMT+0000 (UTC)"),
                    None => "Invalid Date".to_string(),
                };
                Ok(self.alloc_str(s))
            }
            "getFullYear" | "getUTCFullYear" => Ok(JsWord::from_num(ms_to_utc_parts(ms).map_or(f64::NAN, |p| p.0 as f64))),
            "getMonth" | "getUTCMonth" => Ok(JsWord::from_num(ms_to_utc_parts(ms).map_or(f64::NAN, |p| f64::from(p.1.saturating_sub(1))))),
            "getDate" | "getUTCDate" => Ok(JsWord::from_num(ms_to_utc_parts(ms).map_or(f64::NAN, |p| f64::from(p.2)))),
            "getDay" | "getUTCDay" => Ok(JsWord::from_num(ms_to_utc_parts(ms).map_or(f64::NAN, |p| p.7 as f64))),
            "getHours" | "getUTCHours" => Ok(JsWord::from_num(ms_to_utc_parts(ms).map_or(f64::NAN, |p| p.3 as f64))),
            "getMinutes" | "getUTCMinutes" => Ok(JsWord::from_num(ms_to_utc_parts(ms).map_or(f64::NAN, |p| p.4 as f64))),
            "getSeconds" | "getUTCSeconds" => Ok(JsWord::from_num(ms_to_utc_parts(ms).map_or(f64::NAN, |p| p.5 as f64))),
            "getMilliseconds" | "getUTCMilliseconds" => Ok(JsWord::from_num(ms_to_utc_parts(ms).map_or(f64::NAN, |p| p.6 as f64))),
            _ => Err(JsTrap::TypeError(format!("unknown Date method {method}"))),
        }
    }

    pub(crate) fn exec_proto_tearoff(
        &mut self,
        kind: BuiltInProtoKind,
        method: &str,
        this_val: JsWord,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        match kind {
            BuiltInProtoKind::Object => match method {
                "__proxy_revocable" => {
                    let proxy = self.alloc_proxy_obj(args)?;
                    let poid = proxy.as_obj_id().unwrap_or(0);
                    let revoke = self.alloc_native(NativeFn::ProxyRevoke(poid))?;
                    let res = self.alloc_obj(None)?;
                    self.set_obj_prop_name(res, "proxy", proxy)?;
                    self.set_obj_prop_name(res, "revoke", revoke)?;
                    Ok(res)
                }
                "hasOwnProperty" => {
                    if this_val.is_nullish() {
                        return Err(JsTrap::TypeError(
                            "cannot convert undefined or null to object".to_string(),
                        ));
                    }
                    let prop = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                    let has = self.has_own_prop_name(this_val, &prop)?;
                    Ok(JsWord::from_bool(has))
                }
                "toString" => {
                    if !this_val.is_nullish() {
                        if let Some(tag_key) = self.well_known_syms.get("toStringTag").map(|&kw| self.format_word(kw)) {
                            let tv = self.get_prop_by_name_val(this_val, &tag_key, doc)?;
                            if let Some(sid) = tv.as_str_id().filter(|id| !self.sym_descs.contains_key(id)) {
                                let custom = self.strings.get(sid as usize).cloned().unwrap_or_default();
                                return Ok(self.alloc_str(format!("[object {custom}]")));
                            }
                        }
                    }
                    let tag = if this_val == JsWord::UNDEFINED {
                        "[object Undefined]"
                    } else if this_val == JsWord::NULL {
                        "[object Null]"
                    } else if this_val.as_arr_id().is_some() {
                        "[object Array]"
                    } else if this_val.as_func_id().is_some()
                        || this_val.as_nat_id().is_some_and(|nid| {
                            !matches!(self.native_fns.get(nid as usize), Some(NativeFn::ReflectObj))
                        })
                    {
                        "[object Function]"
                    } else if this_val.as_str_id().is_some() {
                        "[object String]"
                    } else if this_val.is_number() {
                        "[object Number]"
                    } else if this_val == JsWord::TRUE || this_val == JsWord::FALSE {
                        "[object Boolean]"
                    } else if this_val.as_map_id().is_some() {
                        "[object Map]"
                    } else if this_val.as_set_id().is_some() {
                        "[object Set]"
                    } else if this_val.as_prom_id().is_some() {
                        "[object Promise]"
                    } else if this_val.as_u8a_id().is_some() {
                        "[object Uint8Array]"
                    } else if let Some(oid) = this_val.as_obj_id() {
                        if self.get_obj_prop_by_name(oid, "__date_ms").is_some() {
                            "[object Date]"
                        } else if self.get_obj_prop_by_name(oid, "source").is_some()
                            && self.get_obj_prop_by_name(oid, "flags").is_some()
                        {
                            "[object RegExp]"
                        } else if self.get_obj_prop_by_name(oid, "name").is_some()
                            && self.get_obj_prop_by_name(oid, "message").is_some()
                        {
                            "[object Error]"
                        } else {
                            "[object Object]"
                        }
                    } else {
                        "[object Object]"
                    };
                    Ok(self.alloc_str(tag.to_string()))
                }
                "valueOf" => Ok(this_val),
                "isPrototypeOf" => {
                    let mut cur = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let is_prim = cur.is_nullish()
                        || cur.is_number()
                        || cur.is_bool()
                        || cur.is_bigint()
                        || cur.as_str_id().is_some();
                    if !is_prim {
                        if let Some(proto_oid) = this_val.as_obj_id() {
                            for _ in 0..32 {
                                if cur.is_nullish() {
                                    break;
                                }
                                let next = self.resolve_dunder_proto_read(cur, doc.as_deref())?;
                                if next.as_obj_id() == Some(proto_oid) {
                                    return Ok(JsWord::TRUE);
                                }
                                if next == cur {
                                    break;
                                }
                                cur = next;
                            }
                        }
                    }
                    Ok(JsWord::FALSE)
                }
                "propertyIsEnumerable" => {
                    let prop = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                    if prop.starts_with(SENTINEL_CHAR) {
                        return Ok(JsWord::FALSE);
                    }
                    let has = if let Some(oid) = this_val.as_obj_id() {
                        self.syms.get(&prop).is_some_and(|sym| {
                            self.objects
                                .get(oid as usize)
                                .is_some_and(|o| self.shapes.lookup(o.shape, sym).is_some())
                        })
                    } else if let Some(aid) = this_val.as_arr_id() {
                        prop.parse::<usize>()
                            .is_ok_and(|i| self.arrays.get(aid as usize).is_some_and(|a| i < a.len()))
                    } else {
                        false
                    };
                    Ok(JsWord::from_bool(has))
                }
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::Function => match method {
                "call" => {
                    let recv = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let rest = args.get(1..).unwrap_or(&[]);
                    self.call_word(this_val, recv, rest, doc)
                }
                "apply" => {
                    let recv = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let arr_args = if let Some(&a_w) = args.get(1) {
                        if let Some(aid) = a_w.as_arr_id() {
                            self.arrays.get(aid as usize).cloned().unwrap_or_default()
                        } else if let Some(oid) = a_w.as_obj_id() {
                            let len = self
                                .get_obj_prop_by_name(oid, "length")
                                .map_or(0, |w| (self.to_num(w).max(0.0) as usize).min(4096));
                            (0..len)
                                .map(|i| {
                                    self.get_obj_prop_by_name(oid, &i.to_string())
                                        .unwrap_or(JsWord::UNDEFINED)
                                })
                                .collect()
                        } else {
                            Vec::new()
                        }
                    } else {
                        Vec::new()
                    };
                    self.call_word(this_val, recv, &arr_args, doc)
                }
                "bind" => {
                    let recv = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                    let bound_args = args.get(1..).unwrap_or(&[]).to_vec();
                    self.alloc_native(NativeFn::BoundFn {
                        func: this_val,
                        this_val: recv,
                        bound_args,
                    })
                }
                "toString" => Ok(self.alloc_str(self.format_fn_to_string(this_val))),
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::Array => {
                if this_val.as_arr_id().is_some() {
                    return call_method_builtin(self, this_val, method, args, doc);
                }
                let items: Vec<JsWord> = if let Some(oid) = this_val.as_obj_id() {
                    let len = self
                        .get_obj_prop_on_chain(oid, "length")
                        .map_or(0, |w| (self.to_num(w).max(0.0) as usize).min(65536));
                    (0..len)
                        .map(|i| {
                            self.get_obj_prop_on_chain(oid, &i.to_string())
                                .unwrap_or(JsWord::UNDEFINED)
                        })
                        .collect()
                } else if let Some(sid) = this_val.as_str_id() {
                    let s = self.strings.get(sid as usize).cloned().unwrap_or_default();
                    s.chars()
                        .take(65536)
                        .map(|c| self.alloc_str(c.to_string()))
                        .collect()
                } else if let Some(uid) = this_val.as_u8a_id() {
                    self.u8arrays
                        .get(uid as usize)
                        .map(|v| {
                            v.iter()
                                .take(65536)
                                .map(|&b| JsWord::from_int(i32::from(b)))
                                .collect()
                        })
                        .unwrap_or_default()
                } else {
                    return call_method_builtin(self, this_val, method, args, doc);
                };
                let tmp = self.alloc_arr(items)?;
                let tmp_aid = tmp.as_arr_id();
                let res = call_method_builtin(self, tmp, method, args, doc)?;
                if matches!(
                    method,
                    "push" | "pop" | "splice" | "reverse" | "sort" | "shift" | "unshift"
                ) {
                    if let (Some(_oid), Some(aid)) = (this_val.as_obj_id(), tmp_aid) {
                        let updated = self.arrays.get(aid as usize).cloned().unwrap_or_default();
                        for (i, item) in updated.iter().enumerate() {
                            self.set_obj_prop_name(this_val, &i.to_string(), *item)?;
                        }
                        self.set_obj_prop_name(
                            this_val,
                            "length",
                            JsWord::from_num(updated.len() as f64),
                        )?;
                    }
                }
                Ok(res)
            }
            BuiltInProtoKind::String => {
                match method {
                    "__static_fromCharCode" => {
                        let mut out = String::with_capacity(args.len());
                        for &w in args {
                            let code = (self.to_num(w) as u32) & 0xFFFF;
                            if let Some(ch) = char::from_u32(code) {
                                out.push(ch);
                            }
                        }
                        return Ok(self.alloc_str(out));
                    }
                    "__static_fromCodePoint" => {
                        let mut out = String::with_capacity(args.len());
                        for &w in args {
                            let n = self.to_num(w);
                            if !n.is_finite() || n < 0.0 || n > 0x10_FFFF as f64 || n.fract() != 0.0 {
                                return Err(JsTrap::TypeError("Invalid code point".to_string()));
                            }
                            if let Some(ch) = char::from_u32(n as u32) {
                                out.push(ch);
                            }
                        }
                        return Ok(self.alloc_str(out));
                    }
                    "__static_raw" => {
                        let tmpl = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                        if tmpl.is_nullish() {
                            return Err(JsTrap::TypeError(
                                "Cannot convert undefined or null to object".to_string(),
                            ));
                        }
                        let raw = self.get_prop_by_name_val(tmpl, "raw", doc.as_deref_mut())?;
                        if raw.is_nullish() {
                            return Err(JsTrap::TypeError(
                                "Cannot convert undefined or null to object".to_string(),
                            ));
                        }
                        let len_w =
                            self.get_prop_by_name_val(raw, "length", doc.as_deref_mut())?;
                        let len_f = self.to_num(len_w);
                        let len = if !len_f.is_finite() || len_f <= 0.0 {
                            0usize
                        } else {
                            (len_f.trunc() as usize).min(65_536)
                        };
                        let mut out = String::new();
                        for i in 0..len {
                            let idx = JsWord::from_int(i as i32);
                            let seg = self.get_index_accessor_or_word(
                                raw,
                                idx,
                                false,
                                doc.as_deref_mut(),
                            )?;
                            out.push_str(&self.format_word(seg));
                            if i + 1 < len {
                                if let Some(&sub) = args.get(i + 1) {
                                    out.push_str(&self.format_word(sub));
                                }
                            }
                        }
                        return Ok(self.alloc_str(out));
                    }
                    _ => {}
                }
                let sw = if this_val.as_str_id().is_some() {
                    this_val
                } else {
                    let s = self.format_word(this_val);
                    self.alloc_str(s)
                };
                call_method_builtin(self, sw, method, args, doc)
            }
            BuiltInProtoKind::Date => self.exec_date_method(this_val, method, args),
            BuiltInProtoKind::Number => match method {
                "__static_isNaN" => Ok(JsWord::from_bool(args.first().and_then(|&w| w.as_f64()).is_some_and(f64::is_nan))),
                "__static_isFinite" => Ok(JsWord::from_bool(args.first().and_then(|&w| w.as_f64()).is_some_and(f64::is_finite))),
                "__static_isInteger" => Ok(JsWord::from_bool(args.first().and_then(|&w| w.as_f64()).is_some_and(|n| n.is_finite() && n.fract() == 0.0))),
                "__static_isSafeInteger" => Ok(JsWord::from_bool(args.first().and_then(|&w| w.as_f64()).is_some_and(|n| n.is_finite() && n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0))),
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::BigInt => match method {
                "__static_asUintN" => self.eval_bigint_wrap(false, args),
                "__static_asIntN" => self.eval_bigint_wrap(true, args),
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::Error => match method {
                "toString" => {
                    let Some(oid) = this_val.as_obj_id() else {
                        return Ok(self.alloc_str("Error".to_string()));
                    };
                    let n = self.get_obj_prop_by_name(oid, "name").map_or_else(|| "Error".to_string(), |w| self.format_word(w));
                    let m = self.get_obj_prop_by_name(oid, "message").map(|w| self.format_word(w)).unwrap_or_default();
                    let s = if n.is_empty() { m } else if m.is_empty() { n } else { format!("{n}: {m}") };
                    Ok(self.alloc_str(s))
                }
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::RegExp => match method {
                "test" => {
                    let Some(oid) = this_val.as_obj_id() else {
                        return Err(JsTrap::TypeError("RegExp.prototype.test called on non-RegExp".to_string()));
                    };
                    self.exec_regexp(oid, args, false)
                }
                "exec" => {
                    let Some(oid) = this_val.as_obj_id() else {
                        return Err(JsTrap::TypeError("RegExp.prototype.exec called on non-RegExp".to_string()));
                    };
                    self.exec_regexp(oid, args, true)
                }
                "toString" => {
                    let Some(oid) = this_val.as_obj_id() else {
                        return Ok(self.alloc_str("/(?:)/".to_string()));
                    };
                    let pat = self.get_obj_prop_by_name(oid, "source").map(|w| self.format_word(w)).unwrap_or_default();
                    let flg = self.get_obj_prop_by_name(oid, "flags").map(|w| self.format_word(w)).unwrap_or_default();
                    Ok(self.alloc_str(format!("/{pat}/{flg}")))
                }
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::Boolean => match method {
                "valueOf" => {
                    if this_val == JsWord::TRUE || this_val == JsWord::FALSE {
                        Ok(this_val)
                    } else if let Some(v) = this_val.as_obj_id().and_then(|oid| self.get_obj_prop_by_name(oid, KEY_PRIM_VAL)) {
                        Ok(v)
                    } else {
                        Err(JsTrap::TypeError("Boolean.prototype.valueOf requires a Boolean".to_string()))
                    }
                }
                "toString" => {
                    let b = if this_val == JsWord::TRUE || this_val == JsWord::FALSE {
                        this_val
                    } else if let Some(v) = this_val.as_obj_id().and_then(|oid| self.get_obj_prop_by_name(oid, KEY_PRIM_VAL)) {
                        v
                    } else {
                        return Err(JsTrap::TypeError("Boolean.prototype.toString requires a Boolean".to_string()));
                    };
                    Ok(self.alloc_str(self.format_word(b)))
                }
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::Symbol => match method {
                "description" => {
                    let Some(desc_opt) = this_val
                        .as_str_id()
                        .and_then(|sid| self.sym_descs.get(&sid).cloned())
                    else {
                        return Err(JsTrap::TypeError(
                            "Symbol.prototype.description requires a Symbol".to_string(),
                        ));
                    };
                    Ok(match desc_opt {
                        Some(d) => self.alloc_str(d),
                        None => JsWord::UNDEFINED,
                    })
                }
                "toString" => {
                    let Some(desc_opt) = this_val
                        .as_str_id()
                        .and_then(|sid| self.sym_descs.get(&sid).cloned())
                    else {
                        return Err(JsTrap::TypeError(
                            "Symbol.prototype.toString requires a Symbol".to_string(),
                        ));
                    };
                    Ok(self.alloc_str(format!("Symbol({})", desc_opt.as_deref().unwrap_or(""))))
                }
                "valueOf" => {
                    if this_val
                        .as_str_id()
                        .is_some_and(|sid| self.sym_descs.contains_key(&sid))
                    {
                        Ok(this_val)
                    } else {
                        Err(JsTrap::TypeError(
                            "Symbol.prototype.valueOf requires a Symbol".to_string(),
                        ))
                    }
                }
                _ => call_method_builtin(self, this_val, method, args, doc),
            },
            BuiltInProtoKind::Set => {
                if Self::is_set_es2025_method(method) {
                    return self.exec_set_es2025_method(this_val, method, args, doc);
                }
                call_method_builtin(self, this_val, method, args, doc)
            }
            BuiltInProtoKind::WebClass(_) | BuiltInProtoKind::Document => {
                if method == "addEventListener" {
                    return self.call_add_event_listener_with_signal(this_val, args, doc);
                }
                call_method_builtin_native(self, this_val, method, args, doc)
            }
            _ => call_method_builtin(self, this_val, method, args, doc),
        }
    }

    fn is_set_es2025_method(name: &str) -> bool {
        matches!(
            name,
            "union"
                | "intersection"
                | "difference"
                | "symmetricDifference"
                | "isSubsetOf"
                | "isSupersetOf"
                | "isDisjointFrom"
        )
    }

    fn set_like_keys_and_has(
        &mut self,
        other: JsWord,
        mut doc: Option<&mut Document>,
    ) -> Result<(f64, Option<u32>, Option<(JsWord, JsWord)>), JsTrap> {
        if let Some(osid) = other.as_set_id() {
            let sz = coll_live_pairs(self, false, osid).len() as f64;
            return Ok((sz, Some(osid), None));
        }
        if other.is_nullish() || other.as_obj_id().is_none() {
            return Err(JsTrap::TypeError(
                "Set operation argument must be an object".to_string(),
            ));
        }
        let raw_size = self.get_prop_by_name_val(other, "size", doc.as_deref_mut())?;
        let sz = self.to_num(raw_size);
        if sz.is_nan() {
            return Err(JsTrap::TypeError("Set-like size must be a number".to_string()));
        }
        if sz < 0.0 {
            let msg = self.alloc_str("Set-like size cannot be negative".to_string());
            let err = self.alloc_error_obj("RangeError", &[msg])?;
            self.last_exc = err;
            return Err(JsTrap::RuntimeError(
                "RangeError: Set-like size cannot be negative".to_string(),
            ));
        }
        let has_fn = self.get_prop_by_name_val(other, "has", doc.as_deref_mut())?;
        if !self.is_callable_word(has_fn) {
            return Err(JsTrap::TypeError("Set-like object must have callable has".to_string()));
        }
        let keys_fn = self.get_prop_by_name_val(other, "keys", doc)?;
        if !self.is_callable_word(keys_fn) {
            return Err(JsTrap::TypeError("Set-like object must have callable keys".to_string()));
        }
        Ok((sz, None, Some((has_fn, keys_fn))))
    }

    fn collect_set_like_keys(
        &mut self,
        other: JsWord,
        other_sid: Option<u32>,
        keys_fn: Option<JsWord>,
        mut doc: Option<&mut Document>,
    ) -> Result<Vec<JsWord>, JsTrap> {
        if let Some(osid) = other_sid {
            return Ok(coll_live_pairs(self, false, osid).into_iter().map(|(k, _)| k).collect());
        }
        let kfn = keys_fn.unwrap_or(JsWord::UNDEFINED);
        let iter = self.call_word(kfn, other, &[], doc.as_deref_mut())?;
        let next_sym = self.syms.intern("next");
        let mut out = Vec::new();
        for _ in 0..1_048_576usize {
            let step = self.call_method_sym(iter, next_sym, &[], doc.as_deref_mut())?;
            let done_w = self.get_prop_by_name_val(step, "done", doc.as_deref_mut())?;
            if self.is_truthy(done_w) {
                return Ok(out);
            }
            out.push(self.get_prop_by_name_val(step, "value", doc.as_deref_mut())?);
        }
        Err(JsTrap::HeapLimitExceeded)
    }

    fn set_like_has(
        &mut self,
        other: JsWord,
        other_sid: Option<u32>,
        has_fn: Option<JsWord>,
        key: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<bool, JsTrap> {
        if let Some(osid) = other_sid {
            return Ok(ht_lookup(self, false, osid, key).is_some());
        }
        let hfn = has_fn.unwrap_or(JsWord::UNDEFINED);
        let res = self.call_word(hfn, other, &[key], doc)?;
        Ok(self.is_truthy(res))
    }

    fn exec_set_es2025_method(
        &mut self,
        recv: JsWord,
        method: &str,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let Some(sid) = recv.as_set_id() else {
            return Err(JsTrap::TypeError(format!("Set.prototype.{method} requires a Set")));
        };
        let other = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        let (other_sz, other_sid, fns) = self.set_like_keys_and_has(other, doc.as_deref_mut())?;
        let has_fn = fns.map(|(h, _)| h);
        let keys_fn = fns.map(|(_, k)| k);
        let self_keys: Vec<JsWord> = coll_live_pairs(self, false, sid)
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        let self_sz = self_keys.len() as f64;
        match method {
            "isSubsetOf" => {
                if self_sz > other_sz {
                    return Ok(JsWord::FALSE);
                }
                for k in self_keys {
                    if !self.set_like_has(other, other_sid, has_fn, k, doc.as_deref_mut())? {
                        return Ok(JsWord::FALSE);
                    }
                }
                Ok(JsWord::TRUE)
            }
            "isSupersetOf" => {
                if self_sz < other_sz {
                    return Ok(JsWord::FALSE);
                }
                let okeys = self.collect_set_like_keys(other, other_sid, keys_fn, doc)?;
                for k in okeys {
                    if ht_lookup(self, false, sid, k).is_none() {
                        return Ok(JsWord::FALSE);
                    }
                }
                Ok(JsWord::TRUE)
            }
            "isDisjointFrom" => {
                if self_sz <= other_sz {
                    for k in self_keys {
                        if self.set_like_has(other, other_sid, has_fn, k, doc.as_deref_mut())? {
                            return Ok(JsWord::FALSE);
                        }
                    }
                } else {
                    let okeys = self.collect_set_like_keys(other, other_sid, keys_fn, doc)?;
                    for k in okeys {
                        if ht_lookup(self, false, sid, k).is_some() {
                            return Ok(JsWord::FALSE);
                        }
                    }
                }
                Ok(JsWord::TRUE)
            }
            "union" | "intersection" | "difference" | "symmetricDifference" => {
                let res_id = self.sets.len() as u32;
                self.sets.push(Vec::new());
                match method {
                    "union" => {
                        for k in self_keys {
                            ht_upsert(self, false, res_id, k, JsWord::UNDEFINED);
                        }
                        let okeys = self.collect_set_like_keys(other, other_sid, keys_fn, doc)?;
                        for k in okeys {
                            ht_upsert(self, false, res_id, k, JsWord::UNDEFINED);
                        }
                    }
                    "intersection" => {
                        if self_sz <= other_sz {
                            for k in self_keys {
                                let d = doc.as_deref_mut();
                                if self.set_like_has(other, other_sid, has_fn, k, d)? {
                                    ht_upsert(self, false, res_id, k, JsWord::UNDEFINED);
                                }
                            }
                        } else {
                            let okeys = self.collect_set_like_keys(other, other_sid, keys_fn, doc)?;
                            for k in okeys {
                                if ht_lookup(self, false, sid, k).is_some() {
                                    ht_upsert(self, false, res_id, k, JsWord::UNDEFINED);
                                }
                            }
                        }
                    }
                    "difference" => {
                        for k in self_keys {
                            let d = doc.as_deref_mut();
                            if !self.set_like_has(other, other_sid, has_fn, k, d)? {
                                ht_upsert(self, false, res_id, k, JsWord::UNDEFINED);
                            }
                        }
                    }
                    _ => {
                        for k in self_keys {
                            ht_upsert(self, false, res_id, k, JsWord::UNDEFINED);
                        }
                        let okeys = self.collect_set_like_keys(other, other_sid, keys_fn, doc)?;
                        for k in okeys {
                            if ht_lookup(self, false, sid, k).is_some() {
                                ht_delete(self, false, res_id, k);
                            } else {
                                ht_upsert(self, false, res_id, k, JsWord::UNDEFINED);
                            }
                        }
                    }
                }
                Ok(JsWord::from_set_id(res_id))
            }
            _ => Err(JsTrap::TypeError(format!("unknown Set.{method}"))),
        }
    }

    fn call_add_event_listener_with_signal(
        &mut self,
        recv: JsWord,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        let ev_w = args.first().copied().unwrap_or(JsWord::UNDEFINED);
        let handler = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
        let opts = args.get(2).copied().unwrap_or(JsWord::UNDEFINED);
        if opts.as_obj_id().is_none() {
            return call_method_builtin(self, recv, "addEventListener", args, doc);
        }
        let sig = self.get_prop_by_name_val(opts, "signal", doc.as_deref_mut())?;
        let cap_w = self.get_prop_by_name_val(opts, "capture", doc.as_deref_mut())?;
        let once_w = self.get_prop_by_name_val(opts, "once", doc.as_deref_mut())?;
        let capture = self.is_truthy(cap_w);
        let once = self.is_truthy(once_w);
        if sig.as_obj_id().is_some() {
            let aborted = self.get_prop_by_name_val(sig, "aborted", doc.as_deref_mut())?;
            if self.is_truthy(aborted) {
                return Ok(JsWord::UNDEFINED);
            }
        }
        let norm_opts = if once {
            let o = self.alloc_obj(None)?;
            self.set_obj_prop_name(o, "capture", JsWord::from_bool(capture))?;
            self.set_obj_prop_name(o, "once", JsWord::TRUE)?;
            o
        } else {
            JsWord::from_bool(capture)
        };
        let res = call_method_builtin(
            self,
            recv,
            "addEventListener",
            &[ev_w, handler, norm_opts],
            doc.as_deref_mut(),
        )?;
        if let Some(sig_oid) = sig.as_obj_id() {
            if self.get_obj_prop_by_name(sig_oid, KEY_ABORT_LISTENERS).is_some() {
                let ev_name = self.format_word(ev_w);
                let remover = self.alloc_native(NativeFn::AbortRemoveListener {
                    target: recv,
                    event: ev_name,
                    handler,
                    capture,
                })?;
                let abort_s = self.alloc_str("abort".to_string());
                let _ = call_method_builtin(
                    self,
                    sig,
                    "addEventListener",
                    &[abort_s, remover],
                    doc,
                )?;
            }
        }
        Ok(res)
    }

    pub(crate) fn format_fn_to_string(&self, w: JsWord) -> String {
        if let Some(cid) = w.as_class_id() {
            if !crate::reg_intrinsics::reg_webapi::is_singleton_class(self, cid) {
                let name = self
                    .classes
                    .get(cid as usize)
                    .map(|c| self.syms.resolve(c.name))
                    .unwrap_or("");
                return if name.is_empty() {
                    "class {}".to_string()
                } else {
                    format!("class {name} {{}}")
                };
            }
        }
        "function () { [native code] }".to_string()
    }

    fn try_call_fn_method(
        &mut self,
        recv: JsWord,
        name: &str,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<Option<JsWord>, JsTrap> {
        match name {
            "call" => {
                let this_arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                let rest = args.get(1..).unwrap_or(&[]);
                Ok(Some(self.call_word(recv, this_arg, rest, doc)?))
            }
            "apply" => {
                let this_arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                let arr_args = args
                    .get(1)
                    .and_then(|&w| w.as_arr_id())
                    .and_then(|aid| self.arrays.get(aid as usize).cloned())
                    .unwrap_or_default();
                Ok(Some(self.call_word(recv, this_arg, &arr_args, doc)?))
            }
            "bind" => {
                let this_arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
                let bound_args = args.get(1..).unwrap_or(&[]).to_vec();
                Ok(Some(self.alloc_native(NativeFn::BoundFn {
                    func: recv,
                    this_val: this_arg,
                    bound_args,
                })?))
            }
            "toString" => Ok(Some(self.alloc_str(self.format_fn_to_string(recv)))),
            _ => Ok(None),
        }
    }

    pub(crate) fn call_method_sym(
        &mut self,
        recv: JsWord,
        sym: SymId,
        args: &[JsWord],
        mut doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        if sym == self.sym_dunder_proto && !self.is_allowed_dunder_proto_read(recv) {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        if sym == self.sym_constructor && recv.as_host() == Some(HostBuiltin::Window) {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        if let Some(oid) = recv.as_obj_id() {
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&oid) {
                let prop_name = self.syms.resolve(sym).to_string();
                let f = self.proxy_get_prop_depth(oid, &prop_name, recv, doc.as_deref_mut(), 0)?;
                return self.call_word(f, recv, args, doc);
            }
            if sym == self.sym_next
                && self.get_obj_prop_by_name(oid, KEY_ITER_DONE) == Some(JsWord::TRUE)
            {
                let res = self.alloc_obj(None)?;
                self.set_obj_prop_name(res, "value", JsWord::UNDEFINED)?;
                self.set_obj_prop_name(res, "done", JsWord::TRUE)?;
                return Ok(res);
            }
            if self.accessor_syms.contains(&sym.0) {
                if let Some(f) = self.try_get_accessor_prop(recv, oid, sym, doc.as_deref_mut())? {
                    return self.call_word(f, recv, args, doc);
                }
            }
            if let Some(o) = self.objects.get(oid as usize) {
                if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                    let f = o.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED);
                    return self.call_word(f, recv, args, doc);
                }
                if let Some(pid) = o
                    .class_id
                    .and_then(|cid| self.lookup_class_method(cid, sym))
                    .or_else(|| self.user_proto_method_pid(oid, sym))
                {
                    return self.exec_class_frame(pid, recv, args, doc);
                }
                if o.sealed_proto {
                    let prop_name = self.syms.resolve(sym).to_string();
                    if let Some(f) = self.get_builtin_proto_method_mut(oid, &prop_name)? {
                        return self.call_word(f, recv, args, doc);
                    }
                }
            }
            let prop_name = self.syms.resolve(sym).to_string();
            let gsym = self.syms.get(&format!("{PREFIX_GET}{prop_name}"));
            if let Some(gs) = gsym {
                if let Some(pid) = self
                    .user_proto_class_id(oid)
                    .and_then(|cid| self.lookup_class_method(cid, gs))
                {
                    let f = self.exec_class_frame(pid, recv, &[], doc.as_deref_mut())?;
                    return self.call_word(f, recv, args, doc);
                }
            }
            let mut cur_proto = self.objects.get(oid as usize).and_then(|o| o.proto);
            for _ in 0..16 {
                let Some(poid) = cur_proto else { break; };
                if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&poid) {
                    let f = self.proxy_get_prop_depth(poid, &prop_name, recv, doc.as_deref_mut(), 0)?;
                    return self.call_word(f, recv, args, doc);
                }
                if self.accessor_syms.contains(&sym.0) {
                    if let Some(f) = self.try_get_accessor_prop(recv, poid, sym, doc.as_deref_mut())? {
                        return self.call_word(f, recv, args, doc);
                    }
                }
                let (slot_fn, class_pid, getter_pid, is_sealed, next_proto) = match self.objects.get(poid as usize) {
                    Some(po) => (
                        self.shapes
                            .lookup(po.shape, sym)
                            .map(|slot| po.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED)),
                        self.user_proto_class_id(poid).and_then(|cid| self.lookup_class_method(cid, sym)),
                        gsym.and_then(|gs| self.user_proto_class_id(poid).and_then(|cid| self.lookup_class_method(cid, gs))),
                        po.sealed_proto,
                        po.proto,
                    ),
                    None => break,
                };
                if let Some(f) = slot_fn {
                    return self.call_word(f, recv, args, doc);
                }
                if let Some(pid) = class_pid {
                    return self.exec_class_frame(pid, recv, args, doc);
                }
                if let Some(gpid) = getter_pid {
                    let f = self.exec_class_frame(gpid, recv, &[], doc.as_deref_mut())?;
                    return self.call_word(f, recv, args, doc);
                }
                if is_sealed {
                    if let Some(f) = self.get_builtin_proto_method_mut(poid, &prop_name)? {
                        return self.call_word(f, recv, args, doc);
                    }
                }
                cur_proto = next_proto;
            }
        } else if recv.as_class_id().is_none() {
            if let Some(poid) = self.get_callable_props_oid(recv) {
                if self.accessor_syms.contains(&sym.0) {
                    if let Some(f) = self.try_get_accessor_prop(recv, poid, sym, doc.as_deref_mut())? {
                        return self.call_word(f, recv, args, doc);
                    }
                }
                if let Some(o) = self.objects.get(poid as usize) {
                    if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                        let f = o.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED);
                        return self.call_word(f, recv, args, doc);
                    }
                }
            }
        }
        if recv.as_func_id().is_some()
            || recv.as_nat_id().is_some()
            || recv.as_host().is_some_and(is_callable_host)
        {
            let name = self.syms.resolve(sym).to_string();
            if let Some(nid) = recv.as_nat_id() {
                if matches!(self.native_fns.get(nid as usize), Some(NativeFn::ReflectObj)) {
                    if REFLECT_METHODS.contains(&name.as_str()) {
                        return self.exec_reflect_method(&name, args, doc);
                    }
                    if crate::vm::reg_intrinsics_std::is_object_proto_method(&name) {
                        return crate::vm::reg_intrinsics_std::call_object_proto_method(
                            self, recv, &name, args, doc,
                        );
                    }
                    return Err(JsTrap::TypeError(format!("Reflect.{name} is not a function")));
                }
                if matches!(self.native_fns.get(nid as usize), Some(NativeFn::ProxyCtor)) && name == "revocable" {
                    return self.exec_proto_tearoff(
                        BuiltInProtoKind::Object,
                        "__proxy_revocable",
                        recv,
                        args,
                        doc,
                    );
                }
            }
            if name == "constructor" {
                return Err(JsTrap::DynamicCodeForbidden);
            }
            if matches!(name.as_str(), "call" | "apply" | "bind") {
                if let Some(res) = self.try_call_fn_method(recv, &name, args, doc.as_deref_mut())? {
                    return Ok(res);
                }
                return Err(JsTrap::TypeError(format!("unknown method {name}")));
            }
            if let Some(nid) = recv.as_nat_id() {
                match self.native_fns.get(nid as usize) {
                    Some(NativeFn::DateCtor) => match name.as_str() {
                        "now" => return Ok(JsWord::from_num(epoch_ms())),
                        "parse" => {
                            let s = args.first().map(|&w| self.format_word(w)).unwrap_or_default();
                            return Ok(JsWord::from_num(parse_date_ms(&s)));
                        }
                        "UTC" => return Ok(JsWord::from_num(date_parts_to_ms(self, args))),
                        _ => {}
                    },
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
                        "isSafeInteger" => {
                            let res = args
                                .first()
                                .and_then(|&w| w.as_f64())
                                .is_some_and(|n| n.is_finite() && n.fract() == 0.0 && n.abs() <= 9_007_199_254_740_991.0);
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
                    Some(NativeFn::StringCtor) if name == "fromCodePoint" => {
                        return self.exec_proto_tearoff(
                            BuiltInProtoKind::String,
                            "__static_fromCodePoint",
                            recv,
                            args,
                            doc,
                        );
                    }
                    Some(NativeFn::StringCtor) if name == "raw" => {
                        return self.exec_proto_tearoff(
                            BuiltInProtoKind::String,
                            "__static_raw",
                            recv,
                            args,
                            doc,
                        );
                    }
                    Some(NativeFn::BigIntCtor) if matches!(name.as_str(), "asUintN" | "asIntN") => {
                        return self.eval_bigint_wrap(name == "asIntN", args);
                    }
                    _ => {}
                }
            }
        }
        if recv.as_host() == Some(HostBuiltin::Window) {
            let name = self.syms.resolve(sym).to_string();
            self.check_prop_read_guard(recv, &name)?;
            if is_forbidden_global(&name) { return Err(JsTrap::DynamicCodeForbidden); }
            if let Some(&f) = self.globals.get(&sym) {
                return self.call_word(f, recv, args, doc);
            }
            if let Some(f) = self.lookup_window_proto_prop(sym, doc.as_deref_mut())? {
                return self.call_word(f, recv, args, doc);
            }
            if name == "addEventListener" {
                return self.call_add_event_listener_with_signal(recv, args, doc);
            }
            return call_method_builtin(self, recv, &name, args, doc);
        }
        if let Some(nid) = recv.as_nat_id() {
            if matches!(self.native_fns.get(nid as usize), Some(NativeFn::SymbolCtor)) {
                let name = self.syms.resolve(sym).to_string();
                if let Some(fn_w) = self.get_symbol_static_prop(&name)? {
                    return self.call_word(fn_w, recv, args, doc);
                }
            }
        }
        if let Some(sid) = recv.as_str_id() {
            if let Some(desc_opt) = self.sym_descs.get(&sid).cloned() {
                let name = self.syms.resolve(sym);
                if name == "toString" {
                    let s = format!("Symbol({})", desc_opt.as_deref().unwrap_or(""));
                    return Ok(self.alloc_str(s));
                }
                if name == "valueOf" {
                    return Ok(recv);
                }
            }
        }
        if let Some(cid) = recv.as_class_id() {
            match self.lookup_class_static_prop(cid, sym) {
                Some(ClassStaticLookup::Prop(f)) => return self.call_word(f, recv, args, doc),
                Some(ClassStaticLookup::Method(pid)) => return self.exec_class_frame(pid, recv, args, doc),
                None => {
                    let gname = self.syms.resolve(sym);
                    if let Some(gsym) = self.syms.get(&format!("{PREFIX_GET}{gname}")) {
                        if let Some(ClassStaticLookup::Method(pid)) = self.lookup_class_static_prop(cid, gsym) {
                            let f = self.exec_class_frame(pid, recv, &[], doc.as_deref_mut())?;
                            return self.call_word(f, recv, args, doc);
                        }
                    }
                }
            }
            if !crate::reg_intrinsics::reg_webapi::is_singleton_class(self, cid) {
                let name = self.syms.resolve(sym).to_string();
                if let Some(res) = self.try_call_fn_method(recv, &name, args, doc.as_deref_mut())? {
                    return Ok(res);
                }
            }
        }
        if let Some(oid) = self.get_callable_props_oid(recv) {
            if let Some(o) = self.objects.get(oid as usize) {
                if let Some(slot) = self.shapes.lookup(o.shape, sym) {
                    let f = o.slots.get(usize::from(slot)).copied().unwrap_or(JsWord::UNDEFINED);
                    return self.call_word(f, recv, args, doc);
                }
            }
        }
        if let Some(eid) = recv.as_elem_id() {
            if !self.accessors.is_empty() {
                if let Some(exp_oid) = self.elem_expandos.get(&eid).copied() {
                    if let Some(f) = self.try_get_accessor_prop(recv, exp_oid, sym, doc.as_deref_mut())? {
                        return self.call_word(f, recv, args, doc);
                    }
                }
            }
            if let Some(f) = self.get_elem_expando(eid, sym) {
                return self.call_word(f, recv, args, doc);
            }
            let name = self.syms.resolve(sym).to_string();
            if let Some(f) = self.try_get_ce_elem_prop(recv, eid, sym, &name, doc.as_deref_mut())? {
                return self.call_word(f, recv, args, doc);
            }
            if name == "addEventListener" {
                return self.call_add_event_listener_with_signal(recv, args, doc);
            }
            return call_method_builtin(self, recv, &name, args, doc.as_deref_mut());
        }
        if let Some(aid) = recv.as_arr_id() {
            if let Some(&cid) = self.arr_class_id.get(&aid) {
                if let Some(pid) = self.lookup_class_method(cid, sym) {
                    return self.exec_class_frame(pid, recv, args, doc);
                }
            }
        }
        let name = self.syms.resolve(sym).to_string();
        if recv.as_host() == Some(HostBuiltin::Document) {
            if let Some(f) = self.try_get_document_proto_method(sym)? {
                return self.call_word(f, recv, args, doc);
            }
        }
        if name == "call" && !self.is_callable_word(recv) {
            return Err(JsTrap::TypeError(format!("not callable: {}", self.format_word(recv))));
        }
        if name == "addEventListener" {
            return self.call_add_event_listener_with_signal(recv, args, doc);
        }
        if recv.as_set_id().is_some() && Self::is_set_es2025_method(&name) {
            return self.exec_set_es2025_method(recv, &name, args, doc);
        }
        call_method_builtin(self, recv, &name, args, doc)
    }

    fn ensure_elem_proto_slot(
        &mut self,
        elem_w: JsWord,
        proto_w: Option<JsWord>,
    ) -> Result<(), JsTrap> {
        if let (Some(eid), Some(pw)) = (elem_w.as_elem_id(), proto_w) {
            let proto_sym = self.syms.intern(SENTINEL_PROTO);
            if self.get_elem_expando(eid, proto_sym).is_none() {
                let oid = self.ensure_elem_expando_oid(eid)?;
                self.write_obj_slot_sym_raw(oid, proto_sym, pw)?;
            }
        }
        Ok(())
    }

    pub(crate) fn construct_custom_element(
        &mut self,
        ctor: JsWord,
        elem_w: JsWord,
        doc: &mut Document,
    ) -> Result<JsWord, JsTrap> {
        let proto_w = self.resolve_proto_prop_mut(ctor)?;
        self.ensure_elem_proto_slot(elem_w, proto_w)?;
        let prev_nt = self.current_new_target;
        let prev_ce_len = self.ce_construct_stack.len();
        self.current_new_target = ctor;
        self.ce_construct_stack.push(elem_w);
        let (target, eff_args) = self.unwrap_bound_ctor(ctor, &[]);
        let res = if let Some(cid) = target.as_class_id() {
            self.construct_class_in_place(cid, elem_w, &eff_args, Some(doc), 0)
        } else if self.is_callable_word(target) {
            self.call_word(target, elem_w, &eff_args, Some(doc))
        } else {
            Ok(elem_w)
        };
        self.ce_construct_stack.truncate(prev_ce_len);
        self.current_new_target = prev_nt;
        res
    }

    pub(crate) fn new_call(
        &mut self,
        ctor: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        self.new_call_with_target_at_site(ctor, args, ctor, doc, 0)
    }

    pub(crate) fn new_call_at_site(
        &mut self,
        ctor: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
        alloc_site: u32,
    ) -> Result<JsWord, JsTrap> {
        self.new_call_with_target_at_site(ctor, args, ctor, doc, alloc_site)
    }

    pub(crate) fn new_call_with_target(
        &mut self,
        ctor: JsWord,
        args: &[JsWord],
        new_target: JsWord,
        doc: Option<&mut Document>,
    ) -> Result<JsWord, JsTrap> {
        self.new_call_with_target_at_site(ctor, args, new_target, doc, 0)
    }

    pub(crate) fn new_call_with_target_at_site(
        &mut self,
        ctor: JsWord,
        args: &[JsWord],
        new_target: JsWord,
        doc: Option<&mut Document>,
        alloc_site: u32,
    ) -> Result<JsWord, JsTrap> {
        let prev_nt = self.current_new_target;
        self.current_new_target = new_target;
        let res = self.new_call_inner_at_site(ctor, args, doc, alloc_site);
        self.current_new_target = prev_nt;
        res
    }

    fn new_call_inner_at_site(
        &mut self,
        ctor: JsWord,
        args: &[JsWord],
        doc: Option<&mut Document>,
        alloc_site: u32,
    ) -> Result<JsWord, JsTrap> {
        let nt_proto_oid = if self.current_new_target != ctor && !self.current_new_target.is_nullish() {
            self.resolve_proto_prop_mut(self.current_new_target)?.and_then(|w| w.as_obj_id())
        } else {
            None
        };
        if let Some(fid) = ctor.as_func_id() {
            let cl = self
                .closures
                .get(fid as usize)
                .cloned()
                .ok_or_else(|| JsTrap::TypeError("bad func".to_string()))?;
            if self
                .protos
                .get(cl.proto_id as usize)
                .is_some_and(|p| p.code.is_generator && !p.code.is_async)
            {
                return Err(JsTrap::TypeError(
                    "Generator function is not a constructor".to_string(),
                ));
            }
            let proto_oid = if let Some(p) = nt_proto_oid {
                Some(p)
            } else if self.is_user_closure(ctor).is_some() {
                self.get_or_create_user_proto(ctor)?.and_then(|w| w.as_obj_id())
            } else {
                None
            };
            let inst = self.alloc_obj_with_proto_at_site(None, proto_oid, false, false, alloc_site)?;
            let ret = self.exec_frame(cl.proto_id, inst, args, &cl.upvals, doc)?;
            return Ok(if is_obj_override(ret) { ret } else { inst });
        }
        if let Some(cid) = ctor.as_class_id() {
            if self.is_web_element_class(cid) && !self.ce_construct_stack.is_empty() {
                if let Some(elem_w) = self.ce_construct_stack.pop() {
                    let pw = nt_proto_oid.map(JsWord::from_obj_id);
                    self.ensure_elem_proto_slot(elem_w, pw)?;
                    return Ok(elem_w);
                }
            }
            let proto_oid = if let Some(p) = nt_proto_oid {
                Some(p)
            } else if self.is_user_class(ctor).is_some() {
                self.get_or_create_user_proto(ctor)?.and_then(|w| w.as_obj_id())
            } else {
                self.get_user_fn_proto_oid_ro(ctor)
            };
            let inst = self.alloc_obj_with_proto_at_site(Some(cid), proto_oid, false, false, alloc_site)?;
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
                NativeFn::FunctionCtor => return Err(JsTrap::DynamicCodeForbidden),
                NativeFn::ErrorCtor(kind) => self.alloc_error_obj(kind, args),
                NativeFn::ImageCtor => self.alloc_image_obj(),
                NativeFn::RegExpCtor => {
                    let (pat, flg) = self.regexp_args(args);
                    self.alloc_regexp(&pat, &flg)
                }
                NativeFn::StringCtor => {
                    let s = self.eval_string_ctor_arg(args, false, doc)?;
                    Ok(self.alloc_str(s))
                }
                NativeFn::NumberCtor => {
                    let n = match args.first().copied() {
                        Some(w) => if let Some(bid) = w.as_bigint_id() {
                            self.bigint_val(bid) as f64
                        } else {
                            self.to_num(w)
                        },
                        None => 0.0,
                    };
                    Ok(JsWord::from_num(n))
                }
                NativeFn::BooleanCtor => {
                    let b = args.first().is_some_and(|&w| self.is_truthy(w));
                    let proto_oid = self.resolve_proto_prop_mut(ctor)?.and_then(|w| w.as_obj_id());
                    let inst = self.alloc_obj_with_proto(None, proto_oid, false, false)?;
                    self.init_prim_wrapper(inst, JsWord::from_bool(b))
                }
                NativeFn::ProxyCtor => self.alloc_proxy_obj(args),
                NativeFn::BoundFn { func, bound_args, .. } => {
                    let mut combined = bound_args;
                    combined.extend_from_slice(args);
                    self.new_call(func, &combined, doc)
                }
                _ => Err(JsTrap::TypeError(format!("not a constructor: {}", self.format_word(ctor)))),
            };
        }
        if let Some(host) = ctor.as_host() {
            return new_builtin_ctor(self, host, args, doc);
        }
        if let Some(oid) = ctor.as_obj_id() {
            if !self.proxy_targets.is_empty() && self.proxy_targets.contains_key(&oid) {
                return self.proxy_construct_depth(oid, args, ctor, doc, 0);
            }
            let hook = self
                .get_obj_prop_by_name(oid, "__new__")
                .or_else(|| self.get_obj_prop_by_name(oid, "construct"))
                .or_else(|| self.get_obj_prop_by_name(oid, "__call__"));
            if let Some(f) = hook {
                if f.as_func_id().is_some() || f.as_nat_id().is_some() || f.as_class_id().is_some() {
                    let inst = self.alloc_obj(None)?;
                    let ret = self.call_word(f, inst, args, doc)?;
                    return Ok(if is_obj_override(ret) { ret } else { inst });
                }
            }
            return call_method_builtin(self, ctor, "__new__", args, doc);
        }
        Err(JsTrap::TypeError(format!("not a constructor: {}", self.format_word(ctor))))
    }

    fn eval_iter_next(&mut self, this_val: JsWord) -> Result<JsWord, JsTrap> {
        let Some(oid) = this_val.as_obj_id() else {
            return Err(JsTrap::TypeError("Iterator.next called on non-object".to_string()));
        };
        let done_flag = self.get_obj_prop_by_name(oid, KEY_ITER_DONE) == Some(JsWord::TRUE);
        let idx = self.get_obj_prop_by_name(oid, KEY_ITER_IDX).and_then(|w| w.as_int()).unwrap_or(0).max(0) as usize;
        let items_w = self.get_obj_prop_by_name(oid, KEY_ITER_ITEMS).unwrap_or(JsWord::UNDEFINED);
        let item = if done_flag {
            None
        } else {
            items_w.as_arr_id().and_then(|aid| self.arrays.get(aid as usize).and_then(|a| a.get(idx).copied()))
        };
        let res = self.alloc_obj(None)?;
        if let Some(val) = item {
            self.set_obj_prop_name(this_val, KEY_ITER_IDX, JsWord::from_int((idx + 1) as i32))?;
            self.set_obj_prop_name(res, "value", val)?;
            self.set_obj_prop_name(res, "done", JsWord::FALSE)?;
        } else {
            self.set_obj_prop_name(this_val, KEY_ITER_DONE, JsWord::TRUE)?;
            self.set_obj_prop_name(res, "value", JsWord::UNDEFINED)?;
            self.set_obj_prop_name(res, "done", JsWord::TRUE)?;
        }
        Ok(res)
    }

    fn eval_bigint_ctor(&mut self, w: JsWord) -> Result<JsWord, JsTrap> {
        if w.is_bigint() {
            return Ok(w);
        }
        if w == JsWord::TRUE {
            return self.alloc_bigint(1);
        }
        if w == JsWord::FALSE {
            return self.alloc_bigint(0);
        }
        if let Some(i) = w.as_int() {
            return self.alloc_bigint(i128::from(i));
        }
        if let Some(n) = w.as_f64() {
            if !n.is_finite() || n.fract() != 0.0 {
                return Err(JsTrap::TypeError("Cannot convert non-integer number to BigInt".to_string()));
            }
            if !(-170_141_183_460_469_231_731_687_303_715_884_105_728.0..170_141_183_460_469_231_731_687_303_715_884_105_728.0).contains(&n) {
                return Err(JsTrap::TypeError("Number out of i128 BigInt range".to_string()));
            }
            return self.alloc_bigint(n as i128);
        }
        if let Some(sid) = w.as_str_id() {
            let s = self.strings.get(sid as usize).cloned().unwrap_or_default();
            let v = crate::reg_vm::parse_bigint(&s)?;
            return self.alloc_bigint(v);
        }
        Err(JsTrap::TypeError("Cannot convert value to BigInt".to_string()))
    }

    fn eval_bigint_wrap(&mut self, is_signed: bool, args: &[JsWord]) -> Result<JsWord, JsTrap> {
        let bits_num = args.first().map_or(0.0, |&w| self.to_num(w));
        if !bits_num.is_finite() || bits_num < 0.0 {
            return Err(JsTrap::TypeError("BigInt bit width must be non-negative".to_string()));
        }
        let bits = if bits_num >= 128.0 { 128u32 } else { bits_num.trunc() as u32 };
        let val_w = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
        let Some(bid) = val_w.as_bigint_id() else {
            return Err(JsTrap::TypeError("BigInt.asUintN/asIntN requires a BigInt".to_string()));
        };
        let v = self.bigint_val(bid);
        let out = if bits == 0 {
            0
        } else if !is_signed {
            if bits <= 127 {
                let mask = (1u128 << bits) - 1;
                ((v as u128) & mask) as i128
            } else if v >= 0 {
                v
            } else {
                (v as u128) as i128
            }
        } else if bits <= 127 {
            let shift = 128 - bits;
            v.wrapping_shl(shift).wrapping_shr(shift)
        } else {
            v
        };
        self.alloc_bigint(out)
    }

    pub(crate) fn drain_microtasks(&mut self, mut doc: Option<&mut Document>) -> Result<(), JsTrap> {
        let mut guard: usize = 0;
        let mut wave_cutoff: u64 = u64::MAX;
        loop {
            while let Some(task) = self.microtasks.pop_front() {
                guard = guard.saturating_add(1);
                self.fuel_used = self.fuel_used.saturating_add(1);
                if guard > 4_096 || self.fuel_used >= self.fuel_limit {
                    self.record_cold_drain_trace(task.cb, "microtask_drain");
                    self.microtasks.clear();
                    return Err(JsTrap::FuelExhausted);
                }
                let Some(cb) = task.cb else {
                    if let Some(tp) = task.target_prom {
                        self.settle_promise(tp, task.is_reject, task.arg)?;
                    }
                    continue;
                };
                self.last_exc = JsWord::UNDEFINED;
                match self.call_word(cb, JsWord::UNDEFINED, &[task.arg], doc.as_deref_mut()) {
                    Ok(out) => {
                        if let Some(tp) = task.target_prom {
                            self.settle_promise(tp, false, out)?;
                        }
                    }
                    Err(trap) => {
                        let catch_tp = task.target_prom.filter(|_| is_catchable(&trap));
                        let Some(tp) = catch_tp else {
                            return Err(trap);
                        };
                        let err_w = self.trap_err_word(&trap);
                        self.settle_promise(tp, true, err_w)?;
                    }
                }
            }
            crate::reg_intrinsics::reg_webapi::flush_microtask_observers(self, doc.as_deref_mut())?;
            if !self.microtasks.is_empty() {
                guard = guard.saturating_add(1);
                if guard > 4_096 {
                    self.record_cold_drain_trace(None, "microtask_drain");
                    self.microtasks.clear();
                    return Err(JsTrap::FuelExhausted);
                }
                continue;
            }
            let coop_loop = self
                .syms
                .get(crate::reg_intrinsics::reg_webapi::KEY_COOP_LOOP_FLAG)
                .and_then(|s| self.globals.get(&s))
                .is_some_and(|&w| self.is_truthy(w));
            if coop_loop || self.timers.is_empty() {
                break;
            }
            if wave_cutoff == u64::MAX {
                wave_cutoff = self.next_timer_seq.saturating_add(1);
            }
            let Some(timer) = self.pop_ready_timer(wave_cutoff) else {
                break;
            };
            guard = guard.saturating_add(1);
            self.fuel_used = self.fuel_used.saturating_add(1);
            if guard > 4_096 || self.fuel_used >= self.fuel_limit {
                self.record_cold_drain_trace(Some(timer.cb), "timer_drain");
                self.microtasks.clear();
                return Err(JsTrap::FuelExhausted);
            }
            let t_args = self.timer_args.remove(&timer.seq).unwrap_or_default();
            if let Err(trap) = self.call_word(timer.cb, JsWord::UNDEFINED, &t_args, doc.as_deref_mut()) {
                if is_catchable(&trap) {
                    self.blocked_traps.push(trap);
                } else {
                    self.microtasks.clear();
                    return Err(trap);
                }
            }
        }
        Ok(())
    }

    fn pop_ready_timer(&mut self, wave_cutoff: u64) -> Option<TimerEntry> {
        let mut best: Option<(usize, u64, u64)> = None;
        for (i, t) in self.timers.iter().enumerate() {
            if t.seq >= wave_cutoff && t.delay_ms >= 16 {
                continue;
            }
            let key = (t.delay_ms, t.seq);
            if best.is_none_or(|(_, d, s)| key < (d, s)) {
                best = Some((i, t.delay_ms, t.seq));
            }
        }
        let (idx, _, _) = best?;
        (idx < self.timers.len()).then(|| self.timers.remove(idx))
    }
}
