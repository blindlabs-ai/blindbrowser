pub(super) fn norm_idx(i: i32, len: i32) -> usize {
    let v = if i < 0 { len.saturating_add(i) } else { i };
    if v < 0 { 0 } else if v > len { len as usize } else { v as usize }
}

fn unicode_ccc(c: char) -> u8 {
    match c as u32 {
        0x0334..=0x0338 => 1,
        0x031B => 216,
        0x0302 | 0x030A | 0x030C | 0x0311 => 230,
        0x0300 | 0x0301 | 0x0303 | 0x0304 | 0x0306..=0x0309 | 0x030B | 0x030F => 230,
        0x0315 | 0x0323 | 0x0327 | 0x0328 => 220,
        0x0300..=0x036F => 230,
        _ => 0,
    }
}

const CANON_DECOMP: &[(char, &str)] = &[
    ('\u{00C0}', "A\u{0300}"), ('\u{00C1}', "A\u{0301}"), ('\u{00C2}', "A\u{0302}"),
    ('\u{00C3}', "A\u{0303}"), ('\u{00C4}', "A\u{0308}"), ('\u{00C5}', "A\u{030A}"),
    ('\u{00C7}', "C\u{0327}"), ('\u{00C8}', "E\u{0300}"), ('\u{00C9}', "E\u{0301}"),
    ('\u{00CA}', "E\u{0302}"), ('\u{00CB}', "E\u{0308}"), ('\u{00CC}', "I\u{0300}"),
    ('\u{00CD}', "I\u{0301}"), ('\u{00CE}', "I\u{0302}"), ('\u{00CF}', "I\u{0308}"),
    ('\u{00D1}', "N\u{0303}"), ('\u{00D2}', "O\u{0300}"), ('\u{00D3}', "O\u{0301}"),
    ('\u{00D4}', "O\u{0302}"), ('\u{00D5}', "O\u{0303}"), ('\u{00D6}', "O\u{0308}"),
    ('\u{00D9}', "U\u{0300}"), ('\u{00DA}', "U\u{0301}"), ('\u{00DB}', "U\u{0302}"),
    ('\u{00DC}', "U\u{0308}"), ('\u{00DD}', "Y\u{0301}"), ('\u{00E0}', "a\u{0300}"),
    ('\u{00E1}', "a\u{0301}"), ('\u{00E2}', "a\u{0302}"), ('\u{00E3}', "a\u{0303}"),
    ('\u{00E4}', "a\u{0308}"), ('\u{00E5}', "a\u{030A}"), ('\u{00E7}', "c\u{0327}"),
    ('\u{00E8}', "e\u{0300}"), ('\u{00E9}', "e\u{0301}"), ('\u{00EA}', "e\u{0302}"),
    ('\u{00EB}', "e\u{0308}"), ('\u{00EC}', "i\u{0300}"), ('\u{00ED}', "i\u{0301}"),
    ('\u{00EE}', "i\u{0302}"), ('\u{00EF}', "i\u{0308}"), ('\u{00F1}', "n\u{0303}"),
    ('\u{00F2}', "o\u{0300}"), ('\u{00F3}', "o\u{0301}"), ('\u{00F4}', "o\u{0302}"),
    ('\u{00F5}', "o\u{0303}"), ('\u{00F6}', "o\u{0308}"), ('\u{00F9}', "u\u{0300}"),
    ('\u{00FA}', "u\u{0301}"), ('\u{00FB}', "u\u{0302}"), ('\u{00FC}', "u\u{0308}"),
    ('\u{00FD}', "y\u{0301}"), ('\u{00FF}', "y\u{0308}"), ('\u{0100}', "A\u{0304}"),
    ('\u{0101}', "a\u{0304}"), ('\u{0102}', "A\u{0306}"), ('\u{0103}', "a\u{0306}"),
    ('\u{0104}', "A\u{0328}"), ('\u{0105}', "a\u{0328}"), ('\u{0106}', "C\u{0301}"),
    ('\u{0107}', "c\u{0301}"), ('\u{010C}', "C\u{030C}"), ('\u{010D}', "c\u{030C}"),
    ('\u{0112}', "E\u{0304}"), ('\u{0113}', "e\u{0304}"), ('\u{011A}', "E\u{030C}"),
    ('\u{011B}', "e\u{030C}"), ('\u{0143}', "N\u{0301}"), ('\u{0144}', "n\u{0301}"),
    ('\u{014C}', "O\u{0304}"), ('\u{014D}', "o\u{0304}"), ('\u{015A}', "S\u{0301}"),
    ('\u{015B}', "s\u{0301}"), ('\u{0160}', "S\u{030C}"), ('\u{0161}', "s\u{030C}"),
    ('\u{016A}', "U\u{0304}"), ('\u{016B}', "u\u{0304}"), ('\u{0178}', "Y\u{0308}"),
    ('\u{017D}', "Z\u{030C}"), ('\u{017E}', "z\u{030C}"), ('\u{1EBF}', "\u{00EA}\u{0301}"),
    ('\u{2126}', "\u{03A9}"), ('\u{212A}', "K"), ('\u{212B}', "A\u{030A}"),
];

const COMPAT_DECOMP: &[(char, &str)] = &[
    ('\u{00A0}', " "), ('\u{00AA}', "a"), ('\u{00B2}', "2"), ('\u{00B3}', "3"),
    ('\u{00B5}', "\u{03BC}"), ('\u{00B9}', "1"), ('\u{00BA}', "o"),
    ('\u{2026}', "..."), ('\u{2122}', "TM"), ('\u{3000}', " "),
    ('\u{FB00}', "ff"), ('\u{FB01}', "fi"), ('\u{FB02}', "fl"),
    ('\u{FB03}', "ffi"), ('\u{FB04}', "ffl"), ('\u{FB05}', "st"), ('\u{FB06}', "st"),
];

fn push_decomposed(c: char, compat: bool, out: &mut Vec<char>) {
    let u = c as u32;
    if (0xAC00..=0xD7A3).contains(&u) {
        let s_idx = u - 0xAC00;
        let l = 0x1100 + s_idx / 588;
        let v = 0x1161 + (s_idx % 588) / 28;
        let t = s_idx % 28;
        out.push(char::from_u32(l).unwrap_or(c));
        out.push(char::from_u32(v).unwrap_or(c));
        if t > 0 {
            out.push(char::from_u32(0x11A7 + t).unwrap_or(c));
        }
        return;
    }
    if compat {
        if (0xFF01..=0xFF5E).contains(&u) {
            if let Some(asc) = char::from_u32(u - 0xFEE0) {
                out.push(asc);
                return;
            }
        }
        if let Some(&(_, rep)) = COMPAT_DECOMP.iter().find(|&&(k, _)| k == c) {
            for rc in rep.chars() {
                push_decomposed(rc, true, out);
            }
            return;
        }
    }
    if let Some(&(_, rep)) = CANON_DECOMP.iter().find(|&&(k, _)| k == c) {
        for rc in rep.chars() {
            push_decomposed(rc, compat, out);
        }
        return;
    }
    out.push(c);
}

fn canonical_compose_pair(a: char, b: char) -> Option<char> {
    let au = a as u32;
    let bu = b as u32;
    if (0x1100..=0x1112).contains(&au) && (0x1161..=0x1175).contains(&bu) {
        let s = 0xAC00 + (au - 0x1100) * 588 + (bu - 0x1161) * 28;
        return char::from_u32(s);
    }
    if (0xAC00..=0xD7A3).contains(&au)
        && (au - 0xAC00) % 28 == 0
        && (0x11A8..=0x11C2).contains(&bu)
    {
        return char::from_u32(au + (bu - 0x11A7));
    }
    let mut buf = [0u8; 8];
    let alen = a.encode_utf8(&mut buf).len();
    let blen = b.encode_utf8(&mut buf[alen..]).len();
    let pair = std::str::from_utf8(&buf[..alen + blen]).ok()?;
    CANON_DECOMP
        .iter()
        .find(|&&(k, rep)| k != '\u{212B}' && rep == pair)
        .map(|&(k, _)| k)
}

pub(super) fn normalize_unicode_str(s: &str, form: &str) -> String {
    let compat = matches!(form, "NFKC" | "NFKD");
    let compose = matches!(form, "NFC" | "NFKC");
    let mut chars = Vec::with_capacity(s.len());
    for c in s.chars() {
        push_decomposed(c, compat, &mut chars);
    }
    let mut i = 0;
    while i < chars.len() {
        if unicode_ccc(chars[i]) == 0 {
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && unicode_ccc(chars[i]) != 0 {
            i += 1;
        }
        crate::util_sort::sort_stable_by_key(&mut chars[start..i], |&c| unicode_ccc(c));
    }
    if !compose || chars.is_empty() {
        return chars.into_iter().collect();
    }
    let mut out = Vec::with_capacity(chars.len());
    let mut starter_idx: Option<usize> = None;
    let mut last_ccc = 0u8;
    for c in chars {
        let ccc = unicode_ccc(c);
        if let Some(si) = starter_idx {
            if last_ccc == 0 || last_ccc < ccc {
                if let Some(comp) = canonical_compose_pair(out[si], c) {
                    out[si] = comp;
                    continue;
                }
            }
        }
        if ccc == 0 {
            starter_idx = Some(out.len());
        }
        last_ccc = ccc;
        out.push(c);
    }
    out.into_iter().collect()
}
