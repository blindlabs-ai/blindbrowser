//! Full HTML5 tree builder with implicit-close rules, form semantics, declarative Shadow DOM,
//! and entity decoding.

pub use crate::html5_entities::{decode_html_entities, is_html5_void_tag};
pub use crate::html5_forms::{extract_forms, FormField, FormModel};

use crate::constants::dom_css::{BLOCK_SCOPE_CLOSE_TAGS, P_SCOPE_BARRIER_TAGS, TABLE_SCOPE_TAGS};
use crate::html5_entities::{advance_past, find_raw_close_end, find_tag_end};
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
        let next_b = bytes.get(i.saturating_add(1)).copied().unwrap_or(0);
        if next_b != b'/' && !next_b.is_ascii_alphabetic() {
            i = i.saturating_add(1);
            continue;
        }
        let end = find_tag_end(bytes, i.saturating_add(1)).unwrap_or(html.len());
        let inside = html.get(i.saturating_add(1)..end).unwrap_or("");
        i = end.saturating_add(1).min(html.len());
        let body = inside.trim().trim_end_matches('/').trim();
        let tag = body
            .split(|c: char| c.is_ascii_whitespace())
            .next()
            .unwrap_or("");
        if tag.eq_ignore_ascii_case("script") || tag.eq_ignore_ascii_case("style") {
            i = find_raw_close_end(html, i, tag).1;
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
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            pop_in_scope(
                doc,
                stack,
                &["h1", "h2", "h3", "h4", "h5", "h6"],
                &["div", "section", "article", "aside", "nav", "body", "table", "td", "th"],
            );
        }
        "li" => pop_in_scope(doc, stack, &["li"], &["ul", "ol", "menu"]),
        "dt" | "dd" => pop_in_scope(doc, stack, &["dt", "dd"], &["dl"]),
        "option" => pop_in_scope(doc, stack, &["option"], &["select", "optgroup"]),
        "optgroup" => pop_in_scope(doc, stack, &["option", "optgroup"], &["select"]),
        "td" | "th" => pop_in_scope(doc, stack, &["td", "th"], &["tr", "table"]),
        "tr" => {
            pop_to_table_ctx(doc, stack, &["table", "thead", "tbody", "tfoot"]);
            pop_in_scope(doc, stack, &["td", "th", "tr"], &["thead", "tbody", "tfoot", "table"]);
        }
        "caption" | "colgroup" | "thead" | "tbody" | "tfoot" => {
            pop_to_table_ctx(doc, stack, &["table"]);
            pop_in_scope(doc, stack, TABLE_SCOPE_TAGS, &["table"]);
        }
        _ => {}
    }
}

fn pop_to_table_ctx(doc: &Document, stack: &mut Vec<NodeId>, ctx_tags: &[&str]) {
    let mut pos = stack.len();
    while pos > 1 {
        pos = pos.saturating_sub(1);
        let Some(nid) = stack.get(pos).copied() else {
            continue;
        };
        if doc.is_shadow_root(nid) || doc.is_template_fragment(nid) {
            return;
        }
        if doc
            .element(nid)
            .is_some_and(|el| ctx_tags.iter().any(|&t| el.tag.eq_ignore_ascii_case(t)))
        {
            stack.truncate(pos.saturating_add(1));
            return;
        }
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
        if targets.iter().any(|&t| el.tag.eq_ignore_ascii_case(t)) {
            stack.truncate(pos);
            return;
        }
        if el.tag.eq_ignore_ascii_case("foreignobject")
            || barriers.iter().any(|&b| el.tag.eq_ignore_ascii_case(b))
        {
            return;
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) enum ActiveFmtEntry {
    Marker,
    Element {
        node_id: NodeId,
        tag: String,
        attrs: Vec<(String, String)>,
    },
}

pub(crate) fn is_formatting_tag(tag: &str) -> bool {
    matches!(
        tag,
        "a" | "b"
            | "big"
            | "code"
            | "em"
            | "font"
            | "i"
            | "nobr"
            | "s"
            | "small"
            | "strike"
            | "strong"
            | "tt"
            | "u"
    )
}

pub(crate) fn is_fmt_scope_marker(tag: &str) -> bool {
    matches!(
        tag,
        "applet" | "caption" | "marquee" | "object" | "table" | "td" | "th" | "template"
    )
}

fn is_special_block_tag(tag: &str) -> bool {
    BLOCK_SCOPE_CLOSE_TAGS.contains(&tag)
        || TABLE_SCOPE_TAGS.contains(&tag)
        || matches!(tag, "caption" | "colgroup" | "template")
}

pub(crate) fn clear_active_fmt_to_marker(active: &mut Vec<ActiveFmtEntry>) {
    while let Some(entry) = active.pop() {
        if matches!(entry, ActiveFmtEntry::Marker) {
            break;
        }
    }
}

pub(crate) fn has_active_fmt_tag(active: &[ActiveFmtEntry], tag: &str) -> bool {
    for entry in active.iter().rev() {
        match entry {
            ActiveFmtEntry::Marker => return false,
            ActiveFmtEntry::Element { tag: t, .. } if t == tag => return true,
            ActiveFmtEntry::Element { .. } => {}
        }
    }
    false
}

pub(crate) fn is_table_foster_host(tag: &str) -> bool {
    matches!(tag, "table" | "tbody" | "thead" | "tfoot" | "tr" | "colgroup")
}

pub(crate) fn is_allowed_in_table_host(host_tag: &str, child_tag: &str) -> bool {
    match host_tag {
        "table" => matches!(
            child_tag,
            "caption" | "colgroup" | "thead" | "tbody" | "tfoot" | "tr" | "script" | "style"
                | "template"
        ),
        "tbody" | "thead" | "tfoot" => {
            matches!(child_tag, "tr" | "script" | "style" | "template")
        }
        "tr" => matches!(child_tag, "td" | "th" | "script" | "style" | "template"),
        "colgroup" => matches!(child_tag, "col" | "template"),
        _ => true,
    }
}

pub(crate) fn find_foster_target(
    doc: &Document,
    stack: &[NodeId],
) -> Option<(NodeId, Option<NodeId>)> {
    let mut pos = stack.len();
    while pos > 1 {
        pos = pos.saturating_sub(1);
        let nid = stack.get(pos).copied()?;
        if doc.is_shadow_root(nid) || doc.is_template_fragment(nid) {
            return None;
        }
        if doc.element(nid).is_some_and(|e| e.tag == "table") {
            if let Some(parent) = doc.node(nid).and_then(|n| n.parent) {
                return Some((parent, Some(nid)));
            }
            return stack.get(pos.saturating_sub(1)).copied().map(|p| (p, None));
        }
    }
    None
}

pub(crate) fn append_or_foster_node(
    doc: &mut Document,
    stack: &[NodeId],
    nid: NodeId,
    child_tag: Option<&str>,
) {
    let parent = stack.last().copied().unwrap_or(doc.root);
    let need_foster = doc.element(parent).is_some_and(|el| {
        is_table_foster_host(&el.tag)
            && child_tag.is_none_or(|ct| !is_allowed_in_table_host(&el.tag, ct))
    });
    if need_foster {
        if let Some((foster_parent, before_table)) = find_foster_target(doc, stack) {
            if doc.insert_before(foster_parent, nid, before_table).is_ok() {
                return;
            }
        }
    }
    let _ = doc.append_child(parent, nid);
}

pub(crate) fn reconstruct_active_fmt(
    doc: &mut Document,
    stack: &mut Vec<NodeId>,
    active: &mut Vec<ActiveFmtEntry>,
) {
    if active.is_empty() {
        return;
    }
    let mut start = active.len();
    while start > 0 {
        let prev = start.saturating_sub(1);
        match active.get(prev) {
            Some(ActiveFmtEntry::Marker) | None => break,
            Some(ActiveFmtEntry::Element { node_id, .. }) => {
                if stack.contains(node_id) {
                    break;
                }
                start = prev;
            }
        }
    }
    for idx in start..active.len() {
        let Some(ActiveFmtEntry::Element { tag, attrs, .. }) = active.get(idx).cloned() else {
            continue;
        };
        let eid = doc.create_element(&tag);
        for (k, v) in &attrs {
            let _ = doc.set_attr(eid, k, v);
        }
        append_or_foster_node(doc, stack, eid, Some(&tag));
        stack.push(eid);
        if let Some(ActiveFmtEntry::Element { node_id, .. }) = active.get_mut(idx) {
            *node_id = eid;
        }
    }
}

pub(crate) fn run_adoption_agency(
    doc: &mut Document,
    stack: &mut Vec<NodeId>,
    active: &mut Vec<ActiveFmtEntry>,
    cname: &str,
) -> bool {
    let mut active_idx: Option<usize> = None;
    for (idx, entry) in active.iter().enumerate().rev() {
        match entry {
            ActiveFmtEntry::Marker => break,
            ActiveFmtEntry::Element { tag, .. } if tag == cname => {
                active_idx = Some(idx);
                break;
            }
            ActiveFmtEntry::Element { .. } => {}
        }
    }
    let Some(a_idx) = active_idx else {
        return false;
    };
    let Some(ActiveFmtEntry::Element { node_id: fmt_id, tag: fmt_tag, attrs: fmt_attrs }) =
        active.get(a_idx).cloned()
    else {
        return false;
    };
    let Some(fmt_pos) = stack.iter().position(|&nid| nid == fmt_id) else {
        active.remove(a_idx);
        return true;
    };
    let fb_pos = stack
        .iter()
        .enumerate()
        .skip(fmt_pos.saturating_add(1))
        .find_map(|(idx, &nid)| {
            doc.element(nid)
                .filter(|el| is_special_block_tag(&el.tag))
                .map(|_| idx)
        });
    let Some(fb_idx) = fb_pos else {
        stack.truncate(fmt_pos);
        active.remove(a_idx);
        return true;
    };
    let fb_id = stack[fb_idx];
    let common_parent = doc
        .node(fmt_id)
        .and_then(|n| n.parent)
        .or_else(|| stack.get(fmt_pos.saturating_sub(1)).copied())
        .unwrap_or(doc.root);
    let next_sib = doc.next_sibling(fmt_id);
    let _ = doc.insert_before(common_parent, fb_id, next_sib);
    let existing_kids = doc
        .node(fb_id)
        .map(|n| n.children.clone())
        .unwrap_or_default();
    let clone_fmt = doc.create_element(&fmt_tag);
    for (k, v) in &fmt_attrs {
        let _ = doc.set_attr(clone_fmt, k, v);
    }
    for kid in existing_kids {
        let _ = doc.append_child(clone_fmt, kid);
    }
    let _ = doc.append_child(fb_id, clone_fmt);
    active.remove(a_idx);
    stack.truncate(fb_idx.saturating_add(1));
    if fmt_pos < stack.len() {
        stack.remove(fmt_pos);
    }
    true
}

pub(crate) fn in_svg_foreign_content(doc: &Document, stack: &[NodeId]) -> bool {
    for &nid in stack.iter().skip(1).rev() {
        if doc.is_shadow_root(nid) || doc.is_template_fragment(nid) {
            return false;
        }
        let Some(el) = doc.element(nid) else {
            continue;
        };
        if el.tag.eq_ignore_ascii_case("svg") {
            return true;
        }
        if el.tag.eq_ignore_ascii_case("foreignobject")
            || el.tag.eq_ignore_ascii_case("desc")
            || el.tag.eq_ignore_ascii_case("title")
        {
            return false;
        }
    }
    false
}

pub(crate) fn pop_svg_scope(doc: &Document, stack: &mut Vec<NodeId>) {
    let mut pos = stack.len();
    while pos > 1 {
        pos = pos.saturating_sub(1);
        let Some(nid) = stack.get(pos).copied() else {
            continue;
        };
        if doc.is_shadow_root(nid) || doc.is_template_fragment(nid) {
            return;
        }
        if doc
            .element(nid)
            .is_some_and(|el| el.tag.eq_ignore_ascii_case("svg"))
        {
            stack.truncate(pos);
            return;
        }
    }
}

pub(crate) fn is_svg_breakout_tag(low: &str) -> bool {
    matches!(
        low,
        "b" | "big"
            | "blockquote"
            | "body"
            | "br"
            | "center"
            | "code"
            | "dd"
            | "div"
            | "dl"
            | "dt"
            | "em"
            | "embed"
            | "h1"
            | "h2"
            | "h3"
            | "h4"
            | "h5"
            | "h6"
            | "head"
            | "hr"
            | "i"
            | "img"
            | "li"
            | "listing"
            | "menu"
            | "meta"
            | "nobr"
            | "ol"
            | "p"
            | "pre"
            | "ruby"
            | "s"
            | "small"
            | "span"
            | "strong"
            | "strike"
            | "sub"
            | "sup"
            | "table"
            | "tt"
            | "u"
            | "ul"
            | "var"
    )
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
