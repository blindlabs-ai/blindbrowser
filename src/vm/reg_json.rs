//! Zero-dependency JSON.parse and JSON.stringify operating directly on RegVm JsWord values.

use crate::constants::vm_sentinels::{PREFIX_SYM, PREFIX_SYM_FOR, SENTINEL_CHAR};
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

const JSON_MAX_DEPTH: usize = 256;
const JSON_REVIVER_MAX_DEPTH: usize = 128;

pub(crate) fn json_stringify(vm: &RegVm, w: JsWord, depth: usize) -> Result<String, JsTrap> {
    if depth > JSON_MAX_DEPTH {
        return Err(JsTrap::RuntimeError("JSON depth exceeded".to_string()));
    }
    if w == JsWord::NULL || w == JsWord::UNDEFINED { return Ok("null".to_string()); }
    if w == JsWord::TRUE { return Ok("true".to_string()); }
    if w == JsWord::FALSE { return Ok("false".to_string()); }
    if w.is_number() {
        let n = w.to_num_lossy();
        return Ok(if n.is_finite() { vm.format_word(w) } else { "null".to_string() });
    }
    if let Some(sid) = w.as_str_id() {
        return Ok(escape_json_str(vm.strings.get(sid as usize).map_or("", String::as_str)));
    }
    if let Some(aid) = w.as_arr_id() {
        let mut out = String::from("[");
        if let Some(items) = vm.arrays.get(aid as usize) {
            for (i, &it) in items.iter().enumerate() {
                if i > 0 { out.push(','); }
                out.push_str(&json_stringify(vm, it, depth.saturating_add(1))?);
            }
        }
        out.push(']');
        return Ok(out);
    }
    if let Some(oid) = w.as_obj_id() {
        let mut out = String::from("{");
        if let Some(o) = vm.objects.get(oid as usize) {
            let syms = vm.shapes.prop_syms(o.shape);
            let mut first = true;
            for (&sym, &val) in syms.iter().zip(o.slots.iter()) {
                let name = vm.syms.resolve(sym);
                if name.starts_with(SENTINEL_CHAR)
                    || name.starts_with(PREFIX_SYM)
                    || name.starts_with(PREFIX_SYM_FOR)
                    || !vm.is_prop_enumerable(oid, sym)
                    || val == JsWord::UNDEFINED
                    || vm.is_callable_word(val)
                {
                    continue;
                }
                if !first { out.push(','); }
                first = false;
                out.push_str(&escape_json_str(name));
                out.push(':');
                out.push_str(&json_stringify(vm, val, depth.saturating_add(1))?);
            }
        }
        out.push('}');
        return Ok(out);
    }
    Ok("null".to_string())
}

fn escape_json_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len().saturating_add(2));
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000C}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            other => out.push(other),
        }
    }
    out.push('"');
    out
}

pub(crate) fn json_parse(vm: &mut RegVm, src: &str) -> Result<JsWord, JsTrap> {
    let mut p = JsonParser { bytes: src.as_bytes(), pos: 0, depth: 0 };
    let val = p.parse_val(vm)?;
    p.skip_ws();
    if p.pos < p.bytes.len() {
        return Err(JsTrap::ParseError("trailing JSON data".to_string()));
    }
    Ok(val)
}

/// ECMA-262 Sec 25.5.1 `JSON.parse(text, reviver)` with bottom-up `InternalizeJSONProperty`.
pub(crate) fn json_parse_with_reviver(
    vm: &mut RegVm,
    s: &str,
    reviver: Option<JsWord>,
) -> Result<JsWord, JsTrap> {
    let unfiltered = json_parse(vm, s)?;
    let Some(rev) = reviver.filter(|&w| vm.is_callable_word(w)) else {
        return Ok(unfiltered);
    };
    let root = vm.alloc_obj(None)?;
    vm.set_own_slot_name(root, "", unfiltered)?;
    internalize_json_property(vm, root, "", rev, 0)
}

fn internalize_json_property(
    vm: &mut RegVm,
    holder: JsWord,
    name: &str,
    reviver: JsWord,
    depth: usize,
) -> Result<JsWord, JsTrap> {
    if depth > JSON_REVIVER_MAX_DEPTH {
        return Err(JsTrap::RuntimeError("JSON reviver depth exceeded".to_string()));
    }
    let name_word = vm.alloc_str(name.to_string());
    let val = vm.get_index_word(holder, name_word, false, None)?;
    if let Some(aid) = val.as_arr_id() {
        let len = vm.arrays.get(aid as usize).map_or(0, Vec::len);
        for i in 0..len {
            let key = i.to_string();
            let new_elem =
                internalize_json_property(vm, val, &key, reviver, depth.saturating_add(1))?;
            if new_elem == JsWord::UNDEFINED {
                let _ = vm.delete_prop_name(val, &key)?;
            } else {
                vm.set_own_slot_name(val, &key, new_elem)?;
            }
        }
    } else if let Some(oid) = val.as_obj_id() {
        let keys: Vec<String> = vm
            .objects
            .get(oid as usize)
            .map(|o| {
                vm.shapes
                    .prop_syms(o.shape)
                    .iter()
                    .copied()
                    .filter(|&sym| vm.is_prop_enumerable(oid, sym))
                    .map(|sym| vm.syms.resolve(sym).to_string())
                    .filter(|k| {
                        !k.starts_with(SENTINEL_CHAR)
                            && !k.starts_with(PREFIX_SYM)
                            && !k.starts_with(PREFIX_SYM_FOR)
                    })
                    .collect()
            })
            .unwrap_or_default();
        for key in keys {
            let new_elem =
                internalize_json_property(vm, val, &key, reviver, depth.saturating_add(1))?;
            if new_elem == JsWord::UNDEFINED {
                let _ = vm.delete_prop_name(val, &key)?;
            } else {
                vm.set_own_slot_name(val, &key, new_elem)?;
            }
        }
    }
    vm.call_word(reviver, holder, &[name_word, val], None)
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
    depth: usize,
}

impl<'a> JsonParser<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len() && self.bytes.get(self.pos).copied().unwrap_or(0).is_ascii_whitespace() {
            self.pos = self.pos.saturating_add(1);
        }
    }

    fn peek(&self) -> u8 { self.bytes.get(self.pos).copied().unwrap_or(0) }

    fn parse_val(&mut self, vm: &mut RegVm) -> Result<JsWord, JsTrap> {
        self.depth = self.depth.saturating_add(1);
        if self.depth > JSON_MAX_DEPTH {
            self.depth = self.depth.saturating_sub(1);
            return Err(JsTrap::ParseError("JSON depth exceeded".to_string()));
        }
        self.skip_ws();
        let res = match self.peek() {
            b'"' => { let s = self.parse_str()?; Ok(vm.alloc_str(s)) }
            b'[' => self.parse_arr(vm),
            b'{' => self.parse_obj(vm),
            b't' => self.expect_lit(b"true", JsWord::TRUE),
            b'f' => self.expect_lit(b"false", JsWord::FALSE),
            b'n' => self.expect_lit(b"null", JsWord::NULL),
            b'-' | b'0'..=b'9' => self.parse_num(),
            _ => Err(JsTrap::ParseError("invalid JSON token".to_string())),
        };
        self.depth = self.depth.saturating_sub(1);
        res
    }

    fn expect_lit(&mut self, lit: &[u8], val: JsWord) -> Result<JsWord, JsTrap> {
        if self.bytes.get(self.pos..self.pos.saturating_add(lit.len())) == Some(lit) {
            self.pos = self.pos.saturating_add(lit.len());
            Ok(val)
        } else {
            Err(JsTrap::ParseError("invalid JSON literal".to_string()))
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, JsTrap> {
        let slice = self
            .bytes
            .get(self.pos..self.pos.saturating_add(4))
            .ok_or_else(|| JsTrap::ParseError("incomplete \\u escape".to_string()))?;
        let mut val: u16 = 0;
        for &b in slice {
            let d = match b {
                b'0'..=b'9' => u16::from(b - b'0'),
                b'a'..=b'f' => u16::from(b - b'a' + 10),
                b'A'..=b'F' => u16::from(b - b'A' + 10),
                _ => return Err(JsTrap::ParseError("invalid \\u hex escape".to_string())),
            };
            val = (val << 4) | d;
        }
        self.pos = self.pos.saturating_add(4);
        Ok(val)
    }

    fn push_utf8_chunk(&self, start: usize, end: usize, out: &mut String) -> Result<(), JsTrap> {
        if start < end {
            let chunk = self
                .bytes
                .get(start..end)
                .and_then(|b| std::str::from_utf8(b).ok())
                .ok_or_else(|| JsTrap::ParseError("invalid UTF-8 in JSON string".to_string()))?;
            out.push_str(chunk);
        }
        Ok(())
    }

    fn parse_str(&mut self) -> Result<String, JsTrap> {
        self.pos = self.pos.saturating_add(1);
        let mut out = String::new();
        let mut chunk_start = self.pos;
        while self.pos < self.bytes.len() {
            let c = self.bytes.get(self.pos).copied().unwrap_or(0);
            if c == b'"' {
                self.push_utf8_chunk(chunk_start, self.pos, &mut out)?;
                self.pos = self.pos.saturating_add(1);
                return Ok(out);
            }
            if c == b'\\' {
                self.push_utf8_chunk(chunk_start, self.pos, &mut out)?;
                self.pos = self.pos.saturating_add(1);
                let e = self
                    .bytes
                    .get(self.pos)
                    .copied()
                    .ok_or_else(|| JsTrap::ParseError("unterminated JSON escape".to_string()))?;
                self.pos = self.pos.saturating_add(1);
                match e {
                    b'"' => out.push('"'),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'b' => out.push('\u{0008}'),
                    b'f' => out.push('\u{000C}'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        let u1 = self.parse_hex4()?;
                        if (0xD800..=0xDBFF).contains(&u1) {
                            let has_low_esc = self.bytes.get(self.pos) == Some(&b'\\')
                                && self.bytes.get(self.pos.saturating_add(1)) == Some(&b'u');
                            if has_low_esc {
                                let saved = self.pos;
                                self.pos = self.pos.saturating_add(2);
                                let u2 = self.parse_hex4()?;
                                if (0xDC00..=0xDFFF).contains(&u2) {
                                    let cp = 0x10000
                                        + ((u32::from(u1) - 0xD800) << 10)
                                        + (u32::from(u2) - 0xDC00);
                                    out.push(
                                        char::from_u32(cp).unwrap_or(char::REPLACEMENT_CHARACTER),
                                    );
                                } else {
                                    self.pos = saved;
                                    out.push(char::REPLACEMENT_CHARACTER);
                                }
                            } else {
                                out.push(char::REPLACEMENT_CHARACTER);
                            }
                        } else if (0xDC00..=0xDFFF).contains(&u1) {
                            out.push(char::REPLACEMENT_CHARACTER);
                        } else {
                            out.push(
                                char::from_u32(u32::from(u1))
                                    .unwrap_or(char::REPLACEMENT_CHARACTER),
                            );
                        }
                    }
                    other => out.push(char::from(other)),
                }
                chunk_start = self.pos;
                continue;
            }
            self.pos = self.pos.saturating_add(1);
        }
        Err(JsTrap::ParseError("unterminated JSON string".to_string()))
    }

    fn parse_num(&mut self) -> Result<JsWord, JsTrap> {
        let start = self.pos;
        while self.pos < self.bytes.len() {
            let c = self.bytes.get(self.pos).copied().unwrap_or(0);
            if c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.' | b'e' | b'E') {
                self.pos = self.pos.saturating_add(1);
            } else { break; }
        }
        let s = std::str::from_utf8(self.bytes.get(start..self.pos).unwrap_or(&[])).unwrap_or("0");
        let n = s.parse::<f64>().map_err(|_| JsTrap::ParseError("bad JSON number".to_string()))?;
        Ok(JsWord::from_num(n))
    }

    fn parse_arr(&mut self, vm: &mut RegVm) -> Result<JsWord, JsTrap> {
        self.pos = self.pos.saturating_add(1);
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            if self.peek() == b']' { self.pos = self.pos.saturating_add(1); break; }
            items.push(self.parse_val(vm)?);
            self.skip_ws();
            if self.peek() == b',' { self.pos = self.pos.saturating_add(1); }
            else if self.peek() == b']' { self.pos = self.pos.saturating_add(1); break; }
            else { return Err(JsTrap::ParseError("expected ',' or ']'".to_string())); }
        }
        vm.alloc_arr(items)
    }

    fn parse_obj(&mut self, vm: &mut RegVm) -> Result<JsWord, JsTrap> {
        self.pos = self.pos.saturating_add(1);
        let obj = vm.alloc_obj(None)?;
        loop {
            self.skip_ws();
            if self.peek() == b'}' { self.pos = self.pos.saturating_add(1); break; }
            if self.peek() != b'"' { return Err(JsTrap::ParseError("expected JSON key".to_string())); }
            let k = self.parse_str()?;
            self.skip_ws();
            if self.peek() != b':' { return Err(JsTrap::ParseError("expected ':'".to_string())); }
            self.pos = self.pos.saturating_add(1);
            let v = self.parse_val(vm)?;
            vm.set_own_slot_name(obj, &k, v)?;
            self.skip_ws();
            if self.peek() == b',' { self.pos = self.pos.saturating_add(1); }
            else if self.peek() == b'}' { self.pos = self.pos.saturating_add(1); break; }
            else { return Err(JsTrap::ParseError("expected ',' or '}'".to_string())); }
        }
        Ok(obj)
    }
}
