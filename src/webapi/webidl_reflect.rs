//! Generic WHATWG HTML `[Reflect*]` and DOM/HTML prose-reflected attribute engine driven by
//! `$OUT_DIR/webidl_gen.rs` (`WEBIDL_REFLECT_ROWS` + `WEBIDL_DAG_ROWS`).

use super::webapi_url::parse_url_components;
use super::webidl_coerce::{
    to_dom_string, to_usv_string, to_webidl_boolean, to_webidl_long, to_webidl_ulong,
};
pub use super::webidl_table::ReflectKind;
use super::webidl_table::{dag_walk_find, pool_str, WEBIDL_REFLECT_ROWS};
use crate::html_dom::{Document, NodeId};
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

/// Typed reflected IDL attribute value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReflectVal {
    Str(String),
    Bool(bool),
    Long(i32),
    ULong(u32),
}

/// WHATWG DOM/HTML prose-reflected attributes lacking `[Reflect]` in upstream `.idl`.
const PROSE_REFLECT_FALLBACK: &[(&str, &str, &str, ReflectKind)] = &[
    ("Element", "id", "id", ReflectKind::String),
    ("Element", "className", "class", ReflectKind::String),
    ("Element", "slot", "slot", ReflectKind::String),
    ("HTMLElement", "hidden", "hidden", ReflectKind::Boolean),
    ("HTMLElement", "nonce", "nonce", ReflectKind::String),
    ("SVGElement", "nonce", "nonce", ReflectKind::String),
    ("HTMLLinkElement", "as", "as", ReflectKind::String),
    ("HTMLIFrameElement", "srcdoc", "srcdoc", ReflectKind::String),
    ("HTMLIFrameElement", "sandbox", "sandbox", ReflectKind::String),
];

/// Looks up `(html_attr_name, ReflectKind)` by walking the `WEBIDL_DAG_ROWS` chain.
pub fn lookup_reflect_spec(iface: &str, js_prop: &str) -> Option<(&'static str, ReflectKind)> {
    dag_walk_find(iface, |idx, iface_name| {
        if let Some(&(_, _, attr_span, kind)) = WEBIDL_REFLECT_ROWS
            .iter()
            .find(|&&(i, p, _, _)| usize::from(i) == idx && pool_str(p) == js_prop)
        {
            return Some((pool_str(attr_span), kind));
        }
        PROSE_REFLECT_FALLBACK
            .iter()
            .find(|&&(fb_iface, fb_prop, _, _)| fb_iface == iface_name && fb_prop == js_prop)
            .map(|&(_, _, attr, kind)| (attr, kind))
    })
}

/// Parses a WHATWG signed integer attribute (`default` on empty/invalid/overflow).
pub fn parse_html_long(raw: &str, default: i32) -> i32 {
    let s = raw.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let (neg, rest) = if let Some(r) = s.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (false, r)
    } else {
        (false, s)
    };
    let digits_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits_len == 0 {
        return default;
    }
    let digits = &rest[..digits_len];
    if neg {
        format!("-{digits}").parse::<i32>().unwrap_or(default)
    } else {
        digits.parse::<i32>().unwrap_or(default)
    }
}

/// Parses a WHATWG non-negative integer attribute (`default` on negative/invalid/overflow).
pub fn parse_html_ulong(raw: &str, default: u32) -> u32 {
    let s = raw.trim_start_matches(|c: char| c.is_ascii_whitespace());
    let rest = s.strip_prefix('+').unwrap_or(s);
    let digits_len = rest.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits_len == 0 {
        return default;
    }
    rest[..digits_len].parse::<u32>().unwrap_or(default)
}

/// Resolves a `[ReflectURL]` content attribute string against `base_url`.
pub fn resolve_reflect_url(raw: &str, base_url: Option<&str>) -> String {
    match base_url.filter(|b| !b.is_empty()) {
        Some(base) => parse_url_components(raw, Some(base))
            .map(|p| p.href)
            .unwrap_or_else(|_| raw.to_string()),
        None => raw.to_string(),
    }
}

fn reflect_get_with<'a, G, H>(
    iface: &str,
    js_prop: &str,
    base_url: Option<&str>,
    get_attr: G,
    has_attr: H,
) -> Option<ReflectVal>
where
    G: FnOnce(&str) -> Option<&'a str>,
    H: FnOnce(&str) -> bool,
{
    let (attr, kind) = lookup_reflect_spec(iface, js_prop)?;
    let val = match kind {
        ReflectKind::String => ReflectVal::Str(get_attr(attr).unwrap_or("").to_string()),
        ReflectKind::Boolean => ReflectVal::Bool(has_attr(attr)),
        ReflectKind::Long(def) => {
            ReflectVal::Long(get_attr(attr).map_or(def, |raw| parse_html_long(raw, def)))
        }
        ReflectKind::ULong(def) => {
            ReflectVal::ULong(get_attr(attr).map_or(def, |raw| parse_html_ulong(raw, def)))
        }
        ReflectKind::Url => match get_attr(attr) {
            Some(raw) => ReflectVal::Str(resolve_reflect_url(raw, base_url)),
            None => ReflectVal::Str(String::new()),
        },
    };
    Some(val)
}

fn reflect_set_with<M>(
    iface: &str,
    js_prop: &str,
    val: ReflectVal,
    mut mutate_attr: M,
) -> bool
where
    M: FnMut(&str, Option<&str>),
{
    let Some((attr, kind)) = lookup_reflect_spec(iface, js_prop) else {
        return false;
    };
    match (kind, val) {
        (ReflectKind::String | ReflectKind::Url, ReflectVal::Str(s)) => mutate_attr(attr, Some(&s)),
        (ReflectKind::Boolean, ReflectVal::Bool(true)) => mutate_attr(attr, Some("")),
        (ReflectKind::Boolean, ReflectVal::Bool(false)) => mutate_attr(attr, None),
        (ReflectKind::Long(_), ReflectVal::Long(n)) => mutate_attr(attr, Some(&n.to_string())),
        (ReflectKind::ULong(_), ReflectVal::ULong(n)) => mutate_attr(attr, Some(&n.to_string())),
        (ReflectKind::String | ReflectKind::Url, ReflectVal::Bool(b)) => {
            mutate_attr(attr, Some(if b { "true" } else { "false" }));
        }
        (ReflectKind::String | ReflectKind::Url, ReflectVal::Long(n)) => {
            mutate_attr(attr, Some(&n.to_string()));
        }
        (ReflectKind::String | ReflectKind::Url, ReflectVal::ULong(n)) => {
            mutate_attr(attr, Some(&n.to_string()));
        }
        (ReflectKind::Boolean, ReflectVal::Str(s)) => {
            mutate_attr(attr, (!s.is_empty()).then_some(""));
        }
        (ReflectKind::Boolean, ReflectVal::Long(n)) => {
            mutate_attr(attr, (n != 0).then_some(""));
        }
        (ReflectKind::Boolean, ReflectVal::ULong(n)) => {
            mutate_attr(attr, (n != 0).then_some(""));
        }
        (ReflectKind::Long(def), ReflectVal::Str(s)) => {
            mutate_attr(attr, Some(&parse_html_long(&s, def).to_string()));
        }
        (ReflectKind::Long(_), ReflectVal::Bool(b)) => {
            mutate_attr(attr, Some(if b { "1" } else { "0" }));
        }
        (ReflectKind::Long(_), ReflectVal::ULong(n)) => {
            mutate_attr(attr, Some(&(n as i32).to_string()));
        }
        (ReflectKind::ULong(def), ReflectVal::Str(s)) => {
            mutate_attr(attr, Some(&parse_html_ulong(&s, def).to_string()));
        }
        (ReflectKind::ULong(_), ReflectVal::Bool(b)) => {
            mutate_attr(attr, Some(if b { "1" } else { "0" }));
        }
        (ReflectKind::ULong(_), ReflectVal::Long(n)) => {
            mutate_attr(attr, Some(&(n as u32).to_string()));
        }
    }
    true
}

/// Reads a `[Reflect*]` IDL attribute directly from a `Document` element node.
pub fn reflect_get_doc(
    doc: &Document,
    id: NodeId,
    iface: &str,
    js_prop: &str,
    base_url: Option<&str>,
) -> Option<ReflectVal> {
    reflect_get_with(
        iface,
        js_prop,
        base_url,
        |attr| doc.get_attr(id, attr),
        |attr| doc.has_attr(id, attr),
    )
}

/// Writes a `[Reflect*]` IDL attribute directly to a `Document` element node.
pub fn reflect_set_doc(
    doc: &mut Document,
    id: NodeId,
    iface: &str,
    js_prop: &str,
    val: ReflectVal,
) -> bool {
    reflect_set_with(iface, js_prop, val, |attr, opt| match opt {
        Some(s) => {
            let _ = doc.set_attr(id, attr, s);
        }
        None => {
            let _ = doc.remove_attr(id, attr);
        }
    })
}

/// Reads a `[Reflect*]` IDL attribute from an in-memory `(attr, value)` list.
pub fn reflect_get_attrs(
    attrs: &[(String, String)],
    iface: &str,
    js_prop: &str,
    base_url: Option<&str>,
) -> Option<ReflectVal> {
    let find_attr = |name: &str| {
        attrs
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    };
    reflect_get_with(
        iface,
        js_prop,
        base_url,
        find_attr,
        |name| find_attr(name).is_some(),
    )
}

/// Writes a `[Reflect*]` IDL attribute into an in-memory `(attr, value)` list.
pub fn reflect_set_attrs(
    attrs: &mut Vec<(String, String)>,
    iface: &str,
    js_prop: &str,
    val: ReflectVal,
) -> bool {
    reflect_set_with(iface, js_prop, val, |name, opt| match opt {
        Some(v) => {
            let low = name.to_ascii_lowercase();
            if let Some(entry) = attrs.iter_mut().find(|(k, _)| k.eq_ignore_ascii_case(&low)) {
                entry.1 = v.to_string();
            } else {
                attrs.push((low, v.to_string()));
            }
        }
        None => {
            attrs.retain(|(k, _)| !k.eq_ignore_ascii_case(name));
        }
    })
}

/// Reads a `[Reflect*]` property for a live `ElemId` into a `JsWord`.
pub fn reflect_get_word(
    vm: &mut RegVm,
    eid: u32,
    iface: &str,
    js_prop: &str,
    doc: Option<&Document>,
) -> Option<JsWord> {
    let base = vm.page_url.clone();
    let res = vm
        .with_doc_ref(doc, |_vm, d| {
            Ok(reflect_get_doc(d, eid as usize, iface, js_prop, Some(&base)))
        })
        .ok()??;
    let word = match res {
        ReflectVal::Str(s) => vm.alloc_str(s),
        ReflectVal::Bool(b) => JsWord::from_bool(b),
        ReflectVal::Long(n) => JsWord::from_int(n),
        ReflectVal::ULong(n) => JsWord::from_num(f64::from(n)),
    };
    Some(word)
}

/// Coerces and writes a `[Reflect*]` property for a live `ElemId` from a `JsWord`.
pub fn reflect_set_word(
    vm: &mut RegVm,
    eid: u32,
    iface: &str,
    js_prop: &str,
    val: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<bool, JsTrap> {
    let Some((_, kind)) = lookup_reflect_spec(iface, js_prop) else {
        return Ok(false);
    };
    let typed = match kind {
        ReflectKind::String => ReflectVal::Str(to_dom_string(vm, val, doc.as_deref_mut())?),
        ReflectKind::Url => ReflectVal::Str(to_usv_string(vm, val, doc.as_deref_mut())?),
        ReflectKind::Boolean => ReflectVal::Bool(to_webidl_boolean(vm, val)),
        ReflectKind::Long(_) => ReflectVal::Long(to_webidl_long(vm, val)?),
        ReflectKind::ULong(_) => ReflectVal::ULong(to_webidl_ulong(vm, val)?),
    };
    vm.with_doc_mut(doc, |_vm, d| {
        Ok(reflect_set_doc(d, eid as usize, iface, js_prop, typed))
    })
}
