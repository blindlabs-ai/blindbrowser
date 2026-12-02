//! `FileReader` WebAPI adapter and CSSOM `CSS.supports` / `CSS.escape` helpers.

use super::reg_webapi::{
    alloc_u8a_word, alloc_web_obj, dispatch_web_event_with_prop,
    fire_web_event_with_prop, get_obj_str_prop, web_elem_event_op,
    word_to_body_bytes, KEY_TA_ARR,
};
use super::webapi_dataview::cache_ab_for_u8a;
use super::webapi_platform::init_tagged_props;
use crate::css::css_supports_declaration;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

pub(super) fn init_file_reader_obj(
    vm: &mut RegVm,
    inst: JsWord,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    init_tagged_props(
        vm,
        inst,
        "FileReader",
        &[
            ("readyState", JsWord::from_int(0)),
            ("result", JsWord::NULL),
            ("error", JsWord::NULL),
        ],
    )
}

fn b64_encode(bytes: &[u8]) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(char::from(TBL[((n >> 18) & 0x3F) as usize]));
        out.push(char::from(TBL[((n >> 12) & 0x3F) as usize]));
        out.push(if chunk.len() > 1 { char::from(TBL[((n >> 6) & 0x3F) as usize]) } else { '=' });
        out.push(if chunk.len() > 2 { char::from(TBL[(n & 0x3F) as usize]) } else { '=' });
    }
    out
}

pub(super) fn call_file_reader_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "addEventListener" | "removeEventListener" => {
            Ok(web_elem_event_op(vm, recv, oid, name, args, doc)?.unwrap_or(JsWord::UNDEFINED))
        }
        "dispatchEvent" => {
            let ev = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            dispatch_web_event_with_prop(vm, recv, oid, ev, doc)
        }
        "abort" => {
            vm.set_obj_prop_name(recv, "readyState", JsWord::from_int(2))?;
            Ok(JsWord::UNDEFINED)
        }
        "readAsText" | "readAsArrayBuffer" | "readAsDataURL" => {
            let bytes = args.first().map(|&w| word_to_body_bytes(vm, w)).unwrap_or_default();
            let result = match name {
                "readAsText" => vm.alloc_str(String::from_utf8_lossy(&bytes).into_owned()),
                "readAsDataURL" => {
                    let mime = args
                        .first()
                        .and_then(|w| w.as_obj_id())
                        .and_then(|o| get_obj_str_prop(vm, o, "type"))
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "application/octet-stream".to_string());
                    vm.alloc_str(format!("data:{mime};base64,{}", b64_encode(&bytes)))
                }
                _ => {
                    let bl = bytes.len() as i32;
                    let u8w = alloc_u8a_word(vm, bytes)?;
                    let ab = alloc_web_obj(vm, "ArrayBuffer", "ArrayBuffer")?;
                    vm.set_obj_prop_name(ab, "byteLength", JsWord::from_int(bl))?;
                    vm.set_obj_prop_name(ab, KEY_TA_ARR, u8w)?;
                    cache_ab_for_u8a(vm, u8w, ab)?;
                    ab
                }
            };
            vm.set_obj_prop_name(recv, "readyState", JsWord::from_int(2))?;
            vm.set_obj_prop_name(recv, "result", result)?;
            for ev_ty in ["load", "loadend"] {
                let ev = alloc_web_obj(vm, "ProgressEvent", "Event")?;
                let tw = vm.alloc_str(ev_ty.to_string());
                vm.set_obj_prop_name(ev, "type", tw)?;
                vm.set_obj_prop_name(ev, "target", recv)?;
                let prop = format!("on{ev_ty}");
                fire_web_event_with_prop(vm, recv, oid, &prop, ev, ev_ty, doc.as_deref_mut())?;
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown FileReader.{name}"))),
    }
}

fn strip_important_suffix(val: &str) -> &str {
    let trimmed = val.trim();
    if let Some(bang) = trimmed.rfind('!') {
        let after = trimmed[bang + 1..].trim();
        if after.eq_ignore_ascii_case("important") {
            return trimmed[..bang].trim();
        }
    }
    trimmed
}

fn scan_balanced_parens(
    bytes: &[u8],
    start: usize,
    mut depth: i32,
    stop_on_end: bool,
) -> Option<(usize, Option<usize>)> {
    let mut i = start;
    let mut quote: Option<u8> = None;
    let mut colon_pos: Option<usize> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == b'\\' && i + 1 < bytes.len() {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth < 0 {
                        return None;
                    }
                    if !stop_on_end && depth == 0 {
                        return Some((i, colon_pos));
                    }
                }
                b':' if stop_on_end && depth == 0 && colon_pos.is_none() => colon_pos = Some(i),
                _ => {}
            }
        }
        i += 1;
    }
    if stop_on_end && depth == 0 && quote.is_none() {
        Some((i, colon_pos))
    } else {
        None
    }
}

fn eval_supports_decl(decl: &str) -> Option<bool> {
    let (_, colon_pos) = scan_balanced_parens(decl.as_bytes(), 0, 0, true)?;
    let idx = colon_pos?;
    let prop = decl[..idx].trim();
    let val = strip_important_suffix(&decl[idx + 1..]);
    Some(css_supports_declaration(prop, val))
}

struct SupportsParser<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> SupportsParser<'a> {
    fn skip_ws(&mut self) {
        let bytes = self.src.as_bytes();
        while self.pos < bytes.len() && bytes[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn consume_kw(&mut self, kw: &str) -> bool {
        let rest = &self.src[self.pos..];
        if rest.len() < kw.len() || !rest[..kw.len()].eq_ignore_ascii_case(kw) {
            return false;
        }
        let next = rest.as_bytes().get(kw.len()).copied();
        if matches!(next, Some(b) if b.is_ascii_whitespace() || b == b'(') {
            self.pos += kw.len();
            true
        } else {
            false
        }
    }

    fn scan_matching_paren(&self, content_start: usize) -> Option<usize> {
        scan_balanced_parens(self.src.as_bytes(), content_start, 1, false).map(|(end, _)| end)
    }

    fn parse_condition(&mut self) -> Option<bool> {
        self.skip_ws();
        let mut acc = self.parse_negatable_in_parens()?;
        let mut mode: Option<bool> = None;
        loop {
            self.skip_ws();
            if self.consume_kw("and") {
                if mode == Some(false) {
                    return None;
                }
                mode = Some(true);
                let rhs = self.parse_negatable_in_parens()?;
                acc = acc && rhs;
            } else if self.consume_kw("or") {
                if mode == Some(true) {
                    return None;
                }
                mode = Some(false);
                let rhs = self.parse_negatable_in_parens()?;
                acc = acc || rhs;
            } else {
                break;
            }
        }
        Some(acc)
    }

    fn parse_negatable_in_parens(&mut self) -> Option<bool> {
        self.skip_ws();
        if self.consume_kw("not") {
            return Some(!self.parse_in_parens()?);
        }
        self.parse_in_parens()
    }

    fn parse_in_parens(&mut self) -> Option<bool> {
        self.skip_ws();
        let bytes = self.src.as_bytes();
        if bytes.get(self.pos) != Some(&b'(') {
            // Handle <general-enclosed> function token like selector(...) as unsupported false.
            let start = self.pos;
            while self.pos < bytes.len() {
                let b = bytes[self.pos];
                if b.is_ascii_alphanumeric() || b == b'-' || b == b'_' {
                    self.pos += 1;
                } else {
                    break;
                }
            }
            if self.pos > start && bytes.get(self.pos) == Some(&b'(') {
                let close = self.scan_matching_paren(self.pos + 1)?;
                self.pos = close + 1;
                return Some(false);
            }
            return None;
        }
        let open_end = self.pos + 1;
        self.pos = open_end;
        self.skip_ws();
        let starts_nested = bytes.get(self.pos) == Some(&b'(')
            || self.src[self.pos..].get(..3).is_some_and(|p| {
                p.eq_ignore_ascii_case("not")
                    && matches!(
                        self.src.as_bytes().get(self.pos + 3).copied(),
                        Some(b) if b.is_ascii_whitespace() || b == b'('
                    )
            });
        if starts_nested {
            if let Some(val) = self.parse_condition() {
                self.skip_ws();
                if self.src.as_bytes().get(self.pos) == Some(&b')') {
                    self.pos += 1;
                    return Some(val);
                }
            }
            return None;
        }
        let close = self.scan_matching_paren(open_end)?;
        let inner = &self.src[open_end..close];
        self.pos = close + 1;
        // Empty parens or invalid syntax inside parens returns false (or None if unclosed).
        Some(eval_supports_decl(inner).unwrap_or(false))
    }
}

pub(super) fn css_supports_impl(vm: &RegVm, args: &[JsWord]) -> bool {
    if args.len() >= 2 {
        let prop = vm.format_word(args[0]);
        let raw_val = vm.format_word(args[1]);
        let val = strip_important_suffix(&raw_val);
        return css_supports_declaration(&prop, val);
    }
    let Some(&first_w) = args.first() else {
        return false;
    };
    let raw = vm.format_word(first_w);
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let mut parser = SupportsParser { src: trimmed, pos: 0 };
    if let Some(res) = parser.parse_condition() {
        parser.skip_ws();
        if parser.pos == trimmed.len() {
            return res;
        }
    }
    eval_supports_decl(trimmed).unwrap_or(false)
}

pub(super) fn css_escape_impl(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    for (i, ch) in s.chars().enumerate() {
        let code = ch as u32;
        if code == 0 {
            out.push('\u{FFFD}');
        } else if (0x01..=0x1F).contains(&code)
            || code == 0x7F
            || (i == 0 && ch.is_ascii_digit())
            || (i == 1 && ch.is_ascii_digit() && bytes.first() == Some(&b'-'))
        {
            out.push_str(&format!("\\{code:x} "));
        } else if i == 0 && ch == '-' && s.len() == 1 {
            out.push_str("\\-");
        } else if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || code >= 0x80 {
            out.push(ch);
        } else {
            out.push('\\');
            out.push(ch);
        }
    }
    out
}

