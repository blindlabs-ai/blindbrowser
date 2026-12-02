//! Shared security policy, capability bounds, value bridge, and egress URL validation.

const DEFAULT_MAX_FUEL: u64 = 20_000;
const DEFAULT_MAX_HEAP_OBJECTS: usize = 2_048;
const DEFAULT_MAX_CALL_DEPTH: usize = 64;
const DEFAULT_MAX_SCRIPT_BYTES: usize = 16 * 1024 * 1024;

const BROWSER_MAX_FUEL: u64 = 20_000_000;
const BROWSER_MAX_HEAP_OBJECTS: usize = 524_288;
const BROWSER_MAX_CALL_DEPTH: usize = 1024;
const BROWSER_MAX_SCRIPT_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum JsTrap {
    ParseError(String),
    DynamicCodeForbidden,
    PrototypePollutionBlocked,
    FuelExhausted,
    HeapLimitExceeded,
    EgressBlocked(String),
    CallDepthExceeded,
    TypeError(String),
    RuntimeError(String),
}

pub fn is_forbidden_prop(name: &str) -> bool {
    matches!(name, "__proto__" | "prototype" | "constructor")
}

pub fn is_forbidden_global(name: &str) -> bool {
    matches!(name, "eval" | "Function")
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetCapability {
    pub allowed_hosts: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsPolicy {
    pub max_fuel: u64,
    pub max_heap_objects: usize,
    pub max_call_depth: usize,
    pub max_script_bytes: usize,
    pub net: NetCapability,
}

impl Default for JsPolicy {
    fn default() -> Self {
        Self {
            max_fuel: DEFAULT_MAX_FUEL,
            max_heap_objects: DEFAULT_MAX_HEAP_OBJECTS,
            max_call_depth: DEFAULT_MAX_CALL_DEPTH,
            max_script_bytes: DEFAULT_MAX_SCRIPT_BYTES,
            net: NetCapability::default(),
        }
    }
}

impl JsPolicy {
    /// Production browser execution policy for multi-megabyte SPAs while
    /// preserving all W^X, SSRF, and prototype-pollution guards from `default()`.
    pub fn browser_default() -> Self {
        Self {
            max_fuel: BROWSER_MAX_FUEL,
            max_heap_objects: BROWSER_MAX_HEAP_OBJECTS,
            max_call_depth: BROWSER_MAX_CALL_DEPTH,
            max_script_bytes: BROWSER_MAX_SCRIPT_BYTES,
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
    Element(usize),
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

fn is_http_or_https(url: &str) -> bool {
    url.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://"))
        || url.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("http://"))
}

fn has_http_smuggling_or_root_escape(path_part: &str) -> bool {
    let Some(scheme_end) = path_part.find("://") else {
        return true;
    };
    let after = path_part.get(scheme_end.saturating_add(3)..).unwrap_or("");
    let auth_len = after.find('/').unwrap_or(after.len());
    let auth = after.get(..auth_len).unwrap_or("");
    let auth_low = auth.to_ascii_lowercase();
    if auth.is_empty()
        || auth.bytes().any(|b| b == b'\\' || b.is_ascii_whitespace())
        || auth_low.contains("%5c")
        || auth_low.contains("%2f")
    {
        return true;
    }
    let rel_path = after.get(auth_len..).unwrap_or("");
    let rel_low = rel_path.to_ascii_lowercase();
    if rel_path.contains('\\')
        || rel_low.contains("%5c")
        || rel_low.contains("%2f")
        || rel_low.contains("%2e")
    {
        return true;
    }
    let mut depth: usize = 0;
    for seg in rel_path.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            let Some(next) = depth.checked_sub(1) else {
                return true;
            };
            depth = next;
        } else if is_dot_dot_segment(seg.as_bytes()) {
            return true;
        } else {
            depth = depth.saturating_add(1);
        }
    }
    false
}

pub fn url_has_path_smuggling(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.bytes().any(|b| b < 0x20 || b == 0x7f)
        || trimmed.as_bytes().windows(3).any(|w| w == b"%00")
    {
        return true;
    }
    let path_part = trimmed.split(['?', '#']).next().unwrap_or("");
    if is_http_or_https(trimmed) {
        if has_http_smuggling_or_root_escape(path_part) {
            return true;
        }
        return crate::webapi::webapi_url::canonicalize_http_url(trimmed).is_none();
    }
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
    let clean = crate::webapi::webapi_url::canonicalize_http_url(trimmed)
        .unwrap_or_else(|| trimmed.to_string());
    let rest = clean
        .strip_prefix("https://")
        .or_else(|| clean.strip_prefix("http://"))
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
    Ok(clean)
}
