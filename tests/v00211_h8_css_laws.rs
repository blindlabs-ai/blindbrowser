#![forbid(unsafe_code)]

use blindbrowser::css::{css_supports_condition, css_supports_declaration};
use blindbrowser::css_cascade::{compute_style_v2, MediaEnv, StyleV2};
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{ColorRgba, PaintCmd};
use blindbrowser::css_selectors::selector_matches_v2;
use blindbrowser::css_values::parse_stylesheet_v2;
use blindbrowser::dom::dom_shadow::CustomElementDef;
use blindbrowser::html5_tree::parse_html5;

fn next_range_u32(state: &mut u64, lo: u32, hi: u32) -> u32 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    lo + ((z ^ (z >> 31)) % u64::from(hi - lo + 1)) as u32
}

fn first_text_and_bg(html: &str, css: &str) -> (Option<ColorRgba>, Option<ColorRgba>) {
    let doc = parse_html5(html);
    let env = MediaEnv::new(1280, 720);
    let scene = layout_document_v2(&doc, css, &env);
    let mut fg = None;
    let mut bg = None;
    for cmd in &scene.paint_cmds {
        match cmd {
            PaintCmd::TextRun { color, .. } if fg.is_none() => fg = Some(*color),
            PaintCmd::FillRect { rect, color, .. }
                if !(rect.w >= 1275 && rect.h >= 700) && bg.is_none() =>
            {
                bg = Some(*color);
            }
            _ => {}
        }
    }
    (fg, bg)
}

#[test]
fn law_h8_oklch_oklab_srgb_exact_and_counterfactual() {
    let mut seed = 0x2118_0001u64;
    let css_base = r#"
        .box { background-color: oklch(100% 0 0); color: oklch(21% .006 285.885); }
        .mix { background-color: oklab(0% none none / .5); color: oklab(62.7955% 0.22486 0.12585); }
    "#;
    let (fg, bg) = first_text_and_bg(
        r#"<!doctype html><html><body><div class="box">hi</div></body></html>"#,
        css_base,
    );
    assert_eq!(bg, Some(ColorRgba { r: 255, g: 255, b: 255, a: 255 }));
    let fg_c = fg.expect("oklch text color");
    assert!(fg_c.r < 35 && fg_c.g < 35 && fg_c.b < 45, "dark text expected: {fg_c:?}");

    let (fg_red, bg_half) = first_text_and_bg(
        r#"<!doctype html><html><body><div class="mix">red</div></body></html>"#,
        css_base,
    );
    assert_eq!(bg_half, Some(ColorRgba { r: 0, g: 0, b: 0, a: 128 }));
    let red = fg_red.expect("oklab red");
    assert!(red.r >= 250 && red.g <= 5 && red.b <= 5, "sRGB red expected: {red:?}");

    for _ in 0..8 {
        let l1 = next_range_u32(&mut seed, 20, 45);
        let l2 = next_range_u32(&mut seed, 60, 90);
        let h1 = next_range_u32(&mut seed, 10, 140);
        let h2 = next_range_u32(&mut seed, 200, 320);
        let (c1, _) = first_text_and_bg(
            r#"<!doctype html><html><body><p>a</p></body></html>"#,
            &format!("p {{ color: oklch({l1}% 0.18 {h1}); }}"),
        );
        let (c2, _) = first_text_and_bg(
            r#"<!doctype html><html><body><p>a</p></body></html>"#,
            &format!("p {{ color: oklch({l2}% 0.18 {h2}deg); }}"),
        );
        assert_ne!(c1, c2);
    }
}

#[test]
fn law_h8_hsl_hsla_hwb_exact_and_counterfactual() {
    let mut seed = 0x2118_0002u64;
    let css = r#"
        :root { --txt: hsl(215, 15%, 12%); --bg: hsla(210 100% 96% / 0.5); }
        p { color: var(--txt); background-color: var(--bg); }
        span { color: hwb(0 0% 0%); }
    "#;
    let (fg, bg) = first_text_and_bg(
        r#"<!doctype html><html><body><p>mui</p></body></html>"#,
        css,
    );
    assert_eq!(fg, Some(ColorRgba { r: 26, g: 30, b: 35, a: 255 }));
    assert_eq!(bg, Some(ColorRgba { r: 235, g: 245, b: 255, a: 128 }));

    let (fg_hwb, _) = first_text_and_bg(
        r#"<!doctype html><html><body><span>hwb</span></body></html>"#,
        css,
    );
    assert_eq!(fg_hwb, Some(ColorRgba { r: 255, g: 0, b: 0, a: 255 }));

    for _ in 0..8 {
        let h1 = next_range_u32(&mut seed, 0, 160);
        let h2 = h1 + next_range_u32(&mut seed, 40, 180);
        let s = next_range_u32(&mut seed, 40, 95);
        let l = next_range_u32(&mut seed, 30, 70);
        let (c1, _) = first_text_and_bg(
            r#"<!doctype html><html><body><p>x</p></body></html>"#,
            &format!("p {{ color: hsl({h1}, {s}%, {l}%); }}"),
        );
        let (c2, _) = first_text_and_bg(
            r#"<!doctype html><html><body><p>x</p></body></html>"#,
            &format!("p {{ color: hsl({h2} {s}% {l}% / 1); }}"),
        );
        assert_ne!(c1, c2);
    }
}

#[test]
fn law_h8_color_mix_supports_4hex_and_currentcolor() {
    assert!(css_supports_condition("(color: color-mix(in lab, red, red))"));
    assert!(css_supports_declaration("color", "oklch(60% .15 240)"));
    assert!(css_supports_declaration("color", "hsl(215, 15%, 12%)"));

    let mut seed = 0x2118_0003u64;
    let css = r#"
        .card {
            color: #102030;
            background-color: color-mix(in srgb, currentColor 50%, #0000);
        }
        .zero { background-color: #0000; color: color-mix(in oklab, #ff0000 50%, #0000ff); }
    "#;
    let (fg, bg) = first_text_and_bg(
        r#"<!doctype html><html><body><div class="card">cc</div></body></html>"#,
        css,
    );
    assert_eq!(fg, Some(ColorRgba { r: 16, g: 32, b: 48, a: 255 }));
    assert_eq!(bg, Some(ColorRgba { r: 16, g: 32, b: 48, a: 128 }));

    let (fg_mix, bg_zero) = first_text_and_bg(
        r#"<!doctype html><html><body><div class="zero">m</div></body></html>"#,
        css,
    );
    assert_eq!(bg_zero, None);
    let mix_c = fg_mix.expect("color-mix oklab");
    assert_ne!(mix_c, ColorRgba::BLACK);

    for _ in 0..8 {
        let p1 = next_range_u32(&mut seed, 10, 40);
        let p2 = next_range_u32(&mut seed, 60, 90);
        let (_, b1) = first_text_and_bg(
            r#"<!doctype html><html><body><div id="d">x</div></body></html>"#,
            &format!("#d {{ background-color: color-mix(in srgb, #ff0000 {p1}%, #0000ff); }}"),
        );
        let (_, b2) = first_text_and_bg(
            r#"<!doctype html><html><body><div id="d">x</div></body></html>"#,
            &format!("#d {{ background-color: color-mix(in srgb, #ff0000 {p2}%, #0000ff); }}"),
        );
        assert_ne!(b1, b2);
    }
}

#[test]
fn law_h8_at_property_initial_value_and_layer_precedence() {
    let css = r#"
        @layer theme, components;
        @property --tw-alpha { syntax: "<number>"; inherits: false; initial-value: 1; }
        @property --brand { syntax: "<color>"; inherits: true; initial-value: #112233; }
        @layer theme {
            .over { --brand: #445566; }
        }
        .base { color: var(--brand); background-color: rgb(255 0 0 / var(--tw-alpha)); }
        .over { color: var(--brand); }
    "#;
    let (fg_base, bg_base) = first_text_and_bg(
        r#"<!doctype html><html><body><div class="base">a</div></body></html>"#,
        css,
    );
    assert_eq!(fg_base, Some(ColorRgba { r: 17, g: 34, b: 51, a: 255 }));
    assert_eq!(bg_base, Some(ColorRgba { r: 255, g: 0, b: 0, a: 255 }));

    let (fg_over, _) = first_text_and_bg(
        r#"<!doctype html><html><body><div class="over">b</div></body></html>"#,
        css,
    );
    assert_eq!(fg_over, Some(ColorRgba { r: 68, g: 85, b: 102, a: 255 }));
}

#[test]
fn law_h8_flex_col_ar_and_empty_grid_ar_counterfactual() {
    let mut seed = 0x2118_0004u64;
    let env = MediaEnv::new(800, 600);
    for _ in 0..8 {
        let w1 = next_range_u32(&mut seed, 120, 260);
        let w2 = w1 + next_range_u32(&mut seed, 60, 140);
        let mk_flex = |w: u32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="display:flex;flex-direction:column;width:{w}px;">
                    <div id="fc" style="aspect-ratio:1/1;"></div>
                  </div>
                </body></html>"#
            )
        };
        let d1 = parse_html5(&mk_flex(w1));
        let d2 = parse_html5(&mk_flex(w2));
        let b1 = layout_document_v2(&d1, "", &env)
            .signed_bounds_of(d1.get_element_by_id("fc").unwrap())
            .unwrap();
        let b2 = layout_document_v2(&d2, "", &env)
            .signed_bounds_of(d2.get_element_by_id("fc").unwrap())
            .unwrap();
        assert_eq!(b1.3.round() as u32, w1);
        assert_eq!(b2.3.round() as u32, w2);
        assert_ne!(b1.3.round() as u32, b2.3.round() as u32);

        let gw = next_range_u32(&mut seed, 160, 320);
        let dg = parse_html5(&format!(
            r#"<!doctype html><html><body style="margin:0;">
              <div style="width:{gw}px;">
                <div id="g" style="display:grid;aspect-ratio:2/1;"></div>
              </div>
            </body></html>"#
        ));
        let bg = layout_document_v2(&dg, "", &env)
            .signed_bounds_of(dg.get_element_by_id("g").unwrap())
            .unwrap();
        assert_eq!(bg.2.round() as u32, gw);
        assert_eq!(bg.3.round() as u32, (f64::from(gw) / 2.0).round() as u32);
    }
}

#[test]
fn law_h8_currentcolor_declaration_order_invariance() {
    let mut seed = 0x2118_0005u64;
    let env = MediaEnv::new(800, 600);
    for _ in 0..8 {
        let l1 = next_range_u32(&mut seed, 25, 45);
        let l2 = next_range_u32(&mut seed, 60, 85);
        let h1 = next_range_u32(&mut seed, 10, 140);
        let h2 = next_range_u32(&mut seed, 200, 320);
        let mk = |l: u32, h: u32, bg_first: bool| {
            let decls = if bg_first {
                "background-color: currentColor; border: 2px solid currentColor; \
                 color: color-mix(in oklch, var(--a), transparent 40%);"
            } else {
                "color: color-mix(in oklch, var(--a), transparent 40%); \
                 background-color: currentColor; border: 2px solid currentColor;"
            };
            format!(
                "@property --a {{ syntax: \"<color>\"; inherits: false; \
                 initial-value: oklch({l}% 0.2 {h}); }} \
                 .box {{ {decls} }}"
            )
        };
        let html = r#"<!doctype html><html><body><div class="box">cc</div></body></html>"#;
        let doc1 = parse_html5(html);
        let doc2 = parse_html5(html);
        let s1 = layout_document_v2(&doc1, &mk(l1, h1, true), &env);
        let s2 = layout_document_v2(&doc2, &mk(l1, h1, false), &env);
        let (fg1, bg1) = first_text_and_bg(html, &mk(l1, h1, true));
        let (fg2, bg2) = first_text_and_bg(html, &mk(l1, h1, false));
        assert_eq!(fg1, fg2);
        assert_eq!(bg1, bg2);
        assert_eq!(s1.paint_cmds, s2.paint_cmds);

        let (fg_other, bg_other) = first_text_and_bg(html, &mk(l2, h2, true));
        assert_ne!(fg1, fg_other);
        assert_ne!(bg1, bg_other);
    }
}

#[test]
fn law_h8_color_mix_powerless_hue_carry_forward_counterfactual() {
    let mut seed = 0x2118_0006u64;
    let html = r#"<!doctype html><html><body><div id="m">mix</div></body></html>"#;
    for _ in 0..8 {
        let h1 = next_range_u32(&mut seed, 170, 260);
        let h2 = next_range_u32(&mut seed, 20, 90);
        let g = next_range_u32(&mut seed, 30, 80);
        let mk = |h: u32, gray_l: u32| {
            format!(
                "#m {{ background-color: color-mix(in hsl, hsl({h} 90% 50%), hsl(0 0% {gray_l}%)); }}"
            )
        };
        let (_, b1) = first_text_and_bg(html, &mk(h1, g));
        let (_, b2) = first_text_and_bg(html, &mk(h2, g));
        let (_, b_direct) = first_text_and_bg(
            html,
            &format!("#m {{ background-color: hsl({h1} 45% {}%); }}", (50 + g) / 2),
        );
        let c1 = b1.expect("mixed hsl 1");
        let c2 = b2.expect("mixed hsl 2");
        let cd = b_direct.expect("direct hsl carry-forward");
        assert_ne!(c1, c2, "powerless grayscale hue must carry forward distinct chromatic hues");
        assert!(
            (i32::from(c1.r) - i32::from(cd.r)).abs() <= 2
                && (i32::from(c1.g) - i32::from(cd.g)).abs() <= 2
                && (i32::from(c1.b) - i32::from(cd.b)).abs() <= 2,
            "hsl({h1} 90% 50%) mixed 50% with gray({g}%) must carry hue {h1}: got {c1:?}, expected ~{cd:?}"
        );
    }
}

#[test]
fn law_h9_defined_pseudo_and_fouc_counterfactual() {
    let mut seed = 0x2119_0007u64;
    let env = MediaEnv::new(1280, 720);
    let fouc_css = ":not(:defined), :not(:defined) * { opacity: 0; } :defined { opacity: 1; }";
    let rules = parse_stylesheet_v2(fouc_css, &env);
    let root_st = StyleV2::default();
    let collect_text = |doc: &blindbrowser::Document| -> Vec<String> {
        layout_document_v2(doc, fouc_css, &env)
            .paint_cmds
            .into_iter()
            .filter_map(|cmd| match cmd {
                PaintCmd::TextRun { text, .. } => Some(text),
                _ => None,
            })
            .collect()
    };

    for _ in 0..8 {
        let s1 = next_range_u32(&mut seed, 100, 499);
        let s2 = s1 + next_range_u32(&mut seed, 1, 400);
        assert_ne!(s1, s2);
        let t1 = format!("x-a{s1}");
        let t2 = format!("x-b{s2}");
        let html = format!(
            "<!doctype html><html><body>\
             <div id=\"vis\">Vis-{s1}</div>\
             <font-face id=\"svgff\">FF-{s1}</font-face>\
             <button id=\"cbi\" is=\"my-btn-{s1}\">Cbi-{s1}</button>\
             <{t1} id=\"ce1\"><span>One-{s1}</span></{t1}>\
             <{t2} id=\"ce2\"><span>Two-{s2}</span></{t2}>\
             </body></html>"
        );
        let mut doc = parse_html5(&html);
        let vis_id = doc.query_selector("#vis").expect("#vis");
        let ff_id = doc.query_selector("#svgff").expect("#svgff");
        let cbi_id = doc.query_selector("#cbi").expect("#cbi");
        let ce1_id = doc.query_selector("#ce1").expect("#ce1");
        let ce2_id = doc.query_selector("#ce2").expect("#ce2");

        assert!(selector_matches_v2(&doc, vis_id, ":defined", &env));
        assert!(selector_matches_v2(&doc, ff_id, ":defined", &env));
        assert!(!selector_matches_v2(&doc, cbi_id, ":defined", &env));
        assert!(!selector_matches_v2(&doc, ce1_id, ":defined", &env));
        assert!(!selector_matches_v2(&doc, ce2_id, ":defined", &env));

        let st_vis = compute_style_v2(&doc, vis_id, &root_st, &rules, 1280, 720, &env);
        let st_ce1 = compute_style_v2(&doc, ce1_id, &root_st, &rules, 1280, 720, &env);
        assert_eq!(st_vis.opacity, 1.0);
        assert_eq!(st_ce1.opacity, 0.0);
        assert_ne!(st_vis.opacity, st_ce1.opacity);

        let before = collect_text(&doc);
        assert!(before.iter().any(|t| t.contains(&format!("Vis-{s1}"))), "built-in div must stay visible: {before:?}");
        assert!(!before.iter().any(|t| t.contains(&format!("One-{s1}"))), "unregistered {t1} must hide: {before:?}");
        assert!(!before.iter().any(|t| t.contains(&format!("Two-{s2}"))), "unregistered {t2} must hide: {before:?}");

        doc.define_custom_element(CustomElementDef {
            name: t1.clone(),
            ctor_tag: t1.clone(),
            observed_attrs: Vec::new(),
            shadow_template_html: None,
            shadow_mode: None,
        })
        .expect("define t1");
        assert!(selector_matches_v2(&doc, ce1_id, ":defined", &env));
        assert!(!selector_matches_v2(&doc, ce2_id, ":defined", &env));
        let st_ce1_after = compute_style_v2(&doc, ce1_id, &root_st, &rules, 1280, 720, &env);
        let st_ce2_after = compute_style_v2(&doc, ce2_id, &root_st, &rules, 1280, 720, &env);
        assert_eq!(st_ce1_after.opacity, 1.0);
        assert_eq!(st_ce2_after.opacity, 0.0);

        let after = collect_text(&doc);
        assert!(after.iter().any(|t| t.contains(&format!("One-{s1}"))), "defined {t1} must become visible: {after:?}");
        assert!(!after.iter().any(|t| t.contains(&format!("Two-{s2}"))), "still-unregistered {t2} must stay hidden: {after:?}");
    }
}
