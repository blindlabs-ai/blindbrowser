//! Proportional and monospace TrueType-calibrated text measurement and word/pre wrapping.
//! Fixed-point additive monoid in Z[1/2560] (exact 1/256 em sans + exact 0.600 em mono).

#[rustfmt::skip]
const ADV_REG_256: [u16; 95] = [
    71, 71, 91, 142, 142, 228, 171, 49, 85, 85, 100, 150, 71, 85, 71, 71,
    142, 142, 142, 142, 142, 142, 142, 142, 142, 142, 71, 71, 150, 150, 150, 142, 260,
    171, 171, 185, 185, 171, 156, 199, 185, 71, 128, 171, 142, 213, 185, 199, 171, 199, 185, 171,
    156, 185, 171, 242, 171, 171, 156, 71, 71, 71, 120, 142, 85,
    142, 142, 128, 142, 142, 71, 142, 142, 57, 57, 128, 57, 213, 142, 142, 142, 142, 85, 128, 71,
    142, 128, 185, 128, 128, 128, 86, 66, 86, 150,
];

#[rustfmt::skip]
const ADV_BOLD_256: [u16; 95] = [
    71, 85, 121, 142, 142, 228, 185, 61, 85, 85, 100, 150, 71, 85, 71, 71,
    142, 142, 142, 142, 142, 142, 142, 142, 142, 142, 85, 85, 150, 150, 150, 156, 250,
    185, 185, 185, 185, 171, 156, 199, 185, 71, 142, 185, 156, 213, 185, 199, 171, 199, 185, 171,
    156, 185, 171, 242, 171, 171, 156, 85, 71, 85, 150, 142, 85,
    142, 156, 142, 156, 142, 85, 156, 156, 71, 71, 142, 71, 228, 156, 156, 156, 156, 100, 142, 85,
    156, 142, 199, 142, 142, 128, 100, 72, 100, 150,
];

const MONO_ADV_2560: u32 = 1536;

#[inline]
pub fn is_zero_advance_char(ch: char) -> bool {
    let c = ch as u32;
    matches!(
        c,
        0x00AD
            | 0x0300..=0x036F
            | 0x0483..=0x0489
            | 0x0591..=0x05BD
            | 0x05BF
            | 0x05C1..=0x05C2
            | 0x05C4..=0x05C5
            | 0x05C7
            | 0x0610..=0x061A
            | 0x064B..=0x065F
            | 0x0670
            | 0x06D6..=0x06DC
            | 0x06DF..=0x06E4
            | 0x06E7..=0x06E8
            | 0x06EA..=0x06ED
            | 0x0900..=0x0902
            | 0x093C
            | 0x0941..=0x0948
            | 0x094D
            | 0x0951..=0x0957
            | 0x1AB0..=0x1AFF
            | 0x1DC0..=0x1DFF
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x206F
            | 0x20D0..=0x20FF
            | 0xFE00..=0xFE0F
            | 0xFE20..=0xFE2F
            | 0xFEFF
            | 0xE0100..=0xE01EF
    )
}

fn latin_fallback_advance_256(code: u32, bold: bool) -> u32 {
    let mapped = match code {
        0x00A0 => ' ',
        0x00C0..=0x00C5 => 'A',
        0x00C6 => return 256,
        0x00C7 => 'C',
        0x00C8..=0x00CB => 'E',
        0x00CC..=0x00CF => 'I',
        0x00D0 => 'D',
        0x00D1 => 'N',
        0x00D2..=0x00D6 | 0x00D8 => 'O',
        0x00D7 | 0x00F7 => '+',
        0x00D9..=0x00DC => 'U',
        0x00DD => 'Y',
        0x00DF => return if bold { 170 } else { 156 },
        0x00E0..=0x00E5 => 'a',
        0x00E6 => return if bold { 242 } else { 228 },
        0x00E7 => 'c',
        0x00E8..=0x00EB => 'e',
        0x00EC..=0x00EF => 'i',
        0x00F0 => 'o',
        0x00F1 => 'n',
        0x00F2..=0x00F6 | 0x00F8 => 'o',
        0x00F9..=0x00FC => 'u',
        0x00FD | 0x00FF => 'y',
        0x0152 | 0x2014 | 0x2026 => return 256,
        0x0153 => return if bold { 242 } else { 228 },
        0x2013 => 'a',
        0x2018 | 0x2019 => '\'',
        0x201C | 0x201D => '"',
        _ => return 142,
    };
    let idx = (mapped as u32 - 0x20) as usize;
    u32::from(if bold { ADV_BOLD_256[idx] } else { ADV_REG_256[idx] })
}

pub fn char_advance_v2(font_size: u32) -> u32 {
    round_2560_to_px(MONO_ADV_2560.saturating_mul(font_size)).max(1)
}

pub fn glyph_advance_256(ch: char, bold: bool) -> u32 {
    if is_zero_advance_char(ch) {
        return 0;
    }
    let code = ch as u32;
    if (0x20..=0x7E).contains(&code) {
        let idx = (code - 0x20) as usize;
        u32::from(if bold { ADV_BOLD_256[idx] } else { ADV_REG_256[idx] })
    } else {
        latin_fallback_advance_256(code, bold)
    }
}

#[inline]
fn glyph_advance_2560(ch: char, bold: bool, mono: bool) -> u32 {
    if is_zero_advance_char(ch) {
        return 0;
    }
    if mono {
        MONO_ADV_2560
    } else {
        glyph_advance_256(ch, bold).saturating_mul(10)
    }
}

#[inline]
fn round_2560_to_px(val_2560: u32) -> u32 {
    val_2560.saturating_add(1280) / 2560
}

fn text_width_2560(text: &str, font_size: u32, bold: bool, mono: bool) -> u32 {
    let mut sum_2560 = 0u32;
    for ch in text.chars() {
        sum_2560 = sum_2560.saturating_add(glyph_advance_2560(ch, bold, mono));
    }
    sum_2560.saturating_mul(font_size)
}

pub fn text_width_px(text: &str, font_size: u32, bold: bool) -> u32 {
    round_2560_to_px(text_width_2560(text, font_size, bold, false))
}

pub fn text_width_px_styled(text: &str, font_size: u32, bold: bool, mono: bool) -> u32 {
    round_2560_to_px(text_width_2560(text, font_size, bold, mono))
}

pub(crate) fn space_width_px(font_size: u32, bold: bool, mono: bool) -> u32 {
    round_2560_to_px(glyph_advance_2560(' ', bold, mono).saturating_mul(font_size))
}

pub(crate) fn measure_text_single_line_fast(
    text: &str,
    font_size: u32,
    bold: bool,
    max_w: u32,
    preserve_nl: bool,
    nowrap: bool,
    mono: bool,
) -> Option<(u32, usize)> {
    if text.is_empty() {
        return Some((0, 0));
    }
    let eff_w = if max_w == 0 { font_size.max(8) } else { max_w };
    if preserve_nl {
        if text.contains('\n') || text.contains('\r') {
            return None;
        }
        let w = text_width_px_styled(text, font_size, bold, mono);
        return (w <= eff_w).then_some((w.min(max_w), 1));
    }
    if nowrap {
        return None;
    }
    let bytes = text.as_bytes();
    if bytes.first().is_some_and(u8::is_ascii_whitespace)
        || bytes.last().is_some_and(u8::is_ascii_whitespace)
    {
        return None;
    }
    let mut prev_ws = false;
    for &b in bytes {
        if b == b'\n' || b == b'\r' || b == b'\t' || (b.is_ascii_whitespace() && b != b' ') {
            return None;
        }
        if b == b' ' {
            if prev_ws {
                return None;
            }
            prev_ws = true;
        } else {
            prev_ws = false;
        }
    }
    let w = text_width_px_styled(text, font_size, bold, mono);
    (w <= eff_w).then_some((w.min(max_w), 1))
}

pub fn wrap_text_lines_v2(
    text: &str,
    font_size: u32,
    bold: bool,
    max_w: u32,
    preserve_nl: bool,
    nowrap: bool,
    mono: bool,
) -> Vec<String> {
    wrap_text_lines_with_mono(text, font_size, bold, max_w, preserve_nl, nowrap, mono)
}

pub fn wrap_text_lines(text: &str, font_size: u32, max_w: u32) -> Vec<String> {
    wrap_text_lines_with_mono(text, font_size, false, max_w, false, false, false)
}

pub fn wrap_text_lines_pre(
    text: &str,
    font_size: u32,
    max_w: u32,
    preserve_nl: bool,
) -> Vec<String> {
    wrap_text_lines_with_mono(text, font_size, false, max_w, preserve_nl, false, false)
}

fn push_char_wrapped(
    s: &str,
    font_size: u32,
    bold: bool,
    mono: bool,
    max_w: u32,
    lines: &mut Vec<String>,
) {
    let mut cur = String::new();
    let mut cur_2560 = 0u32;
    let limit_2560 = max_w.saturating_mul(2560);
    for ch in s.chars() {
        let g = glyph_advance_2560(ch, bold, mono).saturating_mul(font_size);
        if !cur.is_empty() && g > 0 && cur_2560.saturating_add(g) > limit_2560 {
            lines.push(core::mem::take(&mut cur));
            cur_2560 = 0;
        }
        cur.push(ch);
        cur_2560 = cur_2560.saturating_add(g);
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
}

pub fn wrap_text_lines_styled(
    text: &str,
    font_size: u32,
    bold: bool,
    max_w: u32,
    preserve_nl: bool,
    nowrap: bool,
) -> Vec<String> {
    wrap_text_lines_with_mono(text, font_size, bold, max_w, preserve_nl, nowrap, false)
}

fn wrap_text_lines_with_mono(
    text: &str,
    font_size: u32,
    bold: bool,
    max_w: u32,
    preserve_nl: bool,
    nowrap: bool,
    mono: bool,
) -> Vec<String> {
    let eff_w = if max_w == 0 { font_size.max(8) } else { max_w };
    if preserve_nl {
        let mut lines = Vec::new();
        for raw_line in text.split('\n') {
            let line = raw_line.trim_end_matches('\r');
            if line.is_empty() {
                if !lines.is_empty() {
                    lines.push(String::new());
                }
                continue;
            }
            push_char_wrapped(line, font_size, bold, mono, eff_w, &mut lines);
        }
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        return lines;
    }
    if nowrap {
        let joined: Vec<&str> = text.split_whitespace().collect();
        return if joined.is_empty() { Vec::new() } else { vec![joined.join(" ")] };
    }
    let (mut lines, mut cur) = (Vec::new(), String::new());
    let limit_2560 = eff_w.saturating_mul(2560);
    let sp_2560 = glyph_advance_2560(' ', bold, mono).saturating_mul(font_size);
    let mut cur_2560 = 0u32;
    for word in text.split_whitespace() {
        let w_2560 = text_width_2560(word, font_size, bold, mono);
        if cur.is_empty() {
            if w_2560 <= limit_2560 {
                cur.push_str(word);
                cur_2560 = w_2560;
            } else {
                push_char_wrapped(word, font_size, bold, mono, eff_w, &mut lines);
                if let Some(last) = lines.pop() {
                    cur_2560 = text_width_2560(&last, font_size, bold, mono);
                    cur = last;
                }
            }
        } else if cur_2560.saturating_add(sp_2560).saturating_add(w_2560) <= limit_2560 {
            cur.push(' ');
            cur.push_str(word);
            cur_2560 = cur_2560.saturating_add(sp_2560).saturating_add(w_2560);
        } else {
            lines.push(core::mem::take(&mut cur));
            if w_2560 <= limit_2560 {
                cur.push_str(word);
                cur_2560 = w_2560;
            } else {
                push_char_wrapped(word, font_size, bold, mono, eff_w, &mut lines);
                cur_2560 = 0;
            }
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

pub fn clip_text_to_width(text: &str, font_size: u32, bold: bool, max_w: u32) -> String {
    let limit_2560 = max_w.saturating_mul(2560);
    if text_width_2560(text, font_size, bold, false) <= limit_2560 {
        return text.to_string();
    }
    let (mut out, mut cur_2560) = (String::new(), 0u32);
    for ch in text.chars() {
        let g = glyph_advance_2560(ch, bold, false).saturating_mul(font_size);
        if g > 0 && cur_2560.saturating_add(g) > limit_2560 {
            break;
        }
        out.push(ch);
        cur_2560 = cur_2560.saturating_add(g);
    }
    out
}

pub fn truncate_text_ellipsis(text: &str, font_size: u32, bold: bool, max_w: u32) -> String {
    let limit_2560 = max_w.saturating_mul(2560);
    if text_width_2560(text, font_size, bold, false) <= limit_2560 {
        return text.to_string();
    }
    let ell_2560 = text_width_2560("...", font_size, bold, false);
    if limit_2560 <= ell_2560 {
        return if max_w > 0 { "...".to_string() } else { String::new() };
    }
    let budget_2560 = limit_2560.saturating_sub(ell_2560);
    let (mut out, mut cur_2560) = (String::new(), 0u32);
    for ch in text.chars() {
        let g = glyph_advance_2560(ch, bold, false).saturating_mul(font_size);
        if g > 0 && cur_2560.saturating_add(g) > budget_2560 {
            break;
        }
        out.push(ch);
        cur_2560 = cur_2560.saturating_add(g);
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out.push_str("...");
    out
}
