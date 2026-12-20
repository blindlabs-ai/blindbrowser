//! WHATWG HTML Sec 4.10.21 Constraint Validation API and `ElementInternals` validity helpers.

use crate::constants::vm_sentinels::MAX_DOM_NODES;
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

use super::webapi_events::alloc_web_obj;
use super::webapi_platform::{set_obj_props, set_uniform_prop};

const KEY_CUSTOM_VALIDITY: &str = "\x01cval";
const MAX_ANCESTOR_HOPS: usize = 512;

const BIT_VALUE_MISSING: u16 = 1 << 0;
const BIT_TYPE_MISMATCH: u16 = 1 << 1;
const BIT_TOO_LONG: u16 = 1 << 3;
const BIT_TOO_SHORT: u16 = 1 << 4;
const BIT_RANGE_UNDERFLOW: u16 = 1 << 5;
const BIT_RANGE_OVERFLOW: u16 = 1 << 6;
const BIT_BAD_INPUT: u16 = 1 << 8;
const BIT_CUSTOM_ERROR: u16 = 1 << 9;

const VALIDITY_FLAG_KEYS: &[&str] = &[
    "valueMissing",
    "typeMismatch",
    "patternMismatch",
    "tooLong",
    "tooShort",
    "rangeUnderflow",
    "rangeOverflow",
    "stepMismatch",
    "badInput",
    "customError",
];

struct ElemValidity {
    will_validate: bool,
    mask: u16,
    is_url: bool,
    custom_msg: String,
}

/// Returns `true` if `tag` exposes the WHATWG Constraint Validation API properties.
pub(crate) fn is_validity_control_tag(tag: &str) -> bool {
    matches!(
        tag,
        "input" | "select" | "textarea" | "button" | "fieldset" | "object" | "output"
    )
}

/// Returns `true` if element `id` exposes `validity`, `willValidate`, and `validationMessage`.
pub(crate) fn is_validity_elem(d: &Document, id: usize) -> bool {
    d.element(id).is_some_and(|e| is_validity_control_tag(e.tag.as_str()))
}

fn read_expando_str<'a>(vm: &'a RegVm, eid: u32, key: &str) -> Option<&'a str> {
    vm.syms
        .get(key)
        .and_then(|sym| vm.get_elem_expando(eid, sym))
        .and_then(|w| w.as_str_id())
        .and_then(|sid| vm.strings.get(sid as usize).map(String::as_str))
}

fn read_custom_msg(vm: &RegVm, eid: u32) -> String {
    read_expando_str(vm, eid, KEY_CUSTOM_VALIDITY)
        .unwrap_or("")
        .to_string()
}

fn read_control_type<'a>(vm: &'a RegVm, d: &'a Document, id: usize, default: &'a str) -> &'a str {
    if let Some(s) = read_expando_str(vm, id as u32, "type") {
        let t = s.trim();
        if !t.is_empty() {
            return t;
        }
    }
    d.get_attr(id, "type").map(str::trim).filter(|t| !t.is_empty()).unwrap_or(default)
}

fn has_control_bool(vm: &RegVm, d: &Document, id: usize, attr: &str, prop: &str) -> bool {
    if let Some(w) = vm.syms.get(prop).and_then(|s| vm.get_elem_expando(id as u32, s)) {
        return vm.is_truthy(w);
    }
    d.has_attr(id, attr)
}

fn read_control_f64(vm: &RegVm, d: &Document, id: usize, attr: &str) -> Option<f64> {
    if let Some(w) = vm.syms.get(attr).and_then(|s| vm.get_elem_expando(id as u32, s)) {
        if let Some(sid) = w.as_str_id() {
            return vm.strings.get(sid as usize).and_then(|s| parse_finite_f64(s));
        }
        return Some(vm.to_num(w)).filter(|v| v.is_finite());
    }
    d.get_attr(id, attr).and_then(parse_finite_f64)
}

fn read_control_pos_usize(
    vm: &RegVm,
    d: &Document,
    id: usize,
    attr: &str,
    prop: &str,
) -> Option<usize> {
    if let Some(w) = vm.syms.get(prop).and_then(|s| vm.get_elem_expando(id as u32, s)) {
        if let Some(sid) = w.as_str_id() {
            return vm.strings.get(sid as usize).and_then(|s| parse_pos_usize(s));
        }
        let n = vm.to_num(w);
        if n.is_finite() && n >= 1.0 {
            return Some(n.trunc() as usize);
        }
        return None;
    }
    d.get_attr(id, attr).and_then(parse_pos_usize)
}

fn is_disabled_by_fieldset(d: &Document, id: usize) -> bool {
    let mut prev = id;
    let mut cur = d.node(id).and_then(|n| n.parent);
    for _ in 0..MAX_ANCESTOR_HOPS {
        let Some(nid) = cur else { break };
        if d.element(nid).is_some_and(|e| e.tag == "fieldset") && d.has_attr(nid, "disabled") {
            let first_legend = d.node(nid).and_then(|n| {
                n.children
                    .iter()
                    .copied()
                    .find(|&cid| d.element(cid).is_some_and(|e| e.tag == "legend"))
            });
            if first_legend != Some(prev) {
                return true;
            }
        }
        prev = nid;
        cur = d.node(nid).and_then(|n| n.parent);
    }
    false
}

fn is_disabled_control(vm: &RegVm, d: &Document, id: usize) -> bool {
    has_control_bool(vm, d, id, "disabled", "disabled") || is_disabled_by_fieldset(d, id)
}

fn has_datalist_ancestor(d: &Document, id: usize) -> bool {
    let mut cur = d.node(id).and_then(|n| n.parent);
    for _ in 0..MAX_ANCESTOR_HOPS {
        let Some(nid) = cur else { break };
        if d.element(nid).is_some_and(|e| e.tag == "datalist") {
            return true;
        }
        cur = d.node(nid).and_then(|n| n.parent);
    }
    false
}

fn is_will_validate(vm: &RegVm, d: &Document, id: usize) -> bool {
    let Some(el) = d.element(id) else {
        return false;
    };
    let tag = el.tag.as_str();
    match tag {
        "input" => {
            if is_disabled_control(vm, d, id)
                || has_control_bool(vm, d, id, "readonly", "readOnly")
                || has_datalist_ancestor(d, id)
            {
                return false;
            }
            let ty = read_control_type(vm, d, id, "text");
            !(ty.eq_ignore_ascii_case("hidden")
                || ty.eq_ignore_ascii_case("reset")
                || ty.eq_ignore_ascii_case("button"))
        }
        "button" => {
            if is_disabled_control(vm, d, id) || has_datalist_ancestor(d, id) {
                return false;
            }
            let ty = read_control_type(vm, d, id, "submit");
            !(ty.eq_ignore_ascii_case("button") || ty.eq_ignore_ascii_case("reset"))
        }
        "select" => !is_disabled_control(vm, d, id) && !has_datalist_ancestor(d, id),
        "textarea" => {
            !is_disabled_control(vm, d, id)
                && !has_control_bool(vm, d, id, "readonly", "readOnly")
                && !has_datalist_ancestor(d, id)
        }
        _ => false,
    }
}

fn is_valid_email_value(val: &str) -> bool {
    if val.is_empty() || val.bytes().any(|b| b.is_ascii_whitespace()) {
        return false;
    }
    let Some((local, domain)) = val.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !domain.contains('@')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !domain.contains("..")
}

fn is_valid_url_value(val: &str) -> bool {
    if val.is_empty() || val.bytes().any(|b| b.is_ascii_whitespace()) {
        return false;
    }
    let Some((scheme, rest)) = val.split_once(':') else {
        return false;
    };
    let mut sb = scheme.bytes();
    if !sb.next().is_some_and(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    if !sb.all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'.' | b'-')) {
        return false;
    }
    if rest.is_empty() {
        return false;
    }
    if scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https") {
        return rest.strip_prefix("//").is_some_and(|after| !after.is_empty());
    }
    true
}

fn parse_finite_f64(s: &str) -> Option<f64> {
    let t = s.trim();
    if t.is_empty() {
        return None;
    }
    t.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn parse_pos_usize(s: &str) -> Option<usize> {
    let t = s.trim();
    if t.is_empty() || !t.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    t.parse::<usize>().ok().filter(|&n| n > 0)
}

fn compute_elem_validity(vm: &RegVm, d: &Document, id: usize) -> ElemValidity {
    let will_validate = is_will_validate(vm, d, id);
    if !will_validate {
        return ElemValidity {
            will_validate: false,
            mask: 0,
            is_url: false,
            custom_msg: String::new(),
        };
    }
    let Some(el) = d.element(id) else {
        return ElemValidity {
            will_validate: false,
            mask: 0,
            is_url: false,
            custom_msg: String::new(),
        };
    };
    let tag = el.tag.as_str();
    let val = d.get_value(id).unwrap_or("");
    let ty = if tag == "input" {
        read_control_type(vm, d, id, "text")
    } else {
        ""
    };
    let is_email = tag == "input" && ty.eq_ignore_ascii_case("email");
    let is_url = tag == "input" && ty.eq_ignore_ascii_case("url");
    let is_number = tag == "input" && ty.eq_ignore_ascii_case("number");
    let is_range = tag == "input" && ty.eq_ignore_ascii_case("range");
    let is_checkable = tag == "input"
        && (ty.eq_ignore_ascii_case("checkbox") || ty.eq_ignore_ascii_case("radio"));

    let mut mask: u16 = 0;
    let custom_msg = read_custom_msg(vm, id as u32);
    if !custom_msg.is_empty() {
        mask |= BIT_CUSTOM_ERROR;
    }
    if matches!(tag, "input" | "select" | "textarea")
        && has_control_bool(vm, d, id, "required", "required")
    {
        let missing = if is_checkable {
            !d.has_attr(id, "checked")
        } else {
            val.is_empty()
        };
        if missing {
            mask |= BIT_VALUE_MISSING;
        }
    }
    if !val.is_empty() {
        if is_email && !is_valid_email_value(val) {
            mask |= BIT_TYPE_MISMATCH;
        }
        if is_url && !is_valid_url_value(val) {
            mask |= BIT_TYPE_MISMATCH;
        }
        if is_number || is_range {
            match parse_finite_f64(val) {
                Some(num) => {
                    if let Some(min_v) = read_control_f64(vm, d, id, "min") {
                        if num < min_v {
                            mask |= BIT_RANGE_UNDERFLOW;
                        }
                    }
                    if let Some(max_v) = read_control_f64(vm, d, id, "max") {
                        if num > max_v {
                            mask |= BIT_RANGE_OVERFLOW;
                        }
                    }
                }
                None if is_number => {
                    mask |= BIT_BAD_INPUT;
                }
                None => {}
            }
        }
        if matches!(tag, "input" | "textarea") {
            let len = val.encode_utf16().count();
            if let Some(min_len) = read_control_pos_usize(vm, d, id, "minlength", "minLength") {
                if len < min_len {
                    mask |= BIT_TOO_SHORT;
                }
            }
            if let Some(max_len) = read_control_pos_usize(vm, d, id, "maxlength", "maxLength") {
                if len > max_len {
                    mask |= BIT_TOO_LONG;
                }
            }
        }
    }
    ElemValidity {
        will_validate: true,
        mask,
        is_url,
        custom_msg,
    }
}

fn validation_message(state: &ElemValidity) -> String {
    if !state.will_validate || state.mask == 0 {
        return String::new();
    }
    if (state.mask & BIT_CUSTOM_ERROR) != 0 {
        return state.custom_msg.clone();
    }
    let msg = if (state.mask & BIT_VALUE_MISSING) != 0 {
        "Please fill out this field."
    } else if (state.mask & BIT_TYPE_MISMATCH) != 0 {
        if state.is_url {
            "Please enter a URL."
        } else {
            "Please enter an email address."
        }
    } else if (state.mask & BIT_BAD_INPUT) != 0 {
        "Please enter a number."
    } else if (state.mask & BIT_TOO_SHORT) != 0 {
        "Please lengthen this text."
    } else if (state.mask & BIT_TOO_LONG) != 0 {
        "Please shorten this text."
    } else if (state.mask & BIT_RANGE_UNDERFLOW) != 0 {
        "Value must be greater than or equal to the minimum."
    } else if (state.mask & BIT_RANGE_OVERFLOW) != 0 {
        "Value must be less than or equal to the maximum."
    } else {
        "Please match the requested format."
    };
    msg.to_string()
}

fn alloc_validity_state_mask(vm: &mut RegVm, mask: u16) -> Result<JsWord, JsTrap> {
    let validity = alloc_web_obj(vm, "ValidityState", "ValidityState")?;
    set_uniform_prop(vm, validity, VALIDITY_FLAG_KEYS, JsWord::FALSE)?;
    for (idx, &key) in VALIDITY_FLAG_KEYS.iter().enumerate() {
        if (mask & (1u16 << idx)) != 0 {
            vm.set_own_slot_name(validity, key, JsWord::TRUE)?;
        }
    }
    vm.set_own_slot_name(validity, "valid", JsWord::from_bool(mask == 0))?;
    Ok(validity)
}

/// Allocates a branded WHATWG `ValidityState` platform object.
pub(super) fn alloc_validity_state(
    vm: &mut RegVm,
    value_missing: bool,
) -> Result<JsWord, JsTrap> {
    alloc_validity_state_mask(vm, if value_missing { BIT_VALUE_MISSING } else { 0 })
}

/// Builds a branded WHATWG `ValidityState` reflecting constraint state of element `id`.
pub(super) fn build_elem_validity_state(
    vm: &mut RegVm,
    d: &Document,
    id: usize,
) -> Result<JsWord, JsTrap> {
    let state = compute_elem_validity(vm, d, id);
    alloc_validity_state_mask(vm, state.mask)
}

/// Projects `validity`, `willValidate`, and `validationMessage` for form control element `id`.
pub(super) fn proj_elem_validity_prop(
    vm: &mut RegVm,
    d: &Document,
    id: usize,
    name: &str,
) -> Result<JsWord, JsTrap> {
    if name == "validity" {
        return build_elem_validity_state(vm, d, id);
    }
    let state = compute_elem_validity(vm, d, id);
    match name {
        "willValidate" => Ok(JsWord::from_bool(state.will_validate)),
        "validationMessage" => Ok(vm.alloc_str(validation_message(&state))),
        _ => Ok(JsWord::UNDEFINED),
    }
}

fn check_form_validity(vm: &RegVm, d: &Document, form_id: usize) -> bool {
    let Some(root_children) = d.node(form_id).map(|n| &n.children) else {
        return true;
    };
    let mut stack: Vec<usize> = root_children.iter().rev().copied().collect();
    for _ in 0..MAX_DOM_NODES {
        let Some(cid) = stack.pop() else { break };
        if is_validity_elem(d, cid) {
            let state = compute_elem_validity(vm, d, cid);
            if state.will_validate && state.mask != 0 {
                return false;
            }
        }
        if let Some(node) = d.node(cid) {
            for &grand in node.children.iter().rev() {
                stack.push(grand);
            }
        }
    }
    true
}

/// Dispatches `checkValidity`, `reportValidity`, and `setCustomValidity` on form and controls.
pub(crate) fn call_elem_validity_method(
    vm: &mut RegVm,
    eid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let id = eid as usize;
    match name {
        "setCustomValidity" => {
            let msg = match args.first().copied() {
                Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                None => String::new(),
            };
            let ok = vm.with_doc_ref(doc.as_deref(), |_vm, d| Ok(is_validity_elem(d, id)))?;
            if !ok {
                return Err(JsTrap::TypeError(format!("unknown Element.{name}")));
            }
            let mw = vm.alloc_str(msg);
            vm.set_elem_expando_by_name(eid, KEY_CUSTOM_VALIDITY, mw)?;
            Ok(JsWord::UNDEFINED)
        }
        "checkValidity" | "reportValidity" => vm.with_doc_ref(doc.as_deref(), |vm, d| {
            let tag = d.element(id).map(|e| e.tag.as_str());
            if tag == Some("form") {
                return Ok(JsWord::from_bool(check_form_validity(vm, d, id)));
            }
            if tag.is_some_and(is_validity_control_tag) {
                let state = compute_elem_validity(vm, d, id);
                return Ok(JsWord::from_bool(!state.will_validate || state.mask == 0));
            }
            Err(JsTrap::TypeError(format!("unknown Element.{name}")))
        }),
        _ => Err(JsTrap::TypeError(format!("unknown Element.{name}"))),
    }
}

/// Builds a WHATWG `ElementInternals` instance attached to a live or detached element.
pub(super) fn alloc_element_internals(
    vm: &mut RegVm,
    shadow_root: JsWord,
    form: JsWord,
) -> Result<JsWord, JsTrap> {
    let ei = alloc_web_obj(vm, "ElementInternals", "ElementInternals")?;
    let validity = alloc_validity_state(vm, false)?;
    vm.check_heap()?;
    let sid = vm.sets.len() as u32;
    vm.sets.push(Vec::new());
    let states = JsWord::from_set_id(sid);
    let empty_w = vm.alloc_str(String::new());
    let labels = super::webapi_dom_idl_ext::make_node_list(vm, Vec::new())?;
    set_obj_props(vm, ei, &[
        ("shadowRoot", shadow_root), ("form", form), ("states", states), ("role", JsWord::NULL),
        ("validity", validity), ("validationMessage", empty_w),
        ("willValidate", JsWord::FALSE), ("labels", labels),
    ])
}

/// Dispatches `ElementInternals` prototype methods (`setFormValue`, `setValidity`, etc.).
pub(super) fn call_element_internals_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    match name {
        "setFormValue" => {
            let val = args.first().copied().unwrap_or(JsWord::NULL);
            let state = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            vm.set_own_slot_name(recv, "\x01ei_form_value", val)?;
            vm.set_own_slot_name(recv, "\x01ei_form_state", state)?;
            Ok(JsWord::UNDEFINED)
        }
        "setValidity" => {
            let flags_oid = args.first().and_then(|w| w.as_obj_id());
            let mut mask: u16 = 0;
            for (idx, &key) in VALIDITY_FLAG_KEYS.iter().enumerate() {
                let on = flags_oid
                    .and_then(|fo| vm.get_obj_prop_by_name(fo, key))
                    .is_some_and(|w| vm.is_truthy(w));
                if on {
                    mask |= 1u16 << idx;
                }
            }
            let msg = args
                .get(1)
                .copied()
                .filter(|w| !w.is_nullish())
                .map(|w| vm.format_word(w))
                .unwrap_or_default();
            if mask != 0 && msg.is_empty() {
                return Err(JsTrap::TypeError(
                    "ElementInternals.setValidity requires message when invalid".to_string(),
                ));
            }
            if let Some(val_obj) = vm.get_obj_prop_by_name(oid, "validity") {
                for (idx, &key) in VALIDITY_FLAG_KEYS.iter().enumerate() {
                    let on = (mask & (1u16 << idx)) != 0;
                    vm.set_own_slot_name(val_obj, key, JsWord::from_bool(on))?;
                }
                vm.set_own_slot_name(val_obj, "valid", JsWord::from_bool(mask == 0))?;
            }
            let mw = vm.alloc_str(if mask != 0 { msg } else { String::new() });
            vm.set_own_slot_name(recv, "validationMessage", mw)?;
            Ok(JsWord::UNDEFINED)
        }
        "checkValidity" | "reportValidity" => {
            let valid = vm
                .get_obj_prop_by_name(oid, "validity")
                .and_then(|w| w.as_obj_id())
                .and_then(|vo| vm.get_obj_prop_by_name(vo, "valid"))
                .is_none_or(|w| vm.is_truthy(w));
            Ok(JsWord::from_bool(valid))
        }
        _ => Err(JsTrap::TypeError(format!("unknown ElementInternals.{name}"))),
    }
}
