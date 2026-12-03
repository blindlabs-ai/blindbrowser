//! HTML5 and sanitized HTML tokenizer building an arena Document.

use crate::html5_entities::{advance_past, decode_html_entities, find_tag_end, is_html5_void_tag};
use crate::html5_forms::sync_form_controls;
use crate::html5_tree::apply_implicit_close;
use crate::html_dom::{
    assign_slots, shadow_root_ancestor, Document, DomNodeRole, NodeId, ScriptExecMode, ScriptTag,
    ShadowMode,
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

impl HtmlParseMode {
    fn decode(self, raw: &str) -> String {
        match self {
            Self::Sanitized => decode_entities(raw),
            Self::Html5 { .. } => decode_html_entities(raw),
        }
    }

    fn is_void(self, tag: &str) -> bool {
        match self {
            Self::Sanitized => is_void_tag(tag),
            Self::Html5 { .. } => is_html5_void_tag(tag),
        }
    }

    fn is_html5(self) -> bool {
        matches!(self, Self::Html5 { .. })
    }
}

pub fn parse_html_sanitized(html: &str) -> Document {
    parse_html_with_mode(html, HtmlParseMode::Sanitized)
}

pub(crate) fn parse_html_with_mode(html: &str, mode: HtmlParseMode) -> Document {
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
                    let text = mode.decode(raw);
                    if !text.trim().is_empty() {
                        let parent = stack.last().copied().unwrap_or(doc.root);
                        let tid = doc.create_text(&text);
                        let _ = doc.append_child(parent, tid);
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
        let (tag_raw, attr_str) = split_tag_and_attrs(body);
        let tag = tag_raw.to_ascii_lowercase();
        if tag.is_empty() || skip_tag.is_some() {
            continue;
        }
        let allow_base =
            tag == "base" && matches!(mode, HtmlParseMode::Html5 { collect_scripts: true });
        if is_blocked_tag(&tag) && !allow_base {
            doc.stats.stripped_tags = doc.stats.stripped_tags.saturating_add(1);
            if !self_close && !mode.is_void(&tag) {
                skip_tag = Some(tag);
            }
            continue;
        }
        if tag == "script" || tag == "style" {
            let close_pat = if tag == "script" { "</script" } else { "</style" };
            let (raw_body, next_i) = read_raw_until_close(html, i, close_pat);
            i = next_i;
            let active_parent = stack.last().copied().unwrap_or(doc.root);
            handle_raw_block(&mut doc, active_parent, &tag, attr_str, raw_body, mode);
            continue;
        }
        let parsed_attrs = parse_attrs(attr_str);
        if tag == "template"
            && try_attach_declarative_shadow(&mut doc, &mut stack, &parsed_attrs, self_close)
        {
            continue;
        }
        if mode.is_html5() {
            apply_implicit_close(&doc, &mut stack, &tag);
        }
        let eid = append_parsed_element(&mut doc, &mut stack, &tag, parsed_attrs, mode);
        if tag == "template" {
            let frag = doc.ensure_template_content(eid).unwrap_or(eid);
            if !self_close {
                stack.push(frag);
            }
        } else if !self_close && !mode.is_void(&tag) {
            stack.push(eid);
        }
    }
    if mode.is_html5() {
        sync_form_controls(&mut doc);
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

fn append_parsed_element(
    doc: &mut Document,
    stack: &mut [NodeId],
    tag: &str,
    attrs: Vec<(String, String)>,
    mode: HtmlParseMode,
) -> NodeId {
    let parent = stack.last().copied().unwrap_or(doc.root);
    let eid = doc.create_element(tag);
    for (k, v) in attrs {
        let _ = doc.set_attr(eid, &k, &mode.decode(&v));
    }
    let _ = doc.append_child(parent, eid);
    eid
}

fn handle_raw_block(
    doc: &mut Document,
    active_parent: NodeId,
    tag: &str,
    attr_str: &str,
    raw_body: String,
    mode: HtmlParseMode,
) {
    let attrs = parse_attrs(attr_str);
    let in_template = doc.is_in_inert_template(active_parent);
    if tag == "script" {
        match mode {
            HtmlParseMode::Sanitized => {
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
            }
            HtmlParseMode::Html5 { collect_scripts } => {
                handle_html5_script_block(doc, active_parent, &attrs, raw_body, in_template, collect_scripts);
            }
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

fn is_module_script_attrs(attrs: &[(String, String)]) -> bool {
    attrs.iter().find(|(k, _)| k == "type").is_some_and(|(_, raw_ty)| {
        let decoded = decode_html_entities(raw_ty);
        decoded.trim().eq_ignore_ascii_case("module")
    })
}

fn handle_html5_script_block(
    doc: &mut Document,
    active_parent: NodeId,
    attrs: &[(String, String)],
    raw_body: String,
    in_template: bool,
    collect_scripts: bool,
) {
    if !collect_scripts {
        doc.stats.stripped_tags = doc.stats.stripped_tags.saturating_add(1);
        return;
    }
    let sid = doc.create_element("script");
    for (k, v) in attrs {
        let decoded = decode_html_entities(v);
        let val = if k == "src" { decoded.trim() } else { decoded.as_str() };
        let _ = doc.set_attr(sid, k, val);
    }
    let _ = doc.append_child(active_parent, sid);
    let is_module = is_module_script_attrs(attrs);
    if (!is_allowed_script_attrs(attrs) && !is_module) || in_template {
        if !raw_body.is_empty() {
            let tid = doc.create_text(&raw_body);
            let _ = doc.append_child(sid, tid);
        }
        return;
    }
    let has_src = attrs.iter().any(|(k, _)| k == "src");
    let has_async = attrs.iter().any(|(k, _)| k == "async");
    let exec_mode = if is_module {
        if has_async {
            ScriptExecMode::Async
        } else {
            ScriptExecMode::Defer
        }
    } else if has_src && has_async {
        ScriptExecMode::Async
    } else if has_src && attrs.iter().any(|(k, _)| k == "defer") {
        ScriptExecMode::Defer
    } else {
        ScriptExecMode::Classic
    };
    if has_src {
        if let Some(clean_src) = doc.get_attr(sid, "src").map(str::trim).filter(|s| !s.is_empty()) {
            doc.script_tags.push(ScriptTag::External(clean_src.to_string()));
            doc.script_exec_modes.push(exec_mode);
        }
    } else if !raw_body.trim().is_empty() {
        doc.scripts.push(raw_body.clone());
        doc.script_tags.push(ScriptTag::Inline(raw_body));
        doc.script_exec_modes.push(exec_mode);
        doc.stats.script_blocks = doc.stats.script_blocks.saturating_add(1);
    }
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
            if let Some(DomNodeRole::ShadowRoot { host, .. }) = doc.node(nid).map(|n| n.node_role) {
                stack.truncate(pos);
                assign_slots(doc, host);
                return;
            }
            if doc.is_template_fragment(nid) {
                stack.truncate(pos);
                return;
            }
        }
        if doc.element(nid).is_some_and(|e| e.tag == cname) {
            stack.truncate(pos);
            return;
        }
    }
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
