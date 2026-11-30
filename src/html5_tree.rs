//! Full HTML5 tree builder with implicit-close rules, form semantics, declarative Shadow DOM,
//! and entity decoding.

pub use crate::html5_entities::{decode_html_entities, is_html5_void_tag};
pub use crate::html5_forms::{extract_forms, FormField, FormModel};

use crate::html5_entities::{advance_past, find_tag_end};
use crate::html5_forms::sync_form_controls;
use crate::html_dom::{
    assign_slots, shadow_root_ancestor, Document, DomNodeRole, NodeId, ScriptExecMode, ScriptTag,
    ShadowMode,
};
use crate::html_sanitize::{
    is_allowed_script_attrs, is_blocked_tag, parse_attrs, parse_html_comment,
};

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
            apply_implicit_close(&doc, &mut stack, &tag);
            let parent = stack.last().copied().unwrap_or(doc.root);
            let eid = doc.create_element(&tag);
            for (k, v) in parsed_attrs {
                let _ = doc.set_attr(eid, &k, &decode_html_entities(&v));
            }
            let _ = doc.append_child(parent, eid);
            if !self_close {
                if let Some(frag_id) = doc.ensure_template_content(eid) {
                    stack.push(frag_id);
                } else {
                    stack.push(eid);
                }
            }
            continue;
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
                if doc.is_template_fragment(nid) {
                    stack.truncate(pos);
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
        if doc.is_shadow_root(nid) || doc.is_template_fragment(nid) {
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
    let in_template = doc.is_in_inert_template(active_parent);
    if tag == "script" {
        if !collect_scripts {
            doc.stats.stripped_tags = doc.stats.stripped_tags.saturating_add(1);
            return;
        }
        let sid = doc.create_element("script");
        for (k, v) in &attrs {
            let decoded = decode_html_entities(v);
            let val = if k == "src" { decoded.trim() } else { decoded.as_str() };
            let _ = doc.set_attr(sid, k, val);
        }
        let _ = doc.append_child(active_parent, sid);
        let ok = is_allowed_script_attrs(&attrs);
        if !ok || in_template {
            if !raw_body.is_empty() {
                let tid = doc.create_text(&raw_body);
                let _ = doc.append_child(sid, tid);
            }
            return;
        }
        let has_src = attrs.iter().any(|(k, _)| k == "src");
        let exec_mode = if has_src && attrs.iter().any(|(k, _)| k == "async") {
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

#[cfg(test)]
mod tests {
    use super::{parse_html5, parse_html5_fragment};
    use crate::css_layout::compute_layout;
    use crate::html_dom::NodeKind;
    use crate::html_parse::parse_html_sanitized;

    #[test]
    fn react_rc_comment_nodes_preserve_siblings_and_zero_layout_leak() {
        let with_comments = concat!(
            "<div id=\"wrap\"><p id=\"lead\">Lead</p>",
            "<!--$?--><template id=\"B:0\"></template><!--/$-->",
            "<!----><!--> <!--->",
            "<!-- <script>evil()</script> -->",
            "<span id=\"tail\">Tail</span></div>",
        );
        let without_comments = concat!(
            "<div id=\"wrap\"><p id=\"lead\">Lead</p>",
            "<template id=\"B:0\"></template>",
            "<span id=\"tail\">Tail</span></div>",
        );
        for doc in [parse_html5(with_comments), parse_html_sanitized(with_comments)] {
            let wrap = doc.get_element_by_id("wrap").expect("wrap");
            let lead = doc.get_element_by_id("lead").expect("lead");
            let b0 = doc.get_element_by_id("B:0").expect("B:0");
            let tail = doc.get_element_by_id("tail").expect("tail");

            let prev = doc.previous_sibling(b0).expect("previousSibling comment");
            let next = doc.next_sibling(b0).expect("nextSibling comment");
            assert!(doc.is_comment(prev));
            assert!(doc.is_comment(next));
            assert_eq!(doc.comment_data(prev), Some("$?"));
            assert_eq!(doc.comment_data(next), Some("/$"));
            assert_eq!(doc.node(prev).and_then(|n| n.parent), Some(wrap));
            assert_eq!(doc.node(next).and_then(|n| n.parent), Some(wrap));
            assert_eq!(doc.previous_sibling(prev), Some(lead));
            assert_ne!(doc.next_sibling(next), Some(tail));

            let no_comment_doc = parse_html5(without_comments);
            let no_comment_b0 = no_comment_doc.get_element_by_id("B:0").expect("B:0 no comment");
            assert_ne!(
                doc.previous_sibling(b0),
                no_comment_doc.previous_sibling(no_comment_b0)
            );
            assert_eq!(doc.text_content(wrap), "LeadTail");
            assert!(doc.scripts.is_empty());
            assert!(doc.script_tags.is_empty());

            let scene_with = compute_layout(&doc, "", 800, 600);
            let scene_without = compute_layout(&no_comment_doc, "", 800, 600);
            assert_eq!(scene_with.paint_cmds, scene_without.paint_cmds);
        }

        let mut frag_host = parse_html5("<div id=\"host\"></div>");
        let host = frag_host.get_element_by_id("host").expect("host");
        let frag = parse_html5_fragment("<!--$?--><span id=\"s\">ok</span><!--/$-->");
        assert!(frag.nodes.iter().any(|n| matches!(&n.kind, NodeKind::Comment(s) if s == "$?")));
        frag_host
            .set_inner_html(host, "<!--$?--><span id=\"s\">ok</span><!--/$-->")
            .expect("innerHTML");
        let s_id = frag_host.get_element_by_id("s").expect("s");
        let c_id = frag_host.previous_sibling(s_id).expect("frag comment");
        assert_eq!(frag_host.comment_data(c_id), Some("$?"));
        assert!(frag_host.set_comment_data(c_id, "$"));
        assert_eq!(frag_host.comment_data(c_id), Some("$"));
        assert_eq!(frag_host.text_content(host), "ok");
        assert_eq!(
            frag_host.get_inner_html(host),
            "<!--$--><span id=\"s\">ok</span><!--/$-->"
        );
    }

    #[test]
    fn html5_script_type_mime_gating_blocks_non_js_counterfactual() {
        let non_js_html = concat!(
            "<script type=\"application/json\">{\"a\":1}</script>",
            "<script type=\"application/ld+json\">{\"@type\":\"Thing\"}</script>",
            "<script type=\"importmap\">{\"imports\":{}}</script>",
            "<script type=\"module\">export const x = 1;</script>",
            "<script type=\"&#x61;pplication/json\">{\"obf\":1}</script>",
            "<script type=\"text/plain\">not js</script>",
            "<script language=\"vbscript\">MsgBox 1</script>",
            "<script type=\"application/json\" src=\"https://example.test/cfg.json\"></script>",
        );
        let js_html = concat!(
            "<script type=\"text/javascript; charset=utf-8\">let a = 1;</script>",
            "<script type=\"application/ecmascript\">let b = 2;</script>",
            "<script type=\"text/zerojs\">let c = 3;</script>",
            "<script>let d = 4;</script>",
        );

        let blocked_5 = parse_html5(non_js_html);
        let blocked_san = parse_html_sanitized(non_js_html);
        assert!(blocked_5.scripts.is_empty());
        assert!(blocked_5.script_tags.is_empty());
        assert!(blocked_san.scripts.is_empty());
        assert!(blocked_san.script_tags.is_empty());

        let allowed_5 = parse_html5(js_html);
        let allowed_san = parse_html_sanitized(js_html);
        assert_eq!(allowed_5.scripts.len(), 4);
        assert_eq!(allowed_san.scripts.len(), 4);
        assert_ne!(blocked_5.scripts.len(), allowed_5.scripts.len());
        assert_ne!(blocked_san.scripts.len(), allowed_san.scripts.len());
    }

    #[test]
    fn inert_script_element_materialized_only_when_collect_scripts() {
        let html = concat!(
            "<head>",
            "<script src='https://cdn.example/otSDKStub.js?v=1&amp;x=2' ",
            "data-domain='abc' onclick='evil()' async></script>",
            "<script src='javascript:alert(1)' data-bad='1'></script>",
            "<script type='application/json' id='cfg'>{\"secret\":1}</script>",
            "<script>window.__inline = 42;</script>",
            "</head>",
        );
        let doc = parse_html5(html);
        let sid = doc
            .query_selector("script[src*='otSDKStub']")
            .expect("otSDKStub script node");
        assert!(doc.has_attr(sid, "data-domain"));
        assert!(doc.has_attr(sid, "DATA-DOMAIN"));
        assert!(doc.has_attr(sid, "async"));
        assert!(!doc.has_attr(sid, "onclick"));
        assert_eq!(
            doc.get_attr(sid, "src"),
            Some("https://cdn.example/otSDKStub.js?v=1&x=2")
        );
        assert!(doc.node(sid).is_some_and(|n| n.children.is_empty()));
        assert_eq!(doc.text_content(doc.root), "");

        let bad_script = doc
            .query_selector("script[data-bad='1']")
            .expect("inert script node");
        assert!(!doc.has_attr(bad_script, "src"));
        assert!(doc.stats.stripped_urls >= 1);

        let cfg_script = doc
            .query_selector("script#cfg[type='application/json']")
            .expect("inert json script");
        assert_eq!(doc.get_attr(cfg_script, "type"), Some("application/json"));
        assert_eq!(doc.scripts.len(), 1);
        assert_eq!(doc.script_tags.len(), 2);

        let frag = parse_html5_fragment(
            "<script src='https://cdn.example/otSDKStub.js' data-domain='abc'></script>",
        );
        assert_eq!(frag.query_selector("script"), None);
        assert_eq!(frag.query_selector("script[src*='otSDKStub']"), None);
        assert_ne!(
            doc.query_selector("script[src*='otSDKStub']"),
            frag.query_selector("script[src*='otSDKStub']")
        );
        assert!(frag.stats.stripped_tags >= 1);
    }

    #[test]
    fn data_block_script_text_isolated_from_layout_root_and_fragments() {
        let html = concat!(
            "<html><head>",
            "<script type=\"application/json\" id=\"envjson\">{\"ok\":true,\"q\":\"a&amp;b\"}</script>",
            "<script type=\"application/ld+json\" id=\"ld\">{\"@type\":\"WebPage\"}</script>",
            "<script type=\"importmap\" id=\"imap\">{\"imports\":{}}</script>",
            "<script type=\"text/plain\" id=\"txt\">raw &lt;plain&gt;</script>",
            "</head><body><script>alert(1)</script></body></html>",
        );
        let mut doc = parse_html5(html);
        let script_id = doc.get_element_by_id("envjson").expect("envjson script");
        let expected = "{\"ok\":true,\"q\":\"a&amp;b\"}";
        assert_eq!(doc.text_content(script_id), expected);
        assert_eq!(doc.composed_text_content(script_id), expected);
        assert_eq!(doc.get_inner_html(script_id), expected);
        assert_eq!(doc.text_content(doc.root), "");
        assert_eq!(doc.composed_text_content(doc.root), "");
        let body_id = doc.query_selector("body").expect("body");
        assert_eq!(doc.text_content(body_id), "");
        assert_eq!(doc.composed_text_content(body_id), "");
        assert_eq!(doc.scripts, vec!["alert(1)".to_string()]);
        assert_eq!(doc.script_tags.len(), 1);

        let empty_doc = parse_html5("<html><head></head><body></body></html>");
        assert_eq!(
            compute_layout(&doc, "", 800, 600).paint_cmds,
            compute_layout(&empty_doc, "", 800, 600).paint_cmds
        );

        let json_only = "<script type=\"application/json\" id=\"envjson\">{\"ok\":true}</script>";
        let doc_json = parse_html5(json_only);
        let json_sid = doc_json.get_element_by_id("envjson").expect("json_only script");
        assert_eq!(doc_json.text_content(json_sid), "{\"ok\":true}");
        assert_eq!(doc_json.text_content(doc_json.root), "");
        assert!(doc_json.scripts.is_empty());

        let frag = parse_html5_fragment(json_only);
        assert_eq!(frag.get_element_by_id("envjson"), None);
        assert_eq!(frag.query_selector("script"), None);
        assert_ne!(doc_json.get_element_by_id("envjson"), frag.get_element_by_id("envjson"));
        assert_ne!(doc_json.text_content(json_sid), doc_json.text_content(doc_json.root));

        let mut vm = crate::reg_vm::RegVm::new(crate::JsPolicy::default());
        let ok = vm
            .eval_ts_with_doc(
                "var el = document.getElementById('envjson'); \
                 JSON.parse(el.textContent).ok === true \
                 && el.text === el.textContent \
                 && el.innerHTML === el.textContent \
                 && el.firstChild.nodeValue === el.textContent \
                 && document.body.textContent === ''",
                Some(&mut doc),
            )
            .expect("eval envjson");
        assert_eq!(vm.word_to_jsval(ok), crate::JsVal::Bool(true));
    }
}
