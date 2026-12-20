//! Counterfactual laws for CSS Backgrounds 3 explicit border-width: 0 conservation
//! (Tailwind preflight) and SVG 2 matched-stylesheet presentation properties unified
//! through StyleV2 across both compile_svg_element_styled and rasterize_svg_element_rgba_styled.

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::{MediaEnv, SvgCssPaint};
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{ColorRgba, PaintCmd, RectU32};
use blindbrowser::css_measure::compute_box_styles;
use blindbrowser::html5_tree::parse_html5;
use blindbrowser::svg_raster::{compile_svg_element_styled, rasterize_svg_element_rgba_styled};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e3779b97f4a7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

fn px_rgba(rgba: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
    let idx = ((y * w + x) * 4) as usize;
    [rgba[idx], rgba[idx + 1], rgba[idx + 2], rgba[idx + 3]]
}

#[test]
fn law_border_width_explicit_zero_commutativity_and_counterfactuals() {
    let env = MediaEnv::new(1280, 720);
    let mut rng = 0x2026_1220_0015_0001u64;

    let html = r#"<!doctype html><html><body>
      <div id="tw">Tailwind</div>
      <div id="rev">Reverse</div>
      <div id="omitted">Omitted</div>
      <div id="override">Override</div>
      <div id="shorthand_reset">ShorthandReset</div>
      <div id="shorthand_zero">ShorthandZero</div>
      <div id="top_zero">TopZero</div>
      <div id="partial">Partial</div>
      <div id="side_zero">SideZero</div>
      <div id="side_omit">SideOmit</div>
      <div id="none_solid">NoneSolid</div>
      <div id="rand_side">RandSide</div>
    </body></html>"#;

    for _ in 0..8 {
        let top_w = ((splitmix64(&mut rng) % 7) + 1) as u32;
        let r = ((splitmix64(&mut rng) % 200) + 20) as u8;
        let g = ((splitmix64(&mut rng) % 200) + 20) as u8;
        let b = ((splitmix64(&mut rng) % 200) + 20) as u8;
        let css = format!(
            r#"
            #tw {{ color: rgb({r}, {g}, {b}); border-width: 0; border-style: solid; border-color: currentColor; }}
            #rev {{ border-style: solid; border-width: 0; }}
            #omitted {{ border-style: solid; }}
            #override {{ border-width: 0; border-style: solid; border-top-width: 2px; }}
            #shorthand_reset {{ border-width: 0; border-style: solid; border: solid red; }}
            #shorthand_zero {{ border: 0 solid red; }}
            #top_zero {{ border-top: 0; border-style: solid; }}
            #partial {{ border-width: 0 2px; border-style: solid; }}
            #side_zero {{ border-top-width: 0; border-top-style: solid; }}
            #side_omit {{ border-top-style: solid; }}
            #none_solid {{ border-width: 0; border-style: none; border-style: solid; }}
            #rand_side {{ border-width: 0; border-style: solid; border-top-width: {top_w}px; }}
            "#
        );
        let doc = parse_html5(html);
        let styles = compute_box_styles(&doc, &css, &env);
        let get = |id: &str| {
            let nid = doc.get_element_by_id(id).expect(id);
            styles[nid].clone()
        };

        assert_eq!(get("tw").border_widths, [0, 0, 0, 0]);
        assert_eq!(get("tw").border_width, 0);
        assert_eq!(get("rev").border_widths, [0, 0, 0, 0]);
        assert_eq!(get("omitted").border_widths, [1, 1, 1, 1]);
        assert_ne!(get("tw").border_widths, get("omitted").border_widths);
        assert_eq!(get("override").border_widths, [2, 0, 0, 0]);
        assert_eq!(get("shorthand_reset").border_widths, [1, 1, 1, 1]);
        assert_ne!(get("tw").border_widths, get("shorthand_reset").border_widths);
        assert_eq!(get("shorthand_zero").border_widths, [0, 0, 0, 0]);
        assert_eq!(get("top_zero").border_widths, [0, 1, 1, 1]);
        assert_eq!(get("partial").border_widths, [0, 2, 0, 2]);
        assert_eq!(get("side_zero").border_widths, [0, 0, 0, 0]);
        assert_eq!(get("side_omit").border_widths, [1, 0, 0, 0]);
        assert_ne!(get("side_zero").border_widths, get("side_omit").border_widths);
        assert_eq!(get("none_solid").border_widths, [0, 0, 0, 0]);
        assert_eq!(get("rand_side").border_widths, [top_w, 0, 0, 0]);
        assert_eq!(get("rand_side").border_width, top_w);
    }
}

#[test]
fn law_svg_matched_css_hollow_circle_and_light_dark_counterfactual() {
    let mut rng = 0x51a7_c0de_f00d_beefu64;
    let html = r##"<!doctype html><html><body>
      <div class="box">
        <svg id="icon" width="22" height="22" viewBox="0 0 22 22">
          <circle id="ring" cx="10" cy="10" r="9" fill="#0a6190"/>
        </svg>
      </div>
    </body></html>"##;

    for _ in 0..8 {
        let cr = ((splitmix64(&mut rng) % 180) + 30) as u8;
        let cg = ((splitmix64(&mut rng) % 180) + 30) as u8;
        let cb = ((splitmix64(&mut rng) % 180) + 30) as u8;
        let expected_light = ColorRgba { r: cr, g: cg, b: cb, a: 255 };
        let css_live = format!(
            ":root {{ --c: rgb({cr}, {cg}, {cb}); }} \
             .box circle {{ fill: transparent; stroke: light-dark(var(--c), #ffffff); stroke-width: 1; }}"
        );

        let doc = parse_html5(html);
        let svg_id = doc.get_element_by_id("icon").expect("svg");
        let ring_id = doc.get_element_by_id("ring").expect("circle");

        let env_light = MediaEnv::new(1280, 720);
        let mut env_dark = MediaEnv::new(1280, 720);
        env_dark.dark_mode = true;

        let styles_live = compute_box_styles(&doc, &css_live, &env_light);
        let styles_dark = compute_box_styles(&doc, &css_live, &env_dark);
        let styles_knockout = compute_box_styles(&doc, "", &env_light);

        assert_eq!(styles_live[ring_id].svg_fill, SvgCssPaint::Color(ColorRgba::TRANSPARENT));
        assert_eq!(styles_live[ring_id].svg_stroke, SvgCssPaint::Color(expected_light));
        assert_eq!(styles_dark[ring_id].svg_stroke, SvgCssPaint::Color(ColorRgba::WHITE));
        assert_ne!(styles_live[ring_id].svg_stroke, styles_dark[ring_id].svg_stroke);

        let dst = RectU32 { x: 0, y: 0, w: 22, h: 22 };
        let cmds_live =
            compile_svg_element_styled(&doc, svg_id, dst, ColorRgba::BLACK, Some(&styles_live));
        let cmds_knock =
            compile_svg_element_styled(&doc, svg_id, dst, ColorRgba::BLACK, Some(&styles_knockout));
        let has_fill_live = cmds_live.iter().any(|c| matches!(c, PaintCmd::FillRect { .. }));
        let has_stroke_live = cmds_live.iter().any(|c| {
            matches!(c, PaintCmd::StrokeRect { color, .. } if *color == expected_light)
        });
        let has_fill_knock = cmds_knock.iter().any(|c| matches!(c, PaintCmd::FillRect { .. }));
        assert!(!has_fill_live, "matched fill: transparent must suppress FillRect");
        assert!(has_stroke_live, "matched stroke must emit expected light-dark(--c) color");
        assert!(has_fill_knock, "knockout without rule must fall back to XML fill");

        let (w, h, rgba_live) = rasterize_svg_element_rgba_styled(
            &doc, svg_id, 22, 22, ColorRgba::BLACK, Some(&styles_live),
        )
        .expect("rgba live");
        let (_, _, rgba_knock) = rasterize_svg_element_rgba_styled(
            &doc, svg_id, 22, 22, ColorRgba::BLACK, Some(&styles_knockout),
        )
        .expect("rgba knock");
        let center_live = px_rgba(&rgba_live, w, 10, 10);
        let center_knock = px_rgba(&rgba_knock, w, 10, 10);
        assert_eq!(center_live[3], 0, "center pixel must be hollow (alpha=0)");
        assert!(center_knock[3] > 200, "knockout center pixel must be filled");
        assert_ne!(center_live, center_knock);
        let mut found_ring_stroke = false;
        for x in 0..w {
            let p = px_rgba(&rgba_live, w, x, 10);
            if p[3] > 0 && p[0].abs_diff(cr) <= 2 && p[1].abs_diff(cg) <= 2 && p[2].abs_diff(cb) <= 2 {
                found_ring_stroke = true;
            }
        }
        assert!(found_ring_stroke && h == 22, "ring pixel must be stroked in --c");

        let scene = layout_document_v2(&doc, &css_live, &env_light);
        assert!(
            !scene.paint_cmds.iter().any(|c| matches!(
                c,
                PaintCmd::FillRect { rect, color, .. }
                    if rect.w <= 22 && rect.h <= 22 && *color == ColorRgba { r: 0x0a, g: 0x61, b: 0x90, a: 255 }
            )),
            "layout_document_v2 must pass cascaded styles to inline svg"
        );
        assert!(
            scene.paint_cmds.iter().any(|c| matches!(
                c,
                PaintCmd::StrokeRect { color, .. } if *color == expected_light
            )),
            "layout_document_v2 must emit stroked svg ring in --c"
        );
    }
}

#[test]
fn law_svg2_precedence_xml_beats_inherited_inline_beats_css_and_zero_stroke_w() {
    let env = MediaEnv::new(1280, 720);
    let html = r##"<!doctype html><html><body>
      <svg id="s1" width="24" height="24" viewBox="0 0 24 24">
        <g style="fill: #0000ff">
          <circle cx="12" cy="12" r="9" fill="#ff0000"/>
        </g>
      </svg>
      <div class="rule">
        <svg id="s2" width="24" height="24" viewBox="0 0 24 24">
          <circle cx="12" cy="12" r="9" style="fill: #00ff00;"/>
        </svg>
      </div>
      <div class="inherit_root">
        <svg id="s3" width="24" height="24" viewBox="0 0 24 24">
          <circle cx="12" cy="12" r="9"/>
        </svg>
      </div>
      <div class="zero_sw">
        <svg id="s4" width="24" height="24" viewBox="0 0 24 24">
          <circle cx="12" cy="12" r="9"/>
        </svg>
      </div>
    </body></html>"##;
    let css = r#"
      .rule circle { fill: #ff0000; }
      .inherit_root { fill: #123456; }
      .zero_sw circle { fill: transparent; stroke: #ff00ff; stroke-width: 0; }
    "#;
    let doc = parse_html5(html);
    let styles = compute_box_styles(&doc, css, &env);
    let dst = RectU32 { x: 0, y: 0, w: 24, h: 24 };

    let s1 = doc.get_element_by_id("s1").expect("s1");
    let (_, _, r1) =
        rasterize_svg_element_rgba_styled(&doc, s1, 24, 24, ColorRgba::BLACK, Some(&styles))
            .expect("r1");
    let c1 = px_rgba(&r1, 24, 12, 12);
    assert_eq!(c1, [255, 0, 0, 255], "XML fill=#ff0000 must beat inherited CSS fill=#0000ff");
    assert_ne!(c1, [0, 0, 255, 255]);

    let s2 = doc.get_element_by_id("s2").expect("s2");
    let (_, _, r2) =
        rasterize_svg_element_rgba_styled(&doc, s2, 24, 24, ColorRgba::BLACK, Some(&styles))
            .expect("r2");
    let c2 = px_rgba(&r2, 24, 12, 12);
    assert_eq!(c2, [0, 255, 0, 255], "inline style fill must beat matched stylesheet rule");

    let s3 = doc.get_element_by_id("s3").expect("s3");
    let (_, _, r3) =
        rasterize_svg_element_rgba_styled(&doc, s3, 24, 24, ColorRgba::BLACK, Some(&styles))
            .expect("r3");
    let c3 = px_rgba(&r3, 24, 12, 12);
    assert_eq!(c3, [0x12, 0x34, 0x56, 255], "root <svg> must inherit ancestor CSS fill");

    let s4 = doc.get_element_by_id("s4").expect("s4");
    let cmds4 = compile_svg_element_styled(&doc, s4, dst, ColorRgba::BLACK, Some(&styles));
    assert!(cmds4.is_empty(), "stroke-width: 0 with transparent fill must emit no commands");
    let (_, _, r4) =
        rasterize_svg_element_rgba_styled(&doc, s4, 24, 24, ColorRgba::BLACK, Some(&styles))
            .expect("r4");
    assert!(r4.iter().all(|&b| b == 0), "stroke-width: 0 with transparent fill must be blank");
}
