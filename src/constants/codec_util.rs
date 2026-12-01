//! Shared bounded base64, percent-encoding, URL host:port, and UTC date/time helpers.

use super::webapi::{DAYS, MONTHS};
use crate::zero_js_ast::JsTrap;

const HEX_UPPER: &[u8; 16] = b"0123456789ABCDEF";

pub fn b64_val(b: u8) -> Option<u8> {
    match b {
        b'A'..=b'Z' => Some(b - b'A'),
        b'a'..=b'z' => Some(b - b'a' + 26),
        b'0'..=b'9' => Some(b - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

pub fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn decode_base64_bounded(input: &str, max_bytes: usize) -> Result<Vec<u8>, JsTrap> {
    let mut out = Vec::with_capacity((input.len() / 4).saturating_mul(3).min(max_bytes));
    let mut quad = [0u8; 4];
    let mut qlen = 0usize;
    let mut pad = 0usize;
    for b in input.bytes() {
        if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
            continue;
        }
        if b == b'=' {
            if qlen < 2 || pad >= 2 {
                return Err(JsTrap::EgressBlocked("data_invalid_base64".to_string()));
            }
            quad[qlen] = 0;
            qlen = qlen.saturating_add(1);
            pad = pad.saturating_add(1);
        } else {
            if pad > 0 {
                return Err(JsTrap::EgressBlocked("data_invalid_base64".to_string()));
            }
            let Some(v) = b64_val(b) else {
                return Err(JsTrap::EgressBlocked("data_invalid_base64".to_string()));
            };
            quad[qlen] = v;
            qlen = qlen.saturating_add(1);
        }
        if qlen == 4 {
            let n = (u32::from(quad[0]) << 18)
                | (u32::from(quad[1]) << 12)
                | (u32::from(quad[2]) << 6)
                | u32::from(quad[3]);
            let emit = 3usize.saturating_sub(pad);
            if out.len().saturating_add(emit) > max_bytes {
                return Err(JsTrap::EgressBlocked("data_body_exceeded".to_string()));
            }
            out.push(((n >> 16) & 0xff) as u8);
            if pad < 2 {
                out.push(((n >> 8) & 0xff) as u8);
            }
            if pad == 0 {
                out.push((n & 0xff) as u8);
            }
            qlen = 0;
            pad = 0;
        }
    }
    if qlen == 1 {
        return Err(JsTrap::EgressBlocked("data_invalid_base64".to_string()));
    }
    if qlen > 1 {
        let n = (u32::from(quad[0]) << 18) | (u32::from(quad[1]) << 12) | (u32::from(quad[2]) << 6);
        let emit = qlen.saturating_sub(1);
        if out.len().saturating_add(emit) > max_bytes {
            return Err(JsTrap::EgressBlocked("data_body_exceeded".to_string()));
        }
        out.push(((n >> 16) & 0xff) as u8);
        if qlen == 3 {
            out.push(((n >> 8) & 0xff) as u8);
        }
    }
    Ok(out)
}

pub fn decode_percent_bounded(input: &str, max_bytes: usize) -> Result<Vec<u8>, JsTrap> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len().min(max_bytes));
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        let val = if b == b'%' {
            if let (Some(h), Some(l)) = (
                bytes.get(i.saturating_add(1)).copied().and_then(hex_val),
                bytes.get(i.saturating_add(2)).copied().and_then(hex_val),
            ) {
                i = i.saturating_add(3);
                (h << 4) | l
            } else {
                i = i.saturating_add(1);
                b
            }
        } else {
            i = i.saturating_add(1);
            b
        };
        if out.len() >= max_bytes {
            return Err(JsTrap::EgressBlocked("data_body_exceeded".to_string()));
        }
        out.push(val);
    }
    Ok(out)
}

pub fn decode_percent(input: &str, plus_as_space: bool) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if plus_as_space && b == b'+' {
            out.push(b' ');
            i = i.saturating_add(1);
        } else if b == b'%' && i.saturating_add(2) < bytes.len() {
            let h1 = bytes.get(i.saturating_add(1)).copied().and_then(hex_val);
            let h2 = bytes.get(i.saturating_add(2)).copied().and_then(hex_val);
            if let (Some(hi), Some(lo)) = (h1, h2) {
                out.push((hi << 4) | lo);
                i = i.saturating_add(3);
                continue;
            }
            out.push(b);
            i = i.saturating_add(1);
        } else {
            out.push(b);
            i = i.saturating_add(1);
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub fn encode_percent(input: &str, is_safe: fn(u8) -> bool, space_as_plus: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        if space_as_plus && b == b' ' {
            out.push('+');
        } else if is_safe(b) {
            out.push(char::from(b));
        } else {
            out.push('%');
            let hi = usize::from((b >> 4) & 0x0F);
            let lo = usize::from(b & 0x0F);
            out.push(char::from(HEX_UPPER.get(hi).copied().unwrap_or(b'0')));
            out.push(char::from(HEX_UPPER.get(lo).copied().unwrap_or(b'0')));
        }
    }
    out
}

pub fn split_host_port(host_port: &str) -> (String, String) {
    if let Some(rest) = host_port.strip_prefix('[') {
        if let Some(end) = rest.find(']') {
            let host = host_port.get(..end.saturating_add(2)).unwrap_or("").to_ascii_lowercase();
            let tail = host_port.get(end.saturating_add(2)..).unwrap_or("");
            let port = tail.strip_prefix(':').unwrap_or("").to_string();
            return (host, port);
        }
    }
    match host_port.rfind(':') {
        Some(idx) => {
            let h = host_port.get(..idx).unwrap_or("").to_ascii_lowercase();
            let p = host_port.get(idx.saturating_add(1)..).unwrap_or("");
            if !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()) {
                (h, p.to_string())
            } else {
                (host_port.to_ascii_lowercase(), String::new())
            }
        }
        None => (host_port.to_ascii_lowercase(), String::new()),
    }
}

pub fn ms_to_utc_parts(ms_f: f64) -> Option<(i64, u32, u32, i64, i64, i64, i64, usize)> {
    if !ms_f.is_finite() {
        return None;
    }
    let ms_i = ms_f.trunc() as i64;
    let total_secs = ms_i.div_euclid(1_000);
    let rem_ms = ms_i.rem_euclid(1_000);
    let days = total_secs.div_euclid(86_400);
    let day_secs = total_secs.rem_euclid(86_400);
    let hour = day_secs / 3_600;
    let min = (day_secs % 3_600) / 60;
    let sec = day_secs % 60;
    let dow = (days.saturating_add(4)).rem_euclid(7) as usize;
    let z = days.saturating_add(719_468);
    let era = if z >= 0 { z } else { z.saturating_sub(146_096) } / 146_097;
    let doe = z.saturating_sub(era.saturating_mul(146_097)) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64).saturating_add(era.saturating_mul(400));
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let year = if month <= 2 { y.saturating_add(1) } else { y };
    Some((year, month, day, hour, min, sec, rem_ms, dow))
}

#[derive(Clone, Copy)]
pub enum UtcFormat {
    Rfc1123,
    Iso8601,
    HmsLong,
    DateShort,
}

pub fn format_utc_kind(ms_f: f64, kind: UtcFormat) -> String {
    let Some((year, month, day, hour, min, sec, rem_ms, dow)) = ms_to_utc_parts(ms_f) else {
        return "Invalid Date".to_string();
    };
    let d_name = DAYS.get(dow).copied().unwrap_or("Thu");
    let m_name = MONTHS.get((month as usize).saturating_sub(1)).copied().unwrap_or("Jan");
    match kind {
        UtcFormat::Rfc1123 => format!("{d_name}, {day:02} {m_name} {year:04} {hour:02}:{min:02}:{sec:02} GMT"),
        UtcFormat::Iso8601 => format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.{rem_ms:03}Z"),
        UtcFormat::HmsLong => format!("{hour:02}:{min:02}:{sec:02} GMT+0000 (Coordinated Universal Time)"),
        UtcFormat::DateShort => format!("{d_name} {m_name} {day:02} {year:04}"),
    }
}

pub fn format_utc_ms(ms_f: f64) -> String { format_utc_kind(ms_f, UtcFormat::Rfc1123) }
pub fn format_iso_ms(ms_f: f64) -> String { format_utc_kind(ms_f, UtcFormat::Iso8601) }
pub fn format_hms_utc(ms_f: f64) -> String { format_utc_kind(ms_f, UtcFormat::HmsLong) }

pub fn is_uri_component_safe(b: u8) -> bool {
    b.is_ascii_alphanumeric()
        || matches!(b, b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')')
}

pub fn is_uri_reserved(b: u8) -> bool {
    matches!(b, b';' | b',' | b'/' | b'?' | b':' | b'@' | b'&' | b'=' | b'+' | b'$' | b'#')
}

pub fn is_uri_safe(b: u8) -> bool {
    is_uri_component_safe(b) || is_uri_reserved(b)
}

pub fn bump_slice<T: Clone>(items: &[T], pos: &mut usize, eof: T) -> T {
    let tok = items.get(*pos).cloned().unwrap_or(eof);
    if *pos < items.len() { *pos = pos.saturating_add(1); }
    tok
}
