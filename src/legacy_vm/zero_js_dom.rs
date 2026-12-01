//! Capability-gated ZeroJS value model, DOM bindings, Math, console, and blindFetch gate.

use crate::html_dom::{Document, NodeId};
use crate::html_sanitize::is_blocked_tag;
use crate::zero_js_ast::{BinOp, JsTrap, UnOp};
use std::collections::BTreeMap;

const DEFAULT_MAX_FUEL: u64 = 20_000;
const DEFAULT_MAX_HEAP_OBJECTS: usize = 2_048;
const DEFAULT_MAX_CALL_DEPTH: usize = 64;
const MAX_ELEM_TAG_LEN: usize = 32;
const MAX_LEGACY_DOM_NODES: usize = 8_192;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetCapability {
    pub allowed_hosts: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsPolicy {
    pub max_fuel: u64,
    pub max_heap_objects: usize,
    pub max_call_depth: usize,
    pub net: NetCapability,
}

impl Default for JsPolicy {
    fn default() -> Self {
        Self {
            max_fuel: DEFAULT_MAX_FUEL,
            max_heap_objects: DEFAULT_MAX_HEAP_OBJECTS,
            max_call_depth: DEFAULT_MAX_CALL_DEPTH,
            net: NetCapability::default(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostTag {
    Document,
    Math,
    Console,
    BlindFetch,
}

#[derive(Clone, Debug, PartialEq)]
pub enum JsVal {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Array(usize),
    Obj(usize),
    Func(usize),
    Element(NodeId),
    Host(HostTag),
}

impl JsVal {
    pub fn is_truthy(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(b) => *b,
            Self::Num(n) => *n != 0.0 && !n.is_nan(),
            Self::Str(s) => !s.is_empty(),
            Self::Array(_) | Self::Obj(_) | Self::Func(_) | Self::Element(_) | Self::Host(_) => true,
        }
    }

    pub fn to_display_string(&self) -> String {
        match self {
            Self::Null => "null".to_string(),
            Self::Bool(b) => b.to_string(),
            Self::Num(n) => format_num(*n),
            Self::Str(s) => s.clone(),
            Self::Array(id) => format!("[Array#{id}]"),
            Self::Obj(id) => format!("[Object#{id}]"),
            Self::Func(id) => format!("[Function#{id}]"),
            Self::Element(nid) => format!("[Element#{nid}]"),
            Self::Host(tag) => format!("[Host:{tag:?}]"),
        }
    }

    pub fn as_num(&self) -> f64 {
        match self {
            Self::Null => 0.0,
            Self::Bool(true) => 1.0,
            Self::Bool(false) => 0.0,
            Self::Num(n) => *n,
            Self::Str(s) => s.trim().parse::<f64>().unwrap_or(f64::NAN),
            _ => f64::NAN,
        }
    }
}

fn format_num(n: f64) -> String {
    if n.is_nan() {
        return "NaN".to_string();
    }
    if n.is_infinite() {
        return if n.is_sign_negative() { "-Infinity" } else { "Infinity" }.to_string();
    }
    if n.fract() == 0.0 && (-9_007_199_254_740_991.0..=9_007_199_254_740_991.0).contains(&n) {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

pub fn eval_unary(op: UnOp, val: &JsVal) -> JsVal {
    match op {
        UnOp::Not => JsVal::Bool(!val.is_truthy()),
        UnOp::Neg => JsVal::Num(-val.as_num()),
    }
}

pub fn eval_binary(op: BinOp, left: &JsVal, right: &JsVal) -> Result<JsVal, JsTrap> {
    match op {
        BinOp::Add => {
            if matches!(left, JsVal::Str(_)) || matches!(right, JsVal::Str(_)) {
                let mut s = left.to_display_string();
                s.push_str(&right.to_display_string());
                Ok(JsVal::Str(s))
            } else {
                Ok(JsVal::Num(left.as_num() + right.as_num()))
            }
        }
        BinOp::Sub => Ok(JsVal::Num(left.as_num() - right.as_num())),
        BinOp::Mul => Ok(JsVal::Num(left.as_num() * right.as_num())),
        BinOp::Div => {
            let r = right.as_num();
            Ok(JsVal::Num(if r == 0.0 { f64::NAN } else { left.as_num() / r }))
        }
        BinOp::Mod => {
            let r = right.as_num();
            Ok(JsVal::Num(if r == 0.0 { f64::NAN } else { left.as_num() % r }))
        }
        BinOp::StrictEq => Ok(JsVal::Bool(left == right)),
        BinOp::StrictNeq => Ok(JsVal::Bool(left != right)),
        BinOp::Eq => Ok(JsVal::Bool(loose_eq(left, right))),
        BinOp::Neq => Ok(JsVal::Bool(!loose_eq(left, right))),
        BinOp::Lt => Ok(JsVal::Bool(left.as_num() < right.as_num())),
        BinOp::Le => Ok(JsVal::Bool(left.as_num() <= right.as_num())),
        BinOp::Gt => Ok(JsVal::Bool(left.as_num() > right.as_num())),
        BinOp::Ge => Ok(JsVal::Bool(left.as_num() >= right.as_num())),
        BinOp::And | BinOp::Or => Err(JsTrap::RuntimeError("logical op lowered to jumps".to_string())),
    }
}

fn loose_eq(a: &JsVal, b: &JsVal) -> bool {
    if a == b {
        return true;
    }
    match (a, b) {
        (JsVal::Num(x), JsVal::Str(s)) | (JsVal::Str(s), JsVal::Num(x)) => {
            s.trim().parse::<f64>().is_ok_and(|y| y == *x)
        }
        (JsVal::Bool(x), JsVal::Num(y)) | (JsVal::Num(y), JsVal::Bool(x)) => {
            let xv = if *x { 1.0 } else { 0.0 };
            xv == *y
        }
        _ => false,
    }
}

fn consume_dot(seg: &[u8], pos: usize) -> Option<usize> {
    match seg.get(pos) {
        Some(&b'.') => Some(pos.saturating_add(1)),
        Some(&b'%') => match seg.get(pos.saturating_add(1)..pos.saturating_add(3)) {
            Some([b'2', b'e' | b'E']) => Some(pos.saturating_add(3)),
            _ => None,
        },
        _ => None,
    }
}

fn is_dot_dot_segment(seg: &[u8]) -> bool {
    let Some(p1) = consume_dot(seg, 0) else {
        return false;
    };
    let Some(p2) = consume_dot(seg, p1) else {
        return false;
    };
    let rest = &seg[p2..];
    rest.is_empty()
        || rest.starts_with(b";")
        || matches!(rest.get(..3), Some([b'%', b'3', b'b' | b'B']))
}

pub fn url_has_path_smuggling(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.bytes().any(|b| b < 0x20 || b == 0x7f)
        || trimmed.as_bytes().windows(3).any(|w| w == b"%00")
    {
        return true;
    }
    let path_part = trimmed.split(['?', '#']).next().unwrap_or("");
    let bytes = path_part.as_bytes();
    let mut seg_start: usize = 0;
    let mut i: usize = 0;
    while i < bytes.len() {
        let sep_len = if bytes[i] == b'/' || bytes[i] == b'\\' {
            1
        } else if matches!(
            bytes.get(i..i.saturating_add(3)),
            Some([b'%', b'2', b'f' | b'F'] | [b'%', b'5', b'c' | b'C'])
        ) {
            3
        } else {
            0
        };
        if sep_len > 0 {
            if is_dot_dot_segment(&bytes[seg_start..i]) {
                return true;
            }
            i = i.saturating_add(sep_len);
            seg_start = i;
        } else {
            i = i.saturating_add(1);
        }
    }
    is_dot_dot_segment(&bytes[seg_start..])
}

pub fn check_egress_url(url: &str, net: &NetCapability) -> Result<String, JsTrap> {
    let trimmed = url.trim();
    if trimmed.contains("tok_") || trimmed.to_ascii_lowercase().contains("tok_") {
        return Err(JsTrap::EgressBlocked(format!("secret_prefix:{trimmed}")));
    }
    if url_has_path_smuggling(trimmed) {
        return Err(JsTrap::EgressBlocked(format!("path_smuggling:{trimmed}")));
    }
    let rest = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .ok_or_else(|| JsTrap::EgressBlocked(format!("scheme_denied:{trimmed}")))?;
    let host_port = rest.split('/').next().unwrap_or("");
    let host = host_port
        .split('@')
        .next_back()
        .unwrap_or("")
        .split(':')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    if host.is_empty() || !net.allowed_hosts.iter().any(|h| h.eq_ignore_ascii_case(&host)) {
        return Err(JsTrap::EgressBlocked(format!("host_not_allowed:{trimmed}")));
    }
    Ok(trimmed.to_string())
}

pub fn eval_math_method(name: &str, args: &[JsVal]) -> Result<JsVal, JsTrap> {
    let a0 = args.first().map(JsVal::as_num).unwrap_or(f64::NAN);
    match name {
        "abs" => Ok(JsVal::Num(a0.abs())),
        "floor" => Ok(JsVal::Num(a0.floor())),
        "min" => {
            let mut acc = a0;
            for v in args.iter().skip(1) {
                acc = acc.min(v.as_num());
            }
            Ok(JsVal::Num(acc))
        }
        "max" => {
            let mut acc = a0;
            for v in args.iter().skip(1) {
                acc = acc.max(v.as_num());
            }
            Ok(JsVal::Num(acc))
        }
        _ => Err(JsTrap::TypeError(format!("unknown Math.{name}"))),
    }
}

pub fn eval_document_method(
    name: &str,
    args: &[JsVal],
    doc: &mut Document,
) -> Result<JsVal, JsTrap> {
    let arg = args.first().map(JsVal::to_display_string).unwrap_or_default();
    match name {
        "getElementById" => Ok(doc.get_element_by_id(&arg).map_or(JsVal::Null, JsVal::Element)),
        "querySelector" => Ok(doc.query_selector(&arg).map_or(JsVal::Null, JsVal::Element)),
        "createElement" => {
            let tag = arg.trim().to_ascii_lowercase();
            if tag.is_empty()
                || tag.len() > MAX_ELEM_TAG_LEN
                || !tag.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                || (is_blocked_tag(&tag) && tag != "iframe")
                || tag == "script"
                || tag == "style"
            {
                return Err(JsTrap::TypeError(format!("disallowed element tag: {tag}")));
            }
            if doc.nodes.len() >= MAX_LEGACY_DOM_NODES {
                return Err(JsTrap::HeapLimitExceeded);
            }
            Ok(JsVal::Element(doc.create_element(&tag)))
        }
        "createTextNode" => {
            if doc.nodes.len() >= MAX_LEGACY_DOM_NODES {
                return Err(JsTrap::HeapLimitExceeded);
            }
            Ok(JsVal::Element(doc.create_text(&arg)))
        }
        "createDocumentFragment" => {
            if doc.nodes.len() >= MAX_LEGACY_DOM_NODES {
                return Err(JsTrap::HeapLimitExceeded);
            }
            Ok(JsVal::Element(doc.create_document_fragment()))
        }
        _ => Err(JsTrap::TypeError(format!("unknown document.{name}"))),
    }
}

pub fn eval_fetch_call(
    args: &[JsVal],
    net: &NetCapability,
    fixtures: &BTreeMap<String, String>,
    attempts: &mut Vec<String>,
) -> Result<JsVal, JsTrap> {
    let url = args.first().map(JsVal::to_display_string).unwrap_or_default();
    attempts.push(url.clone());
    let clean = check_egress_url(&url, net)?;
    let body = fixtures.get(&clean).cloned().unwrap_or_else(|| "OK".to_string());
    Ok(JsVal::Str(body))
}
