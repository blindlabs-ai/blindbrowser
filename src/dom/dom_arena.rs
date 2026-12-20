//! Multi-document arena (`DocId`, `DomRef`, `DomArena`) and strict XML 1.0 parser.

use crate::html_dom::dom_shadow::{DomNodeRole, MAX_DOM_DEPTH, MAX_DOM_NODES};
use crate::html_dom::{Attr, Document, HtmlNamespace, NodeId, NodeKind};

pub const MAX_XML_NODES: usize = 16_384;
pub const MAX_XML_DEPTH: usize = 256;

pub type DocId = usize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct DomRef {
    pub doc: DocId,
    pub node: NodeId,
}

#[derive(Clone, Debug)]
pub struct DomArena {
    docs: Vec<Document>,
}

impl Default for DomArena {
    fn default() -> Self {
        Self::new()
    }
}

impl DomArena {
    pub fn new() -> Self {
        Self::from_main(Document::empty())
    }

    pub fn from_main(doc: Document) -> Self {
        Self { docs: vec![doc] }
    }

    pub fn alloc_html_doc(&mut self) -> DocId {
        let id = self.docs.len();
        self.docs.push(Document::empty());
        id
    }

    pub fn alloc_xml_doc(&mut self) -> DocId {
        let id = self.docs.len();
        let mut d = Document::empty();
        if let Some(r) = d.nodes.get_mut(d.root) {
            r.node_role = DomNodeRole::SubDocument { is_xml: true };
        }
        self.docs.push(d);
        id
    }

    pub fn len(&self) -> usize {
        self.docs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.docs.is_empty()
    }

    pub fn doc(&self, id: DocId) -> Option<&Document> {
        self.docs.get(id)
    }

    pub fn doc_mut(&mut self, id: DocId) -> Option<&mut Document> {
        self.docs.get_mut(id)
    }

    pub fn main(&self) -> &Document {
        &self.docs[0]
    }

    pub fn main_mut(&mut self) -> &mut Document {
        &mut self.docs[0]
    }

    pub fn query_selector(&self, r: DomRef, sel: &str) -> Option<DomRef> {
        self.doc(r.doc)?
            .query_selector_in(r.node, sel)
            .map(|node| DomRef { doc: r.doc, node })
    }

    pub fn query_selector_all(&self, r: DomRef, sel: &str) -> Vec<DomRef> {
        self.doc(r.doc)
            .map(|d| {
                d.query_selector_all_in(r.node, sel)
                    .into_iter()
                    .map(|node| DomRef { doc: r.doc, node })
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn matches(&self, r: DomRef, sel: &str) -> bool {
        self.doc(r.doc)
            .is_some_and(|d| d.matches_selector(r.node, sel))
    }

    pub fn closest(&self, r: DomRef, sel: &str) -> Option<DomRef> {
        self.doc(r.doc)?
            .closest_selector(r.node, sel)
            .map(|node| DomRef { doc: r.doc, node })
    }

    pub fn get_element_by_id(&self, r: DomRef, target_id: &str) -> Option<DomRef> {
        self.doc(r.doc)?
            .get_element_by_id_in(r.node, target_id)
            .map(|node| DomRef { doc: r.doc, node })
    }
}

#[derive(Clone, Debug)]
pub enum ParsedItem {
    Elem {
        tag: String,
        namespace: HtmlNamespace,
        attrs: Vec<(String, String)>,
        children: Vec<usize>,
    },
    Text(String),
    Comment(String),
}

#[derive(Clone, Debug)]
pub struct ParsedTree {
    pub nodes: Vec<ParsedItem>,
    pub roots: Vec<usize>,
}

pub fn decode_xml_entities(raw: &str) -> String {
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

fn push_parsed_child(tree: &mut ParsedTree, parent_id: Option<usize>, child_id: usize) {
    if let Some(pid) = parent_id {
        if let Some(ParsedItem::Elem { children, .. }) = tree.nodes.get_mut(pid) {
            children.push(child_id);
        }
    } else {
        tree.roots.push(child_id);
    }
}

fn resolve_xml_elem_ns(
    tag: &str,
    attrs: &[(String, String)],
    parent_default_ns: HtmlNamespace,
    prefixes: &mut Vec<(String, HtmlNamespace)>,
) -> (HtmlNamespace, HtmlNamespace) {
    let mut default_ns = parent_default_ns;
    for (k, v) in attrs {
        if k == "xmlns" {
            default_ns = HtmlNamespace::from_uri(Some(v.as_str()));
        } else if let Some(pfx) = k.strip_prefix("xmlns:") {
            prefixes.push((pfx.to_string(), HtmlNamespace::from_uri(Some(v.as_str()))));
        }
    }
    let elem_ns = if let Some((pfx, _)) = tag.split_once(':') {
        prefixes
            .iter()
            .rev()
            .find(|(p, _)| p == pfx)
            .map_or(HtmlNamespace::Html, |&(_, ns)| ns)
    } else {
        default_ns
    };
    (elem_ns, default_ns)
}

pub fn parse_xml_strict(raw: &str) -> Result<ParsedTree, &'static str> {
    let src = raw.strip_prefix('\u{FEFF}').unwrap_or(raw);
    let bytes = src.as_bytes();
    let mut tree = ParsedTree {
        nodes: Vec::new(),
        roots: Vec::new(),
    };
    let mut stack: Vec<(usize, String, HtmlNamespace, usize)> = Vec::new();
    let mut prefixes: Vec<(String, HtmlNamespace)> = Vec::new();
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
                push_parsed_child(&mut tree, stack.last().map(|s| s.0), tid);
            }
            continue;
        }
        if src[i..].starts_with("<!--") {
            let Some(end) = src[i + 4..].find("-->") else {
                return Err("unterminated XML comment");
            };
            if tree.nodes.len() < MAX_XML_NODES {
                let cid = tree.nodes.len();
                tree.nodes
                    .push(ParsedItem::Comment(src[i + 4..i + 4 + end].to_string()));
                push_parsed_child(&mut tree, stack.last().map(|s| s.0), cid);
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
                tree.nodes
                    .push(ParsedItem::Text(src[i + 9..i + 9 + end].to_string()));
                push_parsed_child(&mut tree, stack.last().map(|s| s.0), tid);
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
            let Some((_, open_name, _, saved_pfx)) = stack.pop() else {
                return Err("unexpected XML closing tag");
            };
            if open_name != close_name {
                return Err("mismatched XML closing tag");
            }
            prefixes.truncate(saved_pfx);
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
        let saved_pfx = prefixes.len();
        let parent_ns = stack.last().map_or(HtmlNamespace::Html, |s| s.2);
        let (elem_ns, default_ns) = resolve_xml_elem_ns(&tag, &attrs, parent_ns, &mut prefixes);
        let eid = tree.nodes.len();
        tree.nodes.push(ParsedItem::Elem {
            tag: tag.clone(),
            namespace: elem_ns,
            attrs,
            children: Vec::new(),
        });
        push_parsed_child(&mut tree, stack.last().map(|s| s.0), eid);
        if self_close {
            prefixes.truncate(saved_pfx);
        } else {
            stack.push((eid, tag, default_ns, saved_pfx));
        }
        i = next_i;
    }
    if !stack.is_empty() || !root_elem_seen {
        return Err("incomplete XML document");
    }
    Ok(tree)
}

pub fn build_parsererror_tree(msg: &str) -> ParsedTree {
    ParsedTree {
        nodes: vec![
            ParsedItem::Elem {
                tag: "parsererror".to_string(),
                namespace: HtmlNamespace::Html,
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
            let attrs = el
                .attrs
                .iter()
                .map(|a| (a.name.clone(), a.value.clone()))
                .collect();
            out.nodes.push(ParsedItem::Elem {
                tag: el.tag.clone(),
                namespace: el.namespace,
                attrs,
                children: Vec::new(),
            });
            let src_children = if el.namespace == HtmlNamespace::Html && el.tag == "template" {
                doc.template_content(nid)
                    .and_then(|frag| doc.node(frag))
                    .map_or(&node.children, |n| &n.children)
            } else {
                &node.children
            };
            let mut kids = Vec::new();
            for &cid in src_children {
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
        namespace: HtmlNamespace::Html,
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

pub fn parsed_tree_from_html_doc(doc: &Document) -> ParsedTree {
    let mut out = ParsedTree {
        nodes: Vec::new(),
        roots: Vec::new(),
    };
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

pub fn tree_text_content(tree: &ParsedTree, nid: usize, out: &mut String, depth: usize) {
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

pub fn tree_inner_markup(tree: &ParsedTree, children: &[usize], out: &mut String, depth: usize) {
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
            Some(ParsedItem::Elem {
                tag,
                attrs,
                children,
                ..
            }) => {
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

fn populate_subdoc_node(
    doc: &mut Document,
    tree: &ParsedTree,
    tid: usize,
    parent: NodeId,
    is_xml: bool,
    depth: usize,
) -> bool {
    if depth >= MAX_DOM_DEPTH {
        return true;
    }
    if doc.nodes.len() >= MAX_DOM_NODES {
        return false;
    }
    match tree.nodes.get(tid) {
        Some(ParsedItem::Elem {
            tag,
            namespace,
            attrs,
            children,
        }) => {
            let preserve_case = is_xml || *namespace != HtmlNamespace::Html;
            let eid = doc.create_element_ns(tag, *namespace, preserve_case);
            if let Some(el) = doc.element_mut(eid) {
                for (k, v) in attrs {
                    let key = if preserve_case {
                        k.clone()
                    } else {
                        k.to_ascii_lowercase()
                    };
                    if key == "id" {
                        el.id = v.trim().to_string();
                    } else if key == "class" {
                        el.classes = v.split_whitespace().map(str::to_string).collect();
                    } else if key == "style" {
                        el.inline_style = v.clone();
                    }
                    el.attrs.push(Attr {
                        name: key,
                        value: v.clone(),
                    });
                }
            }
            let _ = doc.append_child(parent, eid);
            let child_parent = if !is_xml
                && *namespace == HtmlNamespace::Html
                && tag.eq_ignore_ascii_case("template")
            {
                doc.ensure_template_content(eid).unwrap_or(eid)
            } else {
                eid
            };
            for &cid in children {
                if !populate_subdoc_node(doc, tree, cid, child_parent, is_xml, depth + 1) {
                    return false;
                }
            }
            true
        }
        Some(ParsedItem::Text(t)) => {
            let tid_node = doc.create_text(t);
            let _ = doc.append_child(parent, tid_node);
            true
        }
        Some(ParsedItem::Comment(c)) => {
            let cid_node = doc.create_comment(c);
            let _ = doc.append_child(parent, cid_node);
            true
        }
        None => true,
    }
}

pub fn parse_subdoc_from_tree(
    doc: &mut Document,
    tree: &ParsedTree,
    is_xml: bool,
) -> Option<NodeId> {
    if doc.nodes.len().saturating_add(tree.nodes.len()).saturating_add(1) > MAX_DOM_NODES {
        return None;
    }
    let sub_id = doc.create_sub_document(is_xml);
    for &rid in &tree.roots {
        if !populate_subdoc_node(doc, tree, rid, sub_id, is_xml, 0) {
            return None;
        }
    }
    Some(sub_id)
}

pub fn parse_xml_doc(raw: &str) -> Document {
    let tree = match parse_xml_strict(raw) {
        Ok(t) => t,
        Err(msg) => build_parsererror_tree(msg),
    };
    let mut doc = Document::empty();
    if let Some(r) = doc.nodes.get_mut(doc.root) {
        r.node_role = DomNodeRole::SubDocument { is_xml: true };
    }
    let root = doc.root;
    for &rid in &tree.roots {
        if !populate_subdoc_node(&mut doc, &tree, rid, root, true, 0) {
            break;
        }
    }
    doc
}
