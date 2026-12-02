//! Full HTML5 tree builder with implicit-close rules, form semantics, declarative Shadow DOM,
//! and entity decoding.

pub use crate::html5_entities::{decode_html_entities, is_html5_void_tag};
pub use crate::html5_forms::{extract_forms, FormField, FormModel};

use crate::constants::dom_css::{BLOCK_SCOPE_CLOSE_TAGS, P_SCOPE_BARRIER_TAGS, TABLE_SCOPE_TAGS};
use crate::html5_entities::{advance_past, find_tag_end};
use crate::html_dom::{Document, NodeId, NodeKind};
use crate::html_parse::{parse_html_with_mode, HtmlParseMode};
use crate::html_sanitize::parse_html_comment;

pub fn parse_html5(html: &str) -> Document {
    parse_html_with_mode(html, HtmlParseMode::Html5 { collect_scripts: true })
}

fn pick_ws_marker(html: &str) -> char {
    ('\u{E000}'..='\u{F8FF}')
        .find(|&ch| !html.contains(ch))
        .unwrap_or('\u{10FFFD}')
}

fn mark_fragment_whitespace(html: &str, mark: char) -> Option<String> {
    let bytes = html.as_bytes();
    let mut i: usize = 0;
    let mut copied: usize = 0;
    let mut out: Option<String> = None;

    while i < bytes.len() {
        if bytes.get(i).copied().unwrap_or(0) != b'<' {
            let start = i;
            while i < bytes.len() && bytes.get(i).copied().unwrap_or(0) != b'<' {
                i = i.saturating_add(1);
            }
            if let Some(raw) = html.get(start..i) {
                if !raw.is_empty() && decode_html_entities(raw).trim().is_empty() {
                    let buf = out.get_or_insert_with(|| String::with_capacity(html.len() + 32));
                    if let Some(prefix) = html.get(copied..start) {
                        buf.push_str(prefix);
                    }
                    buf.push(mark);
                    buf.push_str(raw);
                    copied = i;
                }
            }
            continue;
        }
        if html.get(i..).is_some_and(|s| s.starts_with("<!--")) {
            i = parse_html_comment(html, i).1;
            continue;
        }
        if html.get(i..).is_some_and(|s| s.starts_with("<?")) {
            i = advance_past(html, i.saturating_add(1), ">");
            continue;
        }
        if html.get(i..).is_some_and(|s| s.starts_with("<!")) {
            i = advance_past(html, i.saturating_add(2), ">");
            continue;
        }
        let end = find_tag_end(bytes, i.saturating_add(1));
        let inside = html.get(i.saturating_add(1)..end).unwrap_or("");
        i = end.saturating_add(1).min(html.len());
        let body = inside.trim().trim_end_matches('/').trim();
        let tag = body
            .split(|c: char| c.is_ascii_whitespace())
            .next()
            .unwrap_or("");
        let close_pat = if tag.eq_ignore_ascii_case("script") {
            Some("</script")
        } else if tag.eq_ignore_ascii_case("style") {
            Some("</style")
        } else {
            None
        };
        if let Some(pat) = close_pat {
            if let Some(off) = html.get(i..).and_then(|r| r.to_ascii_lowercase().find(pat)) {
                i = advance_past(html, i.saturating_add(off), ">");
            } else {
                i = html.len();
            }
        }
    }
    out.map(|mut buf| {
        if let Some(tail) = html.get(copied..) {
            buf.push_str(tail);
        }
        buf
    })
}

/// Parses an HTML5 fragment for `innerHTML` / `<template>` injection: preserves inter-element
/// whitespace `Text` nodes per WHATWG HTML5 while stripping `<script>` execution vectors.
pub fn parse_html5_fragment(html: &str) -> Document {
    let mark = pick_ws_marker(html);
    let marked = mark_fragment_whitespace(html, mark);
    let input = marked.as_deref().unwrap_or(html);
    let mut doc = parse_html_with_mode(input, HtmlParseMode::Html5 { collect_scripts: false });
    if marked.is_some() {
        for node in &mut doc.nodes {
            if let NodeKind::Text(ref mut s) = node.kind {
                if s.contains(mark) {
                    *s = s.replace(mark, "");
                }
            }
        }
    }
    doc
}

pub(crate) fn apply_implicit_close(doc: &Document, stack: &mut Vec<NodeId>, next_tag: &str) {
    if matches!(next_tag, "body" | "frameset") {
        pop_in_scope(doc, stack, &["head"], &["html"]);
    } else if !matches!(
        next_tag,
        "html"
            | "head"
            | "base"
            | "basefont"
            | "bgsound"
            | "link"
            | "meta"
            | "noframes"
            | "noscript"
            | "script"
            | "style"
            | "template"
            | "title"
    ) && stack
        .last()
        .and_then(|&nid| doc.element(nid))
        .is_some_and(|el| el.tag == "head")
    {
        stack.pop();
    }
    if BLOCK_SCOPE_CLOSE_TAGS.contains(&next_tag) {
        pop_in_scope(doc, stack, &["p"], P_SCOPE_BARRIER_TAGS);
    }
    match next_tag {
        "li" => pop_in_scope(doc, stack, &["li"], &["ul", "ol", "menu"]),
        "dt" | "dd" => pop_in_scope(doc, stack, &["dt", "dd"], &["dl"]),
        "option" => pop_in_scope(doc, stack, &["option"], &["select", "optgroup"]),
        "optgroup" => pop_in_scope(doc, stack, &["option", "optgroup"], &["select"]),
        "td" | "th" => pop_in_scope(doc, stack, &["td", "th"], &["tr", "table"]),
        "tr" => pop_in_scope(doc, stack, &["td", "th", "tr"], &["thead", "tbody", "tfoot", "table"]),
        "thead" | "tbody" | "tfoot" => {
            pop_in_scope(doc, stack, TABLE_SCOPE_TAGS, &["table"]);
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
        let mod_html = "<script type=\"module\">export const x = 1;</script>";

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

        let mod_5 = parse_html5(mod_html);
        let mod_san = parse_html_sanitized(mod_html);
        assert_eq!(mod_5.scripts.len(), 1);
        assert!(mod_san.scripts.is_empty());
        assert!(mod_san.script_tags.is_empty());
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
