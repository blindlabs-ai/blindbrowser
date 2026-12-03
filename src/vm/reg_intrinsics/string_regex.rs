use crate::constants::vm_sentinels::REGEX_MAX_STEPS;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_intrinsics_std::{call_object_proto_method, is_object_proto_method};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;
use super::alloc_builtin_iter;
use super::unicode_norm::{norm_idx, normalize_unicode_str};

fn extract_regexp(vm: &RegVm, w: JsWord) -> Option<(String, String)> {
    let oid = w.as_obj_id()?;
    Some((vm.format_word(vm.get_obj_prop_by_name(oid, "source")?), vm.format_word(vm.get_obj_prop_by_name(oid, "flags")?)))
}

fn regex_collect(pat: &str, flg: &str, text: &str, all: bool) -> Vec<crate::reg_vm_ic::ReDetailedMatch> {
    let clen = text.chars().count();
    let (mut out, mut pos, mut guard) = (Vec::new(), 0usize, 0usize);
    while pos <= clen && guard < REGEX_MAX_STEPS {
        guard = guard.saturating_add(1);
        let Some((st, en, groups, gnames)) = crate::reg_vm_ic::regex_find_detailed(pat, flg, text, pos) else { break; };
        out.push((st, en, groups, gnames));
        if !all { break; }
        pos = if en == st { en.saturating_add(1) } else { en };
    }
    out
}

fn expand_rep_tpl(tpl: &str, full: &str, groups: &[Option<String>]) -> String {
    let (mut out, mut it) = (String::with_capacity(tpl.len()), tpl.chars().peekable());
    while let Some(c) = it.next() {
        if c != '$' { out.push(c); continue; }
        match it.peek().copied() {
            Some('$') => { let _ = it.next(); out.push('$'); }
            Some('&') => { let _ = it.next(); out.push_str(full); }
            Some(d) if d.is_ascii_digit() && d != '0' => {
                let _ = it.next();
                if let Some(Some(g)) = groups.get((d as usize).saturating_sub('1' as usize)) { out.push_str(g); }
            }
            _ => out.push('$'),
        }
    }
    out
}

fn call_string_replace(
    vm: &mut RegVm, s: &str, args: &[JsWord], replace_all: bool, mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let (search, rep_w) = (args.first().copied().unwrap_or(JsWord::UNDEFINED), args.get(1).copied().unwrap_or(JsWord::UNDEFINED));
    let rep_is_fn = rep_w.as_func_id().is_some() || rep_w.as_nat_id().is_some();
    if let Some((pat, flg)) = extract_regexp(vm, search) {
        if replace_all && !flg.contains('g') { return Err(JsTrap::TypeError("replaceAll requires global RegExp".to_string())); }
        let (chars, tpl) = (s.chars().collect::<Vec<_>>(), if rep_is_fn { String::new() } else { vm.format_word(rep_w) });
        let (mut out, mut last) = (String::new(), 0usize);
        for (st, en, gs, _) in regex_collect(&pat, &flg, s, replace_all || flg.contains('g')) {
            if let Some(seg) = chars.get(last..st) { out.extend(seg); }
            let full: String = chars.get(st..en).unwrap_or(&[]).iter().collect();
            if rep_is_fn {
                let mut ca = vec![vm.alloc_str(full)];
                ca.extend(gs.into_iter().map(|g| g.map_or(JsWord::UNDEFINED, |t| vm.alloc_str(t))));
                ca.extend([JsWord::from_int(st as i32), vm.alloc_str(s.to_string())]);
                let r = vm.call_word(rep_w, JsWord::UNDEFINED, &ca, doc.as_deref_mut())?;
                out.push_str(&vm.format_word(r));
            } else { out.push_str(&expand_rep_tpl(&tpl, &full, &gs)); }
            last = en;
        }
        if let Some(tail) = chars.get(last..) { out.extend(tail); }
        return Ok(vm.alloc_str(out));
    }
    let needle = vm.format_word(search);
    if !rep_is_fn {
        let rep = vm.format_word(rep_w);
        let out = if !replace_all { s.replacen(&needle, &rep, 1) }
            else if needle.is_empty() { format!("{rep}{}", s.chars().map(|c| format!("{c}{rep}")).collect::<String>()) }
            else { s.replace(&needle, &rep) };
        return Ok(vm.alloc_str(out));
    }
    let (mut out, mut rest, mut off) = (String::new(), s, 0usize);
    while let Some(idx) = if needle.is_empty() { Some(0) } else { rest.find(&needle) } {
        out.push_str(rest.get(..idx).unwrap_or(""));
        let (mw, sw) = (vm.alloc_str(needle.clone()), vm.alloc_str(s.to_string()));
        let r = vm.call_word(rep_w, JsWord::UNDEFINED, &[mw, JsWord::from_int(off.saturating_add(idx) as i32), sw], doc.as_deref_mut())?;
        out.push_str(&vm.format_word(r));
        if !replace_all { out.push_str(rest.get(idx.saturating_add(needle.len())..).unwrap_or("")); rest = ""; break; }
        let adv = if needle.is_empty() { let Some(ch) = rest.chars().next() else { rest = ""; break; }; out.push(ch); ch.len_utf8() } else { idx.saturating_add(needle.len()) };
        rest = rest.get(adv..).unwrap_or("");
        off = off.saturating_add(adv);
    }
    out.push_str(rest);
    Ok(vm.alloc_str(out))
}

pub(super) fn arr_from_index(vm: &RegVm, arg: Option<&JsWord>, len: usize) -> usize {
    if len == 0 {
        return 0;
    }
    let Some(&w) = arg else { return 0; };
    let n = vm.to_num(w);
    if n.is_nan() {
        return 0;
    }
    if n >= len as f64 {
        return len;
    }
    let i = n.trunc();
    if i < 0.0 {
        let off = (len as f64) + i;
        if off <= 0.0 { 0 } else { off as usize }
    } else {
        i as usize
    }
}

fn str_char_byte_idx(s: &str, char_pos: usize) -> usize {
    if char_pos == 0 {
        return 0;
    }
    s.char_indices().nth(char_pos).map_or(s.len(), |(b, _)| b)
}

fn str_pos_arg(
    vm: &RegVm,
    arg: Option<&JsWord>,
    undef_pos: usize,
    nan_pos: usize,
    char_len: usize,
) -> usize {
    let Some(&w) = arg else { return undef_pos; };
    if w == JsWord::UNDEFINED {
        return undef_pos;
    }
    let n = vm.to_num(w);
    if n.is_nan() {
        return nan_pos;
    }
    if n <= 0.0 {
        0
    } else if n >= char_len as f64 {
        char_len
    } else {
        n as usize
    }
}

fn locale_case_convert(vm: &RegVm, s: &str, args: &[JsWord], upper: bool) -> String {
    let raw_loc = match args.first().copied().filter(|&w| w != JsWord::UNDEFINED) {
        Some(w) if w.as_arr_id().is_some() => w
            .as_arr_id()
            .and_then(|aid| vm.arrays.get(aid as usize))
            .and_then(|arr| arr.first().copied())
            .map(|item| vm.format_word(item)),
        Some(w) => Some(vm.format_word(w)),
        None => None,
    };
    let is_turkic = raw_loc.as_deref().is_some_and(|loc| {
        let low = loc.to_ascii_lowercase();
        low == "tr" || low.starts_with("tr-") || low == "az" || low.starts_with("az-")
    });
    if is_turkic {
        let mut out = String::with_capacity(s.len());
        for ch in s.chars() {
            if upper {
                match ch {
                    'i' => out.push('\u{0130}'),
                    '\u{0131}' => out.push('I'),
                    _ => out.extend(ch.to_uppercase()),
                }
            } else {
                match ch {
                    'I' => out.push('\u{0131}'),
                    '\u{0130}' => out.push('i'),
                    _ => out.extend(ch.to_lowercase()),
                }
            }
        }
        return out;
    }
    if upper {
        s.to_uppercase()
    } else {
        s.to_lowercase()
    }
}

pub(super) fn call_string_method(
    vm: &mut RegVm, sid: u32, name: &str, args: &[JsWord], doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let s = vm.strings.get(sid as usize).cloned().unwrap_or_default();
    let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    let char_len = s.chars().count();
    match name {
        "trim" => Ok(vm.alloc_str(s.trim().to_string())),
        "toLowerCase" => Ok(vm.alloc_str(s.to_lowercase())),
        "toUpperCase" => Ok(vm.alloc_str(s.to_uppercase())),
        "toLocaleLowerCase" => {
            let out = locale_case_convert(vm, &s, args, false);
            Ok(vm.alloc_str(out))
        }
        "toLocaleUpperCase" => {
            let out = locale_case_convert(vm, &s, args, true);
            Ok(vm.alloc_str(out))
        }
        "includes" => {
            let pos = str_pos_arg(vm, args.get(1), 0, 0, char_len);
            let start_b = str_char_byte_idx(&s, pos);
            Ok(JsWord::from_bool(s[start_b..].contains(&a0)))
        }
        "startsWith" => {
            let pos = str_pos_arg(vm, args.get(1), 0, 0, char_len);
            let start_b = str_char_byte_idx(&s, pos);
            Ok(JsWord::from_bool(s[start_b..].starts_with(&a0)))
        }
        "endsWith" => {
            let end_pos = str_pos_arg(vm, args.get(1), char_len, 0, char_len);
            let end_b = str_char_byte_idx(&s, end_pos);
            Ok(JsWord::from_bool(s[..end_b].ends_with(&a0)))
        }
        "indexOf" => {
            let pos = str_pos_arg(vm, args.get(1), 0, 0, char_len);
            let start_b = str_char_byte_idx(&s, pos);
            let idx = s[start_b..]
                .find(&a0)
                .map_or(-1, |rel| s[..start_b + rel].chars().count() as i32);
            Ok(JsWord::from_int(idx))
        }
        "search" => {
            let (pat, flg) = match args.first().copied().filter(|&w| w != JsWord::UNDEFINED) {
                Some(w) => extract_regexp(vm, w).unwrap_or_else(|| (vm.format_word(w), String::new())),
                None => (String::new(), String::new()),
            };
            let idx = crate::reg_vm_ic::regex_find(&pat, &flg, &s, 0)
                .map_or(-1, |(st, _, _)| st as i32);
            Ok(JsWord::from_int(idx))
        }
        "replace" | "replaceAll" => call_string_replace(vm, &s, args, name == "replaceAll", doc),
        "match" | "matchAll" => {
            let is_all = name == "matchAll";
            let (pat, flg) = match args.first().and_then(|&w| extract_regexp(vm, w)) {
                Some((_, f)) if is_all && !f.contains('g') => return Err(JsTrap::TypeError("matchAll requires global RegExp".to_string())),
                Some(pf) => pf,
                None => (a0.clone(), if is_all { "g".to_string() } else { String::new() }),
            };
            let chars: Vec<char> = s.chars().collect();
            let ms = regex_collect(&pat, &flg, &s, is_all || flg.contains('g'));
            if is_all {
                let mut out = Vec::with_capacity(ms.len());
                for (st, en, gs, gnames) in ms {
                    out.push(vm.build_regex_match_array(&s, &chars, st, en, &gs, &gnames)?);
                }
                vm.alloc_arr(out)
            } else if flg.contains('g') {
                if ms.is_empty() { return Ok(JsWord::NULL); }
                let arr: Vec<JsWord> = ms.into_iter().map(|(st, en, _, _)| vm.alloc_str(chars.get(st..en).unwrap_or(&[]).iter().collect())).collect();
                vm.alloc_arr(arr)
            } else if let Some((st, en, gs, gnames)) = ms.into_iter().next() {
                vm.build_regex_match_array(&s, &chars, st, en, &gs, &gnames)
            } else { Ok(JsWord::NULL) }
        }
        "split" => {
            let limit = args
                .get(1)
                .copied()
                .filter(|&w| w != JsWord::UNDEFINED)
                .map(|w| vm.to_num(w).max(0.0) as usize);
            if limit == Some(0) {
                return vm.alloc_arr(Vec::new());
            }
            if let Some((pat, flg)) = args.first().and_then(|&w| extract_regexp(vm, w)) {
                let chars: Vec<char> = s.chars().collect();
                let ms = regex_collect(&pat, &flg, &s, true);
                if s.is_empty() {
                    let out = if ms.is_empty() { vec![vm.alloc_str(String::new())] } else { Vec::new() };
                    return vm.alloc_arr(out);
                }
                let mut out = Vec::new();
                let mut last = 0usize;
                for (st, en, gs, _) in ms {
                    if (st == en && (st == 0 || st == chars.len())) || st < last {
                        continue;
                    }
                    let seg: String = chars.get(last..st).unwrap_or(&[]).iter().collect();
                    out.push(vm.alloc_str(seg));
                    if limit.is_some_and(|l| out.len() >= l) { break; }
                    for g in gs {
                        out.push(g.map_or(JsWord::UNDEFINED, |t| vm.alloc_str(t)));
                        if limit.is_some_and(|l| out.len() >= l) { break; }
                    }
                    if limit.is_some_and(|l| out.len() >= l) { break; }
                    last = en;
                }
                if limit.is_none_or(|l| out.len() < l) {
                    let tail: String = chars.get(last..).unwrap_or(&[]).iter().collect();
                    out.push(vm.alloc_str(tail));
                }
                return vm.alloc_arr(out);
            }
            let parts: Vec<JsWord> = if args.first().is_none_or(|&w| w == JsWord::UNDEFINED) {
                vec![vm.alloc_str(s)]
            } else if a0.is_empty() {
                s.chars().map(|c| vm.alloc_str(c.to_string())).collect()
            } else {
                s.split(&a0).map(|p| vm.alloc_str(p.to_string())).collect()
            };
            let limited = match limit {
                Some(l) => parts.into_iter().take(l).collect(),
                None => parts,
            };
            vm.alloc_arr(limited)
        }
        "at" => {
            let chars: Vec<char> = s.chars().collect();
            let len = chars.len() as i32;
            let i = args.first().map_or(0, |&w| vm.to_num(w) as i32);
            let idx = if i < 0 { len.saturating_add(i) } else { i };
            if idx >= 0 && idx < len {
                Ok(chars.get(idx as usize).map_or(JsWord::UNDEFINED, |c| vm.alloc_str(c.to_string())))
            } else {
                Ok(JsWord::UNDEFINED)
            }
        }
        "slice" => {
            let chars: Vec<char> = s.chars().collect();
            let len = chars.len() as i32;
            let st = norm_idx(args.first().map_or(0, |&w| vm.to_num(w) as i32), len);
            let en = norm_idx(args.get(1).map_or(len, |&w| vm.to_num(w) as i32), len);
            let out: String = if st <= en { chars.get(st..en).unwrap_or(&[]).iter().collect() } else { String::new() };
            Ok(vm.alloc_str(out))
        }
        "charAt" => {
            let idx = args.first().map_or(0, |&w| vm.to_num(w) as usize);
            let out = s.chars().nth(idx).map_or_else(String::new, |c| c.to_string());
            Ok(vm.alloc_str(out))
        }
        "charCodeAt" | "codePointAt" => {
            let idx = args.first().map_or(0, |&w| vm.to_num(w) as usize);
            let code = s.chars().nth(idx).map(|c| c as u32 as i32);
            match (name, code) {
                ("charCodeAt", Some(v)) => Ok(JsWord::from_int(v)),
                ("charCodeAt", None) => Ok(JsWord::from_f64(f64::NAN)),
                (_, Some(v)) => Ok(JsWord::from_int(v)),
                (_, None) => Ok(JsWord::UNDEFINED),
            }
        }
        "substring" => {
            let chars: Vec<char> = s.chars().collect();
            let len = chars.len() as i32;
            let a = args.first().map_or(0, |&w| vm.to_num(w) as i32).max(0).min(len) as usize;
            let b = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map_or(len, |w| vm.to_num(w) as i32).max(0).min(len) as usize;
            let (st, en) = if a <= b { (a, b) } else { (b, a) };
            Ok(vm.alloc_str(chars.get(st..en).unwrap_or(&[]).iter().collect()))
        }
        "substr" => {
            let chars: Vec<char> = s.chars().collect();
            let len = chars.len() as i32;
            let st = norm_idx(args.first().map_or(0, |&w| vm.to_num(w) as i32), len);
            let cnt = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map_or(len, |w| vm.to_num(w) as i32).max(0) as usize;
            let en = st.saturating_add(cnt).min(chars.len());
            Ok(vm.alloc_str(chars.get(st..en).unwrap_or(&[]).iter().collect()))
        }
        "lastIndexOf" => {
            let pos = str_pos_arg(vm, args.get(1), char_len, char_len, char_len);
            if a0.is_empty() {
                return Ok(JsWord::from_int(pos as i32));
            }
            let end_chars = pos.saturating_add(a0.chars().count()).min(char_len);
            let end_b = str_char_byte_idx(&s, end_chars);
            let idx = s[..end_b]
                .rfind(&a0)
                .map_or(-1, |b| s[..b].chars().count() as i32);
            Ok(JsWord::from_int(idx))
        }
        "repeat" => {
            let n = args.first().map_or(0, |&w| vm.to_num(w).max(0.0).min(65536.0) as usize);
            Ok(vm.alloc_str(s.repeat(n)))
        }
        "padStart" | "padEnd" => {
            let target_len = args.first().map_or(0, |&w| vm.to_num(w).max(0.0).min(65536.0) as usize);
            let cur_len = s.chars().count();
            if cur_len >= target_len {
                return Ok(JsWord::from_str_id(sid));
            }
            let pad_str = args.get(1).copied().filter(|&w| w != JsWord::UNDEFINED).map_or_else(|| " ".to_string(), |w| vm.format_word(w));
            if pad_str.is_empty() {
                return Ok(JsWord::from_str_id(sid));
            }
            let need = target_len - cur_len;
            let pad_chars: Vec<char> = pad_str.chars().collect();
            let mut pad = String::with_capacity(need);
            for i in 0..need {
                if let Some(&c) = pad_chars.get(i % pad_chars.len()) {
                    pad.push(c);
                }
            }
            let out = if name == "padStart" { format!("{pad}{s}") } else { format!("{s}{pad}") };
            Ok(vm.alloc_str(out))
        }
        "trimStart" | "trimLeft" => Ok(vm.alloc_str(s.trim_start().to_string())),
        "trimEnd" | "trimRight" => Ok(vm.alloc_str(s.trim_end().to_string())),
        "normalize" => {
            let form = match args.first().copied() {
                None | Some(JsWord::UNDEFINED) => "NFC".to_string(),
                Some(w) => vm.format_word(w),
            };
            if !matches!(form.as_str(), "NFC" | "NFD" | "NFKC" | "NFKD") {
                let msg = vm.alloc_str(
                    "The normalization form should be one of NFC, NFD, NFKC, NFKD.".to_string(),
                );
                let err = vm.alloc_error_obj("RangeError", &[msg])?;
                vm.last_exc = err;
                return Err(JsTrap::RuntimeError(format!(
                    "RangeError: invalid normalization form {form}"
                )));
            }
            if s.is_ascii() {
                return Ok(JsWord::from_str_id(sid));
            }
            Ok(vm.alloc_str(normalize_unicode_str(&s, &form)))
        }
        "toString" | "valueOf" => Ok(JsWord::from_str_id(sid)),
        "Symbol(Symbol.iterator)" => {
            let chars: Vec<JsWord> = s.chars().map(|c| vm.alloc_str(c.to_string())).collect();
            alloc_builtin_iter(vm, chars)
        }
        "concat" => {
            let mut out = s;
            for &w in args {
                out.push_str(&vm.format_word(w));
            }
            Ok(vm.alloc_str(out))
        }
        "localeCompare" => {
            let other = args
                .first()
                .map(|&w| vm.format_word(w))
                .unwrap_or_else(|| "undefined".to_string());
            let ord = match s.cmp(&other) {
                std::cmp::Ordering::Less => -1,
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => 1,
            };
            Ok(JsWord::from_int(ord))
        }
        _ if is_object_proto_method(name) => {
            call_object_proto_method(vm, JsWord::from_str_id(sid), name, args, doc)
        }
        _ => Err(JsTrap::TypeError(format!("unknown String.{name}"))),
    }
}

