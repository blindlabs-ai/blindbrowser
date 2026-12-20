//! Counterfactual laws for H17-L4: CSS Backgrounds 3 per-side border painting,
//! CSS Overflow max-height: 0 zero-height clip, saturating z-index, and vmin/vmax units.

#![forbid(unsafe_code)]

use blindbrowser::css_values::eval_length_px;
use blindbrowser::css_cascade::MediaEnv;
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{ColorRgba, PaintCmd};
use blindbrowser::css_measure::compute_box_styles;
use blindbrowser::html5_tree::parse_html5;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e3779b97f4a7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

#[test]
fn law_per_side_border_emits_strips_not_wireframe_stroke() {
    let env = MediaEnv::new(1280, 720);
    let mut rng = 0x2026_1220_0017_0001u64;

    for _ in 0..12 {
        let lw = ((splitmix64(&mut rng) % 5) + 1) as u32;
        let bw = ((splitmix64(&mut rng) % 5) + 1) as u32;
        let tw = ((splitmix64(&mut rng) % 4) + 1) as u32;
        let rw = ((splitmix64(&mut rng) % 4) + 1) as u32;
        let r = ((splitmix64(&mut rng) % 190) + 30) as u8;
        let g = ((splitmix64(&mut rng) % 190) + 30) as u8;
        let b = ((splitmix64(&mut rng) % 190) + 30) as u8;
        let bc = ColorRgba { r, g, b, a: 255 };

        let css_left = format!(
            "#box {{ width: 120px; height: 40px; border-width: 0; border-style: solid; \
             border-left-width: {lw}px; border-color: rgb({r}, {g}, {b}); }}"
        );
        let css_uniform = format!(
            "#box {{ width: 120px; height: 40px; border: {lw}px solid rgb({r}, {g}, {b}); \
             border-radius: 6px; }}"
        );
        let css_zero = format!(
            "#box {{ width: 120px; height: 40px; border-width: 0; border-style: solid; \
             border-color: rgb({r}, {g}, {b}); }}"
        );
        let css_bottom = format!(
            "#box {{ width: 120px; height: 40px; border-width: 0; border-style: solid; \
             border-bottom-width: {bw}px; border-color: rgb({r}, {g}, {b}); }}"
        );
        let css_two = format!(
            "#box {{ width: 120px; height: 40px; border-width: 0; border-style: solid; \
             border-top-width: {tw}px; border-right-width: {rw}px; border-color: rgb({r}, {g}, {b}); }}"
        );

        let html = r#"<!doctype html><html><body style="margin:0"><div id="box"></div></body></html>"#;
        let doc = parse_html5(html);

        let scene_left = layout_document_v2(&doc, &css_left, &env);
        let left_strokes = scene_left
            .paint_cmds
            .iter()
            .filter(|c| matches!(c, PaintCmd::StrokeRect { color, .. } if *color == bc))
            .count();
        let left_fills: Vec<_> = scene_left
            .paint_cmds
            .iter()
            .filter_map(|c| match c {
                PaintCmd::FillRect { rect, color, radius } if *color == bc => {
                    Some((*rect, *radius))
                }
                _ => None,
            })
            .collect();
        assert_eq!(left_strokes, 0, "border-left-only must emit 0 StrokeRect");
        assert_eq!(left_fills.len(), 1, "border-left-only must emit 1 FillRect strip");
        assert_eq!(left_fills[0].0.w, lw, "left strip width must match border-left-width");
        assert!(left_fills[0].0.h >= 40, "left strip height must cover box height");
        assert_eq!(left_fills[0].1, 0, "per-side strip uses radius 0");

        let scene_uniform = layout_document_v2(&doc, &css_uniform, &env);
        let uniform_strokes: Vec<_> = scene_uniform
            .paint_cmds
            .iter()
            .filter_map(|c| match c {
                PaintCmd::StrokeRect { color, radius, .. } if *color == bc => Some(*radius),
                _ => None,
            })
            .collect();
        assert_eq!(uniform_strokes, vec![6], "uniform border must keep rounded StrokeRect");
        assert_ne!(left_strokes, uniform_strokes.len());

        let scene_zero = layout_document_v2(&doc, &css_zero, &env);
        let zero_border_cmds = scene_zero
            .paint_cmds
            .iter()
            .filter(|c| match c {
                PaintCmd::StrokeRect { color, .. } | PaintCmd::FillRect { color, .. } => {
                    *color == bc
                }
                _ => false,
            })
            .count();
        assert_eq!(zero_border_cmds, 0, "border-width: 0 must emit no border cmds");

        let scene_bottom = layout_document_v2(&doc, &css_bottom, &env);
        let bottom_fills: Vec<_> = scene_bottom
            .paint_cmds
            .iter()
            .filter_map(|c| match c {
                PaintCmd::FillRect { rect, color, .. } if *color == bc => Some(*rect),
                _ => None,
            })
            .collect();
        assert_eq!(bottom_fills.len(), 1, "border-bottom-only must emit 1 FillRect strip");
        assert_eq!(bottom_fills[0].h, bw, "bottom strip height must match border-bottom-width");
        assert!(bottom_fills[0].w >= 120, "bottom strip width must cover box width");
        assert!(bottom_fills[0].y >= 40 - bw, "bottom strip must align to box bottom edge");

        let scene_two = layout_document_v2(&doc, &css_two, &env);
        let two_strokes = scene_two
            .paint_cmds
            .iter()
            .filter(|c| matches!(c, PaintCmd::StrokeRect { color, .. } if *color == bc))
            .count();
        let two_fills = scene_two
            .paint_cmds
            .iter()
            .filter(|c| matches!(c, PaintCmd::FillRect { color, .. } if *color == bc))
            .count();
        assert_eq!(two_strokes, 0, "asymmetric 2-side border must emit 0 StrokeRect");
        assert_eq!(two_fills, 2, "asymmetric 2-side border must emit 2 FillRect strips");
    }
}

#[test]
fn law_max_height_zero_overflow_hidden_clips_children() {
    let env = MediaEnv::new(1280, 720);
    let mut rng = 0x2026_1220_0017_0002u64;

    for i in 0..8 {
        let token_hidden = format!("HIDDEN_TEXT_{}", splitmix64(&mut rng) & 0xffff);
        let token_open = format!("VISIBLE_TEXT_{i}_{}", splitmix64(&mut rng) & 0xffff);
        let html = format!(
            r#"<!doctype html><html><body style="margin:0">
              <div id="acc" style="background: rgb(255,0,0);">
                <span>{token_hidden}</span>
              </div>
              <div id="sibling"><p>{token_open}</p></div>
            </body></html>"#
        );
        let doc = parse_html5(&html);

        let css_collapsed = "#acc { max-height: 0; overflow: hidden; }";
        let css_expanded = "#acc { max-height: 100px; overflow: hidden; }";

        let scene_collapsed = layout_document_v2(&doc, css_collapsed, &env);
        let scene_expanded = layout_document_v2(&doc, css_expanded, &env);

        let has_hidden_collapsed = scene_collapsed.paint_cmds.iter().any(|c| {
            matches!(c, PaintCmd::TextRun { text, .. } if text.contains(&token_hidden))
        });
        let has_hidden_expanded = scene_expanded.paint_cmds.iter().any(|c| {
            matches!(c, PaintCmd::TextRun { text, .. } if text.contains(&token_hidden))
        });
        let has_sibling_collapsed = scene_collapsed.paint_cmds.iter().any(|c| {
            matches!(c, PaintCmd::TextRun { text, .. } if text.contains(&token_open))
        });
        assert!(!has_hidden_collapsed, "max-height: 0; overflow: hidden must clip child text");
        assert!(has_hidden_expanded, "max-height: 100px; overflow: hidden must render child text");
        assert_ne!(has_hidden_collapsed, has_hidden_expanded);
        assert!(has_sibling_collapsed, "sibling section must still render");
    }
}

#[test]
fn law_z_index_saturates_wide_integers_and_rejects_bogus() {
    let env = MediaEnv::new(1280, 720);
    let mut rng = 0x2026_1220_0017_0003u64;

    let html = r#"<!doctype html><html><body>
      <div id="pos_wide"></div>
      <div id="neg_wide"></div>
      <div id="pos_huge"></div>
      <div id="neg_huge"></div>
      <div id="calc_wide"></div>
      <div id="bogus"></div>
      <div id="frac"></div>
      <div id="in_range"></div>
    </body></html>"#;
    let doc = parse_html5(html);

    for _ in 0..8 {
        let z_ok = (splitmix64(&mut rng) as i32).wrapping_div(2);
        let css = format!(
            r#"
            #pos_wide {{ position: fixed; z-index: 9999999999; }}
            #neg_wide {{ position: fixed; z-index: -9999999999; }}
            #pos_huge {{ position: fixed; z-index: 999999999999999999999999999999999999999999999; }}
            #neg_huge {{ position: fixed; z-index: -999999999999999999999999999999999999999999999; }}
            #calc_wide {{ position: fixed; z-index: calc(9999999999 + 5); }}
            #bogus {{ position: fixed; z-index: bogus; }}
            #frac {{ position: fixed; z-index: 1.5; }}
            #in_range {{ position: fixed; z-index: {z_ok}; }}
            "#
        );
        let styles = compute_box_styles(&doc, &css, &env);
        let get = |id: &str| &styles[doc.get_element_by_id(id).expect(id)];

        assert_eq!(get("pos_wide").z_index, i32::MAX);
        assert!(!get("pos_wide").z_index_auto);
        assert_eq!(get("neg_wide").z_index, i32::MIN);
        assert!(!get("neg_wide").z_index_auto);
        assert_eq!(get("pos_huge").z_index, i32::MAX);
        assert!(!get("pos_huge").z_index_auto);
        assert_eq!(get("neg_huge").z_index, i32::MIN);
        assert!(!get("neg_huge").z_index_auto);
        assert_eq!(get("calc_wide").z_index, i32::MAX);
        assert!(!get("calc_wide").z_index_auto);

        assert_eq!(get("bogus").z_index, 0);
        assert!(get("bogus").z_index_auto);
        assert_ne!(get("pos_wide").z_index_auto, get("bogus").z_index_auto);
        assert_ne!(get("pos_wide").z_index, get("bogus").z_index);

        assert_eq!(get("frac").z_index, 0);
        assert!(get("frac").z_index_auto);

        assert_eq!(get("in_range").z_index, z_ok);
        assert!(!get("in_range").z_index_auto);
    }
}

#[test]
fn law_vmin_vmax_and_sci_notation_follow_viewport_extrema() {
    let mut rng = 0x2026_1220_0017_0004u64;
    let html = r#"<!doctype html><html><body><div id="vp"></div></body></html>"#;
    let doc = parse_html5(html);

    for _ in 0..16 {
        let vp_w = 320 + (splitmix64(&mut rng) % 1600) as u32;
        let mut vp_h = 320 + (splitmix64(&mut rng) % 1600) as u32;
        if vp_w.abs_diff(vp_h) < 20 {
            vp_h = vp_h.saturating_add(120);
        }
        let env = MediaEnv::new(vp_w, vp_h);
        let vmin_10 = (f64::from(vp_w.min(vp_h)) * 0.1).round() as i32;
        let vmax_10 = (f64::from(vp_w.max(vp_h)) * 0.1).round() as i32;
        let vmax_1e2 = (f64::from(vp_w.max(vp_h)) * 1.0).round() as i32;

        let got_vmin = eval_length_px("10vmin", 0, 16, &env).expect("10vmin");
        let got_vmax = eval_length_px("10vmax", 0, 16, &env).expect("10vmax");
        let got_sci = eval_length_px("1e2vmax", 0, 16, &env).expect("1e2vmax");
        let got_calc_sci = eval_length_px("calc(1e2vmax + 0px)", 0, 16, &env).expect("calc sci");
        let got_em = eval_length_px("calc(2em + 10vmin)", 0, 16, &env).expect("calc em+vmin");

        assert_eq!(got_vmin, vmin_10);
        assert_eq!(got_vmax, vmax_10);
        assert_ne!(got_vmin, got_vmax, "vmin != vmax whenever vp_w != vp_h");
        assert_eq!(got_sci, vmax_1e2);
        assert_eq!(got_calc_sci, vmax_1e2);
        assert_eq!(got_em, 32 + vmin_10);

        let css = "#vp { width: 10vmin; height: 10vmax; }";
        let styles = compute_box_styles(&doc, css, &env);
        let vp_st = &styles[doc.get_element_by_id("vp").expect("vp")];
        assert_eq!(vp_st.width, Some(vmin_10.max(0) as u32));
        assert_eq!(vp_st.height, Some(vmax_10.max(0) as u32));
    }
}
