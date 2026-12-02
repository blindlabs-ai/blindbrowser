//! WHATWG `DOMParser` (`text/html` + XML 1.0) backed by `dom_arena`.

use crate::dom::dom_arena::{
    build_parsererror_tree, parse_subdoc_from_tree, parse_xml_strict, parsed_tree_from_html_doc,
};
use crate::html_dom::Document;
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

/// WHATWG `DOMParser.prototype.parseFromString(str, type)` entry point.
pub(super) fn call_dom_parser_method(
    vm: &mut RegVm,
    _recv: JsWord,
    _oid: u32,
    name: &str,
    args: &[JsWord],
    mut doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if name != "parseFromString" {
        return Err(JsTrap::TypeError(format!("unknown DOMParser.{name}")));
    }
    let raw = match args.first().copied() {
        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?,
        None => String::new(),
    };
    let mime = match args.get(1).copied().filter(|&w| !w.is_nullish()) {
        Some(w) => vm.to_string_word(w, doc.as_deref_mut())?.trim().to_ascii_lowercase(),
        None => "text/html".to_string(),
    };
    let is_xml = matches!(
        mime.as_str(),
        "text/xml" | "application/xml" | "application/xhtml+xml" | "image/svg+xml"
    );
    if !is_xml && mime != "text/html" {
        return Err(JsTrap::TypeError(format!("unsupported DOMParser type: {mime}")));
    }
    let tree = if is_xml {
        match parse_xml_strict(&raw) {
            Ok(ok) => ok,
            Err(err) => build_parsererror_tree(err),
        }
    } else {
        let parsed = crate::parse_html5(&raw);
        parsed_tree_from_html_doc(&parsed)
    };
    let sub_id = vm.with_doc_mut(doc, |_vm, d| {
        parse_subdoc_from_tree(d, &tree, is_xml).ok_or(JsTrap::HeapLimitExceeded)
    })?;
    let ct_w = vm.alloc_str(mime);
    let ready_w = vm.alloc_str("complete".to_string());
    let eid = sub_id as u32;
    vm.set_elem_expando_by_name(eid, "contentType", ct_w)?;
    vm.set_elem_expando_by_name(eid, "readyState", ready_w)?;
    Ok(JsWord::from_elem_id(eid))
}
