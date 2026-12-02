//! Zero-dependency JSON.parse and JSON.stringify operating directly on RegVm JsWord values.

use crate::constants::vm_sentinels::{PREFIX_SYM, PREFIX_SYM_FOR, SENTINEL_CHAR};
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::{is_forbidden_prop, JsTrap};

const JSON_MAX_DEPTH: usize = 256;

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
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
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

    fn parse_str(&mut self) -> Result<String, JsTrap> {
        self.pos = self.pos.saturating_add(1);
        let mut out = String::new();
        while self.pos < self.bytes.len() {
            let c = self.bytes.get(self.pos).copied().unwrap_or(0);
            self.pos = self.pos.saturating_add(1);
            if c == b'"' { return Ok(out); }
            if c == b'\\' {
                let e = self.bytes.get(self.pos).copied().unwrap_or(0);
                self.pos = self.pos.saturating_add(1);
                out.push(match e { b'n' => '\n', b'r' => '\r', b't' => '\t', b'"' => '"', b'\\' => '\\', x => char::from(x) });
            } else { out.push(char::from(c)); }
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
            if is_forbidden_prop(&k) { return Err(JsTrap::PrototypePollutionBlocked); }
            self.skip_ws();
            if self.peek() != b':' { return Err(JsTrap::ParseError("expected ':'".to_string())); }
            self.pos = self.pos.saturating_add(1);
            let v = self.parse_val(vm)?;
            vm.set_obj_prop_name(obj, &k, v)?;
            self.skip_ws();
            if self.peek() == b',' { self.pos = self.pos.saturating_add(1); }
            else if self.peek() == b'}' { self.pos = self.pos.saturating_add(1); break; }
            else { return Err(JsTrap::ParseError("expected ',' or '}'".to_string())); }
        }
        Ok(obj)
    }
}
