//! Counterfactual performance, bucketing soundness, and CSS Selectors 4 specificity
//! laws for pre-compiled functional pseudo-classes (`:is`, `:where`, `:not`, `:has`).

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::{parse_stylesheet_v2, MediaEnv, RuleIndex};
use blindbrowser::css_layout::ColorRgba;
use blindbrowser::css_measure::compute_box_styles_with_rules;
use blindbrowser::css_selectors::{selector_matches_v2, selector_specificity};
use blindbrowser::html5_tree::parse_html5;
use std::time::Instant;

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn next_hex_color(&mut self) -> (String, ColorRgba) {
        let v = self.next_u64();
        let r = ((v >> 16) & 0xFF) as u8 | 0x20;
        let g = ((v >> 8) & 0xFF) as u8;
        let b = (v & 0xFF) as u8;
        (format!("#{:02x}{:02x}{:02x}", r, g, b), ColorRgba { r, g, b, a: 255 })
    }
}

#[test]
fn precompiled_functional_pseudos_3000_nodes_fast_and_exact() {
    let mut rng = SplitMix64(0xA1B2_C3D4_E5F6_0718);
    let mut css = String::new();
    let mut expected_b = Vec::new();
    let mut expected_d = Vec::new();
    for i in 0..200usize {
        let (hex, rgba) = rng.next_hex_color();
        css.push_str(&format!(
            ":is(.a{i} .b{i}, .c{i} .d{i}) {{ color: {hex}; }}\n"
        ));
        expected_b.push(rgba);
        expected_d.push(rgba);
    }
    let (where_hex, where_rgba) = rng.next_hex_color();
    css.push_str(&format!(
        ":where(.wparent .wleaf, .walt .wleaf2) {{ color: {where_hex}; }}\n"
    ));
    let (not_hex, not_rgba) = rng.next_hex_color();
    css.push_str(&format!(
        ".ntgt:not(.blocked) {{ color: {not_hex}; }}\n"
    ));
    let (has_hex, has_rgba) = rng.next_hex_color();
    css.push_str(&format!(
        ".hcard:has(> .hflag) {{ color: {has_hex}; }}\n"
    ));

    let mut html = String::from("<!doctype html><html><body>");
    // 200 matched pairs + filler to hit >= 3,000 element nodes
    for i in 0..100usize {
        html.push_str(&format!(
            "<div class=\"a{i}\"><span id=\"mb{i}\" class=\"b{i}\">B</span></div>"
        ));
        html.push_str(&format!(
            "<div class=\"c{i}\"><span id=\"md{i}\" class=\"d{i}\">D</span></div>"
        ));
    }
    html.push_str("<div class=\"wparent\"><span id=\"wmatch\" class=\"wleaf\">W</span></div>");
    html.push_str("<span id=\"nmatch\" class=\"ntgt\">N</span>");
    html.push_str("<span id=\"nblock\" class=\"ntgt blocked\">X</span>");
    html.push_str("<div id=\"hmatch\" class=\"hcard\"><i class=\"hflag\">F</i></div>");
    html.push_str("<div id=\"hmiss\" class=\"hcard\"><i>M</i></div>");
    html.push_str("<span id=\"plain\">P</span>");
    for k in 0..2600usize {
        html.push_str(&format!("<div class=\"fill{}\">t</div>", k & 31));
    }
    html.push_str("</body></html>");

    let doc = parse_html5(&html);
    let env = MediaEnv::new(1280, 720);
    let rules = parse_stylesheet_v2(&css, &env);
    let t0 = Instant::now();
    let idx = RuleIndex::build(&rules);
    let styles = compute_box_styles_with_rules(&doc, &rules, Some(&idx), &env);
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert!(
        elapsed_ms < 80.0,
        "expected < 80ms for 200+ functional pseudo rules over 3000+ nodes, got {:.2} ms",
        elapsed_ms
    );

    let plain = doc.get_element_by_id("plain").expect("plain");
    let default_color = styles[plain].color;
    for i in 0..100usize {
        let mb = doc.get_element_by_id(&format!("mb{i}")).expect("mb");
        let md = doc.get_element_by_id(&format!("md{i}")).expect("md");
        assert_eq!(styles[mb].color, expected_b[i]);
        assert_eq!(styles[md].color, expected_d[i]);
        assert_ne!(styles[mb].color, default_color);
        assert_ne!(styles[md].color, default_color);
    }
    let wmatch = doc.get_element_by_id("wmatch").expect("wmatch");
    let nmatch = doc.get_element_by_id("nmatch").expect("nmatch");
    let nblock = doc.get_element_by_id("nblock").expect("nblock");
    let hmatch = doc.get_element_by_id("hmatch").expect("hmatch");
    let hmiss = doc.get_element_by_id("hmiss").expect("hmiss");
    assert_eq!(styles[wmatch].color, where_rgba);
    assert_eq!(styles[nmatch].color, not_rgba);
    assert_eq!(styles[nblock].color, default_color);
    assert_ne!(styles[nmatch].color, styles[nblock].color);
    assert_eq!(styles[hmatch].color, has_rgba);
    assert_eq!(styles[hmiss].color, default_color);
    assert_ne!(styles[hmatch].color, styles[hmiss].color);
}

#[test]
fn css4_specificity_and_dual_branch_dedup_laws() {
    assert_eq!(selector_specificity(":where(#id.cls)"), (0, 0, 0));
    assert_eq!(selector_specificity(":is(#id, span)"), (1, 0, 0));
    assert_eq!(selector_specificity(":not(#id, .a.b)"), (1, 0, 0));
    assert_eq!(selector_specificity(":has(> #id, .a)"), (1, 0, 0));
    assert_eq!(selector_specificity("div:is(.a, .b.c)"), (0, 2, 1));

    let mut rng = SplitMix64(0x55AA_1234_9876_FEDC);
    let (h_where, _) = rng.next_hex_color();
    let (h_span, c_span) = rng.next_hex_color();
    let (h_is, c_is) = rng.next_hex_color();
    let (h_cls, _) = rng.next_hex_color();
    let (h_dual, c_dual) = rng.next_hex_color();
    let (h_late, c_late) = rng.next_hex_color();

    let html = r#"<!doctype html><html><body>
      <em id="w_id" class="wcls">W</em>
      <span id="i_id" class="icls">I</span>
      <div id="dual" class="da db">D</div>
      <div id="only_a" class="da">A</div>
      <div id="only_b" class="db">B</div>
      <div id="neither" class="dc">N</div>
    </body></html>"#;

    let css = format!(
        ":where(#w_id.wcls) {{ color: {h_where}; }}\n\
         em {{ color: {h_span}; }}\n\
         :is(#i_id, span) {{ color: {h_is}; }}\n\
         .icls {{ color: {h_cls}; }}\n\
         :is(.da, .db) {{ color: {h_dual}; }}\n\
         .db {{ color: {h_late}; }}\n"
    );
    let doc = parse_html5(html);
    let env = MediaEnv::new(1280, 720);
    let rules = parse_stylesheet_v2(&css, &env);
    let idx = RuleIndex::build(&rules);
    let styles = compute_box_styles_with_rules(&doc, &rules, Some(&idx), &env);

    let w_id = doc.get_element_by_id("w_id").expect("w_id");
    let i_id = doc.get_element_by_id("i_id").expect("i_id");
    let dual = doc.get_element_by_id("dual").expect("dual");
    let only_a = doc.get_element_by_id("only_a").expect("only_a");
    let only_b = doc.get_element_by_id("only_b").expect("only_b");
    let neither = doc.get_element_by_id("neither").expect("neither");

    assert_eq!(styles[w_id].color, c_span);
    assert_eq!(styles[i_id].color, c_is);
    assert_ne!(styles[w_id].color, styles[i_id].color);
    // Node matching BOTH branches of `:is(.da, .db)` is deduped cleanly; later `.db` wins tie.
    assert_eq!(styles[dual].color, c_late);
    assert_eq!(styles[only_a].color, c_dual);
    assert_eq!(styles[only_b].color, c_late);
    assert_ne!(styles[only_a].color, styles[neither].color);
}

#[test]
fn universal_branch_fallback_nested_has_and_depth_guard() {
    let mut rng = SplitMix64(0xDEAD_BEEF_CAFE_BABE);
    let (h_univ, c_univ) = rng.next_hex_color();
    let (h_attr, c_attr) = rng.next_hex_color();
    let (h_mix, c_mix) = rng.next_hex_color();
    let (h_sib, c_sib) = rng.next_hex_color();

    let html = r#"<!doctype html><html><body>
      <div id="plain_div">P</div>
      <div id="attr_div" data-k="yes">A</div>
      <div id="mix_hit" class="mx">M</div>
      <div id="mix_miss" class="mz">Z</div>
      <div id="sib_host" class="sh">H</div>
      <span class="next-marker">NM</span>
    </body></html>"#;

    let css = format!(
        ":is(*, .never) {{ color: {h_univ}; }}\n\
         :where(.never2, [data-k=\"yes\"]) {{ background-color: {h_attr}; }}\n\
         :is(*, .q):where(.mx, .my) {{ background-color: {h_mix}; }}\n\
         :has(+ .next-marker) {{ color: {h_sib}; }}\n"
    );
    let doc = parse_html5(html);
    let env = MediaEnv::new(1280, 720);
    let rules = parse_stylesheet_v2(&css, &env);
    let idx = RuleIndex::build(&rules);
    let styles = compute_box_styles_with_rules(&doc, &rules, Some(&idx), &env);

    let plain_div = doc.get_element_by_id("plain_div").expect("plain_div");
    let attr_div = doc.get_element_by_id("attr_div").expect("attr_div");
    let mix_hit = doc.get_element_by_id("mix_hit").expect("mix_hit");
    let mix_miss = doc.get_element_by_id("mix_miss").expect("mix_miss");
    let sib_host = doc.get_element_by_id("sib_host").expect("sib_host");

    assert_eq!(styles[plain_div].color, c_univ);
    assert_eq!(styles[attr_div].background, c_attr);
    assert_ne!(styles[attr_div].background, styles[plain_div].background);
    assert_eq!(styles[mix_hit].background, c_mix);
    assert_eq!(styles[mix_miss].background, styles[plain_div].background);
    assert_ne!(styles[mix_hit].background, styles[mix_miss].background);
    assert_eq!(styles[sib_host].color, c_sib);
    assert_ne!(styles[sib_host].color, styles[plain_div].color);

    // Bounded nesting depth guard: 10-level nested :is(...) must return false without panic.
    let deep = format!("{}div{}", ":is(".repeat(10), ")".repeat(10));
    assert!(!selector_matches_v2(&doc, plain_div, &deep, &env));
    assert!(selector_matches_v2(&doc, plain_div, ":is(:where(div))", &env));
    assert_eq!(selector_specificity(&deep), (0, 0, 0));
}
