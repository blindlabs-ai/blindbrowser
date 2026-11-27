//! Scanning and type-expression skipping helpers for the TypeScript stripper.

pub(crate) fn is_id_start(c: u8) -> bool { c.is_ascii_alphabetic() || c == b'_' || c == b'$' }
pub(crate) fn is_id_cont(c: u8) -> bool { is_id_start(c) || c.is_ascii_digit() }

pub(crate) fn is_stmt_boundary(prev_word: &str, prev_punct: u8) -> bool {
    matches!(prev_punct, 0 | b';' | b'{' | b'}') && (prev_word.is_empty() || prev_word == "export")
}

pub(crate) fn next_non_ws(b: &[u8], mut i: usize) -> Option<u8> {
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if !c.is_ascii_whitespace() { return Some(c); }
        i = i.saturating_add(1);
    }
    None
}

pub(crate) fn peek_word_after_ws(src: &str, mut i: usize) -> Option<&str> {
    let b = src.as_bytes();
    while i < b.len() && b.get(i).copied().unwrap_or(0).is_ascii_whitespace() {
        i = i.saturating_add(1);
    }
    let start = i;
    while i < b.len() && is_id_cont(b.get(i).copied().unwrap_or(0)) {
        i = i.saturating_add(1);
    }
    (i > start).then(|| src.get(start..i).unwrap_or(""))
}

pub(crate) fn advance_past_word(b: &[u8], mut i: usize, out: &mut String) -> usize {
    while i < b.len() && b.get(i).copied().unwrap_or(0).is_ascii_whitespace() {
        if b.get(i).copied() == Some(b'\n') { out.push('\n'); }
        i = i.saturating_add(1);
    }
    while i < b.len() && is_id_cont(b.get(i).copied().unwrap_or(0)) {
        i = i.saturating_add(1);
    }
    i
}

pub(crate) fn copy_line_comment(b: &[u8], mut i: usize, out: &mut String) -> usize {
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        out.push(char::from(c));
        i = i.saturating_add(1);
        if c == b'\n' { break; }
    }
    i
}

pub(crate) fn copy_block_comment(b: &[u8], mut i: usize, out: &mut String) -> Result<usize, String> {
    out.push_str("/*");
    i = i.saturating_add(2);
    while i.saturating_add(1) < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        let n = b.get(i.saturating_add(1)).copied().unwrap_or(0);
        if c == b'*' && n == b'/' {
            out.push_str("*/");
            return Ok(i.saturating_add(2));
        }
        out.push(char::from(c));
        i = i.saturating_add(1);
    }
    Err("unclosed block comment".to_string())
}

pub(crate) fn copy_quoted(b: &[u8], mut i: usize, quote: u8, out: &mut String) -> Result<usize, String> {
    out.push(char::from(quote));
    i = i.saturating_add(1);
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        out.push(char::from(c));
        i = i.saturating_add(1);
        if c == b'\\' && i < b.len() {
            out.push(char::from(b.get(i).copied().unwrap_or(0)));
            i = i.saturating_add(1);
            continue;
        }
        if c == quote { return Ok(i); }
    }
    Err("unterminated string or template literal".to_string())
}

pub(crate) fn is_param_list_open(b: &[u8], open_idx: usize, prev_word: &str) -> bool {
    if matches!(prev_word, "if" | "while" | "for" | "switch" | "catch" | "return") {
        return false;
    }
    let mut depth: usize = 0;
    let mut i = open_idx;
    while i < b.len() {
        match b.get(i).copied().unwrap_or(0) {
            b'(' => depth = depth.saturating_add(1),
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let after = next_non_ws(b, i.saturating_add(1));
                    let mut j = i.saturating_add(1);
                    while j < b.len() && b.get(j).copied().unwrap_or(0).is_ascii_whitespace() {
                        j = j.saturating_add(1);
                    }
                    let is_arrow = b.get(j).copied() == Some(b'=')
                        && b.get(j.saturating_add(1)).copied() == Some(b'>');
                    return is_arrow || matches!(after, Some(b':' | b'{'));
                }
            }
            _ => {}
        }
        i = i.saturating_add(1);
    }
    false
}

pub(crate) fn is_generic_pos(b: &[u8], idx: usize, prev_word: &str) -> bool {
    if prev_word.is_empty() || matches!(prev_word, "return" | "if" | "while" | "for") {
        return false;
    }
    let mut depth: usize = 0;
    let mut i = idx;
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if matches!(c, b';' | b'\n') { return false; }
        if c == b'<' { depth = depth.saturating_add(1); }
        else if c == b'>' {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return matches!(next_non_ws(b, i.saturating_add(1)), Some(b'(' | b'{'));
            }
        }
        i = i.saturating_add(1);
    }
    false
}

pub(crate) fn try_skip_generics(b: &[u8], idx: usize, out: &mut String) -> Option<usize> {
    let mut depth: usize = 0;
    let mut i = idx;
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == b'\n' { out.push('\n'); }
        if c == b'<' { depth = depth.saturating_add(1); }
        else if c == b'>' {
            depth = depth.saturating_sub(1);
            if depth == 0 { return Some(i.saturating_add(1)); }
        }
        i = i.saturating_add(1);
    }
    None
}

pub(crate) fn skip_type_or_iface(b: &[u8], mut i: usize, is_iface: bool, out: &mut String) -> usize {
    if is_iface {
        let mut depth: usize = 0;
        let mut started = false;
        while i < b.len() {
            let c = b.get(i).copied().unwrap_or(0);
            if c == b'\n' { out.push('\n'); }
            if c == b'{' { depth = depth.saturating_add(1); started = true; }
            else if c == b'}' {
                depth = depth.saturating_sub(1);
                if started && depth == 0 { return i.saturating_add(1); }
            }
            i = i.saturating_add(1);
        }
        return i;
    }
    skip_until_semi_or_nl(b, i, out)
}

pub(crate) fn skip_declare(b: &[u8], mut j: usize, out: &mut String) -> usize {
    let mut depth: usize = 0;
    while j < b.len() {
        let c = b.get(j).copied().unwrap_or(0);
        if c == b'\n' { out.push('\n'); if depth == 0 { return j.saturating_add(1); } }
        if c == b'{' { depth = depth.saturating_add(1); }
        else if c == b'}' {
            depth = depth.saturating_sub(1);
            if depth == 0 { return j.saturating_add(1); }
        } else if c == b';' && depth == 0 {
            return j.saturating_add(1);
        }
        j = j.saturating_add(1);
    }
    j
}

pub(crate) fn skip_until_semi_or_nl(b: &[u8], mut i: usize, out: &mut String) -> usize {
    let mut depth: usize = 0;
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if matches!(c, b'{' | b'(' | b'[' | b'<') { depth = depth.saturating_add(1); }
        else if matches!(c, b'}' | b')' | b']' | b'>') { depth = depth.saturating_sub(1); }
        if c == b'\n' { out.push('\n'); if depth == 0 { return i.saturating_add(1); } }
        if c == b';' && depth == 0 { return i.saturating_add(1); }
        i = i.saturating_add(1);
    }
    i
}

pub(crate) fn skip_until_brace(b: &[u8], mut i: usize, out: &mut String) -> usize {
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == b'{' { break; }
        if c == b'\n' { out.push('\n'); }
        i = i.saturating_add(1);
    }
    i
}

pub(crate) fn skip_type_expr(b: &[u8], mut i: usize, out: &mut String, is_ret: bool) -> usize {
    let (mut angle, mut paren, mut brace, mut brack): (usize, usize, usize, usize) = (0, 0, 0, 0);
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        let n = b.get(i.saturating_add(1)).copied().unwrap_or(0);
        if angle == 0 && paren == 0 && brace == 0 && brack == 0 {
            if c == b'=' && n == b'>' {
                if is_ret { break; }
                i = i.saturating_add(2);
                continue;
            }
            if is_ret && matches!(c, b'{' | b';') { break; }
            if !is_ret && matches!(c, b'=' | b',' | b')' | b';' | b']' | b'}' | b'\n') { break; }
        }
        if c == b'\n' { out.push('\n'); }
        match c {
            b'<' => angle = angle.saturating_add(1), b'>' => angle = angle.saturating_sub(1),
            b'(' => paren = paren.saturating_add(1), b')' => paren = paren.saturating_sub(1),
            b'{' => brace = brace.saturating_add(1), b'}' => brace = brace.saturating_sub(1),
            b'[' => brack = brack.saturating_add(1), b']' => brack = brack.saturating_sub(1),
            _ => {}
        }
        i = i.saturating_add(1);
    }
    i
}
