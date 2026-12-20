//! Counterfactual CSS property laws for v0.0.2.11 H16-L6:
//! 1. CSS Sizing 3 `max-height` (including replaced `<img>` aspect-ratio preservation)
//! 2. CSS Cascade 4 `display: inherit` (including `inline-flex`)
//! 3. CSS Logical Properties `inset-block*` / `inset-inline*`
//! 4. `z-index: calc(...)` integer evaluation and unit-length rejection
//! 5. Transparent-fade `radial-gradient` / `linear-gradient` non-solidification guard

#![forbid(unsafe_code)]

use blindbrowser::css::css_supports_declaration;
use blindbrowser::css_cascade::{BgImageV2, DisplayV2, MediaEnv};
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{ColorRgba, PaintCmd};
use blindbrowser::css_measure::compute_box_styles;
use blindbrowser::html5_tree::parse_html5;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn rand_range_u32(state: &mut u64, lo: u32, hi: u32) -> u32 {
    lo + (splitmix64(state) % u64::from(hi - lo + 1)) as u32
}

#[test]
fn law_h16_max_height_constrains_replaced_img_and_aspect_ratio() {
    let mut rng = 0x16A0_0001u64;
    let env = MediaEnv::new(1280, 720);

    for _ in 0..16 {
        let cap_h = rand_range_u32(&mut rng, 18, 48);
        let sq_nat = rand_range_u32(&mut rng, 100, 180);

        let html = format!(
            r#"<!doctype html><html><body style="margin:0;">
                <img id="bare_cap" src="logo.png" style="max-height:{cap_h}px;">
                <img id="bare_free" src="logo.png">
                <img id="sq_cap" src="sq.png" width="{sq_nat}" height="{sq_nat}" style="max-height:{cap_h}px;">
                <img id="sq_free" src="sq.png" width="{sq_nat}" height="{sq_nat}">
                <div id="pct_wrap" style="height:200px;">
                    <div id="pct_box" style="height:180px;max-height:25%;"></div>
                </div>
                <div id="reset_box" style="max-height:30px;max-height:none;"></div>
                <div id="init_box" style="max-height:30px;max-height:initial;"></div>
                <div id="unset_box" style="max-height:30px;max-height:unset;"></div>
            </body></html>"#
        );

        let doc = parse_html5(&html);
        let styles = compute_box_styles(&doc, "", &env);
        let scene = layout_document_v2(&doc, "", &env);

        let bare_cap = doc.get_element_by_id("bare_cap").expect("bare_cap");
        let bare_free = doc.get_element_by_id("bare_free").expect("bare_free");
        let (_, _, _, bc_h) = scene.bounds_of(bare_cap).expect("bare_cap bounds");
        let (_, _, _, bf_h) = scene.bounds_of(bare_free).expect("bare_free bounds");
        assert!(bc_h <= cap_h, "bare img height {bc_h} exceeded max-height {cap_h}");
        assert_eq!(bf_h, 150);
        assert_ne!(bc_h, bf_h);

        let sq_cap = doc.get_element_by_id("sq_cap").expect("sq_cap");
        let sq_free = doc.get_element_by_id("sq_free").expect("sq_free");
        let (_, _, sc_w, sc_h) = scene.bounds_of(sq_cap).expect("sq_cap bounds");
        let (_, _, sf_w, sf_h) = scene.bounds_of(sq_free).expect("sq_free bounds");
        assert_eq!(sc_h, cap_h);
        assert_eq!(sc_w, cap_h, "square img must keep 1:1 aspect ratio under max-height");
        assert_eq!((sf_w, sf_h), (sq_nat, sq_nat));
        assert_ne!((sc_w, sc_h), (sf_w, sf_h));

        let pct_box = doc.get_element_by_id("pct_box").expect("pct_box");
        let (_, _, _, pct_h) = scene.bounds_of(pct_box).expect("pct_box bounds");
        assert_eq!(pct_h, 50, "25% of 200px parent height must cap 180px box to 50px");

        for id_name in ["reset_box", "init_box", "unset_box"] {
            let nid = doc.get_element_by_id(id_name).expect(id_name);
            assert_eq!(styles[nid].max_height, None, "{id_name} must clear max_height");
            assert_eq!(styles[nid].max_height_pct, None, "{id_name} must clear max_height_pct");
        }
    }

    assert!(css_supports_declaration("max-height", "30px"));
    assert!(css_supports_declaration("max-height", "2.5rem"));
    assert!(css_supports_declaration("max-height", "50vh"));
    assert!(css_supports_declaration("max-height", "none"));
    assert!(css_supports_declaration("max-height", "initial"));
    assert!(css_supports_declaration("max-height", "unset"));
}

#[test]
fn law_h16_display_inherit_restores_parent_display_counterfactual() {
    let html = r#"<!doctype html><html><body style="margin:0;">
        <div id="p_flex" style="display:flex;">
            <div id="c_flex_none" class="bar">A</div>
            <div id="c_flex_inh" class="bar on">B</div>
        </div>
        <div id="p_iflex" style="display:inline-flex;">
            <div id="c_iflex_inh" class="bar on">C</div>
        </div>
        <div id="p_block" style="display:block;">
            <div id="c_block_inh" class="bar on">D</div>
        </div>
        <div id="p_grid" style="display:grid;">
            <div id="c_grid_inh" class="bar on">E</div>
        </div>
    </body></html>"#;

    let css = r#"
        .bar { display: none; }
        @media (min-width: 960px) { .bar.on { display: inherit; } }
    "#;

    let doc = parse_html5(html);
    let wide = MediaEnv::new(1280, 720);
    let narrow = MediaEnv::new(720, 720);

    let st_wide = compute_box_styles(&doc, css, &wide);
    let st_narrow = compute_box_styles(&doc, css, &narrow);

    let c_flex_none = doc.get_element_by_id("c_flex_none").expect("c_flex_none");
    let c_flex_inh = doc.get_element_by_id("c_flex_inh").expect("c_flex_inh");
    let c_iflex_inh = doc.get_element_by_id("c_iflex_inh").expect("c_iflex_inh");
    let c_block_inh = doc.get_element_by_id("c_block_inh").expect("c_block_inh");
    let c_grid_inh = doc.get_element_by_id("c_grid_inh").expect("c_grid_inh");

    assert_eq!(st_wide[c_flex_none].display, DisplayV2::None);
    assert_eq!(st_wide[c_flex_inh].display, DisplayV2::Flex);
    assert!(!st_wide[c_flex_inh].inline_flex);
    assert_ne!(st_wide[c_flex_inh].display, st_wide[c_flex_none].display);

    assert_eq!(st_wide[c_iflex_inh].display, DisplayV2::Flex);
    assert!(st_wide[c_iflex_inh].inline_flex);

    assert_eq!(st_wide[c_block_inh].display, DisplayV2::Block);
    assert_eq!(st_wide[c_grid_inh].display, DisplayV2::Grid);

    assert_eq!(st_narrow[c_flex_inh].display, DisplayV2::None);
    assert_ne!(st_wide[c_flex_inh].display, st_narrow[c_flex_inh].display);

    assert!(css_supports_declaration("display", "inherit"));
}

#[test]
fn law_h16_logical_insets_block_and_inline_counterfactual() {
    let mut rng = 0x16B0_0002u64;
    let env = MediaEnv::new(1280, 720);

    for _ in 0..16 {
        let a = rand_range_u32(&mut rng, 12, 96);
        let b = rand_range_u32(&mut rng, 8, 64);
        let c = rand_range_u32(&mut rng, 16, 120);
        let d = rand_range_u32(&mut rng, 10, 80);

        let html = format!(
            r#"<!doctype html><html><body style="margin:0;">
                <div id="pos_calc" style="position:fixed;inset-block-start:calc({a}px + {b}px);inset-inline-start:{c}px;width:120px;height:40px;"></div>
                <div id="pos_auto" style="position:fixed;inset-block-start:auto;inset-inline-start:auto;width:120px;height:40px;"></div>
                <div id="edges" style="position:fixed;inset-block-start:{a}px;inset-block-end:{b}px;inset-inline-start:{c}px;inset-inline-end:{d}px;"></div>
                <div id="pair1" style="position:fixed;inset-block:{a}px;inset-inline:{c}px;"></div>
                <div id="pair2" style="position:fixed;inset-block:{a}px {b}px;inset-inline:{c}px {d}px;"></div>
                <div id="pct" style="position:fixed;inset-block-start:25%;inset-inline-end:10%;"></div>
            </body></html>"#
        );

        let doc = parse_html5(&html);
        let styles = compute_box_styles(&doc, "", &env);
        let scene = layout_document_v2(&doc, "", &env);

        let pos_calc = doc.get_element_by_id("pos_calc").expect("pos_calc");
        let pos_auto = doc.get_element_by_id("pos_auto").expect("pos_auto");
        assert_eq!(styles[pos_calc].top, Some((a + b) as i32));
        assert_eq!(styles[pos_calc].left, Some(c as i32));
        assert_eq!(styles[pos_auto].top, None);
        assert_ne!(styles[pos_calc].top, styles[pos_auto].top);

        let (px, py, _, _) = scene.bounds_of(pos_calc).expect("pos_calc bounds");
        let (_, ay, _, _) = scene.bounds_of(pos_auto).expect("pos_auto bounds");
        assert_eq!(py, a + b);
        assert_eq!(px, c);
        assert_ne!(py, ay);

        let edges = doc.get_element_by_id("edges").expect("edges");
        assert_eq!(styles[edges].top, Some(a as i32));
        assert_eq!(styles[edges].bottom, Some(b as i32));
        assert_eq!(styles[edges].left, Some(c as i32));
        assert_eq!(styles[edges].right, Some(d as i32));

        let pair1 = doc.get_element_by_id("pair1").expect("pair1");
        assert_eq!(styles[pair1].top, Some(a as i32));
        assert_eq!(styles[pair1].bottom, Some(a as i32));
        assert_eq!(styles[pair1].left, Some(c as i32));
        assert_eq!(styles[pair1].right, Some(c as i32));

        let pair2 = doc.get_element_by_id("pair2").expect("pair2");
        assert_eq!(styles[pair2].top, Some(a as i32));
        assert_eq!(styles[pair2].bottom, Some(b as i32));
        assert_eq!(styles[pair2].left, Some(c as i32));
        assert_eq!(styles[pair2].right, Some(d as i32));

        let pct = doc.get_element_by_id("pct").expect("pct");
        assert_eq!(styles[pct].inset_pct[0], Some(25.0));
        assert_eq!(styles[pct].inset_pct[1], Some(10.0));
    }
}

#[test]
fn law_h16_z_index_calc_and_unit_rejection_counterfactual() {
    let mut rng = 0x16C0_0003u64;
    let env = MediaEnv::new(1280, 720);

    for _ in 0..16 {
        let a = rand_range_u32(&mut rng, 1, 50) as i32;
        let b = rand_range_u32(&mut rng, 1, 25) as i32;
        let html = format!(
            r#"<!doctype html><html><body style="margin:0;">
                <div id="z_add" style="position:relative;z-index:calc({a} + {b});"></div>
                <div id="z_sub" style="position:relative;z-index:calc({a} - {b});"></div>
                <div id="z_max" style="position:relative;z-index:max({a}, {b});"></div>
                <div id="z_auto" style="position:relative;z-index:auto;"></div>
                <div id="z_bad" style="position:relative;z-index:calc(10px + 1px);"></div>
            </body></html>"#
        );

        let doc = parse_html5(&html);
        let styles = compute_box_styles(&doc, "", &env);

        let z_add = doc.get_element_by_id("z_add").expect("z_add");
        let z_sub = doc.get_element_by_id("z_sub").expect("z_sub");
        let z_max = doc.get_element_by_id("z_max").expect("z_max");
        let z_auto = doc.get_element_by_id("z_auto").expect("z_auto");
        let z_bad = doc.get_element_by_id("z_bad").expect("z_bad");

        assert_eq!(styles[z_add].z_index, a + b);
        assert!(!styles[z_add].z_index_auto);
        assert_eq!(styles[z_sub].z_index, a - b);
        assert_eq!(styles[z_max].z_index, a.max(b));
        assert!(styles[z_auto].z_index_auto);
        assert_ne!(styles[z_add].z_index_auto, styles[z_auto].z_index_auto);
        assert!(styles[z_bad].z_index_auto, "unit-length calc must be rejected for z-index");
    }

    assert!(css_supports_declaration("z-index", "calc(4 + 1)"));
    assert!(!css_supports_declaration("z-index", "calc(10px + 1px)"));
    assert!(!css_supports_declaration("z-index", "calc(50% + 1)"));
}

#[test]
fn law_h16_transparent_fade_gradient_does_not_solidify_counterfactual() {
    let mut rng = 0x16D0_0004u64;
    let env = MediaEnv::new(1280, 720);

    for _ in 0..8 {
        let r = rand_range_u32(&mut rng, 20, 220) as u8;
        let g = rand_range_u32(&mut rng, 20, 220) as u8;
        let b = rand_range_u32(&mut rng, 20, 220) as u8;
        let hex = format!("#{r:02x}{g:02x}{b:02x}");
        let expected_rgb = ColorRgba { r, g, b, a: 255 };

        let html = format!(
            r#"<!doctype html><html><body style="margin:0;">
                <div id="rad_fade" style="width:200px;height:300px;background:radial-gradient(100% 100px at top center, {hex} 0, transparent 100%);"></div>
                <div id="rad_rgba0" style="width:200px;height:300px;background:radial-gradient(circle, {hex} 0%, rgba(0,0,0,0) 100%);"></div>
                <div id="lin_fade" style="width:200px;height:120px;background-image:linear-gradient(to right, {hex}, transparent);"></div>
                <div id="lin_solid" style="width:200px;height:120px;background:linear-gradient({hex}, {hex});"></div>
                <div id="rad_fb" style="width:200px;height:120px;background:radial-gradient(100% 100px at top center, {hex} 0, transparent 100%) #112233;"></div>
                <div id="rad_override" class="base fade" style="width:200px;height:120px;"></div>
            </body></html>"#
        );
        let css = r#"
            .base { background-color: #aa2233; }
            .base.fade { background: radial-gradient(100% 100px at top center, #4676df 0, transparent 100%); }
        "#;

        let doc = parse_html5(&html);
        let styles = compute_box_styles(&doc, css, &env);
        let scene = layout_document_v2(&doc, css, &env);

        let rad_fade = doc.get_element_by_id("rad_fade").expect("rad_fade");
        let rad_rgba0 = doc.get_element_by_id("rad_rgba0").expect("rad_rgba0");
        let lin_fade = doc.get_element_by_id("lin_fade").expect("lin_fade");
        let lin_solid = doc.get_element_by_id("lin_solid").expect("lin_solid");
        let rad_fb = doc.get_element_by_id("rad_fb").expect("rad_fb");
        let rad_override = doc.get_element_by_id("rad_override").expect("rad_override");

        assert_eq!(styles[rad_fade].background.a, 0);
        assert!(matches!(styles[rad_fade].bg_image, BgImageV2::None));
        assert_eq!(styles[rad_rgba0].background.a, 0);
        assert!(matches!(styles[rad_rgba0].bg_image, BgImageV2::None));
        assert!(matches!(styles[lin_fade].bg_image, BgImageV2::None));
        assert_eq!(styles[rad_override].background.a, 0);
        assert!(matches!(styles[rad_override].bg_image, BgImageV2::None));

        assert_eq!(styles[lin_solid].background, expected_rgb);
        assert_ne!(styles[rad_fade].background.a, styles[lin_solid].background.a);

        assert_eq!(
            styles[rad_fb].background,
            ColorRgba { r: 0x11, g: 0x22, b: 0x33, a: 255 }
        );

        let has_solid_fill = scene.paint_cmds.iter().any(|cmd| {
            matches!(cmd, PaintCmd::FillRect { color, .. } if *color == expected_rgb)
        });
        assert!(has_solid_fill, "opaque linear-gradient must paint {hex}");

        let rad_bounds = scene.bounds_of(rad_fade).expect("rad_fade bounds");
        let has_rad_wall = scene.paint_cmds.iter().any(|cmd| {
            matches!(
                cmd,
                PaintCmd::FillRect { rect, color, .. }
                    if *color == expected_rgb
                        && rect.x == rad_bounds.0
                        && rect.y == rad_bounds.1
                        && rect.w == rad_bounds.2
                        && rect.h == rad_bounds.3
            )
        });
        assert!(!has_rad_wall, "transparent-fade radial-gradient must not paint opaque wall");
    }

    assert!(css_supports_declaration(
        "background",
        "radial-gradient(100% 100px at top center, #4676df 0, transparent 100%)"
    ));
}
