//! Compiled WHATWG/W3C WebIDL inheritance DAG, constants, accessors, signatures, and wrappers.
//! Generated at build time from `specs/webidl_upstream/*.idl` into `$OUT_DIR/webidl_gen.rs`.

use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReflectKind {
    String,
    Boolean,
    Long(i32),
    ULong(u32),
    Url,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum WebIdlArgKind {
    Undefined,
    Any,
    Boolean,
    Long,
    ULong,
    Double,
    DomString,
    UsvString,
    ByteString,
    Object,
    Interface,
    Dictionary,
    Enum,
    Sequence,
    Record,
    Promise,
    Union,
    Callback,
    BufferSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StrSpan {
    pub off: u32,
    pub len: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WebIdlIfaceMeta {
    pub iface: StrSpan,
    pub parent_idx: i16,
    pub is_global: bool,
    pub has_ctor: bool,
    pub ctor_min_arity: u8,
    pub const_off: u32,
    pub const_len: u16,
    pub attr_off: u32,
    pub attr_len: u16,
    pub method_off: u32,
    pub method_len: u16,
    pub unscopable_off: u32,
    pub unscopable_len: u16,
    pub alias_off: u32,
    pub alias_len: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WebIdlOpSig {
    pub iface_idx: u16,
    pub method: StrSpan,
    pub min_arity: u8,
    pub args_off: u32,
    pub args_len: u16,
    pub ret_kind: WebIdlArgKind,
    pub is_static: bool,
    pub is_ctor: bool,
}

impl WebIdlOpSig {
    pub fn arg_kinds(&self) -> &'static [WebIdlArgKind] {
        let start = self.args_off as usize;
        let end = start + usize::from(self.args_len);
        &WEBIDL_ARG_KINDS_POOL[start..end]
    }

    pub fn method_name(&self) -> &'static str {
        pool_str(self.method)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum WebIdlCoercedVal {
    Undefined,
    Bool(bool),
    Long(i32),
    ULong(u32),
    Double(f64),
    Str(String),
    Word(JsWord),
}

include!(concat!(env!("OUT_DIR"), "/webidl_gen.rs"));

#[inline]
pub fn pool_bytes(span: StrSpan) -> &'static [u8] {
    let start = span.off as usize;
    let end = start + usize::from(span.len);
    &WEBIDL_STR_POOL.as_bytes()[start..end]
}

#[inline]
pub fn pool_str(span: StrSpan) -> &'static str {
    let start = span.off as usize;
    let end = start + usize::from(span.len);
    &WEBIDL_STR_POOL[start..end]
}

#[inline]
pub fn find_iface_idx(name: &str) -> Option<usize> {
    let needle = name.as_bytes();
    let pos = WEBIDL_IFACE_BY_NAME
        .binary_search_by(|&idx| pool_bytes(WEBIDL_DAG_ROWS[usize::from(idx)].0).cmp(needle))
        .ok()?;
    Some(usize::from(WEBIDL_IFACE_BY_NAME[pos]))
}

#[inline]
pub fn op_sigs_for(iface_idx: usize, method: &[u8]) -> &'static [WebIdlOpSig] {
    let Ok(idx_u16) = u16::try_from(iface_idx) else {
        return &[];
    };
    let lo = WEBIDL_OP_SIGS.partition_point(|s| {
        s.iface_idx < idx_u16 || (s.iface_idx == idx_u16 && pool_bytes(s.method) < method)
    });
    let mut hi = lo;
    while hi < WEBIDL_OP_SIGS.len() {
        let s = &WEBIDL_OP_SIGS[hi];
        if s.iface_idx != idx_u16 || pool_bytes(s.method) != method {
            break;
        }
        hi += 1;
    }
    &WEBIDL_OP_SIGS[lo..hi]
}

#[inline]
fn span_slice_bounds(off: u32, len: u16) -> (usize, usize) {
    let start = off as usize;
    (start, start + usize::from(len))
}

pub fn dag_parent(name: &str) -> Option<&'static str> {
    if name == "HTMLDocument" {
        return Some("Document");
    }
    let idx = find_iface_idx(name)?;
    let p = WEBIDL_DAG_ROWS[idx].1;
    if p >= 0 {
        Some(pool_str(WEBIDL_DAG_ROWS[p as usize].0))
    } else {
        None
    }
}

pub fn dag_inherits(child: &str, ancestor: &str) -> bool {
    if child == "HTMLDocument" && ancestor == "HTMLDocument" {
        return true;
    }
    let child_norm = if child == "HTMLDocument" { "Document" } else { child };
    let ancestor_bytes = ancestor.as_bytes();
    let Some(mut idx) = find_iface_idx(child_norm) else {
        return false;
    };
    for _ in 0..16 {
        if pool_bytes(WEBIDL_DAG_ROWS[idx].0) == ancestor_bytes {
            return true;
        }
        let p = WEBIDL_DAG_ROWS[idx].1;
        if p < 0 {
            break;
        }
        idx = p as usize;
    }
    false
}

pub fn dag_is_acyclic() -> bool {
    let total = WEBIDL_DAG_ROWS.len();
    for start in 0..total {
        let mut idx = start;
        let mut terminated = false;
        for _ in 0..16 {
            let p = WEBIDL_DAG_ROWS[idx].1;
            if p < 0 {
                terminated = true;
                break;
            }
            let pu = p as usize;
            if pu >= total {
                return false;
            }
            idx = pu;
        }
        if !terminated {
            return false;
        }
    }
    true
}

/// Walks `WEBIDL_DAG_ROWS` from `iface`, returning the first `Some` produced by `visit`.
pub fn dag_walk_find<T>(
    iface: &str,
    mut visit: impl FnMut(usize, &'static str) -> Option<T>,
) -> Option<T> {
    let norm = if iface == "HTMLDocument" { "Document" } else { iface };
    let mut cur = find_iface_idx(norm);
    for _ in 0..16 {
        let idx = cur?;
        let name = pool_str(WEBIDL_DAG_ROWS[idx].0);
        if let Some(found) = visit(idx, name) {
            return Some(found);
        }
        let p = WEBIDL_DAG_ROWS[idx].1;
        cur = if p >= 0 { Some(p as usize) } else { None };
    }
    None
}

pub fn lookup_constant(iface: &str, const_name: &str) -> Option<i64> {
    let norm = if iface == "HTMLDocument" { "Document" } else { iface };
    let needle = const_name.as_bytes();
    let mut cur = find_iface_idx(norm);
    for _ in 0..16 {
        let idx = cur?;
        if let Some(meta) = WEBIDL_META_TABLE.get(idx) {
            let (start, end) = span_slice_bounds(meta.const_off, meta.const_len);
            let slice = &WEBIDL_CONST_ROWS[start..end];
            let pos = slice.partition_point(|&(_, span, _)| pool_bytes(span) < needle);
            if let Some(&(_, span, val)) = slice.get(pos) {
                if pool_bytes(span) == needle {
                    return Some(val);
                }
            }
        }
        let p = WEBIDL_DAG_ROWS[idx].1;
        cur = if p >= 0 { Some(p as usize) } else { None };
    }
    None
}

pub fn lookup_constant_u32(iface: &str, const_name: &str) -> Option<u32> {
    lookup_constant(iface, const_name).and_then(|v| u32::try_from(v).ok())
}

/// Returns true if `iface` declares any attribute in `WEBIDL_ALL_IFACE_ACCESSORS`.
pub fn iface_has_any_accessor(iface: &str) -> bool {
    let Some(idx) = find_iface_idx(iface) else {
        return false;
    };
    WEBIDL_META_TABLE.get(idx).is_some_and(|m| m.attr_len > 0)
}

/// Checks if `iface` declares `name` in `WEBIDL_ALL_IFACE_ACCESSORS` (`Some(writable)`)
/// or in `WEBIDL_METHODS` (`None`).
pub fn iface_has_member(iface: &str, name: &str, writable: Option<bool>) -> bool {
    let Some(idx) = find_iface_idx(iface) else {
        return false;
    };
    let Some(meta) = WEBIDL_META_TABLE.get(idx) else {
        return false;
    };
    let needle = name.as_bytes();
    match writable {
        Some(exp_w) => {
            let (start, end) = span_slice_bounds(meta.attr_off, meta.attr_len);
            let slice = &WEBIDL_ALL_IFACE_ACCESSORS[start..end];
            let lo = slice.partition_point(|&(_, span, _)| pool_bytes(span) < needle);
            slice[lo..]
                .iter()
                .take_while(|&&(_, span, _)| pool_bytes(span) == needle)
                .any(|&(_, _, w)| w == exp_w)
        }
        None => {
            let (start, end) = span_slice_bounds(meta.method_off, meta.method_len);
            WEBIDL_METHODS[start..end]
                .binary_search_by(|&(_, span)| pool_bytes(span).cmp(needle))
                .is_ok()
        }
    }
}

/// Counts distinct interfaces with entries in `WEBIDL_ALL_IFACE_ACCESSORS`.
pub fn iface_accessors_count() -> usize {
    let mut count = 0usize;
    let mut last: Option<u16> = None;
    for &(idx, _, _) in WEBIDL_ALL_IFACE_ACCESSORS {
        if last != Some(idx) {
            count += 1;
            last = Some(idx);
        }
    }
    count
}
