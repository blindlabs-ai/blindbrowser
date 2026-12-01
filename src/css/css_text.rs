//! Proportional TrueType-calibrated ASCII text measurement and word/pre wrapping.
//! Calibrated in 1/256 em units to LiberationSans Regular and Bold hmtx metrics.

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

pub fn char_advance_v2(font_size: u32) -> u32 {
    font_size.saturating_mul(6).checked_div(10).unwrap_or(8).max(6)
}

pub fn glyph_advance_256(ch: char, bold: bool) -> u32 {
    let code = ch as u32;
    if (0x20..=0x7E).contains(&code) {
        let idx = (code - 0x20) as usize;
        u32::from(if bold { ADV_BOLD_256[idx] } else { ADV_REG_256[idx] })
    } else {
        142
    }
}

fn text_width_256(text: &str, font_size: u32, bold: bool) -> u32 {
    let mut sum_256 = 0u32;
    for ch in text.chars() {
        sum_256 = sum_256.saturating_add(glyph_advance_256(ch, bold));
    }
    sum_256.saturating_mul(font_size)
}

pub fn text_width_px(text: &str, font_size: u32, bold: bool) -> u32 {
    text_width_256(text, font_size, bold).saturating_add(255) / 256
}

pub fn text_width_px_styled(text: &str, font_size: u32, bold: bool, mono: bool) -> u32 {
    if mono {
        (text.chars().count() as u32).saturating_mul(char_advance_v2(font_size))
    } else {
        text_width_px(text, font_size, bold)
    }
}

pub(crate) fn space_width_px(font_size: u32, bold: bool, mono: bool) -> u32 {
    if mono {
        char_advance_v2(font_size)
    } else {
        glyph_advance_256(' ', bold).saturating_mul(font_size).saturating_add(255) / 256
    }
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
    let eff_w = max_w.max(font_size.max(8));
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
    if !mono {
        return wrap_text_lines_styled(text, font_size, bold, max_w, preserve_nl, nowrap);
    }
    let eff_w = max_w.max(font_size.max(8));
    let adv = char_advance_v2(font_size).max(1);
    let max_chars = (eff_w / adv).max(1) as usize;
    let push_mono_wrapped = |s: &str, out: &mut Vec<String>| {
        let mut cur = String::new();
        let mut cnt: usize = 0;
        for ch in s.chars() {
            if cnt >= max_chars {
                out.push(core::mem::take(&mut cur));
                cnt = 0;
            }
            cur.push(ch);
            cnt = cnt.saturating_add(1);
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    };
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
            push_mono_wrapped(line, &mut lines);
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
    let (mut lines, mut cur, mut cur_chars) = (Vec::new(), String::new(), 0usize);
    for word in text.split_whitespace() {
        let wc = word.chars().count();
        if cur.is_empty() {
            if wc <= max_chars {
                cur.push_str(word);
                cur_chars = wc;
            } else {
                push_mono_wrapped(word, &mut lines);
                if let Some(last) = lines.pop() {
                    cur_chars = last.chars().count();
                    cur = last;
                }
            }
        } else if cur_chars.saturating_add(1).saturating_add(wc) <= max_chars {
            cur.push(' ');
            cur.push_str(word);
            cur_chars = cur_chars.saturating_add(1).saturating_add(wc);
        } else {
            lines.push(core::mem::take(&mut cur));
            if wc <= max_chars {
                cur.push_str(word);
                cur_chars = wc;
            } else {
                push_mono_wrapped(word, &mut lines);
                cur_chars = 0;
            }
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

pub fn wrap_text_lines(text: &str, font_size: u32, max_w: u32) -> Vec<String> {
    wrap_text_lines_styled(text, font_size, false, max_w, false, false)
}

pub fn wrap_text_lines_pre(text: &str, font_size: u32, max_w: u32, preserve_nl: bool) -> Vec<String> {
    wrap_text_lines_styled(text, font_size, false, max_w, preserve_nl, false)
}

fn push_char_wrapped(s: &str, font_size: u32, bold: bool, max_w: u32, lines: &mut Vec<String>) {
    let mut cur = String::new();
    let mut cur_256 = 0u32;
    let limit_256 = max_w.saturating_mul(256);
    for ch in s.chars() {
        let g = glyph_advance_256(ch, bold).saturating_mul(font_size);
        if !cur.is_empty() && cur_256.saturating_add(g) > limit_256 {
            lines.push(core::mem::take(&mut cur));
            cur_256 = 0;
        }
        cur.push(ch);
        cur_256 = cur_256.saturating_add(g);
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
    let eff_w = max_w.max(font_size.max(8));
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
            push_char_wrapped(line, font_size, bold, eff_w, &mut lines);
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
    let limit_256 = eff_w.saturating_mul(256);
    let sp_256 = glyph_advance_256(' ', bold).saturating_mul(font_size);
    let mut cur_256 = 0u32;
    for word in text.split_whitespace() {
        let w_256 = text_width_256(word, font_size, bold);
        if cur.is_empty() {
            if w_256 <= limit_256 {
                cur.push_str(word);
                cur_256 = w_256;
            } else {
                push_char_wrapped(word, font_size, bold, eff_w, &mut lines);
                if let Some(last) = lines.pop() {
                    cur_256 = text_width_256(&last, font_size, bold);
                    cur = last;
                }
            }
        } else if cur_256.saturating_add(sp_256).saturating_add(w_256) <= limit_256 {
            cur.push(' ');
            cur.push_str(word);
            cur_256 = cur_256.saturating_add(sp_256).saturating_add(w_256);
        } else {
            lines.push(core::mem::take(&mut cur));
            if w_256 <= limit_256 {
                cur.push_str(word);
                cur_256 = w_256;
            } else {
                push_char_wrapped(word, font_size, bold, eff_w, &mut lines);
                cur_256 = 0;
            }
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}

pub fn clip_text_to_width(text: &str, font_size: u32, bold: bool, max_w: u32) -> String {
    let limit_256 = max_w.saturating_mul(256);
    if text_width_256(text, font_size, bold) <= limit_256 {
        return text.to_string();
    }
    let (mut out, mut cur_256) = (String::new(), 0u32);
    for ch in text.chars() {
        let g = glyph_advance_256(ch, bold).saturating_mul(font_size);
        if cur_256.saturating_add(g) > limit_256 {
            break;
        }
        out.push(ch);
        cur_256 = cur_256.saturating_add(g);
    }
    out
}

pub fn truncate_text_ellipsis(text: &str, font_size: u32, bold: bool, max_w: u32) -> String {
    let limit_256 = max_w.saturating_mul(256);
    if text_width_256(text, font_size, bold) <= limit_256 {
        return text.to_string();
    }
    let ell_256 = text_width_256("...", font_size, bold);
    if limit_256 <= ell_256 {
        return if max_w > 0 { "...".to_string() } else { String::new() };
    }
    let budget_256 = limit_256.saturating_sub(ell_256);
    let (mut out, mut cur_256) = (String::new(), 0u32);
    for ch in text.chars() {
        let g = glyph_advance_256(ch, bold).saturating_mul(font_size);
        if cur_256.saturating_add(g) > budget_256 {
            break;
        }
        out.push(ch);
        cur_256 = cur_256.saturating_add(g);
    }
    while out.ends_with(' ') {
        out.pop();
    }
    out.push_str("...");
    out
}
