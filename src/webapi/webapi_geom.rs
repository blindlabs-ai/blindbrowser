//! Geometry and selection APIs: DOMRectReadOnly, DOMRect, DOMMatrixReadOnly, DOMMatrix, Range.

use super::reg_webapi::alloc_web_obj;
use super::webapi_platform::{init_tagged_obj, init_tagged_props, set_uniform_prop};
use crate::constants::vm_sentinels::MAX_DOM_NODES;
use crate::constants::webapi::RANGE_KEYS;
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

fn set_dom_rect_fields(vm: &mut RegVm, obj: JsWord, x: f64, y: f64, w: f64, h: f64) -> Result<(), JsTrap> {
    for (k, v) in [
        ("x", x),
        ("y", y),
        ("width", w),
        ("height", h),
        ("top", y),
        ("left", x),
        ("right", x + w),
        ("bottom", y + h),
    ] {
        vm.set_own_slot_name(obj, k, JsWord::from_f64(v))?;
    }
    Ok(())
}

pub(super) fn make_dom_rect_obj(vm: &mut RegVm, x: f64, y: f64, w: f64, h: f64) -> Result<JsWord, JsTrap> {
    let r = vm.alloc_obj(None)?;
    set_dom_rect_fields(vm, r, x, y, w, h)?;
    Ok(r)
}

fn word_to_rect_dim(vm: &RegVm, w: Option<JsWord>) -> f64 {
    w.filter(|&x| x != JsWord::UNDEFINED).map_or(0.0, |x| vm.to_num(x))
}

pub(super) fn init_dom_rect_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    init_tagged_obj(vm, inst, "DOMRect")?;
    set_dom_rect_fields(
        vm,
        inst,
        word_to_rect_dim(vm, args.first().copied()),
        word_to_rect_dim(vm, args.get(1).copied()),
        word_to_rect_dim(vm, args.get(2).copied()),
        word_to_rect_dim(vm, args.get(3).copied()),
    )?;
    Ok(inst)
}

pub(super) fn make_dom_rect_from_obj(vm: &mut RegVm, arg: Option<JsWord>) -> Result<JsWord, JsTrap> {
    let oid = arg.and_then(|w| w.as_obj_id());
    let [x, y, w, h] = ["x", "y", "width", "height"].map(|k| {
        word_to_rect_dim(vm, oid.and_then(|o| vm.get_obj_prop_by_name(o, k)))
    });
    let obj = alloc_web_obj(vm, "DOMRect", "DOMRect")?;
    set_dom_rect_fields(vm, obj, x, y, w, h)?;
    Ok(obj)
}

pub(super) fn call_dom_rect_method(
    vm: &mut RegVm,
    _recv: JsWord,
    oid: u32,
    name: &str,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if name != "toJSON" {
        return Err(JsTrap::TypeError(format!("unknown DOMRect.{name}")));
    }
    let g = |k: &str| vm.get_obj_prop_by_name(oid, k).map_or(0.0, |w| vm.to_num(w));
    make_dom_rect_obj(vm, g("x"), g("y"), g("width"), g("height"))
}

pub(super) fn init_dom_matrix_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let mut vals = [1.0f64, 0.0, 0.0, 1.0, 0.0, 0.0];
    if let Some(aid) = args.first().and_then(|w| w.as_arr_id()) {
        if let Some(arr) = vm.arrays.get(aid as usize) {
            if arr.len() >= 6 {
                for i in 0..6 {
                    vals[i] = vm.to_num(arr[i]);
                }
            }
        }
    }
    init_tagged_obj(vm, inst, "DOMMatrix")?;
    for (k, v) in [
        ("a", vals[0]),
        ("b", vals[1]),
        ("c", vals[2]),
        ("d", vals[3]),
        ("e", vals[4]),
        ("f", vals[5]),
        ("m11", vals[0]),
        ("m12", vals[1]),
        ("m21", vals[2]),
        ("m22", vals[3]),
        ("m41", vals[4]),
        ("m42", vals[5]),
        ("m33", 1.0),
        ("m44", 1.0),
    ] {
        vm.set_own_slot_name(inst, k, JsWord::from_f64(v))?;
    }
    let is_id = (vals[0] - 1.0).abs() < 1e-12
        && vals[1].abs() < 1e-12
        && vals[2].abs() < 1e-12
        && (vals[3] - 1.0).abs() < 1e-12
        && vals[4].abs() < 1e-12
        && vals[5].abs() < 1e-12;
    vm.set_own_slot_name(inst, "is2D", JsWord::TRUE)?;
    vm.set_own_slot_name(inst, "isIdentity", JsWord::from_bool(is_id))?;
    Ok(inst)
}

pub(super) fn make_dom_matrix_from_arg(vm: &mut RegVm, arg: Option<JsWord>) -> Result<JsWord, JsTrap> {
    let inst = alloc_web_obj(vm, "DOMMatrix", "DOMMatrix")?;
    let args = arg.map_or_else(Vec::new, |w| vec![w]);
    init_dom_matrix_obj(vm, inst, &args, None)
}

const RANGE_SLOT_KEYS: &[(&str, &str)] = &[
    ("startContainer", "\x01rng_startContainer"),
    ("endContainer", "\x01rng_endContainer"),
    ("commonAncestorContainer", "\x01rng_commonAncestorContainer"),
    ("startOffset", "\x01rng_startOffset"),
    ("endOffset", "\x01rng_endOffset"),
    ("collapsed", "\x01rng_collapsed"),
];

pub(super) fn range_slot_key(prop: &str) -> Option<&'static str> {
    RANGE_SLOT_KEYS.iter().find(|&&(k, _)| k == prop).map(|&(_, v)| v)
}

fn set_range_slot(vm: &mut RegVm, obj: JsWord, prop: &str, val: JsWord) -> Result<(), JsTrap> {
    let key = range_slot_key(prop).unwrap_or(prop);
    vm.set_own_slot_name(obj, key, val)
}

pub(super) fn get_range_slot(vm: &RegVm, oid: u32, prop: &str) -> Option<JsWord> {
    range_slot_key(prop)
        .and_then(|k| vm.get_obj_prop_by_name(oid, k))
        .or_else(|| vm.get_obj_prop_by_name(oid, prop))
}

pub(super) fn init_range_obj(
    vm: &mut RegVm,
    inst: JsWord,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let doc_w = JsWord::from_host(HostBuiltin::Document);
    let slot_keys: [&str; 6] = [
        "\x01rng_startContainer",
        "\x01rng_endContainer",
        "\x01rng_commonAncestorContainer",
        "\x01rng_startOffset",
        "\x01rng_endOffset",
        "\x01rng_collapsed",
    ];
    set_uniform_prop(vm, inst, &slot_keys[..3], doc_w)?;
    set_uniform_prop(vm, inst, &slot_keys[3..5], JsWord::from_int(0))?;
    init_tagged_props(vm, inst, "Range", &[(slot_keys[5], JsWord::TRUE)])
}

pub(crate) fn make_document_range(
    vm: &mut RegVm,
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let inst = alloc_web_obj(vm, "Range", "Range")?;
    init_range_obj(vm, inst, &[], doc)
}

pub(super) fn call_range_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let update_collapsed = |vm: &mut RegVm| -> Result<(), JsTrap> {
        let sc = get_range_slot(vm, oid, "startContainer");
        let ec = get_range_slot(vm, oid, "endContainer");
        let so = get_range_slot(vm, oid, "startOffset").and_then(|w| w.as_int());
        let eo = get_range_slot(vm, oid, "endOffset").and_then(|w| w.as_int());
        let collapsed = sc == ec && so == eo;
        set_range_slot(vm, recv, "collapsed", JsWord::from_bool(collapsed))
    };
    match name {
        "setStart" | "setEnd" => {
            let node = args.first().copied().unwrap_or(JsWord::NULL);
            let off = args.get(1).map_or(0, |&w| vm.to_num(w).max(0.0) as i32);
            let (ck, ok) = if name == "setStart" {
                ("startContainer", "startOffset")
            } else {
                ("endContainer", "endOffset")
            };
            set_range_slot(vm, recv, ck, node)?;
            set_range_slot(vm, recv, ok, JsWord::from_int(off))?;
            set_range_slot(vm, recv, "commonAncestorContainer", node)?;
            update_collapsed(vm)?;
            Ok(JsWord::UNDEFINED)
        }
        "setStartBefore" | "setStartAfter" | "setEndBefore" | "setEndAfter" | "selectNode"
        | "selectNodeContents" => {
            let node = args.first().copied().unwrap_or(JsWord::NULL);
            if matches!(name, "selectNode" | "selectNodeContents") {
                set_range_slot(vm, recv, "startContainer", node)?;
                set_range_slot(vm, recv, "endContainer", node)?;
                set_range_slot(vm, recv, "startOffset", JsWord::from_int(0))?;
                set_range_slot(vm, recv, "endOffset", JsWord::from_int(0))?;
            } else if name.starts_with("setStart") {
                set_range_slot(vm, recv, "startContainer", node)?;
            } else {
                set_range_slot(vm, recv, "endContainer", node)?;
            }
            set_range_slot(vm, recv, "commonAncestorContainer", node)?;
            update_collapsed(vm)?;
            Ok(JsWord::UNDEFINED)
        }
        "collapse" => {
            let to_start = args.first().is_some_and(|&w| vm.is_truthy(w));
            if to_start {
                let sc = get_range_slot(vm, oid, "startContainer").unwrap_or(JsWord::NULL);
                let so = get_range_slot(vm, oid, "startOffset").unwrap_or(JsWord::from_int(0));
                set_range_slot(vm, recv, "endContainer", sc)?;
                set_range_slot(vm, recv, "endOffset", so)?;
            } else {
                let ec = get_range_slot(vm, oid, "endContainer").unwrap_or(JsWord::NULL);
                let eo = get_range_slot(vm, oid, "endOffset").unwrap_or(JsWord::from_int(0));
                set_range_slot(vm, recv, "startContainer", ec)?;
                set_range_slot(vm, recv, "startOffset", eo)?;
            }
            set_range_slot(vm, recv, "collapsed", JsWord::TRUE)?;
            Ok(JsWord::UNDEFINED)
        }
        "cloneRange" => {
            let out = alloc_web_obj(vm, "Range", "Range")?;
            for &k in RANGE_KEYS {
                if let Some(v) = get_range_slot(vm, oid, k) {
                    set_range_slot(vm, out, k, v)?;
                }
            }
            Ok(out)
        }
        "deleteContents" => {
            vm.record_usecounter_host_stub_noop();
            Ok(JsWord::UNDEFINED)
        }
        "extractContents" | "createContextualFragment" => {
            let html = match args.first().copied() {
                Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
                None => String::new(),
            };
            vm.with_doc_mut(doc, |_vm, d| {
                if d.nodes.len() >= MAX_DOM_NODES {
                    return Err(JsTrap::HeapLimitExceeded);
                }
                let fid = d.create_document_fragment();
                if name == "createContextualFragment" && !html.is_empty() {
                    let _ = d.set_inner_html(fid, &html);
                }
                Ok(JsWord::from_elem_id(fid as u32))
            })
        }
        "getBoundingClientRect" => make_dom_rect_obj(vm, 0.0, 0.0, 0.0, 0.0),
        "getClientRects" => vm.alloc_arr(Vec::new()),
        _ => Err(JsTrap::TypeError(format!("unknown Range.{name}"))),
    }
}
