//! Counterfactual laws for H18-V2: CSS Overflow 3 vertical `hard_clip` on
//! `height` / `height_pct` / `height_calc` / `max-height` / `max-height_pct` containers.

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::MediaEnv;
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{ColorRgba, PaintCmd, RectU32};
use blindbrowser::html5_tree::parse_html5;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e3779b97f4a7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

fn fill_rects_of_color(cmds: &[PaintCmd], target: ColorRgba) -> Vec<RectU32> {
    cmds.iter()
        .filter_map(|c| match c {
            PaintCmd::FillRect { rect, color, .. } if *color == target => Some(*rect),
            _ => None,
        })
        .collect()
}

fn has_text(cmds: &[PaintCmd], needle: &str) -> bool {
    cmds.iter().any(|c| matches!(c, PaintCmd::TextRun { text, .. } if text.contains(needle)))
}

#[test]
fn law_max_height_px_overflow_clips_vertically_vs_none() {
    let env = MediaEnv::new(1280, 720);
    let mut rng = 0x2026_1220_0018_0001u64;
    let modes = ["auto", "scroll", "hidden", "clip"];
    let child_color = ColorRgba { r: 0xde, g: 0x33, b: 0x55, a: 255 };

    for (i, mode) in modes.iter().enumerate() {
        let max_h = 80 + (splitmix64(&mut rng) % 240) as u32;
        let child_h = max_h.saturating_mul(3);
        let sib_tok = format!("SIB_{i}_{}", splitmix64(&mut rng) & 0xffff);
        let html = format!(
            r#"<!doctype html><html><body style="margin:0">
              <div id="box" style="width:240px;">
                <div style="width:180px;height:{child_h}px;background:#de3355;"></div>
              </div>
              <div id="sib">{sib_tok}</div>
            </body></html>"#
        );
        let doc = parse_html5(&html);
        let box_id = doc.get_element_by_id("box").expect("box");

        let css_bounded = format!("#box {{ overflow: {mode}; height: auto; max-height: {max_h}px; }}");
        let css_unbounded = format!("#box {{ overflow: {mode}; height: auto; max-height: none; }}");

        let s_bounded = layout_document_v2(&doc, &css_bounded, &env);
        let s_unbounded = layout_document_v2(&doc, &css_unbounded, &env);

        let clip_bounded = s_bounded.clip_bounds_of(box_id).expect("bounded clip");
        let clip_unbounded = s_unbounded.clip_bounds_of(box_id).expect("unbounded clip");
        assert!(clip_bounded.h <= max_h, "mode={mode}: clip h {} > max_h {max_h}", clip_bounded.h);
        assert!(clip_bounded.h > 0, "mode={mode}: clip h must be positive");
        assert_ne!(clip_bounded.h, u32::MAX / 2, "mode={mode}: must not fall into narrow_horiz_clip");
        assert_eq!(clip_unbounded.h, u32::MAX / 2, "mode={mode}: unbounded narrow box stays horiz-only");
        assert_ne!(clip_bounded.h, clip_unbounded.h);

        let r_bounded = fill_rects_of_color(&s_bounded.paint_cmds, child_color)[0];
        let r_unbounded = fill_rects_of_color(&s_unbounded.paint_cmds, child_color)[0];
        assert!(r_bounded.h <= max_h, "mode={mode}: painted child h {} > max_h {max_h}", r_bounded.h);
        assert_eq!(r_unbounded.h, child_h, "mode={mode}: unbounded child keeps full height");
        assert_ne!(r_bounded.h, r_unbounded.h);
        assert!(has_text(&s_bounded.paint_cmds, &sib_tok), "sibling must still render");
    }
}

#[test]
fn law_max_height_vh_flex_column_clips_overflowing_items() {
    let mut rng = 0x2026_1220_0018_0002u64;
    let item_color = ColorRgba { r: 0x22, g: 0x88, b: 0xcc, a: 255 };

    for _ in 0..8 {
        let vp_h = 600 + (splitmix64(&mut rng) % 400) as u32;
        let vh_pct = 40 + (splitmix64(&mut rng) % 25) as u32;
        let expected_h = ((f64::from(vp_h) * f64::from(vh_pct)) / 100.0).round() as u32;
        let env = MediaEnv::new(1280, vp_h);
        let footer_tok = format!("EDIT_LINK_{}", splitmix64(&mut rng) & 0xffff);
        let overflow_tok = format!("DEEP_ITEM_{}", splitmix64(&mut rng) & 0xffff);

        let html = format!(
            r#"<!doctype html><html><body style="margin:0">
              <div style="display:flex;flex-direction:column;width:240px;">
                <div id="toc" style="flex:1;min-height:0;overflow:auto scroll;height:auto;">
                  <div style="width:200px;height:{tall}px;background:#2288cc;"></div>
                  <div>{overflow_tok}</div>
                </div>
                <div id="footer" style="height:24px;">{footer_tok}</div>
              </div>
            </body></html>"#,
            tall = expected_h.saturating_add(300)
        );
        let doc = parse_html5(&html);
        let toc_id = doc.get_element_by_id("toc").expect("toc");

        let css_vh = format!("#toc {{ max-height: {vh_pct}vh; }}");
        let css_none = "#toc { max-height: none; }";
        let s_vh = layout_document_v2(&doc, &css_vh, &env);
        let s_none = layout_document_v2(&doc, css_none, &env);

        let clip_vh = s_vh.clip_bounds_of(toc_id).expect("toc clip");
        assert!(clip_vh.h <= expected_h, "clip h {} > {vh_pct}vh ({expected_h}px)", clip_vh.h);
        assert_ne!(clip_vh.h, u32::MAX / 2);

        let r_vh = fill_rects_of_color(&s_vh.paint_cmds, item_color)[0];
        let r_none = fill_rects_of_color(&s_none.paint_cmds, item_color)[0];
        assert!(r_vh.h <= expected_h);
        assert!(r_none.h > expected_h);
        assert_ne!(r_vh.h, r_none.h);
        assert!(!has_text(&s_vh.paint_cmds, &overflow_tok), "overflow text beyond max-height must be clipped");
        assert!(has_text(&s_none.paint_cmds, &overflow_tok));
        assert!(has_text(&s_vh.paint_cmds, &footer_tok));
    }
}

#[test]
fn law_max_height_pct_height_pct_and_height_calc_clip_vertically() {
    let env = MediaEnv::new(1280, 720);
    let mut rng = 0x2026_1220_0018_0003u64;
    let c_fill = ColorRgba { r: 0x33, g: 0xaa, b: 0x66, a: 255 };

    for _ in 0..6 {
        let parent_h = 300 + (splitmix64(&mut rng) % 240) as u32;
        let expected_half = (f64::from(parent_h) * 0.5).round() as u32;
        let expected_calc = expected_half.saturating_sub(20);
        let child_h = parent_h.saturating_mul(2);

        for (prop, exp_h) in [
            ("max-height: 50%;", expected_half),
            ("height: 50%;", expected_half),
            ("height: calc(50% - 20px);", expected_calc),
        ] {
            let html = format!(
                r#"<!doctype html><html><body style="margin:0">
                  <div style="width:300px;height:{parent_h}px;">
                    <div id="target" style="width:200px;{prop}">
                      <div style="width:150px;height:{child_h}px;background:#33aa66;"></div>
                    </div>
                  </div>
                </body></html>"#
            );
            let doc = parse_html5(&html);
            let tid = doc.get_element_by_id("target").expect("target");

            let s_clip = layout_document_v2(&doc, "#target { overflow: auto; }", &env);
            let s_vis = layout_document_v2(&doc, "#target { overflow: visible; }", &env);

            let clip = s_clip.clip_bounds_of(tid).expect("pct/calc clip");
            assert!(clip.h <= exp_h + 1, "prop={prop}: clip h {} > {exp_h}", clip.h);
            assert_ne!(clip.h, u32::MAX / 2, "prop={prop}: must hard-clip vertically");
            assert!(s_vis.clip_bounds_of(tid).is_none(), "prop={prop}: overflow:visible has no clip");

            let r_clip = fill_rects_of_color(&s_clip.paint_cmds, c_fill)[0];
            let r_vis = fill_rects_of_color(&s_vis.paint_cmds, c_fill)[0];
            assert!(r_clip.h <= exp_h + 1, "prop={prop}: rect h {} > {exp_h}", r_clip.h);
            assert_eq!(r_vis.h, child_h);
            assert_ne!(r_clip.h, r_vis.h);
        }
    }
}

#[test]
fn law_max_height_zero_accordion_and_unbounded_clearfix_preserved() {
    let env = MediaEnv::new(1280, 720);
    let mut rng = 0x2026_1220_0018_0004u64;
    let c_tall = ColorRgba { r: 0xaa, g: 0x44, b: 0x11, a: 255 };

    for _ in 0..6 {
        let hidden_tok = format!("ACC_HIDE_{}", splitmix64(&mut rng) & 0xffff);
        let sib_tok = format!("ACC_SIB_{}", splitmix64(&mut rng) & 0xffff);
        let max_h = 90 + (splitmix64(&mut rng) % 120) as u32;
        let tall_h = max_h.saturating_mul(3);

        let html_acc = format!(
            r#"<!doctype html><html><body style="margin:0">
              <div id="acc"><span>{hidden_tok}</span></div>
              <div id="sib"><p>{sib_tok}</p></div>
            </body></html>"#
        );
        let doc_acc = parse_html5(&html_acc);
        let acc_id = doc_acc.get_element_by_id("acc").expect("acc");
        let s_closed = layout_document_v2(&doc_acc, "#acc { max-height: 0; overflow: hidden; }", &env);
        let s_open = layout_document_v2(&doc_acc, "#acc { max-height: 120px; overflow: hidden; }", &env);

        assert_eq!(s_closed.clip_bounds_of(acc_id), Some(RectU32 { x: 0, y: 0, w: 0, h: 0 }));
        assert!(!has_text(&s_closed.paint_cmds, &hidden_tok));
        assert!(has_text(&s_open.paint_cmds, &hidden_tok));
        assert!(has_text(&s_closed.paint_cmds, &sib_tok));
        assert_ne!(s_closed.clip_bounds_of(acc_id), s_open.clip_bounds_of(acc_id));

        let html_cf = format!(
            r#"<!doctype html><html><body style="margin:0">
              <div id="wrap" style="width:280px;overflow:hidden;height:auto;">
                <div style="width:200px;height:{tall_h}px;background:#aa4411;"></div>
              </div>
            </body></html>"#
        );
        let doc_cf = parse_html5(&html_cf);
        let wrap_id = doc_cf.get_element_by_id("wrap").expect("wrap");
        let s_cf = layout_document_v2(&doc_cf, "#wrap { max-height: none; }", &env);
        let s_lim = layout_document_v2(&doc_cf, &format!("#wrap {{ max-height: {max_h}px; }}"), &env);

        assert_eq!(s_cf.clip_bounds_of(wrap_id).map(|r| r.h), Some(u32::MAX / 2));
        assert!(s_lim.clip_bounds_of(wrap_id).is_some_and(|r| r.h <= max_h));
        let r_cf = fill_rects_of_color(&s_cf.paint_cmds, c_tall)[0];
        let r_lim = fill_rects_of_color(&s_lim.paint_cmds, c_tall)[0];
        assert_eq!(r_cf.h, tall_h);
        assert!(r_lim.h <= max_h);
        assert_ne!(r_cf.h, r_lim.h);
    }
}
