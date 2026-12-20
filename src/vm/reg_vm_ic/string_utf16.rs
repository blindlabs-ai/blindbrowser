use crate::compiler::reg_lex::{decode_lone_surrogate, encode_lone_surrogate};

pub(crate) fn js_char_utf16_len(ch: char) -> usize {
    if ch.is_ascii() {
        1
    } else if decode_lone_surrogate(ch).is_some() {
        1
    } else {
        ch.len_utf16()
    }
}

pub(crate) fn js_str_utf16_len(s: &str) -> usize {
    if s.is_ascii() {
        return s.len();
    }
    s.chars().map(js_char_utf16_len).sum()
}

pub(crate) fn js_is_well_formed(s: &str) -> bool {
    if s.is_ascii() {
        return true;
    }
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        let Some(u) = decode_lone_surrogate(ch) else {
            continue;
        };
        if (0xD800..=0xDBFF).contains(&u) {
            let Some(&nxt) = chars.peek() else {
                return false;
            };
            if decode_lone_surrogate(nxt).is_some_and(|lo| (0xDC00..=0xDFFF).contains(&lo)) {
                let _ = chars.next();
                continue;
            }
        }
        return false;
    }
    true
}

pub(crate) fn js_to_well_formed(s: &str) -> String {
    if s.is_ascii() {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        let Some(u) = decode_lone_surrogate(ch) else {
            out.push(ch);
            continue;
        };
        if (0xD800..=0xDBFF).contains(&u) {
            if let Some(&nxt) = chars.peek() {
                if let Some(lo) =
                    decode_lone_surrogate(nxt).filter(|lo| (0xDC00..=0xDFFF).contains(lo))
                {
                    let _ = chars.next();
                    let cp = 0x10000_u32
                        .saturating_add((u32::from(u).saturating_sub(0xD800)) << 10)
                        .saturating_add(u32::from(lo).saturating_sub(0xDC00));
                    out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                    continue;
                }
            }
        }
        out.push('\u{FFFD}');
    }
    out
}

pub(crate) fn js_utf16_char_pos_to_utf16_idx(chars: &[char], char_pos: usize) -> usize {
    chars
        .iter()
        .take(char_pos)
        .map(|&ch| js_char_utf16_len(ch))
        .sum()
}

fn js_utf16_advance<I: Iterator<Item = (usize, char)>>(
    iter: I,
    utf16_idx: usize,
    fallback: usize,
) -> usize {
    let mut u = 0usize;
    for (pos, ch) in iter {
        if u >= utf16_idx {
            return pos;
        }
        u = u.saturating_add(js_char_utf16_len(ch));
    }
    fallback
}

pub(crate) fn js_utf16_idx_to_char_pos(chars: &[char], utf16_idx: usize) -> usize {
    js_utf16_advance(chars.iter().copied().enumerate(), utf16_idx, chars.len())
}

pub(crate) fn js_utf16_idx_to_byte_offset(s: &str, utf16_idx: usize) -> usize {
    if s.is_ascii() {
        return utf16_idx.min(s.len());
    }
    js_utf16_advance(s.char_indices(), utf16_idx, s.len())
}

pub(crate) fn js_utf16_idx_to_byte_offset_hint(
    s: &str,
    is_ascii: bool,
    utf16_idx: usize,
) -> usize {
    if is_ascii {
        return utf16_idx.min(s.len());
    }
    js_utf16_idx_to_byte_offset(s, utf16_idx)
}

pub(crate) fn js_utf16_byte_offset_to_utf16_idx(s: &str, byte_off: usize) -> usize {
    if s.is_ascii() {
        return byte_off.min(s.len());
    }
    s.char_indices()
        .take_while(|&(b, _)| b < byte_off)
        .map(|(_, ch)| js_char_utf16_len(ch))
        .sum()
}

pub(crate) fn js_utf16_byte_offset_to_utf16_idx_hint(
    s: &str,
    is_ascii: bool,
    byte_off: usize,
) -> usize {
    if is_ascii {
        return byte_off.min(s.len());
    }
    js_utf16_byte_offset_to_utf16_idx(s, byte_off)
}

pub(crate) fn js_utf16_char_code_at(s: &str, idx: usize) -> Option<u16> {
    if s.is_ascii() {
        return s.as_bytes().get(idx).map(|&b| u16::from(b));
    }
    let mut pos = 0usize;
    for ch in s.chars() {
        if let Some(u) = decode_lone_surrogate(ch) {
            if pos == idx {
                return Some(u);
            }
            pos = pos.saturating_add(1);
        } else if ch.len_utf16() == 1 {
            if pos == idx {
                return Some(ch as u32 as u16);
            }
            pos = pos.saturating_add(1);
        } else {
            let mut buf = [0u16; 2];
            ch.encode_utf16(&mut buf);
            if pos == idx {
                return Some(buf[0]);
            }
            if pos.saturating_add(1) == idx {
                return Some(buf[1]);
            }
            pos = pos.saturating_add(2);
        }
        if pos > idx {
            break;
        }
    }
    None
}

pub(crate) fn js_utf16_char_code_at_hint(s: &str, is_ascii: bool, idx: usize) -> Option<u16> {
    if is_ascii {
        return s.as_bytes().get(idx).map(|&b| u16::from(b));
    }
    js_utf16_char_code_at(s, idx)
}

pub(crate) fn js_utf16_code_point_at(s: &str, idx: usize) -> Option<u32> {
    if s.is_ascii() {
        return s.as_bytes().get(idx).map(|&b| u32::from(b));
    }
    let u0 = js_utf16_char_code_at(s, idx)?;
    if (0xD800..=0xDBFF).contains(&u0) {
        if let Some(u1) = js_utf16_char_code_at(s, idx.saturating_add(1)) {
            if (0xDC00..=0xDFFF).contains(&u1) {
                let cp = 0x10000_u32
                    .saturating_add((u32::from(u0).saturating_sub(0xD800)) << 10)
                    .saturating_add(u32::from(u1).saturating_sub(0xDC00));
                return Some(cp);
            }
        }
    }
    Some(u32::from(u0))
}

pub(crate) fn js_utf16_code_point_at_hint(s: &str, is_ascii: bool, idx: usize) -> Option<u32> {
    if is_ascii {
        return s.as_bytes().get(idx).map(|&b| u32::from(b));
    }
    js_utf16_code_point_at(s, idx)
}

pub(crate) fn js_utf16_char_at(s: &str, idx: usize) -> Option<char> {
    if s.is_ascii() {
        return s.as_bytes().get(idx).map(|&b| char::from(b));
    }
    js_utf16_char_code_at(s, idx).map(|u| encode_lone_surrogate(u32::from(u)))
}

pub(crate) fn js_utf16_char_at_hint(s: &str, is_ascii: bool, idx: usize) -> Option<char> {
    if is_ascii {
        return s.as_bytes().get(idx).map(|&b| char::from(b));
    }
    js_utf16_char_at(s, idx)
}

pub(crate) fn js_utf16_slice_units(s: &str, start: usize, end: usize) -> String {
    if start >= end {
        return String::new();
    }
    if s.is_ascii() {
        let bytes_len = s.len();
        let st = start.min(bytes_len);
        let en = end.min(bytes_len);
        return if st < en {
            s[st..en].to_string()
        } else {
            String::new()
        };
    }
    let mut out = String::new();
    let mut pos = 0usize;
    for ch in s.chars() {
        let ulen = js_char_utf16_len(ch);
        let next_pos = pos.saturating_add(ulen);
        if next_pos <= start {
            pos = next_pos;
            continue;
        }
        if pos >= end {
            break;
        }
        if pos >= start && next_pos <= end {
            out.push(ch);
        } else {
            let mut buf = [0u16; 2];
            ch.encode_utf16(&mut buf);
            if pos >= start && pos < end {
                out.push(encode_lone_surrogate(u32::from(buf[0])));
            }
            let second_pos = pos.saturating_add(1);
            if second_pos >= start && second_pos < end {
                out.push(encode_lone_surrogate(u32::from(buf[1])));
            }
        }
        pos = next_pos;
    }
    out
}

pub(crate) fn js_utf16_slice_units_hint(
    s: &str,
    is_ascii: bool,
    start: usize,
    end: usize,
) -> String {
    if start >= end {
        return String::new();
    }
    if is_ascii {
        let bytes_len = s.len();
        let st = start.min(bytes_len);
        let en = end.min(bytes_len);
        return if st < en {
            s[st..en].to_string()
        } else {
            String::new()
        };
    }
    js_utf16_slice_units(s, start, end)
}

pub(crate) fn js_utf16_pad(s: &str, pad_str: &str, target_len: usize, start: bool) -> String {
    let cur_len = js_str_utf16_len(s);
    if cur_len >= target_len || pad_str.is_empty() {
        return s.to_string();
    }
    let pad_unit_len = js_str_utf16_len(pad_str);
    if pad_unit_len == 0 {
        return s.to_string();
    }
    let need = target_len.saturating_sub(cur_len);
    let reps = need / pad_unit_len;
    let rem = need % pad_unit_len;
    let mut pad = String::with_capacity(need);
    for _ in 0..reps {
        pad.push_str(pad_str);
    }
    if rem > 0 {
        pad.push_str(&js_utf16_slice_units(pad_str, 0, rem));
    }
    if start {
        format!("{pad}{s}")
    } else {
        format!("{s}{pad}")
    }
}
