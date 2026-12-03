//! HTML5 and sanitized HTML tokenizer building an arena Document.

use crate::html5_entities::{
    advance_past, decode_html_entities, decode_html_entities_in_attr, find_raw_close_end,
    find_tag_end, is_html5_void_tag, replace_nul_fffd,
};
use crate::html5_forms::sync_form_controls;
use crate::html5_tree::{
    adjust_svg_attr_name, adjust_svg_tag_name, append_or_foster_node, apply_implicit_close,
    clear_active_fmt_to_marker, has_active_fmt_tag, in_svg_foreign_content, is_fmt_scope_marker,
    is_formatting_tag, is_svg_breakout_tag, is_table_foster_host, pop_svg_scope,
    reconstruct_active_fmt, run_adoption_agency, ActiveFmtEntry,
};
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

impl HtmlParseMode {
    fn decode(self, raw: &str) -> String {
        match self {
            Self::Sanitized => decode_entities(raw),
            Self::Html5 { .. } => decode_html_entities(&replace_nul_fffd(raw)),
        }
    }

    fn decode_attr(self, raw: &str) -> String {
        match self {
            Self::Sanitized => decode_entities(raw),
            Self::Html5 { .. } => decode_html_entities_in_attr(&replace_nul_fffd(raw)),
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

fn append_text_run(doc: &mut Document, stack: &[NodeId], text: &str, is_html5: bool) {
    let parent = stack.last().copied().unwrap_or(doc.root);
    let has_non_ws = text
        .chars()
        .any(|c| !c.is_whitespace() && !('\u{E000}'..='\u{F8FF}').contains(&c));
    let foster = is_html5
        && has_non_ws
        && doc.element(parent).is_some_and(|e| is_table_foster_host(&e.tag));
    if !foster {
        if let Some(last_cid) = doc.node(parent).and_then(|n| n.children.last().copied()) {
            if let Some(NodeKind::Text(ref mut prev)) =
                doc.nodes.get_mut(last_cid).map(|n| &mut n.kind)
            {
                prev.push_str(text);
                return;
            }
        }
    }
    let tid = doc.create_text(text);
    if is_html5 && has_non_ws {
        append_or_foster_node(doc, stack, tid, None);
    } else {
        let _ = doc.append_child(parent, tid);
    }
}

pub(crate) fn parse_html_with_mode(html: &str, mode: HtmlParseMode) -> Document {
    let mut doc = Document::empty();
    let mut stack: Vec<NodeId> = vec![doc.root];
    let mut active_fmt: Vec<ActiveFmtEntry> = Vec::new();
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
                        if mode.is_html5() && !in_svg_foreign_content(&doc, &stack) {
                            reconstruct_active_fmt(&mut doc, &mut stack, &mut active_fmt);
                        }
                        append_text_run(&mut doc, &stack, &text, mode.is_html5());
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
                let clean = if mode.is_html5() {
                    replace_nul_fffd(data)
                } else {
                    std::borrow::Cow::Borrowed(data)
                };
                let cid = doc.create_comment(&clean);
                let _ = doc.append_child(parent, cid);
            }
            continue;
        }
        if html.get(i..).is_some_and(|s| s.starts_with("<!")) {
            i = advance_past(html, i.saturating_add(2), ">");
            continue;
        }
        let next_b = bytes.get(i.saturating_add(1)).copied();
        if mode.is_html5() {
            match next_b {
                None => {
                    if skip_tag.is_none() {
                        append_text_run(&mut doc, &stack, "<", true);
                    }
                    break;
                }
                Some(b) if b != b'/' && !b.is_ascii_alphabetic() => {
                    if skip_tag.is_none() {
                        reconstruct_active_fmt(&mut doc, &mut stack, &mut active_fmt);
                        append_text_run(&mut doc, &stack, "<", true);
                    }
                    i = i.saturating_add(1);
                    continue;
                }
                Some(b'/')
                    if !bytes
                        .get(i.saturating_add(2))
                        .is_some_and(u8::is_ascii_alphabetic) =>
                {
                    i = advance_past(html, i.saturating_add(2), ">");
                    continue;
                }
                _ => {}
            }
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
            handle_close_tag(
                &mut doc,
                &mut stack,
                &mut active_fmt,
                &mut skip_tag,
                close_name,
                mode,
            );
            continue;
        }
        let self_close = trimmed.ends_with('/');
        let body = trimmed.trim_end_matches('/').trim();
        let (tag_raw, attr_str) = split_tag_and_attrs(body);
        let tag = replace_nul_fffd(tag_raw).to_ascii_lowercase();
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
            let (raw_body, next_i) = read_raw_until_close(html, i, &tag);
            i = next_i;
            let active_parent = stack.last().copied().unwrap_or(doc.root);
            handle_raw_block(&mut doc, active_parent, &tag, attr_str, raw_body, mode);
            continue;
        }
        let mut in_svg = mode.is_html5() && in_svg_foreign_content(&doc, &stack);
        if mode.is_html5() && !in_svg && (tag == "textarea" || tag == "title") {
            let (raw_body, next_i) = read_raw_until_close(html, i, &tag);
            i = next_i;
            apply_implicit_close(&doc, &mut stack, &tag);
            let parsed_attrs = parse_attrs(attr_str);
            let (eid, _) =
                append_parsed_element(&mut doc, &mut stack, &tag, parsed_attrs, mode, false);
            let decoded_body = mode.decode(&raw_body);
            if !decoded_body.is_empty() {
                let tid = doc.create_text(&decoded_body);
                let _ = doc.append_child(eid, tid);
            }
            continue;
        }
        let parsed_attrs = parse_attrs(attr_str);
        if tag == "template"
            && try_attach_declarative_shadow(&mut doc, &mut stack, &parsed_attrs, self_close)
        {
            active_fmt.push(ActiveFmtEntry::Marker);
            continue;
        }
        if in_svg && is_svg_breakout_tag(&tag) {
            pop_svg_scope(&doc, &mut stack);
            in_svg = false;
        }
        if mode.is_html5() && !in_svg {
            apply_implicit_close(&doc, &mut stack, &tag);
            if is_formatting_tag(&tag) {
                if tag == "a" && has_active_fmt_tag(&active_fmt, "a") {
                    run_adoption_agency(&mut doc, &mut stack, &mut active_fmt, "a");
                }
                reconstruct_active_fmt(&mut doc, &mut stack, &mut active_fmt);
            } else if !is_table_foster_host(&tag)
                && !matches!(
                    tag.as_str(),
                    "html" | "head" | "body" | "meta" | "link" | "base" | "template" | "td" | "th"
                        | "tr" | "tbody" | "thead" | "tfoot" | "caption" | "colgroup" | "col"
                )
            {
                reconstruct_active_fmt(&mut doc, &mut stack, &mut active_fmt);
            }
        }
        let (eid, decoded_attrs) =
            append_parsed_element(&mut doc, &mut stack, &tag, parsed_attrs, mode, in_svg);
        if tag == "template" {
            let frag = doc.ensure_template_content(eid).unwrap_or(eid);
            if !self_close {
                stack.push(frag);
                active_fmt.push(ActiveFmtEntry::Marker);
            }
        } else {
            let ack_self_close = self_close
                && (!mode.is_html5()
                    || mode.is_void(&tag)
                    || in_svg
                    || tag == "svg"
                    || tag == "math");
            if !ack_self_close && !mode.is_void(&tag) {
                stack.push(eid);
                if mode.is_html5() && !in_svg {
                    if is_formatting_tag(&tag) {
                        active_fmt.push(ActiveFmtEntry::Element {
                            node_id: eid,
                            tag,
                            attrs: decoded_attrs,
                        });
                    } else if is_fmt_scope_marker(&tag) {
                        active_fmt.push(ActiveFmtEntry::Marker);
                    }
                }
            }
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
    in_svg: bool,
) -> (NodeId, Vec<(String, String)>) {
    let eid = if in_svg {
        let adj = adjust_svg_tag_name(tag).unwrap_or(tag);
        doc.create_element_raw(adj, true)
    } else {
        doc.create_element(tag)
    };
    let mut decoded_attrs = Vec::with_capacity(attrs.len());
    let adjust_svg_attrs = in_svg || (mode.is_html5() && tag == "svg");
    for (k, v) in attrs {
        let key_clean = replace_nul_fffd(&k).into_owned();
        let val_decoded = mode.decode_attr(&v);
        let _ = doc.set_attr(eid, &key_clean, &val_decoded);
        let final_key = if adjust_svg_attrs {
            if let Some(camel) = adjust_svg_attr_name(&key_clean) {
                if let Some(el) = doc.element_mut(eid) {
                    if let Some(a) = el
                        .attrs
                        .iter_mut()
                        .find(|a| a.name.eq_ignore_ascii_case(&key_clean))
                    {
                        a.name = camel.to_string();
                    }
                }
                camel.to_string()
            } else {
                key_clean
            }
        } else {
            key_clean
        };
        decoded_attrs.push((final_key, val_decoded));
    }
    if mode.is_html5() {
        append_or_foster_node(doc, stack, eid, Some(tag));
    } else {
        let parent = stack.last().copied().unwrap_or(doc.root);
        let _ = doc.append_child(parent, eid);
    }
    (eid, decoded_attrs)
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
    active_fmt: &mut Vec<ActiveFmtEntry>,
    skip_tag: &mut Option<String>,
    close_name: &str,
    mode: HtmlParseMode,
) {
    let cname = replace_nul_fffd(close_name).trim().to_ascii_lowercase();
    if skip_tag.as_deref() == Some(cname.as_str()) {
        *skip_tag = None;
        return;
    }
    if skip_tag.is_some() {
        return;
    }
    if mode.is_html5() && !in_svg_foreign_content(doc, stack) {
        if cname == "br" {
            let br = doc.create_element("br");
            append_or_foster_node(doc, stack, br, Some("br"));
            return;
        }
        if is_formatting_tag(&cname)
            && run_adoption_agency(doc, stack, active_fmt, &cname)
        {
            return;
        }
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
                clear_active_fmt_to_marker(active_fmt);
                assign_slots(doc, host);
                return;
            }
            if doc.is_template_fragment(nid) {
                stack.truncate(pos);
                clear_active_fmt_to_marker(active_fmt);
                return;
            }
        } else if doc.is_template_fragment(nid) || doc.is_shadow_root(nid) {
            return;
        }
        if doc
            .element(nid)
            .is_some_and(|e| e.tag.eq_ignore_ascii_case(&cname))
        {
            if mode.is_html5() && is_fmt_scope_marker(&cname) {
                clear_active_fmt_to_marker(active_fmt);
            }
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
