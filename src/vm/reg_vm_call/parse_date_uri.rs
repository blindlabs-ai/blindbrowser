use crate::constants::codec_util::{
    encode_percent, hex_val, is_uri_component_safe, is_uri_safe,
};
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;
use std::time::{SystemTime, UNIX_EPOCH};

pub(crate) fn is_obj_override(w: JsWord) -> bool {
    w.as_obj_id().is_some()
        || w.as_elem_id().is_some()
        || w.as_arr_id().is_some()
        || w.as_func_id().is_some()
        || w.as_map_id().is_some()
        || w.as_set_id().is_some()
        || w.as_u8a_id().is_some()
        || w.as_prom_id().is_some()
        || w.as_nat_id().is_some()
}

pub(super) fn epoch_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_millis() as f64)
}

pub(super) fn time_clip(ms: f64) -> f64 {
    if !ms.is_finite() || ms.abs() > 8.64e15 {
        f64::NAN
    } else if ms == 0.0 {
        0.0
    } else {
        ms.trunc()
    }
}

pub(super) fn civil_parts_to_ms_raw(
    mut y: i64,
    m0: i64,
    day: f64,
    hour: f64,
    min: f64,
    sec: f64,
    ms: f64,
) -> f64 {
    if !(day.is_finite() && hour.is_finite() && min.is_finite() && sec.is_finite() && ms.is_finite()) {
        return f64::NAN;
    }
    if day.abs() > 1e12 || hour.abs() > 1e12 || min.abs() > 1e12 || sec.abs() > 1e12 || ms.abs() > 8.65e15 {
        return f64::NAN;
    }
    y = y.saturating_add(m0.div_euclid(12));
    let m = (m0.rem_euclid(12) + 1) as u64;
    let y_adj = y - i64::from(m <= 2);
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = (y_adj - era * 400) as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + (doe as i64) - 719_468 + (day.trunc() as i64 - 1);
    time_clip(
        (days as f64) * 86_400_000.0
            + hour.trunc() * 3_600_000.0
            + min.trunc() * 60_000.0
            + sec.trunc() * 1_000.0
            + ms.trunc(),
    )
}

fn civil_parts_to_ms(mut y: i64, m0: i64, day: f64, hour: f64, min: f64, sec: f64, ms: f64) -> f64 {
    if (0..=99).contains(&y) {
        y += 1900;
    }
    civil_parts_to_ms_raw(y, m0, day, hour, min, sec, ms)
}

pub(super) fn date_parts_to_ms(vm: &RegVm, args: &[JsWord]) -> f64 {
    let Some(&a0) = args.first() else { return f64::NAN; };
    let raw_y = vm.to_num(a0);
    let raw_m = args.get(1).map_or(0.0, |&w| vm.to_num(w));
    if !raw_y.is_finite() || !raw_m.is_finite() {
        return f64::NAN;
    }
    let y = raw_y.trunc() as i64;
    let m0 = raw_m.trunc() as i64;
    let day = args.get(2).map_or(1.0, |&w| vm.to_num(w));
    let hour = args.get(3).map_or(0.0, |&w| vm.to_num(w));
    let min = args.get(4).map_or(0.0, |&w| vm.to_num(w));
    let sec = args.get(5).map_or(0.0, |&w| vm.to_num(w));
    let ms = args.get(6).map_or(0.0, |&w| vm.to_num(w));
    civil_parts_to_ms(y, m0, day, hour, min, sec, ms)
}

pub(super) fn parse_date_ms(raw: &str) -> f64 {
    let s = raw.trim();
    if s.is_empty() {
        return f64::NAN;
    }
    if let Ok(n) = s.parse::<f64>() {
        return n;
    }
    let (date_part, time_part) = match s.find(['T', 't', ' ']) {
        Some(idx) => (&s[..idx], Some(&s[idx + 1..])),
        None => (s, None),
    };
    let mut d_it = date_part.split('-');
    let Some(y_str) = d_it.next() else { return f64::NAN; };
    let Ok(year) = y_str.parse::<i64>() else { return f64::NAN; };
    let month: i64 = match d_it.next() {
        Some(ms) => match ms.parse::<i64>() {
            Ok(v) if (1..=12).contains(&v) => v,
            _ => return f64::NAN,
        },
        None => 1,
    };
    let day: f64 = match d_it.next() {
        Some(ds) => match ds.parse::<u32>() {
            Ok(v) if (1..=31).contains(&v) => f64::from(v),
            _ => return f64::NAN,
        },
        None => 1.0,
    };
    let mut hour = 0.0;
    let mut min = 0.0;
    let mut sec = 0.0;
    let mut ms = 0.0;
    let mut tz_offset_ms = 0.0;
    if let Some(mut tp) = time_part {
        if let Some(stripped) = tp.strip_suffix('Z').or_else(|| tp.strip_suffix('z')) {
            tp = stripped;
        } else if let Some(pos) = tp.rfind(['+', '-']).filter(|&p| p > 0) {
            let sign = if tp.as_bytes().get(pos) == Some(&b'-') { -1.0 } else { 1.0 };
            let off_str = &tp[pos + 1..];
            tp = &tp[..pos];
            let (oh, om) = if let Some((h, m)) = off_str.split_once(':') {
                (h.parse::<f64>().unwrap_or(0.0), m.parse::<f64>().unwrap_or(0.0))
            } else if off_str.len() == 4 {
                (
                    off_str[..2].parse::<f64>().unwrap_or(0.0),
                    off_str[2..].parse::<f64>().unwrap_or(0.0),
                )
            } else {
                (off_str.parse::<f64>().unwrap_or(0.0), 0.0)
            };
            tz_offset_ms = sign * (oh * 3_600_000.0 + om * 60_000.0);
        }
        let mut t_it = tp.split(':');
        hour = t_it.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        min = t_it.next().and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        if let Some(sec_s) = t_it.next() {
            if let Some((ss, ms_s)) = sec_s.split_once('.') {
                sec = ss.parse::<f64>().unwrap_or(0.0);
                let mut padded = ms_s.chars().take(3).collect::<String>();
                while padded.len() < 3 {
                    padded.push('0');
                }
                ms = padded.parse::<f64>().unwrap_or(0.0);
            } else {
                sec = sec_s.parse::<f64>().unwrap_or(0.0);
            }
        }
    }
    let y_fix = if (0..=99).contains(&year) { year } else { year };
    let y_adj = y_fix - i64::from(month <= 2);
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = (y_adj - era * 400) as u64;
    let m_u = month as u64;
    let doy = (153 * (if m_u > 2 { m_u - 3 } else { m_u + 9 }) + 2) / 5;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + (doe as i64) - 719_468 + (day as i64 - 1);
    (days as f64) * 86_400_000.0
        + hour * 3_600_000.0
        + min * 60_000.0
        + sec * 1_000.0
        + ms
        - tz_offset_ms
}

pub(super) fn js_parse_int(raw: &str, radix_opt: Option<f64>) -> f64 {
    let s = raw.trim_start();
    let (neg, mut rest) = if let Some(r) = s.strip_prefix('-') {
        (true, r)
    } else if let Some(r) = s.strip_prefix('+') {
        (false, r)
    } else {
        (false, s)
    };
    let mut radix = radix_opt.map_or(0i32, |v| if v.is_finite() { v as i32 } else { 0 });
    if radix == 0 {
        if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
            radix = 16;
            rest = hex;
        } else {
            radix = 10;
        }
    } else if radix == 16 {
        if let Some(hex) = rest.strip_prefix("0x").or_else(|| rest.strip_prefix("0X")) {
            rest = hex;
        }
    } else if !(2..=36).contains(&radix) {
        return f64::NAN;
    }
    let mut acc = 0.0f64;
    let mut count = 0usize;
    let rad_u32 = radix as u32;
    let rad_f64 = f64::from(radix);
    for ch in rest.chars() {
        let Some(d) = ch.to_digit(rad_u32) else { break; };
        acc = acc * rad_f64 + f64::from(d);
        count = count.saturating_add(1);
    }
    if count == 0 {
        return f64::NAN;
    }
    if neg { -acc } else { acc }
}

pub(super) fn js_parse_float(raw: &str) -> f64 {
    let s = raw.trim_start();
    if s.starts_with("Infinity") || s.starts_with("+Infinity") {
        return f64::INFINITY;
    }
    if s.starts_with("-Infinity") {
        return f64::NEG_INFINITY;
    }
    let bytes = s.as_bytes();
    let mut i = 0usize;
    if matches!(bytes.get(i), Some(b'+' | b'-')) {
        i = i.saturating_add(1);
    }
    let mut digits = 0usize;
    while bytes.get(i).is_some_and(u8::is_ascii_digit) {
        i = i.saturating_add(1);
        digits = digits.saturating_add(1);
    }
    if bytes.get(i) == Some(&b'.') {
        i = i.saturating_add(1);
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i = i.saturating_add(1);
            digits = digits.saturating_add(1);
        }
    }
    if digits == 0 {
        return f64::NAN;
    }
    let mut end = i;
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        let mut j = i.saturating_add(1);
        if matches!(bytes.get(j), Some(b'+' | b'-')) {
            j = j.saturating_add(1);
        }
        let exp_start = j;
        while bytes.get(j).is_some_and(u8::is_ascii_digit) {
            j = j.saturating_add(1);
        }
        if j > exp_start {
            end = j;
        }
    }
    s.get(..end)
        .and_then(|sub| sub.parse::<f64>().ok())
        .unwrap_or(f64::NAN)
}

pub(super) fn js_encode_uri_component(s: &str) -> String {
    encode_percent(s, is_uri_component_safe, false)
}

pub(super) fn js_encode_uri(s: &str) -> String {
    encode_percent(s, is_uri_safe, false)
}

fn js_decode_uri_inner(s: &str, preserve_reserved: bool) -> Result<String, JsTrap> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if b == b'%' {
            let hi = bytes.get(i.saturating_add(1)).copied().and_then(hex_val);
            let lo = bytes.get(i.saturating_add(2)).copied().and_then(hex_val);
            let (Some(h), Some(l)) = (hi, lo) else {
                return Err(JsTrap::TypeError("URIError: malformed URI sequence".to_string()));
            };
            let decoded = (h << 4) | l;
            if preserve_reserved
                && matches!(
                    decoded,
                    b';' | b'/' | b'?' | b':' | b'@' | b'&' | b'=' | b'+' | b'$' | b',' | b'#'
                )
            {
                if let Some(sl) = bytes.get(i..i + 3) {
                    out.extend_from_slice(sl);
                }
            } else {
                out.push(decoded);
            }
            i = i.saturating_add(3);
        } else {
            out.push(b);
            i = i.saturating_add(1);
        }
    }
    String::from_utf8(out)
        .map_err(|_| JsTrap::TypeError("URIError: invalid UTF-8 sequence".to_string()))
}

pub(super) fn js_decode_uri_component(s: &str) -> Result<String, JsTrap> {
    js_decode_uri_inner(s, false)
}

pub(super) fn js_decode_uri(s: &str) -> Result<String, JsTrap> {
    js_decode_uri_inner(s, true)
}

fn is_escape_safe(cu: u16) -> bool {
    cu < 128
        && ((cu as u8).is_ascii_alphanumeric()
            || matches!(cu as u8, b'@' | b'*' | b'_' | b'+' | b'-' | b'.' | b'/'))
}

pub(super) fn js_escape(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len());
    for cu in s.encode_utf16() {
        if is_escape_safe(cu) {
            out.push(char::from(cu as u8));
        } else if cu < 256 {
            out.push('%');
            out.push(char::from(HEX[((cu >> 4) & 0xF) as usize]));
            out.push(char::from(HEX[(cu & 0xF) as usize]));
        } else {
            out.push_str("%u");
            out.push(char::from(HEX[((cu >> 12) & 0xF) as usize]));
            out.push(char::from(HEX[((cu >> 8) & 0xF) as usize]));
            out.push(char::from(HEX[((cu >> 4) & 0xF) as usize]));
            out.push(char::from(HEX[(cu & 0xF) as usize]));
        }
    }
    out
}

pub(super) fn js_unescape(s: &str) -> String {
    let units: Vec<u16> = s.encode_utf16().collect();
    let mut out: Vec<u16> = Vec::with_capacity(units.len());
    let mut i = 0usize;
    let hex_u16 = |u: u16| -> Option<u16> {
        u8::try_from(u).ok().and_then(hex_val).map(u16::from)
    };
    while i < units.len() {
        if units[i] == u16::from(b'%') {
            if i.saturating_add(5) < units.len() && units[i + 1] == u16::from(b'u') {
                if let (Some(h0), Some(h1), Some(h2), Some(h3)) = (
                    hex_u16(units[i + 2]),
                    hex_u16(units[i + 3]),
                    hex_u16(units[i + 4]),
                    hex_u16(units[i + 5]),
                ) {
                    out.push((h0 << 12) | (h1 << 8) | (h2 << 4) | h3);
                    i = i.saturating_add(6);
                    continue;
                }
            }
            if i.saturating_add(2) < units.len() {
                if let (Some(hi), Some(lo)) = (hex_u16(units[i + 1]), hex_u16(units[i + 2])) {
                    out.push((hi << 4) | lo);
                    i = i.saturating_add(3);
                    continue;
                }
            }
        }
        out.push(units[i]);
        i = i.saturating_add(1);
    }
    String::from_utf16_lossy(&out)
}

pub(super) fn is_callable_host(h: HostBuiltin) -> bool {
    matches!(
        h,
        HostBuiltin::Fetch
            | HostBuiltin::BlindFetch
            | HostBuiltin::SetTimeout
            | HostBuiltin::QueueMicrotask
            | HostBuiltin::Object
            | HostBuiltin::Array
            | HostBuiltin::Promise
            | HostBuiltin::MapCtor
            | HostBuiltin::SetCtor
            | HostBuiltin::Uint8ArrayCtor
    )
}
