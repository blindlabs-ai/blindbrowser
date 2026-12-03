//! Scanning and type-expression skipping helpers for the TypeScript stripper.

pub(crate) fn is_id_start(c: u8) -> bool { c.is_ascii_alphabetic() || c == b'_' || c == b'$' }
pub(crate) fn is_id_cont(c: u8) -> bool { is_id_start(c) || c.is_ascii_digit() }

pub(crate) fn push_utf8_char(src: &str, i: usize, out: &mut String) -> usize {
    if let Some(ch) = src.get(i..).and_then(|s| s.chars().next()) {
        out.push(ch);
        i.saturating_add(ch.len_utf8().max(1))
    } else {
        i.saturating_add(1)
    }
}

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
    if i < b.len() && is_id_start(b.get(i).copied().unwrap_or(0)) {
        while i < b.len() && is_id_cont(b.get(i).copied().unwrap_or(0)) {
            i = i.saturating_add(1);
        }
    }
    (i > start).then(|| src.get(start..i).unwrap_or(""))
}

pub(crate) fn is_ts_type_decl_after(src: &str, mut i: usize, is_iface: bool) -> bool {
    let b = src.as_bytes();
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == b' ' || c == b'\t' || c == b'\r' {
            i = i.saturating_add(1);
        } else {
            break;
        }
    }
    if i >= b.len() || !is_id_start(b.get(i).copied().unwrap_or(0)) {
        return false;
    }
    while i < b.len() && is_id_cont(b.get(i).copied().unwrap_or(0)) {
        i = i.saturating_add(1);
    }
    if is_iface {
        return true;
    }
    matches!(next_non_ws(b, i), Some(b'=' | b'<'))
}

pub(crate) fn is_member_modifier_pos(b: &[u8], i: usize, prev_word: &str, prev_punct: u8) -> bool {
    if matches!(prev_punct, b'.' | b'#')
        || matches!(
            prev_word,
            "let" | "const" | "var" | "return" | "typeof" | "void" | "delete" | "new"
                | "throw" | "case" | "in" | "of" | "instanceof"
        )
        || matches!(
            prev_punct,
            b'=' | b':' | b'+' | b'-' | b'*' | b'/' | b'%' | b'&' | b'|' | b'^' | b'!' | b'~'
                | b'?' | b'<' | b'>' | b'['
        )
    {
        return false;
    }
    match next_non_ws(b, i) {
        Some(b':' | b'(') | None => false,
        Some(nxt) => is_id_start(nxt) || nxt == b'#' || nxt == b'*',
    }
}

pub(crate) fn is_regex_prefix_word(w: &str) -> bool {
    matches!(
        w,
        "return" | "case" | "throw" | "typeof" | "void" | "delete" | "in" | "of"
            | "instanceof" | "new" | "else" | "do" | "yield" | "await"
    )
}

pub(crate) fn prev_can_precede_regex(
    prev_word: &str,
    prev_punct: u8,
    prev_is_incdec: bool,
    last_paren_ctrl: bool,
    last_brace_expr: bool,
) -> bool {
    if !prev_word.is_empty() {
        return is_regex_prefix_word(prev_word);
    }
    if prev_is_incdec || prev_punct.is_ascii_digit() || prev_punct >= 0x80 {
        return false;
    }
    match prev_punct {
        b')' => last_paren_ctrl,
        b'}' => !last_brace_expr,
        b'.' | b']' | b'"' | b'\'' | b'`' | b'/' => false,
        _ => true,
    }
}

pub(crate) fn is_ctrl_paren_kw(prev_word: &str, prev_was_for: bool) -> bool {
    matches!(prev_word, "if" | "while" | "for" | "with")
        || (prev_word == "await" && prev_was_for)
}

pub(crate) fn is_brace_expr_start(prev_word: &str, prev_punct: u8) -> bool {
    if !prev_word.is_empty() {
        return is_regex_prefix_word(prev_word) || prev_word == "export";
    }
    matches!(
        prev_punct,
        b'=' | b'(' | b'[' | b',' | b':' | b'?' | b'!' | b'~' | b'+' | b'-'
            | b'*' | b'/' | b'%' | b'&' | b'|' | b'^' | b'<' | b'>'
    )
}

pub(crate) fn try_copy_regex(src: &str, start: usize, out: &mut String) -> Option<usize> {
    let b = src.as_bytes();
    let mut i = start.saturating_add(1);
    let mut in_class = false;
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == b'\\' {
            i = i.saturating_add(1);
            let ch = src.get(i..)?.chars().next()?;
            if matches!(ch, '\n' | '\r' | '\u{2028}' | '\u{2029}') {
                return None;
            }
            i = i.saturating_add(ch.len_utf8().max(1));
            continue;
        }
        if c == b'[' { in_class = true; i = i.saturating_add(1); continue; }
        if c == b']' { in_class = false; i = i.saturating_add(1); continue; }
        if c == b'/' && !in_class {
            i = i.saturating_add(1);
            while i < b.len() && b.get(i).copied().unwrap_or(0).is_ascii_alphabetic() {
                i = i.saturating_add(1);
            }
            out.push_str(src.get(start..i)?);
            return Some(i);
        }
        if c == b'\n' || c == b'\r' { return None; }
        if c >= 0x80 {
            let ch = src.get(i..)?.chars().next()?;
            if matches!(ch, '\u{2028}' | '\u{2029}') { return None; }
            i = i.saturating_add(ch.len_utf8().max(1));
        } else {
            i = i.saturating_add(1);
        }
    }
    None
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

pub(crate) fn copy_line_comment(src: &str, start: usize, out: &mut String) -> usize {
    let b = src.as_bytes();
    let mut i = start;
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == b'\n' {
            i = i.saturating_add(1);
            break;
        }
        if c == b'\r' {
            i = i.saturating_add(1);
            if b.get(i).copied() == Some(b'\n') {
                i = i.saturating_add(1);
            }
            break;
        }
        if c >= 0x80 {
            if let Some(ch) = src.get(i..).and_then(|s| s.chars().next()) {
                i = i.saturating_add(ch.len_utf8().max(1));
                if ch == '\u{2028}' || ch == '\u{2029}' {
                    break;
                }
                continue;
            }
        }
        i = i.saturating_add(1);
    }
    out.push_str(src.get(start..i).unwrap_or(""));
    i
}

pub(crate) fn copy_block_comment(src: &str, start: usize, out: &mut String) -> Result<usize, String> {
    let b = src.as_bytes();
    let mut i = start.saturating_add(2);
    while i.saturating_add(1) < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        let n = b.get(i.saturating_add(1)).copied().unwrap_or(0);
        if c == b'*' && n == b'/' {
            let end = i.saturating_add(2);
            out.push_str(src.get(start..end).unwrap_or(""));
            return Ok(end);
        }
        i = i.saturating_add(1);
    }
    Err("unclosed block comment".to_string())
}

pub(crate) fn step_escaped_or_utf8(src: &str, b: &[u8], i: usize) -> usize {
    let c = b.get(i).copied().unwrap_or(0);
    if c == b'\\' {
        let next = i.saturating_add(1);
        if b.get(next).copied() == Some(b'\r')
            && b.get(next.saturating_add(1)).copied() == Some(b'\n')
        {
            return next.saturating_add(2);
        }
        let step = src.get(next..).and_then(|s| s.chars().next()).map_or(0, |ch| ch.len_utf8().max(1));
        return next.saturating_add(step);
    }
    if c >= 0x80 {
        let step = src.get(i..).and_then(|s| s.chars().next()).map_or(1, |ch| ch.len_utf8().max(1));
        return i.saturating_add(step);
    }
    i.saturating_add(1)
}

pub(crate) fn scan_quoted_end(src: &str, start: usize, quote: u8) -> Option<usize> {
    let b = src.as_bytes();
    let mut i = start.saturating_add(1);
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == quote {
            return Some(i.saturating_add(1));
        }
        if c == b'\n' || c == b'\r' {
            return None;
        }
        i = step_escaped_or_utf8(src, b, i);
    }
    None
}

pub(crate) fn copy_quoted_str(
    src: &str,
    start: usize,
    quote: u8,
    out: &mut String,
) -> Result<usize, String> {
    let end = scan_quoted_end(src, start, quote)
        .ok_or_else(|| "unterminated string or template literal".to_string())?;
    out.push_str(src.get(start..end).unwrap_or(""));
    Ok(end)
}

pub(crate) fn ret_type_ends_at_body(b: &[u8], colon_idx: usize) -> bool {
    let mut i = colon_idx.saturating_add(1);
    while i < b.len() {
        if let Some(after) = skip_comment_bytes(b, i, None) {
            i = after;
            continue;
        }
        if matches!(b.get(i).copied(), Some(b' ' | b'\t' | b'\r')) {
            i = i.saturating_add(1);
            continue;
        }
        break;
    }
    let first = match b.get(i).copied() {
        Some(c) if !matches!(c, b'{' | b';' | b',' | b')' | b'}' | b']' | b'\n' | b':' | b'?') => c,
        _ => return false,
    };
    if is_id_start(first) {
        let mut wend = i;
        while wend < b.len() && is_id_cont(b.get(wend).copied().unwrap_or(0)) {
            wend = wend.saturating_add(1);
        }
        if matches!(
            b.get(i..wend),
            Some(
                b"case" | b"default" | b"return" | b"throw" | b"break" | b"continue"
                    | b"var" | b"let" | b"const" | b"if" | b"for" | b"while" | b"switch" | b"try"
            )
        ) {
            return false;
        }
    }
    let (mut angle, mut paren, mut brace, mut brack): (usize, usize, usize, usize) = (0, 0, 0, 0);
    let mut prev_eq = false;
    let mut saw_token = false;
    while i < b.len() {
        if !prev_eq {
            if let Some(after) = skip_comment_bytes(b, i, None) {
                i = after;
                continue;
            }
        }
        let c = b.get(i).copied().unwrap_or(0);
        let top = angle == 0 && paren == 0 && brace == 0 && brack == 0;
        if prev_eq {
            prev_eq = false;
            if c == b'>' {
                if top { return saw_token; }
                i = i.saturating_add(1);
                continue;
            }
            if top { return false; }
            saw_token = true;
            if let Some(after) = skip_comment_bytes(b, i, None) {
                i = after;
                continue;
            }
        }
        if matches!(c, b'"' | b'\'' | b'`') {
            i = skip_quoted_bytes(b, i, c, None);
            saw_token = true;
            continue;
        }
        if top {
            if c == b'{' { return saw_token; }
            if matches!(c, b';' | b',' | b')' | b'}' | b']' | b'\n' | b':' | b'?') {
                return false;
            }
        }
        if c == b'=' {
            prev_eq = true;
            i = i.saturating_add(1);
            continue;
        }
        match c {
            b'<' => angle = angle.saturating_add(1),
            b'>' => { if angle == 0 { return false; } angle = angle.saturating_sub(1); }
            b'(' => paren = paren.saturating_add(1),
            b')' => { if paren == 0 { return false; } paren = paren.saturating_sub(1); }
            b'{' => brace = brace.saturating_add(1),
            b'}' => { if brace == 0 { return false; } brace = brace.saturating_sub(1); }
            b'[' => brack = brack.saturating_add(1),
            b']' => { if brack == 0 { return false; } brack = brack.saturating_sub(1); }
            _ if !c.is_ascii_whitespace() => saw_token = true,
            _ => {}
        }
        i = i.saturating_add(1);
    }
    false
}

pub(crate) fn is_param_list_open(
    b: &[u8],
    open_idx: usize,
    prev_word: &str,
    prev_punct: u8,
    prev_word_after_dot: bool,
    in_ternary: bool,
) -> bool {
    if prev_word_after_dot
        || matches!(prev_punct, b')' | b']' | b'}' | b'.')
        || matches!(
            prev_word,
            "if" | "while" | "for" | "switch" | "catch" | "return" | "case" | "with"
                | "typeof" | "throw" | "yield" | "await" | "new"
        )
    {
        return false;
    }
    let mut depth: usize = 0;
    let mut i = open_idx;
    let mut has_top_level_ternary_q = false;
    while i < b.len() {
        if let Some(after) = skip_comment_bytes(b, i, None) {
            i = after;
            continue;
        }
        let c = b.get(i).copied().unwrap_or(0);
        if matches!(c, b'"' | b'\'' | b'`') {
            i = skip_quoted_bytes(b, i, c, None);
            continue;
        }
        match c {
            b'(' => depth = depth.saturating_add(1),
            b'?' if depth == 1 => {
                let n1 = b.get(i.saturating_add(1)).copied();
                let qdot = n1 == Some(b'.')
                    && !b.get(i.saturating_add(2)).copied().is_some_and(|x| x.is_ascii_digit());
                if n1 == Some(b'?') || qdot {
                    i = i.saturating_add(2);
                    continue;
                }
                let nxt = next_non_ws(b, i.saturating_add(1));
                if !matches!(nxt, Some(b':' | b',' | b')' | b'=')) {
                    has_top_level_ternary_q = true;
                }
            }
            b')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    let mut j = i.saturating_add(1);
                    while j < b.len() {
                        if let Some(after) = skip_comment_bytes(b, j, None) {
                            j = after;
                            continue;
                        }
                        if b.get(j).copied().unwrap_or(0).is_ascii_whitespace() {
                            j = j.saturating_add(1);
                            continue;
                        }
                        break;
                    }
                    let after = b.get(j).copied();
                    let is_arrow = after == Some(b'=')
                        && b.get(j.saturating_add(1)).copied() == Some(b'>');
                    if is_arrow || after == Some(b'{') {
                        return !has_top_level_ternary_q;
                    }
                    if after == Some(b':') {
                        return !in_ternary
                            && !has_top_level_ternary_q
                            && ret_type_ends_at_body(b, j);
                    }
                    return false;
                }
            }
            _ => {}
        }
        i = i.saturating_add(1);
    }
    false
}

fn skip_quoted_bytes(b: &[u8], mut i: usize, quote: u8, mut out: Option<&mut String>) -> usize {
    i = i.saturating_add(1);
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == b'\\' {
            if let Some(ref mut o) = out {
                if b.get(i.saturating_add(1)).copied() == Some(b'\n') {
                    o.push('\n');
                }
            }
            i = i.saturating_add(2);
            continue;
        }
        if c == b'\n' {
            if let Some(ref mut o) = out {
                o.push('\n');
            }
        }
        if c == quote {
            return i.saturating_add(1);
        }
        i = i.saturating_add(1);
    }
    i
}

fn skip_comment_bytes(b: &[u8], mut i: usize, mut out: Option<&mut String>) -> Option<usize> {
    if b.get(i).copied() != Some(b'/') {
        return None;
    }
    let n = b.get(i.saturating_add(1)).copied();
    if n == Some(b'/') {
        i = i.saturating_add(2);
        while i < b.len() && !matches!(b.get(i).copied(), Some(b'\n' | b'\r')) {
            i = i.saturating_add(1);
        }
        return Some(i);
    }
    if n == Some(b'*') {
        i = i.saturating_add(2);
        while i.saturating_add(1) < b.len() {
            let c = b.get(i).copied().unwrap_or(0);
            if c == b'\n' {
                if let Some(ref mut o) = out {
                    o.push('\n');
                }
            }
            if c == b'*' && b.get(i.saturating_add(1)).copied() == Some(b'/') {
                return Some(i.saturating_add(2));
            }
            i = i.saturating_add(1);
        }
        return Some(b.len());
    }
    None
}

pub(crate) fn is_generic_pos(b: &[u8], idx: usize, prev_word: &str) -> bool {
    if prev_word.is_empty()
        || matches!(b.get(idx.saturating_add(1)), Some(b'=' | b'<'))
        || matches!(
            prev_word,
            "return" | "if" | "while" | "for" | "case" | "throw" | "typeof" | "void"
                | "in" | "of" | "else" | "new"
        )
    {
        return false;
    }
    let (mut depth, mut paren, mut brace, mut brack): (usize, usize, usize, usize) = (0, 0, 0, 0);
    let mut i = idx;
    let mut saw_extends = false;
    while i < b.len() {
        if let Some(after) = skip_comment_bytes(b, i, None) {
            i = after;
            continue;
        }
        let c = b.get(i).copied().unwrap_or(0);
        if matches!(c, b'"' | b'\'' | b'`') {
            i = skip_quoted_bytes(b, i, c, None);
            continue;
        }
        let n = b.get(i.saturating_add(1)).copied().unwrap_or(0);
        if c == b'=' && n == b'>' {
            i = i.saturating_add(2);
            continue;
        }
        if matches!(c, b';' | b'\n' | b'+' | b'-' | b'*' | b'/' | b'!' | b'%')
            || (c == b'&' && n == b'&')
            || (c == b'|' && n == b'|')
            || (c == b'=' && n == b'=')
            || (c == b'<' && n == b'=')
            || (c == b'>' && n == b'=')
        {
            return false;
        }
        let top_in_angle = depth == 1 && paren == 0 && brace == 0 && brack == 0;
        if top_in_angle && b.get(i..).is_some_and(|s| s.starts_with(b"extends")) {
            let prev_ok = i == 0 || !is_id_cont(b.get(i.saturating_sub(1)).copied().unwrap_or(0));
            let next_ok = !is_id_cont(b.get(i.saturating_add(7)).copied().unwrap_or(0));
            if prev_ok && next_ok {
                saw_extends = true;
            }
        }
        if top_in_angle && !saw_extends && (c == b':' || (c == b'?' && n != b'?' && n != b'.')) {
            return false;
        }
        match c {
            b'(' => paren = paren.saturating_add(1),
            b')' => { if paren == 0 { return false; } paren = paren.saturating_sub(1); }
            b'{' => brace = brace.saturating_add(1),
            b'}' => { if brace == 0 { return false; } brace = brace.saturating_sub(1); }
            b'[' => brack = brack.saturating_add(1),
            b']' => { if brack == 0 { return false; } brack = brack.saturating_sub(1); }
            b'<' => depth = depth.saturating_add(1),
            b'>' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return paren == 0
                        && brace == 0
                        && brack == 0
                        && matches!(next_non_ws(b, i.saturating_add(1)), Some(b'(' | b'{'));
                }
            }
            _ => {}
        }
        i = i.saturating_add(1);
    }
    false
}

pub(crate) fn try_skip_generics(b: &[u8], idx: usize, out: &mut String) -> Option<usize> {
    let mut depth: usize = 0;
    let mut i = idx;
    while i < b.len() {
        if let Some(after) = skip_comment_bytes(b, i, Some(out)) {
            i = after;
            continue;
        }
        let c = b.get(i).copied().unwrap_or(0);
        if matches!(c, b'"' | b'\'' | b'`') {
            i = skip_quoted_bytes(b, i, c, Some(out));
            continue;
        }
        if c == b'=' && b.get(i.saturating_add(1)).copied() == Some(b'>') {
            i = i.saturating_add(2);
            continue;
        }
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

#[derive(Clone, Copy)]
pub(crate) enum SkipMode {
    Interface,
    Declare,
    UntilSemiOrNl,
}

pub(crate) fn skip_ts_construct(
    b: &[u8],
    mut i: usize,
    mode: SkipMode,
    out: &mut String,
) -> usize {
    let mut depth: usize = 0;
    let mut started = false;
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == b'\n' {
            out.push('\n');
            if !matches!(mode, SkipMode::Interface) && depth == 0 {
                return i.saturating_add(1);
            }
        }
        let is_open = match mode {
            SkipMode::UntilSemiOrNl => matches!(c, b'{' | b'(' | b'[' | b'<'),
            SkipMode::Interface | SkipMode::Declare => c == b'{',
        };
        let is_close = match mode {
            SkipMode::UntilSemiOrNl => matches!(c, b'}' | b')' | b']' | b'>'),
            SkipMode::Interface | SkipMode::Declare => c == b'}',
        };
        if is_open {
            depth = depth.saturating_add(1);
            started = true;
        } else if is_close {
            depth = depth.saturating_sub(1);
            if depth == 0 && (matches!(mode, SkipMode::Declare) || (matches!(mode, SkipMode::Interface) && started)) {
                return i.saturating_add(1);
            }
        } else if c == b';' && !matches!(mode, SkipMode::Interface) && depth == 0 {
            return i.saturating_add(1);
        }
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
        if let Some(after) = skip_comment_bytes(b, i, Some(out)) {
            i = after;
            continue;
        }
        let c = b.get(i).copied().unwrap_or(0);
        if matches!(c, b'"' | b'\'' | b'`') {
            i = skip_quoted_bytes(b, i, c, Some(out));
            continue;
        }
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
