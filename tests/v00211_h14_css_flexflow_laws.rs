#![forbid(unsafe_code)]

use blindbrowser::css::css_supports_declaration;
use blindbrowser::css_cascade::{FlexDirV2, MediaEnv, StyleV2};
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{compute_layout, PaintCmd};
use blindbrowser::css_measure::compute_box_styles;
use blindbrowser::html5_tree::parse_html5;

fn splitmix_range_u32(state: &mut u64, lo: u32, hi: u32) -> u32 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    lo + ((z ^ (z >> 31)) % u64::from(hi - lo + 1)) as u32
}

fn box_style(html: &str, css: &str, elem_id: &str) -> StyleV2 {
    let doc = parse_html5(html);
    let env = MediaEnv::new(1280, 720);
    let styles = compute_box_styles(&doc, css, &env);
    let target = doc.get_element_by_id(elem_id).expect("target element");
    styles[target].clone()
}

fn legacy_rect_by_rgb(scene_rects: &[PaintCmd], r: u8, g: u8, b: u8, h: u32) -> Option<(u32, u32)> {
    scene_rects.iter().find_map(|cmd| match cmd {
        PaintCmd::FillRect { rect, color, .. }
            if color.r == r && color.g == g && color.b == b && rect.h == h =>
        {
            Some((rect.x, rect.y))
        }
        _ => None,
    })
}

#[test]
fn law_h14_flex_flow_valkey_column_vs_row_counterfactual() {
    let mut seed = 0x2114_3001u64;
    for _ in 0..16 {
        let hh = splitmix_range_u32(&mut seed, 24, 80);
        let bh = splitmix_range_u32(&mut seed, 80, 220);
        let fh = splitmix_range_u32(&mut seed, 24, 70);
        let hw = splitmix_range_u32(&mut seed, 80, 180);
        let bw = splitmix_range_u32(&mut seed, 120, 240);
        let fw = splitmix_range_u32(&mut seed, 80, 160);
        let html = format!(
            r#"<!doctype html><html><body id="page" style="margin:0;">
                <div id="hdr" style="width:{hw}px;height:{hh}px;">H</div>
                <div id="main" style="width:{bw}px;height:{bh}px;">M</div>
                <div id="ftr" style="width:{fw}px;height:{fh}px;">F</div>
            </body></html>"#
        );
        let doc = parse_html5(&html);
        let env = MediaEnv::new(1280, 720);
        let hdr = doc.get_element_by_id("hdr").unwrap();
        let main = doc.get_element_by_id("main").unwrap();
        let ftr = doc.get_element_by_id("ftr").unwrap();

        let col_scene = layout_document_v2(
            &doc,
            "body { display: flex; flex-flow: column nowrap; }",
            &env,
        );
        let col_h = col_scene.bounds_of(hdr).unwrap();
        let col_m = col_scene.bounds_of(main).unwrap();
        let col_f = col_scene.bounds_of(ftr).unwrap();
        assert_eq!(col_m.0, col_h.0);
        assert_eq!(col_f.0, col_h.0);
        assert!(col_m.1 > col_h.1, "column: main.y={} must exceed header.y={}", col_m.1, col_h.1);
        assert!(col_f.1 > col_m.1, "column: footer.y={} must exceed main.y={}", col_f.1, col_m.1);

        let row_scene = layout_document_v2(
            &doc,
            "body { display: flex; flex-flow: row nowrap; }",
            &env,
        );
        let row_h = row_scene.bounds_of(hdr).unwrap();
        let row_m = row_scene.bounds_of(main).unwrap();
        let row_f = row_scene.bounds_of(ftr).unwrap();
        assert_eq!(row_m.1, row_h.1);
        assert_eq!(row_f.1, row_h.1);
        assert!(row_m.0 > row_h.0, "row: main.x={} must exceed header.x={}", row_m.0, row_h.0);
        assert!(row_f.0 > row_m.0, "row: footer.x={} must exceed main.x={}", row_f.0, row_m.0);
    }
}

#[test]
fn law_h14_flex_flow_order_independence_case_and_shorthand_resets() {
    let html = r#"<!doctype html><html><body><div id="t"></div></body></html>"#;

    let cases: &[(&str, FlexDirV2, bool, bool)] = &[
        ("column nowrap", FlexDirV2::Column, false, false),
        ("nowrap column", FlexDirV2::Column, false, false),
        ("wrap row-reverse", FlexDirV2::RowReverse, true, false),
        ("wrap column-reverse", FlexDirV2::ColumnReverse, true, false),
        ("column-reverse wrap", FlexDirV2::ColumnReverse, true, false),
        ("row-reverse wrap-reverse", FlexDirV2::RowReverse, true, true),
        ("wrap-reverse row-reverse", FlexDirV2::RowReverse, true, true),
        ("COLUMN\tWRAP-REVERSE", FlexDirV2::Column, true, true),
        ("  Wrap   Column-Reverse  ", FlexDirV2::ColumnReverse, true, false),
        ("column", FlexDirV2::Column, false, false),
        ("column-reverse", FlexDirV2::ColumnReverse, false, false),
        ("row-reverse", FlexDirV2::RowReverse, false, false),
        ("wrap", FlexDirV2::Row, true, false),
        ("wrap-reverse", FlexDirV2::Row, true, true),
        ("nowrap", FlexDirV2::Row, false, false),
        ("row", FlexDirV2::Row, false, false),
        ("initial", FlexDirV2::Row, false, false),
        ("unset", FlexDirV2::Row, false, false),
        ("revert", FlexDirV2::Row, false, false),
    ];

    for &(val, exp_dir, exp_wrap, exp_wrap_rev) in cases {
        assert!(css_supports_declaration("flex-flow", val), "expected valid flex-flow: {val}");
        let css = format!(
            "#t {{ display: flex; flex-direction: column-reverse; flex-wrap: wrap-reverse; flex-flow: {val}; }}"
        );
        let st = box_style(html, &css, "t");
        assert_eq!(st.flex_dir, exp_dir, "flex_dir mismatch for flex-flow: {val}");
        assert_eq!(st.flex_wrap, exp_wrap, "flex_wrap mismatch for flex-flow: {val}");
        assert_eq!(
            st.flex_wrap_reverse, exp_wrap_rev,
            "flex_wrap_reverse mismatch for flex-flow: {val}"
        );
    }

    // Explicit 1-value shorthand reset proofs.
    let reset_dir = box_style(
        html,
        "#t { display: flex; flex-direction: column; flex-flow: wrap; }",
        "t",
    );
    assert_eq!(reset_dir.flex_dir, FlexDirV2::Row);
    assert!(reset_dir.flex_wrap);
    assert!(!reset_dir.flex_wrap_reverse);

    let reset_wrap = box_style(
        html,
        "#t { display: flex; flex-wrap: wrap; flex-flow: column; }",
        "t",
    );
    assert_eq!(reset_wrap.flex_dir, FlexDirV2::Column);
    assert!(!reset_wrap.flex_wrap);
    assert!(!reset_wrap.flex_wrap_reverse);
}

#[test]
fn law_h14_flex_flow_invalid_values_reject_atomically_without_mutation() {
    let html = r#"<!doctype html><html><body><div id="t"></div></body></html>"#;
    let invalid_cases = [
        "bogus",
        "bogus column",
        "column bogus",
        "row column",
        "row row",
        "column column-reverse",
        "row-reverse row",
        "wrap nowrap",
        "wrap wrap",
        "wrap-reverse wrap",
        "row nowrap wrap",
        "column wrap extra",
        "initial wrap",
        "unset column",
        "revert nowrap",
        "",
        "   ",
    ];

    for bad in invalid_cases {
        assert!(!css_supports_declaration("flex-flow", bad), "must reject flex-flow: {bad:?}");
        let css = format!(
            "#t {{ display: flex; flex-direction: column-reverse; flex-wrap: wrap-reverse; flex-flow: {bad}; }}"
        );
        let st = box_style(html, &css, "t");
        assert_eq!(
            st.flex_dir,
            FlexDirV2::ColumnReverse,
            "invalid flex-flow {bad:?} mutated flex_dir"
        );
        assert!(st.flex_wrap, "invalid flex-flow {bad:?} mutated flex_wrap");
        assert!(
            st.flex_wrap_reverse,
            "invalid flex-flow {bad:?} mutated flex_wrap_reverse"
        );
    }
}

#[test]
fn law_h14_flex_flow_reverse_geometry_and_legacy_apply_decl() {
    let html = r#"<!doctype html><html><body style="margin:0;">
        <div id="c" style="display:flex;width:400px;height:200px;">
            <div id="a" style="width:60px;height:40px;">A</div>
            <div id="b" style="width:60px;height:40px;">B</div>
        </div>
    </body></html>"#;
    let doc = parse_html5(html);
    let env = MediaEnv::new(1280, 720);
    let a = doc.get_element_by_id("a").unwrap();
    let b = doc.get_element_by_id("b").unwrap();

    let s_crev = layout_document_v2(&doc, "#c { flex-flow: wrap column-reverse; }", &env);
    assert!(s_crev.bounds_of(a).unwrap().1 > s_crev.bounds_of(b).unwrap().1);

    let s_rrev = layout_document_v2(&doc, "#c { flex-flow: wrap-reverse row-reverse; }", &env);
    assert!(s_rrev.bounds_of(a).unwrap().0 > s_rrev.bounds_of(b).unwrap().0);

    // Legacy css_props::apply_decl exercised via public compute_layout API.
    let mut seed = 0x2114_3099u64;
    let h1 = splitmix_range_u32(&mut seed, 20, 48);
    let h2 = splitmix_range_u32(&mut seed, 52, 84);
    let mk_legacy = |decl: &str| {
        let css = format!(
            "#box {{ display: flex; {decl} }} \
             #r {{ width: 50px; height: {h1}px; background: #ff0000; }} \
             #bl {{ width: 50px; height: {h2}px; background: #0000ff; }}"
        );
        let raw = r#"<!doctype html><html><body><div id="box"><div id="r"></div><div id="bl"></div></div></body></html>"#;
        let doc_l = parse_html5(raw);
        compute_layout(&doc_l, &css, 800, 600)
    };

    let col_l = mk_legacy("flex-flow: column nowrap;");
    let (rx, ry) = legacy_rect_by_rgb(&col_l.paint_cmds, 255, 0, 0, h1).expect("red box");
    let (bx, by) = legacy_rect_by_rgb(&col_l.paint_cmds, 0, 0, 255, h2).expect("blue box");
    assert_eq!(rx, bx);
    assert!(by > ry, "legacy column: blue.y={by} > red.y={ry}");

    let row_reset = mk_legacy("flex-direction: column; flex-flow: wrap;");
    let (rx2, ry2) = legacy_rect_by_rgb(&row_reset.paint_cmds, 255, 0, 0, h1).expect("red box");
    let (bx2, by2) = legacy_rect_by_rgb(&row_reset.paint_cmds, 0, 0, 255, h2).expect("blue box");
    assert_eq!(ry2, by2);
    assert!(bx2 > rx2, "legacy 1-value reset to row: blue.x={bx2} > red.x={rx2}");

    let invalid_keep = mk_legacy("flex-direction: column; flex-flow: bogus column;");
    let (rx3, ry3) = legacy_rect_by_rgb(&invalid_keep.paint_cmds, 255, 0, 0, h1).expect("red box");
    let (bx3, by3) = legacy_rect_by_rgb(&invalid_keep.paint_cmds, 0, 0, 255, h2).expect("blue box");
    assert_eq!(rx3, bx3);
    assert!(by3 > ry3, "legacy invalid flex-flow must preserve column: blue.y={by3} > red.y={ry3}");
}
