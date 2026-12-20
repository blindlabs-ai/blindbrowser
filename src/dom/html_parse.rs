//! Sanitized HTML parser and HTML5 TreeBuilder dispatch.

use crate::html5_entities::{advance_past, find_raw_close_end, find_tag_end, replace_nul_fffd};
use crate::dom::html5_tree_state::{ParseOpts, TreeBuilder};
use crate::html_dom::{
    assign_slots, shadow_root_ancestor, Document, DomNodeRole, NodeId, NodeKind, ScriptExecMode,
    ScriptTag, ShadowMode,
};
use crate::html_sanitize::{
    decode_entities, is_allowed_script_attrs, is_blocked_tag, is_void_tag, parse_attrs,
    parse_html_comment,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HtmlParseMode {
    Sanitized,
    Html5 { collect_scripts: bool },
}

pub fn parse_html_sanitized(html: &str) -> Document {
    parse_html_with_mode(html, HtmlParseMode::Sanitized)
}

fn append_text_run(doc: &mut Document, stack: &[NodeId], text: &str) {
    let parent = stack.last().copied().unwrap_or(doc.root);
    if let Some(last_cid) = doc.node(parent).and_then(|n| n.children.last().copied()) {
        if let Some(NodeKind::Text(ref mut prev)) =
            doc.nodes.get_mut(last_cid).map(|n| &mut n.kind)
        {
            prev.push_str(text);
            return;
        }
    }
    let tid = doc.create_text(text);
    let _ = doc.append_child(parent, tid);
}

pub(crate) fn parse_html_with_mode(html: &str, mode: HtmlParseMode) -> Document {
    if let HtmlParseMode::Html5 { collect_scripts } = mode {
        return TreeBuilder::new(
            html,
            None,
            ParseOpts {
                collect_scripts,
                scripting: collect_scripts,
                is_fragment: false,
                strip_blocked_tags: true,
                omit_exec_script_text: true,
            },
        )
        .run();
    }

    let mut doc = Document::empty();
    let mut stack: Vec<NodeId> = vec![doc.root];
    let mut skip_tag: Option<String> = None;
    let bytes = html.as_bytes();
    let mut i: usize = 0;

    while i < bytes.len() {
        if bytes.get(i).copied().unwrap_or(0) != b'<' {
            let start = i;
            while i < bytes.len() && bytes.get(i).copied().unwrap_or(0) != b'<' {
                i = i.saturating_add(1);
            }
            if skip_tag.is_none() {
                if let Some(raw) = html.get(start..i) {
                    let text = decode_entities(raw);
                    if !text.trim().is_empty() {
                        append_text_run(&mut doc, &stack, &text);
                    }
                }
            }
            continue;
        }
        let comment_slice = if html.get(i..).is_some_and(|s| s.starts_with("<!--")) {
            Some(parse_html_comment(html, i))
        } else if html.get(i..).is_some_and(|s| s.starts_with("<?")) {
            let body_start = i.saturating_add(1);
            let rest = html.get(body_start..).unwrap_or("");
            let parsed = match rest.find('>') {
                Some(off) => (
                    rest.get(..off).unwrap_or(""),
                    body_start.saturating_add(off).saturating_add(1),
                ),
                None => (rest, html.len()),
            };
            Some(parsed)
        } else {
            None
        };
        if let Some((data, next_i)) = comment_slice {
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
        let Some(end) = find_tag_end(bytes, i.saturating_add(1)) else {
            break;
        };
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
        let (tag_raw, attr_str) = split_tag_and_attrs(body);
        let tag = replace_nul_fffd(tag_raw).to_ascii_lowercase();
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
            let (raw_body, next_i) = read_raw_until_close(html, i, &tag);
            i = next_i;
            let active_parent = stack.last().copied().unwrap_or(doc.root);
            handle_raw_block(&mut doc, active_parent, &tag, attr_str, raw_body);
            continue;
        }
        let parsed_attrs = parse_attrs(attr_str);
        if tag == "template"
            && try_attach_declarative_shadow(&mut doc, &mut stack, &parsed_attrs, self_close)
        {
            continue;
        }
        let eid = append_sanitized_element(&mut doc, &mut stack, &tag, parsed_attrs);
        if tag == "template" {
            let frag = doc.ensure_template_content(eid).unwrap_or(eid);
            if !self_close {
                stack.push(frag);
            }
        } else if !self_close && !is_void_tag(&tag) {
            stack.push(eid);
        }
    }
    doc
}

fn try_attach_declarative_shadow(
    doc: &mut Document,
    stack: &mut Vec<NodeId>,
    attrs: &[(String, String)],
    self_close: bool,
) -> bool {
    let Some((_, mode_raw)) = attrs
        .iter()
        .find(|(k, _)| k == "shadowrootmode" || k == "shadowroot")
    else {
        return false;
    };
    let shadow_mode = if mode_raw.trim().eq_ignore_ascii_case("closed") {
        ShadowMode::Closed
    } else {
        ShadowMode::Open
    };
    let host = stack.last().copied().unwrap_or(doc.root);
    let Ok(sr_id) = doc.attach_shadow(host, shadow_mode) else {
        return false;
    };
    if !self_close {
        stack.push(sr_id);
    }
    true
}

fn append_sanitized_element(
    doc: &mut Document,
    stack: &[NodeId],
    tag: &str,
    attrs: Vec<(String, String)>,
) -> NodeId {
    let eid = doc.create_element(tag);
    for (k, v) in attrs {
        let key_clean = replace_nul_fffd(&k).into_owned();
        let val_decoded = decode_entities(&v);
        let _ = doc.set_attr(eid, &key_clean, &val_decoded);
    }
    let parent = stack.last().copied().unwrap_or(doc.root);
    let _ = doc.append_child(parent, eid);
    eid
}

fn handle_raw_block(
    doc: &mut Document,
    active_parent: NodeId,
    tag: &str,
    attr_str: &str,
    raw_body: String,
) {
    let attrs = parse_attrs(attr_str);
    let in_template = doc.is_in_inert_template(active_parent);
    if tag == "script" {
        let allowed_type = is_allowed_script_attrs(&attrs);
        let has_src = attrs.iter().any(|(k, _)| k == "src");
        if has_src {
            doc.stats.stripped_urls = doc.stats.stripped_urls.saturating_add(1);
        } else if allowed_type && !in_template && !raw_body.trim().is_empty() {
            doc.scripts.push(raw_body.clone());
            doc.script_tags.push(ScriptTag::Inline(raw_body));
            doc.script_exec_modes.push(ScriptExecMode::Classic);
            doc.stats.script_blocks = doc.stats.script_blocks.saturating_add(1);
        }
    } else if !raw_body.trim().is_empty() {
        if in_template {
            let st_id = doc.create_element("style");
            if let Some(el) = doc.element_mut(st_id) {
                el.value = raw_body;
            }
            let _ = doc.append_child(active_parent, st_id);
        } else if let Some(sr_id) = shadow_root_ancestor(doc, active_parent) {
            doc.shadow_styles.push((sr_id, raw_body));
        } else {
            doc.styles.push(raw_body);
        }
    }
}

fn handle_close_tag(
    doc: &mut Document,
    stack: &mut Vec<NodeId>,
    skip_tag: &mut Option<String>,
    close_name: &str,
) {
    let cname = replace_nul_fffd(close_name).trim().to_ascii_lowercase();
    if skip_tag.as_deref() == Some(cname.as_str()) {
        *skip_tag = None;
        return;
    }
    if skip_tag.is_some() {
        return;
    }
    let mut pos = stack.len();
    while pos > 1 {
        pos = pos.saturating_sub(1);
        let Some(nid) = stack.get(pos).copied() else {
            continue;
        };
        if cname == "template" {
            if let Some(DomNodeRole::ShadowRoot { host, .. }) = doc.node(nid).map(|n| n.node_role)
            {
                stack.truncate(pos);
                assign_slots(doc, host);
                return;
            }
            if doc.is_template_fragment(nid) {
                stack.truncate(pos);
                return;
            }
        } else if doc.is_template_fragment(nid) || doc.is_shadow_root(nid) {
            return;
        }
        if doc
            .element(nid)
            .is_some_and(|e| e.tag.eq_ignore_ascii_case(&cname))
        {
            stack.truncate(pos);
            return;
        }
    }
}

fn read_raw_until_close(html: &str, start: usize, tag: &str) -> (String, usize) {
    let (end_pos, after_tag) = find_raw_close_end(html, start, tag);
    let body = html.get(start..end_pos).unwrap_or("").to_string();
    (body, after_tag)
}

fn split_tag_and_attrs(body: &str) -> (&str, &str) {
    match body.find(|c: char| c.is_ascii_whitespace()) {
        Some(pos) => (body.get(..pos).unwrap_or(body), body.get(pos..).unwrap_or("")),
        None => (body, ""),
    }
}

#[cfg(test)]
mod tests {
    use super::parse_html_sanitized;

    #[test]
    fn sanitized_template_stays_inert_in_off_tree_fragment() {
        let html = concat!(
            "<template id=\"tpl\"><style>.x{color:red}</style><div id=\"in\">Hi</div></template>",
            "<div id=\"out\">Ok</div>",
        );
        let doc = parse_html_sanitized(html);
        let tpl = doc.get_element_by_id("tpl").expect("tpl");
        assert!(doc.node(tpl).is_some_and(|n| n.children.is_empty()));
        assert!(doc.template_content(tpl).is_some());
        assert_eq!(doc.get_element_by_id("in"), None);
        assert!(doc.styles.is_empty());
        assert!(doc.get_inner_html(tpl).contains(".x{color:red}"));
    }
}
