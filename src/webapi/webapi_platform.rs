//! Platform data/DOM serialization APIs: Event subclasses, Blob, File, FormData, DOMParser, XMLSerializer, DOMException.

use super::reg_webapi::{
    alloc_u8a_word, alloc_web_obj, consume_body_method, get_obj_str_prop, init_char_data_text,
    init_event_obj, init_rs_state, init_web_kind, unix_epoch_ms, word_to_body_bytes,
    KEY_FD_ENTRIES, KEY_KIND, KEY_TA_ARR,
};
use crate::constants::webapi::STORAGE_EVENT_KEYS;
use crate::html_dom::Document;
use crate::nanbox::{HostBuiltin, JsWord};
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

pub(super) fn set_obj_props(
    vm: &mut RegVm,
    obj: JsWord,
    props: &[(&str, JsWord)],
) -> Result<JsWord, JsTrap> {
    for &(k, v) in props {
        vm.set_obj_prop_name(obj, k, v)?;
    }
    Ok(obj)
}

pub(super) fn set_uniform_prop(
    vm: &mut RegVm,
    obj: JsWord,
    keys: &[&str],
    val: JsWord,
) -> Result<(), JsTrap> {
    for &k in keys {
        vm.set_obj_prop_name(obj, k, val)?;
    }
    Ok(())
}

pub(super) fn init_tagged_props(
    vm: &mut RegVm,
    inst: JsWord,
    tag: &str,
    props: &[(&str, JsWord)],
) -> Result<JsWord, JsTrap> {
    let kw = vm.alloc_str(tag.to_string());
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
    set_obj_props(vm, inst, props)
}

pub(super) fn init_tagged_obj(vm: &mut RegVm, inst: JsWord, tag: &str) -> Result<JsWord, JsTrap> {
    init_tagged_props(vm, inst, tag, &[])
}

pub(super) fn init_event_subclass(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    tag: &str,
) -> Result<JsWord, JsTrap> {
    let _ = init_event_obj(vm, inst, args, false)?;
    let init_oid = args.get(1).and_then(|w| w.as_obj_id());
    let copy_str = |vm: &mut RegVm, k: &str| -> Result<(), JsTrap> {
        let s = init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, k))
            .filter(|&w| !w.is_nullish())
            .map(|w| vm.format_word(w))
            .unwrap_or_default();
        let sw = vm.alloc_str(s);
        vm.set_obj_prop_name(inst, k, sw)
    };
    let copy_word = |vm: &mut RegVm, k: &str, def: JsWord| -> Result<(), JsTrap> {
        let v = init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, k))
            .filter(|&w| w != JsWord::UNDEFINED)
            .unwrap_or(def);
        vm.set_obj_prop_name(inst, k, v)
    };
    let copy_num = |vm: &mut RegVm, k: &str, def: i32| -> Result<(), JsTrap> {
        let v = init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, k))
            .filter(|&w| !w.is_nullish())
            .map_or(JsWord::from_int(def), |w| JsWord::from_num(vm.to_num(w)));
        vm.set_obj_prop_name(inst, k, v)
    };
    let copy_bool = |vm: &mut RegVm, k: &str| -> Result<(), JsTrap> {
        let v = init_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, k))
            .is_some_and(|w| vm.is_truthy(w));
        vm.set_obj_prop_name(inst, k, JsWord::from_bool(v))
    };
    match tag {
        "ErrorEvent" => {
            copy_str(vm, "message")?;
            copy_str(vm, "filename")?;
            copy_num(vm, "lineno", 0)?;
            copy_num(vm, "colno", 0)?;
            copy_word(vm, "error", JsWord::NULL)?;
        }
        "MessageEvent" => {
            copy_word(vm, "data", JsWord::NULL)?;
            copy_str(vm, "origin")?;
            copy_str(vm, "lastEventId")?;
            copy_word(vm, "source", JsWord::NULL)?;
            let ports = match init_oid.and_then(|o| vm.get_obj_prop_by_name(o, "ports")) {
                Some(w) if w != JsWord::UNDEFINED => w,
                _ => vm.alloc_arr(Vec::new())?,
            };
            vm.set_obj_prop_name(inst, "ports", ports)?;
        }
        "PromiseRejectionEvent" => {
            copy_word(vm, "promise", JsWord::UNDEFINED)?;
            copy_word(vm, "reason", JsWord::UNDEFINED)?;
        }
        "ProgressEvent" => {
            copy_bool(vm, "lengthComputable")?;
            copy_num(vm, "loaded", 0)?;
            copy_num(vm, "total", 0)?;
        }
        "CloseEvent" => {
            copy_bool(vm, "wasClean")?;
            copy_num(vm, "code", 0)?;
            copy_str(vm, "reason")?;
        }
        "TransitionEvent" => {
            copy_str(vm, "propertyName")?;
            copy_num(vm, "elapsedTime", 0)?;
            copy_str(vm, "pseudoElement")?;
        }
        "AnimationEvent" => {
            copy_str(vm, "animationName")?;
            copy_num(vm, "elapsedTime", 0)?;
            copy_str(vm, "pseudoElement")?;
        }
        "HashChangeEvent" => {
            copy_str(vm, "oldURL")?;
            copy_str(vm, "newURL")?;
        }
        "PopStateEvent" => copy_word(vm, "state", JsWord::NULL)?,
        "ClipboardEvent" => copy_word(vm, "clipboardData", JsWord::NULL)?,
        "StorageEvent" => {
            for &k in STORAGE_EVENT_KEYS {
                copy_word(vm, k, JsWord::NULL)?;
            }
            copy_word(vm, "storageArea", JsWord::NULL)?;
        }
        _ => {}
    }
    Ok(inst)
}

pub(super) fn init_blob_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    is_file: bool,
) -> Result<JsWord, JsTrap> {
    let parts_idx = if is_file { 0usize } else { 0usize };
    let opts_idx = if is_file { 2usize } else { 1usize };
    let mut bytes = Vec::new();
    if let Some(parts_w) = args.get(parts_idx).copied() {
        if let Some(aid) = parts_w.as_arr_id() {
            let items = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
            for item in items {
                bytes.extend_from_slice(&word_to_body_bytes(vm, item));
                if bytes.len() > 8_388_608 {
                    return Err(JsTrap::HeapLimitExceeded);
                }
            }
        }
    }
    let opts_oid = args.get(opts_idx).and_then(|w| w.as_obj_id());
    let mime = opts_oid
        .and_then(|o| vm.get_obj_prop_by_name(o, "type"))
        .filter(|&w| !w.is_nullish())
        .map(|w| vm.format_word(w).to_ascii_lowercase())
        .unwrap_or_default();
    let sz = bytes.len() as i32;
    let u8w = alloc_u8a_word(vm, bytes)?;
    let kw = vm.alloc_str("Blob".to_string());
    let tw = vm.alloc_str(mime);
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
    vm.set_obj_prop_name(inst, KEY_TA_ARR, u8w)?;
    vm.set_obj_prop_name(inst, "size", JsWord::from_int(sz))?;
    vm.set_obj_prop_name(inst, "type", tw)?;
    if is_file {
        let fname = args
            .get(1)
            .copied()
            .filter(|&w| !w.is_nullish())
            .map(|w| vm.format_word(w))
            .unwrap_or_default();
        let fw = vm.alloc_str(fname);
        let lm = opts_oid
            .and_then(|o| vm.get_obj_prop_by_name(o, "lastModified"))
            .filter(|&w| !w.is_nullish())
            .map_or_else(|| unix_epoch_ms().floor(), |w| vm.to_num(w));
        vm.set_obj_prop_name(inst, "name", fw)?;
        vm.set_obj_prop_name(inst, "lastModified", JsWord::from_f64(lm))?;
    }
    Ok(inst)
}

pub(super) fn call_blob_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let bytes = vm
        .get_obj_prop_by_name(oid, KEY_TA_ARR)
        .and_then(|w| w.as_u8a_id())
        .and_then(|uid| vm.u8arrays.get(uid as usize))
        .cloned()
        .unwrap_or_default();
    match name {
        "text" | "arrayBuffer" | "bytes" => consume_body_method(vm, recv, bytes, name),
        "slice" => {
            let len = bytes.len() as i32;
            let norm = |i: i32| -> usize {
                let v = if i < 0 { len.saturating_add(i) } else { i };
                if v < 0 { 0 } else if v > len { len as usize } else { v as usize }
            };
            let s = norm(args.first().map_or(0, |&w| vm.to_num(w) as i32));
            let e = norm(args.get(1).map_or(len, |&w| vm.to_num(w) as i32)).max(s);
            let ct = args
                .get(2)
                .copied()
                .filter(|&w| !w.is_nullish())
                .map(|w| vm.format_word(w).to_ascii_lowercase())
                .unwrap_or_default();
            let sub = bytes.get(s..e).unwrap_or(&[]).to_vec();
            let sub_sz = sub.len() as i32;
            let u8w = alloc_u8a_word(vm, sub)?;
            let out = alloc_web_obj(vm, "Blob", "Blob")?;
            let ctw = vm.alloc_str(ct);
            vm.set_obj_prop_name(out, KEY_TA_ARR, u8w)?;
            vm.set_obj_prop_name(out, "size", JsWord::from_int(sub_sz))?;
            vm.set_obj_prop_name(out, "type", ctw)?;
            Ok(out)
        }
        "stream" => {
            let u8w = alloc_u8a_word(vm, bytes)?;
            let rs = alloc_web_obj(vm, "ReadableStream", "ReadableStream")?;
            let _ = init_rs_state(vm, rs, vec![u8w])?;
            Ok(rs)
        }
        _ => Err(JsTrap::TypeError(format!("unknown Blob.{name}"))),
    }
}

pub(super) fn init_form_data_obj(
    vm: &mut RegVm,
    inst: JsWord,
    _args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let entries = vm.alloc_arr(Vec::new())?;
    init_tagged_props(vm, inst, "FormData", &[(KEY_FD_ENTRIES, entries)])
}

fn fd_norm_val(vm: &mut RegVm, w: JsWord) -> JsWord {
    if let Some(oid) = w.as_obj_id() {
        if get_obj_str_prop(vm, oid, KEY_KIND).as_deref() == Some("Blob") {
            return w;
        }
    }
    vm.alloc_str(vm.format_word(w))
}

pub(super) fn call_form_data_method(
    vm: &mut RegVm,
    recv: JsWord,
    oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let Some(aid) = vm.get_obj_prop_by_name(oid, KEY_FD_ENTRIES).and_then(|w| w.as_arr_id()) else {
        return Ok(JsWord::UNDEFINED);
    };
    let key = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    let pairs = vm.arrays.get(aid as usize).cloned().unwrap_or_default();
    let pair_key = |vm: &RegVm, p: JsWord| -> Option<String> {
        let paid = p.as_arr_id()?;
        let row = vm.arrays.get(paid as usize)?;
        row.first().map(|&w| vm.format_word(w))
    };
    let pair_val = |vm: &RegVm, p: JsWord| -> JsWord {
        p.as_arr_id()
            .and_then(|paid| vm.arrays.get(paid as usize))
            .and_then(|row| row.get(1).copied())
            .unwrap_or(JsWord::UNDEFINED)
    };
    match name {
        "append" => {
            let kw = vm.alloc_str(key);
            let vw = fd_norm_val(vm, args.get(1).copied().unwrap_or(JsWord::UNDEFINED));
            let row = vm.alloc_arr(vec![kw, vw])?;
            if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                arr.push(row);
            }
            Ok(JsWord::UNDEFINED)
        }
        "set" => {
            let kw = vm.alloc_str(key.clone());
            let vw = fd_norm_val(vm, args.get(1).copied().unwrap_or(JsWord::UNDEFINED));
            let new_row = vm.alloc_arr(vec![kw, vw])?;
            let mut kept = Vec::with_capacity(pairs.len() + 1);
            let mut inserted = false;
            for p in pairs {
                if pair_key(vm, p).as_deref() == Some(key.as_str()) {
                    if !inserted {
                        kept.push(new_row);
                        inserted = true;
                    }
                } else {
                    kept.push(p);
                }
            }
            if !inserted {
                kept.push(new_row);
            }
            if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                *arr = kept;
            }
            Ok(JsWord::UNDEFINED)
        }
        "get" => {
            for p in pairs {
                if pair_key(vm, p).as_deref() == Some(key.as_str()) {
                    return Ok(pair_val(vm, p));
                }
            }
            Ok(JsWord::NULL)
        }
        "getAll" => {
            let matched: Vec<JsWord> = pairs
                .into_iter()
                .filter(|&p| pair_key(vm, p).as_deref() == Some(key.as_str()))
                .map(|p| pair_val(vm, p))
                .collect();
            vm.alloc_arr(matched)
        }
        "has" => Ok(JsWord::from_bool(
            pairs.iter().any(|&p| pair_key(vm, p).as_deref() == Some(key.as_str())),
        )),
        "delete" => {
            let kept: Vec<JsWord> = pairs
                .into_iter()
                .filter(|&p| pair_key(vm, p).as_deref() != Some(key.as_str()))
                .collect();
            if let Some(arr) = vm.arrays.get_mut(aid as usize) {
                *arr = kept;
            }
            Ok(JsWord::UNDEFINED)
        }
        "entries" | "Symbol(Symbol.iterator)" => crate::reg_intrinsics::alloc_builtin_iter(vm, pairs),
        "keys" => {
            let ks: Vec<JsWord> = pairs
                .into_iter()
                .filter_map(|p| p.as_arr_id().and_then(|id| vm.arrays.get(id as usize)?.first().copied()))
                .collect();
            crate::reg_intrinsics::alloc_builtin_iter(vm, ks)
        }
        "values" => {
            let vs: Vec<JsWord> = pairs.into_iter().map(|p| pair_val(vm, p)).collect();
            crate::reg_intrinsics::alloc_builtin_iter(vm, vs)
        }
        "forEach" => {
            let cb = args.first().copied().unwrap_or(JsWord::UNDEFINED);
            let this_arg = args.get(1).copied().unwrap_or(JsWord::UNDEFINED);
            for p in pairs {
                let k = p
                    .as_arr_id()
                    .and_then(|id| vm.arrays.get(id as usize)?.first().copied())
                    .unwrap_or(JsWord::UNDEFINED);
                let v = pair_val(vm, p);
                let _ = vm.call_word(cb, this_arg, &[v, k, recv], doc.as_deref_mut())?;
            }
            Ok(JsWord::UNDEFINED)
        }
        _ => Err(JsTrap::TypeError(format!("unknown FormData.{name}"))),
    }
}

fn copy_parsed_subtree_to_js(vm: &mut RegVm, parsed: &Document, nid: usize) -> Result<JsWord, JsTrap> {
    if let Some(el) = parsed.element(nid) {
        let obj = alloc_web_obj(vm, "HTMLElement", "HTMLElement")?;
        let _ = init_web_kind(vm, obj, "HTMLElement")?;
        let tag_w = vm.alloc_str(el.tag.to_ascii_uppercase());
        let id_s = el.attrs.iter().find(|a| a.name == "id").map(|a| a.value.clone()).unwrap_or_default();
        let cls_s = el.attrs.iter().find(|a| a.name == "class").map(|a| a.value.clone()).unwrap_or_default();
        let id_w = vm.alloc_str(id_s);
        let cls_w = vm.alloc_str(cls_s);
        let inner_w = vm.alloc_str(parsed.get_inner_html(nid));
        let outer_w = vm.alloc_str(format!("<{}>{}</{}>", el.tag, parsed.get_inner_html(nid), el.tag));
        let txt_w = vm.alloc_str(parsed.text_content(nid));
        let mut child_nodes = Vec::new();
        let mut child_elems = Vec::new();
        if let Some(node) = parsed.node(nid) {
            for &cid in &node.children {
                let cw = copy_parsed_subtree_to_js(vm, parsed, cid)?;
                child_nodes.push(cw);
                if parsed.element(cid).is_some() {
                    child_elems.push(cw);
                }
            }
        }
        let first_c = child_nodes.first().copied().unwrap_or(JsWord::NULL);
        let last_c = child_nodes.last().copied().unwrap_or(JsWord::NULL);
        let cn_arr = vm.alloc_arr(child_nodes)?;
        let ce_arr = vm.alloc_arr(child_elems)?;
        for (k, v) in [
            ("tagName", tag_w),
            ("nodeName", tag_w),
            ("id", id_w),
            ("className", cls_w),
            ("innerHTML", inner_w),
            ("outerHTML", outer_w),
            ("textContent", txt_w),
            ("childNodes", cn_arr),
            ("children", ce_arr),
            ("firstChild", first_c),
            ("lastChild", last_c),
        ] {
            vm.set_obj_prop_name(obj, k, v)?;
        }
        return Ok(obj);
    }
    let text = parsed.text_content(nid);
    let obj = alloc_web_obj(vm, "Text", "Text")?;
    let tw = vm.alloc_str(text);
    init_char_data_text(vm, obj, &[tw], None)
}

pub(super) fn call_dom_parser_method(
    vm: &mut RegVm,
    _recv: JsWord,
    _oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if name != "parseFromString" {
        return Err(JsTrap::TypeError(format!("unknown DOMParser.{name}")));
    }
    let raw = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    let mime = args
        .get(1)
        .map(|&w| vm.format_word(w).to_ascii_lowercase())
        .unwrap_or_else(|| "text/html".to_string());
    let obj = alloc_web_obj(vm, "HTMLDocument", "HTMLDocument")?;
    let doc_name_w = vm.alloc_str("#document".to_string());
    let ct_w = vm.alloc_str(mime);
    let ready_w = vm.alloc_str("complete".to_string());
    let (html_w, head_w, body_w) = if let Some(d) = doc {
        if d.nodes.len().saturating_add(4) >= 8_192 {
            return Err(JsTrap::HeapLimitExceeded);
        }
        let html_id = d.create_element("html");
        let head_id = d.create_element("head");
        let body_id = d.create_element("body");
        let _ = d.append_child(html_id, head_id);
        let _ = d.append_child(html_id, body_id);
        let _ = d.set_inner_html(body_id, &raw);
        (
            JsWord::from_elem_id(html_id as u32),
            JsWord::from_elem_id(head_id as u32),
            JsWord::from_elem_id(body_id as u32),
        )
    } else {
        let parsed = crate::parse_html5(&raw);
        let html_nid = parsed.query_selector("html").unwrap_or(parsed.root);
        let head_w = parsed
            .query_selector("head")
            .map(|id| copy_parsed_subtree_to_js(vm, &parsed, id))
            .transpose()?
            .unwrap_or(JsWord::NULL);
        let body_w = parsed
            .query_selector("body")
            .map(|id| copy_parsed_subtree_to_js(vm, &parsed, id))
            .transpose()?
            .unwrap_or(JsWord::NULL);
        let html_w = copy_parsed_subtree_to_js(vm, &parsed, html_nid)?;
        (html_w, head_w, body_w)
    };
    for (k, v) in [
        ("nodeType", JsWord::from_int(9)),
        ("nodeName", doc_name_w),
        ("contentType", ct_w),
        ("readyState", ready_w),
        ("documentElement", html_w),
        ("head", head_w),
        ("body", body_w),
        ("defaultView", JsWord::NULL),
    ] {
        vm.set_obj_prop_name(obj, k, v)?;
    }
    Ok(obj)
}

pub(super) fn call_xml_serializer_method(
    vm: &mut RegVm,
    _recv: JsWord,
    _oid: u32,
    name: &str,
    args: &[JsWord],
    doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if name != "serializeToString" {
        return Err(JsTrap::TypeError(format!("unknown XMLSerializer.{name}")));
    }
    let Some(node) = args.first().copied() else {
        return Ok(vm.alloc_str(String::new()));
    };
    let s = if let Some(eid) = node.as_elem_id() {
        if let Some(d) = doc.as_deref() {
            let id = eid as usize;
            if let Some(e) = d.element(id) {
                format!("<{}>{}</{}>", e.tag, d.get_inner_html(id), e.tag)
            } else {
                d.text_content(id)
            }
        } else {
            String::new()
        }
    } else if node.as_host() == Some(HostBuiltin::Document) {
        doc.as_deref()
            .map(|d| d.get_inner_html(d.root))
            .unwrap_or_default()
    } else if let Some(oid) = node.as_obj_id() {
        get_obj_str_prop(vm, oid, "outerHTML")
            .or_else(|| get_obj_str_prop(vm, oid, "innerHTML"))
            .or_else(|| get_obj_str_prop(vm, oid, "data"))
            .unwrap_or_default()
    } else {
        vm.format_word(node)
    };
    Ok(vm.alloc_str(s))
}

pub(super) fn init_dom_exception_obj(
    vm: &mut RegVm,
    inst: JsWord,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    let msg = args
        .first()
        .copied()
        .filter(|&w| w != JsWord::UNDEFINED)
        .map(|w| vm.format_word(w))
        .unwrap_or_default();
    let name = args
        .get(1)
        .copied()
        .filter(|&w| w != JsWord::UNDEFINED)
        .map(|w| vm.format_word(w))
        .unwrap_or_else(|| "Error".to_string());
    let code = match name.as_str() {
        "IndexSizeError" => 1,
        "HierarchyRequestError" => 3,
        "WrongDocumentError" => 4,
        "InvalidCharacterError" => 5,
        "NoModificationAllowedError" => 7,
        "NotFoundError" => 8,
        "NotSupportedError" => 9,
        "InvalidStateError" => 11,
        "SyntaxError" => 12,
        "InvalidModificationError" => 13,
        "NamespaceError" => 14,
        "SecurityError" => 18,
        "NetworkError" => 19,
        "AbortError" => 20,
        "QuotaExceededError" => 22,
        "TimeoutError" => 23,
        "DataCloneError" => 25,
        _ => 0,
    };
    let kw = vm.alloc_str("DOMException".to_string());
    let nw = vm.alloc_str(name);
    let mw = vm.alloc_str(msg);
    vm.set_obj_prop_name(inst, KEY_KIND, kw)?;
    vm.set_obj_prop_name(inst, "name", nw)?;
    vm.set_obj_prop_name(inst, "message", mw)?;
    vm.set_obj_prop_name(inst, "code", JsWord::from_int(code))?;
    Ok(inst)
}
