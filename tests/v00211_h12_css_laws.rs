#![forbid(unsafe_code)]

use blindbrowser::css::css_supports_declaration;
use blindbrowser::css_cascade::{DisplayV2, MediaEnv};
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::PaintCmd;
use blindbrowser::css_measure::compute_box_styles;
use blindbrowser::html5_tree::parse_html5;

fn next_range_u32(state: &mut u64, lo: u32, hi: u32) -> u32 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    lo + ((z ^ (z >> 31)) % u64::from(hi - lo + 1)) as u32
}

fn count_draw_images(html: &str, css: &str) -> usize {
    let doc = parse_html5(html);
    let env = MediaEnv::new(1280, 720);
    let scene = layout_document_v2(&doc, css, &env);
    scene
        .paint_cmds
        .iter()
        .filter(|c| matches!(c, PaintCmd::DrawImage { .. }))
        .count()
}

fn img_style_display(html: &str, css: &str, elem_id: &str) -> DisplayV2 {
    let doc = parse_html5(html);
    let env = MediaEnv::new(1280, 720);
    let styles = compute_box_styles(&doc, css, &env);
    let target = doc.get_element_by_id(elem_id).expect("target element");
    styles[target].display
}

#[test]
fn law_h12_display_initial_unset_revert_cascade_and_counterfactual() {
    for kw in ["initial", "unset", "revert"] {
        assert!(css_supports_declaration("display", kw), "CSS.supports display:{kw}");
    }

    let css_themed = r#"
        .themed { display: none; }
        html:not([data-theme]) .themed--light { display: initial; }
        html[data-theme="dark"] .themed--dark { display: initial; }
    "#;
    let html_light = r#"<!doctype html><html><body>
        <img id="logo_l" class="themed themed--light" src="light.png" width="120" height="40"/>
        <img id="logo_d" class="themed themed--dark" src="dark.png" width="120" height="40"/>
    </body></html>"#;
    let html_dark = r#"<!doctype html><html data-theme="dark"><body>
        <img id="logo_l" class="themed themed--light" src="light.png" width="120" height="40"/>
        <img id="logo_d" class="themed themed--dark" src="dark.png" width="120" height="40"/>
    </body></html>"#;

    assert_eq!(img_style_display(html_light, css_themed, "logo_l"), DisplayV2::Inline);
    assert_eq!(img_style_display(html_light, css_themed, "logo_d"), DisplayV2::None);
    assert_eq!(img_style_display(html_dark, css_themed, "logo_l"), DisplayV2::None);
    assert_eq!(img_style_display(html_dark, css_themed, "logo_d"), DisplayV2::Inline);

    assert_eq!(count_draw_images(html_light, css_themed), 1);
    assert_eq!(count_draw_images(html_light, ".themed { display: none; }"), 0);

    let mut seed = 0x2111_2001u64;
    for kw in ["initial", "unset", "revert"] {
        let w = next_range_u32(&mut seed, 40, 240);
        let h = next_range_u32(&mut seed, 24, 120);
        let html = format!(
            "<!doctype html><html><body><img id=\"im\" class=\"h\" src=\"a.png\" width=\"{w}\" height=\"{h}\"/></body></html>"
        );
        let css_off = ".h { display: none; }";
        let css_on = format!(".h {{ display: none; }} img.h {{ display: {kw}; }}");
        assert_eq!(img_style_display(&html, css_on.as_str(), "im"), DisplayV2::Inline);
        assert_eq!(count_draw_images(&html, css_off), 0);
        assert!(count_draw_images(&html, &css_on) > 0, "{kw} must render <img>");
    }
}

#[test]
fn law_h12_replaced_img_aspect_ratio_scaling_and_counterfactuals() {
    let env = MediaEnv::new(1280, 720);
    let html_exact = r#"<!doctype html><html><body style="margin:0;">
        <img id="nav_logo" src="logo.png" width="7129" height="1995" style="height: 48px; width: auto;"/>
        <img id="sym_logo" src="logo.png" width="7129" height="1995" style="width: 200px; height: auto;"/>
        <img id="max_logo" src="logo.png" width="7129" height="1995" style="max-width: 356px;"/>
        <img id="min_logo" src="logo.png" width="7129" height="1995" style="height: 48px; width: auto; min-width: 240px;"/>
        <img id="clamped_logo" src="logo.png" width="7129" height="1995" style="height: 48px; width: auto; max-width: 120px;"/>
    </body></html>"#;
    let doc = parse_html5(html_exact);
    let scene = layout_document_v2(&doc, "", &env);

    let b_nav = scene.bounds_of(doc.get_element_by_id("nav_logo").unwrap()).unwrap();
    assert!((171..=172).contains(&b_nav.2), "expected ~171.5px, got {}", b_nav.2);
    assert_eq!(b_nav.3, 48);

    let b_sym = scene.bounds_of(doc.get_element_by_id("sym_logo").unwrap()).unwrap();
    assert_eq!(b_sym.2, 200);
    assert!((55..=56).contains(&b_sym.3), "expected ~55.97px, got {}", b_sym.3);

    let b_max = scene.bounds_of(doc.get_element_by_id("max_logo").unwrap()).unwrap();
    assert_eq!(b_max.2, 356);
    assert!((99..=100).contains(&b_max.3), "expected ~99.6px, got {}", b_max.3);

    let b_min = scene.bounds_of(doc.get_element_by_id("min_logo").unwrap()).unwrap();
    assert_eq!((b_min.2, b_min.3), (240, 48));

    let b_clamp = scene.bounds_of(doc.get_element_by_id("clamped_logo").unwrap()).unwrap();
    assert_eq!((b_clamp.2, b_clamp.3), (120, 48));

    let mut seed = 0x2111_2002u64;
    for _ in 0..10 {
        let aw = next_range_u32(&mut seed, 400, 4000);
        let ah = next_range_u32(&mut seed, 200, 2000);
        let h1 = next_range_u32(&mut seed, 24, 96);
        let h2 = h1 + next_range_u32(&mut seed, 30, 120);
        let mk_h = |h: u32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                    <img id="im" src="x.png" width="{aw}" height="{ah}" style="height:{h}px;width:auto;"/>
                </body></html>"#
            )
        };
        let d1 = parse_html5(&mk_h(h1));
        let d2 = parse_html5(&mk_h(h2));
        let r1 = layout_document_v2(&d1, "", &env).bounds_of(d1.get_element_by_id("im").unwrap()).unwrap();
        let r2 = layout_document_v2(&d2, "", &env).bounds_of(d2.get_element_by_id("im").unwrap()).unwrap();
        let exp_w1 = (f64::from(h1) * f64::from(aw) / f64::from(ah)).round() as u32;
        let exp_w2 = (f64::from(h2) * f64::from(aw) / f64::from(ah)).round() as u32;
        assert!(r1.2.abs_diff(exp_w1) <= 1, "r1.w={} exp={exp_w1}", r1.2);
        assert!(r2.2.abs_diff(exp_w2) <= 1, "r2.w={} exp={exp_w2}", r2.2);
        assert_ne!(r1.2, r2.2);

        let w1 = next_range_u32(&mut seed, 80, 240);
        let w2 = w1 + next_range_u32(&mut seed, 60, 180);
        let mk_w = |w: u32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                    <img id="im" src="x.png" width="{aw}" height="{ah}" style="width:{w}px;height:auto;"/>
                </body></html>"#
            )
        };
        let dw1 = parse_html5(&mk_w(w1));
        let dw2 = parse_html5(&mk_w(w2));
        let rw1 = layout_document_v2(&dw1, "", &env).bounds_of(dw1.get_element_by_id("im").unwrap()).unwrap();
        let rw2 = layout_document_v2(&dw2, "", &env).bounds_of(dw2.get_element_by_id("im").unwrap()).unwrap();
        let exp_h1 = (f64::from(w1) * f64::from(ah) / f64::from(aw)).round() as u32;
        let exp_h2 = (f64::from(w2) * f64::from(ah) / f64::from(aw)).round() as u32;
        assert!(rw1.3.abs_diff(exp_h1) <= 1, "rw1.h={} exp={exp_h1}", rw1.3);
        assert!(rw2.3.abs_diff(exp_h2) <= 1, "rw2.h={} exp={exp_h2}", rw2.3);
        assert_ne!(rw1.3, rw2.3);
    }
}

#[test]
fn law_h12_replaced_svg_canvas_video_and_degenerate_attr_safety() {
    let env = MediaEnv::new(1280, 720);
    let html = r##"<!doctype html><html><body style="margin:0;">
        <svg id="sv" viewBox="0 0 200 100" style="height: 40px; width: auto;"><rect x="0" y="0" width="200" height="100" fill="#112233"/></svg>
        <canvas id="cv" width="400" height="200" style="width: 100px; height: auto;"></canvas>
        <video id="vd" width="640" height="360" style="width: 320px; height: auto;"></video>
        <img id="z_w" src="z.png" width="0" height="100" style="height: 50px; width: auto;"/>
        <img id="z_h" src="z.png" width="100" height="0" style="width: 50px; height: auto;"/>
        <img id="neg" src="z.png" width="-10" height="NaN" style="height: 40px; width: auto;"/>
    </body></html>"##;
    let doc = parse_html5(html);
    let scene = layout_document_v2(&doc, "", &env);

    let b_sv = scene.bounds_of(doc.get_element_by_id("sv").unwrap()).unwrap();
    assert_eq!((b_sv.2, b_sv.3), (80, 40));

    let b_cv = scene.bounds_of(doc.get_element_by_id("cv").unwrap()).unwrap();
    assert_eq!((b_cv.2, b_cv.3), (100, 50));

    let b_vd = scene.bounds_of(doc.get_element_by_id("vd").unwrap()).unwrap();
    assert_eq!((b_vd.2, b_vd.3), (320, 180));

    let b_zw = scene.bounds_of(doc.get_element_by_id("z_w").unwrap()).unwrap();
    let b_zh = scene.bounds_of(doc.get_element_by_id("z_h").unwrap()).unwrap();
    let b_neg = scene.bounds_of(doc.get_element_by_id("neg").unwrap()).unwrap();
    assert_eq!(b_zw.3, 50);
    assert_eq!(b_zh.2, 50);
    assert_eq!(b_neg.3, 40);
    assert!(b_neg.2 <= 300);
}
