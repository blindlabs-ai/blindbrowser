//! Computed CSSStyleDeclaration initial values and style-property helpers.

use crate::constants::webapi::{KEY_ST_ELEM, KEY_ST_LAST_CSS, KEY_ST_SNAP};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

use super::webapi_events::get_obj_str_prop;
use super::webapi_fetch::ensure_global_arr_id;

pub(crate) const KEY_EMPTY_STR_WORD: &str = "\x01st_empty";
pub(crate) const KEY_ST_COMP: &str = "\x01st_c";
pub(crate) const KEY_ST_DIRTY_ARR: &str = "\x01st_dirty";
pub(crate) const KEY_ST_DIRTY_FLAG: &str = "\x01st_d";
pub(crate) const KEY_ST_PROTO_INIT: &str = "\x01st_proto_init";

/// `(kebab_name, camel_name, initial_value)` for computed `CSSStyleDeclaration`.
/// Static slice avoids `HashMap` monomorphization overhead in MUSL builds.
pub(crate) const COMPUTED_INITIAL_VALUES: &[(&str, &str, &str)] = &[
    ("transition-property", "transitionProperty", "all"),
    ("transition-duration", "transitionDuration", "0s"),
    ("transition-delay", "transitionDelay", "0s"),
    ("transition-timing-function", "transitionTimingFunction", "ease"),
    ("transition", "transition", "all 0s ease 0s"),
    ("animation-name", "animationName", "none"),
    ("animation-duration", "animationDuration", "0s"),
    ("animation-delay", "animationDelay", "0s"),
    ("animation-timing-function", "animationTimingFunction", "ease"),
    ("animation-iteration-count", "animationIterationCount", "1"),
    ("animation-direction", "animationDirection", "normal"),
    ("animation-fill-mode", "animationFillMode", "none"),
    ("animation-play-state", "animationPlayState", "running"),
    ("animation", "animation", "none 0s ease 0s 1 normal none running"),
    ("visibility", "visibility", "visible"),
    ("opacity", "opacity", "1"),
    ("display", "display", "block"),
    ("position", "position", "static"),
    ("overflow", "overflow", "visible"),
    ("overflow-x", "overflowX", "visible"),
    ("overflow-y", "overflowY", "visible"),
    ("pointer-events", "pointerEvents", "auto"),
    ("box-sizing", "boxSizing", "content-box"),
    ("transform", "transform", "none"),
    ("z-index", "zIndex", "auto"),
    ("content-visibility", "contentVisibility", "visible"),
];

pub(crate) fn computed_initial_value(prop: &str) -> Option<&'static str> {
    let trimmed = prop.trim();
    for &(kebab, camel, val) in COMPUTED_INITIAL_VALUES {
        if trimmed == kebab || trimmed == camel {
            return Some(val);
        }
    }
    None
}

pub(crate) fn is_ua_hidden_tag(tag: &str) -> bool {
    matches!(
        tag,
        "template" | "head" | "style" | "script" | "meta" | "link" | "title"
    )
}

pub(crate) fn default_display_for_tag(tag: &str) -> &'static str {
    if is_ua_hidden_tag(tag) {
        "none"
    } else if matches!(
        tag,
        "span"
            | "a"
            | "abbr"
            | "b"
            | "bdi"
            | "bdo"
            | "br"
            | "cite"
            | "code"
            | "dfn"
            | "em"
            | "i"
            | "kbd"
            | "label"
            | "mark"
            | "q"
            | "s"
            | "samp"
            | "small"
            | "strong"
            | "sub"
            | "sup"
            | "time"
            | "u"
            | "var"
            | "wbr"
    ) {
        "inline"
    } else if matches!(tag, "img" | "input" | "select" | "textarea" | "button") {
        "inline-block"
    } else {
        "block"
    }
}

/// Returns the last inline CSS declaration value for `prop_kebab` (without `!important`).
pub(crate) fn inline_style_decl_value<'a>(raw: &'a str, prop_kebab: &str) -> Option<&'a str> {
    let mut found: Option<&'a str> = None;
    for decl in raw.split(';') {
        let Some((k, v)) = decl.split_once(':') else {
            continue;
        };
        if k.trim().eq_ignore_ascii_case(prop_kebab) {
            found = Some(strip_important(v));
        }
    }
    found
}

pub(crate) fn strip_important(raw: &str) -> &str {
    let s = raw.trim();
    if let Some(idx) = s.len().checked_sub(10) {
        if let Some(tail) = s.get(idx..) {
            if tail.eq_ignore_ascii_case("!important") {
                return s.get(..idx).unwrap_or(s).trim();
            }
        }
    }
    s
}

pub(crate) fn kebab_to_camel(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut upper = false;
    for ch in s.trim().chars() {
        if ch == '-' {
            upper = !out.is_empty();
        } else if upper {
            out.push(ch.to_ascii_uppercase());
            upper = false;
        } else {
            out.push(ch);
        }
    }
    out
}

pub(crate) fn camel_to_kebab(s: &str) -> String {
    let mut out = String::with_capacity(s.len().saturating_add(4));
    for ch in s.trim().chars() {
        if ch.is_ascii_uppercase() {
            out.push('-');
            out.push(ch.to_ascii_lowercase());
        } else {
            out.push(ch);
        }
    }
    out
}

pub(crate) fn fmt_prefixed_eid_key<'a>(prefix: &[u8; 3], eid: u32, buf: &'a mut [u8; 24]) -> &'a str {
    let mut n = eid;
    let mut start = 24usize;
    for _ in 0..10 {
        start = start.saturating_sub(1);
        if let Some(slot) = buf.get_mut(start) {
            *slot = b'0' + (n % 10) as u8;
        }
        n /= 10;
        if n == 0 {
            break;
        }
    }
    if start >= 4 {
        start -= 4;
        buf[start] = 0x01;
        buf[start + 1] = prefix[0];
        buf[start + 2] = prefix[1];
        buf[start + 3] = prefix[2];
    }
    std::str::from_utf8(buf.get(start..).unwrap_or(&[])).unwrap_or("")
}

pub(crate) fn fmt_st_key(eid: u32, buf: &mut [u8; 24]) -> &str {
    fmt_prefixed_eid_key(b"st:", eid, buf)
}

pub(crate) fn fmt_cs_key(eid: u32, buf: &mut [u8; 24]) -> &str {
    fmt_prefixed_eid_key(b"cs:", eid, buf)
}

pub(crate) fn empty_str_word(vm: &mut RegVm) -> JsWord {
    let sym = vm.syms.intern(KEY_EMPTY_STR_WORD);
    if let Some(&w) = vm.globals.get(&sym) {
        return w;
    }
    let w = vm.alloc_str(String::new());
    vm.globals.insert(sym, w);
    w
}

pub(crate) fn cached_css_str_word(vm: &mut RegVm, val: &str) -> JsWord {
    if val.is_empty() {
        return empty_str_word(vm);
    }
    let key = format!("\x01cv:{val}");
    let sym = vm.syms.intern(&key);
    if let Some(&w) = vm.globals.get(&sym) {
        return w;
    }
    let w = vm.alloc_str(val.to_string());
    vm.globals.insert(sym, w);
    w
}

pub(crate) fn css_prop_from_js_name(prop: &str) -> Option<&'static str> {
    match prop {
        "color" => Some("color"),
        "backgroundColor" | "background-color" => Some("background-color"),
        _ => None,
    }
}

pub(crate) fn js_word_eq_fast(vm: &RegVm, a: JsWord, b: JsWord) -> bool {
    if a == b {
        return true;
    }
    if let (Some(sa), Some(sb)) = (a.as_str_id(), b.as_str_id()) {
        return vm.strings.get(sa as usize) == vm.strings.get(sb as usize);
    }
    false
}

pub(crate) fn js_word_to_css_str<'a>(vm: &'a RegVm, val: JsWord, tmp: &'a mut String) -> &'a str {
    if let Some(sid) = val.as_str_id() {
        vm.strings.get(sid as usize).map_or("", String::as_str)
    } else if val == JsWord::NULL || val == JsWord::UNDEFINED {
        ""
    } else {
        *tmp = vm.format_word(val);
        tmp.as_str()
    }
}

pub(crate) fn ensure_css_style_proto_defaults(vm: &mut RegVm, oid: u32) -> Result<(), JsTrap> {
    if vm
        .syms
        .get(KEY_ST_PROTO_INIT)
        .is_some_and(|s| vm.globals.contains_key(&s))
    {
        return Ok(());
    }
    let Some(poid) = vm.objects.get(oid as usize).and_then(|o| o.proto) else {
        return Ok(());
    };
    let empty_w = empty_str_word(vm);
    for &(_kebab, camel, _init) in COMPUTED_INITIAL_VALUES {
        let prop_sym = vm.syms.intern(camel);
        vm.write_obj_slot_sym_raw(poid, prop_sym, empty_w)?;
    }
    let init_sym = vm.syms.intern(KEY_ST_PROTO_INIT);
    vm.globals.insert(init_sym, JsWord::TRUE);
    Ok(())
}

pub(crate) fn clear_css_style_props(vm: &mut RegVm, oid: u32) {
    let empty_w = if is_computed_css_style_obj(vm, oid) {
        None
    } else {
        Some(empty_str_word(vm))
    };
    let syms = vm
        .objects
        .get(oid as usize)
        .map(|o| vm.shapes.prop_syms(o.shape).to_vec())
        .unwrap_or_default();
    for sym in syms {
        let key = vm.syms.resolve(sym);
        if key.starts_with('\x01') || key == "cssText" || key == "length" {
            continue;
        }
        let reset = match empty_w {
            Some(ew) if computed_initial_value(key).is_some() => ew,
            _ => JsWord::UNDEFINED,
        };
        let _ = vm.write_obj_slot_sym_raw(oid, sym, reset);
    }
}

pub(crate) fn collect_css_style_snap(vm: &RegVm, oid: u32) -> String {
    let Some(o) = vm.objects.get(oid as usize) else {
        return String::new();
    };
    let syms = vm.shapes.prop_syms(o.shape);
    let mut parts = Vec::new();
    for (idx, &sym) in syms.iter().enumerate() {
        let key = vm.syms.resolve(sym);
        if key.starts_with('\x01') || key == "cssText" || key == "length" {
            continue;
        }
        let Some(&val_w) = o.slots.get(idx) else { continue };
        if val_w == JsWord::UNDEFINED || val_w == JsWord::NULL {
            continue;
        }
        let val = vm.format_word(val_w);
        let trimmed = val.trim();
        if !trimmed.is_empty() {
            parts.push(format!("{}: {};", camel_to_kebab(key), trimmed));
        }
    }
    parts.join(" ")
}

pub(crate) fn apply_css_text_props(vm: &mut RegVm, obj: JsWord, raw: &str) -> Result<(), JsTrap> {
    let Some(oid) = obj.as_obj_id() else {
        return Ok(());
    };
    for decl in raw.split(';') {
        if let Some((k, v)) = decl.split_once(':') {
            let camel = kebab_to_camel(k);
            if !camel.is_empty() && !camel.starts_with('\x01') {
                let vw = vm.alloc_str(v.trim().to_string());
                let sym = vm.syms.intern(&camel);
                vm.write_obj_slot_sym_raw(oid, sym, vw)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn populate_computed_style_obj(
    vm: &mut RegVm,
    obj: JsWord,
    oid: u32,
    eid: u32,
    doc: Option<&Document>,
) -> Result<(), JsTrap> {
    clear_css_style_props(vm, oid);
    let elem_sym = vm.sym_st_elem;
    vm.write_obj_slot_sym_raw(oid, elem_sym, JsWord::from_elem_id(eid))?;
    let comp_sym = vm.syms.intern(KEY_ST_COMP);
    vm.has_computed_css = true;
    vm.sym_st_comp = Some(comp_sym);
    vm.write_obj_slot_sym_raw(oid, comp_sym, JsWord::TRUE)?;
    for &(_kebab, camel, init_val) in COMPUTED_INITIAL_VALUES {
        let val = if camel == "display" {
            doc.and_then(|d| d.element(eid as usize))
                .map_or(init_val, |e| {
                    if doc.is_some_and(|d| d.has_attr(eid as usize, "hidden")) {
                        "none"
                    } else {
                        default_display_for_tag(&e.tag)
                    }
                })
        } else {
            init_val
        };
        let vw = cached_css_str_word(vm, val);
        let sym = vm.syms.intern(camel);
        vm.write_obj_slot_sym_raw(oid, sym, vw)?;
    }
    if let Some(raw_css) = doc
        .and_then(|d| d.get_attr(eid as usize, "style"))
        .map(str::to_string)
    {
        if !raw_css.is_empty() {
            apply_css_text_props(vm, obj, &raw_css)?;
        }
    }
    // Overlay unsynced inline el.style mutations so getComputedStyle sees them immediately.
    let mut buf = [0u8; 24];
    let st_key = fmt_st_key(eid, &mut buf);
    let cached_st_oid = vm
        .syms
        .get(st_key)
        .and_then(|s| vm.globals.get(&s))
        .and_then(|w| w.as_obj_id());
    if let Some(st_oid) = cached_st_oid {
        let is_dirty = vm.get_obj_slot_sym(st_oid, vm.sym_st_dirty) == Some(JsWord::TRUE);
        let pairs: Vec<(crate::nanbox::SymId, JsWord)> = vm
            .objects
            .get(st_oid as usize)
            .map(|o| {
                vm.shapes
                    .prop_syms(o.shape)
                    .iter()
                    .enumerate()
                    .filter_map(|(i, &s)| o.slots.get(i).copied().map(|w| (s, w)))
                    .collect()
            })
            .unwrap_or_default();
        for (sym, val_w) in pairs {
            let key = vm.syms.resolve(sym).to_string();
            if key.starts_with('\x01') || key == "cssText" || key == "length" {
                continue;
            }
            let mut tmp = String::new();
            let s = js_word_to_css_str(vm, val_w, &mut tmp);
            if !s.trim().is_empty() {
                vm.write_obj_slot_sym_raw(oid, sym, val_w)?;
            } else if is_dirty {
                let reset = computed_initial_value(&key)
                    .map(|v| {
                        if key == "display" {
                            doc.and_then(|d| d.element(eid as usize))
                                .map_or(v, |e| default_display_for_tag(&e.tag))
                        } else {
                            v
                        }
                    })
                    .map_or(JsWord::UNDEFINED, |v| cached_css_str_word(vm, v));
                vm.write_obj_slot_sym_raw(oid, sym, reset)?;
            }
        }
    }
    Ok(())
}

pub(crate) fn is_computed_css_style_obj(vm: &RegVm, oid: u32) -> bool {
    if !vm.has_computed_css {
        return false;
    }
    vm.sym_st_comp
        .and_then(|s| vm.get_obj_slot_sym(oid, s))
        == Some(JsWord::TRUE)
}

pub(crate) fn mark_css_style_dirty(vm: &mut RegVm, oid: u32) -> Result<(), JsTrap> {
    let flag_sym = vm.sym_st_dirty;
    if vm.get_obj_slot_sym(oid, flag_sym) == Some(JsWord::TRUE) {
        return Ok(());
    }
    vm.write_obj_slot_sym_raw(oid, flag_sym, JsWord::TRUE)?;
    let arr_id = ensure_global_arr_id(vm, KEY_ST_DIRTY_ARR)?;
    if let Some(arr) = vm.arrays.get_mut(arr_id as usize) {
        arr.push(JsWord::from_obj_id(oid));
    }
    Ok(())
}

pub(crate) fn read_css_style_text_inner(vm: &mut RegVm, oid: u32) -> JsWord {
    let is_dirty = vm.get_obj_slot_sym(oid, vm.sym_st_dirty) == Some(JsWord::TRUE);
    if is_dirty {
        let last_css = get_obj_str_prop(vm, oid, KEY_ST_LAST_CSS).unwrap_or_default();
        if let Some(cur_w) = vm.get_obj_prop_by_name(oid, "cssText") {
            let cur_s = cur_w
                .as_str_id()
                .and_then(|sid| vm.strings.get(sid as usize))
                .map(String::as_str)
                .unwrap_or("");
            if cur_s != last_css {
                return cur_w;
            }
        }
    }
    vm.alloc_str(collect_css_style_snap(vm, oid))
}

pub(crate) fn sync_css_style_obj_from_doc(
    vm: &mut RegVm,
    obj: JsWord,
    oid: u32,
    eid: u32,
    doc: Option<&Document>,
    clear_dirty: bool,
) -> Result<(), JsTrap> {
    let raw_css = doc
        .and_then(|d| d.get_attr(eid as usize, "style"))
        .unwrap_or("")
        .to_string();
    let raw_w = if raw_css.is_empty() {
        empty_str_word(vm)
    } else {
        vm.alloc_str(raw_css.clone())
    };
    let css_sym = vm.syms.intern("cssText");
    vm.write_obj_slot_sym_raw(oid, css_sym, raw_w)?;
    if !raw_css.is_empty() {
        apply_css_text_props(vm, obj, &raw_css)?;
    }
    let snap_w = if raw_css.is_empty() {
        raw_w
    } else {
        vm.alloc_str(collect_css_style_snap(vm, oid))
    };
    let last_sym = vm.syms.intern(KEY_ST_LAST_CSS);
    let snap_sym = vm.syms.intern(KEY_ST_SNAP);
    vm.write_obj_slot_sym_raw(oid, last_sym, raw_w)?;
    vm.write_obj_slot_sym_raw(oid, snap_sym, snap_w)?;
    if clear_dirty {
        let dirty_sym = vm.syms.intern(KEY_ST_DIRTY_FLAG);
        vm.write_obj_slot_sym_raw(oid, dirty_sym, JsWord::FALSE)?;
    }
    Ok(())
}

pub(crate) fn sync_dirty_css_styles_inner(vm: &mut RegVm, doc: &mut Document) -> Result<(), JsTrap> {
    let Some(aid) = vm
        .syms
        .get(KEY_ST_DIRTY_ARR)
        .and_then(|s| vm.globals.get(&s))
        .and_then(|w| w.as_arr_id())
    else {
        return Ok(());
    };
    let items = match vm.arrays.get_mut(aid as usize) {
        Some(arr) if !arr.is_empty() => std::mem::take(arr),
        _ => return Ok(()),
    };
    let flag_sym = vm.syms.intern(KEY_ST_DIRTY_FLAG);
    let last_sym = vm.syms.intern(KEY_ST_LAST_CSS);
    let snap_sym = vm.syms.intern(KEY_ST_SNAP);
    let css_sym = vm.syms.intern("cssText");
    for st_w in items {
        let Some(oid) = st_w.as_obj_id() else { continue };
        let _ = vm.write_obj_slot_sym_raw(oid, flag_sym, JsWord::FALSE);
        let Some(eid) = vm.get_obj_prop_by_name(oid, KEY_ST_ELEM).and_then(|w| w.as_elem_id()) else {
            continue;
        };
        let last_css = get_obj_str_prop(vm, oid, KEY_ST_LAST_CSS).unwrap_or_default();
        let last_snap = get_obj_str_prop(vm, oid, KEY_ST_SNAP).unwrap_or_default();
        let cur_css = get_obj_str_prop(vm, oid, "cssText").unwrap_or_default();
        if cur_css != last_css {
            let _ = doc.set_attr(eid as usize, "style", &cur_css);
            apply_css_text_props(vm, st_w, &cur_css)?;
            let next_snap = collect_css_style_snap(vm, oid);
            let css_w = vm.alloc_str(cur_css);
            let snap_w = vm.alloc_str(next_snap);
            vm.write_obj_slot_sym_raw(oid, last_sym, css_w)?;
            vm.write_obj_slot_sym_raw(oid, snap_sym, snap_w)?;
        } else {
            let cur_snap = collect_css_style_snap(vm, oid);
            if cur_snap != last_snap {
                let _ = doc.set_attr(eid as usize, "style", &cur_snap);
                let css_w = vm.alloc_str(cur_snap);
                vm.write_obj_slot_sym_raw(oid, css_sym, css_w)?;
                vm.write_obj_slot_sym_raw(oid, last_sym, css_w)?;
                vm.write_obj_slot_sym_raw(oid, snap_sym, css_w)?;
            }
        }
    }
    Ok(())
}

/// Reads an effective inline or JS-mutated style declaration for `checkVisibility`.
pub(crate) fn read_elem_inline_style_prop(
    vm: &RegVm,
    d: &Document,
    id: usize,
    kebab: &str,
    camel: &str,
) -> Option<String> {
    let mut buf = [0u8; 24];
    let st_key = fmt_st_key(id as u32, &mut buf);
    if let Some(st_oid) = vm
        .syms
        .get(st_key)
        .and_then(|s| vm.globals.get(&s))
        .and_then(|w| w.as_obj_id())
    {
        if let Some(w) = vm.get_obj_prop_by_name(st_oid, camel) {
            let mut tmp = String::new();
            let s = js_word_to_css_str(vm, w, &mut tmp);
            let stripped = strip_important(s);
            if !stripped.is_empty() {
                return Some(stripped.to_string());
            }
            if vm.get_obj_slot_sym(st_oid, vm.sym_st_dirty) == Some(JsWord::TRUE) {
                return None;
            }
        }
    }
    d.get_attr(id, "style")
        .and_then(|st| inline_style_decl_value(st, kebab))
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}
