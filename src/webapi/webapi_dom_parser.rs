//! WHATWG `DOMParser` (`text/html` + XML 1.0) and detached JS-DOM CSS selector engine.

use crate::constants::webapi::KEY_WEB_ATTRS;
use super::webapi_dom_nodes::{init_char_data_comment, init_char_data_text, init_web_kind};
use super::webapi_events::{alloc_web_obj, get_obj_str_prop};
use super::webapi_headers_usp::write_kv_entries;
use super::webapi_platform::set_own_prop_slot;
use crate::html_dom::{Document, NodeKind};
use crate::nanbox::JsWord;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;

const MAX_XML_NODES: usize = 16_384;
const MAX_XML_DEPTH: usize = 256;

enum ParsedItem {
    Elem {
        tag: String,
        attrs: Vec<(String, String)>,
        children: Vec<usize>,
    },
    Text(String),
    Comment(String),
}

struct ParsedTree {
    nodes: Vec<ParsedItem>,
    roots: Vec<usize>,
}

fn decode_xml_entities(raw: &str) -> String {
    if !raw.contains('&') {
        return raw.to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        let Some(semi) = after.find(';') else {
            out.push('&');
            rest = after;
            continue;
        };
        let ent = &after[..semi];
        if ent.len() <= 16 {
            let decoded = match ent {
                "lt" => Some('<'),
                "gt" => Some('>'),
                "amp" => Some('&'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => {
                    u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32)
                }
                _ if ent.starts_with('#') => {
                    ent[1..].parse::<u32>().ok().and_then(char::from_u32)
                }
                _ => None,
            };
            if let Some(ch) = decoded {
                out.push(ch);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn is_xml_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':' | b'.') || b >= 0x80
}

fn skip_xml_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i = i.saturating_add(1);
    }
    i
}

fn skip_xml_doctype(bytes: &[u8], mut i: usize) -> Result<usize, &'static str> {
    let mut bracket_depth: usize = 0;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'[' {
            bracket_depth = bracket_depth.saturating_add(1);
        } else if b == b']' {
            bracket_depth = bracket_depth.saturating_sub(1);
        } else if b == b'>' && bracket_depth == 0 {
            return Ok(i.saturating_add(1));
        }
        i = i.saturating_add(1);
    }
    Err("unterminated DOCTYPE")
}

fn parse_xml_attrs(
    src: &str,
    bytes: &[u8],
    mut i: usize,
) -> Result<(Vec<(String, String)>, bool, usize), &'static str> {
    let mut attrs = Vec::new();
    loop {
        i = skip_xml_ws(bytes, i);
        if i >= bytes.len() {
            return Err("unterminated start tag");
        }
        if bytes[i] == b'/' {
            if bytes.get(i + 1) != Some(&b'>') {
                return Err("malformed self-closing tag");
            }
            return Ok((attrs, true, i + 2));
        }
        if bytes[i] == b'>' {
            return Ok((attrs, false, i + 1));
        }
        let name_start = i;
        while i < bytes.len() && is_xml_name_byte(bytes[i]) {
            i = i.saturating_add(1);
        }
        if i == name_start {
            return Err("invalid XML attribute name");
        }
        let name = src[name_start..i].to_string();
        i = skip_xml_ws(bytes, i);
        if bytes.get(i) != Some(&b'=') {
            return Err("expected '=' in XML attribute");
        }
        i = skip_xml_ws(bytes, i + 1);
        let Some(&q @ (b'"' | b'\'')) = bytes.get(i) else {
            return Err("expected quoted XML attribute value");
        };
        i = i.saturating_add(1);
        let val_start = i;
        while i < bytes.len() && bytes[i] != q {
            if bytes[i] == b'<' {
                return Err("unescaped '<' inside XML attribute");
            }
            i = i.saturating_add(1);
        }
        if i >= bytes.len() {
            return Err("unterminated XML attribute value");
        }
        let val = decode_xml_entities(&src[val_start..i]);
        if !attrs.iter().any(|(k, _): &(String, String)| k == &name) {
            attrs.push((name, val));
        }
        i = i.saturating_add(1);
    }
}

fn push_parsed_child(
    tree: &mut ParsedTree,
    stack: &[(usize, String)],
    child_id: usize,
) {
    if let Some(&(parent_id, _)) = stack.last() {
        if let Some(ParsedItem::Elem { children, .. }) = tree.nodes.get_mut(parent_id) {
            children.push(child_id);
        }
    } else {
        tree.roots.push(child_id);
    }
}

fn parse_xml_strict(raw: &str) -> Result<ParsedTree, &'static str> {
    let src = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    let bytes = src.as_bytes();
    let mut tree = ParsedTree { nodes: Vec::new(), roots: Vec::new() };
    let mut stack: Vec<(usize, String)> = Vec::new();
    let mut root_elem_seen = false;
    let mut i: usize = 0;

    while i < bytes.len() {
        if bytes[i] != b'<' {
            let start = i;
            while i < bytes.len() && bytes[i] != b'<' {
                i = i.saturating_add(1);
            }
            let chunk = &src[start..i];
            if stack.is_empty() {
                if !chunk.trim().is_empty() {
                    return Err("character data outside XML root element");
                }
            } else if tree.nodes.len() < MAX_XML_NODES {
                let tid = tree.nodes.len();
                tree.nodes.push(ParsedItem::Text(decode_xml_entities(chunk)));
                push_parsed_child(&mut tree, &stack, tid);
            }
            continue;
        }
        if src[i..].starts_with("<!--") {
            let Some(end) = src[i + 4..].find("-->") else {
                return Err("unterminated XML comment");
            };
            if tree.nodes.len() < MAX_XML_NODES {
                let cid = tree.nodes.len();
                tree.nodes.push(ParsedItem::Comment(src[i + 4..i + 4 + end].to_string()));
                push_parsed_child(&mut tree, &stack, cid);
            }
            i = i + 4 + end + 3;
            continue;
        }
        if src[i..].starts_with("<![CDATA[") {
            if stack.is_empty() {
                return Err("CDATA outside root element");
            }
            let Some(end) = src[i + 9..].find("]]>") else {
                return Err("unterminated CDATA section");
            };
            if tree.nodes.len() < MAX_XML_NODES {
                let tid = tree.nodes.len();
                tree.nodes.push(ParsedItem::Text(src[i + 9..i + 9 + end].to_string()));
                push_parsed_child(&mut tree, &stack, tid);
            }
            i = i + 9 + end + 3;
            continue;
        }
        if src[i..].starts_with("<?") {
            let Some(end) = src[i + 2..].find("?>") else {
                return Err("unterminated processing instruction");
            };
            i = i + 2 + end + 2;
            continue;
        }
        if src[i..].starts_with("<!") {
            i = skip_xml_doctype(bytes, i + 2)?;
            continue;
        }
        if bytes.get(i + 1) == Some(&b'/') {
            let mut j = i + 2;
            let name_start = j;
            while j < bytes.len() && is_xml_name_byte(bytes[j]) {
                j = j.saturating_add(1);
            }
            let close_name = &src[name_start..j];
            j = skip_xml_ws(bytes, j);
            if bytes.get(j) != Some(&b'>') || close_name.is_empty() {
                return Err("malformed XML closing tag");
            }
            let Some((_, open_name)) = stack.pop() else {
                return Err("unexpected XML closing tag");
            };
            if open_name != close_name {
                return Err("mismatched XML closing tag");
            }
            i = j + 1;
            continue;
        }
        let mut j = i + 1;
        let name_start = j;
        while j < bytes.len() && is_xml_name_byte(bytes[j]) {
            j = j.saturating_add(1);
        }
        if j == name_start {
            return Err("invalid XML element tag");
        }
        let tag = src[name_start..j].to_string();
        let (attrs, self_close, next_i) = parse_xml_attrs(src, bytes, j)?;
        if stack.is_empty() {
            if root_elem_seen {
                return Err("multiple XML root elements");
            }
            root_elem_seen = true;
        }
        if tree.nodes.len() >= MAX_XML_NODES || stack.len() >= MAX_XML_DEPTH {
            return Err("XML document limit exceeded");
        }
        let eid = tree.nodes.len();
        tree.nodes.push(ParsedItem::Elem { tag: tag.clone(), attrs, children: Vec::new() });
        push_parsed_child(&mut tree, &stack, eid);
        if !self_close {
            stack.push((eid, tag));
        }
        i = next_i;
    }
    if !stack.is_empty() || !root_elem_seen {
        return Err("incomplete XML document");
    }
    Ok(tree)
}

fn build_parsererror_tree(msg: &str) -> ParsedTree {
    ParsedTree {
        nodes: vec![
            ParsedItem::Elem {
                tag: "parsererror".to_string(),
                attrs: vec![(
                    "xmlns".to_string(),
                    "http://www.mozilla.org/newlayout/xml/parsererror.xml".to_string(),
                )],
                children: vec![1],
            },
            ParsedItem::Text(format!("XML Parsing Error: {msg}")),
        ],
        roots: vec![0],
    }
}

fn copy_html_node(
    doc: &Document,
    nid: usize,
    out: &mut ParsedTree,
    depth: usize,
) -> Option<usize> {
    if depth > MAX_XML_DEPTH || out.nodes.len() >= MAX_XML_NODES {
        return None;
    }
    let node = doc.node(nid)?;
    match &node.kind {
        NodeKind::Element(el) => {
            let my_id = out.nodes.len();
            let attrs = el.attrs.iter().map(|a| (a.name.clone(), a.value.clone())).collect();
            out.nodes.push(ParsedItem::Elem {
                tag: el.tag.clone(),
                attrs,
                children: Vec::new(),
            });
            let mut kids = Vec::new();
            for &cid in &node.children {
                if let Some(kid) = copy_html_node(doc, cid, out, depth + 1) {
                    kids.push(kid);
                }
            }
            if let Some(ParsedItem::Elem { children, .. }) = out.nodes.get_mut(my_id) {
                *children = kids;
            }
            Some(my_id)
        }
        NodeKind::Text(t) => {
            let id = out.nodes.len();
            out.nodes.push(ParsedItem::Text(t.clone()));
            Some(id)
        }
        NodeKind::Comment(c) => {
            let id = out.nodes.len();
            out.nodes.push(ParsedItem::Comment(c.clone()));
            Some(id)
        }
        NodeKind::Document => None,
    }
}

fn push_parsed_elem(out: &mut ParsedTree, tag: &str, children: Vec<usize>) -> usize {
    let id = out.nodes.len();
    out.nodes.push(ParsedItem::Elem {
        tag: tag.to_string(),
        attrs: Vec::new(),
        children,
    });
    id
}

fn parsed_elem_tag_eq(out: &ParsedTree, id: usize, want: &str) -> bool {
    matches!(
        out.nodes.get(id),
        Some(ParsedItem::Elem { tag, .. }) if tag.eq_ignore_ascii_case(want)
    )
}

fn ensure_html_head_body(out: &mut ParsedTree, html_id: usize) {
    let kids = match out.nodes.get(html_id) {
        Some(ParsedItem::Elem { children, .. }) => children.clone(),
        _ => return,
    };
    let mut head_id = None;
    let mut body_id = None;
    let mut loose = Vec::new();
    for cid in kids {
        if head_id.is_none() && parsed_elem_tag_eq(out, cid, "head") {
            head_id = Some(cid);
        } else if body_id.is_none()
            && (parsed_elem_tag_eq(out, cid, "body")
                || parsed_elem_tag_eq(out, cid, "frameset"))
        {
            body_id = Some(cid);
        } else {
            loose.push(cid);
        }
    }
    let head = head_id.unwrap_or_else(|| push_parsed_elem(out, "head", Vec::new()));
    let body = match body_id {
        Some(bid) => {
            if !loose.is_empty() {
                if let Some(ParsedItem::Elem { children, .. }) = out.nodes.get_mut(bid) {
                    children.extend(loose);
                }
            }
            bid
        }
        None => push_parsed_elem(out, "body", loose),
    };
    if let Some(ParsedItem::Elem { children, .. }) = out.nodes.get_mut(html_id) {
        *children = vec![head, body];
    }
}

fn parsed_tree_from_html_doc(doc: &Document) -> ParsedTree {
    let mut out = ParsedTree { nodes: Vec::new(), roots: Vec::new() };
    if let Some(html_nid) = doc.query_selector("html") {
        if let Some(rid) = copy_html_node(doc, html_nid, &mut out, 0) {
            ensure_html_head_body(&mut out, rid);
            out.roots.push(rid);
            return out;
        }
    }
    let mut top_kids = Vec::new();
    if let Some(root_node) = doc.node(doc.root) {
        for &cid in &root_node.children {
            if let Some(id) = copy_html_node(doc, cid, &mut out, 1) {
                top_kids.push(id);
            }
        }
    }
    let html_id = push_parsed_elem(&mut out, "html", top_kids);
    ensure_html_head_body(&mut out, html_id);
    out.roots.push(html_id);
    out
}

fn tree_text_content(tree: &ParsedTree, nid: usize, out: &mut String, depth: usize) {
    if depth > MAX_XML_DEPTH {
        return;
    }
    match tree.nodes.get(nid) {
        Some(ParsedItem::Text(t)) => out.push_str(t),
        Some(ParsedItem::Elem { children, .. }) => {
            for &cid in children {
                tree_text_content(tree, cid, out, depth + 1);
            }
        }
        _ => {}
    }
}

fn tree_inner_markup(tree: &ParsedTree, children: &[usize], out: &mut String, depth: usize) {
    if depth > MAX_XML_DEPTH {
        return;
    }
    for &cid in children {
        match tree.nodes.get(cid) {
            Some(ParsedItem::Text(t)) => out.push_str(t),
            Some(ParsedItem::Comment(c)) => {
                out.push_str("<!--");
                out.push_str(c);
                out.push_str("-->");
            }
            Some(ParsedItem::Elem { tag, attrs, children }) => {
                out.push('<');
                out.push_str(tag);
                for (k, v) in attrs {
                    out.push(' ');
                    out.push_str(k);
                    out.push_str("=\"");
                    out.push_str(v);
                    out.push('"');
                }
                out.push('>');
                tree_inner_markup(tree, children, out, depth + 1);
                out.push_str("</");
                out.push_str(tag);
                out.push('>');
            }
            None => {}
        }
    }
}

fn link_js_siblings(vm: &mut RegVm, nodes: &[JsWord], elems: &[JsWord]) -> Result<(), JsTrap> {
    for (idx, &w) in nodes.iter().enumerate() {
        let prev = idx.checked_sub(1).and_then(|i| nodes.get(i).copied()).unwrap_or(JsWord::NULL);
        let next = nodes.get(idx + 1).copied().unwrap_or(JsWord::NULL);
        set_own_prop_slot(vm, w, "previousSibling", prev)?;
        set_own_prop_slot(vm, w, "nextSibling", next)?;
    }
    for (idx, &w) in elems.iter().enumerate() {
        let prev = idx.checked_sub(1).and_then(|i| elems.get(i).copied()).unwrap_or(JsWord::NULL);
        let next = elems.get(idx + 1).copied().unwrap_or(JsWord::NULL);
        set_own_prop_slot(vm, w, "previousElementSibling", prev)?;
        set_own_prop_slot(vm, w, "nextElementSibling", next)?;
    }
    Ok(())
}

fn materialize_tree_node(
    vm: &mut RegVm,
    tree: &ParsedTree,
    nid: usize,
    owner_doc: JsWord,
    parent_w: JsWord,
    is_xml: bool,
    depth: usize,
) -> Result<JsWord, JsTrap> {
    if depth > MAX_XML_DEPTH {
        return Ok(JsWord::NULL);
    }
    match tree.nodes.get(nid) {
        Some(ParsedItem::Elem { tag, attrs, children }) => {
            let iface = if is_xml { "Element" } else { "HTMLElement" };
            let obj = alloc_web_obj(vm, iface, iface)?;
            let _ = init_web_kind(vm, obj, iface)?;
            let tag_str = if is_xml { tag.clone() } else { tag.to_ascii_uppercase() };
            let local_str = if is_xml { tag.clone() } else { tag.to_ascii_lowercase() };
            let tag_w = vm.alloc_str(tag_str);
            let local_w = vm.alloc_str(local_str);
            let id_s = attrs
                .iter()
                .find(|(k, _)| k == "id")
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            let cls_s = attrs
                .iter()
                .find(|(k, _)| k == "class")
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            let id_w = vm.alloc_str(id_s);
            let cls_w = vm.alloc_str(cls_s);
            let mut txt = String::new();
            tree_text_content(tree, nid, &mut txt, 0);
            let mut inner = String::new();
            tree_inner_markup(tree, children, &mut inner, 0);
            let mut outer = String::new();
            tree_inner_markup(tree, &[nid], &mut outer, 0);
            let txt_w = vm.alloc_str(txt);
            let inner_w = vm.alloc_str(inner);
            let outer_w = vm.alloc_str(outer);
            let mut child_nodes = Vec::with_capacity(children.len());
            let mut child_elems = Vec::with_capacity(children.len());
            for &cid in children {
                let cw = materialize_tree_node(vm, tree, cid, owner_doc, obj, is_xml, depth + 1)?;
                child_nodes.push(cw);
                if matches!(tree.nodes.get(cid), Some(ParsedItem::Elem { .. })) {
                    child_elems.push(cw);
                }
            }
            link_js_siblings(vm, &child_nodes, &child_elems)?;
            let first_c = child_nodes.first().copied().unwrap_or(JsWord::NULL);
            let last_c = child_nodes.last().copied().unwrap_or(JsWord::NULL);
            let first_ec = child_elems.first().copied().unwrap_or(JsWord::NULL);
            let last_ec = child_elems.last().copied().unwrap_or(JsWord::NULL);
            let cn_arr = vm.alloc_arr(child_nodes)?;
            let ce_arr = vm.alloc_arr(child_elems)?;
            if let Some(oid) = obj.as_obj_id() {
                write_kv_entries(vm, obj, oid, KEY_WEB_ATTRS, attrs, true)?;
            }
            for (k, v) in [
                ("nodeType", JsWord::from_int(1)),
                ("tagName", tag_w),
                ("nodeName", tag_w),
                ("localName", local_w),
                ("id", id_w),
                ("className", cls_w),
                ("innerHTML", inner_w),
                ("outerHTML", outer_w),
                ("textContent", txt_w),
                ("childNodes", cn_arr),
                ("children", ce_arr),
                ("firstChild", first_c),
                ("lastChild", last_c),
                ("firstElementChild", first_ec),
                ("lastElementChild", last_ec),
                ("parentNode", parent_w),
                ("parentElement", if parent_w == owner_doc { JsWord::NULL } else { parent_w }),
                ("ownerDocument", owner_doc),
            ] {
                set_own_prop_slot(vm, obj, k, v)?;
            }
            Ok(obj)
        }
        Some(ParsedItem::Text(t)) => {
            let obj = alloc_web_obj(vm, "Text", "Text")?;
            let tw = vm.alloc_str(t.clone());
            let res = init_char_data_text(vm, obj, &[tw], None)?;
            set_own_prop_slot(vm, res, "parentNode", parent_w)?;
            set_own_prop_slot(vm, res, "parentElement", parent_w)?;
            set_own_prop_slot(vm, res, "ownerDocument", owner_doc)?;
            Ok(res)
        }
        Some(ParsedItem::Comment(c)) => {
            let obj = alloc_web_obj(vm, "Comment", "Comment")?;
            let cw = vm.alloc_str(c.clone());
            let res = init_char_data_comment(vm, obj, &[cw], None)?;
            set_own_prop_slot(vm, res, "parentNode", parent_w)?;
            set_own_prop_slot(vm, res, "parentElement", parent_w)?;
            set_own_prop_slot(vm, res, "ownerDocument", owner_doc)?;
            Ok(res)
        }
        None => Ok(JsWord::NULL),
    }
}

fn find_js_descendant_tag(vm: &RegVm, root: JsWord, want_tag: &str) -> JsWord {
    let mut stack = vec![root];
    let mut steps: usize = 0;
    while let Some(cur) = stack.pop() {
        if steps >= MAX_XML_NODES {
            break;
        }
        steps = steps.saturating_add(1);
        let Some(oid) = cur.as_obj_id() else { continue };
        let is_match = get_obj_str_prop(vm, oid, "localName")
            .is_some_and(|t| t.eq_ignore_ascii_case(want_tag));
        if is_match {
            return cur;
        }
        if let Some(aid) = vm.get_obj_prop_by_name(oid, "children").and_then(|w| w.as_arr_id()) {
            if let Some(items) = vm.arrays.get(aid as usize) {
                for &c in items.iter().rev() {
                    stack.push(c);
                }
            }
        }
    }
    JsWord::NULL
}

/// WHATWG `DOMParser.prototype.parseFromString(str, type)` entry point.
pub(super) fn call_dom_parser_method(
    vm: &mut RegVm,
    _recv: JsWord,
    _oid: u32,
    name: &str,
    args: &[JsWord],
    _doc: Option<&mut Document>,
) -> Result<JsWord, JsTrap> {
    if name != "parseFromString" {
        return Err(JsTrap::TypeError(format!("unknown DOMParser.{name}")));
    }
    let raw = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    let mime = args
        .get(1)
        .copied()
        .filter(|&w| !w.is_nullish())
        .map(|w| vm.format_word(w).trim().to_ascii_lowercase())
        .unwrap_or_else(|| "text/html".to_string());
    let is_xml = matches!(
        mime.as_str(),
        "text/xml" | "application/xml" | "application/xhtml+xml" | "image/svg+xml"
    );
    if !is_xml && mime != "text/html" {
        return Err(JsTrap::TypeError(format!("unsupported DOMParser type: {mime}")));
    }
    let (tree, doc_iface) = if is_xml {
        let t = match parse_xml_strict(&raw) {
            Ok(ok) => ok,
            Err(err) => build_parsererror_tree(err),
        };
        (t, "XMLDocument")
    } else {
        let parsed = crate::parse_html5(&raw);
        (parsed_tree_from_html_doc(&parsed), "HTMLDocument")
    };
    let doc_obj = alloc_web_obj(vm, doc_iface, "HTMLDocument")?;
    let doc_name_w = vm.alloc_str("#document".to_string());
    let ct_w = vm.alloc_str(mime);
    let ready_w = vm.alloc_str("complete".to_string());
    let mut doc_children = Vec::with_capacity(tree.roots.len());
    let mut doc_elems = Vec::with_capacity(tree.roots.len());
    for &rid in &tree.roots {
        let rw = materialize_tree_node(vm, &tree, rid, doc_obj, doc_obj, is_xml, 0)?;
        doc_children.push(rw);
        if matches!(tree.nodes.get(rid), Some(ParsedItem::Elem { .. })) {
            doc_elems.push(rw);
        }
    }
    link_js_siblings(vm, &doc_children, &doc_elems)?;
    let root_elem = doc_elems.first().copied().unwrap_or(JsWord::NULL);
    let (head_w, body_w) = if is_xml {
        (JsWord::NULL, JsWord::NULL)
    } else {
        (
            find_js_descendant_tag(vm, root_elem, "head"),
            find_js_descendant_tag(vm, root_elem, "body"),
        )
    };
    let cn_arr = vm.alloc_arr(doc_children)?;
    let ce_arr = vm.alloc_arr(doc_elems)?;
    for (k, v) in [
        ("nodeType", JsWord::from_int(9)),
        ("nodeName", doc_name_w),
        ("contentType", ct_w),
        ("readyState", ready_w),
        ("documentElement", root_elem),
        ("head", head_w),
        ("body", body_w),
        ("childNodes", cn_arr),
        ("children", ce_arr),
        ("firstChild", root_elem),
        ("lastChild", root_elem),
        ("firstElementChild", root_elem),
        ("lastElementChild", root_elem),
        ("defaultView", JsWord::NULL),
    ] {
        set_own_prop_slot(vm, doc_obj, k, v)?;
    }
    Ok(doc_obj)
}
