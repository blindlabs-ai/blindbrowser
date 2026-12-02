//! LCF-sealed RFC 3986 HTTP(S) URL canonicalizer and pre/post-canonical SSRF & smuggling gate.

use crate::webapi::webapi_url::rfc3986_remove_dot_segments;
use crate::zero_js_ast::JsTrap;
use core::fmt;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

const MAX_CANONICAL_PATH_SEGMENTS: usize = 64;

/// A validated, canonicalized `http://` or `https://` URL.
///
/// The inner `String` is private so a `CanonicalHttpUrl` can only be constructed
/// through [`CanonicalHttpUrl::resolve`], enforcing pre-canonical smuggling checks,
/// RFC 3986 Sec 5.2.4 dot-segment collapse without root escape, and post-canonical
/// SSRF host filtering.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct CanonicalHttpUrl(String);

impl CanonicalHttpUrl {
    /// Resolve `raw` against `base`, rejecting smuggling, root traversal, non-HTTP(S)
    /// schemes, embedded credentials, excessive depth, and SSRF hosts.
    pub fn resolve(base: &str, raw: &str) -> Result<Self, JsTrap> {
        if has_ctrl(raw) {
            return Err(JsTrap::EgressBlocked(format!("path_smuggling:{raw}")));
        }
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err(JsTrap::EgressBlocked("scheme_denied:empty_url".to_string()));
        }
        if trimmed.bytes().any(|b| b.is_ascii_whitespace()) {
            return Err(JsTrap::EgressBlocked(format!("path_smuggling:{trimmed}")));
        }
        let raw_low = trimmed.to_ascii_lowercase();
        if raw_low.contains("tok_") {
            return Err(JsTrap::EgressBlocked(format!("secret_prefix:{trimmed}")));
        }
        if raw_low.contains("%00") {
            return Err(JsTrap::EgressBlocked(format!("path_smuggling:{trimmed}")));
        }
        let raw_before_qf = trimmed.split(['?', '#']).next().unwrap_or("");
        if has_encoded_smuggling_tokens(raw_before_qf) {
            return Err(JsTrap::EgressBlocked(format!("path_smuggling:{trimmed}")));
        }

        let (scheme, authority, raw_path, query, frag) = resolve_parts(base, trimmed, raw)?;
        validate_authority_tokens(authority, trimmed)?;
        let norm_path = validate_and_collapse_path(&raw_path, raw, trimmed)?;
        validate_host_and_port(authority)?;
        let auth_canon = authority.to_ascii_lowercase();
        Ok(Self(format!("{scheme}://{auth_canon}{norm_path}{query}{frag}")))
    }

    /// Borrow the canonical URL string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Consume the sealed wrapper and return the owned canonical URL string.
    pub fn into_string(self) -> String {
        self.0
    }
}

impl AsRef<str> for CanonicalHttpUrl {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for CanonicalHttpUrl {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

fn has_ctrl(s: &str) -> bool {
    s.bytes().any(|b| b < 0x20 || b == 0x7f)
}

pub(crate) fn has_uri_scheme(s: &str) -> bool {
    let bytes = s.as_bytes();
    let Some(&first) = bytes.first() else {
        return false;
    };
    if !first.is_ascii_alphabetic() {
        return false;
    }
    for &b in bytes.get(1..).unwrap_or(&[]) {
        if b == b':' {
            return true;
        }
        if !(b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.')) {
            return false;
        }
    }
    false
}

fn split_http_scheme(s: &str) -> Option<(&'static str, &str)> {
    if s.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://")) {
        Some(("https", s.get(8..).unwrap_or("")))
    } else if s.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("http://")) {
        Some(("http", s.get(7..).unwrap_or("")))
    } else {
        None
    }
}

fn split_pqf(tail: &str) -> (&str, &str, &str) {
    let (before_hash, frag) = match tail.find('#') {
        Some(h) => (tail.get(..h).unwrap_or(""), tail.get(h..).unwrap_or("")),
        None => (tail, ""),
    };
    let (path, query) = match before_hash.find('?') {
        Some(q) => (before_hash.get(..q).unwrap_or(""), before_hash.get(q..).unwrap_or("")),
        None => (before_hash, ""),
    };
    (path, query, frag)
}

fn split_authority_tail(after_scheme: &str) -> (&str, &str) {
    let auth_len = after_scheme.find(['/', '?', '#']).unwrap_or(after_scheme.len());
    (
        after_scheme.get(..auth_len).unwrap_or(""),
        after_scheme.get(auth_len..).unwrap_or(""),
    )
}

fn has_encoded_smuggling_tokens(part: &str) -> bool {
    if part.contains('\\') {
        return true;
    }
    let low = part.to_ascii_lowercase();
    low.contains("%5c") || low.contains("%2e") || low.contains("%2f") || low.contains("%00")
}

fn is_tomcat_dot_dot_segment(seg: &str) -> bool {
    let bytes = seg.as_bytes();
    if !bytes.starts_with(b"..") {
        return false;
    }
    let rest = bytes.get(2..).unwrap_or(&[]);
    rest.starts_with(b";") || matches!(rest.get(..3), Some([b'%', b'3', b'b' | b'B']))
}

fn parse_validated_base<'a>(
    base: &'a str,
    trimmed_raw: &str,
) -> Result<(&'static str, &'a str, &'a str, &'a str), JsTrap> {
    if has_ctrl(base) {
        return Err(JsTrap::EgressBlocked(format!("invalid_base:{trimmed_raw}")));
    }
    let base_t = base.trim();
    if base_t.is_empty() || base_t.bytes().any(|b| b.is_ascii_whitespace()) {
        return Err(JsTrap::EgressBlocked(format!("invalid_base:{trimmed_raw}")));
    }
    let Some((scheme, after)) = split_http_scheme(base_t) else {
        return Err(JsTrap::EgressBlocked(format!("scheme_denied:{trimmed_raw}")));
    };
    let (auth, tail) = split_authority_tail(after);
    validate_authority_tokens(auth, base_t)?;
    let (path, query, _) = split_pqf(tail);
    if has_encoded_smuggling_tokens(path) {
        return Err(JsTrap::EgressBlocked(format!("path_smuggling:{base_t}")));
    }
    Ok((scheme, auth, path, query))
}

fn resolve_parts<'a>(
    base: &'a str,
    trimmed: &'a str,
    raw: &str,
) -> Result<(&'static str, &'a str, String, &'a str, &'a str), JsTrap> {
    if has_uri_scheme(trimmed) {
        let Some((scheme, after)) = split_http_scheme(trimmed) else {
            return Err(JsTrap::EgressBlocked(format!("scheme_denied:{trimmed}")));
        };
        let (auth, tail) = split_authority_tail(after);
        let (path, query, frag) = split_pqf(tail);
        return Ok((scheme, auth, path.to_string(), query, frag));
    }
    let (base_scheme, base_auth, base_path, base_query) = parse_validated_base(base, trimmed)?;
    if let Some(proto_rel) = trimmed.strip_prefix("//") {
        let (auth, tail) = split_authority_tail(proto_rel);
        let (path, query, frag) = split_pqf(tail);
        return Ok((base_scheme, auth, path.to_string(), query, frag));
    }
    if trimmed.starts_with('#') {
        let p = if base_path.is_empty() { "/" } else { base_path };
        return Ok((base_scheme, base_auth, p.to_string(), base_query, trimmed));
    }
    if trimmed.starts_with('?') {
        let (_, query, frag) = split_pqf(trimmed);
        let p = if base_path.is_empty() { "/" } else { base_path };
        return Ok((base_scheme, base_auth, p.to_string(), query, frag));
    }
    if trimmed.starts_with('/') {
        let (path, query, frag) = split_pqf(trimmed);
        return Ok((base_scheme, base_auth, path.to_string(), query, frag));
    }
    let (rel_path, query, frag) = split_pqf(trimmed);
    let base_dir = if base_path.is_empty() {
        "/"
    } else {
        match base_path.rfind('/') {
            Some(pos) => base_path.get(..=pos).unwrap_or("/"),
            None => "/",
        }
    };
    let joined = format!("{base_dir}{rel_path}");
    if has_encoded_smuggling_tokens(&joined) {
        return Err(JsTrap::EgressBlocked(format!("path_smuggling:{raw}")));
    }
    Ok((base_scheme, base_auth, joined, query, frag))
}

fn validate_authority_tokens(auth: &str, err_ctx: &str) -> Result<(), JsTrap> {
    if auth.is_empty() {
        return Err(JsTrap::EgressBlocked(format!("invalid_authority:{err_ctx}")));
    }
    if auth.contains('@') {
        return Err(JsTrap::EgressBlocked(format!("userinfo_denied:{err_ctx}")));
    }
    if has_encoded_smuggling_tokens(auth) {
        return Err(JsTrap::EgressBlocked(format!("path_smuggling:{err_ctx}")));
    }
    Ok(())
}

fn validate_and_collapse_path(
    raw_path: &str,
    raw_for_err: &str,
    trimmed_for_err: &str,
) -> Result<String, JsTrap> {
    if has_encoded_smuggling_tokens(raw_path) {
        return Err(JsTrap::EgressBlocked(format!("path_smuggling:{trimmed_for_err}")));
    }
    let mut depth: usize = 0;
    for seg in raw_path.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            depth = depth.checked_sub(1).ok_or_else(|| {
                JsTrap::EgressBlocked(format!("path_smuggling:{raw_for_err}"))
            })?;
        } else if is_tomcat_dot_dot_segment(seg) {
            return Err(JsTrap::EgressBlocked(format!("path_smuggling:{raw_for_err}")));
        } else {
            depth = depth.saturating_add(1);
        }
    }
    let norm = if raw_path.is_empty() {
        "/".to_string()
    } else {
        let mut collapsed = rfc3986_remove_dot_segments(raw_path);
        if !collapsed.starts_with('/') {
            collapsed.insert(0, '/');
        }
        collapsed
    };
    let post_depth = norm.split('/').filter(|s| !s.is_empty()).count();
    if post_depth > MAX_CANONICAL_PATH_SEGMENTS {
        return Err(JsTrap::EgressBlocked(format!(
            "path_depth_exceeded:{trimmed_for_err}"
        )));
    }
    Ok(norm)
}

fn is_blocked_ssrf_ipv4(v4: Ipv4Addr) -> bool {
    let [a, b, _, _] = v4.octets();
    a == 0
        || a == 10
        || (a == 100 && (64..=127).contains(&b))
        || a == 127
        || (a == 169 && b == 254)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 168)
        || a >= 224
}

fn is_blocked_ssrf_ipv6(v6: Ipv6Addr) -> bool {
    if let Some(v4) = v6.to_ipv4_mapped() {
        return is_blocked_ssrf_ipv4(v4);
    }
    let segs = v6.segments();
    if segs[0..6] == [0, 0, 0, 0, 0, 0] && v6 != Ipv6Addr::UNSPECIFIED && v6 != Ipv6Addr::LOCALHOST
    {
        let v4 = Ipv4Addr::new(
            (segs[6] >> 8) as u8,
            (segs[6] & 0xff) as u8,
            (segs[7] >> 8) as u8,
            (segs[7] & 0xff) as u8,
        );
        return is_blocked_ssrf_ipv4(v4);
    }
    v6 == Ipv6Addr::LOCALHOST
        || v6 == Ipv6Addr::UNSPECIFIED
        || (segs[0] & 0xfe00) == 0xfc00
        || (segs[0] & 0xffc0) == 0xfe80
        || (segs[0] & 0xff00) == 0xff00
}

fn validate_host_and_port(authority: &str) -> Result<(), JsTrap> {
    let host_raw = if let Some(rest) = authority.strip_prefix('[') {
        let Some(close) = rest.find(']') else {
            return Err(JsTrap::EgressBlocked(format!("invalid_authority:{authority}")));
        };
        let inner = rest.get(..close).unwrap_or("");
        let after = rest.get(close.saturating_add(1)..).unwrap_or("");
        if !after.is_empty() {
            let Some(port_s) = after.strip_prefix(':') else {
                return Err(JsTrap::EgressBlocked(format!("invalid_authority:{authority}")));
            };
            if port_s.parse::<u16>().is_err() {
                return Err(JsTrap::EgressBlocked(format!("invalid_port:{authority}")));
            }
        }
        inner
    } else if let Some((h, port_s)) = authority.rsplit_once(':') {
        if h.contains(':') {
            return Err(JsTrap::EgressBlocked(format!("invalid_authority:{authority}")));
        }
        if port_s.parse::<u16>().is_err() {
            return Err(JsTrap::EgressBlocked(format!("invalid_port:{authority}")));
        }
        h
    } else {
        authority
    };
    let hl = host_raw.to_ascii_lowercase();
    if hl.is_empty()
        || hl.len() > 253
        || hl.bytes().any(|b| b <= 0x20 || b >= 0x7f || b == b'%' || b == b'\\')
    {
        return Err(JsTrap::EgressBlocked(format!("invalid_host:{authority}")));
    }
    let hl_nodot = hl.trim_end_matches('.');
    if hl_nodot.is_empty()
        || hl_nodot == "localhost"
        || hl_nodot.ends_with(".localhost")
        || hl_nodot.ends_with(".local")
        || hl_nodot.ends_with(".internal")
    {
        return Err(JsTrap::EgressBlocked(format!("ssrf_host:{hl}")));
    }
    if hl_nodot.parse::<u32>().is_ok() || hl_nodot.starts_with("0x") {
        return Err(JsTrap::EgressBlocked(format!("ssrf_host:{hl}")));
    }
    if let Ok(ip) = hl_nodot.parse::<IpAddr>() {
        let blocked = match ip {
            IpAddr::V4(v4) => is_blocked_ssrf_ipv4(v4),
            IpAddr::V6(v6) => is_blocked_ssrf_ipv6(v6),
        };
        if blocked {
            return Err(JsTrap::EgressBlocked(format!("ssrf_host:{hl}")));
        }
    }
    Ok(())
}
