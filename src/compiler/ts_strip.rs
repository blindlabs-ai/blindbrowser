//! Zero-dependency out-of-the-box TypeScript type stripper preserving line numbers,
//! UTF-8 sequences, regex literals, strings, nested template literals, and JS semantics.

use crate::ts_strip_scan::{
    advance_past_word, copy_block_comment, copy_line_comment, copy_quoted_str, is_brace_expr_start,
    is_ctrl_paren_kw, is_generic_pos, is_id_cont, is_id_start, is_member_modifier_pos,
    is_param_list_open, is_stmt_boundary, is_ts_type_decl_after, next_non_ws, peek_word_after_ws,
    prev_can_precede_regex, push_utf8_char, ret_type_ends_at_body, skip_ts_construct,
    skip_type_expr, skip_until_brace, try_copy_regex, try_skip_generics, SkipMode,
};

const MAX_TPL_DEPTH: usize = 64;

pub fn strip_typescript(src: &str) -> Result<String, String> {
    let mut out = String::with_capacity(src.len());
    let _ = strip_inner(src, 0, &mut out, false, 0)?;
    Ok(out)
}

fn copy_template(
    src: &str,
    start: usize,
    out: &mut String,
    tpl_depth: usize,
) -> Result<usize, String> {
    if tpl_depth > MAX_TPL_DEPTH {
        return Err("template literal nesting limit exceeded".to_string());
    }
    let b = src.as_bytes();
    out.push('`');
    let mut i = start.saturating_add(1);
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c == b'\\' {
            out.push('\\');
            i = i.saturating_add(1);
            if i < b.len() {
                i = push_utf8_char(src, i, out);
            }
            continue;
        }
        if c == b'`' {
            out.push('`');
            return Ok(i.saturating_add(1));
        }
        if c == b'$' && b.get(i.saturating_add(1)).copied() == Some(b'{') {
            out.push_str("${");
            i = strip_inner(src, i.saturating_add(2), out, true, tpl_depth.saturating_add(1))?;
            continue;
        }
        i = push_utf8_char(src, i, out);
    }
    Err("unterminated string or template literal".to_string())
}

fn strip_inner(
    src: &str,
    start: usize,
    out: &mut String,
    stop_rbrace: bool,
    tpl_depth: usize,
) -> Result<usize, String> {
    let b = src.as_bytes();
    let mut i = start;
    let mut paren_stack: Vec<(bool, usize, bool)> = Vec::new();
    let mut last_paren_was_params = false;
    let mut last_paren_ctrl = false;
    let mut brace_expr_stack: Vec<bool> = Vec::new();
    let mut last_brace_expr = false;
    let mut prev_word = String::new();
    let mut prev_word_after_dot = false;
    let mut prev_word_was_for = false;
    let mut prev_punct: u8 = 0;
    let mut prev_is_incdec = false;
    let mut saw_nl_since_tok = false;
    let mut in_var_decl = false;
    let mut var_brace_depth: usize = 0;
    let mut brace_depth: usize = 0;
    let mut ternary_stack: Vec<(usize, usize)> = Vec::new();
    let mut in_module_spec = false;

    if start == 0 && !stop_rbrace {
        if b.starts_with(b"\xef\xbb\xbf") {
            out.push('\u{feff}');
            i = 3;
        }
        if b.get(i..).is_some_and(|s| s.starts_with(b"#!")) {
            i = copy_line_comment(src, i, out);
        }
    }

    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c >= 0x80 {
            let ch = src.get(i..).and_then(|s| s.chars().next()).unwrap_or('\0');
            out.push(ch);
            i = i.saturating_add(ch.len_utf8().max(1));
            if !ch.is_whitespace() && ch != '\u{feff}' {
                prev_word.clear();
                prev_word_was_for = false;
                prev_punct = c;
                prev_is_incdec = false;
                saw_nl_since_tok = false;
            } else if matches!(ch, '\u{2028}' | '\u{2029}') {
                saw_nl_since_tok = true;
            }
            continue;
        }
        if c == b'/' && b.get(i.saturating_add(1)).copied() == Some(b'/') {
            i = copy_line_comment(src, i, out);
            saw_nl_since_tok = true;
            continue;
        }
        if c == b'/' && b.get(i.saturating_add(1)).copied() == Some(b'*') {
            let after = copy_block_comment(src, i, out)?;
            if src.get(i..after).is_some_and(|s| {
                s.contains(['\n', '\r', '\u{2028}', '\u{2029}'])
            }) {
                saw_nl_since_tok = true;
            }
            i = after;
            continue;
        }
        if c == b'/'
            && prev_can_precede_regex(
                &prev_word,
                prev_punct,
                prev_is_incdec,
                last_paren_ctrl,
                last_brace_expr,
            )
        {
            if let Some(after) = try_copy_regex(src, i, out) {
                i = after;
                prev_word.clear();
                prev_word_was_for = false;
                prev_punct = b'/';
                prev_is_incdec = false;
                saw_nl_since_tok = false;
                continue;
            }
        }
        if matches!(c, b'"' | b'\'') {
            i = copy_quoted_str(src, i, c, out)?;
            prev_word.clear();
            prev_word_was_for = false;
            prev_punct = c;
            prev_is_incdec = false;
            saw_nl_since_tok = false;
            continue;
        }
        if c == b'`' {
            i = copy_template(src, i, out, tpl_depth)?;
            prev_word.clear();
            prev_word_was_for = false;
            prev_punct = b'`';
            prev_is_incdec = false;
            saw_nl_since_tok = false;
            continue;
        }
        if c.is_ascii_whitespace() {
            out.push(char::from(c));
            if c == b'\n' || c == b'\r' {
                saw_nl_since_tok = true;
            }
            if c == b'\n' {
                if brace_depth == var_brace_depth { in_var_decl = false; }
                if in_module_spec
                    && brace_depth == 0
                    && matches!(prev_punct, b'"' | b'\'' | b'}')
                {
                    in_module_spec = false;
                }
            }
            i = i.saturating_add(1);
            continue;
        }
        if is_id_start(c) {
            let word_start = i;
            while i < b.len() && is_id_cont(b.get(i).copied().unwrap_or(0)) {
                i = i.saturating_add(1);
            }
            let word = src.get(word_start..i).unwrap_or("");
            if matches!(word, "interface" | "type")
                && is_stmt_boundary(&prev_word, prev_punct)
                && is_ts_type_decl_after(src, i, word == "interface")
            {
                let mode = if word == "interface" { SkipMode::Interface } else { SkipMode::UntilSemiOrNl };
                i = skip_ts_construct(b, i, mode, out);
                prev_word.clear();
                prev_word_was_for = false;
                prev_punct = b';';
                prev_is_incdec = false;
                continue;
            }
            if word == "declare"
                && is_stmt_boundary(&prev_word, prev_punct)
                && peek_word_after_ws(src, i).is_some()
            {
                i = skip_ts_construct(b, i, SkipMode::Declare, out);
                prev_word.clear();
                prev_word_was_for = false;
                prev_punct = b';';
                prev_is_incdec = false;
                continue;
            }
            if word == "import"
                && is_stmt_boundary(&prev_word, prev_punct)
                && peek_word_after_ws(src, i) == Some("type")
            {
                i = skip_ts_construct(b, i, SkipMode::UntilSemiOrNl, out);
                prev_word.clear();
                prev_word_was_for = false;
                prev_punct = b';';
                prev_is_incdec = false;
                continue;
            }
            if word == "import"
                && is_stmt_boundary(&prev_word, prev_punct)
                && !matches!(next_non_ws(b, i), Some(b'.' | b'('))
            {
                in_module_spec = true;
            }
            if word == "export"
                && is_stmt_boundary(&prev_word, prev_punct)
                && !matches!(
                    next_non_ws(b, i),
                    Some(b':' | b'(' | b',' | b'}' | b')' | b']' | b'=' | b'.' | b';')
                )
            {
                let next_w = peek_word_after_ws(src, i);
                let is_ts_export = match next_w {
                    Some("interface") => true,
                    Some("type") => {
                        let after_type = advance_past_word(b, i, &mut String::new());
                        matches!(next_non_ws(b, after_type), Some(b'{'))
                            || is_ts_type_decl_after(src, after_type, false)
                    }
                    _ => false,
                };
                if is_ts_export {
                    continue;
                }
                if matches!(next_non_ws(b, i), Some(b'{' | b'*')) {
                    in_module_spec = true;
                }
            }
            if matches!(word, "readonly" | "public" | "private" | "protected")
                && is_member_modifier_pos(b, i, &prev_word, prev_punct)
            {
                continue;
            }
            if word == "implements"
                && prev_punct != b'.'
                && peek_word_after_ws(src, i).is_some()
            {
                i = skip_until_brace(b, i, out);
                continue;
            }
            let lhs_ends_expr = if !prev_word.is_empty() {
                !matches!(
                    prev_word.as_str(),
                    "let" | "const" | "var" | "function" | "class" | "extends"
                        | "implements" | "return" | "typeof" | "void" | "delete"
                        | "new" | "throw" | "case" | "default" | "else" | "do"
                        | "in" | "of" | "instanceof" | "yield" | "await"
                        | "export" | "import" | "async" | "static"
                )
            } else {
                (prev_punct == b')' && !last_paren_ctrl)
                    || prev_punct.is_ascii_digit()
                    || matches!(prev_punct, b']' | b'"' | b'\'' | b'`')
            };
            let next_starts_type = match next_non_ws(b, i) {
                Some(nxt) => {
                    is_id_start(nxt)
                        || nxt >= 0x80
                        || matches!(nxt, b'{' | b'[' | b'<' | b'"' | b'\'' | b'`')
                        || nxt.is_ascii_digit()
                }
                None => false,
            };
            let is_as = word == "as"
                && !in_module_spec
                && !saw_nl_since_tok
                && prev_punct != b'.'
                && lhs_ends_expr
                && next_starts_type;
            if is_as {
                i = skip_type_expr(b, i, out, false);
                continue;
            }
            let next_after_kw = next_non_ws(b, i);
            let starts_var_decl = matches!(word, "let" | "const" | "var")
                && !matches!(prev_punct, b'.' | b'#')
                && !matches!(
                    prev_word.as_str(),
                    "var" | "let" | "const" | "function" | "class" | "return"
                        | "typeof" | "void" | "delete" | "new" | "throw" | "case"
                        | "in" | "of" | "instanceof" | "yield"
                )
                && matches!(
                    next_after_kw,
                    Some(nxt) if is_id_start(nxt) || nxt >= 0x80 || matches!(nxt, b'{' | b'[')
                );
            if starts_var_decl {
                in_var_decl = true;
                var_brace_depth = brace_depth;
            } else if matches!(word, "in" | "of") && brace_depth == var_brace_depth {
                in_var_decl = false;
            }
            out.push_str(word);
            prev_word_after_dot = prev_punct == b'.';
            prev_word_was_for = prev_word == "for";
            prev_word.clear();
            prev_word.push_str(word);
            prev_punct = 0;
            prev_is_incdec = false;
            saw_nl_since_tok = false;
            continue;
        }
        if c == b'<' && is_generic_pos(b, i, &prev_word) {
            if let Some(after) = try_skip_generics(b, i, out) {
                i = after;
                saw_nl_since_tok = false;
                continue;
            }
        }
        if c == b'?' {
            let n1 = b.get(i.saturating_add(1)).copied();
            if n1 == Some(b'?') {
                out.push_str("??");
                prev_word.clear();
                prev_word_was_for = false;
                prev_punct = b'?';
                prev_is_incdec = false;
                saw_nl_since_tok = false;
                i = i.saturating_add(2);
                continue;
            }
            if n1 == Some(b'.')
                && !b.get(i.saturating_add(2)).copied().is_some_and(|x| x.is_ascii_digit())
            {
                out.push_str("?.");
                prev_word.clear();
                prev_word_was_for = false;
                prev_punct = b'.';
                prev_is_incdec = false;
                saw_nl_since_tok = false;
                i = i.saturating_add(2);
                continue;
            }
            let next = next_non_ws(b, i.saturating_add(1));
            let in_params = paren_stack
                .last()
                .is_some_and(|&(is_p, bd, _)| is_p && brace_depth == bd);
            if in_params && matches!(next, Some(b':' | b',' | b')' | b'=')) {
                i = i.saturating_add(1);
                continue;
            }
            ternary_stack.push((brace_depth, paren_stack.len()));
            out.push('?');
            prev_word.clear();
            prev_word_was_for = false;
            prev_punct = b'?';
            prev_is_incdec = false;
            saw_nl_since_tok = false;
            i = i.saturating_add(1);
            continue;
        }
        if c == b':' {
            let in_params = paren_stack
                .last()
                .is_some_and(|&(is_p, bd, _)| is_p && brace_depth == bd);
            let in_ternary = ternary_stack.last().copied() == Some((brace_depth, paren_stack.len()));
            let is_ret_type = prev_punct == b')'
                && last_paren_was_params
                && !in_ternary
                && ret_type_ends_at_body(b, i);
            let is_var_type = in_var_decl
                && brace_depth == var_brace_depth
                && !in_ternary
                && matches!(prev_punct, 0 | b'}' | b']')
                && !matches!(
                    prev_word.as_str(),
                    "case" | "default" | "return" | "throw" | "yield" | "await"
                        | "let" | "const" | "var"
                );
            if is_ret_type {
                i = skip_type_expr(b, i.saturating_add(1), out, true);
                prev_word.clear();
                prev_word_was_for = false;
                prev_punct = b')';
                prev_is_incdec = false;
                saw_nl_since_tok = false;
                continue;
            }
            if (in_params && !in_ternary) || is_var_type {
                i = skip_type_expr(b, i.saturating_add(1), out, false);
                prev_word.clear();
                prev_word_was_for = false;
                prev_is_incdec = false;
                saw_nl_since_tok = false;
                continue;
            }
            if in_ternary {
                let _ = ternary_stack.pop();
            }
            out.push(':');
            prev_word.clear();
            prev_word_was_for = false;
            prev_punct = b':';
            prev_is_incdec = false;
            saw_nl_since_tok = false;
            i = i.saturating_add(1);
            continue;
        }
        if matches!(c, b'+' | b'-') && b.get(i.saturating_add(1)).copied() == Some(c) {
            out.push(char::from(c));
            out.push(char::from(c));
            prev_word.clear();
            prev_word_was_for = false;
            prev_punct = c;
            prev_is_incdec = true;
            saw_nl_since_tok = false;
            i = i.saturating_add(2);
            continue;
        }
        if c == b'{' {
            brace_expr_stack.push(is_brace_expr_start(&prev_word, prev_punct));
            brace_depth = brace_depth.saturating_add(1);
        } else if c == b'}' {
            if stop_rbrace && brace_depth == 0 {
                out.push('}');
                return Ok(i.saturating_add(1));
            }
            last_brace_expr = brace_expr_stack.pop().unwrap_or(false);
            brace_depth = brace_depth.saturating_sub(1);
            while ternary_stack.last().copied().is_some_and(|(bd, _)| bd > brace_depth) {
                let _ = ternary_stack.pop();
            }
            if brace_depth < var_brace_depth {
                in_var_decl = false;
            }
        } else if c == b'(' {
            let in_ternary = ternary_stack.last().copied() == Some((brace_depth, paren_stack.len()));
            let is_ctrl = prev_punct == 0 && is_ctrl_paren_kw(&prev_word, prev_word_was_for);
            let is_p = is_param_list_open(
                b, i, &prev_word, prev_punct, !prev_word.is_empty() && prev_word_after_dot, in_ternary,
            );
            paren_stack.push((is_p, brace_depth, is_ctrl));
        } else if c == b')' {
            let popped = paren_stack.pop().unwrap_or((false, 0, false));
            last_paren_was_params = popped.0;
            last_paren_ctrl = popped.2;
            while ternary_stack.last().copied().is_some_and(|(_, pd)| pd > paren_stack.len()) {
                let _ = ternary_stack.pop();
            }
            if brace_depth == var_brace_depth {
                in_var_decl = false;
            }
        } else if matches!(c, b'=' | b';') && brace_depth == var_brace_depth {
            in_var_decl = false;
        }
        if c == b';' && brace_depth == 0 {
            in_module_spec = false;
        }
        out.push(char::from(c));
        prev_word.clear();
        prev_word_was_for = false;
        prev_punct = c;
        prev_is_incdec = false;
        saw_nl_since_tok = false;
        i = i.saturating_add(1);
    }
    if stop_rbrace { return Err("unterminated template expression".to_string()); }
    Ok(i)
}

#[cfg(test)]
mod tests {
    use super::strip_typescript;
    use crate::reg_ast::parse_reg_program;

    #[test]
    fn strip_identity_on_pure_js_traps_and_strips_ts_counterfactual() {
        let pure_js = [
            "#!/usr/bin/env node\nconst a = x ? ({end:e.end,start:t}) : ({end:0});",
            "for(var k in o){switch(k){case \"boolean\":return{sidecarChildren:o};}}",
            "N.innerWidth<=c,V=()=>{if(f instanceof TypeError&&d<c)return new Promise((g,h)=>{});}",
            "switch(x){case String(0x1):return a?.toString()?false?.8:.25:.998;}",
            "class C{#private=1;#readonly=2;m(){return this.#private+this.#readonly;}}",
            "(N=>{\"use strict\";var a=N?.x??0;return a?N.b:N.c;})",
            ";/*FB_PKG_DELIM*/__d(\"Foo\",[],(function(a,b,c,d,e,f){\"use strict\";e.exports=1;}),null);",
            "!function(e){var t=e&&e.__esModule?()=>e.default:()=>e;return t;}(this);",
            "var d,e;a.ga(\"slrre\",{rej:b,let:(e=this.Ub)==null?void 0:e.endTimeMs});",
            "const o={const:(a)==null,var:(b)==null,let:(c=1)==null};",
        ];
        for js in pure_js {
            let out = strip_typescript(js).expect("strip pure js");
            assert_eq!(out, js, "pure JS must remain byte-identical");
            assert!(parse_reg_program(&out).is_ok(), "pure JS must parse cleanly: {js}");
        }
        let ts = "function f<T extends () => void>(a: number, b?: string): Promise<number> { const n: number = a; return n; }";
        let out = strip_typescript(ts).expect("strip ts");
        assert_ne!(out, ts, "counterfactual: real TS annotations must be stripped");
        assert!(!out.contains(": number") && !out.contains("Promise<number>"));
        assert!(parse_reg_program(&out).is_ok(), "stripped TS must parse: {out}");
    }
}
