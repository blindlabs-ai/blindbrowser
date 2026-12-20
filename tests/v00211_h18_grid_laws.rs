//! Counterfactual laws for H18 Lane V1: CSS Syntax 3 string-token separation in
//! `grid-template` / `grid-template-areas` and CSS Grid Layout 1 Sec 7.6 implicit
//! track sizing (`grid-auto-rows` and `grid-auto-columns`).

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::{compute_style_v2, GridTrack, MediaEnv, StyleV2};
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{ColorRgba, PaintCmd, RectU32};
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

fn find_fill_rect(scene: &blindbrowser::LayoutScene, color: ColorRgba) -> RectU32 {
    scene
        .paint_cmds
        .iter()
        .find_map(|cmd| match cmd {
            PaintCmd::FillRect { rect, color: c, .. } if *c == color => Some(*rect),
            _ => None,
        })
        .expect("missing FillRect for target color")
}

#[test]
fn law_grid_template_compact_equals_spaced_style_and_layout() {
    let env = MediaEnv::new(1280, 720);
    let html = r#"<!doctype html><html><body style="margin:0">
        <div id="g">
            <div id="intro"></div>
            <div id="toc"></div>
            <div id="content"></div>
        </div>
    </body></html>"#;
    let doc = parse_html5(html);
    let g = find_by_id(&doc, "g");
    let root = StyleV2::default();

    let css_compact = r#"
        #g { display: grid; width: 1000px; grid-template: "intro toc""content toc"1fr/4fr 1fr; }
        #intro { grid-area: intro; height: 60px; background: rgb(200, 10, 10); }
        #toc { grid-area: toc; height: calc(100vh - 112px); background: rgb(10, 200, 10); }
        #content { grid-area: content; height: 120px; background: rgb(10, 10, 200); }
    "#;
    let css_spaced = r#"
        #g { display: grid; width: 1000px; grid-template: "intro toc" "content toc" 1fr / 4fr 1fr; }
        #intro { grid-area: intro; height: 60px; background: rgb(200, 10, 10); }
        #toc { grid-area: toc; height: calc(100vh - 112px); background: rgb(10, 200, 10); }
        #content { grid-area: content; height: 120px; background: rgb(10, 10, 200); }
    "#;
    let css_single_q = r#"
        #g { display: grid; width: 1000px; grid-template: 'intro toc''content toc'1fr/4fr 1fr; }
        #intro { grid-area: intro; height: 60px; background: rgb(200, 10, 10); }
        #toc { grid-area: toc; height: calc(100vh - 112px); background: rgb(10, 200, 10); }
        #content { grid-area: content; height: 120px; background: rgb(10, 10, 200); }
    "#;
    let css_no_areas = r#"
        #g { display: grid; width: 1000px; grid-template-columns: 4fr 1fr; }
        #intro { height: 60px; background: rgb(200, 10, 10); }
        #toc { height: calc(100vh - 112px); background: rgb(10, 200, 10); }
        #content { height: 120px; background: rgb(10, 10, 200); }
    "#;

    let st_compact = compute_style_v2(&doc, g, &root, &parse_stylesheet_v2(css_compact, &env), 1280, 720, &env);
    let st_spaced = compute_style_v2(&doc, g, &root, &parse_stylesheet_v2(css_spaced, &env), 1280, 720, &env);
    let st_single_q = compute_style_v2(&doc, g, &root, &parse_stylesheet_v2(css_single_q, &env), 1280, 720, &env);

    assert_eq!(st_compact.grid_rows, st_spaced.grid_rows);
    assert_eq!(st_compact.grid_cols, st_spaced.grid_cols);
    assert_eq!(st_compact.grid_areas, st_spaced.grid_areas);
    assert_eq!(st_single_q.grid_areas, st_spaced.grid_areas);
    assert!(st_compact.grid_areas.is_some());

    let c_content = ColorRgba { r: 10, g: 10, b: 200, a: 255 };
    let r_compact = find_fill_rect(&layout_document_v2(&doc, css_compact, &env), c_content);
    let r_spaced = find_fill_rect(&layout_document_v2(&doc, css_spaced, &env), c_content);
    let r_single = find_fill_rect(&layout_document_v2(&doc, css_single_q, &env), c_content);
    let r_no_areas = find_fill_rect(&layout_document_v2(&doc, css_no_areas, &env), c_content);

    assert_eq!(r_compact, r_spaced);
    assert_eq!(r_single, r_spaced);
    assert!(r_compact.y < 120, "content must sit under intro, got y={}", r_compact.y);
    assert_ne!(r_compact.y, r_no_areas.y, "spanning toc area must prevent pushing content down by 100vh");
    assert!(r_no_areas.y >= 600);

    let areas_compact = compute_style_v2(
        &doc,
        g,
        &root,
        &parse_stylesheet_v2(r#"#g { grid-template-areas: "a b""c d"; }"#, &env),
        1280,
        720,
        &env,
    )
    .grid_areas;
    let areas_spaced = compute_style_v2(
        &doc,
        g,
        &root,
        &parse_stylesheet_v2(r#"#g { grid-template-areas: "a b" "c d"; }"#, &env),
        1280,
        720,
        &env,
    )
    .grid_areas;
    assert_eq!(areas_compact, areas_spaced);
    assert!(areas_compact.is_some());
}

#[test]
fn law_grid_template_shorthand_clears_prior_track_specs() {
    let env = MediaEnv::new(1280, 720);
    let doc = parse_html5(r#"<!doctype html><html><body><div id="g"></div></body></html>"#);
    let g = find_by_id(&doc, "g");
    let css = r#"
        #g {
            grid-template-rows: 200px;
            grid-template-columns: 300px;
            grid-template: "a b""c b"1fr/2fr 1fr;
        }
    "#;
    let st = compute_style_v2(
        &doc,
        g,
        &StyleV2::default(),
        &parse_stylesheet_v2(css, &env),
        1280,
        720,
        &env,
    );
    assert!(st.grid_rows_spec.is_empty());
    assert!(st.grid_cols_spec.is_empty());
    assert_eq!(st.grid_rows, vec![GridTrack::Auto, GridTrack::Fr(100)]);
    assert_eq!(st.grid_cols, vec![GridTrack::Fr(200), GridTrack::Fr(100)]);
    assert!(st.grid_areas.is_some());
}

#[test]
fn law_grid_auto_rows_max_content_vs_auto_counterfactual() {
    let env = MediaEnv::new(1280, 720);
    let mut rng = 0x2026_1220_0018_0002u64;
    let html = r#"<!doctype html><html><body style="margin:0">
        <div id="g"><div id="a"></div><div id="b"></div></div>
    </body></html>"#;
    let doc = parse_html5(html);
    let c_b = ColorRgba { r: 20, g: 140, b: 220, a: 255 };

    for _ in 0..10 {
        let h1 = ((splitmix64(&mut rng) % 40) + 20) as u32;
        let h2 = ((splitmix64(&mut rng) % 60) + 30) as u32;
        let total_h = h1 + h2 + ((splitmix64(&mut rng) % 400) + 200) as u32;

        let css_max = format!(
            "#g {{ display: grid; align-items: start; width: 400px; height: {total_h}px; \
             grid-auto-rows: max-content; }}
             #a {{ height: {h1}px; background: rgb(180, 40, 40); }}
             #b {{ height: {h2}px; background: rgb(20, 140, 220); }}"
        );
        let css_auto = format!(
            "#g {{ display: grid; align-items: start; width: 400px; height: {total_h}px; \
             grid-auto-rows: auto; }}
             #a {{ height: {h1}px; background: rgb(180, 40, 40); }}
             #b {{ height: {h2}px; background: rgb(20, 140, 220); }}"
        );

        let r_max = find_fill_rect(&layout_document_v2(&doc, &css_max, &env), c_b);
        let r_auto = find_fill_rect(&layout_document_v2(&doc, &css_auto, &env), c_b);

        assert_eq!(r_max.y, h1, "max-content implicit row must hug intrinsic h1={h1}");
        assert!(r_auto.y > h1, "auto implicit row must stretch into free space");
        assert_ne!(r_max.y, r_auto.y);
    }
}

#[test]
fn law_grid_auto_rows_and_cols_cycle_after_explicit_tracks() {
    let env = MediaEnv::new(1280, 720);
    let mut rng = 0x2026_1220_0018_0003u64;
    let html_r = r#"<!doctype html><html><body style="margin:0">
        <div id="g"><div id="r0"></div><div id="r1"></div><div id="r2"></div><div id="r3"></div></div>
    </body></html>"#;
    let doc_r = parse_html5(html_r);
    let c0 = ColorRgba { r: 200, g: 50, b: 50, a: 255 };
    let c1 = ColorRgba { r: 50, g: 200, b: 50, a: 255 };
    let c2 = ColorRgba { r: 50, g: 50, b: 200, a: 255 };
    let c3 = ColorRgba { r: 200, g: 180, b: 30, a: 255 };

    for _ in 0..8 {
        let t0 = ((splitmix64(&mut rng) % 30) + 20) as u32;
        let t1 = ((splitmix64(&mut rng) % 40) + 35) as u32;
        let t2 = ((splitmix64(&mut rng) % 40) + 75) as u32;
        assert_ne!(t1, t2);

        let css_r = format!(
            "#g {{ display: grid; width: 300px; grid-template-rows: {t0}px; \
             grid-auto-rows: {t1}px {t2}px; }}
             #r0 {{ background: rgb(200, 50, 50); }}
             #r1 {{ background: rgb(50, 200, 50); }}
             #r2 {{ background: rgb(50, 50, 200); }}
             #r3 {{ background: rgb(200, 180, 30); }}"
        );
        let sc_r = layout_document_v2(&doc_r, &css_r, &env);
        assert_eq!(find_fill_rect(&sc_r, c0).y, 0);
        assert_eq!(find_fill_rect(&sc_r, c1).y, t0);
        assert_eq!(find_fill_rect(&sc_r, c2).y, t0 + t1);
        assert_eq!(find_fill_rect(&sc_r, c3).y, t0 + t1 + t2);
        assert_eq!(find_fill_rect(&sc_r, c3).h, t1);

        let css_c = format!(
            "#g {{ display: grid; grid-auto-flow: column; grid-template-columns: {t0}px; \
             grid-auto-columns: {t1}px {t2}px; }}
             #r0 {{ height: 20px; background: rgb(200, 50, 50); }}
             #r1 {{ height: 20px; background: rgb(50, 200, 50); }}
             #r2 {{ height: 20px; background: rgb(50, 50, 200); }}
             #r3 {{ height: 20px; background: rgb(200, 180, 30); }}"
        );
        let sc_c = layout_document_v2(&doc_r, &css_c, &env);
        assert_eq!(find_fill_rect(&sc_c, c0).x, 0);
        assert_eq!(find_fill_rect(&sc_c, c1).x, t0);
        assert_eq!(find_fill_rect(&sc_c, c2).x, t0 + t1);
        assert_eq!(find_fill_rect(&sc_c, c3).x, t0 + t1 + t2);
        assert_eq!(find_fill_rect(&sc_c, c3).w, t1);
    }

    let css_c_max = "#g { display: grid; grid-auto-flow: column; width: 600px; \
        grid-auto-columns: max-content; }
        #r0 { width: 40px; height: 20px; background: rgb(200, 50, 50); }
        #r1 { width: 50px; height: 20px; background: rgb(50, 200, 50); }";
    let css_c_auto = "#g { display: grid; grid-auto-flow: column; width: 600px; \
        grid-auto-columns: auto; }
        #r0 { width: 40px; height: 20px; background: rgb(200, 50, 50); }
        #r1 { width: 50px; height: 20px; background: rgb(50, 200, 50); }";
    let x_max = find_fill_rect(&layout_document_v2(&doc_r, css_c_max, &env), c1).x;
    let x_auto = find_fill_rect(&layout_document_v2(&doc_r, css_c_auto, &env), c1).x;
    assert_eq!(x_max, 40);
    assert!(x_auto > 40);
    assert_ne!(x_max, x_auto);
}

#[test]
fn law_grid_auto_tracks_inherit_initial_unset_and_validation() {
    let env = MediaEnv::new(1280, 720);
    let doc = parse_html5(
        r#"<!doctype html><html><body><div id="p">
            <div id="plain"></div>
            <div id="inh"></div>
            <div id="ini"></div>
            <div id="uns"></div>
            <div id="bad"></div>
        </div></body></html>"#,
    );
    let css = r#"
        #p { grid-auto-rows: max-content; grid-auto-columns: 80px; }
        #inh { grid-auto-rows: inherit; grid-auto-columns: inherit; }
        #ini { grid-auto-rows: max-content; grid-auto-rows: initial; grid-auto-columns: 50px; grid-auto-columns: initial; }
        #uns { grid-auto-rows: max-content; grid-auto-rows: unset; grid-auto-columns: 50px; grid-auto-columns: unset; }
        #bad { grid-auto-rows: 40px; grid-auto-rows: none; grid-auto-rows: repeat(2, 1fr); grid-auto-rows: [a] 1fr; }
    "#;
    let rules = parse_stylesheet_v2(css, &env);
    let root = StyleV2::default();
    let p_st = compute_style_v2(&doc, find_by_id(&doc, "p"), &root, &rules, 1280, 720, &env);
    assert_eq!(p_st.grid_auto_rows, vec![GridTrack::MaxContent]);
    assert_eq!(p_st.grid_auto_cols, vec![GridTrack::Px(80)]);

    let plain_st = compute_style_v2(&doc, find_by_id(&doc, "plain"), &p_st, &rules, 1280, 720, &env);
    assert!(plain_st.grid_auto_rows.is_empty());
    assert!(plain_st.grid_auto_cols.is_empty());

    let inh_st = compute_style_v2(&doc, find_by_id(&doc, "inh"), &p_st, &rules, 1280, 720, &env);
    assert_eq!(inh_st.grid_auto_rows, vec![GridTrack::MaxContent]);
    assert_eq!(inh_st.grid_auto_cols, vec![GridTrack::Px(80)]);

    for id_name in ["ini", "uns"] {
        let st = compute_style_v2(&doc, find_by_id(&doc, id_name), &p_st, &rules, 1280, 720, &env);
        assert!(st.grid_auto_rows.is_empty());
        assert!(st.grid_auto_cols.is_empty());
    }

    let bad_st = compute_style_v2(&doc, find_by_id(&doc, "bad"), &p_st, &rules, 1280, 720, &env);
    assert_eq!(bad_st.grid_auto_rows, vec![GridTrack::Px(40)]);
}

#[test]
fn law_grid_template_unclosed_quote_totality_no_panic() {
    let env = MediaEnv::new(1280, 720);
    let doc = parse_html5(r#"<!doctype html><html><body><div id="g"></div></body></html>"#);
    for raw in [
        r#"grid-template: "a b;"#,
        r#"grid-template: 'a b;"#,
        r#"grid-template: ";"#,
        r#"grid-template-areas: "a b"#,
        r#"grid-template: "a b\"#,
    ] {
        let css = format!("#g {{ display: grid; {raw} }}");
        let _ = layout_document_v2(&doc, &css, &env);
    }
}
