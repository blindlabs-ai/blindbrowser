//! HTML5 void tags, single-pass entity decoding, and tag scanning helpers.

const NAMED_ENTITIES: &[(&str, &str)] = &[
    ("amp", "&"),
    ("lt", "<"),
    ("gt", ">"),
    ("quot", "\""),
    ("apos", "'"),
    ("nbsp", "\u{00A0}"),
    ("copy", "\u{00A9}"),
    ("reg", "\u{00AE}"),
    ("trade", "\u{2122}"),
    ("mdash", "\u{2014}"),
    ("ndash", "\u{2013}"),
    ("rarr", "\u{2192}"),
    ("larr", "\u{2190}"),
    ("uarr", "\u{2191}"),
    ("darr", "\u{2193}"),
    ("bull", "\u{2022}"),
    ("hellip", "\u{2026}"),
    ("laquo", "\u{00AB}"),
    ("raquo", "\u{00BB}"),
    ("times", "\u{00D7}"),
    ("divide", "\u{00F7}"),
    ("euro", "\u{20AC}"),
    ("pound", "\u{00A3}"),
    ("yen", "\u{00A5}"),
    ("deg", "\u{00B0}"),
    ("plusmn", "\u{00B1}"),
];

pub fn is_html5_void_tag(tag: &str) -> bool {
    matches!(
        tag,
        "area"
            | "base"
            | "br"
            | "col"
            | "embed"
            | "hr"
            | "img"
            | "input"
            | "link"
            | "meta"
            | "param"
            | "source"
            | "track"
            | "wbr"
    )
}

pub fn decode_html_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    let bytes = raw.as_bytes();
    let mut out = String::with_capacity(raw.len());
    let mut i: usize = 0;
    while i < bytes.len() {
        if bytes.get(i).copied() == Some(b'&') {
            if let Some((decoded, next_i)) = try_decode_entity(raw, i) {
                out.push_str(&decoded);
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

fn try_decode_entity(raw: &str, amp_pos: usize) -> Option<(String, usize)> {
    let tail = raw.get(amp_pos.saturating_add(1)..)?;
    let semi = tail.find(';')?;
    if semi == 0 || semi > 16 {
        return None;
    }
    let token = tail.get(..semi)?;
    let next_i = amp_pos.saturating_add(semi).saturating_add(2);
    if let Some(num) = token.strip_prefix('#') {
        let code = num
            .strip_prefix('x')
            .or_else(|| num.strip_prefix('X'))
            .map_or_else(
                || num.parse::<u32>().ok(),
                |h| u32::from_str_radix(h, 16).ok(),
            )?;
        let ch = if code == 0 {
            '\u{FFFD}'
        } else {
            char::from_u32(code)?
        };
        return Some((ch.to_string(), next_i));
    }
    NAMED_ENTITIES
        .iter()
        .find(|(k, _)| *k == token)
        .map(|(_, v)| ((*v).to_string(), next_i))
}

pub(crate) fn advance_past(html: &str, start: usize, marker: &str) -> usize {
    html.get(start..)
        .and_then(|r| r.find(marker))
        .map_or(html.len(), |off| {
            start.saturating_add(off).saturating_add(marker.len())
        })
}

pub(crate) fn find_tag_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    let mut q: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if q == Some(b) {
            q = None;
        } else if q.is_none() && (b == b'"' || b == b'\'') {
            q = Some(b);
        } else if q.is_none() && b == b'>' {
            return i;
        }
        i = i.saturating_add(1);
    }
    bytes.len()
}
