//! Counterfactual laws for H19 Lane 6: CSS Animations Level 1 `@keyframes`
//! parsing and `animation-fill-mode: forwards|both` terminal-frame resolution
//! (`jotai_intro` Part A and fade-in container blank-page cure).

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::{compute_style_v2, MediaEnv, StyleV2};
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{ColorRgba, PaintCmd};
use blindbrowser::css_values::parse_stylesheet_v2;
use blindbrowser::html5_tree::parse_html5;
use blindbrowser::{Document, NodeId};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e3779b97f4a7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

fn find_by_id(doc: &Document, target: &str) -> NodeId {
    for idx in 0..doc.nodes.len() {
        let id: NodeId = idx;
        if doc.get_attr(id, "id") == Some(target) {
            return id;
        }
    }
    panic!("missing element id={target}");
}

fn count_text_runs(scene: &blindbrowser::LayoutScene) -> usize {
    scene
        .paint_cmds
        .iter()
        .filter(|cmd| matches!(cmd, PaintCmd::TextRun { .. }))
        .count()
}

fn style_for(html: &str, css: &str, target_id: &str) -> StyleV2 {
    let env = MediaEnv::new(1280, 720);
    let doc = parse_html5(html);
    let id = find_by_id(&doc, target_id);
    let rules = parse_stylesheet_v2(css, &env);
    let root = StyleV2::default();
    compute_style_v2(&doc, id, &root, &rules, 1280, 720, &env)
}

#[test]
fn law_jotai_intro_fadein_terminal_frame_and_counterfactuals() {
    let env = MediaEnv::new(1280, 720);
    let html = r#"<!doctype html><html><body style="margin:0"><div id="app"><h1>Hello</h1></div></body></html>"#;

    let css_forwards = r#"
        #app {
            animation: fadeIn .5s cubic-bezier(.4,0,.2,1);
            animation-delay: .7s;
            animation-fill-mode: forwards !important;
            animation-iteration-count: 1;
            opacity: 0;
        }
        @keyframes fadeIn {
            0% { opacity: 0 }
            to { opacity: 1 }
        }
    "#;
    let css_none = r#"
        #app {
            animation: fadeIn .5s cubic-bezier(.4,0,.2,1);
            animation-delay: .7s;
            animation-fill-mode: none !important;
            animation-iteration-count: 1;
            opacity: 0;
        }
        @keyframes fadeIn {
            0% { opacity: 0 }
            to { opacity: 1 }
        }
    "#;
    let css_infinite = r#"
        #app {
            animation: fadeIn .5s cubic-bezier(.4,0,.2,1);
            animation-fill-mode: forwards !important;
            animation-iteration-count: infinite;
            opacity: 0;
        }
        @keyframes fadeIn {
            0% { opacity: 0 }
            to { opacity: 1 }
        }
    "#;

    let doc_fwd = parse_html5(html);
    let doc_none = parse_html5(html);
    let doc_inf = parse_html5(html);
    let rules_fwd = parse_stylesheet_v2(css_forwards, &env);
    let rules_none = parse_stylesheet_v2(css_none, &env);
    let rules_inf = parse_stylesheet_v2(css_infinite, &env);
    let root = StyleV2::default();

    let st_fwd = compute_style_v2(&doc_fwd, find_by_id(&doc_fwd, "app"), &root, &rules_fwd, 1280, 720, &env);
    let st_none = compute_style_v2(&doc_none, find_by_id(&doc_none, "app"), &root, &rules_none, 1280, 720, &env);
    let st_inf = compute_style_v2(&doc_inf, find_by_id(&doc_inf, "app"), &root, &rules_inf, 1280, 720, &env);

    assert!((st_fwd.opacity - 1.0).abs() < 1e-6);
    assert!(st_fwd.anim_fill_forwards);
    assert!(!st_fwd.anim_infinite);
    assert_eq!(st_none.opacity, 0.0);
    assert_eq!(st_inf.opacity, 0.0);
    assert_ne!(st_fwd.opacity, st_none.opacity);
    assert_ne!(st_fwd.opacity, st_inf.opacity);

    let scene_fwd = layout_document_v2(&doc_fwd, css_forwards, &env);
    let scene_none = layout_document_v2(&doc_none, css_none, &env);

    let txt_fwd = count_text_runs(&scene_fwd);
    let txt_none = count_text_runs(&scene_none);
    assert!(scene_fwd.paint_cmds.len() > 1);
    assert!(txt_fwd >= 1);
    assert_eq!(txt_none, 0);
    assert_ne!(txt_fwd, txt_none);
}

#[test]
fn law_shorthand_direction_fill_mode_and_webkit_prefix() {
    let html = r#"<!doctype html><html><body><div id="t">x</div></body></html>"#;

    let fwd = style_for(
        html,
        r#"
        #t { opacity: 0; animation: reveal .3s ease-in .1s 1 normal forwards; }
        @keyframes reveal { from { opacity: 0.2; } 50% { opacity: 0.6; } to { opacity: 0.9; } }
        "#,
        "t",
    );
    let name_last = style_for(
        html,
        r#"
        #t { opacity: 0; animation: .3s ease-in .1s 1 normal forwards reveal; }
        @keyframes reveal { from { opacity: 0.2; } to { opacity: 0.9; } }
        "#,
        "t",
    );
    let both = style_for(
        html,
        r#"
        #t { opacity: 0; animation: reveal 250ms linear 0s 2 normal both; }
        @keyframes reveal { from { opacity: 0.2; } to { opacity: 0.9; } }
        "#,
        "t",
    );
    let backwards = style_for(
        html,
        r#"
        #t { opacity: 0; animation: reveal 250ms linear 0s 1 normal backwards; }
        @keyframes reveal { from { opacity: 0.2; } to { opacity: 0.9; } }
        "#,
        "t",
    );
    let rev = style_for(
        html,
        r#"
        #t { opacity: 0; animation: reveal 300ms steps(4, end) 1 reverse forwards; }
        @keyframes reveal { from { opacity: 0.25; } to { opacity: 0.95; } }
        "#,
        "t",
    );
    let alt_rev = style_for(
        html,
        r#"
        #t { opacity: 0; animation: reveal 300ms ease 2 alternate-reverse both; }
        @keyframes reveal { from { opacity: 0.3; } to { opacity: 0.85; } }
        "#,
        "t",
    );
    let alt_norm = style_for(
        html,
        r#"
        #t { opacity: 0; animation: reveal 300ms ease 2 alternate both; }
        @keyframes reveal { from { opacity: 0.3; } to { opacity: 0.85; } }
        "#,
        "t",
    );
    let webkit = style_for(
        html,
        r#"
        #t { opacity: 0; -webkit-animation: wkSlide 400ms ease-out 0s 1 normal forwards; }
        @-webkit-keyframes wkSlide { 0% { opacity: 0.1; } 100% { opacity: 0.75; } }
        "#,
        "t",
    );
    let inf_short = style_for(
        html,
        r#"
        #t { opacity: 0; animation: reveal 1s linear infinite forwards; }
        @keyframes reveal { 0% { opacity: 0.1; } 100% { opacity: 0.9; } }
        "#,
        "t",
    );
    let zero_iter = style_for(
        html,
        r#"
        #t { opacity: 0; animation: reveal 1s linear 0 forwards; }
        @keyframes reveal { 0% { opacity: 0.1; } 100% { opacity: 0.8; } }
        "#,
        "t",
    );
    let reset_none = style_for(
        html,
        r#"
        #t { opacity: 0; animation-name: reveal; animation-fill-mode: forwards; animation: none; }
        @keyframes reveal { 0% { opacity: 0.1; } 100% { opacity: 0.9; } }
        "#,
        "t",
    );

    assert!((fwd.opacity - 0.9).abs() < 1e-6);
    assert!((name_last.opacity - 0.9).abs() < 1e-6);
    assert!((both.opacity - 0.9).abs() < 1e-6);
    assert_eq!(backwards.opacity, 0.0);
    assert_ne!(both.opacity, backwards.opacity);
    assert!((rev.opacity - 0.25).abs() < 1e-6);
    assert!((alt_rev.opacity - 0.3).abs() < 1e-6);
    assert!((alt_norm.opacity - 0.85).abs() < 1e-6);
    assert_ne!(alt_rev.opacity, alt_norm.opacity);
    assert!((webkit.opacity - 0.75).abs() < 1e-6);
    assert_eq!(inf_short.opacity, 0.0);
    assert!((zero_iter.opacity - 0.8).abs() < 1e-6);
    assert_eq!(reset_none.opacity, 0.0);

    let sup_ok = style_for(
        html,
        r#"@supports (animation-fill-mode: forwards) and (animation-iteration-count: infinite) and (animation-direction: alternate-reverse) { #t { opacity: 0.61; } }"#,
        "t",
    );
    let sup_bad = style_for(
        html,
        r#"@supports (animation-fill-mode: bogus) { #t { opacity: 0.13; } }"#,
        "t",
    );
    assert!((sup_ok.opacity - 0.61).abs() < 1e-6);
    assert!((sup_bad.opacity - 1.0).abs() < 1e-6);
    assert_ne!(sup_ok.opacity, sup_bad.opacity);
}

#[test]
fn law_keyframes_last_wins_layer_media_important_and_vars() {
    let html = r#"<!doctype html><html><body><div id="t">x</div></body></html>"#;

    let dup_to = style_for(
        html,
        r#"
        #t { opacity: 0; animation: pulse 1s forwards; }
        @keyframes pulse { from { opacity: 0.2; } to { opacity: 0.9; } }
        @keyframes pulse { to { opacity: 0.55; } }
        "#,
        "t",
    );
    let dup_rev_no_leak = style_for(
        html,
        r#"
        #t { opacity: 0.05; animation: pulse 1s reverse forwards; }
        @keyframes pulse { from { opacity: 0.77; } to { opacity: 0.9; } }
        @keyframes pulse { to { opacity: 0.55; } }
        "#,
        "t",
    );
    let layer_media_ok = style_for(
        html,
        r#"
        #t { opacity: 0; --end-op: 0.82; animation: "layeredAnim" 1s forwards; }
        @layer base {
            @media (min-width: 600px) {
                @keyframes "layeredAnim" {
                    0% { opacity: 0; }
                    100% { opacity: var(--end-op); color: rgb(255, 0, 0) !important; }
                }
            }
        }
        @media (min-width: 9999px) {
            @keyframes "layeredAnim" {
                100% { opacity: 0.11; }
            }
        }
        "#,
        "t",
    );
    let combined_sel = style_for(
        html,
        r#"
        #t { opacity: 0; animation: blink 1s forwards; }
        @keyframes blink { 0%, 100% { opacity: 0.42; } 50% { opacity: 0.99; } }
        "#,
        "t",
    );
    let short_resets_longhand = style_for(
        html,
        r#"
        #t { opacity: 0; animation-fill-mode: forwards; animation: pulse 1s ease; }
        @keyframes pulse { to { opacity: 0.9; } }
        "#,
        "t",
    );

    assert!((dup_to.opacity - 0.55).abs() < 1e-6);
    assert!((dup_rev_no_leak.opacity - 0.05).abs() < 1e-6);
    assert!((layer_media_ok.opacity - 0.82).abs() < 1e-6);
    assert_eq!(layer_media_ok.color, ColorRgba::BLACK);
    assert!((combined_sel.opacity - 0.42).abs() < 1e-6);
    assert_eq!(short_resets_longhand.opacity, 0.0);

    let mut many = String::new();
    for idx in 0..300usize {
        many.push_str(&format!("@keyframes kf{idx} {{ to {{ opacity: 0.5; }} }}"));
    }
    let env = MediaEnv::new(1280, 720);
    let rules = parse_stylesheet_v2(&many, &env);
    let kf_to_count = rules.iter().filter(|r| r.selector.starts_with("@kf/t/")).count();
    assert_eq!(kf_to_count, 256);
}

#[test]
fn law_splitmix64_counterfactual_keyframe_names_opacities_and_colors() {
    let html = r#"<!doctype html><html><body><div id="box">ok</div></body></html>"#;
    let mut seed = 0x51a7_c0de_f00d_beefu64;
    for iter in 0..32usize {
        let r_tag = splitmix64(&mut seed) as u32;
        let name = format!("anim_{iter}_{r_tag:08x}");
        let from_op = 0.05 + ((splitmix64(&mut seed) % 30) as f32) * 0.01;
        let to_op = 0.50 + ((splitmix64(&mut seed) % 50) as f32) * 0.01;
        let fr = (splitmix64(&mut seed) % 120) as u8;
        let fg = (splitmix64(&mut seed) % 120) as u8;
        let fb = (splitmix64(&mut seed) % 120) as u8;
        let tr = 130 + (splitmix64(&mut seed) % 120) as u8;
        let tg = 130 + (splitmix64(&mut seed) % 120) as u8;
        let tb = 130 + (splitmix64(&mut seed) % 120) as u8;

        let css_fwd = format!(
            "#box {{ opacity: 0; color: rgb(1, 2, 3); animation: {name} .4s forwards; }} \
             @keyframes {name} {{ from {{ opacity: {from_op:.2}; color: rgb({fr}, {fg}, {fb}); }} \
             to {{ opacity: {to_op:.2}; color: rgb({tr}, {tg}, {tb}); }} }}"
        );
        let css_rev = format!(
            "#box {{ opacity: 0; color: rgb(1, 2, 3); animation: {name} .4s reverse forwards; }} \
             @keyframes {name} {{ from {{ opacity: {from_op:.2}; color: rgb({fr}, {fg}, {fb}); }} \
             to {{ opacity: {to_op:.2}; color: rgb({tr}, {tg}, {tb}); }} }}"
        );
        let css_none = format!(
            "#box {{ opacity: 0; color: rgb(1, 2, 3); animation: {name} .4s none; }} \
             @keyframes {name} {{ from {{ opacity: {from_op:.2}; color: rgb({fr}, {fg}, {fb}); }} \
             to {{ opacity: {to_op:.2}; color: rgb({tr}, {tg}, {tb}); }} }}"
        );
        let css_other = format!(
            "#box {{ opacity: 0; color: rgb(1, 2, 3); animation: {name}_miss .4s forwards; }} \
             @keyframes {name} {{ to {{ opacity: {to_op:.2}; color: rgb({tr}, {tg}, {tb}); }} }}"
        );

        let st_fwd = style_for(html, &css_fwd, "box");
        let st_rev = style_for(html, &css_rev, "box");
        let st_none = style_for(html, &css_none, "box");
        let st_other = style_for(html, &css_other, "box");

        assert!((st_fwd.opacity - to_op).abs() < 1e-3);
        assert_eq!(st_fwd.color, ColorRgba { r: tr, g: tg, b: tb, a: 255 });
        assert!((st_rev.opacity - from_op).abs() < 1e-3);
        assert_eq!(st_rev.color, ColorRgba { r: fr, g: fg, b: fb, a: 255 });
        assert_eq!(st_none.opacity, 0.0);
        assert_eq!(st_other.opacity, 0.0);
        assert_ne!(st_fwd.opacity, st_rev.opacity);
        assert_ne!(st_fwd.opacity, st_none.opacity);
        assert_ne!(st_fwd.color, st_rev.color);
        assert_ne!(st_fwd.color, st_other.color);
    }
}
