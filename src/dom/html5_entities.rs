//! HTML5 void tags, WHATWG Section 13 character reference decoder, and tag scanner.

use std::borrow::Cow;

include!(concat!(env!("OUT_DIR"), "/html5_entities_gen.rs"));

const WIN1252_C1_MAP: [char; 32] = [
    '\u{20AC}', '\u{0081}', '\u{201A}', '\u{0192}', '\u{201E}', '\u{2026}', '\u{2020}',
    '\u{2021}', '\u{02C6}', '\u{2030}', '\u{0160}', '\u{2039}', '\u{0152}', '\u{008D}',
    '\u{017D}', '\u{008F}', '\u{0090}', '\u{2018}', '\u{2019}', '\u{201C}', '\u{201D}',
    '\u{2022}', '\u{2013}', '\u{2014}', '\u{02DC}', '\u{2122}', '\u{0161}', '\u{203A}',
    '\u{0153}', '\u{009D}', '\u{017E}', '\u{0178}',
];

pub fn is_html5_void_tag(tag: &str) -> bool {
    crate::constants::dom_css::VOID_HTML_TAGS.contains(&tag)
        || matches!(
            tag,
            "base" | "basefont" | "bgsound" | "embed" | "frame" | "keygen" | "menuitem" | "param"
                | "track"
        )
}

pub fn compiled_entity_count() -> usize {
    ENTITY_COUNT
}

pub fn decode_html_entities(raw: &str) -> String {
    decode_entities_mode(raw, false)
}

pub fn decode_html_entities_in_attr(raw: &str) -> String {
    decode_entities_mode(raw, true)
}

fn decode_entities_mode(raw: &str, in_attr: bool) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i: usize = 0;
    while i < bytes.len() {
        if bytes.get(i).copied() == Some(b'&') {
            if let Some(next_i) = try_decode_entity_into(raw, i, in_attr, &mut out) {
                i = next_i;
                continue;
            }
        }
        let Some(ch) = raw.get(i..).and_then(|s| s.chars().next()) else {
            break;
        };
        out.push(ch);
        i = i.saturating_add(ch.len_utf8());
    }
    out
}

pub(crate) fn try_decode_entity_into(
    raw: &str,
    amp_pos: usize,
    in_attr: bool,
    out: &mut String,
) -> Option<usize> {
    let tail = raw.get(amp_pos.saturating_add(1)..)?;
    if let Some(after_hash) = tail.strip_prefix('#') {
        let (ch, next_i) = try_decode_numeric(after_hash, amp_pos.saturating_add(2))?;
        out.push(ch);
        return Some(next_i);
    }
    let (cp1, cp2, consumed, ended_semi) = lookup_named_entity(tail)?;
    if in_attr && !ended_semi {
        if let Some(next_b) = tail.as_bytes().get(consumed).copied() {
            if next_b == b'=' || next_b.is_ascii_alphanumeric() {
                return None;
            }
        }
    }
    if let Some(c1) = char::from_u32(cp1) {
        out.push(c1);
    }
    if cp2 != 0 {
        if let Some(c2) = char::from_u32(cp2) {
            out.push(c2);
        }
    }
    Some(amp_pos.saturating_add(1).saturating_add(consumed))
}

fn try_decode_numeric(after_hash: &str, num_start: usize) -> Option<(char, usize)> {
    let (is_hex, digits_str, base_offset) = if let Some(rest) = after_hash
        .strip_prefix('x')
        .or_else(|| after_hash.strip_prefix('X'))
    {
        (true, rest, num_start.saturating_add(1))
    } else {
        (false, after_hash, num_start)
    };
    let bytes = digits_str.as_bytes();
    let mut idx: usize = 0;
    let mut code: u32 = 0;
    while idx < bytes.len() {
        let b = bytes[idx];
        let d = if is_hex {
            match b {
                b'0'..=b'9' => Some((b - b'0') as u32),
                b'a'..=b'f' => Some((b - b'a' + 10) as u32),
                b'A'..=b'F' => Some((b - b'A' + 10) as u32),
                _ => None,
            }
        } else if b.is_ascii_digit() {
            Some((b - b'0') as u32)
        } else {
            None
        };
        let Some(digit) = d else {
            break;
        };
        let radix = if is_hex { 16u32 } else { 10u32 };
        if code <= 0x10_FFFF {
            code = code
                .saturating_mul(radix)
                .saturating_add(digit)
                .min(0x11_0000);
        }
        idx = idx.saturating_add(1);
    }
    if idx == 0 {
        return None;
    }
    let consumed_semi = usize::from(bytes.get(idx).copied() == Some(b';'));
    let next_i = base_offset.saturating_add(idx).saturating_add(consumed_semi);
    let ch = map_numeric_codepoint(code);
    Some((ch, next_i))
}

fn map_numeric_codepoint(code: u32) -> char {
    if code == 0 || (0xD800..=0xDFFF).contains(&code) || code > 0x10_FFFF {
        return '\u{FFFD}';
    }
    if (0x80..=0x9F).contains(&code) {
        return WIN1252_C1_MAP[(code - 0x80) as usize];
    }
    char::from_u32(code).unwrap_or('\u{FFFD}')
}

fn lookup_named_entity(tail: &str) -> Option<(u32, u32, usize, bool)> {
    let bytes = tail.as_bytes();
    let mut node_idx: usize = 0;
    let mut best: Option<(usize, usize, bool)> = None;
    for (depth, &b) in bytes.iter().enumerate() {
        let packed = *ENTITY_TRIE_NODES.get(node_idx)?;
        let child_start = (packed >> 18) as usize;
        let child_len = ((packed >> 12) & 0x3F) as usize;
        if child_len == 0 {
            break;
        }
        let slice = ENTITY_TRIE_BYTES.get(child_start..child_start.saturating_add(child_len))?;
        let Ok(rel) = slice.binary_search(&b) else {
            break;
        };
        let child_id = child_start.saturating_add(rel);
        let child_packed = *ENTITY_TRIE_NODES.get(child_id)?;
        let val_idx = (child_packed & 0xFFF) as usize;
        if val_idx != 0 {
            best = Some((val_idx, depth.saturating_add(1), b == b';'));
        }
        node_idx = child_id;
    }
    let (val_idx, consumed, ended_semi) = best?;
    let cp1 = *ENTITY_CP1.get(val_idx)?;
    let cp2 = *ENTITY_CP2.get(val_idx)?;
    Some((cp1, cp2, consumed, ended_semi))
}

pub(crate) fn replace_nul_fffd(s: &str) -> Cow<'_, str> {
    if s.contains('\0') {
        Cow::Owned(s.replace('\0', "\u{FFFD}"))
    } else {
        Cow::Borrowed(s)
    }
}

pub(crate) fn advance_past(html: &str, start: usize, marker: &str) -> usize {
    html.get(start..)
        .and_then(|r| r.find(marker))
        .map_or(html.len(), |off| {
            start.saturating_add(off).saturating_add(marker.len())
        })
}

fn starts_ci_tag_at(bytes: &[u8], pos: usize, pat: &[u8]) -> bool {
    let Some(tail) = bytes.get(pos..) else {
        return false;
    };
    if tail.len() <= pat.len() {
        return false;
    }
    if !tail[..pat.len()].eq_ignore_ascii_case(pat) {
        return false;
    }
    let next = tail[pat.len()];
    next.is_ascii_whitespace() || next == b'/' || next == b'>'
}

pub(crate) fn find_raw_close_end(html: &str, start: usize, tag: &str) -> (usize, usize) {
    let bytes = html.as_bytes();
    let mut i = start;
    if tag.eq_ignore_ascii_case("script") {
        #[derive(Clone, Copy, PartialEq, Eq)]
        enum ScriptScan {
            Data,
            Escaped,
            DoubleEscaped,
        }
        let mut st = ScriptScan::Data;
        while i < bytes.len() {
            let tail = &bytes[i..];
            match st {
                ScriptScan::Data => {
                    if tail.starts_with(b"<!--") {
                        let self_closed =
                            tail.starts_with(b"<!-->") || tail.starts_with(b"<!--->");
                        if !self_closed {
                            st = ScriptScan::Escaped;
                        }
                        i = i.saturating_add(4);
                        continue;
                    }
                    if starts_ci_tag_at(bytes, i, b"</script") {
                        let after = advance_past(html, i.saturating_add(8), ">");
                        return (i, after);
                    }
                }
                ScriptScan::Escaped => {
                    if tail.starts_with(b"-->") {
                        st = ScriptScan::Data;
                        i = i.saturating_add(3);
                        continue;
                    }
                    if starts_ci_tag_at(bytes, i, b"<script") {
                        st = ScriptScan::DoubleEscaped;
                        i = i.saturating_add(7);
                        continue;
                    }
                    if starts_ci_tag_at(bytes, i, b"</script") {
                        let after = advance_past(html, i.saturating_add(8), ">");
                        return (i, after);
                    }
                }
                ScriptScan::DoubleEscaped => {
                    if tail.starts_with(b"-->") {
                        st = ScriptScan::Data;
                        i = i.saturating_add(3);
                        continue;
                    }
                    if starts_ci_tag_at(bytes, i, b"</script") {
                        st = ScriptScan::Escaped;
                        i = i.saturating_add(8);
                        continue;
                    }
                }
            }
            i = i.saturating_add(1);
        }
        return (html.len(), html.len());
    }
    let pat_owned = format!("</{}", tag.to_ascii_lowercase());
    let pat = pat_owned.as_bytes();
    while i < bytes.len() {
        if starts_ci_tag_at(bytes, i, pat) {
            let after = advance_past(html, i.saturating_add(pat.len()), ">");
            return (i, after);
        }
        i = i.saturating_add(1);
    }
    (html.len(), html.len())
}

pub(crate) fn find_tag_end(bytes: &[u8], start: usize) -> Option<usize> {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum ScanState {
        Name,
        AfterName,
        BeforeVal,
        Quoted(u8),
        Unquoted,
    }

    let mut i = start;
    let mut st = ScanState::Name;
    while i < bytes.len() {
        let b = bytes[i];
        match st {
            ScanState::Name => {
                if b == b'>' {
                    return Some(i);
                }
                if b.is_ascii_whitespace() {
                    st = ScanState::Name;
                } else if b == b'=' {
                    st = ScanState::BeforeVal;
                }
            }
            ScanState::AfterName => {
                if b == b'>' {
                    return Some(i);
                }
                if b == b'=' {
                    st = ScanState::BeforeVal;
                } else if !b.is_ascii_whitespace() {
                    st = ScanState::Name;
                }
            }
            ScanState::BeforeVal => {
                if b == b'>' {
                    return Some(i);
                }
                if !b.is_ascii_whitespace() {
                    st = if b == b'"' || b == b'\'' {
                        ScanState::Quoted(b)
                    } else {
                        ScanState::Unquoted
                    };
                }
            }
            ScanState::Quoted(q) => {
                if b == q {
                    st = ScanState::Name;
                }
            }
            ScanState::Unquoted => {
                if b == b'>' {
                    return Some(i);
                }
                if b.is_ascii_whitespace() {
                    st = ScanState::Name;
                }
            }
        }
        if matches!(st, ScanState::Name) && i > start && b.is_ascii_whitespace() {
            st = ScanState::AfterName;
        }
        i = i.saturating_add(1);
    }
    None
}
