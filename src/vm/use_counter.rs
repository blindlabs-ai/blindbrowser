//! Opt-in zero-production-overhead diagnostic UseCounter for caught exceptions
//! and undefined property/method lookups.

use crate::nanbox::{HostBuiltin, JsWord, SymId};
use crate::reg_bytecode::Inst;
use crate::reg_vm::{BuiltInProtoKind, RegVm};
use crate::zero_js_ast::JsTrap;
use std::cell::Cell;
use std::collections::BTreeMap;
use std::fmt::Write as _;

pub const MAX_USECOUNTER_KEYS: usize = 512;
pub const MAX_USECOUNTER_KEY_LEN: usize = 160;

thread_local! {
    static USE_COUNTER_THREAD_DEFAULT: Cell<bool> = const { Cell::new(false) };
}

pub fn set_thread_use_counter_default(enabled: bool) {
    USE_COUNTER_THREAD_DEFAULT.with(|c| c.set(enabled));
}

pub fn thread_use_counter_default() -> bool {
    USE_COUNTER_THREAD_DEFAULT.with(Cell::get)
}

/// RAII guard enabling default UseCounter attachment on newly constructed
/// `RegVm` instances on the current thread.
pub struct UseCounterThreadGuard {
    prev: bool,
}

impl UseCounterThreadGuard {
    pub fn enable() -> Self {
        let prev = thread_use_counter_default();
        set_thread_use_counter_default(true);
        Self { prev }
    }
}

impl Drop for UseCounterThreadGuard {
    fn drop(&mut self) {
        set_thread_use_counter_default(self.prev);
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UseCounter {
    pub caught_exceptions: BTreeMap<String, u64>,
    pub undefined_props: BTreeMap<String, u64>,
    pub overflow_caught_exceptions: u64,
    pub overflow_undefined_props: u64,
}

impl UseCounter {
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a caught `try/catch` exception normalized as `<kind>: <detail>`.
    pub fn record_caught_exception(&mut self, kind: &str, detail: &str) {
        let k = sanitize_fragment(kind, 48);
        let d = sanitize_fragment(detail, 108);
        let key = if k.is_empty() && d.is_empty() {
            "Error".to_string()
        } else {
            join_pair(&k, &d, ": ")
        };
        record_bounded(
            &mut self.caught_exceptions,
            &mut self.overflow_caught_exceptions,
            truncate_utf8(&key, MAX_USECOUNTER_KEY_LEN).to_string(),
        );
    }

    /// Records an `undefined` property/method lookup as `<receiver_kind>.<prop_name>`,
    /// skipping internal `\x01` keys and numeric array indices.
    pub fn record_undefined_prop(&mut self, receiver_kind: &str, prop_name: &str) {
        if should_ignore_prop_name(prop_name) {
            return;
        }
        let recv = sanitize_fragment(receiver_kind, 40);
        let prop = sanitize_fragment(prop_name, 118);
        if prop.is_empty() {
            return;
        }
        let key = join_pair(&recv, &prop, ".");
        record_bounded(
            &mut self.undefined_props,
            &mut self.overflow_undefined_props,
            truncate_utf8(&key, MAX_USECOUNTER_KEY_LEN).to_string(),
        );
    }

    /// Serializes telemetry as ranked JSON sorted descending by hit count.
    pub fn to_json(&self) -> String {
        let exc_total: u64 = self.caught_exceptions.values().copied().sum();
        let prop_total: u64 = self.undefined_props.values().copied().sum();
        let mut out = String::with_capacity(1024);
        let _ = writeln!(out, "{{");
        let _ = writeln!(out, "  \"max_keys\": {MAX_USECOUNTER_KEYS},");
        let _ = writeln!(out, "  \"caught_exceptions_total\": {exc_total},");
        let _ = writeln!(out, "  \"undefined_props_total\": {prop_total},");
        let _ = writeln!(
            out,
            "  \"overflow_caught_exceptions\": {},",
            self.overflow_caught_exceptions
        );
        let _ = writeln!(
            out,
            "  \"overflow_undefined_props\": {},",
            self.overflow_undefined_props
        );
        write_ranked_map(&mut out, "caught_exceptions", &self.caught_exceptions, true);
        write_ranked_map(&mut out, "undefined_props", &self.undefined_props, false);
        out.push('}');
        out
    }
}

impl RegVm {
    #[cold]
    #[inline(never)]
    pub(crate) fn record_usecounter_caught_trap(&mut self, trap: &JsTrap) {
        let Some(uc) = self.use_counter.as_mut() else {
            return;
        };
        match trap {
            JsTrap::TypeError(msg) => uc.record_caught_exception("TypeError", msg),
            JsTrap::ParseError(msg) => uc.record_caught_exception("SyntaxError", msg),
            JsTrap::CallDepthExceeded => {
                uc.record_caught_exception("RangeError", "Maximum call stack size exceeded");
            }
            JsTrap::DynamicCodeForbidden => {
                uc.record_caught_exception("EvalError", "Dynamic code evaluation blocked");
            }
            JsTrap::PrototypePollutionBlocked => {
                uc.record_caught_exception("PrototypePollutionBlocked", "");
            }
            JsTrap::EgressBlocked(msg) => uc.record_caught_exception("EgressBlocked", msg),
            JsTrap::FuelExhausted => uc.record_caught_exception("FuelExhausted", ""),
            JsTrap::HeapLimitExceeded => uc.record_caught_exception("HeapLimitExceeded", ""),
            JsTrap::RuntimeError(msg) => {
                if let Some((kind, detail)) = msg.split_once(": ") {
                    if !kind.is_empty()
                        && kind.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                    {
                        uc.record_caught_exception(kind, detail);
                        return;
                    }
                }
                if !msg.is_empty() && msg.bytes().all(|b| b.is_ascii_alphabetic()) {
                    uc.record_caught_exception(msg, "");
                } else {
                    uc.record_caught_exception("RuntimeError", msg);
                }
            }
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn record_usecounter_non_obj_undefined(
        &mut self,
        obj: JsWord,
        prop_name: &str,
        sym: SymId,
    ) {
        if self.use_counter.is_none() || should_ignore_prop_name(prop_name) {
            return;
        }
        if let Some(eid) = obj.as_elem_id() {
            if self.get_elem_expando(eid, sym).is_some() {
                return;
            }
        }
        let recv_kind = self.usecounter_receiver_kind(obj).to_string();
        if let Some(uc) = self.use_counter.as_mut() {
            uc.record_undefined_prop(&recv_kind, prop_name);
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn peek_usecounter_obj_lookup(
        &self,
        op_u8: u8,
        reg_base: usize,
        reg_len: usize,
        inst: Inst,
    ) -> Option<(JsWord, JsWord)> {
        if !matches!(op_u8, 41 | 43 | 44 | 46 | 66 | 68) {
            return None;
        }
        let recv = self.get_r(reg_base, reg_len, inst.b());
        recv.as_obj_id()?;
        let key_w = if op_u8 == 44 || op_u8 == 46 {
            self.get_r(reg_base, reg_len, inst.c())
        } else {
            JsWord::UNDEFINED
        };
        Some((recv, key_w))
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn record_usecounter_obj_lookup_miss(
        &mut self,
        site: (u32, usize, u8, Inst),
        recv: JsWord,
        key_w: JsWord,
        reg_span: (usize, usize),
    ) {
        let (proto_id, op_pc, op_u8, inst) = site;
        let (reg_base, reg_len) = reg_span;
        if self.use_counter.is_none()
            || self.get_r(reg_base, reg_len, inst.a()) != JsWord::UNDEFINED
        {
            return;
        }
        let Some(oid) = recv.as_obj_id() else {
            return;
        };
        if self.proxy_targets.contains_key(&oid) || self.accessor_oids.contains(&oid) {
            return;
        }
        let (prop_name, sym_opt) = if op_u8 == 44 || op_u8 == 46 {
            let name = self.format_word(key_w);
            let sym = self.syms.get(&name);
            (name, sym)
        } else {
            let is_wide = op_u8 >= 66;
            let site_idx = if is_wide {
                self.protos
                    .get(proto_id as usize)
                    .and_then(|p| p.code.ops.get(op_pc.saturating_add(1)))
                    .map_or(0, |i| i.0 as usize)
            } else {
                inst.c()
            };
            let Some(sym) = self
                .protos
                .get(proto_id as usize)
                .and_then(|p| p.prop_sites.get(site_idx))
                .map(|s| s.sym)
            else {
                return;
            };
            (self.syms.resolve(sym).to_string(), Some(sym))
        };
        if should_ignore_prop_name(&prop_name) {
            return;
        }
        let has_own = self.objects.get(oid as usize).is_some_and(|o| {
            sym_opt.is_some_and(|sym| self.shapes.lookup(o.shape, sym).is_some())
        });
        if has_own {
            return;
        }
        let recv_kind = self.usecounter_receiver_kind(recv).to_string();
        if let Some(uc) = self.use_counter.as_mut() {
            uc.record_undefined_prop(&recv_kind, &prop_name);
        }
    }

    fn usecounter_receiver_kind(&self, obj: JsWord) -> &str {
        if let Some(h) = obj.as_host() {
            return match h {
                HostBuiltin::Console => "Console",
                HostBuiltin::Math => "Math",
                HostBuiltin::Object => "Object",
                HostBuiltin::Json => "JSON",
                HostBuiltin::Crypto => "Crypto",
                HostBuiltin::Zero => "Zero",
                HostBuiltin::Promise => "Promise",
                HostBuiltin::Document => "Document",
                HostBuiltin::BlindFetch => "BlindFetch",
                HostBuiltin::Array => "Array",
                HostBuiltin::MapCtor => "Map",
                HostBuiltin::SetCtor => "Set",
                HostBuiltin::Uint8ArrayCtor => "Uint8Array",
                HostBuiltin::Window => "Window",
                HostBuiltin::Location => "Location",
                HostBuiltin::Navigator => "Navigator",
                HostBuiltin::Fetch => "Fetch",
                HostBuiltin::SetTimeout | HostBuiltin::QueueMicrotask => "Function",
            };
        }
        if obj.as_elem_id().is_some() {
            return "Element";
        }
        if let Some(oid) = obj.as_obj_id() {
            if let Some(o) = self.objects.get(oid as usize) {
                if let Some(cid) = o.class_id {
                    if let Some(c) = self.classes.get(cid as usize) {
                        let name = self.syms.resolve(c.name);
                        if !name.is_empty() {
                            return name;
                        }
                    }
                }
                if let Some(&cid) = self.user_proto_owner.get(&oid) {
                    if let Some(c) = self.classes.get(cid as usize) {
                        let name = self.syms.resolve(c.name);
                        if !name.is_empty() {
                            return name;
                        }
                    }
                }
                if let Some(kind) = self.builtin_proto_kinds.get(&oid) {
                    return self.builtin_proto_kind_label(*kind);
                }
                if let Some(poid) = o.proto {
                    if let Some(po) = self.objects.get(poid as usize) {
                        if let Some(cid) = po.class_id {
                            if let Some(c) = self.classes.get(cid as usize) {
                                let name = self.syms.resolve(c.name);
                                if !name.is_empty() {
                                    return name;
                                }
                            }
                        }
                    }
                    if let Some(kind) = self.builtin_proto_kinds.get(&poid) {
                        return self.builtin_proto_kind_label(*kind);
                    }
                }
            }
            return "Object";
        }
        if obj.as_arr_id().is_some() {
            return "Array";
        }
        if let Some(sid) = obj.as_str_id() {
            return if self.sym_descs.contains_key(&sid) {
                "Symbol"
            } else {
                "String"
            };
        }
        if obj.is_number() {
            return "Number";
        }
        if obj.is_bool() {
            return "Boolean";
        }
        if obj.is_bigint() {
            return "BigInt";
        }
        if obj.as_func_id().is_some() || obj.as_nat_id().is_some() {
            return "Function";
        }
        if obj.as_class_id().is_some() {
            return "Class";
        }
        if obj.as_map_id().is_some() {
            return "Map";
        }
        if obj.as_set_id().is_some() {
            return "Set";
        }
        if obj.as_u8a_id().is_some() {
            return "Uint8Array";
        }
        if obj.as_prom_id().is_some() {
            return "Promise";
        }
        "Value"
    }

    fn builtin_proto_kind_label(&self, kind: BuiltInProtoKind) -> &str {
        match kind {
            BuiltInProtoKind::Object => "Object",
            BuiltInProtoKind::Array => "Array",
            BuiltInProtoKind::Function => "Function",
            BuiltInProtoKind::String => "String",
            BuiltInProtoKind::Number => "Number",
            BuiltInProtoKind::Boolean => "Boolean",
            BuiltInProtoKind::BigInt => "BigInt",
            BuiltInProtoKind::RegExp => "RegExp",
            BuiltInProtoKind::Date => "Date",
            BuiltInProtoKind::Error => "Error",
            BuiltInProtoKind::Promise => "Promise",
            BuiltInProtoKind::Map => "Map",
            BuiltInProtoKind::Set => "Set",
            BuiltInProtoKind::Symbol => "Symbol",
            BuiltInProtoKind::Uint8Array => "Uint8Array",
            BuiltInProtoKind::Document => "Document",
            BuiltInProtoKind::WebClass(cid) => self
                .classes
                .get(cid as usize)
                .map(|c| self.syms.resolve(c.name))
                .filter(|s| !s.is_empty())
                .unwrap_or("WebClass"),
        }
    }
}

pub fn should_ignore_prop_name(prop_name: &str) -> bool {
    if prop_name.is_empty() || prop_name.contains('\x01') {
        return true;
    }
    prop_name.bytes().all(|b| b.is_ascii_digit())
}

fn join_pair(left: &str, right: &str, sep: &str) -> String {
    if left.is_empty() {
        right.to_string()
    } else if right.is_empty() {
        left.to_string()
    } else {
        format!("{left}{sep}{right}")
    }
}

fn record_bounded(map: &mut BTreeMap<String, u64>, overflow: &mut u64, key: String) {
    if let Some(cnt) = map.get_mut(&key) {
        *cnt = cnt.saturating_add(1);
        return;
    }
    if map.len() >= MAX_USECOUNTER_KEYS {
        *overflow = overflow.saturating_add(1);
        return;
    }
    map.insert(key, 1);
}

fn sanitize_fragment(raw: &str, max_bytes: usize) -> String {
    let mut out = String::with_capacity(raw.len().min(max_bytes));
    let mut prev_space = false;
    for ch in raw.trim().chars() {
        let mapped = if ch.is_control() || ch == '\n' || ch == '\r' || ch == '\t' {
            ' '
        } else {
            ch
        };
        if mapped == ' ' {
            if !prev_space && !out.is_empty() {
                if out.len() + 1 > max_bytes {
                    break;
                }
                out.push(' ');
            }
            prev_space = true;
        } else {
            if out.len() + mapped.len_utf8() > max_bytes {
                break;
            }
            out.push(mapped);
            prev_space = false;
        }
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out
}

fn truncate_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut idx = max_bytes;
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    &s[..idx]
}

fn write_ranked_map(
    out: &mut String,
    name: &str,
    map: &BTreeMap<String, u64>,
    trailing_comma: bool,
) {
    let mut entries: Vec<(&String, u64)> = map.iter().map(|(k, &v)| (k, v)).collect();
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    out.push_str("  \"");
    out.push_str(name);
    if entries.is_empty() {
        out.push_str("\": {}");
    } else {
        out.push_str("\": {\n");
        for (idx, (k, v)) in entries.iter().enumerate() {
            out.push_str("    \"");
            json_escape(k, out);
            let comma = if idx + 1 < entries.len() { "," } else { "" };
            let _ = writeln!(out, "\": {v}{comma}");
        }
        out.push_str("  }");
    }
    if trailing_comma {
        out.push(',');
    }
    out.push('\n');
}

fn json_escape(s: &str, out: &mut String) {
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
}
