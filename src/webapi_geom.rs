//! Geometry and selection APIs: DOMRectReadOnly, DOMRect, DOMMatrixReadOnly, DOMMatrix, Range.

use super::{alloc_web_obj, init_web_kind, KEY_KIND};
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
        vm.set_obj_prop_name(obj, k, JsWord::from_f64(v))?;
    }
    Ok(())
}

pub(super) fn make_dom_rect_obj(vm: &mut RegVm, x: f64, y: f64, w: f64, h: f64) -> Result<JsWord, JsTrap> {
    let r = vm.alloc_obj(None)?;
    set_dom_rect_fields(vm, r, x, y, w, h)?;
    Ok(r)
}

pub(super) fn init_dom_rect_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let num_at = |i: usize| -> f64 {
        args.get(i)
            .copied()
            .filter(|&w| w != JsWord::UNDEFINED)
            .map_or(0.0, |w| vm.to_num(w))
    };
    let (x, y, w, h) = (num_at(0), num_at(1), num_at(2), num_at(3));
    let kw = vm.alloc_str("DOMRect".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
    set_dom_rect_fields(vm, inst, x, y, w, h)?;
    Ok(inst)
}

pub(super) fn make_dom_rect_from_obj(vm: &mut RegVm, arg: Option<JsWord>) -> Result<JsWord, JsTrap> {
    let oid = arg.and_then(|w| w.as_obj_id());
    let pick = |k: &str| -> f64 {
        oid.and_then(|o| vm.get_obj_prop_by_name(o, k))
            .filter(|&w| w != JsWord::UNDEFINED)
            .map_or(0.0, |w| vm.to_num(w))
    };
    let (x, y, w, h) = (pick("x"), pick("y"), pick("width"), pick("height"));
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
    let kw = vm.alloc_str("DOMMatrix".to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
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
        vm.set_obj_prop_name(inst, k, JsWord::from_f64(v))?;
    }
    let is_id = (vals[0] - 1.0).abs() < 1e-12
        && vals[1].abs() < 1e-12
        && vals[2].abs() < 1e-12
        && (vals[3] - 1.0).abs() < 1e-12
        && vals[4].abs() < 1e-12
        && vals[5].abs() < 1e-12;
    vm.set_obj_prop_name(inst, "is2D", JsWord::TRUE)?;
    vm.set_obj_prop_name(inst, "isIdentity", JsWord::from_bool(is_id))?;
    Ok(inst)
}

pub(super) fn make_dom_matrix_from_arg(vm: &mut RegVm, arg: Option<JsWord>) -> Result<JsWord, JsTrap> {
    let inst = alloc_web_obj(vm, "DOMMatrix", "DOMMatrix")?;
    let args = arg.map_or_else(Vec::new, |w| vec![w]);
    init_dom_matrix_obj(vm, inst, &args, None)
}

pub(super) fn init_range_obj(
    vm: &mut RegVm,
    inst: JsWord,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let kw = vm.alloc_str("Range".to_string());
    let doc_w = JsWord::from_host(HostBuiltin::Document);
    for (k, v) in [
        (KEY_KIND, kw),
        ("startContainer", doc_w),
        ("endContainer", doc_w),
        ("commonAncestorContainer", doc_w),
        ("startOffset", JsWord::from_int(0)),
        ("endOffset", JsWord::from_int(0)),
        ("collapsed", JsWord::TRUE),
    ] {
        vm.set_obj_prop_name(inst, k, v)?;
    }
    Ok(inst)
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
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let update_collapsed = |vm: &mut RegVm| -> Result<(), JsTrap> {
        let sc = vm.get_obj_prop_by_name(oid, "startContainer");
        let ec = vm.get_obj_prop_by_name(oid, "endContainer");
        let so = vm.get_obj_prop_by_name(oid, "startOffset").and_then(|w| w.as_int());
        let eo = vm.get_obj_prop_by_name(oid, "endOffset").and_then(|w| w.as_int());
        let collapsed = sc == ec && so == eo;
        vm.set_obj_prop_name(recv, "collapsed", JsWord::from_bool(collapsed))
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
            vm.set_obj_prop_name(recv, ck, node)?;
            vm.set_obj_prop_name(recv, ok, JsWord::from_int(off))?;
            vm.set_obj_prop_name(recv, "commonAncestorContainer", node)?;
            update_collapsed(vm)?;
            Ok(JsWord::UNDEFINED)
        }
        "setStartBefore" | "setStartAfter" | "setEndBefore" | "setEndAfter" | "selectNode" | "selectNodeContents" => {
            let node = args.first().copied().unwrap_or(JsWord::NULL);
            if matches!(name, "selectNode" | "selectNodeContents") {
                vm.set_obj_prop_name(recv, "startContainer", node)?;
                vm.set_obj_prop_name(recv, "endContainer", node)?;
                vm.set_obj_prop_name(recv, "startOffset", JsWord::from_int(0))?;
                vm.set_obj_prop_name(recv, "endOffset", JsWord::from_int(0))?;
            } else if name.starts_with("setStart") {
                vm.set_obj_prop_name(recv, "startContainer", node)?;
            } else {
                vm.set_obj_prop_name(recv, "endContainer", node)?;
            }
            vm.set_obj_prop_name(recv, "commonAncestorContainer", node)?;
            update_collapsed(vm)?;
            Ok(JsWord::UNDEFINED)
        }
        "collapse" => {
            let to_start = args.first().is_some_and(|&w| vm.is_truthy(w));
            if to_start {
                let sc = vm.get_obj_prop_by_name(oid, "startContainer").unwrap_or(JsWord::NULL);
                let so = vm.get_obj_prop_by_name(oid, "startOffset").unwrap_or(JsWord::from_int(0));
                vm.set_obj_prop_name(recv, "endContainer", sc)?;
                vm.set_obj_prop_name(recv, "endOffset", so)?;
            } else {
                let ec = vm.get_obj_prop_by_name(oid, "endContainer").unwrap_or(JsWord::NULL);
                let eo = vm.get_obj_prop_by_name(oid, "endOffset").unwrap_or(JsWord::from_int(0));
                vm.set_obj_prop_name(recv, "startContainer", ec)?;
                vm.set_obj_prop_name(recv, "startOffset", eo)?;
            }
            vm.set_obj_prop_name(recv, "collapsed", JsWord::TRUE)?;
            Ok(JsWord::UNDEFINED)
        }
        "cloneRange" => {
            let out = alloc_web_obj(vm, "Range", "Range")?;
            for k in ["startContainer", "endContainer", "commonAncestorContainer", "startOffset", "endOffset", "collapsed"] {
                if let Some(v) = vm.get_obj_prop_by_name(oid, k) {
                    vm.set_obj_prop_name(out, k, v)?;
                }
            }
            Ok(out)
        }
        "deleteContents" => Ok(JsWord::UNDEFINED),
        "extractContents" | "createContextualFragment" => {
            let html = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
            if let Some(d) = doc {
                if d.nodes.len() >= 8_192 {
                    return Err(JsTrap::HeapLimitExceeded);
                }
                let fid = d.create_document_fragment();
                if name == "createContextualFragment" && !html.is_empty() {
                    let _ = d.set_inner_html(fid, &html);
                }
                Ok(JsWord::from_elem_id(fid as u32))
            } else {
                let frag = alloc_web_obj(vm, "DocumentFragment", "DocumentFragment")?;
                init_web_kind(vm, frag, "DocumentFragment")
            }
        }
        "getBoundingClientRect" => make_dom_rect_obj(vm, 0.0, 0.0, 0.0, 0.0),
        "getClientRects" => vm.alloc_arr(Vec::new()),
        _ => Err(JsTrap::TypeError(format!("unknown Range.{name}"))),
    }
}
