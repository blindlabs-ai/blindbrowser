use crate::constants::vm_sentinels::REGEX_MAX_STEPS;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_intrinsics_std::{call_object_proto_method, is_object_proto_method};
use crate::reg_vm::RegVm;
use crate::reg_vm_ic::string_utf16::{
    js_is_well_formed, js_str_utf16_len, js_to_well_formed,
    js_utf16_byte_offset_to_utf16_idx_hint, js_utf16_char_at_hint, js_utf16_char_code_at_hint,
    js_utf16_char_pos_to_utf16_idx, js_utf16_code_point_at_hint,
    js_utf16_idx_to_byte_offset_hint, js_utf16_pad, js_utf16_slice_units_hint,
};
use crate::zero_js_ast::JsTrap;
use super::alloc_builtin_iter;
use super::unicode_norm::{norm_idx, normalize_unicode_str};

fn extract_regexp(vm: &RegVm, w: JsWord) -> Option<(String, String)> {
    let oid = w.as_obj_id()?;
    Some((
        vm.format_word(vm.get_obj_prop_by_name(oid, "source")?),
        vm.format_word(vm.get_obj_prop_by_name(oid, "flags")?),
    ))
}

fn regex_collect(
    pat: &str,
    flg: &str,
    text: &str,
    all: bool,
) -> Vec<crate::reg_vm_ic::ReSpanMatch> {
    let clen = text.chars().count();
    let (mut out, mut pos, mut guard) = (Vec::new(), 0usize, 0usize);
    while pos <= clen && guard < REGEX_MAX_STEPS {
        guard = guard.saturating_add(1);
        let Some((st, en, groups, spans, gnames)) =
            crate::reg_vm_ic::regex_find_with_spans(pat, flg, text, pos)
        else {
            break;
        };
        out.push((st, en, groups, spans, gnames));
        if !all {
            break;
        }
        pos = if en == st { en.saturating_add(1) } else { en };
    }
    out
}

fn get_substitution(
    vm: &mut RegVm,
    full: &str,
    chars: &[char],
    pos: usize,
    groups: &[Option<String>],
    named_captures: Option<JsWord>,
    tpl: &str,
    mut doc: Option<&mut Document>,
) -> Result<String, JsTrap> {
    let tpl_chars: Vec<char> = tpl.chars().collect();
    let (mut out, mut i) = (String::with_capacity(tpl.len()), 0usize);
    while i < tpl_chars.len() {
        let c = tpl_chars[i];
        if c != '$' || i + 1 >= tpl_chars.len() {
            out.push(c);
            i += 1;
            continue;
        }
        let nxt = tpl_chars[i + 1];
        match nxt {
            '$' => {
                out.push('$');
                i += 2;
            }
            '&' => {
                out.push_str(full);
                i += 2;
            }
            '`' => {
                out.extend(chars.get(..pos).unwrap_or(&[]));
                i += 2;
            }
            '\'' => {
                let end = pos.saturating_add(full.chars().count()).min(chars.len());
                out.extend(chars.get(end..).unwrap_or(&[]));
                i += 2;
            }
            '<' if named_captures.is_some() => {
                if let Some(rel_end) = tpl_chars[i + 2..].iter().position(|&ch| ch == '>') {
                    let name: String = tpl_chars[i + 2..i + 2 + rel_end].iter().collect();
                    if let Some(nc_w) = named_captures {
                        let val = vm.get_prop_by_name_val(nc_w, &name, doc.as_deref_mut())?;
                        if val != JsWord::UNDEFINED {
                            out.push_str(&vm.to_string_word(val, doc.as_deref_mut())?);
                        }
                    }
                    i += 3 + rel_end;
                } else {
                    out.push_str("$<");
                    i += 2;
                }
            }
            d if d.is_ascii_digit() => {
                let d1 = (d as usize).saturating_sub('0' as usize);
                let d2_opt = tpl_chars
                    .get(i + 2)
                    .copied()
                    .filter(|ch| ch.is_ascii_digit())
                    .map(|ch| (ch as usize).saturating_sub('0' as usize));
                if let Some(d2) = d2_opt {
                    let nn = d1 * 10 + d2;
                    if nn >= 1 && nn <= groups.len() {
                        if let Some(Some(g)) = groups.get(nn - 1) {
                            out.push_str(g);
                        }
                        i += 3;
                        continue;
                    }
                }
                if d1 >= 1 && d1 <= groups.len() {
                    if let Some(Some(g)) = groups.get(d1 - 1) {
                        out.push_str(g);
                    }
                    i += 2;
                } else {
                    out.push('$');
                    out.push(d);
                    i += 2;
                }
            }
            _ => {
                out.push('$');
                i += 1;
            }
        }
    }
    Ok(out)
}

fn is_js_whitespace(c: char) -> bool {
    matches!(
        c,
        '\u{0009}'
            | '\u{000A}'
            | '\u{000B}'
            | '\u{000C}'
            | '\u{000D}'
            | '\u{0020}'
            | '\u{00A0}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200A}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202F}'
            | '\u{205F}'
            | '\u{3000}'
            | '\u{FEFF}'
    )
}

fn resolve_species_ctor(
    vm: &mut RegVm,
    rx: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let def_ctor = vm
        .find_nat_ctor_word("RegExp", |f| matches!(f, crate::reg_vm::NativeFn::RegExpCtor))
        .ok_or_else(|| JsTrap::TypeError("RegExp constructor missing".to_string()))?;
    let ctor_w = vm.get_prop_by_name_val(rx, "constructor", doc.as_deref_mut())?;
    if ctor_w == JsWord::UNDEFINED {
        return Ok(def_ctor);
    }
    if !RegVm::is_non_prim(ctor_w) {
        return Err(JsTrap::TypeError("RegExp constructor is not an object".to_string()));
    }
    let sp_w = vm.get_symbol_static_prop("species")?.unwrap_or(JsWord::UNDEFINED);
    let sp_key = vm.format_word(sp_w);
    let species = vm.get_prop_by_name_val(ctor_w, &sp_key, doc)?;
    if species.is_nullish() {
        return Ok(def_ctor);
    }
    Ok(species)
}

fn advance_re_last_index(
    vm: &mut RegVm,
    rx: JsWord,
    cur_idx: usize,
    mut doc: Option<&mut Document>,
) -> Result<(), JsTrap> {
    let next = JsWord::from_int(cur_idx.saturating_add(1) as i32);
    vm.set_obj_prop_name_doc(rx, "lastIndex", next, doc.as_deref_mut())?;
    Ok(())
}

fn regexp_symbol_match(
    vm: &mut RegVm,
    rx: JsWord,
    s_w: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let gw = vm.get_prop_by_name_val(rx, "global", doc.as_deref_mut())?;
    let global = vm.is_truthy(gw);
    if !global {
        return vm.regexp_exec_step(rx, s_w, doc);
    }
    vm.set_obj_prop_name_doc(rx, "lastIndex", JsWord::from_int(0), doc.as_deref_mut())?;
    let mut matches = Vec::new();
    for _ in 0..REGEX_MAX_STEPS {
        let res = vm.regexp_exec_step(rx, s_w, doc.as_deref_mut())?;
        if res == JsWord::NULL {
            break;
        }
        let m0_w = vm.get_prop_by_name_val(res, "0", doc.as_deref_mut())?;
        let m0 = vm.to_string_word(m0_w, doc.as_deref_mut())?;
        let empty = m0.is_empty();
        matches.push(vm.alloc_str(m0));
        if empty {
            let li = vm.get_prop_by_name_val(rx, "lastIndex", doc.as_deref_mut())?;
            let idx = vm.to_num(li).max(0.0) as usize;
            advance_re_last_index(vm, rx, idx, doc.as_deref_mut())?;
        }
    }
    if matches.is_empty() {
        Ok(JsWord::NULL)
    } else {
        vm.alloc_arr(matches)
    }
}

fn regexp_symbol_search(
    vm: &mut RegVm,
    rx: JsWord,
    s_w: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let prev_li = vm.get_prop_by_name_val(rx, "lastIndex", doc.as_deref_mut())?;
    if prev_li != JsWord::from_int(0) {
        vm.set_obj_prop_name_doc(rx, "lastIndex", JsWord::from_int(0), doc.as_deref_mut())?;
    }
    let res = vm.regexp_exec_step(rx, s_w, doc.as_deref_mut())?;
    let cur_li = vm.get_prop_by_name_val(rx, "lastIndex", doc.as_deref_mut())?;
    if cur_li != prev_li {
        vm.set_obj_prop_name_doc(rx, "lastIndex", prev_li, doc.as_deref_mut())?;
    }
    if res == JsWord::NULL {
        return Ok(JsWord::from_int(-1));
    }
    let idx_w = vm.get_prop_by_name_val(res, "index", doc)?;
    Ok(JsWord::from_num(vm.to_num(idx_w)))
}

fn regexp_symbol_replace(
    vm: &mut RegVm,
    rx: JsWord,
    s_str: &str,
    s_w: JsWord,
    rep_w: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let rep_is_fn = vm.is_callable_word(rep_w);
    let rep_tpl = if rep_is_fn {
        String::new()
    } else {
        vm.to_string_word(rep_w, doc.as_deref_mut())?
    };
    let gw = vm.get_prop_by_name_val(rx, "global", doc.as_deref_mut())?;
    let global = vm.is_truthy(gw);
    if global {
        vm.set_obj_prop_name_doc(rx, "lastIndex", JsWord::from_int(0), doc.as_deref_mut())?;
    }
    let mut results = Vec::new();
    for _ in 0..REGEX_MAX_STEPS {
        let res = vm.regexp_exec_step(rx, s_w, doc.as_deref_mut())?;
        if res == JsWord::NULL {
            break;
        }
        results.push(res);
        if !global {
            break;
        }
        let m0_w = vm.get_prop_by_name_val(res, "0", doc.as_deref_mut())?;
        let m0 = vm.to_string_word(m0_w, doc.as_deref_mut())?;
        if m0.is_empty() {
            let li = vm.get_prop_by_name_val(rx, "lastIndex", doc.as_deref_mut())?;
            let idx = vm.to_num(li).max(0.0) as usize;
            advance_re_last_index(vm, rx, idx, doc.as_deref_mut())?;
        }
    }
    let chars: Vec<char> = s_str.chars().collect();
    let mut out = String::new();
    let mut next_src_pos = 0usize;
    for res in results {
        let m0_w = vm.get_prop_by_name_val(res, "0", doc.as_deref_mut())?;
        let matched = vm.to_string_word(m0_w, doc.as_deref_mut())?;
        let idx_w = vm.get_prop_by_name_val(res, "index", doc.as_deref_mut())?;
        let pos = (vm.to_num(idx_w).max(0.0) as usize).min(chars.len());
        let len_w = vm.get_prop_by_name_val(res, "length", doc.as_deref_mut())?;
        let len = (vm.to_num(len_w).max(0.0) as usize).min(1024);
        let mut captures = Vec::with_capacity(len.saturating_sub(1));
        for ci in 1..len {
            let cw = vm.get_prop_by_name_val(res, &ci.to_string(), doc.as_deref_mut())?;
            if cw == JsWord::UNDEFINED {
                captures.push(None);
            } else {
                captures.push(Some(vm.to_string_word(cw, doc.as_deref_mut())?));
            }
        }
        let grp_w = vm.get_prop_by_name_val(res, "groups", doc.as_deref_mut())?;
        let named = (grp_w != JsWord::UNDEFINED).then_some(grp_w);
        let replacement = if rep_is_fn {
            let mut ca = vec![vm.alloc_str(matched.clone())];
            for c in &captures {
                ca.push(c.as_ref().map_or(JsWord::UNDEFINED, |t| vm.alloc_str(t.clone())));
            }
            ca.push(JsWord::from_int(pos as i32));
            ca.push(s_w);
            if let Some(nw) = named {
                ca.push(nw);
            }
            let r = vm.call_word(rep_w, JsWord::UNDEFINED, &ca, doc.as_deref_mut())?;
            vm.to_string_word(r, doc.as_deref_mut())?
        } else {
            get_substitution(
                vm,
                &matched,
                &chars,
                pos,
                &captures,
                named,
                &rep_tpl,
                doc.as_deref_mut(),
            )?
        };
        if pos >= next_src_pos {
            out.extend(chars.get(next_src_pos..pos).unwrap_or(&[]));
            out.push_str(&replacement);
            next_src_pos = pos.saturating_add(matched.chars().count()).min(chars.len());
        }
    }
    out.extend(chars.get(next_src_pos..).unwrap_or(&[]));
    Ok(vm.alloc_str(out))
}

fn regexp_symbol_split(
    vm: &mut RegVm,
    rx: JsWord,
    s_str: &str,
    s_w: JsWord,
    limit_w: JsWord,
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let species = resolve_species_ctor(vm, rx, doc.as_deref_mut())?;
    let flg_w = vm.get_prop_by_name_val(rx, "flags", doc.as_deref_mut())?;
    let flags = if flg_w == JsWord::UNDEFINED {
        String::new()
    } else {
        vm.to_string_word(flg_w, doc.as_deref_mut())?
    };
    let new_flags = if flags.contains('y') { flags } else { format!("{flags}y") };
    let new_flags_w = vm.alloc_str(new_flags);
    let splitter = vm.new_call_with_target(
        species,
        &[rx, new_flags_w],
        species,
        doc.as_deref_mut(),
    )?;
    let lim = if limit_w == JsWord::UNDEFINED {
        u32::MAX as usize
    } else {
        vm.to_num(limit_w).max(0.0).min(u32::MAX as f64) as usize
    };
    if lim == 0 {
        return vm.alloc_arr(Vec::new());
    }
    let chars: Vec<char> = s_str.chars().collect();
    if chars.is_empty() {
        let z = vm.regexp_exec_step(splitter, s_w, doc)?;
        let out = if z == JsWord::NULL { vec![s_w] } else { Vec::new() };
        return vm.alloc_arr(out);
    }
    let mut out = Vec::new();
    let (mut p, mut q, mut guard) = (0usize, 0usize, 0usize);
    while q < chars.len() && guard < REGEX_MAX_STEPS {
        guard = guard.saturating_add(1);
        vm.set_obj_prop_name_doc(
            splitter,
            "lastIndex",
            JsWord::from_int(q as i32),
            doc.as_deref_mut(),
        )?;
        let z = vm.regexp_exec_step(splitter, s_w, doc.as_deref_mut())?;
        if z == JsWord::NULL {
            q = q.saturating_add(1);
            continue;
        }
        let li_w = vm.get_prop_by_name_val(splitter, "lastIndex", doc.as_deref_mut())?;
        let e = (vm.to_num(li_w).max(0.0) as usize).min(chars.len());
        if e == p {
            q = q.saturating_add(1);
            continue;
        }
        let seg: String = chars.get(p..q).unwrap_or(&[]).iter().collect();
        out.push(vm.alloc_str(seg));
        if out.len() == lim {
            return vm.alloc_arr(out);
        }
        p = e;
        let len_w = vm.get_prop_by_name_val(z, "length", doc.as_deref_mut())?;
        let len = (vm.to_num(len_w).max(0.0) as usize).min(1024);
        for ci in 1..len {
            let cw = vm.get_prop_by_name_val(z, &ci.to_string(), doc.as_deref_mut())?;
            out.push(cw);
            if out.len() == lim {
                return vm.alloc_arr(out);
            }
        }
        q = p;
    }
    let tail: String = chars.get(p..).unwrap_or(&[]).iter().collect();
    out.push(vm.alloc_str(tail));
    vm.alloc_arr(out)
}

pub(crate) fn call_regexp_symbol_method(
    vm: &mut RegVm,
    method: &str,
    this_val: JsWord,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if !RegVm::is_non_prim(this_val) {
        return Err(JsTrap::TypeError(format!(
            "RegExp.prototype.{method} requires an object"
        )));
    }
    let s_arg = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    let s_str = vm.to_string_word(s_arg, doc.as_deref_mut())?;
    let s_w = vm.alloc_str(s_str.clone());
    match method {
        "Symbol(Symbol.match)" => regexp_symbol_match(vm, this_val, s_w, doc),
        "Symbol(Symbol.matchAll)" => {
            let out = vm.exec_regexp_match_all_iter(this_val, &s_str, doc)?;
            alloc_builtin_iter(vm, out)
        }
        "Symbol(Symbol.search)" => regexp_symbol_search(vm, this_val, s_w, doc),
        "Symbol(Symbol.replace)" => {
            let rep_w = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            regexp_symbol_replace(vm, this_val, &s_str, s_w, rep_w, doc)
        }
        "Symbol(Symbol.split)" => {
            let lim_w = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            regexp_symbol_split(vm, this_val, &s_str, s_w, lim_w, doc)
        }
        _ => Err(JsTrap::TypeError(format!("unknown RegExp method {method}"))),
    }
}

fn try_dispatch_string_symbol(
    vm: &mut RegVm,
    sid: u32,
    sym_name: &str,
    args: &[JsWord],
    with_second_arg: bool,
    mut doc: Option<&mut Document>,
) -> Result<Option<JsWord>, JsTrap> {
    let Some(arg0) = args.first().copied().filter(|w| !w.is_nullish()) else {
        return Ok(None);
    };
    let Some(sym_w) = vm.get_symbol_static_prop(sym_name)? else {
        return Ok(None);
    };
    let sym_key = vm.format_word(sym_w);
    let method = vm.get_prop_by_name_val(arg0, &sym_key, doc.as_deref_mut())?;
    if method.is_nullish() {
        return Ok(None);
    }
    if sym_name == "matchAll" {
        if let Some(nid) = method.as_nat_id() {
            if matches!(
                vm.native_fns.get(nid as usize),
                Some(crate::reg_vm::NativeFn::ProtoTearOff {
                    kind: crate::reg_vm::BuiltInProtoKind::RegExp,
                    method: "Symbol(Symbol.matchAll)",
                })
            ) {
                return Ok(None);
            }
        }
    }
    if !vm.is_callable_word(method) {
        return Err(JsTrap::TypeError(format!("Symbol.{sym_name} is not callable")));
    }
    let s_w = JsWord::from_str_id(sid);
    let res = if with_second_arg {
        let a1 = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
        vm.call_word(method, arg0, &[s_w, a1], doc)?
    } else {
        vm.call_word(method, arg0, &[s_w], doc)?
    };
    Ok(Some(res))
}

fn call_string_replace(
    vm: &mut RegVm, s: &str, args: &[JsWord], replace_all: bool, mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let (search, rep_w) = (args.first().copied().unwrap_or(JsWord::UNDEFINED), args.get(1).copied().unwrap_or(JsWord::UNDEFINED));
    let rep_is_fn = vm.is_callable_word(rep_w);
    if let Some((pat, flg)) = extract_regexp(vm, search) {
        if replace_all && !flg.contains('g') { return Err(JsTrap::TypeError("replaceAll requires global RegExp".to_string())); }
        let (chars, tpl) = (s.chars().collect::<Vec<_>>(), if rep_is_fn { String::new() } else { vm.format_word(rep_w) });
        let (mut out, mut last) = (String::new(), 0usize);
        let ms = regex_collect(&pat, &flg, s, replace_all || flg.contains('g'));
        for (st, en, gs, _, gnames) in ms {
            if let Some(seg) = chars.get(last..st) { out.extend(seg); }
            let full: String = chars.get(st..en).unwrap_or(&[]).iter().collect();
            if rep_is_fn {
                let mut ca = vec![vm.alloc_str(full)];
                ca.extend(gs.into_iter().map(|g| g.map_or(JsWord::UNDEFINED, |t| vm.alloc_str(t))));
                ca.extend([JsWord::from_int(st as i32), vm.alloc_str(s.to_string())]);
                let r = vm.call_word(rep_w, JsWord::UNDEFINED, &ca, doc.as_deref_mut())?;
                out.push_str(&vm.format_word(r));
            } else {
                let named_w = if gnames.is_empty() {
                    None
                } else {
                    let gobj = vm.alloc_null_proto_obj()?;
                    for (gn, gi) in &gnames {
                        let gv = gs
                            .get(*gi)
                            .and_then(|o| o.as_ref())
                            .map_or(JsWord::UNDEFINED, |v| vm.alloc_str(v.clone()));
                        vm.set_obj_prop_name(gobj, gn, gv)?;
                    }
                    Some(gobj)
                };
                let sub = get_substitution(
                    vm,
                    &full,
                    &chars,
                    st,
                    &gs,
                    named_w,
                    &tpl,
                    doc.as_deref_mut(),
                )?;
                out.push_str(&sub);
            }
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

fn try_call_string_fast(
    vm: &mut RegVm,
    sid: u32,
    name: &str,
    args: &[JsWord],
    char_len: usize,
    is_ascii: bool,
) -> Option<JsWord> {
    let len = char_len as i32;
    let res = match name {
        "charCodeAt" => {
            let idx = args.first().map_or(0, |&w| vm.to_num(w) as usize);
            let s = vm.strings.get(sid as usize).map_or("", String::as_str);
            js_utf16_char_code_at_hint(s, is_ascii, idx)
                .map_or_else(|| JsWord::from_f64(f64::NAN), |v| JsWord::from_int(i32::from(v)))
        }
        "codePointAt" => {
            let idx = args.first().map_or(0, |&w| vm.to_num(w) as usize);
            let s = vm.strings.get(sid as usize).map_or("", String::as_str);
            js_utf16_code_point_at_hint(s, is_ascii, idx)
                .map_or(JsWord::UNDEFINED, |v| JsWord::from_int(v as i32))
        }
        "charAt" => {
            let idx = args.first().map_or(0, |&w| vm.to_num(w) as usize);
            let out = vm
                .strings
                .get(sid as usize)
                .and_then(|s| js_utf16_char_at_hint(s, is_ascii, idx))
                .map_or_else(String::new, |c| c.to_string());
            vm.alloc_str(out)
        }
        "at" => {
            let i = args.first().map_or(0, |&w| vm.to_num(w) as i32);
            let idx = if i < 0 { len.saturating_add(i) } else { i };
            if idx < 0 || idx >= len {
                return Some(JsWord::UNDEFINED);
            }
            let ch = vm
                .strings
                .get(sid as usize)
                .and_then(|s| js_utf16_char_at_hint(s, is_ascii, idx as usize));
            ch.map_or(JsWord::UNDEFINED, |c| vm.alloc_str(c.to_string()))
        }
        "slice" | "substring" | "substr" => {
            let (st, en) = match name {
                "slice" => {
                    let st = norm_idx(args.first().map_or(0, |&w| vm.to_num(w) as i32), len);
                    let en = norm_idx(args.get(1).map_or(len, |&w| vm.to_num(w) as i32), len);
                    (st, en)
                }
                "substring" => {
                    let a = args.first().map_or(0, |&w| vm.to_num(w) as i32).max(0).min(len) as usize;
                    let b = args
                        .get(1)
                        .copied()
                        .filter(|&w| w != JsWord::UNDEFINED)
                        .map_or(len, |w| vm.to_num(w) as i32)
                        .max(0)
                        .min(len) as usize;
                    if a <= b { (a, b) } else { (b, a) }
                }
                _ => {
                    let st = norm_idx(args.first().map_or(0, |&w| vm.to_num(w) as i32), len);
                    let cnt = args
                        .get(1)
                        .copied()
                        .filter(|&w| w != JsWord::UNDEFINED)
                        .map_or(len, |w| vm.to_num(w) as i32)
                        .max(0) as usize;
                    (st, st.saturating_add(cnt).min(char_len))
                }
            };
            let s = vm.strings.get(sid as usize).map_or("", String::as_str);
            let out = js_utf16_slice_units_hint(s, is_ascii, st, en);
            vm.alloc_str(out)
        }
        "includes" | "startsWith" | "endsWith" | "indexOf" | "lastIndexOf" => {
            if matches!(name, "includes" | "startsWith" | "endsWith")
                && args.first().is_some_and(|&w| RegVm::is_non_prim(w))
            {
                return None;
            }
            let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            let def = if matches!(name, "endsWith" | "lastIndexOf") { char_len } else { 0 };
            let nan_d = if name == "lastIndexOf" { char_len } else { 0 };
            let pos = str_pos_arg(vm, args.get(1), def, nan_d, char_len);
            let s = vm.strings.get(sid as usize).map_or("", String::as_str);
            match name {
                "includes" => {
                    let b = js_utf16_idx_to_byte_offset_hint(s, is_ascii, pos);
                    JsWord::from_bool(s[b..].contains(&a0))
                }
                "startsWith" => {
                    let b = js_utf16_idx_to_byte_offset_hint(s, is_ascii, pos);
                    JsWord::from_bool(s[b..].starts_with(&a0))
                }
                "endsWith" => {
                    let b = js_utf16_idx_to_byte_offset_hint(s, is_ascii, pos);
                    JsWord::from_bool(s[..b].ends_with(&a0))
                }
                "indexOf" => {
                    let b = js_utf16_idx_to_byte_offset_hint(s, is_ascii, pos);
                    let idx = s[b..].find(&a0).map_or(-1, |rel| {
                        js_utf16_byte_offset_to_utf16_idx_hint(s, is_ascii, b + rel) as i32
                    });
                    JsWord::from_int(idx)
                }
                _ => {
                    if a0.is_empty() {
                        return Some(JsWord::from_int(pos as i32));
                    }
                    let end_units = pos.saturating_add(js_str_utf16_len(&a0)).min(char_len);
                    let end_b = js_utf16_idx_to_byte_offset_hint(s, is_ascii, end_units);
                    let idx = s[..end_b].rfind(&a0).map_or(-1, |b| {
                        js_utf16_byte_offset_to_utf16_idx_hint(s, is_ascii, b) as i32
                    });
                    JsWord::from_int(idx)
                }
            }
        }
        _ => return None,
    };
    Some(res)
}

pub(super) fn call_string_method(
    vm: &mut RegVm, sid: u32, name: &str, args: &[JsWord], mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let (char_len, is_ascii) = vm.str_utf16_meta(sid);
    if let Some(fast) = try_call_string_fast(vm, sid, name, args, char_len, is_ascii) {
        return Ok(fast);
    }
    let s = vm.strings.get(sid as usize).cloned().unwrap_or_default();
    let a0 = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    match name {
        "trim" => Ok(vm.alloc_str(s.trim_matches(is_js_whitespace).to_string())),
        "includes" | "startsWith" | "endsWith" => {
            let search = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            if vm.is_regexp_val(search, doc.as_deref_mut())? {
                return vm.throw_catchable_type_error(&format!(
                    "First argument to String.prototype.{name} must not be a regular expression"
                ));
            }
            let needle = if search == JsWord::UNDEFINED {
                "undefined".to_string()
            } else {
                vm.to_string_word(search, doc)?
            };
            let def = if name == "endsWith" { char_len } else { 0 };
            let pos = str_pos_arg(vm, args.get(1), def, 0, char_len);
            let b = js_utf16_idx_to_byte_offset_hint(&s, is_ascii, pos);
            let hit = match name {
                "includes" => s[b..].contains(&needle),
                "startsWith" => s[b..].starts_with(&needle),
                _ => s[..b].ends_with(&needle),
            };
            Ok(JsWord::from_bool(hit))
        }
        "isWellFormed" => Ok(JsWord::from_bool(js_is_well_formed(&s))),
        "toWellFormed" => Ok(vm.alloc_str(js_to_well_formed(&s))),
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
        "search" => {
            if let Some(res) = try_dispatch_string_symbol(
                vm,
                sid,
                "search",
                args,
                false,
                doc.as_deref_mut(),
            )? {
                return Ok(res);
            }
            let (pat, flg) = match args.first().copied().filter(|&w| w != JsWord::UNDEFINED) {
                Some(w) => extract_regexp(vm, w).unwrap_or_else(|| (vm.format_word(w), String::new())),
                None => (String::new(), String::new()),
            };
            let idx = crate::reg_vm_ic::regex_find(&pat, &flg, &s, 0).map_or(-1, |(st, _, _)| {
                let chars: Vec<char> = s.chars().collect();
                js_utf16_char_pos_to_utf16_idx(&chars, st) as i32
            });
            Ok(JsWord::from_int(idx))
        }
        "replace" | "replaceAll" => {
            if name == "replaceAll" {
                if let Some((_, flg)) = args.first().and_then(|&w| extract_regexp(vm, w)) {
                    if !flg.contains('g') {
                        return Err(JsTrap::TypeError(
                            "replaceAll requires global RegExp".to_string(),
                        ));
                    }
                }
            }
            if let Some(res) = try_dispatch_string_symbol(
                vm,
                sid,
                "replace",
                args,
                true,
                doc.as_deref_mut(),
            )? {
                return Ok(res);
            }
            call_string_replace(vm, &s, args, name == "replaceAll", doc)
        }
        "match" | "matchAll" => {
            let is_all = name == "matchAll";
            if is_all {
                if let Some((_, flg)) = args.first().and_then(|&w| extract_regexp(vm, w)) {
                    if !flg.contains('g') {
                        return Err(JsTrap::TypeError(
                            "matchAll requires global RegExp".to_string(),
                        ));
                    }
                }
            }
            if let Some(res) = try_dispatch_string_symbol(
                vm,
                sid,
                name,
                args,
                false,
                doc.as_deref_mut(),
            )? {
                return Ok(res);
            }
            let (pat, flg) = match args.first().and_then(|&w| extract_regexp(vm, w)) {
                Some((_, f)) if is_all && !f.contains('g') => return Err(JsTrap::TypeError("matchAll requires global RegExp".to_string())),
                Some(pf) => pf,
                None => (a0.clone(), if is_all { "g".to_string() } else { String::new() }),
            };
            let chars: Vec<char> = s.chars().collect();
            let ms = regex_collect(&pat, &flg, &s, is_all || flg.contains('g'));
            let has_d = flg.contains('d');
            if is_all {
                let mut out = Vec::with_capacity(ms.len());
                for (st, en, gs, sps, gnames) in ms {
                    let sp = has_d.then_some(sps.as_slice());
                    out.push(vm.build_regex_match_array(&s, &chars, st, en, &gs, &gnames, sp)?);
                }
                vm.alloc_arr(out)
            } else if flg.contains('g') {
                if ms.is_empty() { return Ok(JsWord::NULL); }
                let arr: Vec<JsWord> = ms
                    .into_iter()
                    .map(|(st, en, _, _, _)| {
                        vm.alloc_str(chars.get(st..en).unwrap_or(&[]).iter().collect())
                    })
                    .collect();
                vm.alloc_arr(arr)
            } else if let Some((st, en, gs, sps, gnames)) = ms.into_iter().next() {
                let sp = has_d.then_some(sps.as_slice());
                vm.build_regex_match_array(&s, &chars, st, en, &gs, &gnames, sp)
            } else { Ok(JsWord::NULL) }
        }
        "split" => {
            if let Some(res) = try_dispatch_string_symbol(
                vm,
                sid,
                "split",
                args,
                true,
                doc.as_deref_mut(),
            )? {
                return Ok(res);
            }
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
                for (st, en, gs, _, _) in ms {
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
        "repeat" => {
            let n = args.first().map_or(0, |&w| vm.to_num(w).max(0.0).min(65536.0) as usize);
            Ok(vm.alloc_str(s.repeat(n)))
        }
        "padStart" | "padEnd" => {
            let target_len = args.first().map_or(0, |&w| vm.to_num(w).max(0.0).min(65536.0) as usize);
            let pad_str = args
                .get(1)
                .copied()
                .filter(|&w| w != JsWord::UNDEFINED)
                .map_or_else(|| " ".to_string(), |w| vm.format_word(w));
            let out = js_utf16_pad(&s, &pad_str, target_len, name == "padStart");
            Ok(vm.alloc_str(out))
        }
        "trimStart" | "trimLeft" => Ok(vm.alloc_str(s.trim_start_matches(is_js_whitespace).to_string())),
        "trimEnd" | "trimRight" => Ok(vm.alloc_str(s.trim_end_matches(is_js_whitespace).to_string())),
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
            if is_ascii {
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
            let ord = crate::webapi::webapi_intl_extra::locale_compare_str(
                vm,
                &s,
                &other,
                args.get(1..).unwrap_or(&[]),
            )?;
            Ok(JsWord::from_int(ord))
        }
        _ if is_object_proto_method(name) => {
            call_object_proto_method(vm, JsWord::from_str_id(sid), name, args, doc)
        }
        _ => Err(JsTrap::TypeError(format!("unknown String.{name}"))),
    }
}

