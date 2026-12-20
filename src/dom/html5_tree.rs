//! Full HTML5 tree builder with implicit-close rules, form semantics, declarative Shadow DOM,
//! and entity decoding.

pub use crate::html5_entities::{decode_html_entities, is_html5_void_tag};
pub use crate::html5_forms::{extract_forms, FormField, FormModel};

use crate::dom::html5_tree_state::{ParseOpts, TreeBuilder};
use crate::html_dom::Document;
use crate::html_parse::{parse_html_with_mode, HtmlParseMode};

pub fn parse_html5(html: &str) -> Document {
    parse_html_with_mode(html, HtmlParseMode::Html5 { collect_scripts: true })
}

pub fn parse_html5_with_scripting(html: &str, scripting: bool) -> Document {
    TreeBuilder::new(
        html,
        None,
        ParseOpts {
            collect_scripts: true,
            scripting,
            is_fragment: false,
            strip_blocked_tags: true,
            omit_exec_script_text: false,
        },
    )
    .run()
}

/// Parses an HTML5 fragment for `innerHTML` / `<template>` injection: preserves inter-element
/// whitespace `Text` nodes per WHATWG HTML5 while stripping `<script>` execution vectors.
pub fn parse_html5_fragment(html: &str) -> Document {
    parse_html5_fragment_with_context(html, None, false)
}

/// Parses an HTML5 fragment for `innerHTML` / `outerHTML` / `insertAdjacentHTML`: preserves
/// inter-element whitespace `Text` nodes and materializes inert `<script>` DOM elements per
/// WHATWG HTML5 Sec. 13.4 (`collect_scripts = false`, zero script execution).
pub(crate) fn parse_html5_fragment_inert_scripts(html: &str) -> Document {
    let mut tb = TreeBuilder::new(
        html,
        None,
        ParseOpts {
            collect_scripts: false,
            scripting: false,
            is_fragment: true,
            strip_blocked_tags: true,
            omit_exec_script_text: false,
        },
    );
    tb.allow_inert_script_nodes = true;
    tb.run()
}

pub fn parse_html5_fragment_with_context(
    html: &str,
    context: Option<&str>,
    scripting: bool,
) -> Document {
    TreeBuilder::new(
        html,
        context,
        ParseOpts {
            collect_scripts: false,
            scripting,
            is_fragment: true,
            strip_blocked_tags: true,
            omit_exec_script_text: false,
        },
    )
    .run()
}

pub(crate) fn adjust_svg_tag_name(low: &str) -> Option<&'static str> {
    match low {
        "altglyph" => Some("altGlyph"),
        "altglyphdef" => Some("altGlyphDef"),
        "altglyphitem" => Some("altGlyphItem"),
        "animatecolor" => Some("animateColor"),
        "animatemotion" => Some("animateMotion"),
        "animatetransform" => Some("animateTransform"),
        "clippath" => Some("clipPath"),
        "feblend" => Some("feBlend"),
        "fecolormatrix" => Some("feColorMatrix"),
        "fecomponenttransfer" => Some("feComponentTransfer"),
        "fecomposite" => Some("feComposite"),
        "feconvolvematrix" => Some("feConvolveMatrix"),
        "fediffuselighting" => Some("feDiffuseLighting"),
        "fedisplacementmap" => Some("feDisplacementMap"),
        "fedistantlight" => Some("feDistantLight"),
        "fedropshadow" => Some("feDropShadow"),
        "feflood" => Some("feFlood"),
        "fefunca" => Some("feFuncA"),
        "fefuncb" => Some("feFuncB"),
        "fefuncg" => Some("feFuncG"),
        "fefuncr" => Some("feFuncR"),
        "fegaussianblur" => Some("feGaussianBlur"),
        "feimage" => Some("feImage"),
        "femerge" => Some("feMerge"),
        "femergenode" => Some("feMergeNode"),
        "femorphology" => Some("feMorphology"),
        "feoffset" => Some("feOffset"),
        "fepointlight" => Some("fePointLight"),
        "fespecularlighting" => Some("feSpecularLighting"),
        "fespotlight" => Some("feSpotLight"),
        "fetile" => Some("feTile"),
        "feturbulence" => Some("feTurbulence"),
        "foreignobject" => Some("foreignObject"),
        "glyphref" => Some("glyphRef"),
        "lineargradient" => Some("linearGradient"),
        "radialgradient" => Some("radialGradient"),
        "textpath" => Some("textPath"),
        _ => None,
    }
}

pub(crate) fn adjust_svg_attr_name(low: &str) -> Option<&'static str> {
    match low {
        "attributename" => Some("attributeName"),
        "attributetype" => Some("attributeType"),
        "basefrequency" => Some("baseFrequency"),
        "clippathunits" => Some("clipPathUnits"),
        "gradienttransform" => Some("gradientTransform"),
        "gradientunits" => Some("gradientUnits"),
        "markerheight" => Some("markerHeight"),
        "markerunits" => Some("markerUnits"),
        "markerwidth" => Some("markerWidth"),
        "numoctaves" => Some("numOctaves"),
        "pathlength" => Some("pathLength"),
        "patterncontentunits" => Some("patternContentUnits"),
        "patterntransform" => Some("patternTransform"),
        "patternunits" => Some("patternUnits"),
        "preserveaspectratio" => Some("preserveAspectRatio"),
        "refx" => Some("refX"),
        "refy" => Some("refY"),
        "repeatcount" => Some("repeatCount"),
        "repeatdur" => Some("repeatDur"),
        "spreadmethod" => Some("spreadMethod"),
        "startoffset" => Some("startOffset"),
        "stddeviation" => Some("stdDeviation"),
        "targetx" => Some("targetX"),
        "targety" => Some("targetY"),
        "textlength" => Some("textLength"),
        "viewbox" => Some("viewBox"),
        "zoomandpan" => Some("zoomAndPan"),
        _ => None,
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
        for (is_html5, doc) in [
            (true, parse_html5(with_comments)),
            (false, parse_html_sanitized(with_comments)),
        ] {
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
            // Input has literal ASCII space in "<!----><!--> <!--->", preserved by WHATWG HTML5.
            let expected_tc = if is_html5 { "Lead Tail" } else { "LeadTail" };
            assert_eq!(doc.text_content(wrap), expected_tc);
            assert!(doc.scripts.is_empty());
            assert!(doc.script_tags.is_empty());

            let scene_with = compute_layout(&doc, "", 800, 600);
            let scene_without = compute_layout(&no_comment_doc, "", 800, 600);
            assert_eq!(scene_with.paint_cmds, scene_without.paint_cmds);
        }
        let no_space_comments = concat!(
            "<div id=\"wrap\"><p id=\"lead\">Lead</p>",
            "<!--$?--><template id=\"B:0\"></template><!--/$-->",
            "<!----><!--><!--->",
            "<span id=\"tail\">Tail</span></div>",
        );
        let no_space_doc = parse_html5(no_space_comments);
        let no_space_wrap = no_space_doc.get_element_by_id("wrap").expect("wrap");
        assert_eq!(no_space_doc.text_content(no_space_wrap), "LeadTail");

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
