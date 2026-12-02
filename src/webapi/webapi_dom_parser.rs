//! WHATWG `DOMParser` (`text/html` + XML 1.0) and detached JS-DOM CSS selector engine.

use crate::constants::webapi::KEY_WEB_ATTRS;
use super::webapi_dom_nodes::{init_char_data_comment, init_char_data_text, init_web_kind};
use super::webapi_events::{alloc_web_obj, get_obj_str_prop};
use super::webapi_headers_usp::{read_kv_entries, write_kv_entries};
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Combinator {
    Descendant,
    Child,
    Adjacent,
    Sibling,
}

fn parse_selector_chain(group: &str) -> Vec<(Option<Combinator>, String)> {
    let bytes = group.as_bytes();
    let mut parts = Vec::new();
    let mut i: usize = 0;
    let mut pending_comb: Option<Combinator> = None;
    let mut quote: Option<u8> = None;
    let mut bracket: usize = 0;

    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            if pending_comb.is_none() && !parts.is_empty() {
                pending_comb = Some(Combinator::Descendant);
            }
            i = i.saturating_add(1);
        }
        if i >= bytes.len() {
            break;
        }
        let comb = match bytes[i] {
            b'>' => Some(Combinator::Child),
            b'+' => Some(Combinator::Adjacent),
            b'~' => Some(Combinator::Sibling),
            _ => None,
        };
        if let Some(c) = comb {
            pending_comb = Some(c);
            i = i.saturating_add(1);
            continue;
        }
        let start = i;
        while i < bytes.len() {
            let b = bytes[i];
            if let Some(q) = quote {
                i = if b == b'\\' { i.saturating_add(2) } else { i.saturating_add(1) };
                if b == q {
                    quote = None;
                }
                continue;
            }
            if b == b'"' || b == b'\'' {
                quote = Some(b);
            } else if b == b'[' {
                bracket = bracket.saturating_add(1);
            } else if b == b']' {
                bracket = bracket.saturating_sub(1);
            } else if bracket == 0 && (b.is_ascii_whitespace() || matches!(b, b'>' | b'+' | b'~')) {
                break;
            }
            i = i.saturating_add(1);
        }
        let tok = group[start..i].trim();
        if !tok.is_empty() {
            let c = if parts.is_empty() {
                None
            } else {
                pending_comb.or(Some(Combinator::Descendant))
            };
            parts.push((c, tok.to_string()));
            pending_comb = None;
        }
    }
    parts
}

fn split_top_selector_groups(selector: &str) -> Vec<Vec<(Option<Combinator>, String)>> {
    let mut groups = Vec::new();
    let bytes = selector.as_bytes();
    let mut start: usize = 0;
    let mut i: usize = 0;
    let mut bracket: usize = 0;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            i = if b == b'\\' { i.saturating_add(2) } else { i.saturating_add(1) };
            if b == q {
                quote = None;
            }
            continue;
        }
        if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'[' {
            bracket = bracket.saturating_add(1);
        } else if b == b']' {
            bracket = bracket.saturating_sub(1);
        } else if b == b',' && bracket == 0 {
            let chain = parse_selector_chain(&selector[start..i]);
            if !chain.is_empty() {
                groups.push(chain);
            }
            start = i + 1;
        }
        i = i.saturating_add(1);
    }
    let tail = parse_selector_chain(&selector[start..]);
    if !tail.is_empty() {
        groups.push(tail);
    }
    groups
}

fn lookup_js_elem_attr(vm: &RegVm, oid: u32, name: &str) -> Option<String> {
    let attrs = read_kv_entries(vm, oid, KEY_WEB_ATTRS);
    if let Some((_, v)) = attrs.into_iter().find(|(k, _)| k.eq_ignore_ascii_case(name)) {
        return Some(v);
    }
    if name.eq_ignore_ascii_case("id") {
        let id = get_obj_str_prop(vm, oid, "id").unwrap_or_default();
        if !id.is_empty() {
            return Some(id);
        }
    }
    if name.eq_ignore_ascii_case("class") {
        let cls = get_obj_str_prop(vm, oid, "className").unwrap_or_default();
        if !cls.is_empty() {
            return Some(cls);
        }
    }
    None
}

fn match_js_attr(vm: &RegVm, oid: u32, inside: &str) -> bool {
    let s = inside.trim();
    if s.is_empty() {
        return false;
    }
    let bytes = s.as_bytes();
    let mut i: usize = 0;
    while i < bytes.len()
        && !bytes[i].is_ascii_whitespace()
        && !matches!(bytes[i], b'=' | b'~' | b'|' | b'^' | b'$' | b'*')
    {
        i = i.saturating_add(1);
    }
    let attr_name = s[..i].trim();
    let Some(actual) = lookup_js_elem_attr(vm, oid, attr_name) else {
        return false;
    };
    let rest = s[i..].trim_start();
    if rest.is_empty() {
        return true;
    }
    let (op, raw_val) = if let Some(r) = rest.strip_prefix('=') {
        ("=", r.trim())
    } else if let Some(p) = rest
        .get(..2)
        .filter(|p| matches!(*p, "*=" | "^=" | "$=" | "~=" | "|="))
    {
        (p, rest[2..].trim())
    } else {
        return false;
    };
    let (want, ci) = if let Some(q) = raw_val.chars().next().filter(|c| matches!(c, '"' | '\'')) {
        let Some(end) = raw_val[1..].find(q) else { return false };
        let flag = raw_val[1 + end + 1..].trim();
        (&raw_val[1..1 + end], flag.eq_ignore_ascii_case("i"))
    } else {
        let mut parts = raw_val.split_whitespace();
        let v = parts.next().unwrap_or("");
        let f = parts.next().unwrap_or("");
        (v, f.eq_ignore_ascii_case("i"))
    };
    let (a, w) = if ci {
        (actual.to_ascii_lowercase(), want.to_ascii_lowercase())
    } else {
        (actual, want.to_string())
    };
    match op {
        "=" => a == w,
        "*=" => !w.is_empty() && a.contains(&w),
        "^=" => !w.is_empty() && a.starts_with(&w),
        "$=" => !w.is_empty() && a.ends_with(&w),
        "~=" => !w.is_empty() && a.split_whitespace().any(|t| t == w),
        "|=" => a == w || a.strip_prefix(&w).is_some_and(|r| r.starts_with('-')),
        _ => false,
    }
}

fn is_js_element(vm: &RegVm, word: JsWord) -> bool {
    let Some(oid) = word.as_obj_id() else { return false };
    vm.get_obj_prop_by_name(oid, "nodeType").and_then(|w| w.as_int()) == Some(1)
}

fn match_js_simple(vm: &RegVm, node: JsWord, simple: &str, scope: JsWord) -> bool {
    let Some(oid) = node.as_obj_id() else { return false };
    if !is_js_element(vm, node) {
        return false;
    }
    let bytes = simple.as_bytes();
    let mut i: usize = 0;
    if !matches!(bytes.first().copied(), Some(b'#' | b'.' | b'[' | b':')) {
        if bytes.first().copied() == Some(b'*') {
            i = 1;
        } else {
            while i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b'[' | b':' | b'*') {
                i = i.saturating_add(1);
            }
            let want_tag = &simple[..i];
            let local = get_obj_str_prop(vm, oid, "localName")
                .or_else(|| get_obj_str_prop(vm, oid, "tagName"))
                .unwrap_or_default();
            if want_tag.is_empty() || !local.eq_ignore_ascii_case(want_tag) {
                return false;
            }
        }
    }
    while i < bytes.len() {
        match bytes[i] {
            b'#' => {
                let start = i + 1;
                i = start;
                while i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b'[' | b':') {
                    i = i.saturating_add(1);
                }
                let want = &simple[start..i];
                let got = get_obj_str_prop(vm, oid, "id").unwrap_or_default();
                if want.is_empty() || got != want {
                    return false;
                }
            }
            b'.' => {
                let start = i + 1;
                i = start;
                while i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b'[' | b':') {
                    i = i.saturating_add(1);
                }
                let want = &simple[start..i];
                let cls = get_obj_str_prop(vm, oid, "className").unwrap_or_default();
                if want.is_empty() || !cls.split_whitespace().any(|c| c == want) {
                    return false;
                }
            }
            b'[' => {
                let mut j = i + 1;
                let mut q: Option<u8> = None;
                while j < bytes.len() {
                    let b = bytes[j];
                    if let Some(qc) = q {
                        j = if b == b'\\' { j.saturating_add(2) } else { j.saturating_add(1) };
                        if b == qc {
                            q = None;
                        }
                        continue;
                    }
                    if b == b'"' || b == b'\'' {
                        q = Some(b);
                    } else if b == b']' {
                        break;
                    }
                    j = j.saturating_add(1);
                }
                if j >= bytes.len() || !match_js_attr(vm, oid, &simple[i + 1..j]) {
                    return false;
                }
                i = j + 1;
            }
            b':' => {
                let start = i + 1;
                i = start;
                while i < bytes.len() && !matches!(bytes[i], b'#' | b'.' | b'[' | b':') {
                    i = i.saturating_add(1);
                }
                let pseudo = &simple[start..i];
                match pseudo {
                    "root" => {
                        let parent = vm
                            .get_obj_prop_by_name(oid, "parentNode")
                            .unwrap_or(JsWord::NULL);
                        let p_is_doc = parent
                            .as_obj_id()
                            .and_then(|po| vm.get_obj_prop_by_name(po, "nodeType"))
                            .and_then(|w| w.as_int())
                            == Some(9);
                        if !parent.is_nullish() && !p_is_doc {
                            return false;
                        }
                    }
                    "scope" => {
                        if node != scope {
                            return false;
                        }
                    }
                    "first-child" => {
                        let prev = vm.get_obj_prop_by_name(oid, "previousElementSibling");
                        if prev.is_some_and(|w| !w.is_nullish()) {
                            return false;
                        }
                    }
                    "last-child" => {
                        let next = vm.get_obj_prop_by_name(oid, "nextElementSibling");
                        if next.is_some_and(|w| !w.is_nullish()) {
                            return false;
                        }
                    }
                    "empty" => {
                        let has = vm
                            .get_obj_prop_by_name(oid, "childNodes")
                            .and_then(|w| w.as_arr_id())
                            .and_then(|aid| vm.arrays.get(aid as usize))
                            .is_some_and(|a| !a.is_empty());
                        if has {
                            return false;
                        }
                    }
                    _ => return false,
                }
            }
            _ => return false,
        }
    }
    true
}

fn match_js_chain(
    vm: &RegVm,
    node: JsWord,
    chain: &[(Option<Combinator>, String)],
    idx: usize,
    scope: JsWord,
) -> bool {
    let Some((_, simple)) = chain.get(idx) else { return false };
    if !match_js_simple(vm, node, simple, scope) {
        return false;
    }
    if idx == 0 {
        return true;
    }
    let Some(comb) = chain[idx].0 else { return false };
    let Some(oid) = node.as_obj_id() else { return false };
    match comb {
        Combinator::Child => {
            let parent = vm.get_obj_prop_by_name(oid, "parentNode").unwrap_or(JsWord::NULL);
            let scope_oid = scope.as_obj_id().unwrap_or(u32::MAX);
            let valid_parent = parent
                .as_obj_id()
                .is_some_and(|po| is_js_element(vm, parent) || po == scope_oid);
            let target = if valid_parent { parent } else { JsWord::NULL };
            !target.is_nullish() && match_js_chain(vm, target, chain, idx - 1, scope)
        }
        Combinator::Descendant => {
            let mut cur = vm.get_obj_prop_by_name(oid, "parentNode").unwrap_or(JsWord::NULL);
            let mut hops: usize = 0;
            while let Some(coid) = cur.as_obj_id() {
                if is_js_element(vm, cur) && match_js_chain(vm, cur, chain, idx - 1, scope) {
                    return true;
                }
                hops = hops.saturating_add(1);
                if hops >= MAX_XML_DEPTH {
                    break;
                }
                cur = vm.get_obj_prop_by_name(coid, "parentNode").unwrap_or(JsWord::NULL);
            }
            false
        }
        Combinator::Adjacent => {
            let prev = vm
                .get_obj_prop_by_name(oid, "previousElementSibling")
                .unwrap_or(JsWord::NULL);
            !prev.is_nullish() && match_js_chain(vm, prev, chain, idx - 1, scope)
        }
        Combinator::Sibling => {
            let mut cur = vm
                .get_obj_prop_by_name(oid, "previousElementSibling")
                .unwrap_or(JsWord::NULL);
            let mut hops: usize = 0;
            while let Some(coid) = cur.as_obj_id() {
                if match_js_chain(vm, cur, chain, idx - 1, scope) {
                    return true;
                }
                hops = hops.saturating_add(1);
                if hops >= MAX_XML_NODES {
                    break;
                }
                cur = vm
                    .get_obj_prop_by_name(coid, "previousElementSibling")
                    .unwrap_or(JsWord::NULL);
            }
            false
        }
    }
}

fn collect_js_descendants(vm: &RegVm, root: JsWord, out: &mut Vec<JsWord>) {
    let Some(roid) = root.as_obj_id() else { return };
    let initial = vm
        .get_obj_prop_by_name(roid, "children")
        .and_then(|w| w.as_arr_id())
        .and_then(|aid| vm.arrays.get(aid as usize))
        .cloned()
        .unwrap_or_default();
    let mut stack: Vec<JsWord> = initial.into_iter().rev().collect();
    while let Some(cur) = stack.pop() {
        if out.len() >= MAX_XML_NODES {
            break;
        }
        if is_js_element(vm, cur) {
            out.push(cur);
        }
        if let Some(coid) = cur.as_obj_id() {
            if let Some(kids) = vm
                .get_obj_prop_by_name(coid, "children")
                .and_then(|w| w.as_arr_id())
                .and_then(|aid| vm.arrays.get(aid as usize))
            {
                for &k in kids.iter().rev() {
                    stack.push(k);
                }
            }
        }
    }
}

fn resolve_scope_word(vm: &RegVm, root: JsWord) -> JsWord {
    let Some(roid) = root.as_obj_id() else { return root };
    let is_doc = vm.get_obj_prop_by_name(roid, "nodeType").and_then(|w| w.as_int()) == Some(9);
    if is_doc {
        vm.get_obj_prop_by_name(roid, "documentElement")
            .filter(|w| !w.is_nullish())
            .unwrap_or(root)
    } else {
        root
    }
}

/// Evaluates `querySelector` / `querySelectorAll` on a detached JS `Document`, `Element`,
/// or `DocumentFragment`.
pub(super) fn js_dom_query_selector(
    vm: &RegVm,
    root: JsWord,
    selector: &str,
    first_only: bool,
) -> Vec<JsWord> {
    let groups = split_top_selector_groups(selector);
    if groups.is_empty() {
        return Vec::new();
    }
    let scope = resolve_scope_word(vm, root);
    let mut candidates = Vec::new();
    collect_js_descendants(vm, root, &mut candidates);
    let mut out = Vec::new();
    for cand in candidates {
        let hit = groups
            .iter()
            .any(|g| match_js_chain(vm, cand, g, g.len().saturating_sub(1), scope));
        if hit {
            out.push(cand);
            if first_only {
                break;
            }
        }
    }
    out
}

/// Evaluates `Element.prototype.matches` / `closest` on a detached JS DOM element.
pub(super) fn js_dom_matches(vm: &RegVm, elem: JsWord, selector: &str) -> bool {
    let groups = split_top_selector_groups(selector);
    if groups.is_empty() || !is_js_element(vm, elem) {
        return false;
    }
    groups
        .iter()
        .any(|g| match_js_chain(vm, elem, g, g.len().saturating_sub(1), elem))
}

/// Evaluates `Element.prototype.closest` on a detached JS DOM element.
pub(super) fn js_dom_closest(vm: &RegVm, elem: JsWord, selector: &str) -> JsWord {
    let groups = split_top_selector_groups(selector);
    if groups.is_empty() {
        return JsWord::NULL;
    }
    let mut cur = elem;
    let mut hops: usize = 0;
    while let Some(oid) = cur.as_obj_id() {
        if is_js_element(vm, cur)
            && groups
                .iter()
                .any(|g| match_js_chain(vm, cur, g, g.len().saturating_sub(1), cur))
        {
            return cur;
        }
        hops = hops.saturating_add(1);
        if hops >= MAX_XML_DEPTH {
            break;
        }
        cur = vm.get_obj_prop_by_name(oid, "parentElement").unwrap_or(JsWord::NULL);
    }
    JsWord::NULL
}

/// Evaluates `getElementsByTagName`, `getElementsByClassName`, or `getElementById`
/// on detached JS DOM.
pub(super) fn js_dom_query_by_kind(
    vm: &RegVm,
    root: JsWord,
    kind: &str,
    arg: &str,
) -> Vec<JsWord> {
    let mut candidates = Vec::new();
    collect_js_descendants(vm, root, &mut candidates);
    match kind {
        "tag" => {
            let t = arg.trim();
            candidates
                .into_iter()
                .filter(|&w| {
                    t == "*"
                        || w.as_obj_id()
                            .and_then(|oid| get_obj_str_prop(vm, oid, "localName"))
                            .is_some_and(|ln| ln.eq_ignore_ascii_case(t))
                })
                .collect()
        }
        "class" => {
            let want: Vec<&str> = arg.split_whitespace().collect();
            if want.is_empty() {
                return Vec::new();
            }
            candidates
                .into_iter()
                .filter(|&w| {
                    w.as_obj_id()
                        .and_then(|oid| get_obj_str_prop(vm, oid, "className"))
                        .is_some_and(|cls| {
                            want.iter()
                                .all(|c| cls.split_whitespace().any(|x| x == *c))
                        })
                })
                .collect()
        }
        "id" => {
            if arg.is_empty() {
                return Vec::new();
            }
            candidates
                .into_iter()
                .find(|&w| {
                    w.as_obj_id()
                        .and_then(|oid| get_obj_str_prop(vm, oid, "id"))
                        .is_some_and(|id| id == arg)
                })
                .into_iter()
                .collect()
        }
        _ => Vec::new(),
    }
}

/// Shared JS-DOM selector/traversal method dispatcher for detached `Document`, `Element`,
/// and `DocumentFragment`.
pub(super) fn try_js_dom_query_method(
    vm: &mut RegVm,
    recv: JsWord,
    name: &str,
    args: &[JsWord],
) -> Result<Option<JsWord>, JsTrap> {
    let arg = args.first().map(|&w| vm.format_word(w)).unwrap_or_default();
    match name {
        "querySelector" => Ok(Some(
            js_dom_query_selector(vm, recv, &arg, true)
                .into_iter()
                .next()
                .unwrap_or(JsWord::NULL),
        )),
        "querySelectorAll" => Ok(Some(vm.alloc_arr(js_dom_query_selector(
            vm, recv, &arg, false,
        ))?)),
        "getElementsByTagName" => Ok(Some(vm.alloc_arr(js_dom_query_by_kind(
            vm, recv, "tag", &arg,
        ))?)),
        "getElementsByClassName" => Ok(Some(vm.alloc_arr(js_dom_query_by_kind(
            vm, recv, "class", &arg,
        ))?)),
        "getElementById" => Ok(Some(
            js_dom_query_by_kind(vm, recv, "id", &arg)
                .into_iter()
                .next()
                .unwrap_or(JsWord::NULL),
        )),
        "matches" => Ok(Some(JsWord::from_bool(js_dom_matches(vm, recv, &arg)))),
        "closest" => Ok(Some(js_dom_closest(vm, recv, &arg))),
        _ => Ok(None),
    }
}
