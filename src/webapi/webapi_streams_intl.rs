//! FileReader, CSS helpers, and locale-sensitive Intl formatters.

use super::reg_webapi::{get_obj_str_prop, KEY_INTL_KIND, KEY_KIND};
use super::webapi_dataview::throw_range_error;
use super::webapi_timers::unix_epoch_ms;
use crate::constants::codec_util::ms_to_utc_parts;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

const KEY_INTL_OPT_STYLE: &str = "\x01intl_style";
const KEY_INTL_OPT_CUR: &str = "\x01intl_currency";
const KEY_INTL_OPT_GRP: &str = "\x01intl_grouping";
const KEY_INTL_OPT_MIN_FD: &str = "\x01intl_min_fd";
const KEY_INTL_OPT_MAX_FD: &str = "\x01intl_max_fd";
const KEY_INTL_OPT_LF_TYPE: &str = "\x01intl_lf_type";
const KEY_INTL_OPT_LF_STYLE: &str = "\x01intl_lf_style";
const KEY_INTL_OPT_DT_YEAR: &str = "\x01intl_dt_year";
const KEY_INTL_OPT_DT_MONTH: &str = "\x01intl_dt_month";
const KEY_INTL_OPT_DT_DAY: &str = "\x01intl_dt_day";
const KEY_INTL_OPT_DT_HOUR: &str = "\x01intl_dt_hour";
const KEY_INTL_OPT_DT_MIN: &str = "\x01intl_dt_min";
const KEY_INTL_OPT_DT_SEC: &str = "\x01intl_dt_sec";
const KEY_INTL_OPT_DT_H12: &str = "\x01intl_dt_h12";

const SUPPORTED_LOCALES: &[&str] = &[
    "en-US", "en-GB", "en", "de-DE", "de", "fr-FR", "fr", "es-ES", "es", "ja-JP", "ja",
];

pub(super) fn canonicalize_locale_tag(tag: &str) -> Option<String> {
    let trimmed = tag.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-') {
        return None;
    }
    let mut parts: Vec<String> = Vec::new();
    let mut in_ext = false;
    for (idx, part) in trimmed.split('-').enumerate() {
        if part.is_empty() || part.len() > 8 {
            return None;
        }
        if idx == 0 {
            if part.len() < 2 || !part.bytes().all(|b| b.is_ascii_alphabetic()) {
                return None;
            }
            parts.push(part.to_ascii_lowercase());
            continue;
        }
        if part.len() == 1 {
            in_ext = true;
            parts.push(part.to_ascii_lowercase());
            continue;
        }
        let canon = if !in_ext && part.len() == 2 && part.bytes().all(|b| b.is_ascii_alphabetic()) {
            part.to_ascii_uppercase()
        } else if !in_ext && part.len() == 4 && part.bytes().all(|b| b.is_ascii_alphabetic()) {
            let mut c = part.to_ascii_lowercase();
            if let Some(first) = c.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            c
        } else {
            part.to_ascii_lowercase()
        };
        parts.push(canon);
    }
    Some(parts.join("-"))
}

pub(super) fn parse_locale_list(
    vm: &mut RegVm,
    arg: Option<JsWord>,
) -> Result<Vec<String>, JsTrap> {
    let mut tags = Vec::new();
    if let Some(w) = arg {
        if w == JsWord::NULL {
            return Err(JsTrap::TypeError("Cannot convert null to object".to_string()));
        }
        if let Some(aid) = w.as_arr_id() {
            let items = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
            for item in items {
                let raw = vm.format_word(item);
                let canon = canonicalize_locale_tag(&raw).ok_or_else(|| {
                    throw_range_error(vm, format!("Incorrect locale information provided: {raw}"))
                })?;
                if !tags.contains(&canon) {
                    tags.push(canon);
                }
            }
        } else if w.as_str_id().is_some_and(|sid| !vm.sym_descs.contains_key(&sid)) {
            let raw = vm.format_word(w);
            let canon = canonicalize_locale_tag(&raw).ok_or_else(|| {
                throw_range_error(vm, format!("Incorrect locale information provided: {raw}"))
            })?;
            tags.push(canon);
        }
    }
    Ok(tags)
}

pub(super) fn match_supported_locale(canon: &str) -> Option<&'static str> {
    if let Some(&exact) = SUPPORTED_LOCALES.iter().find(|&&loc| loc == canon) {
        return Some(exact);
    }
    let base = canon.split('-').next()?;
    SUPPORTED_LOCALES.iter().copied().find(|&loc| loc == base)
}

pub(super) fn intl_canonical_locales(
    vm: &mut RegVm,
    arg: Option<JsWord>,
) -> Result<JsWord, JsTrap> {
    let tags = parse_locale_list(vm, arg)?;
    let words: Vec<JsWord> = tags.into_iter().map(|s| vm.alloc_str(s)).collect();
    vm.alloc_arr(words)
}

pub(super) fn intl_supported_locales_of(
    vm: &mut RegVm,
    arg: Option<JsWord>,
) -> Result<JsWord, JsTrap> {
    let tags = parse_locale_list(vm, arg)?;
    let mut supported: Vec<JsWord> = Vec::new();
    let mut seen: Vec<&'static str> = Vec::new();
    for tag in tags {
        if let Some(&exact) = SUPPORTED_LOCALES.iter().find(|&&loc| loc == tag) {
            if !seen.contains(&exact) {
                seen.push(exact);
                supported.push(vm.alloc_str(exact.to_string()));
            }
        }
    }
    vm.alloc_arr(supported)
}

pub(super) fn make_intl_formatter(
    vm: &mut RegVm,
    args: &[JsWord],
    kind: &str,
) -> Result<JsWord, JsTrap> {
    let inst = vm.alloc_obj(None)?;
    init_intl_fmt_obj(vm, inst, args, kind)
}

pub(super) fn read_opt_str(vm: &RegVm, opt_oid: u32, key: &str) -> Option<String> {
    let w = vm.get_obj_prop_by_name(opt_oid, key)?;
    if w == JsWord::UNDEFINED || w == JsWord::NULL {
        None
    } else {
        Some(vm.format_word(w))
    }
}

pub(super) fn read_opt_bool(vm: &RegVm, opt_oid: u32, key: &str) -> Option<bool> {
    let w = vm.get_obj_prop_by_name(opt_oid, key)?;
    if w == JsWord::UNDEFINED {
        None
    } else {
        Some(vm.is_truthy(w))
    }
}

fn read_opt_u32(
    vm: &mut RegVm,
    opt_oid: u32,
    key: &str,
    max_v: u32,
) -> Result<Option<u32>, JsTrap> {
    let Some(w) = vm.get_obj_prop_by_name(opt_oid, key) else {
        return Ok(None);
    };
    if w == JsWord::UNDEFINED {
        return Ok(None);
    }
    let n = vm.to_num(w);
    if !n.is_finite() || n < 0.0 || n > f64::from(max_v) {
        return Err(throw_range_error(vm, format!("{key} out of range")));
    }
    Ok(Some(n.floor() as u32))
}

pub(super) fn set_str_prop(
    vm: &mut RegVm,
    obj: JsWord,
    key: &str,
    val: &str,
) -> Result<(), JsTrap> {
    let w = vm.alloc_str(val.to_string());
    vm.set_own_slot_name(obj, key, w)
}

pub(super) fn init_intl_fmt_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    kind: &str,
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

    set_str_prop(vm, inst, KEY_KIND, "IntlFormatter")?;
    set_str_prop(vm, inst, KEY_INTL_KIND, kind)?;
    set_str_prop(vm, inst, "locale", locale)?;

    match kind {
        "NumberFormat" => init_number_format_opts(vm, inst, opt_oid)?,
        "ListFormat" => init_list_format_opts(vm, inst, opt_oid)?,
        "DateTimeFormat" => init_date_time_format_opts(vm, inst, opt_oid)?,
        _ => return Err(JsTrap::TypeError(format!("unknown Intl formatter {kind}"))),
    }
    Ok(inst)
}

fn init_number_format_opts(
    vm: &mut RegVm,
    inst: JsWord,
    opt_oid: Option<u32>,
) -> Result<(), JsTrap> {
    let style = match opt_oid.and_then(|o| read_opt_str(vm, o, "style")) {
        None => "decimal".to_string(),
        Some(s) if matches!(s.as_str(), "decimal" | "percent" | "currency") => s,
        Some(s) => return Err(throw_range_error(vm, format!("Invalid NumberFormat style: {s}"))),
    };
    let currency = opt_oid
        .and_then(|o| read_opt_str(vm, o, "currency"))
        .map(|c| c.to_ascii_uppercase());
    if style == "currency" {
        let Some(ref code) = currency else {
            return Err(JsTrap::TypeError("Currency code required for currency style".to_string()));
        };
        if code.len() != 3 || !code.bytes().all(|b| b.is_ascii_alphabetic()) {
            return Err(throw_range_error(vm, format!("Invalid currency code: {code}")));
        }
        set_str_prop(vm, inst, KEY_INTL_OPT_CUR, code)?;
    }
    let use_grouping = opt_oid.and_then(|o| read_opt_bool(vm, o, "useGrouping")).unwrap_or(true);
    let default_fd = if style == "currency" {
        if currency.as_deref() == Some("JPY") { 0 } else { 2 }
    } else {
        0
    };
    let min_fd = match opt_oid {
        Some(o) => read_opt_u32(vm, o, "minimumFractionDigits", 20)?,
        None => None,
    }
    .unwrap_or(default_fd);
    let default_max_fd = match style.as_str() {
        "currency" => min_fd.max(default_fd),
        "percent" => min_fd,
        _ => min_fd.max(3),
    };
    let max_fd = match opt_oid {
        Some(o) => read_opt_u32(vm, o, "maximumFractionDigits", 20)?,
        None => None,
    }
    .unwrap_or(default_max_fd);
    if max_fd < min_fd {
        let msg = "maximumFractionDigits < minimumFractionDigits".to_string();
        return Err(throw_range_error(vm, msg));
    }
    set_str_prop(vm, inst, KEY_INTL_OPT_STYLE, &style)?;
    vm.set_own_slot_name(inst, KEY_INTL_OPT_GRP, JsWord::from_bool(use_grouping))?;
    vm.set_own_slot_name(inst, KEY_INTL_OPT_MIN_FD, JsWord::from_int(min_fd as i32))?;
    vm.set_own_slot_name(inst, KEY_INTL_OPT_MAX_FD, JsWord::from_int(max_fd as i32))?;
    Ok(())
}

fn init_list_format_opts(
    vm: &mut RegVm,
    inst: JsWord,
    opt_oid: Option<u32>,
) -> Result<(), JsTrap> {
    let lf_type = match opt_oid.and_then(|o| read_opt_str(vm, o, "type")) {
        None => "conjunction".to_string(),
        Some(s) if matches!(s.as_str(), "conjunction" | "disjunction" | "unit") => s,
        Some(s) => return Err(throw_range_error(vm, format!("Invalid ListFormat type: {s}"))),
    };
    let lf_style = match opt_oid.and_then(|o| read_opt_str(vm, o, "style")) {
        None => "long".to_string(),
        Some(s) if matches!(s.as_str(), "long" | "short" | "narrow") => s,
        Some(s) => return Err(throw_range_error(vm, format!("Invalid ListFormat style: {s}"))),
    };
    set_str_prop(vm, inst, KEY_INTL_OPT_LF_TYPE, &lf_type)?;
    set_str_prop(vm, inst, KEY_INTL_OPT_LF_STYLE, &lf_style)?;
    Ok(())
}

fn init_date_time_format_opts(
    vm: &mut RegVm,
    inst: JsWord,
    opt_oid: Option<u32>,
) -> Result<(), JsTrap> {
    let mut year = opt_oid.and_then(|o| read_opt_str(vm, o, "year"));
    let mut month = opt_oid.and_then(|o| read_opt_str(vm, o, "month"));
    let mut day = opt_oid.and_then(|o| read_opt_str(vm, o, "day"));
    let hour = opt_oid.and_then(|o| read_opt_str(vm, o, "hour"));
    let minute = opt_oid.and_then(|o| read_opt_str(vm, o, "minute"));
    let second = opt_oid.and_then(|o| read_opt_str(vm, o, "second"));
    let date_style = opt_oid.and_then(|o| read_opt_str(vm, o, "dateStyle"));
    if year.is_none()
        && month.is_none()
        && day.is_none()
        && hour.is_none()
        && minute.is_none()
        && second.is_none()
    {
        match date_style.as_deref() {
            Some("medium") => {
                year = Some("numeric".to_string());
                month = Some("short".to_string());
                day = Some("numeric".to_string());
            }
            Some("long" | "full") => {
                year = Some("numeric".to_string());
                month = Some("long".to_string());
                day = Some("numeric".to_string());
            }
            _ => {
                year = Some("numeric".to_string());
                month = Some("numeric".to_string());
                day = Some("numeric".to_string());
            }
        }
    }
    if let Some(v) = year {
        set_str_prop(vm, inst, KEY_INTL_OPT_DT_YEAR, &v)?;
    }
    if let Some(v) = month {
        set_str_prop(vm, inst, KEY_INTL_OPT_DT_MONTH, &v)?;
    }
    if let Some(v) = day {
        set_str_prop(vm, inst, KEY_INTL_OPT_DT_DAY, &v)?;
    }
    if let Some(v) = hour {
        set_str_prop(vm, inst, KEY_INTL_OPT_DT_HOUR, &v)?;
    }
    if let Some(v) = minute {
        set_str_prop(vm, inst, KEY_INTL_OPT_DT_MIN, &v)?;
    }
    if let Some(v) = second {
        set_str_prop(vm, inst, KEY_INTL_OPT_DT_SEC, &v)?;
    }
    if let Some(h12) = opt_oid.and_then(|o| read_opt_bool(vm, o, "hour12")) {
        vm.set_own_slot_name(inst, KEY_INTL_OPT_DT_H12, JsWord::from_bool(h12))?;
    }
    Ok(())
}

fn base_lang(locale: &str) -> &str {
    locale.split('-').next().unwrap_or("en")
}

fn currency_symbol(code: &str) -> String {
    match code {
        "USD" => "$".to_string(),
        "EUR" => "\u{20AC}".to_string(),
        "GBP" => "\u{00A3}".to_string(),
        "JPY" => "\u{00A5}".to_string(),
        other => other.to_string(),
    }
}

fn number_format_parts(vm: &RegVm, oid: u32, args: &[JsWord]) -> Vec<(&'static str, String)> {
    let locale = get_obj_str_prop(vm, oid, "locale").unwrap_or_else(|| "en-US".to_string());
    let lang = base_lang(&locale);
    let style = get_obj_str_prop(vm, oid, KEY_INTL_OPT_STYLE)
        .unwrap_or_else(|| "decimal".to_string());
    let currency = get_obj_str_prop(vm, oid, KEY_INTL_OPT_CUR);
    let use_grp = vm.get_obj_prop_by_name(oid, KEY_INTL_OPT_GRP).is_none_or(|w| vm.is_truthy(w));
    let min_fd = vm
        .get_obj_prop_by_name(oid, KEY_INTL_OPT_MIN_FD)
        .map_or(0, |w| vm.to_num(w).max(0.0) as usize);
    let max_fd = vm
        .get_obj_prop_by_name(oid, KEY_INTL_OPT_MAX_FD)
        .map_or(3, |w| vm.to_num(w).max(0.0) as usize);

    let (grp_sep, dec_sep) = match lang {
        "de" | "es" => (".", ","),
        "fr" => ("\u{202F}", ","),
        _ => (",", "."),
    };

    let mut num = args.first().map_or(f64::NAN, |&w| vm.to_num(w));
    if num.is_nan() {
        return vec![("nan", "NaN".to_string())];
    }
    if style == "percent" {
        num *= 100.0;
    }
    let mut parts: Vec<(&'static str, String)> = Vec::new();
    if num.is_sign_negative() && num != 0.0 {
        parts.push(("minusSign", "-".to_string()));
    }
    if num.is_infinite() {
        parts.push(("infinity", "\u{221E}".to_string()));
        return parts;
    }
    let abs = if num == 0.0 { 0.0 } else { num.abs() };
    let cur_suffix = matches!(lang, "de" | "fr" | "es");
    if style == "currency" && !cur_suffix {
        if let Some(ref code) = currency {
            parts.push(("currency", currency_symbol(code)));
        }
    }

    let formatted = format!("{abs:.prec$}", prec = max_fd);
    let (int_part, raw_frac) = formatted.split_once('.').unwrap_or((formatted.as_str(), ""));
    let mut frac = raw_frac.trim_end_matches('0').to_string();
    while frac.len() < min_fd {
        frac.push('0');
    }

    if !use_grp || int_part.len() < 4 {
        parts.push(("integer", int_part.to_string()));
    } else {
        let first_len = match int_part.len() % 3 {
            0 => 3,
            n => n,
        };
        parts.push(("integer", int_part[..first_len].to_string()));
        let mut idx = first_len;
        while idx < int_part.len() {
            parts.push(("group", grp_sep.to_string()));
            parts.push(("integer", int_part[idx..idx + 3].to_string()));
            idx += 3;
        }
    }

    if !frac.is_empty() {
        parts.push(("decimal", dec_sep.to_string()));
        parts.push(("fraction", frac));
    }
    if style == "percent" {
        parts.push(("percentSign", "%".to_string()));
    } else if style == "currency" && cur_suffix {
        if let Some(ref code) = currency {
            parts.push(("literal", "\u{00A0}".to_string()));
            parts.push(("currency", currency_symbol(code)));
        }
    }
    parts
}

fn list_format_parts(
    vm: &RegVm,
    oid: u32,
    args: &[JsWord],
) -> Result<Vec<(&'static str, String)>, JsTrap> {
    let items: Vec<String> = match args.first().copied() {
        None | Some(JsWord::UNDEFINED) => Vec::new(),
        Some(w) => {
            if let Some(aid) = w.as_arr_id() {
                vm.arrays
                    .get(aid as usize)
                    .map(|arr| arr.iter().map(|&el| vm.format_word(el)).collect())
                    .unwrap_or_default()
            } else {
                return Err(JsTrap::TypeError("ListFormat requires an array".to_string()));
            }
        }
    };
    if items.is_empty() {
        return Ok(Vec::new());
    }
    if items.len() == 1 {
        return Ok(vec![("element", items[0].clone())]);
    }
    let locale = get_obj_str_prop(vm, oid, "locale").unwrap_or_else(|| "en-US".to_string());
    let lang = base_lang(&locale);
    let lf_type = get_obj_str_prop(vm, oid, KEY_INTL_OPT_LF_TYPE)
        .unwrap_or_else(|| "conjunction".to_string());
    let lf_style = get_obj_str_prop(vm, oid, KEY_INTL_OPT_LF_STYLE)
        .unwrap_or_else(|| "long".to_string());

    let conn = match (lang, lf_type.as_str(), lf_style.as_str()) {
        ("de", "conjunction", _) => "und",
        ("de", "disjunction", _) => "oder",
        ("fr", "conjunction", _) => "et",
        ("fr", "disjunction", _) => "ou",
        ("es", "conjunction", _) => "y",
        ("es", "disjunction", _) => "o",
        ("ja", "conjunction", _) => "\u{3001}",
        ("ja", "disjunction", _) => "\u{307E}\u{305F}\u{306F}",
        (_, "conjunction", "narrow") => "",
        (_, "conjunction", _) => "and",
        (_, "disjunction", _) => "or",
        _ => "",
    };

    let mut parts: Vec<(&'static str, String)> = Vec::new();
    let comma = if lang == "ja" { "\u{3001}".to_string() } else { ", ".to_string() };
    if items.len() == 2 {
        parts.push(("element", items[0].clone()));
        let sep = if lf_type == "unit" || conn.is_empty() {
            if lf_style == "narrow" { " ".to_string() } else { comma }
        } else if lang == "ja" {
            conn.to_string()
        } else {
            format!(" {conn} ")
        };
        parts.push(("literal", sep));
        parts.push(("element", items[1].clone()));
        return Ok(parts);
    }

    let last_idx = items.len() - 1;
    for (idx, item) in items.iter().enumerate() {
        parts.push(("element", item.clone()));
        if idx + 1 == last_idx {
            let final_sep = if lf_type == "unit" || conn.is_empty() {
                if lf_style == "narrow" { " ".to_string() } else { comma.clone() }
            } else if lang == "ja" {
                conn.to_string()
            } else if lang == "en" {
                format!(", {conn} ")
            } else {
                format!(" {conn} ")
            };
            parts.push(("literal", final_sep));
        } else if idx < last_idx {
            parts.push(("literal", comma.clone()));
        }
    }
    Ok(parts)
}

fn month_name(lang: &str, month_1_to_12: u32, long: bool) -> &'static str {
    let idx = month_1_to_12.saturating_sub(1).min(11) as usize;
    const EN_LONG: [&str; 12] = [
        "January", "February", "March", "April", "May", "June",
        "July", "August", "September", "October", "November", "December",
    ];
    const EN_SHORT: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    const DE_LONG: [&str; 12] = [
        "Januar", "Februar", "Maerz", "April", "Mai", "Juni",
        "Juli", "August", "September", "Oktober", "November", "Dezember",
    ];
    const DE_SHORT: [&str; 12] = [
        "Jan", "Feb", "Mrz", "Apr", "Mai", "Jun", "Jul", "Aug", "Sep", "Okt", "Nov", "Dez",
    ];
    const FR_LONG: [&str; 12] = [
        "janvier", "fevrier", "mars", "avril", "mai", "juin",
        "juillet", "aout", "septembre", "octobre", "novembre", "decembre",
    ];
    const FR_SHORT: [&str; 12] = [
        "janv.", "fevr.", "mars", "avr.", "mai", "juin",
        "juil.", "aout", "sept.", "oct.", "nov.", "dec.",
    ];
    const ES_LONG: [&str; 12] = [
        "enero", "febrero", "marzo", "abril", "mayo", "junio",
        "julio", "agosto", "septiembre", "octubre", "noviembre", "diciembre",
    ];
    const ES_SHORT: [&str; 12] = [
        "ene", "feb", "mar", "abr", "may", "jun", "jul", "ago", "sep", "oct", "nov", "dic",
    ];
    match (lang, long) {
        ("de", true) => DE_LONG[idx],
        ("de", false) => DE_SHORT[idx],
        ("fr", true) => FR_LONG[idx],
        ("fr", false) => FR_SHORT[idx],
        ("es", true) => ES_LONG[idx],
        ("es", false) => ES_SHORT[idx],
        (_, true) => EN_LONG[idx],
        (_, false) => EN_SHORT[idx],
    }
}

fn date_time_format_parts(
    vm: &mut RegVm,
    oid: u32,
    args: &[JsWord],
) -> Result<Vec<(&'static str, String)>, JsTrap> {
    let ms = match args.first().copied() {
        None | Some(JsWord::UNDEFINED) => unix_epoch_ms().floor(),
        Some(w) => w
            .as_obj_id()
            .and_then(|d_oid| {
                vm.get_obj_prop_by_name(d_oid, crate::constants::webapi::KEY_DATE_MS)
                    .or_else(|| vm.get_obj_prop_by_name(d_oid, "__date_ms"))
                    .and_then(|v| v.as_f64().or_else(|| v.as_int().map(f64::from)))
            })
            .unwrap_or_else(|| vm.to_num(w)),
    };
    let Some((year, month, day, hour, min, sec, _, _)) = ms_to_utc_parts(ms) else {
        return Err(throw_range_error(vm, "Invalid time value".to_string()));
    };
    let locale = get_obj_str_prop(vm, oid, "locale").unwrap_or_else(|| "en-US".to_string());
    let lang = base_lang(&locale);
    let y_opt = get_obj_str_prop(vm, oid, KEY_INTL_OPT_DT_YEAR);
    let m_opt = get_obj_str_prop(vm, oid, KEY_INTL_OPT_DT_MONTH);
    let d_opt = get_obj_str_prop(vm, oid, KEY_INTL_OPT_DT_DAY);
    let h_opt = get_obj_str_prop(vm, oid, KEY_INTL_OPT_DT_HOUR);
    let min_opt = get_obj_str_prop(vm, oid, KEY_INTL_OPT_DT_MIN);
    let s_opt = get_obj_str_prop(vm, oid, KEY_INTL_OPT_DT_SEC);
    let h12 = vm.get_obj_prop_by_name(oid, KEY_INTL_OPT_DT_H12).map(|w| vm.is_truthy(w));

    let y_str = y_opt.as_deref().map(|opt| {
        if opt == "2-digit" { format!("{:02}", year.rem_euclid(100)) } else { format!("{year}") }
    });
    let m_str = m_opt.as_deref().map(|opt| match opt {
        "2-digit" => format!("{month:02}"),
        "short" => month_name(lang, month, false).to_string(),
        "long" => month_name(lang, month, true).to_string(),
        _ if locale == "fr-FR" || locale == "en-GB" => format!("{month:02}"),
        _ => format!("{month}"),
    });
    let d_str = d_opt.as_deref().map(|opt| {
        if opt == "2-digit" || locale == "fr-FR" || locale == "en-GB" {
            format!("{day:02}")
        } else {
            format!("{day}")
        }
    });

    let mut parts: Vec<(&'static str, String)> = Vec::new();
    let has_date = y_str.is_some() || m_str.is_some() || d_str.is_some();
    if has_date {
        let named_month = matches!(m_opt.as_deref(), Some("short" | "long"));
        if named_month {
            if let Some(m) = m_str {
                parts.push(("month", m));
            }
            if let Some(d) = d_str {
                if !parts.is_empty() {
                    parts.push(("literal", " ".to_string()));
                }
                parts.push(("day", d));
            }
            if let Some(y) = y_str {
                if !parts.is_empty() {
                    parts.push(("literal", ", ".to_string()));
                }
                parts.push(("year", y));
            }
        } else {
            let (sep, order): (&str, [&str; 3]) = match locale.as_str() {
                "de-DE" | "de" => (".", ["day", "month", "year"]),
                "fr-FR" | "fr" | "es-ES" | "es" | "en-GB" => ("/", ["day", "month", "year"]),
                "ja-JP" | "ja" => ("/", ["year", "month", "day"]),
                _ => ("/", ["month", "day", "year"]),
            };
            for field in order {
                let val = match field {
                    "year" => y_str.as_ref(),
                    "month" => m_str.as_ref(),
                    _ => d_str.as_ref(),
                };
                if let Some(v) = val {
                    if !parts.is_empty() {
                        parts.push(("literal", sep.to_string()));
                    }
                    parts.push((field, v.clone()));
                }
            }
        }
    }

    let has_time = h_opt.is_some() || min_opt.is_some() || s_opt.is_some();
    if has_time {
        if !parts.is_empty() {
            parts.push(("literal", ", ".to_string()));
        }
        let use_12 = h12.unwrap_or(locale == "en-US");
        let mut pushed_time = false;
        if let Some(ref opt) = h_opt {
            let h_disp = if use_12 {
                let rem = hour.rem_euclid(12);
                if rem == 0 { 12 } else { rem }
            } else {
                hour
            };
            let hs = if opt == "2-digit" || !use_12 {
                format!("{h_disp:02}")
            } else {
                format!("{h_disp}")
            };
            parts.push(("hour", hs));
            pushed_time = true;
        }
        if min_opt.is_some() {
            if pushed_time {
                parts.push(("literal", ":".to_string()));
            }
            parts.push(("minute", format!("{min:02}")));
            pushed_time = true;
        }
        if s_opt.is_some() {
            if pushed_time {
                parts.push(("literal", ":".to_string()));
            }
            parts.push(("second", format!("{sec:02}")));
        }
        if use_12 && h_opt.is_some() {
            parts.push(("literal", " ".to_string()));
            parts.push(("dayPeriod", if hour < 12 { "AM" } else { "PM" }.to_string()));
        }
    }
    Ok(parts)
}

fn compute_intl_parts(
    vm: &mut RegVm,
    oid: u32,
    ikind: &str,
    args: &[JsWord],
) -> Result<Vec<(&'static str, String)>, JsTrap> {
    match ikind {
        "NumberFormat" => Ok(number_format_parts(vm, oid, args)),
        "ListFormat" => list_format_parts(vm, oid, args),
        "DateTimeFormat" => date_time_format_parts(vm, oid, args),
        _ => Err(JsTrap::TypeError(format!("unknown Intl formatter {ikind}"))),
    }
}

fn build_resolved_options(vm: &mut RegVm, oid: u32, ikind: &str) -> Result<JsWord, JsTrap> {
    let out = vm.alloc_obj(None)?;
    let loc = vm
        .get_obj_prop_by_name(oid, "locale")
        .unwrap_or_else(|| vm.alloc_str("en-US".to_string()));
    vm.set_own_slot_name(out, "locale", loc)?;
    match ikind {
        "NumberFormat" => {
            let style = get_obj_str_prop(vm, oid, KEY_INTL_OPT_STYLE)
                .unwrap_or_else(|| "decimal".to_string());
            set_str_prop(vm, out, "style", &style)?;
            if let Some(cur) = get_obj_str_prop(vm, oid, KEY_INTL_OPT_CUR) {
                set_str_prop(vm, out, "currency", &cur)?;
            }
            if let Some(g) = vm.get_obj_prop_by_name(oid, KEY_INTL_OPT_GRP) {
                vm.set_own_slot_name(out, "useGrouping", g)?;
            }
            if let Some(m) = vm.get_obj_prop_by_name(oid, KEY_INTL_OPT_MIN_FD) {
                vm.set_own_slot_name(out, "minimumFractionDigits", m)?;
            }
            if let Some(m) = vm.get_obj_prop_by_name(oid, KEY_INTL_OPT_MAX_FD) {
                vm.set_own_slot_name(out, "maximumFractionDigits", m)?;
            }
        }
        "ListFormat" => {
            if let Some(t) = get_obj_str_prop(vm, oid, KEY_INTL_OPT_LF_TYPE) {
                set_str_prop(vm, out, "type", &t)?;
            }
            if let Some(s) = get_obj_str_prop(vm, oid, KEY_INTL_OPT_LF_STYLE) {
                set_str_prop(vm, out, "style", &s)?;
            }
        }
        "DateTimeFormat" => {
            set_str_prop(vm, out, "calendar", "gregory")?;
            set_str_prop(vm, out, "numberingSystem", "latn")?;
            set_str_prop(vm, out, "timeZone", "UTC")?;
            for (src_k, dst_k) in [
                (KEY_INTL_OPT_DT_YEAR, "year"),
                (KEY_INTL_OPT_DT_MONTH, "month"),
                (KEY_INTL_OPT_DT_DAY, "day"),
                (KEY_INTL_OPT_DT_HOUR, "hour"),
                (KEY_INTL_OPT_DT_MIN, "minute"),
                (KEY_INTL_OPT_DT_SEC, "second"),
            ] {
                if let Some(v) = get_obj_str_prop(vm, oid, src_k) {
                    set_str_prop(vm, out, dst_k, &v)?;
                }
            }
            if let Some(h12) = vm.get_obj_prop_by_name(oid, KEY_INTL_OPT_DT_H12) {
                vm.set_own_slot_name(out, "hour12", h12)?;
            }
        }
        _ => {}
    }
    Ok(out)
}

pub(super) fn call_intl_fmt_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let ikind = get_obj_str_prop(vm, oid, KEY_INTL_KIND).unwrap_or_default();
    match name {
        "format" => {
            let parts = compute_intl_parts(vm, oid, &ikind, args)?;
            let mut joined = String::new();
            for (_, v) in parts {
                joined.push_str(&v);
            }
            Ok(vm.alloc_str(joined))
        }
        "formatToParts" => {
            let parts = compute_intl_parts(vm, oid, &ikind, args)?;
            let mut out = Vec::with_capacity(parts.len());
            for (ty, val) in parts {
                let part = vm.alloc_obj(None)?;
                let ty_w = vm.alloc_str(ty.to_string());
                let vw = vm.alloc_str(val);
                vm.set_own_slot_name(part, "type", ty_w)?;
                vm.set_own_slot_name(part, "value", vw)?;
                out.push(part);
            }
            vm.alloc_arr(out)
        }
        "resolvedOptions" => build_resolved_options(vm, oid, &ikind),
        _ => Err(JsTrap::TypeError(format!("unknown Intl.{ikind}.{name}"))),
    }
}
