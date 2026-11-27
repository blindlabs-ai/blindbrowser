//! Zero-dependency out-of-the-box TypeScript type stripper preserving line numbers,
//! strings, template literals, and runtime semantics.

use crate::ts_strip_scan::{
    advance_past_word, copy_block_comment, copy_line_comment, copy_quoted, is_generic_pos,
    is_id_cont, is_id_start, is_param_list_open, is_stmt_boundary, next_non_ws,
    peek_word_after_ws, skip_declare, skip_type_expr, skip_type_or_iface, skip_until_brace,
    skip_until_semi_or_nl, try_skip_generics,
};

pub fn strip_typescript(src: &str) -> Result<String, String> {
    let b = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i: usize = 0;
    let mut paren_stack: Vec<bool> = Vec::new();
    let mut prev_word = String::new();
    let mut prev_punct: u8 = 0;
    let mut in_var_decl = false;
    let mut ternary_depth: usize = 0;

    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == b'/' && b.get(i.saturating_add(1)).copied() == Some(b'/') {
            i = copy_line_comment(b, i, &mut out);
            continue;
        }
        if c == b'/' && b.get(i.saturating_add(1)).copied() == Some(b'*') {
            i = copy_block_comment(b, i, &mut out)?;
            continue;
        }
        if matches!(c, b'"' | b'\'' | b'`') {
            i = copy_quoted(b, i, c, &mut out)?;
            prev_word.clear();
            prev_punct = c;
            continue;
        }
        if c.is_ascii_whitespace() {
            out.push(char::from(c));
            if c == b'\n' { in_var_decl = false; }
            i = i.saturating_add(1);
            continue;
        }
        if is_id_start(c) {
            let start = i;
            while i < b.len() && is_id_cont(b.get(i).copied().unwrap_or(0)) {
                i = i.saturating_add(1);
            }
            let word = src.get(start..i).unwrap_or("");
            if matches!(word, "interface" | "type") && is_stmt_boundary(&prev_word, prev_punct) {
                i = skip_type_or_iface(b, i, word == "interface", &mut out);
                prev_word.clear();
                prev_punct = b';';
                continue;
            }
            if word == "declare" && is_stmt_boundary(&prev_word, prev_punct) {
                i = skip_declare(b, i, &mut out);
                prev_word.clear();
                prev_punct = b';';
                continue;
            }
            if word == "import" && peek_word_after_ws(src, i) == Some("type") {
                i = skip_until_semi_or_nl(b, i, &mut out);
                prev_word.clear();
                prev_punct = b';';
                continue;
            }
            if matches!(word, "export" | "readonly" | "public" | "private" | "protected") && prev_punct != b'.' {
                if word == "export" && peek_word_after_ws(src, i) == Some("default") {
                    i = advance_past_word(b, i, &mut out);
                }
                continue;
            }
            if word == "implements" && prev_punct != b'.' {
                i = skip_until_brace(b, i, &mut out);
                continue;
            }
            let is_as = word == "as"
                && prev_punct != b'.'
                && (!prev_word.is_empty() || matches!(prev_punct, b')' | b']' | b'"' | b'\'' | b'`'));
            if is_as {
                i = skip_type_expr(b, i, &mut out, false);
                continue;
            }
            if matches!(word, "let" | "const" | "var") { in_var_decl = true; }
            out.push_str(word);
            prev_word.clear();
            prev_word.push_str(word);
            prev_punct = 0;
            continue;
        }
        if c == b'<' && is_generic_pos(b, i, &prev_word) {
            if let Some(after) = try_skip_generics(b, i, &mut out) {
                i = after;
                continue;
            }
        }
        if c == b'?' {
            let n1 = b.get(i.saturating_add(1)).copied();
            if n1 == Some(b'?') {
                out.push_str("??");
                prev_word.clear();
                prev_punct = b'?';
                i = i.saturating_add(2);
                continue;
            }
            if n1 == Some(b'.') {
                out.push_str("?.");
                prev_word.clear();
                prev_punct = b'.';
                i = i.saturating_add(2);
                continue;
            }
            let next = next_non_ws(b, i.saturating_add(1));
            if paren_stack.last().copied().unwrap_or(false) && matches!(next, Some(b':' | b',' | b')' | b'=')) {
                i = i.saturating_add(1);
                continue;
            }
            ternary_depth = ternary_depth.saturating_add(1);
            out.push('?');
            prev_word.clear();
            prev_punct = b'?';
            i = i.saturating_add(1);
            continue;
        }
        if c == b':' {
            let in_params = paren_stack.last().copied().unwrap_or(false);
            let is_ret_type = prev_punct == b')' && ternary_depth == 0;
            let is_var_type = in_var_decl && ternary_depth == 0 && prev_punct != b'{' && prev_punct != b',';
            if is_ret_type {
                i = skip_type_expr(b, i.saturating_add(1), &mut out, true);
                prev_word.clear();
                prev_punct = b')';
                continue;
            }
            if in_params || is_var_type {
                i = skip_type_expr(b, i.saturating_add(1), &mut out, false);
                prev_word.clear();
                continue;
            }
            if ternary_depth > 0 { ternary_depth = ternary_depth.saturating_sub(1); }
            out.push(':');
            prev_word.clear();
            prev_punct = b':';
            i = i.saturating_add(1);
            continue;
        }
        if c == b'(' { paren_stack.push(is_param_list_open(b, i, &prev_word)); }
        else if c == b')' { let _ = paren_stack.pop(); }
        else if matches!(c, b'=' | b';') { in_var_decl = false; }
        out.push(char::from(c));
        prev_word.clear();
        prev_punct = c;
        i = i.saturating_add(1);
    }
    Ok(out)
}
