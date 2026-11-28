//! Full HTML5 tree builder with implicit-close rules, form semantics, declarative Shadow DOM,
//! and entity decoding.

pub use crate::html5_entities::{decode_html_entities, is_html5_void_tag};
pub use crate::html5_forms::{extract_forms, FormField, FormModel};

use crate::html5_entities::{advance_past, find_tag_end};
use crate::html5_forms::sync_form_controls;
use crate::html_dom::{
    assign_slots, shadow_root_ancestor, Document, DomNodeRole, NodeId, ScriptTag, ShadowMode,
};
use crate::html_sanitize::{is_blocked_tag, is_dangerous_url, is_zerojs_script_type, parse_attrs};

pub fn parse_html5(html: &str) -> Document {
    parse_html5_inner(html, true)
}

/// Parses an HTML5 fragment for sanitized `innerHTML` injection: strips `<script>` execution
/// vectors and blocked elements while retaining safe DOM nodes and scoped `<style>` text.
pub fn parse_html5_fragment(html: &str) -> Document {
    parse_html5_inner(html, false)
}

fn parse_html5_inner(html: &str, collect_scripts: bool) -> Document {
    let mut doc = Document::empty();
    let mut stack: Vec<NodeId> = vec![doc.root];
    let mut skip_tag: Option<String> = None;
    let (bytes, mut i) = (html.as_bytes(), 0usize);
    while i < bytes.len() {
        if bytes.get(i).copied().unwrap_or(0) != b'<' {
            let start = i;
            while i < bytes.len() && bytes.get(i).copied().unwrap_or(0) != b'<' {
                i = i.saturating_add(1);
            }
            if skip_tag.is_none() {
                if let Some(text) = html
                    .get(start..i)
                    .map(decode_html_entities)
                    .filter(|t| !t.trim().is_empty())
                {
                    let parent = stack.last().copied().unwrap_or(doc.root);
                    let tid = doc.create_text(&text);
                    let _ = doc.append_child(parent, tid);
                }
            }
            continue;
        }
        if html.get(i..).is_some_and(|s| s.starts_with("<!--")) {
            i = advance_past(html, i.saturating_add(4), "-->");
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
            handle_close_tag(&mut doc, &mut stack, &mut skip_tag, close_name);
            continue;
        }
        let self_close = trimmed.ends_with('/');
        let body = trimmed.trim_end_matches('/').trim();
        let (tag_raw, attr_str) = body
            .find(|c: char| c.is_ascii_whitespace())
            .map_or((body, ""), |p| {
                (body.get(..p).unwrap_or(body), body.get(p..).unwrap_or(""))
            });
        let tag = tag_raw.to_ascii_lowercase();
        if tag.is_empty() || skip_tag.is_some() {
            continue;
        }
        if is_blocked_tag(&tag) {
            doc.stats.stripped_tags = doc.stats.stripped_tags.saturating_add(1);
            if !self_close && !is_html5_void_tag(&tag) {
                skip_tag = Some(tag);
            }
            continue;
        }
        if tag == "script" || tag == "style" {
            let pat = if tag == "script" { "</script" } else { "</style" };
            let rest = html.get(i..).unwrap_or("");
            let (raw_body, next_i) = match rest.to_ascii_lowercase().find(pat) {
                Some(off) => (
                    rest.get(..off).unwrap_or("").to_string(),
                    advance_past(html, i.saturating_add(off), ">"),
                ),
                None => (rest.to_string(), html.len()),
            };
            i = next_i;
            let active_parent = stack.last().copied().unwrap_or(doc.root);
            handle_raw_block(&mut doc, active_parent, &tag, attr_str, raw_body, collect_scripts);
            continue;
        }
        if tag == "template" {
            let parsed_attrs = parse_attrs(attr_str);
            if let Some((_, mode_raw)) = parsed_attrs
                .iter()
                .find(|(k, _)| k == "shadowrootmode" || k == "shadowroot")
            {
                let mode = if mode_raw.trim().eq_ignore_ascii_case("closed") {
                    ShadowMode::Closed
                } else {
                    ShadowMode::Open
                };
                let host = stack.last().copied().unwrap_or(doc.root);
                if let Ok(sr_id) = doc.attach_shadow(host, mode) {
                    if !self_close {
                        stack.push(sr_id);
                    }
                    continue;
                }
            }
        }
        apply_implicit_close(&doc, &mut stack, &tag);
        let parent = stack.last().copied().unwrap_or(doc.root);
        let eid = doc.create_element(&tag);
        for (k, v) in parse_attrs(attr_str) {
            let _ = doc.set_attr(eid, &k, &decode_html_entities(&v));
        }
        let _ = doc.append_child(parent, eid);
        if !self_close && !is_html5_void_tag(&tag) {
            stack.push(eid);
        }
    }
    sync_form_controls(&mut doc);
    doc
}

fn handle_close_tag(
    doc: &mut Document,
    stack: &mut Vec<NodeId>,
    skip_tag: &mut Option<String>,
    close_name: &str,
) {
    let cname = close_name.trim().to_ascii_lowercase();
    if skip_tag.as_deref() == Some(cname.as_str()) {
        *skip_tag = None;
    } else if skip_tag.is_none() {
        let mut pos = stack.len();
        while pos > 1 {
            pos = pos.saturating_sub(1);
            let Some(nid) = stack.get(pos).copied() else {
                continue;
            };
            if cname == "template" {
                if let Some(DomNodeRole::ShadowRoot { host, .. }) = doc.node(nid).map(|n| n.node_role) {
                    stack.truncate(pos);
                    assign_slots(doc, host);
                    break;
                }
            }
            if doc.element(nid).is_some_and(|e| e.tag == cname) {
                stack.truncate(pos);
                break;
            }
        }
    }
}

fn apply_implicit_close(doc: &Document, stack: &mut Vec<NodeId>, next_tag: &str) {
    if matches!(
        next_tag,
        "address" | "article" | "aside" | "blockquote" | "details" | "dialog" | "dd" | "div"
            | "dl" | "dt" | "fieldset" | "figcaption" | "figure" | "footer" | "form" | "h1"
            | "h2" | "h3" | "h4" | "h5" | "h6" | "header" | "hr" | "li" | "main" | "nav"
            | "ol" | "p" | "pre" | "section" | "table" | "ul"
    ) {
        pop_in_scope(doc, stack, &["p"], &["table", "td", "th", "button", "li", "section"]);
    }
    match next_tag {
        "li" => pop_in_scope(doc, stack, &["li"], &["ul", "ol", "menu"]),
        "dt" | "dd" => pop_in_scope(doc, stack, &["dt", "dd"], &["dl"]),
        "option" => pop_in_scope(doc, stack, &["option"], &["select", "optgroup"]),
        "optgroup" => pop_in_scope(doc, stack, &["option", "optgroup"], &["select"]),
        "td" | "th" => pop_in_scope(doc, stack, &["td", "th"], &["tr", "table"]),
        "tr" => pop_in_scope(doc, stack, &["td", "th", "tr"], &["thead", "tbody", "tfoot", "table"]),
        "thead" | "tbody" | "tfoot" => {
            pop_in_scope(doc, stack, &["td", "th", "tr", "thead", "tbody", "tfoot"], &["table"]);
        }
        _ => {}
    }
}

fn pop_in_scope(doc: &Document, stack: &mut Vec<NodeId>, targets: &[&str], barriers: &[&str]) {
    let mut pos = stack.len();
    while pos > 1 {
        pos = pos.saturating_sub(1);
        let Some(nid) = stack.get(pos).copied() else {
            continue;
        };
        if doc.is_shadow_root(nid) {
            return;
        }
        let Some(el) = doc.element(nid) else {
            continue;
        };
        if targets.iter().any(|&t| t == el.tag) {
            stack.truncate(pos);
            return;
        }
        if barriers.iter().any(|&b| b == el.tag) {
            return;
        }
    }
}

fn handle_raw_block(
    doc: &mut Document,
    active_parent: NodeId,
    tag: &str,
    attr_str: &str,
    raw_body: String,
    collect_scripts: bool,
) {
    let attrs = parse_attrs(attr_str);
    if tag == "script" {
        if !collect_scripts {
            doc.stats.stripped_tags = doc.stats.stripped_tags.saturating_add(1);
            return;
        }
        let ok = attrs
            .iter()
            .find(|(k, _)| k == "type")
            .map(|(_, v)| is_zerojs_script_type(v))
            .unwrap_or(true);
        if let Some((_, raw_src)) = attrs.iter().find(|(k, _)| k == "src") {
            let clean_src = decode_html_entities(raw_src).trim().to_string();
            if is_dangerous_url(&clean_src) {
                doc.stats.stripped_urls = doc.stats.stripped_urls.saturating_add(1);
            } else if ok && !clean_src.is_empty() {
                doc.script_tags.push(ScriptTag::External(clean_src));
            }
        } else if ok && !raw_body.trim().is_empty() {
            doc.scripts.push(raw_body.clone());
            doc.script_tags.push(ScriptTag::Inline(raw_body));
            doc.stats.script_blocks = doc.stats.script_blocks.saturating_add(1);
        }
    } else if !raw_body.trim().is_empty() {
        if let Some(sr_id) = shadow_root_ancestor(doc, active_parent) {
            doc.shadow_styles.push((sr_id, raw_body));
        } else {
            doc.styles.push(raw_body);
        }
    }
}
