//! ECMA-402 `Intl.Collator`, `Intl.RelativeTimeFormat`, and `Intl.Locale`.

use std::cmp::Ordering;
use std::sync::Arc;

use super::reg_webapi::{ensure_sys_dispatch_class, get_obj_str_prop, KEY_KIND};
use super::webapi_dataview::throw_range_error;
use super::webapi_streams_intl::{
    canonicalize_locale_tag, match_supported_locale, parse_locale_list, read_opt_bool,
    read_opt_str, set_str_prop,
};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_bytecode::{CallSite, Inst, RegOp, RegProto, RegProtoCode};
use crate::reg_vm::{RegClosure, RegVm};
use crate::zero_js_ast::JsTrap;

pub(super) const CLS_INTL_COLLATOR: &str = "\x01IntlCollator";
pub(super) const CLS_INTL_RTF: &str = "\x01IntlRelativeTimeFormat";
pub(super) const CLS_INTL_LOCALE: &str = "\x01IntlLocale";
pub(super) const KEY_INTL_COL_CTOR: &str = "\x01intl_col_ctor";
pub(super) const KEY_INTL_RTF_CTOR: &str = "\x01intl_rtf_ctor";
pub(super) const KEY_INTL_LOC_CTOR: &str = "\x01intl_loc_ctor";
pub(super) const HOOK_CTOR_INTL_COL: &str = "\x01ctor_intl_col";
pub(super) const HOOK_CTOR_INTL_RTF: &str = "\x01ctor_intl_rtf";
pub(super) const HOOK_CTOR_INTL_LOC: &str = "\x01ctor_intl_loc";
pub(super) const HOOK_INTL_COL_CMP: &str = "\x01intl_col_cmp";

const KEY_COL_USAGE: &str = "\x01col_usage";
const KEY_COL_SENS: &str = "\x01col_sens";
const KEY_COL_IGN_PUNC: &str = "\x01col_ign_punc";
const KEY_COL_NUM: &str = "\x01col_num";
const KEY_COL_CASE: &str = "\x01col_case";
const KEY_COL_COLLATION: &str = "\x01col_collation";
const KEY_RTF_STYLE: &str = "\x01rtf_style";
const KEY_RTF_NUM: &str = "\x01rtf_num";
pub(super) const KEY_LOCALE_TAG: &str = "\x01locale_full_tag";

fn fold_latin_char(ch: char) -> char {
    match ch {
        '\u{00C0}'..='\u{00C5}' | '\u{00E0}'..='\u{00E5}' => {
            if ch.is_uppercase() { 'A' } else { 'a' }
        }
        '\u{00C7}' | '\u{00E7}' => if ch.is_uppercase() { 'C' } else { 'c' },
        '\u{00C8}'..='\u{00CB}' | '\u{00E8}'..='\u{00EB}' => {
            if ch.is_uppercase() { 'E' } else { 'e' }
        }
        '\u{00CC}'..='\u{00CF}' | '\u{00EC}'..='\u{00EF}' => {
            if ch.is_uppercase() { 'I' } else { 'i' }
        }
        '\u{00D1}' | '\u{00F1}' => if ch.is_uppercase() { 'N' } else { 'n' },
        '\u{00D2}'..='\u{00D6}' | '\u{00D8}' | '\u{00F2}'..='\u{00F6}' | '\u{00F8}' => {
            if ch.is_uppercase() { 'O' } else { 'o' }
        }
        '\u{00D9}'..='\u{00DC}' | '\u{00F9}'..='\u{00FC}' => {
            if ch.is_uppercase() { 'U' } else { 'u' }
        }
        '\u{00DD}' | '\u{00FD}' | '\u{00FF}' => if ch.is_uppercase() { 'Y' } else { 'y' },
        _ => ch,
    }
}

fn is_ignorable_punc(ch: char) -> bool {
    ch.is_ascii_punctuation() || ch.is_whitespace()
}

fn normalize_collation_str(s: &str, ignore_punc: bool) -> Vec<char> {
    s.chars()
        .filter(|&c| !(ignore_punc && is_ignorable_punc(c)))
        .collect()
}

fn char_lower_first(ch: char) -> char {
    if ch.is_ascii() {
        ch.to_ascii_lowercase()
    } else {
        ch.to_lowercase().next().unwrap_or(ch)
    }
}

fn char_base(ch: char) -> char {
    char_lower_first(fold_latin_char(ch))
}

fn cmp_chars_base(a: &[char], b: &[char], numeric: bool) -> Ordering {
    let (mut i, mut j) = (0usize, 0usize);
    while i < a.len() && j < b.len() {
        if numeric && a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let (si, sj) = (i, j);
            while i < a.len() && a[i].is_ascii_digit() {
                i += 1;
            }
            while j < b.len() && b[j].is_ascii_digit() {
                j += 1;
            }
            let da: String = a[si..i].iter().collect();
            let db: String = b[sj..j].iter().collect();
            let ta = da.trim_start_matches('0');
            let tb = db.trim_start_matches('0');
            let ord = ta.len().cmp(&tb.len()).then_with(|| ta.cmp(tb));
            if ord != Ordering::Equal {
                return ord;
            }
            continue;
        }
        let ca = char_base(a[i]);
        let cb = char_base(b[j]);
        if ca != cb {
            return ca.cmp(&cb);
        }
        i += 1;
        j += 1;
    }
    a.len().cmp(&b.len())
}

fn cmp_chars_accent(a: &[char], b: &[char]) -> Ordering {
    for (&ca, &cb) in a.iter().zip(b.iter()) {
        let la = char_lower_first(ca);
        let lb = char_lower_first(cb);
        if la != lb {
            return la.cmp(&lb);
        }
    }
    a.len().cmp(&b.len())
}

fn cmp_chars_case(a: &[char], b: &[char], case_first: &str) -> Ordering {
    let upper_first = case_first == "upper";
    for (&ca, &cb) in a.iter().zip(b.iter()) {
        let ua = ca.is_uppercase();
        let ub = cb.is_uppercase();
        if ua != ub {
            return if upper_first {
                ub.cmp(&ua)
            } else {
                ua.cmp(&ub)
            };
        }
        if ca != cb {
            return ca.cmp(&cb);
        }
    }
    a.len().cmp(&b.len())
}

pub(crate) fn collate_strings(
    a: &str,
    b: &str,
    sensitivity: &str,
    ignore_punc: bool,
    numeric: bool,
    case_first: &str,
) -> i32 {
    let ca = normalize_collation_str(a, ignore_punc);
    let cb = normalize_collation_str(b, ignore_punc);
    let base = cmp_chars_base(&ca, &cb, numeric);
    let ord = if base != Ordering::Equal {
        base
    } else {
        match sensitivity {
            "base" => Ordering::Equal,
            "accent" => cmp_chars_accent(&ca, &cb),
            "case" => cmp_chars_case(&ca, &cb, case_first),
            _ => cmp_chars_accent(&ca, &cb).then_with(|| cmp_chars_case(&ca, &cb, case_first)),
        }
    };
    match ord {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}

fn make_bound_collator_compare(vm: &mut RegVm, inst: JsWord) -> Result<JsWord, JsTrap> {
    let sys_cid = ensure_sys_dispatch_class(vm);
    let sys_w = JsWord::from_class_id(sys_cid);
    let hook_sym = vm.syms.intern(HOOK_INTL_COL_CMP);
    let mut code = RegProtoCode::empty(2, false, false, None);
    code.reg_count = 8;
    code.ops = vec![
        Inst::abc(RegOp::Move, 4, 1, 0),
        Inst::abc(RegOp::Move, 5, 2, 0),
        Inst::abx(RegOp::LoadConst, 3, 1),
        Inst::abx(RegOp::LoadConst, 2, 0),
        Inst::abc(RegOp::CallMethod, 6, 2, 0),
        Inst::abc(RegOp::Return, 6, 0, 0),
    ];
    code.consts = vec![sys_w, inst];
    code.call_sites = vec![CallSite { sym: hook_sym, argc: 3, optional: false }];
    let pid = vm.protos.len() as u32;
    vm.protos.push(RegProto { code: Arc::new(code), prop_sites: Vec::new() });
    let fid = vm.closures.len() as u32;
    vm.closures.push(RegClosure { proto_id: pid, upvals: Vec::new(), props_obj: None });
    Ok(JsWord::from_func_id(fid))
}

fn validate_opt_enum(
    vm: &mut RegVm,
    opt_oid: Option<u32>,
    key: &str,
    default: &str,
    allowed: &[&str],
) -> Result<String, JsTrap> {
    match opt_oid.and_then(|o| read_opt_str(vm, o, key)) {
        None => Ok(default.to_string()),
        Some(v) if allowed.contains(&v.as_str()) => Ok(v),
        Some(v) => Err(throw_range_error(vm, format!("Invalid {key}: {v}"))),
    }
}

struct CollatorOpts {
    locale: &'static str,
    usage: String,
    sensitivity: String,
    case_first: String,
    ign_punc: bool,
    numeric: bool,
    collation: String,
}

fn parse_collator_opts(
    vm: &mut RegVm,
    locales_arg: Option<JsWord>,
    opt_arg: JsWord,
) -> Result<CollatorOpts, JsTrap> {
    let tags = parse_locale_list(vm, locales_arg)?;
    let locale = tags
        .iter()
        .find_map(|t| match_supported_locale(t))
        .unwrap_or("en-US");
    if opt_arg == JsWord::NULL {
        return Err(JsTrap::TypeError("Cannot convert options null to object".to_string()));
    }
    let opt_oid = opt_arg.as_obj_id();
    let _lm = validate_opt_enum(vm, opt_oid, "localeMatcher", "best fit", &["best fit", "lookup"])?;
    let usage = validate_opt_enum(vm, opt_oid, "usage", "sort", &["sort", "search"])?;
    let sensitivity = validate_opt_enum(
        vm,
        opt_oid,
        "sensitivity",
        "variant",
        &["base", "accent", "case", "variant"],
    )?;
    let case_first =
        validate_opt_enum(vm, opt_oid, "caseFirst", "false", &["upper", "lower", "false"])?;
    let ign_punc = opt_oid.and_then(|o| read_opt_bool(vm, o, "ignorePunctuation")).unwrap_or(false);
    let numeric = opt_oid.and_then(|o| read_opt_bool(vm, o, "numeric")).unwrap_or(false);
    let collation = opt_oid
        .and_then(|o| read_opt_str(vm, o, "collation"))
        .unwrap_or_else(|| "default".to_string());
    Ok(CollatorOpts { locale, usage, sensitivity, case_first, ign_punc, numeric, collation })
}

pub(crate) fn locale_compare_str(
    vm: &mut RegVm,
    s: &str,
    other: &str,
    rest_args: &[JsWord],
) -> Result<i32, JsTrap> {
    let locales_arg = rest_args.first().copied();
    let opt_arg = rest_args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
    if locales_arg.is_none_or(|w| w == JsWord::UNDEFINED) && opt_arg == JsWord::UNDEFINED {
        return Ok(collate_strings(s, other, "variant", false, false, "false"));
    }
    let opts = parse_collator_opts(vm, locales_arg, opt_arg)?;
    Ok(collate_strings(
        s,
        other,
        &opts.sensitivity,
        opts.ign_punc,
        opts.numeric,
        &opts.case_first,
    ))
}

pub(super) fn init_intl_collator_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    let opts = parse_collator_opts(
        vm,
        args.first().copied(),
        args.get(1).copied().unwrap_or(JsWord::UNDEFINED),
    )?;
    set_str_prop(vm, inst, KEY_KIND, "IntlCollator")?;
    set_str_prop(vm, inst, "locale", opts.locale)?;
    set_str_prop(vm, inst, KEY_COL_USAGE, &opts.usage)?;
    set_str_prop(vm, inst, KEY_COL_SENS, &opts.sensitivity)?;
    set_str_prop(vm, inst, KEY_COL_CASE, &opts.case_first)?;
    set_str_prop(vm, inst, KEY_COL_COLLATION, &opts.collation)?;
    vm.set_own_slot_name(inst, KEY_COL_IGN_PUNC, JsWord::from_bool(opts.ign_punc))?;
    vm.set_own_slot_name(inst, KEY_COL_NUM, JsWord::from_bool(opts.numeric))?;
    let cmp_fn = make_bound_collator_compare(vm, inst)?;
    vm.set_own_slot_name(inst, "compare", cmp_fn)?;
    Ok(inst)
}

pub(super) fn call_collator_cmp_hook(vm: &RegVm, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let inst = args.first().copied().unwrap_or(JsWord::UNDEFINED);
    let Some(oid) = inst.as_obj_id() else {
        return Err(JsTrap::TypeError("Invalid Intl.Collator receiver".to_string()));
    };
    collator_compare_words(vm, oid, args.get(1..).unwrap_or(&[]))
}

fn collator_compare_words(vm: &RegVm, oid: u32, args: &[JsWord]) -> Result<JsWord, JsTrap> {
    let a = args.first().map(|&w| vm.format_word(w)).unwrap_or_else(|| "undefined".to_string());
    let b = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_else(|| "undefined".to_string());
    let sens = get_obj_str_prop(vm, oid, KEY_COL_SENS).unwrap_or_else(|| "variant".to_string());
    let case_first = get_obj_str_prop(vm, oid, KEY_COL_CASE).unwrap_or_else(|| "false".to_string());
    let ign = vm.get_obj_prop_by_name(oid, KEY_COL_IGN_PUNC).is_some_and(|w| w == JsWord::TRUE);
    let num = vm.get_obj_prop_by_name(oid, KEY_COL_NUM).is_some_and(|w| w == JsWord::TRUE);
    Ok(JsWord::from_int(collate_strings(&a, &b, &sens, ign, num, &case_first)))
}

fn call_intl_collator_method(
    vm: &mut RegVm,
    oid: u32,
    name: &str,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    match name {
        "compare" => collator_compare_words(vm, oid, args),
        "resolvedOptions" => {
            let out = vm.alloc_obj(None)?;
            let loc = vm
                .get_obj_prop_by_name(oid, "locale")
                .unwrap_or_else(|| vm.alloc_str("en-US".to_string()));
            vm.set_own_slot_name(out, "locale", loc)?;
            for (src, dst) in [
                (KEY_COL_USAGE, "usage"),
                (KEY_COL_SENS, "sensitivity"),
                (KEY_COL_COLLATION, "collation"),
                (KEY_COL_CASE, "caseFirst"),
            ] {
                let v = get_obj_str_prop(vm, oid, src).unwrap_or_default();
                set_str_prop(vm, out, dst, &v)?;
            }
            let ign = vm.get_obj_prop_by_name(oid, KEY_COL_IGN_PUNC).unwrap_or(JsWord::FALSE);
            let num = vm.get_obj_prop_by_name(oid, KEY_COL_NUM).unwrap_or(JsWord::FALSE);
            vm.set_own_slot_name(out, "ignorePunctuation", ign)?;
            vm.set_own_slot_name(out, "numeric", num)?;
            Ok(out)
        }
        _ => Err(JsTrap::TypeError(format!("unknown Intl.Collator.{name}"))),
    }
}

pub(super) fn init_intl_rtf_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    let tags = parse_locale_list(vm, args.first().copied())?;
    let locale = tags
        .iter()
        .find_map(|t| match_supported_locale(t))
        .unwrap_or("en-US");
    let opt_arg = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
    if opt_arg == JsWord::NULL {
        return Err(JsTrap::TypeError("Cannot convert options null to object".to_string()));
    }
    let opt_oid = opt_arg.as_obj_id();
    let _lm = validate_opt_enum(vm, opt_oid, "localeMatcher", "best fit", &["best fit", "lookup"])?;
    let style = validate_opt_enum(vm, opt_oid, "style", "long", &["long", "short", "narrow"])?;
    let numeric = validate_opt_enum(vm, opt_oid, "numeric", "always", &["always", "auto"])?;

    set_str_prop(vm, inst, KEY_KIND, "IntlRelativeTimeFormat")?;
    set_str_prop(vm, inst, "locale", locale)?;
    set_str_prop(vm, inst, KEY_RTF_STYLE, &style)?;
    set_str_prop(vm, inst, KEY_RTF_NUM, &numeric)?;
    Ok(inst)
}

fn singular_rtf_unit(unit: &str) -> Option<&'static str> {
    match unit {
        "second" | "seconds" => Some("second"),
        "minute" | "minutes" => Some("minute"),
        "hour" | "hours" => Some("hour"),
        "day" | "days" => Some("day"),
        "week" | "weeks" => Some("week"),
        "month" | "months" => Some("month"),
        "quarter" | "quarters" => Some("quarter"),
        "year" | "years" => Some("year"),
        _ => None,
    }
}

fn unit_label(lang: &str, unit: &str, style: &str, plural: bool) -> String {
    if style == "narrow" {
        return match lang {
            "de" => match unit {
                "second" => "s", "minute" => "m", "hour" => "h", "day" => "T",
                "week" => "W", "month" => "M", "quarter" => "Q", _ => "J",
            },
            "fr" => match unit {
                "second" => "s", "minute" => "min", "hour" => "h", "day" => "j",
                "week" => "sem.", "month" => "m.", "quarter" => "trim.", _ => "a",
            },
            "ja" => match unit {
                "second" => "\u{79D2}", "minute" => "\u{5206}",
                "hour" => "\u{6642}\u{9593}", "day" => "\u{65E5}",
                "week" => "\u{9031}\u{9593}", "month" => "\u{304B}\u{6708}",
                "quarter" => "\u{56DB}\u{534A}\u{671F}", _ => "\u{5E74}",
            },
            _ => match unit {
                "second" => "s", "minute" => "m", "hour" => "h", "day" => "d",
                "week" => "w", "month" => "mo", "quarter" => "q", _ => "y",
            },
        }
        .to_string();
    }
    if style == "short" {
        return match lang {
            "de" => match unit {
                "second" => "Sek.", "minute" => "Min.", "hour" => "Std.",
                "day" => if plural { "Tagen" } else { "Tag" },
                "week" => "Wo.", "month" => "Mon.", "quarter" => "Quart.", _ => "J.",
            },
            "fr" => match unit {
                "second" => "s", "minute" => "min", "hour" => "h", "day" => "j",
                "week" => "sem.", "month" => "m.", "quarter" => "trim.",
                _ => if plural { "ans" } else { "an" },
            },
            "ja" => return unit_label("ja", unit, "narrow", plural),
            _ => match unit {
                "second" => "sec.", "minute" => "min.",
                "hour" => if plural { "hrs." } else { "hr." },
                "day" => if plural { "days" } else { "day" },
                "week" => if plural { "wks." } else { "wk." },
                "month" => if plural { "mos." } else { "mo." },
                "quarter" => if plural { "qtrs." } else { "qtr." },
                _ => if plural { "yrs." } else { "yr." },
            },
        }
        .to_string();
    }
    match lang {
        "de" => match unit {
            "second" => if plural { "Sekunden" } else { "Sekunde" },
            "minute" => if plural { "Minuten" } else { "Minute" },
            "hour" => if plural { "Stunden" } else { "Stunde" },
            "day" => if plural { "Tagen" } else { "Tag" },
            "week" => if plural { "Wochen" } else { "Woche" },
            "month" => if plural { "Monaten" } else { "Monat" },
            "quarter" => if plural { "Quartalen" } else { "Quartal" },
            _ => if plural { "Jahren" } else { "Jahr" },
        },
        "fr" => match unit {
            "second" => if plural { "secondes" } else { "seconde" },
            "minute" => if plural { "minutes" } else { "minute" },
            "hour" => if plural { "heures" } else { "heure" },
            "day" => if plural { "jours" } else { "jour" },
            "week" => if plural { "semaines" } else { "semaine" },
            "month" => "mois",
            "quarter" => if plural { "trimestres" } else { "trimestre" },
            _ => if plural { "ans" } else { "an" },
        },
        "es" => match unit {
            "second" => if plural { "segundos" } else { "segundo" },
            "minute" => if plural { "minutos" } else { "minuto" },
            "hour" => if plural { "horas" } else { "hora" },
            "day" => if plural { "d\u{00ED}as" } else { "d\u{00ED}a" },
            "week" => if plural { "semanas" } else { "semana" },
            "month" => if plural { "meses" } else { "mes" },
            "quarter" => if plural { "trimestres" } else { "trimestre" },
            _ => if plural { "a\u{00F1}os" } else { "a\u{00F1}o" },
        },
        "ja" => return unit_label("ja", unit, "narrow", plural),
        _ => {
            if plural {
                return format!("{unit}s");
            }
            return unit.to_string();
        }
    }
    .to_string()
}

fn auto_relative_phrase(lang: &str, val: f64, unit: &str) -> Option<&'static str> {
    if lang != "en" {
        return None;
    }
    if val == 0.0 {
        return match unit {
            "second" => Some("now"),
            "day" => Some("today"),
            "week" => Some("this week"),
            "month" => Some("this month"),
            "quarter" => Some("this quarter"),
            "year" => Some("this year"),
            _ => None,
        };
    }
    if val == -1.0 {
        return match unit {
            "day" => Some("yesterday"),
            "week" => Some("last week"),
            "month" => Some("last month"),
            "quarter" => Some("last quarter"),
            "year" => Some("last year"),
            _ => None,
        };
    }
    if val == 1.0 {
        return match unit {
            "day" => Some("tomorrow"),
            "week" => Some("next week"),
            "month" => Some("next month"),
            "quarter" => Some("next quarter"),
            "year" => Some("next year"),
            _ => None,
        };
    }
    None
}

fn format_rtf_number(abs_v: f64) -> String {
    if abs_v == abs_v.trunc() && abs_v < 1e15 {
        format!("{}", abs_v as i64)
    } else {
        format!("{abs_v}")
    }
}

fn compute_rtf_parts(
    vm: &mut RegVm,
    oid: u32,
    args: &[JsWord],
) -> Result<Vec<(&'static str, String, Option<&'static str>)>, JsTrap> {
    let val = args.first().map_or(f64::NAN, |&w| vm.to_num(w));
    if !val.is_finite() {
        return Err(throw_range_error(vm, "Invalid relative time value".to_string()));
    }
    let raw_unit = args.get(1).map(|&w| vm.format_word(w)).unwrap_or_default();
    let Some(unit) = singular_rtf_unit(&raw_unit) else {
        return Err(throw_range_error(vm, format!("Invalid unit argument: {raw_unit}")));
    };
    let locale = get_obj_str_prop(vm, oid, "locale").unwrap_or_else(|| "en-US".to_string());
    let lang = locale.split('-').next().unwrap_or("en");
    let style = get_obj_str_prop(vm, oid, KEY_RTF_STYLE).unwrap_or_else(|| "long".to_string());
    let numeric = get_obj_str_prop(vm, oid, KEY_RTF_NUM).unwrap_or_else(|| "always".to_string());

    if numeric == "auto" {
        if let Some(phrase) = auto_relative_phrase(lang, val, unit) {
            return Ok(vec![("literal", phrase.to_string(), None)]);
        }
    }
    let is_neg = val < 0.0 || (val == 0.0 && val.is_sign_negative());
    let abs_v = val.abs();
    let num_str = format_rtf_number(abs_v);
    let plural = abs_v != 1.0;
    let ul = unit_label(lang, unit, &style, plural);
    let parts = match lang {
        "de" => {
            let pfx = if is_neg { "vor " } else { "in " };
            vec![
                ("literal", pfx.to_string(), None),
                ("integer", num_str, Some(unit)),
                ("literal", format!(" {ul}"), None),
            ]
        }
        "fr" => {
            let pfx = if is_neg { "il y a " } else { "dans " };
            vec![
                ("literal", pfx.to_string(), None),
                ("integer", num_str, Some(unit)),
                ("literal", format!(" {ul}"), None),
            ]
        }
        "es" => {
            let pfx = if is_neg { "hace " } else { "dentro de " };
            vec![
                ("literal", pfx.to_string(), None),
                ("integer", num_str, Some(unit)),
                ("literal", format!(" {ul}"), None),
            ]
        }
        "ja" => {
            let sfx = if is_neg { "\u{524D}" } else { "\u{5F8C}" };
            vec![
                ("integer", num_str, Some(unit)),
                ("literal", format!("{ul}{sfx}"), None),
            ]
        }
        _ => {
            let sep = if style == "narrow" && is_neg { "" } else { " " };
            if is_neg {
                let sfx = if style == "narrow" {
                    format!("{ul} ago")
                } else {
                    format!(" {ul} ago")
                };
                vec![
                    ("integer", num_str, Some(unit)),
                    ("literal", sfx, None),
                ]
            } else {
                vec![
                    ("literal", format!("in{sep}"), None),
                    ("integer", num_str, Some(unit)),
                    ("literal", format!(" {ul}"), None),
                ]
            }
        }
    };
    Ok(parts)
}

fn call_intl_rtf_method(
    vm: &mut RegVm,
    oid: u32,
    name: &str,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    match name {
        "format" => {
            let parts = compute_rtf_parts(vm, oid, args)?;
            let mut s = String::new();
            for (_, v, _) in parts {
                s.push_str(&v);
            }
            Ok(vm.alloc_str(s))
        }
        "formatToParts" => {
            let parts = compute_rtf_parts(vm, oid, args)?;
            let mut arr = Vec::with_capacity(parts.len());
            for (ty, val, unit) in parts {
                let obj = vm.alloc_obj(None)?;
                set_str_prop(vm, obj, "type", ty)?;
                set_str_prop(vm, obj, "value", &val)?;
                if let Some(u) = unit {
                    set_str_prop(vm, obj, "unit", u)?;
                }
                arr.push(obj);
            }
            vm.alloc_arr(arr)
        }
        "resolvedOptions" => {
            let out = vm.alloc_obj(None)?;
            let loc = vm
                .get_obj_prop_by_name(oid, "locale")
                .unwrap_or_else(|| vm.alloc_str("en-US".to_string()));
            vm.set_own_slot_name(out, "locale", loc)?;
            let style = get_obj_str_prop(vm, oid, KEY_RTF_STYLE)
                .unwrap_or_else(|| "long".to_string());
            let num = get_obj_str_prop(vm, oid, KEY_RTF_NUM)
                .unwrap_or_else(|| "always".to_string());
            set_str_prop(vm, out, "style", &style)?;
            set_str_prop(vm, out, "numeric", &num)?;
            set_str_prop(vm, out, "numberingSystem", "latn")?;
            Ok(out)
        }
        _ => Err(JsTrap::TypeError(format!("unknown Intl.RelativeTimeFormat.{name}"))),
    }
}

#[derive(Clone, Default)]
struct LocaleParts {
    lang: String,
    script: Option<String>,
    region: Option<String>,
    calendar: Option<String>,
    collation: Option<String>,
    hour_cycle: Option<String>,
    case_first: Option<String>,
    numeric: Option<bool>,
    numbering_system: Option<String>,
}

fn is_valid_subtag(s: &str, min_len: usize, max_len: usize, alpha_only: bool) -> bool {
    (min_len..=max_len).contains(&s.len())
        && s.bytes().all(|b| {
            if alpha_only { b.is_ascii_alphabetic() } else { b.is_ascii_alphanumeric() }
        })
}

fn parse_bcp47_locale(raw: &str) -> Option<LocaleParts> {
    let canon = canonicalize_locale_tag(raw)?;
    let mut parts = LocaleParts::default();
    let segs: Vec<&str> = canon.split('-').collect();
    let mut idx = 0usize;
    let first = *segs.get(idx)?;
    if !is_valid_subtag(first, 2, 3, true) {
        return None;
    }
    parts.lang = first.to_string();
    idx += 1;
    if let Some(&s) = segs.get(idx) {
        if is_valid_subtag(s, 4, 4, true) {
            parts.script = Some(s.to_string());
            idx += 1;
        }
    }
    if let Some(&r) = segs.get(idx) {
        let is_num_region = r.len() == 3 && r.bytes().all(|b| b.is_ascii_digit());
        if is_valid_subtag(r, 2, 2, true) || is_num_region {
            parts.region = Some(r.to_string());
            idx += 1;
        }
    }
    if let Some(u_pos) = segs[idx..].iter().position(|&s| s == "u") {
        let mut k = idx + u_pos + 1;
        while k < segs.len() {
            let key = segs[k];
            if key.len() == 1 {
                break;
            }
            let val = segs.get(k + 1).copied().filter(|v| v.len() > 2);
            match key {
                "ca" => parts.calendar = val.map(str::to_string),
                "co" => parts.collation = val.map(str::to_string),
                "hc" => parts.hour_cycle = val.map(str::to_string),
                "kf" => parts.case_first = val.map(str::to_string),
                "nu" => parts.numbering_system = val.map(str::to_string),
                "kn" => {
                    parts.numeric = Some(match val {
                        Some("false") => false,
                        _ => true,
                    });
                }
                _ => {}
            }
            k += if val.is_some() { 2 } else { 1 };
        }
    }
    Some(parts)
}

fn format_locale_parts(p: &LocaleParts) -> (String, String) {
    let mut base = p.lang.clone();
    if let Some(ref sc) = p.script {
        base.push('-');
        base.push_str(sc);
    }
    if let Some(ref rg) = p.region {
        base.push('-');
        base.push_str(rg);
    }
    let mut exts = Vec::new();
    if let Some(ref v) = p.calendar { exts.push(format!("ca-{v}")); }
    if let Some(ref v) = p.collation { exts.push(format!("co-{v}")); }
    if let Some(ref v) = p.hour_cycle { exts.push(format!("hc-{v}")); }
    if let Some(ref v) = p.case_first { exts.push(format!("kf-{v}")); }
    if let Some(b) = p.numeric {
        if b {
            exts.push("kn".to_string());
        } else {
            exts.push("kn-false".to_string());
        }
    }
    if let Some(ref v) = p.numbering_system { exts.push(format!("nu-{v}")); }
    let full = if exts.is_empty() {
        base.clone()
    } else {
        format!("{base}-u-{}", exts.join("-"))
    };
    (base, full)
}

fn apply_likely_subtags(p: &LocaleParts) -> LocaleParts {
    let mut out = p.clone();
    let (def_script, def_region) = match out.lang.as_str() {
        "en" => ("Latn", "US"),
        "de" => ("Latn", "DE"),
        "fr" => ("Latn", "FR"),
        "es" => ("Latn", "ES"),
        "pt" => ("Latn", "BR"),
        "ja" => ("Jpan", "JP"),
        "ko" => ("Kore", "KR"),
        "ru" => ("Cyrl", "RU"),
        "ar" => ("Arab", "EG"),
        "zh" => (if out.region.as_deref() == Some("TW") { "Hant" } else { "Hans" }, "CN"),
        _ => ("Latn", "US"),
    };
    if out.script.is_none() {
        out.script = Some(def_script.to_string());
    }
    if out.region.is_none() {
        out.region = Some(def_region.to_string());
    }
    out
}

fn remove_likely_subtags(p: &LocaleParts) -> LocaleParts {
    let max = apply_likely_subtags(p);
    let mut cand = LocaleParts { lang: max.lang.clone(), ..p.clone() };
    cand.script = None;
    cand.region = None;
    let m0 = apply_likely_subtags(&cand);
    if m0.script == max.script && m0.region == max.region {
        return cand;
    }
    cand.region = max.region.clone();
    let m1 = apply_likely_subtags(&cand);
    if m1.script == max.script && m1.region == max.region {
        return cand;
    }
    cand.region = None;
    cand.script = max.script.clone();
    let m2 = apply_likely_subtags(&cand);
    if m2.script == max.script && m2.region == max.region {
        return cand;
    }
    max
}

fn populate_locale_obj(vm: &mut RegVm, inst: JsWord, p: &LocaleParts) -> Result<(), JsTrap> {
    let (base, full) = format_locale_parts(p);
    set_str_prop(vm, inst, KEY_KIND, "IntlLocale")?;
    set_str_prop(vm, inst, KEY_LOCALE_TAG, &full)?;
    set_str_prop(vm, inst, "baseName", &base)?;
    set_str_prop(vm, inst, "language", &p.lang)?;
    for (k, opt) in [
        ("script", &p.script),
        ("region", &p.region),
        ("calendar", &p.calendar),
        ("collation", &p.collation),
        ("hourCycle", &p.hour_cycle),
        ("caseFirst", &p.case_first),
        ("numberingSystem", &p.numbering_system),
    ] {
        let w = match opt {
            Some(v) => vm.alloc_str(v.clone()),
            None => JsWord::UNDEFINED,
        };
        vm.set_own_slot_name(inst, k, w)?;
    }
    vm.set_own_slot_name(inst, "numeric", JsWord::from_bool(p.numeric.unwrap_or(false)))?;
    Ok(())
}

fn clone_locale_with(vm: &mut RegVm, src_oid: u32, p: &LocaleParts) -> Result<JsWord, JsTrap> {
    let inst = vm.alloc_obj(None)?;
    let (cid, proto) = vm
        .objects
        .get(src_oid as usize)
        .map(|o| (o.class_id, o.proto))
        .unwrap_or((None, None));
    if let Some(o) = vm.objects.get_mut(inst.as_obj_id().unwrap_or(0) as usize) {
        o.class_id = cid;
        o.proto = proto;
    }
    populate_locale_obj(vm, inst, p)?;
    Ok(inst)
}

pub(super) fn init_intl_locale_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
) -> Result<JsWord, JsTrap> {
    let Some(&tag_w) = args.first() else {
        return Err(JsTrap::TypeError("Intl.Locale requires a tag argument".to_string()));
    };
    if tag_w == JsWord::UNDEFINED || tag_w == JsWord::NULL {
        return Err(JsTrap::TypeError("Intl.Locale tag must be a string or object".to_string()));
    }
    let raw = if let Some(oid) = tag_w.as_obj_id() {
        get_obj_str_prop(vm, oid, KEY_LOCALE_TAG)
            .or_else(|| get_obj_str_prop(vm, oid, "baseName"))
            .unwrap_or_else(|| vm.format_word(tag_w))
    } else {
        vm.format_word(tag_w)
    };
    let mut parts = parse_bcp47_locale(&raw).ok_or_else(|| {
        throw_range_error(vm, format!("Incorrect locale information provided: {raw}"))
    })?;
    let opt_arg = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
    if opt_arg == JsWord::NULL {
        return Err(JsTrap::TypeError("Cannot convert options null to object".to_string()));
    }
    if let Some(oid) = opt_arg.as_obj_id() {
        if let Some(l) = read_opt_str(vm, oid, "language") {
            if !is_valid_subtag(&l, 2, 3, true) {
                return Err(throw_range_error(vm, format!("Invalid language: {l}")));
            }
            parts.lang = l.to_ascii_lowercase();
        }
        if let Some(s) = read_opt_str(vm, oid, "script") {
            if !is_valid_subtag(&s, 4, 4, true) {
                return Err(throw_range_error(vm, format!("Invalid script: {s}")));
            }
            let mut sc = s.to_ascii_lowercase();
            if let Some(f) = sc.get_mut(0..1) { f.make_ascii_uppercase(); }
            parts.script = Some(sc);
        }
        if let Some(r) = read_opt_str(vm, oid, "region") {
            let is_num_region = r.len() == 3 && r.bytes().all(|b| b.is_ascii_digit());
            if !is_valid_subtag(&r, 2, 2, true) && !is_num_region {
                return Err(throw_range_error(vm, format!("Invalid region: {r}")));
            }
            parts.region = Some(r.to_ascii_uppercase());
        }
        if let Some(v) = read_opt_str(vm, oid, "calendar") { parts.calendar = Some(v); }
        if let Some(v) = read_opt_str(vm, oid, "collation") { parts.collation = Some(v); }
        if let Some(v) = read_opt_str(vm, oid, "hourCycle") {
            if !matches!(v.as_str(), "h11" | "h12" | "h23" | "h24") {
                return Err(throw_range_error(vm, format!("Invalid hourCycle: {v}")));
            }
            parts.hour_cycle = Some(v);
        }
        if let Some(v) = read_opt_str(vm, oid, "caseFirst") {
            if !matches!(v.as_str(), "upper" | "lower" | "false") {
                return Err(throw_range_error(vm, format!("Invalid caseFirst: {v}")));
            }
            parts.case_first = Some(v);
        }
        if let Some(b) = read_opt_bool(vm, oid, "numeric") { parts.numeric = Some(b); }
        if let Some(v) = read_opt_str(vm, oid, "numberingSystem") {
            parts.numbering_system = Some(v);
        }
    }
    populate_locale_obj(vm, inst, &parts)?;
    Ok(inst)
}

fn call_intl_locale_method(vm: &mut RegVm, oid: u32, name: &str) -> Result<JsWord, JsTrap> {
    let tag = get_obj_str_prop(vm, oid, KEY_LOCALE_TAG).unwrap_or_else(|| "und".to_string());
    match name {
        "toString" => Ok(vm.alloc_str(tag)),
        "maximize" => {
            let parts = parse_bcp47_locale(&tag).unwrap_or_default();
            clone_locale_with(vm, oid, &apply_likely_subtags(&parts))
        }
        "minimize" => {
            let parts = parse_bcp47_locale(&tag).unwrap_or_default();
            clone_locale_with(vm, oid, &remove_likely_subtags(&parts))
        }
        _ => Err(JsTrap::TypeError(format!("unknown Intl.Locale.{name}"))),
    }
}

pub(super) fn call_intl_extra_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let kind = get_obj_str_prop(vm, oid, KEY_KIND).unwrap_or_default();
    match kind.as_str() {
        "IntlCollator" => call_intl_collator_method(vm, oid, name, args),
        "IntlRelativeTimeFormat" => call_intl_rtf_method(vm, oid, name, args),
        "IntlLocale" => call_intl_locale_method(vm, oid, name),
        _ => Err(JsTrap::TypeError(format!("unknown {kind}.{name}"))),
    }
}
