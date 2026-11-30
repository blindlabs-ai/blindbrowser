//! HTML5 tokenizer building a sanitized arena Document.

use crate::html_dom::{Document, NodeId, ScriptTag};
use crate::html_sanitize::{
    decode_entities, is_allowed_script_attrs, is_blocked_tag, is_void_tag, parse_attrs,
    parse_html_comment,
};

pub fn parse_html_sanitized(html: &str) -> Document {
    let mut doc = Document::empty();
    let mut stack: Vec<NodeId> = vec![doc.root];
    let mut skip_tag: Option<String> = None;
    let bytes = html.as_bytes();
    let mut i: usize = 0;

    while i < bytes.len() {
        let ch = bytes.get(i).copied().unwrap_or(0);
        if ch != b'<' {
            let start = i;
            while i < bytes.len() && bytes.get(i).copied().unwrap_or(0) != b'<' {
                i = i.saturating_add(1);
            }
            if skip_tag.is_none() {
                if let Some(raw) = html.get(start..i) {
                    let text = decode_entities(raw);
                    if !text.trim().is_empty() {
                        let parent = stack.last().copied().unwrap_or(doc.root);
                        let tid = doc.create_text(&text);
                        let _ = doc.append_child(parent, tid);
                    }
                }
            }
            continue;
        }
        if html.get(i..).is_some_and(|s| s.starts_with("<!--")) {
            let (data, next_i) = parse_html_comment(html, i);
            i = next_i;
            if skip_tag.is_none() {
                let parent = stack.last().copied().unwrap_or(doc.root);
                let cid = doc.create_comment(data);
                let _ = doc.append_child(parent, cid);
            }
            continue;
        }
        if html.get(i..).is_some_and(|s| s.starts_with("<!")) {
            i = advance_past(html, i.saturating_add(2), ">");
            continue;
        }
        let end = find_tag_end(bytes, i.saturating_add(1));
        let Some(inside) = html.get(i.saturating_add(1)..end) else {
            break;
        };
        i = end.saturating_add(1);
        let trimmed = inside.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(close_name) = trimmed.strip_prefix('/') {
            let cname = close_name.trim().to_ascii_lowercase();
            if skip_tag.as_deref() == Some(cname.as_str()) {
                skip_tag = None;
            } else if skip_tag.is_none() {
                pop_matching(&doc, &mut stack, &cname);
            }
            continue;
        }
        let self_close = trimmed.ends_with('/');
        let body = trimmed.trim_end_matches('/').trim();
        let (tag_raw, attr_str) = split_tag_and_attrs(body);
        let tag = tag_raw.to_ascii_lowercase();
        if tag.is_empty() || skip_tag.is_some() {
            continue;
        }
        if is_blocked_tag(&tag) {
            doc.stats.stripped_tags = doc.stats.stripped_tags.saturating_add(1);
            if !self_close && !is_void_tag(&tag) {
                skip_tag = Some(tag);
            }
            continue;
        }
        if tag == "script" || tag == "style" {
            let close_pat = if tag == "script" { "</script" } else { "</style" };
            let (raw_body, next_i) = read_raw_until_close(html, i, close_pat);
            i = next_i;
            handle_raw_block(&mut doc, &tag, attr_str, raw_body);
            continue;
        }
        let parent = stack.last().copied().unwrap_or(doc.root);
        let eid = doc.create_element(&tag);
        for (k, v) in parse_attrs(attr_str) {
            let _ = doc.set_attr(eid, &k, &decode_entities(&v));
        }
        let _ = doc.append_child(parent, eid);
        if !self_close && !is_void_tag(&tag) {
            stack.push(eid);
        }
    }
    doc
}

fn handle_raw_block(doc: &mut Document, tag: &str, attr_str: &str, raw_body: String) {
    let attrs = parse_attrs(attr_str);
    if tag == "script" {
        let allowed_type = is_allowed_script_attrs(&attrs);
        let has_src = attrs.iter().any(|(k, _)| k == "src");
        if has_src {
            doc.stats.stripped_urls = doc.stats.stripped_urls.saturating_add(1);
        } else if allowed_type && !raw_body.trim().is_empty() {
            doc.scripts.push(raw_body.clone());
            doc.script_tags.push(ScriptTag::Inline(raw_body));
            doc.stats.script_blocks = doc.stats.script_blocks.saturating_add(1);
        }
    } else if !raw_body.trim().is_empty() {
        doc.styles.push(raw_body);
    }
}

fn pop_matching(doc: &Document, stack: &mut Vec<NodeId>, close_tag: &str) {
    let mut pos = stack.len();
    while pos > 1 {
        pos = pos.saturating_sub(1);
        if let Some(&nid) = stack.get(pos) {
            if doc.element(nid).is_some_and(|e| e.tag == close_tag) {
                stack.truncate(pos);
                return;
            }
        }
    }
}

fn advance_past(html: &str, start: usize, marker: &str) -> usize {
    let Some(rest) = html.get(start..) else {
        return html.len();
    };
    match rest.find(marker) {
        Some(off) => start.saturating_add(off).saturating_add(marker.len()),
        None => html.len(),
    }
}

fn find_tag_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        let b = bytes.get(i).copied().unwrap_or(0);
        if let Some(q) = quote {
            if b == q {
                quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            quote = Some(b);
        } else if b == b'>' {
            return i;
        }
        i = i.saturating_add(1);
    }
    bytes.len()
}

fn read_raw_until_close(html: &str, start: usize, close_pat: &str) -> (String, usize) {
    let Some(rest) = html.get(start..) else {
        return (String::new(), html.len());
    };
    match rest.to_ascii_lowercase().find(close_pat) {
        Some(off) => {
            let body = rest.get(..off).unwrap_or("").to_string();
            let after_tag = advance_past(html, start.saturating_add(off), ">");
            (body, after_tag)
        }
        None => (rest.to_string(), html.len()),
    }
}

fn split_tag_and_attrs(body: &str) -> (&str, &str) {
    match body.find(|c: char| c.is_ascii_whitespace()) {
        Some(pos) => (body.get(..pos).unwrap_or(body), body.get(pos..).unwrap_or("")),
        None => (body, ""),
    }
}
