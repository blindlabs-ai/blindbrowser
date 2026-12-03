//! Counterfactual laws for CSS adoptedStyleSheets, Shadow DOM scoping & caching,
//! modern CSS3 selectors/@layer/nesting/media, replaced intrinsic sizing,
//! HTML5 <script type="module"> collection, and >= 3.0 MiB RuleIndex parity.

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::{
    parse_stylesheet_v2, DisplayV2, MediaEnv, RuleIndex,
};
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{compute_layout, ColorRgba};
use blindbrowser::css_measure::{compute_box_styles, compute_box_styles_with_rules};
use blindbrowser::html5_tree::parse_html5;
use blindbrowser::html_dom::{assign_slots, ScriptExecMode, ScriptTag, ShadowMode};
use blindbrowser::parse_html_sanitized;
use std::time::Instant;

#[test]
fn doc_and_shadow_adopted_stylesheets_cascade_and_isolation() {
    let html = r#"<!doctype html><html><body>
      <style>.card { color: #112233; }</style>
      <div id="light-card" class="card">Light</div>
      <div id="light-inner" class="inner">Light Inner</div>
      <span id="unslotted" class="tag">Unslotted</span>
      <x-widget id="w1"><span id="slotted1" class="tag">Slotted</span></x-widget>
      <x-widget id="w2"><span id="slotted2" class="tag">Plain</span></x-widget>
    </body></html>"#;

    let mut doc = parse_html5(html);
    let w1 = doc.get_element_by_id("w1").expect("w1");
    let w2 = doc.get_element_by_id("w2").expect("w2");
    let sr1 = doc.attach_shadow(w1, ShadowMode::Open).expect("sr1");
    let sr2 = doc.attach_shadow(w2, ShadowMode::Open).expect("sr2");

    // Populate sr1 (adopted-only shadow root + >= 8 rules for RuleIndex caching)
    let inner1 = doc.create_element("div");
    let _ = doc.set_attr(inner1, "class", "inner");
    let slot1 = doc.create_element("slot");
    let _ = doc.append_child(inner1, slot1);
    let _ = doc.append_child(sr1, inner1);
    assign_slots(&mut doc, w1);

    let inner2 = doc.create_element("div");
    let _ = doc.set_attr(inner2, "class", "inner");
    let slot2 = doc.create_element("slot");
    let _ = doc.append_child(inner2, slot2);
    let _ = doc.append_child(sr2, inner2);
    assign_slots(&mut doc, w2);

    let env = MediaEnv::new(1280, 720);
    let light_card = doc.get_element_by_id("light-card").expect("light-card");
    let light_inner = doc.get_element_by_id("light-inner").expect("light-inner");
    let slotted1 = doc.get_element_by_id("slotted1").expect("slotted1");
    let unslotted = doc.get_element_by_id("unslotted").expect("unslotted");

    let base_styles = compute_box_styles(&doc, ".card { color: #223344; }", &env);
    let base_v1 = compute_layout(&doc, ".card { color: #223344; }", 1280, 720);
    assert_eq!(base_styles[light_card].color, ColorRgba { r: 0x22, g: 0x33, b: 0x44, a: 255 });

    // Append document.adoptedStyleSheets (overrides <style> and stylesheet arg)
    doc.set_doc_adopted_stylesheets(vec![".card { color: #aa1122; }".to_string()]);

    // Adopted-only shadow stylesheet on sr1 (>= 8 rules so RuleIndex activates)
    let shadow_sheet = r#"
        :host { padding: 12px; }
        .unused-a { color: #010101; }
        .unused-b { color: #020202; }
        .unused-c { color: #030303; }
        .unused-d { color: #040404; }
        .unused-e { color: #050505; }
        .unused-f { color: #060606; }
        .unused-g { color: #070707; }
        .inner { color: #00cc44; }
        ::slotted(.tag) { color: #ff6600; }
    "#;
    doc.set_shadow_adopted_stylesheets(sr1, vec![shadow_sheet.to_string()]);

    let adopted_styles = compute_box_styles(&doc, ".card { color: #223344; }", &env);
    let adopted_v1 = compute_layout(&doc, ".card { color: #223344; }", 1280, 720);

    // Document cascade + v1 layout counterfactual
    assert_eq!(adopted_styles[light_card].color, ColorRgba { r: 0xaa, g: 0x11, b: 0x22, a: 255 });
    assert_ne!(adopted_styles[light_card].color, base_styles[light_card].color);
    assert_ne!(adopted_v1.paint_cmds, base_v1.paint_cmds);

    // ShadowRoot isolation + host + slotted counterfactuals
    assert_eq!(adopted_styles[inner1].color, ColorRgba { r: 0x00, g: 0xcc, b: 0x44, a: 255 });
    assert_ne!(adopted_styles[inner1].color, adopted_styles[inner2].color);
    assert_ne!(adopted_styles[inner1].color, adopted_styles[light_inner].color);
    assert_eq!(adopted_styles[w1].padding, [12, 12, 12, 12]);
    assert_ne!(adopted_styles[w1].padding, adopted_styles[w2].padding);
    assert_eq!(adopted_styles[slotted1].color, ColorRgba { r: 0xff, g: 0x66, b: 0x00, a: 255 });
    assert_ne!(adopted_styles[slotted1].color, adopted_styles[unslotted].color);

    // Shadow adoptedStyleSheets overrides internal <style> in cascade order
    let sr_style = doc.create_element("style");
    let sr_style_txt = doc.create_text(".inner { color: #111111; }");
    let _ = doc.append_child(sr_style, sr_style_txt);
    let _ = doc.append_child(sr1, sr_style);
    let after_sr_style = compute_box_styles(&doc, "", &env);
    assert_eq!(after_sr_style[inner1].color, ColorRgba { r: 0x00, g: 0xcc, b: 0x44, a: 255 });
}

#[test]
fn host_slotted_custom_vars_and_nested_var_fallbacks() {
    let html = r#"<!doctype html><html><body>
      <div class="Active">
        <x-panel id="p_inactive"><span id="s_in" class="MyClass">A</span></x-panel>
        <x-panel id="p_active" class="Active"><span id="s_act" class="MyClass">B</span></x-panel>
      </div>
    </body></html>"#;

    let mut doc = parse_html5(html);
    let p_in = doc.get_element_by_id("p_inactive").expect("p_inactive");
    let p_act = doc.get_element_by_id("p_active").expect("p_active");

    let build_shadow = |doc: &mut blindbrowser::Document, host| {
        let sr = doc.attach_shadow(host, ShadowMode::Open).expect("sr");
        let box_el = doc.create_element("div");
        let _ = doc.set_attr(box_el, "class", "box");
        let slot = doc.create_element("slot");
        let _ = doc.append_child(box_el, slot);
        let _ = doc.append_child(sr, box_el);
        assign_slots(doc, host);
        let css = r#"
            :host { --accent: #224466; --fallback: #336699; color: #111111; }
            :host(.Active) { --accent: #ee2244; color: #ee2244; }
            .box {
                color: var(--missing, var(--accent, #000000));
                background-color: var(--undef, var(--fallback, #123456));
                padding: var(--p-x, 4px) var(--p-y, 8px);
            }
            ::slotted(.MyClass) { color: #00aa88; }
        "#;
        doc.set_shadow_adopted_stylesheets(sr, vec![css.to_string()]);
        box_el
    };

    let box_in = build_shadow(&mut doc, p_in);
    let box_act = build_shadow(&mut doc, p_act);
    let s_act = doc.get_element_by_id("s_act").expect("s_act");
    let env = MediaEnv::new(800, 600);
    let styles = compute_box_styles(&doc, "", &env);

    // Strict :host(.Active) must NOT match via parent .Active
    assert_eq!(styles[p_in].color, ColorRgba { r: 0x11, g: 0x11, b: 0x11, a: 255 });
    assert_eq!(styles[p_act].color, ColorRgba { r: 0xee, g: 0x22, b: 0x44, a: 255 });
    assert_ne!(styles[p_in].color, styles[p_act].color);

    // Cross-shadow --var + nested var() + sibling var()
    assert_eq!(styles[box_in].color, ColorRgba { r: 0x22, g: 0x44, b: 0x66, a: 255 });
    assert_eq!(styles[box_act].color, ColorRgba { r: 0xee, g: 0x22, b: 0x44, a: 255 });
    assert_eq!(styles[box_act].background, ColorRgba { r: 0x33, g: 0x66, b: 0x99, a: 255 });
    assert_eq!(styles[box_act].padding, [4, 8, 4, 8]);

    // Case-preserving ::slotted(.MyClass)
    assert_eq!(styles[s_act].color, ColorRgba { r: 0x00, g: 0xaa, b: 0x88, a: 255 });
}

#[test]
fn hidden_attr_ua_default_vs_author_override() {
    let html = r#"<!doctype html><html><body>
      <div id="h_ua" hidden>Hidden</div>
      <div id="h_flex" class="force-show" hidden><div>Shown</div></div>
    </body></html>"#;
    let doc = parse_html5(html);
    let h_ua = doc.get_element_by_id("h_ua").expect("h_ua");
    let h_flex = doc.get_element_by_id("h_flex").expect("h_flex");
    let css = ".force-show { display: flex; height: 42px; }";
    let env = MediaEnv::new(800, 600);
    let styles = compute_box_styles(&doc, css, &env);
    let scene = layout_document_v2(&doc, css, &env);

    assert_eq!(styles[h_ua].display, DisplayV2::None);
    assert_eq!(styles[h_flex].display, DisplayV2::Flex);
    assert_ne!(styles[h_ua].display, styles[h_flex].display);
    assert_eq!(scene.bounds_of(h_ua).map(|b| b.3).unwrap_or(0), 0);
    assert_eq!(scene.bounds_of(h_flex).map(|b| b.3), Some(42));
}

#[test]
fn modern_selectors_where_is_not_has_layer_nesting_and_media() {
    let html = r#"<!doctype html><html><body>
      <div id="parent" style="font-size: 20px;">
        <div id="where_target">Where</div>
        <div id="is_target" class="box">Is</div>
        <div id="has_owner" class="card" data-tags="Foo Bar" data-lang="en-US">
          <span class="badge">Badge</span>
          <a id="nested_link" href="https://example.org/app.rs" title="About Rust">Rust</a>
        </div>
        <div id="plain_card" class="card skip">Plain</div>
        <section id="layer_card" class="card">Layered</section>
      </div>
    </body></html>"#;
    let doc = parse_html5(html);
    let css = r#"
        @layer base, theme;
        @layer base { .card { color: #aa0000; } }
        @layer theme { .card { color: #0077aa; } }
        :where(#where_target, .ghost) { color: #990000; }
        div { color: #009900; }
        :is(#is_target, .ghost) { color: #0000cc; }
        .box { color: #cc0000; }
        .card:not(.skip, [disabled]):has(> .badge) {
            background-color: #102030;
            font-size: 150%;
            line-height: 1.5em;
            & > a[data-missing], & > a[href^="https"][href$=".rs"][title*="Rust"] {
                color: #ff9900;
            }
        }
        .card[data-tags~="Bar"][data-lang|="en"] { padding: 10px; }
        @media print { #has_owner { display: none; } }
        @media (max-width: calc(1300px - 10px)) { #plain_card { padding: 6px; } }
    "#;

    let env_1280 = MediaEnv::new(1280, 720);
    let env_1400 = MediaEnv::new(1400, 720);
    let s1280 = compute_box_styles(&doc, css, &env_1280);
    let s1400 = compute_box_styles(&doc, css, &env_1400);

    let w_id = doc.get_element_by_id("where_target").expect("where_target");
    let i_id = doc.get_element_by_id("is_target").expect("is_target");
    let h_id = doc.get_element_by_id("has_owner").expect("has_owner");
    let l_id = doc.get_element_by_id("nested_link").expect("nested_link");
    let p_id = doc.get_element_by_id("plain_card").expect("plain_card");
    let lc_id = doc.get_element_by_id("layer_card").expect("layer_card");

    // :where() has 0 specificity -> div wins; :is(#id) has (1,0,0) -> :is() wins
    assert_eq!(s1280[w_id].color, ColorRgba { r: 0x00, g: 0x99, b: 0x00, a: 255 });
    assert_eq!(s1280[i_id].color, ColorRgba { r: 0x00, g: 0x00, b: 0xcc, a: 255 });
    assert_ne!(s1280[w_id].color, s1280[i_id].color);

    // Unlayered div beats @layer theme on #plain_card; @layer theme beats base on #layer_card
    assert_eq!(s1280[h_id].display, DisplayV2::Block);
    assert_eq!(s1280[h_id].background, ColorRgba { r: 0x10, g: 0x20, b: 0x30, a: 255 });
    assert_eq!(s1280[h_id].padding, [10, 10, 10, 10]);
    assert_eq!(s1280[h_id].font_size, 30);
    assert_eq!(s1280[h_id].line_height, 45);
    assert_eq!(s1280[l_id].color, ColorRgba { r: 0xff, g: 0x99, b: 0x00, a: 255 });
    assert_eq!(s1280[p_id].color, ColorRgba { r: 0x00, g: 0x99, b: 0x00, a: 255 });
    assert_eq!(s1280[lc_id].color, ColorRgba { r: 0x00, g: 0x77, b: 0xaa, a: 255 });
    assert_ne!(s1280[p_id].color, s1280[lc_id].color);
    assert_ne!(s1280[p_id].background, s1280[h_id].background);

    // @media (max-width: calc(1300px - 10px)) counterfactual at 1280 vs 1400
    assert_eq!(s1280[p_id].padding, [6, 6, 6, 6]);
    assert_eq!(s1400[p_id].padding, [0, 0, 0, 0]);
    assert_ne!(s1280[p_id].padding, s1400[p_id].padding);
}

#[test]
fn replaced_img_and_svg_viewbox_intrinsic_sizing() {
    let html = r##"<!doctype html><html><body>
      <img id="img_bare" src="a.png" />
      <img id="img_wh" src="b.png" width="64" height="48" />
      <svg id="svg_vb" viewBox="0 0 48 24"><rect x="0" y="0" width="48" height="24" fill="#112233"/></svg>
      <svg id="svg_w_only" viewBox="0 0 100 50" width="200"><rect x="0" y="0" width="100" height="50" fill="#112233"/></svg>
      <svg id="svg_h_only" viewBox="0 0 100 50" height="80"><rect x="0" y="0" width="100" height="50" fill="#112233"/></svg>
      <svg id="svg_em" width="2em" height="3em" style="font-size: 16px"><rect x="0" y="0" width="10" height="10" fill="#112233"/></svg>
      <svg id="svg_empty"></svg>
    </body></html>"##;
    let doc = parse_html5(html);
    let env = MediaEnv::new(1280, 720);
    let scene = layout_document_v2(&doc, "", &env);

    let b_bare = scene.bounds_of(doc.get_element_by_id("img_bare").expect("img_bare")).expect("bare");
    let b_wh = scene.bounds_of(doc.get_element_by_id("img_wh").expect("img_wh")).expect("wh");
    let b_vb = scene.bounds_of(doc.get_element_by_id("svg_vb").expect("svg_vb")).expect("vb");
    let b_w = scene.bounds_of(doc.get_element_by_id("svg_w_only").expect("svg_w_only")).expect("w_only");
    let b_h = scene.bounds_of(doc.get_element_by_id("svg_h_only").expect("svg_h_only")).expect("h_only");
    let b_em = scene.bounds_of(doc.get_element_by_id("svg_em").expect("svg_em")).expect("svg_em");
    let b_empty = scene.bounds_of(doc.get_element_by_id("svg_empty").expect("svg_empty"));

    assert_eq!((b_bare.2, b_bare.3), (300, 150));
    assert_ne!((b_bare.2, b_bare.3), (1280, 720));
    assert_eq!((b_wh.2, b_wh.3), (64, 48));
    assert_eq!((b_vb.2, b_vb.3), (48, 24));
    assert_eq!((b_w.2, b_w.3), (200, 100));
    assert_eq!((b_h.2, b_h.3), (160, 80));
    assert_eq!((b_em.2, b_em.3), (32, 48));
    assert_eq!(b_empty.map(|b| (b.2, b.3)).unwrap_or((0, 0)), (0, 0));
}

#[test]
fn html5_module_script_collection_vs_sanitized_and_data_blocks() {
    let html = r#"<!doctype html><html><head>
      <script type="module" src="/assets/app.js"></script>
      <script type=" MODULE " async src="/assets/fast.js"></script>
      <script type="module">export const ready = true;</script>
      <script nomodule nonce="n-1" src="/legacy.js"></script>
      <script type="application/json">{"user":"alice"}</script>
      <script type="importmap">{"imports":{"a":"/a.js"}}</script>
    </head><body></body></html>"#;

    let doc_html5 = parse_html5(html);
    assert_eq!(doc_html5.script_tags.len(), 4);
    assert_eq!(
        doc_html5.script_tags[0],
        ScriptTag::External("/assets/app.js".to_string())
    );
    assert_eq!(
        doc_html5.script_tags[1],
        ScriptTag::External("/assets/fast.js".to_string())
    );
    assert!(matches!(doc_html5.script_tags[2], ScriptTag::Inline(_)));
    assert_eq!(
        doc_html5.script_tags[3],
        ScriptTag::External("/legacy.js".to_string())
    );
    assert_eq!(
        doc_html5.script_exec_modes,
        vec![
            ScriptExecMode::Defer,
            ScriptExecMode::Async,
            ScriptExecMode::Defer,
            ScriptExecMode::Classic,
        ]
    );
    assert_eq!(doc_html5.scripts, vec!["export const ready = true;".to_string()]);

    let doc_san = parse_html_sanitized(html);
    assert!(doc_san.scripts.is_empty());
    assert!(doc_san.script_tags.is_empty());
    assert_ne!(doc_html5.script_tags, doc_san.script_tags);
}

#[test]
fn mega_css_3mib_parse_index_under_150ms_and_rule_index_parity() {
    let mut css = String::with_capacity(3_400_000);
    for i in 0..25_000usize {
        use std::fmt::Write;
        let _ = writeln!(
            css,
            ".c_{i} > span.item_{i}[data-k^=\"v\"] {{ color: #{:02x}{:02x}{:02x}; background-color: #{:02x}{:02x}{:02x}; padding: {}px; margin: {}px; font-size: {}px; }}",
            (i * 31) & 0xff,
            (i * 17) & 0xff,
            (i * 13) & 0xff,
            (i * 7) & 0xff,
            (i * 11) & 0xff,
            (i * 19) & 0xff,
            (i % 12).saturating_add(1),
            (i % 8).saturating_add(1),
            (i % 10).saturating_add(12)
        );
    }
    css.push_str("#hero .title { color: #abcdef; font-size: 24px; }\n");
    css.push_str(":where(#hero, .c_42) { background-color: #102030; }\n");
    assert!(css.len() >= 3 * 1024 * 1024, "len={}", css.len());

    let env = MediaEnv::new(1280, 720);
    let t0 = Instant::now();
    let rules = parse_stylesheet_v2(&css, &env);
    let index = RuleIndex::build(&rules);
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert!(rules.len() >= 22_000, "rules={}", rules.len());
    assert!(elapsed_ms < 150.0, "parse+index took {elapsed_ms:.2} ms (>= 150 ms)");

    let html = r#"<!doctype html><html><body>
      <div id="hero" class="c_42">
        <span class="item_42" data-k="val">Matched</span>
        <span class="title">Title</span>
      </div>
      <div class="c_999"><span class="item_999" data-k="val">Tail</span></div>
    </body></html>"#;
    let mut doc = parse_html5(html);
    doc.set_doc_adopted_stylesheets(vec![".title { color: #654321; }".to_string()]);
    let indexed = compute_box_styles_with_rules(&doc, &rules, Some(&index), &env);
    let linear = compute_box_styles_with_rules(&doc, &rules, None, &env);
    assert_eq!(indexed, linear);

    let hero = doc.get_element_by_id("hero").expect("hero");
    assert_eq!(indexed[hero].background, ColorRgba { r: 0x10, g: 0x20, b: 0x30, a: 255 });
}
