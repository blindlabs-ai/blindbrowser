//! Counterfactual laws for H19 Lane 4: CSS Grid Layout 1 Sec 7.2 & Sec 8.3
//! named grid lines (`quarto_start` Bootstrap `.page-columns` overlap cure).

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::{compute_style_v2, GridLine, GridTrack, MediaEnv, StyleV2};
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{ColorRgba, PaintCmd, RectU32};
use blindbrowser::css_values::parse_stylesheet_v2;
use blindbrowser::html5_tree::parse_html5;
use blindbrowser::{Document, NodeId};

fn sm64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e3779b97f4a7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

fn locate_id(doc: &Document, target: &str) -> NodeId {
    for idx in 0..doc.nodes.len() {
        let id: NodeId = idx;
        if doc.get_attr(id, "id") == Some(target) {
            return id;
        }
    }
    panic!("missing element id={target}");
}

fn locate_rect(scene: &blindbrowser::LayoutScene, color: ColorRgba) -> RectU32 {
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
fn law_quarto_page_columns_named_lines_and_minmax_calc() {
    let env = MediaEnv::new(1280, 720);
    let html = r#"<!doctype html><html><body style="margin:0">
        <div id="page" class="page-columns">
            <div id="body-box"></div>
            <div id="wide-box"></div>
        </div>
        <div class="page-columns">
            <div id="auto-box"></div>
        </div>
    </body></html>"#;
    let doc = parse_html5(html);
    let css = r#"
        .page-columns {
            display: grid;
            width: 1280px;
            gap: 0;
            grid-template-columns:
                [screen-start] 1.5em
                [screen-start-inset] 5fr
                [page-start page-start-inset] 35px
                [body-start-outset] 35px
                [body-start] 1.5em
                [body-content-start] minmax(500px, calc(950px - 3em))
                [body-content-end] 1.5em
                [body-end] 42px
                [body-end-outset] minmax(90px, 174px)
                [page-end-inset] 42px
                [page-end] 5fr
                [screen-end-inset] 1.5em
                [screen-end];
        }
        #body-box { grid-column: body-content-start / body-content-end; height: 40px; background: rgb(20, 120, 220); }
        #wide-box { grid-column: body-content-start / page-end; height: 40px; background: rgb(20, 200, 80); }
        #auto-box { height: 40px; background: rgb(220, 40, 40); }
    "#;
    let rules = parse_stylesheet_v2(css, &env);
    let root = StyleV2::default();
    let page_st = compute_style_v2(&doc, locate_id(&doc, "page"), &root, &rules, 1280, 720, &env);
    assert_eq!(page_st.grid_cols.len(), 12);
    assert_eq!(page_st.grid_cols[5], GridTrack::MinMaxPx(500, 902));
    assert!(page_st.grid_col_line_names.contains(&(3, "page-start".to_string())));
    assert!(page_st.grid_col_line_names.contains(&(3, "page-start-inset".to_string())));
    assert!(page_st.grid_col_line_names.contains(&(6, "body-content-start".to_string())));
    assert!(page_st.grid_col_line_names.contains(&(7, "body-content-end".to_string())));
    assert!(page_st.grid_col_line_names.contains(&(11, "page-end".to_string())));
    assert!(page_st.grid_col_line_names.contains(&(13, "screen-end".to_string())));

    let body_st = compute_style_v2(&doc, locate_id(&doc, "body-box"), &page_st, &rules, 1280, 720, &env);
    assert_eq!(body_st.grid_col.start, GridLine::Named("body-content-start".to_string()));
    assert_eq!(body_st.grid_col.end, GridLine::Named("body-content-end".to_string()));

    let scene = layout_document_v2(&doc, css, &env);
    let r_body = locate_rect(&scene, ColorRgba { r: 20, g: 120, b: 220, a: 255 });
    let r_wide = locate_rect(&scene, ColorRgba { r: 20, g: 200, b: 80, a: 255 });
    let r_auto = locate_rect(&scene, ColorRgba { r: 220, g: 40, b: 40, a: 255 });

    assert!(r_body.x > 100, "body-content-start x={} must exceed 100px", r_body.x);
    assert!(r_body.w >= 500, "body-content track w={} must be >= 500px", r_body.w);
    assert_eq!(r_auto.x, 0, "counterfactual auto item must start at track 1 x=0");
    assert!(r_auto.w <= 30, "counterfactual auto item w={} should be ~24px (1.5em)", r_auto.w);
    assert_ne!(r_body.x, r_auto.x);
    assert_ne!(r_body.w, r_auto.w);
    assert_eq!(r_wide.x, r_body.x);
    assert!(r_wide.w > r_body.w, "body-content-start / page-end ({}) must span wider than body-content-end ({})", r_wide.w, r_body.w);
}

#[test]
fn law_multi_name_consecutive_brackets_and_repeat_expansion() {
    let env = MediaEnv::new(1000, 600);
    let html = r#"<!doctype html><html><body style="margin:0">
        <div id="g">
            <div id="a"></div>
            <div id="b"></div>
            <div id="c"></div>
        </div>
    </body></html>"#;
    let doc = parse_html5(html);
    let css = r#"
        #g {
            display: grid;
            width: 600px;
            grid-template-columns: [lead alpha] [beta] repeat(3, [col] 100px [col-end]) [tail];
        }
        #a { grid-column: col 2 / col-end 3; height: 20px; background: rgb(10, 10, 220); }
        #b { grid-column: alpha / span 2 col; height: 20px; background: rgb(220, 10, 10); }
        #c { grid-column: 1 col / beta; height: 20px; background: rgb(10, 200, 10); }
    "#;
    let rules = parse_stylesheet_v2(css, &env);
    let gst = compute_style_v2(&doc, locate_id(&doc, "g"), &StyleV2::default(), &rules, 1000, 600, &env);
    assert_eq!(gst.grid_cols.len(), 3);
    assert!(gst.grid_col_line_names.contains(&(1, "lead".to_string())));
    assert!(gst.grid_col_line_names.contains(&(1, "alpha".to_string())));
    assert!(gst.grid_col_line_names.contains(&(1, "beta".to_string())));
    assert!(gst.grid_col_line_names.contains(&(1, "col".to_string())));
    assert!(gst.grid_col_line_names.contains(&(2, "col-end".to_string())));
    assert!(gst.grid_col_line_names.contains(&(2, "col".to_string())));
    assert!(gst.grid_col_line_names.contains(&(3, "col".to_string())));
    assert!(gst.grid_col_line_names.contains(&(4, "col-end".to_string())));
    assert!(gst.grid_col_line_names.contains(&(4, "tail".to_string())));

    let scene = layout_document_v2(&doc, css, &env);
    let ra = locate_rect(&scene, ColorRgba { r: 10, g: 10, b: 220, a: 255 });
    let rb = locate_rect(&scene, ColorRgba { r: 220, g: 10, b: 10, a: 255 });
    assert_eq!(ra.x, 100, "col 2 starts at x=100");
    assert_eq!(ra.w, 200, "col 2 / col-end 3 spans 200px");
    assert_eq!(rb.x, 0, "alpha starts at x=0");
    assert_eq!(rb.w, 200, "alpha / span 2 col reaches line 3 (200px)");
    assert_ne!(ra.x, rb.x);
}

#[test]
fn law_grid_template_shorthand_rows_and_clear_on_none() {
    let env = MediaEnv::new(800, 600);
    let html = r#"<!doctype html><html><body style="margin:0">
        <div id="g">
            <div id="main"></div>
        </div>
        <div id="cleared"></div>
    </body></html>"#;
    let doc = parse_html5(html);
    let css = r#"
        #g {
            display: grid;
            width: 500px;
            grid-template: [r-top] 40px [content-top] 80px [content-bottom] / [c0] 50px [c1] 150px [c2];
        }
        #main { grid-row: content-top / content-bottom; grid-column: c1 / c2; background: rgb(100, 40, 200); }
        #cleared {
            grid-template-columns: [x] 100px [y];
            grid-template-rows: [rt] 50px [rb];
            grid-template: none;
        }
    "#;
    let rules = parse_stylesheet_v2(css, &env);
    let cst = compute_style_v2(&doc, locate_id(&doc, "cleared"), &StyleV2::default(), &rules, 800, 600, &env);
    assert!(cst.grid_col_line_names.is_empty());
    assert!(cst.grid_row_line_names.is_empty());

    let scene = layout_document_v2(&doc, css, &env);
    let rm = locate_rect(&scene, ColorRgba { r: 100, g: 40, b: 200, a: 255 });
    assert_eq!(rm.x, 50);
    assert_eq!(rm.w, 150);
    assert_eq!(rm.y, 40);
    assert_eq!(rm.h, 80);
}

#[test]
fn law_implicit_area_lines_and_unknown_name_auto_fallback() {
    let env = MediaEnv::new(800, 600);
    let html = r#"<!doctype html><html><body style="margin:0">
        <div id="g">
            <div id="by-lines"></div>
            <div id="by-area"></div>
            <div id="unknown"></div>
        </div>
    </body></html>"#;
    let doc = parse_html5(html);
    let css = r#"
        #g {
            display: grid;
            width: 300px;
            grid-template-columns: 100px 100px 100px;
            grid-template-rows: 40px 60px;
            grid-template-areas: "hdr hdr side" "nav main side";
        }
        #by-lines { grid-column: main-start / side-end; grid-row: main-start / main-end; background: rgb(30, 150, 230); }
        #by-area { grid-column: side; grid-row: side; background: rgb(230, 150, 30); }
        #unknown { grid-column: no-such-line / also-missing; grid-row: nope / missing; height: 20px; background: rgb(90, 90, 90); }
    "#;
    let scene = layout_document_v2(&doc, css, &env);
    let r_lines = locate_rect(&scene, ColorRgba { r: 30, g: 150, b: 230, a: 255 });
    let r_area = locate_rect(&scene, ColorRgba { r: 230, g: 150, b: 30, a: 255 });
    let r_unk = locate_rect(&scene, ColorRgba { r: 90, g: 90, b: 90, a: 255 });
    assert_eq!((r_lines.x, r_lines.w, r_lines.y, r_lines.h), (100, 200, 40, 60));
    assert_eq!((r_area.x, r_area.w, r_area.y, r_area.h), (200, 100, 0, 100));
    assert_eq!((r_unk.x, r_unk.w), (0, 100), "unknown named line falls back to auto without panic");
}

#[test]
fn law_splitmix64_randomized_named_tracks_and_counterfactual() {
    let env = MediaEnv::new(1400, 900);
    let mut rng = 0x2026_1220_0019_0004u64;
    for case in 0..24 {
        let n = ((sm64(&mut rng) % 5) + 4) as usize;
        let mut widths = Vec::with_capacity(n);
        let mut tpl = String::new();
        for i in 0..n {
            let w = 40 + ((sm64(&mut rng) % 80) as u32);
            widths.push(w);
            tpl.push_str(&format!("[l{i}] {w}px "));
        }
        tpl.push_str(&format!("[l{n}]"));
        let total_w: u32 = widths.iter().sum();
        let lo = 1 + ((sm64(&mut rng) as usize) % (n - 2));
        let span = 1 + ((sm64(&mut rng) as usize) % (n - lo));
        let hi = lo + span;
        let exp_x: u32 = widths[..lo].iter().sum();
        let exp_w: u32 = widths[lo..hi].iter().sum();

        let html = r#"<!doctype html><html><body style="margin:0">
            <div id="g"><div id="t"></div><div id="cf"></div></div>
        </body></html>"#;
        let css = format!(
            "#g {{ display: grid; width: {total_w}px; grid-template-columns: {tpl}; }} \
             #t {{ grid-column: l{lo} / l{hi}; height: 24px; background: rgb(11, 22, 233); }} \
             #cf {{ height: 24px; background: rgb(233, 22, 11); }}"
        );
        let doc = parse_html5(html);
        let scene = layout_document_v2(&doc, &css, &env);
        let rt = locate_rect(&scene, ColorRgba { r: 11, g: 22, b: 233, a: 255 });
        let rcf = locate_rect(&scene, ColorRgba { r: 233, g: 22, b: 11, a: 255 });
        assert_eq!(rt.x, exp_x, "case={case} lo={lo} hi={hi} tpl={tpl}");
        assert_eq!(rt.w, exp_w, "case={case} lo={lo} hi={hi} tpl={tpl}");
        assert_ne!(rt.x, rcf.x, "case={case} named placement must differ from auto track 1");
    }
}
