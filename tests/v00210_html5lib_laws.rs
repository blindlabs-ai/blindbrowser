//! Original HTML5 tokenizer and tree-construction verification laws.

use blindbrowser::html5_entities::decode_html_entities_in_attr;
use blindbrowser::html5_tree::{decode_html_entities, parse_html5, parse_html5_fragment};
use blindbrowser::html_dom::{Document, NodeId, NodeKind};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn tag_of(doc: &Document, id: NodeId) -> &str {
    doc.element(id).map_or("", |e| e.tag.as_str())
}

fn collect_tags_preorder(doc: &Document, id: NodeId, out: &mut Vec<String>) {
    if let Some(el) = doc.element(id) {
        out.push(el.tag.clone());
    }
    if let Some(node) = doc.node(id) {
        for &cid in &node.children {
            collect_tags_preorder(doc, cid, out);
        }
    }
}

#[test]
fn numeric_decimal_and_hex_entities_with_optional_semicolon() {
    assert_eq!(decode_html_entities("&#65;&#66;&#x43;&#X44;"), "ABCD");
    assert_eq!(decode_html_entities("&#65 &#x42!"), "A B!");
    assert_eq!(decode_html_entities("&#x1F680;"), "\u{1F680}");
    assert_eq!(decode_html_entities("&#9731"), "\u{2603}");
}

#[test]
fn nul_surrogate_and_overflow_numeric_entities_map_to_fffd() {
    assert_eq!(decode_html_entities("&#0;&#x0;"), "\u{FFFD}\u{FFFD}");
    assert_eq!(decode_html_entities("&#xD800;&#xDFFF;"), "\u{FFFD}\u{FFFD}");
    assert_eq!(decode_html_entities("&#x110000;&#99999999;"), "\u{FFFD}\u{FFFD}");
}

#[test]
fn win1252_c1_numeric_entities_decode_to_unicode_equivalents() {
    assert_eq!(
        decode_html_entities("&#128;&#x97;&#147;&#148;"),
        "\u{20AC}\u{2014}\u{201C}\u{201D}"
    );
}

#[test]
fn attr_entity_decoding_guards_query_params_without_semicolon() {
    assert_eq!(decode_html_entities_in_attr("?a=1&copy=2&reg1=3"), "?a=1&copy=2&reg1=3");
    assert_eq!(decode_html_entities_in_attr("a&copy;b"), "a\u{00A9}b");
    let doc = parse_html5("<a id='lnk' href='/s?x=1&copy=2' title='&copy; ok'>go</a>");
    let lnk = doc.get_element_by_id("lnk").expect("lnk");
    assert_eq!(doc.get_attr(lnk, "href"), Some("/s?x=1&copy=2"));
    assert_eq!(doc.get_attr(lnk, "title"), Some("\u{00A9} ok"));
}

#[test]
fn raw_nul_bytes_become_replacement_char_in_html5() {
    let doc = parse_html5("<p id='p' title='a\0b'>x\0y</p><!--c\0d-->");
    let p = doc.get_element_by_id("p").expect("p");
    assert_eq!(doc.get_attr(p, "title"), Some("a\u{FFFD}b"));
    assert_eq!(doc.text_content(p), "x\u{FFFD}y");
    assert!(doc
        .nodes
        .iter()
        .any(|n| matches!(&n.kind, NodeKind::Comment(s) if s == "c\u{FFFD}d")));
}

#[test]
fn duplicate_attributes_keep_first_occurrence_only() {
    let doc = parse_html5(
        "<div id='first' id='second' data-k='one' DATA-K='two' class='a' class='b'>ok</div>",
    );
    let el = doc.get_element_by_id("first").expect("first");
    assert_eq!(doc.get_element_by_id("second"), None);
    assert_eq!(doc.get_attr(el, "data-k"), Some("one"));
    assert_eq!(doc.get_attr(el, "class"), Some("a"));
}

#[test]
fn tag_scanner_handles_quotes_gt_inside_attr_and_slash_separators() {
    let doc = parse_html5("<div id='q'/data-expr=\"a>b &amp; c\" class=unquoted>ok</div>");
    let el = doc.get_element_by_id("q").expect("q");
    assert_eq!(doc.get_attr(el, "data-expr"), Some("a>b & c"));
    assert_eq!(doc.get_attr(el, "class"), Some("unquoted"));
    assert_eq!(doc.text_content(el), "ok");
}

#[test]
fn script_escaped_comment_and_nested_script_tag_do_not_prematurely_close() {
    let html = concat!(
        "<script><!-- const s = '<script>inner()</script>'; --> window.ok = 1;</script>",
        "<p id='after'>visible</p>",
    );
    let doc = parse_html5(html);
    assert_eq!(doc.scripts.len(), 1);
    assert!(doc.scripts[0].contains("inner()"));
    assert!(doc.scripts[0].contains("window.ok = 1"));
    let after = doc.get_element_by_id("after").expect("after");
    assert_eq!(doc.text_content(after), "visible");
}

#[test]
fn script_escaped_without_double_escape_closes_on_end_script() {
    let html = "<script><!-- comment\n</script><p id='after'>done</p>";
    let doc = parse_html5(html);
    assert_eq!(doc.scripts.len(), 1);
    assert_eq!(doc.get_element_by_id("after").map(|id| doc.text_content(id)), Some("done".into()));
}

#[test]
fn style_and_script_ignore_prefix_lookalike_close_tags() {
    let html = "<style>body{color:red}/*</stylex>*/</STYLE><p id='p'>ok</p>";
    let doc = parse_html5(html);
    assert_eq!(doc.styles.len(), 1);
    assert!(doc.styles[0].contains("</stylex>"));
    assert_eq!(doc.get_element_by_id("p").map(|id| doc.text_content(id)), Some("ok".into()));
}

#[test]
fn rcdata_textarea_and_title_keep_markup_literal_outside_svg() {
    let doc = parse_html5(concat!(
        "<head><title>A &amp; <b>B</b></title></head>",
        "<body><textarea id='ta'><span>1</span></textarea></body>",
    ));
    let title = doc.query_selector("title").expect("title");
    assert_eq!(doc.text_content(title), "A & <b>B</b>");
    assert_eq!(doc.query_selector("title b"), None);
    let ta = doc.get_element_by_id("ta").expect("ta");
    assert_eq!(doc.get_value(ta), Some("<span>1</span>"));
    assert_eq!(doc.query_selector("textarea span"), None);
}

#[test]
fn non_alpha_lt_stays_literal_text_and_recovers_next_tag() {
    let doc = parse_html5("<p id='p'>1 < 2 && 3 < 4</p><<div id='d'>ok</div>");
    let p = doc.get_element_by_id("p").expect("p");
    assert_eq!(doc.text_content(p), "1 < 2 && 3 < 4");
    let d = doc.get_element_by_id("d").expect("d");
    assert_eq!(doc.text_content(d), "ok");
}

#[test]
fn implicit_closing_respects_p_scope_barriers_and_lists() {
    let doc = parse_html5(
        "<p id='p1'>one<button id='btn'><p id='p2'>in-btn</button><div id='d'>blk</div>",
    );
    let p1 = doc.get_element_by_id("p1").expect("p1");
    let btn = doc.get_element_by_id("btn").expect("btn");
    let p2 = doc.get_element_by_id("p2").expect("p2");
    let d = doc.get_element_by_id("d").expect("d");
    assert_eq!(doc.node(btn).and_then(|n| n.parent), Some(p1));
    assert_eq!(doc.node(p2).and_then(|n| n.parent), Some(btn));
    assert_ne!(doc.node(d).and_then(|n| n.parent), Some(p1));

    let dl = parse_html5("<dl><dt id='t1'>K<dd id='d1'>V<dt id='t2'>K2</dl>");
    let t1 = dl.get_element_by_id("t1").expect("t1");
    let d1 = dl.get_element_by_id("d1").expect("d1");
    let t2 = dl.get_element_by_id("t2").expect("t2");
    let parent = dl.node(t1).and_then(|n| n.parent);
    assert_eq!(dl.node(d1).and_then(|n| n.parent), parent);
    assert_eq!(dl.node(t2).and_then(|n| n.parent), parent);
}

#[test]
fn implicit_closing_headings_and_stray_end_br() {
    let doc = parse_html5("<div id='box'><h1 id='h1'>A<h2 id='h2'>B</br>C</div>");
    let box_id = doc.get_element_by_id("box").expect("box");
    let h1 = doc.get_element_by_id("h1").expect("h1");
    let h2 = doc.get_element_by_id("h2").expect("h2");
    assert_eq!(doc.node(h1).and_then(|n| n.parent), Some(box_id));
    assert_eq!(doc.node(h2).and_then(|n| n.parent), Some(box_id));
    assert!(doc.query_selector("h2 br").is_some());
}

#[test]
fn head_stays_open_for_metadata_and_closes_for_body_flow() {
    let doc = parse_html5("<html><head><meta charset='utf-8'><title>T</title><div id='x'>Hi</div>");
    let head = doc.query_selector("head").expect("head");
    let x = doc.get_element_by_id("x").expect("x");
    assert!(doc.query_selector("head meta").is_some());
    assert!(doc.query_selector("head title").is_some());
    assert_ne!(doc.node(x).and_then(|n| n.parent), Some(head));
}

#[test]
fn template_inert_fragment_isolates_close_tags_and_styles() {
    let doc = parse_html5(concat!(
        "<div id='outer'><template id='t'><span id='s'>x</div>",
        "<p id='after'>y</p></template><em id='tail'>z</em></div>",
    ));
    let outer = doc.get_element_by_id("outer").expect("outer");
    let tpl = doc.get_element_by_id("t").expect("tpl");
    let frag = doc.template_content(tpl).expect("frag");
    let tail = doc.get_element_by_id("tail").expect("tail");
    assert_eq!(doc.node(tail).and_then(|n| n.parent), Some(outer));
    let mut frag_tags = Vec::new();
    collect_tags_preorder(&doc, frag, &mut frag_tags);
    assert!(frag_tags.iter().any(|t| t == "p"));
    assert_eq!(doc.get_element_by_id("after"), None);
}

#[test]
fn declarative_shadow_dom_attaches_open_and_closed_roots_and_slots() {
    let doc = parse_html5(concat!(
        "<div id='host'><template shadowrootmode='open'><slot name='lbl'></slot></template>",
        "<span id='light' slot='lbl'>Hello</span></div>",
    ));
    let host = doc.get_element_by_id("host").expect("host");
    let sr = doc.node(host).and_then(|n| n.shadow_root).expect("shadow root");
    let light = doc.get_element_by_id("light").expect("light");
    let slot = doc.node(sr).and_then(|n| n.children.first().copied()).expect("slot");
    assert_eq!(doc.node(light).and_then(|n| n.assigned_slot), Some(slot));
}

#[test]
fn svg_foreign_content_adjusts_camelcase_tags_attrs_and_self_close() {
    let doc = parse_html5(concat!(
        "<svg id='s' viewbox='0 0 100 100' preserveaspectratio='xMidYMid'>",
        "<defs><lineargradient id='lg' gradientunits='userSpaceOnUse'/></defs>",
        "<clippath id='cp'><rect id='r' x='0' y='0'/><circle id='c' cx='5' cy='5'/></clippath>",
        "<foreignobject id='fo'><div id='html_in'>inside</div></foreignobject>",
        "</svg>",
    ));
    let svg = doc.get_element_by_id("s").expect("s");
    let lg = doc.get_element_by_id("lg").expect("lg");
    let cp = doc.get_element_by_id("cp").expect("cp");
    let r = doc.get_element_by_id("r").expect("r");
    let c = doc.get_element_by_id("c").expect("c");
    let fo = doc.get_element_by_id("fo").expect("fo");
    let html_in = doc.get_element_by_id("html_in").expect("html_in");

    assert_eq!(tag_of(&doc, lg), "linearGradient");
    assert_eq!(tag_of(&doc, cp), "clipPath");
    assert_eq!(tag_of(&doc, fo), "foreignObject");
    assert_eq!(doc.node(r).and_then(|n| n.parent), Some(cp));
    assert_eq!(doc.node(c).and_then(|n| n.parent), Some(cp));
    assert_eq!(doc.node(html_in).and_then(|n| n.parent), Some(fo));
    assert_eq!(doc.get_attr(svg, "viewBox"), Some("0 0 100 100"));
    assert_eq!(doc.get_attr(svg, "preserveAspectRatio"), Some("xMidYMid"));
    assert_eq!(doc.get_attr(lg, "gradientUnits"), Some("userSpaceOnUse"));
    assert!(doc
        .get_inner_html(doc.root)
        .contains("viewBox=\"0 0 100 100\""));
}

#[test]
fn svg_breakout_html_tags_exit_svg_while_html_div_slash_stays_open() {
    let doc = parse_html5(
        "<svg id='s'><rect/><div id='out'>x</div></svg><div/><span id='in'>y</span>",
    );
    let svg = doc.get_element_by_id("s").expect("s");
    let out = doc.get_element_by_id("out").expect("out");
    assert_ne!(doc.node(out).and_then(|n| n.parent), Some(svg));
    let span = doc.get_element_by_id("in").expect("in");
    let span_parent = doc.node(span).and_then(|n| n.parent).expect("parent");
    assert_eq!(tag_of(&doc, span_parent), "div");
}

#[test]
fn adoption_agency_misnested_inline_tags_preserve_text_and_split_formatting() {
    let doc = parse_html5("<div id='wrap'><b>1<i>2</b>3</i></div>");
    let wrap = doc.get_element_by_id("wrap").expect("wrap");
    assert_eq!(doc.text_content(wrap), "123");
    let mut tags = Vec::new();
    collect_tags_preorder(&doc, wrap, &mut tags);
    assert_eq!(tags, vec!["div", "b", "i", "i"]);
}

#[test]
fn adoption_agency_with_furthest_block_reparents_without_text_loss() {
    let doc = parse_html5("<div id='wrap'><b>1<p id='p'>2<i>3</b>4</i>5</p></div>");
    let wrap = doc.get_element_by_id("wrap").expect("wrap");
    let p = doc.get_element_by_id("p").expect("p");
    assert_eq!(doc.text_content(wrap), "12345");
    assert_eq!(doc.node(p).and_then(|n| n.parent), Some(wrap));
    assert_eq!(doc.text_content(p), "2345");
    let p_children: Vec<&str> = doc
        .node(p)
        .expect("p node")
        .children
        .iter()
        .filter_map(|&cid| doc.element(cid).map(|e| e.tag.as_str()))
        .collect();
    assert_eq!(p_children, vec!["b", "i"]);
}

#[test]
fn nested_anchor_implicitly_closes_previous_anchor() {
    let doc = parse_html5("<div id='w'><a id='a1' href='/1'>one<a id='a2' href='/2'>two</a></div>");
    let w = doc.get_element_by_id("w").expect("w");
    let a1 = doc.get_element_by_id("a1").expect("a1");
    let a2 = doc.get_element_by_id("a2").expect("a2");
    assert_eq!(doc.node(a1).and_then(|n| n.parent), Some(w));
    assert_eq!(doc.node(a2).and_then(|n| n.parent), Some(w));
    assert_eq!(doc.text_content(a1), "one");
    assert_eq!(doc.text_content(a2), "two");
}

#[test]
fn table_foster_parents_disallowed_elements_and_bare_text_before_table() {
    let doc = parse_html5(concat!(
        "<div id='w'><table id='t'>bare<b id='fb'>foster</b>",
        "<tr><td id='c'>cell</td></tr></table></div>",
    ));
    let w = doc.get_element_by_id("w").expect("w");
    let t = doc.get_element_by_id("t").expect("t");
    let fb = doc.get_element_by_id("fb").expect("fb");
    let c = doc.get_element_by_id("c").expect("c");
    assert_eq!(doc.node(fb).and_then(|n| n.parent), Some(w));
    assert_eq!(doc.next_sibling(fb), Some(t));
    assert_eq!(doc.text_content(t), "cell");
    assert_eq!(doc.text_content(c), "cell");
    assert_eq!(doc.text_content(w), "barefostercell");
}

#[test]
fn table_foster_open_tag_recovers_cleanly_on_next_tr() {
    let doc = parse_html5(concat!(
        "<div id='w'><table id='t'><span id='s'>oops",
        "<tr><td id='c'>ok</td></tr></table></div>",
    ));
    let w = doc.get_element_by_id("w").expect("w");
    let t = doc.get_element_by_id("t").expect("t");
    let s = doc.get_element_by_id("s").expect("s");
    let c = doc.get_element_by_id("c").expect("c");
    assert_eq!(doc.node(s).and_then(|n| n.parent), Some(w));
    assert_eq!(doc.text_content(s), "oops");
    assert_eq!(doc.text_content(t), "ok");
    assert_eq!(doc.text_content(c), "ok");
}

#[test]
fn malformed_eof_inputs_never_panic_and_stay_bounded() {
    let cases = [
        "<div id='x' data-a=\"unterminated",
        "<script><!-- <script>unclosed",
        "<!-- unterminated comment",
        "<template><div id='a'><p><b><i>",
        "<",
        "</",
        "<table><tr><td><svg><lineargradient>",
    ];
    for case in cases {
        let doc = parse_html5(case);
        assert!(!doc.nodes.is_empty());
        let frag = parse_html5_fragment(case);
        assert!(!frag.nodes.is_empty());
    }
}

#[test]
fn fragment_whitespace_preserved_and_script_escaped_honored() {
    let frag = parse_html5_fragment(
        "<span>A</span> <span>B</span><script><!-- <script>x</script> -->y</script>",
    );
    assert!(frag.scripts.is_empty());
    assert_eq!(frag.text_content(frag.root), "A B");
}

#[test]
fn splitmix64_counterfactual_fuzz_html5_structural_invariance() {
    let tokens = [
        "<div>", "<p>", "<b>", "<i>", "<a>", "<table>", "<tr>", "<td>", "<svg>",
        "<foreignobject>", "<template>", "</div>", "</p>", "</b>", "</i>", "</a>", "</table>",
        "</tr>", "</td>", "</svg>", "</template>", "<script><!--<script>1</script>--></script>",
        "<!--c-->", "&#x41;", "&#0;", " < ", "<span id='k' id='dup'>",
        "<svg viewbox='0 0 1 1'>", " tok ",
    ];
    let mut s1: u64 = 0xDEAD_BEEF_CAFE_0210;
    let mut s2: u64 = 0x1234_5678_9ABC_DEF0;
    for round in 0..64usize {
        let mut h1 = String::new();
        let mut h2 = String::new();
        for _ in 0..24 {
            let idx1 = (splitmix64(&mut s1) as usize) % tokens.len();
            let idx2 = (splitmix64(&mut s2) as usize) % tokens.len();
            h1.push_str(tokens[idx1]);
            h2.push_str(tokens[idx2]);
        }
        let close_trail = format!("{}{}", "</template>".repeat(24), "</svg>".repeat(24));
        h1.push_str(&close_trail);
        h2.push_str(&close_trail);
        h1.push_str(&format!("<span id='mk1_{round}'>M1_{round}</span>"));
        h2.push_str(&format!("<span id='mk2_{round}'>M2_{round}</span>"));
        let d1 = parse_html5(&h1);
        let d2 = parse_html5(&h2);
        let m1 = d1.get_element_by_id(&format!("mk1_{round}")).expect("mk1");
        let m2 = d2.get_element_by_id(&format!("mk2_{round}")).expect("mk2");
        assert_eq!(d1.text_content(m1), format!("M1_{round}"));
        assert_eq!(d2.text_content(m2), format!("M2_{round}"));
        assert_ne!(d1.nodes, d2.nodes);
    }
}
