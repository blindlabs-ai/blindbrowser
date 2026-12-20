//! Counterfactual laws for Wave H21 Lane W2:
//! CSS Grid `0fr` track sizing, non-quadratic `fr` PerformLayout sizing,
//! and `overflow: hidden` zero-height / grid-bounded vertical clipping.

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::{GridTrack, MediaEnv};
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{ColorRgba, PaintCmd, RectU32};
use blindbrowser::css_measure::resolve_grid_tracks;
use blindbrowser::html5_tree::parse_html5;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e3779b97f4a7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
    z ^ (z >> 31)
}

fn text_run_count(cmds: &[PaintCmd]) -> usize {
    cmds.iter().filter(|c| matches!(c, PaintCmd::TextRun { .. })).count()
}

fn has_text(cmds: &[PaintCmd], needle: &str) -> bool {
    cmds.iter().any(|c| matches!(c, PaintCmd::TextRun { text, .. } if text.contains(needle)))
}

fn fill_rects_of_color(cmds: &[PaintCmd], target: ColorRgba) -> Vec<RectU32> {
    cmds.iter()
        .filter_map(|c| match c {
            PaintCmd::FillRect { rect, color, .. } if *color == target => Some(*rect),
            _ => None,
        })
        .collect()
}

#[test]
fn law_0fr_accordion_collapses_to_zero_and_clips_links() {
    let env = MediaEnv::new(320, 120);
    let mk_html = |rows: &str| {
        format!(
            r##"<!doctype html><html><body style="margin:0;font:16px sans-serif">
              <div style="width:240px">
                <div id="ha">Header A</div>
                <div id="grid" style="display:grid;grid-template-rows:{rows}">
                  <div id="inner" style="overflow:hidden">
                    <a href="#1" style="display:block">HiddenLink1</a>
                    <a href="#2" style="display:block">HiddenLink2</a>
                  </div>
                </div>
                <div id="hb">Header B</div>
              </div>
            </body></html>"##
        )
    };

    let d_0fr = parse_html5(&mk_html("0fr"));
    let d_0px = parse_html5(&mk_html("0px"));
    let d_1fr = parse_html5(&mk_html("1fr"));

    let s_0fr = layout_document_v2(&d_0fr, "", &env);
    let s_0px = layout_document_v2(&d_0px, "", &env);
    let s_1fr = layout_document_v2(&d_1fr, "", &env);

    assert_eq!(text_run_count(&s_0fr.paint_cmds), 2, "0fr accordion must clip hidden links");
    assert!(!has_text(&s_0fr.paint_cmds, "HiddenLink1"));
    assert!(!has_text(&s_0fr.paint_cmds, "HiddenLink2"));
    assert!(has_text(&s_0fr.paint_cmds, "Header A"));
    assert!(has_text(&s_0fr.paint_cmds, "Header B"));

    assert_eq!(text_run_count(&s_0px.paint_cmds), 2, "0px track must clip hidden links");
    assert!(!has_text(&s_0px.paint_cmds, "HiddenLink1"));
    assert_eq!(
        s_0fr.clip_bounds_of(d_0fr.get_element_by_id("inner").unwrap()),
        Some(RectU32 { x: 0, y: 0, w: 0, h: 0 })
    );

    let g_0fr = s_0fr.signed_bounds_of(d_0fr.get_element_by_id("grid").unwrap()).unwrap();
    let i_0fr = s_0fr.signed_bounds_of(d_0fr.get_element_by_id("inner").unwrap()).unwrap();
    let ha_0fr = s_0fr.signed_bounds_of(d_0fr.get_element_by_id("ha").unwrap()).unwrap();
    let hb_0fr = s_0fr.signed_bounds_of(d_0fr.get_element_by_id("hb").unwrap()).unwrap();
    let hb_0px = s_0px.signed_bounds_of(d_0px.get_element_by_id("hb").unwrap()).unwrap();
    assert_eq!(g_0fr.3.round() as u32, 0, "0fr grid container height must be 0");
    assert_eq!(i_0fr.3.round() as u32, 0, "0fr inner child height must be 0");
    assert_eq!(hb_0fr.1.round() as i32, hb_0px.1.round() as i32, "0fr Header B y must match 0px");
    assert_eq!(
        hb_0fr.1.round() as i32,
        (ha_0fr.1 + ha_0fr.3).round() as i32,
        "0fr must introduce 0px vertical drift before Header B"
    );

    assert_eq!(text_run_count(&s_1fr.paint_cmds), 4, "1fr counterfactual must paint hidden links");
    assert!(has_text(&s_1fr.paint_cmds, "HiddenLink1"));
    let hb_1fr = s_1fr.signed_bounds_of(d_1fr.get_element_by_id("hb").unwrap()).unwrap();
    assert_ne!(text_run_count(&s_0fr.paint_cmds), text_run_count(&s_1fr.paint_cmds));
    assert!(hb_1fr.1 > hb_0fr.1);
}

#[test]
fn law_0fr_tall_500px_child_and_mixed_tracks_zero_drift() {
    let env = MediaEnv::new(400, 640);
    let mut links = String::new();
    for i in 0..25 {
        links.push_str(&format!(
            r##"<a href="#{i}" style="display:block;height:20px;line-height:20px">Item{i}</a>"##
        ));
    }
    let html_tall = format!(
        r#"<!doctype html><html><body style="margin:0;font:16px sans-serif">
          <div style="width:240px">
            <div style="height:20px;line-height:20px">Header A</div>
            <div id="grid" style="display:grid;grid-template-rows:0fr">
              <div id="inner" style="overflow:hidden">{links}</div>
            </div>
            <div id="hb" style="height:20px;line-height:20px">Header B</div>
          </div>
        </body></html>"#
    );
    let d_tall = parse_html5(&html_tall);
    let s_tall = layout_document_v2(&d_tall, "", &env);
    let g = s_tall.signed_bounds_of(d_tall.get_element_by_id("grid").unwrap()).unwrap();
    let hb = s_tall.signed_bounds_of(d_tall.get_element_by_id("hb").unwrap()).unwrap();
    assert_eq!(g.3.round() as u32, 0, "500px child under 0fr must collapse to 0px");
    assert_eq!(hb.1.round() as i32, 20, "Header B must stay at y=20 with 0px drift");
    assert_eq!(text_run_count(&s_tall.paint_cmds), 2);
    assert!(!has_text(&s_tall.paint_cmds, "Item0"));

    let html_pair = r#"<!doctype html><html><body style="margin:0">
      <div id="g" style="display:grid;grid-template-rows:0fr 1fr;width:200px">
        <div id="r0" style="overflow:hidden"><div style="height:90px"></div></div>
        <div id="r1" style="height:60px"></div>
      </div>
      <div id="mm" style="display:grid;grid-template-rows:minmax(12px,0fr);width:200px">
        <div id="mm0" style="overflow:hidden"><div style="height:90px"></div></div>
      </div>
    </body></html>"#;
    let d_pair = parse_html5(html_pair);
    let s_pair = layout_document_v2(&d_pair, "", &env);
    let r0 = s_pair.signed_bounds_of(d_pair.get_element_by_id("r0").unwrap()).unwrap();
    let r1 = s_pair.signed_bounds_of(d_pair.get_element_by_id("r1").unwrap()).unwrap();
    let mm0 = s_pair.signed_bounds_of(d_pair.get_element_by_id("mm0").unwrap()).unwrap();
    assert_eq!(r0.3.round() as u32, 0);
    assert_eq!(r1.3.round() as u32, 60);
    assert_eq!(r1.1.round() as i32, 0);
    assert_eq!(mm0.3.round() as u32, 12);

    assert_eq!(resolve_grid_tracks(&[GridTrack::Fr(0)], 200, 0), vec![0]);
    assert_eq!(resolve_grid_tracks(&[GridTrack::Fr(0), GridTrack::Px(50)], 200, 0), vec![0, 50]);
    assert_eq!(resolve_grid_tracks(&[GridTrack::Fr(0), GridTrack::Fr(100)], 200, 0), vec![0, 200]);
    assert_eq!(resolve_grid_tracks(&[GridTrack::MinMaxFr(12, 0)], 200, 0), vec![12]);
}

#[test]
fn law_fractional_fr_lt_one_avoids_quadratic_perform_layout_shrinkage() {
    let env = MediaEnv::new(600, 720);
    let mut rng = 0x2026_1220_0021_0002u64;

    for i in 0..10 {
        let fr_hundredths = if i == 0 {
            10u32
        } else {
            10 + (splitmix64(&mut rng) % 80) as u32
        };
        let f = fr_hundredths as f64 / 100.0;
        let child_base_h = if i == 0 {
            500u32
        } else {
            200 + (splitmix64(&mut rng) % 400) as u32
        };
        let expected_h = (f * f64::from(child_base_h)).round() as u32;
        let quad_h = (f * f * f64::from(child_base_h)).round() as u32;

        let html = format!(
            r#"<!doctype html><html><body style="margin:0">
              <div id="grid" style="display:grid;grid-template-rows:{f:.2}fr;width:240px">
                <div id="child" style="overflow:hidden"><div style="height:{child_base_h}px"></div></div>
              </div>
            </body></html>"#
        );
        let doc = parse_html5(&html);
        let scene = layout_document_v2(&doc, "", &env);
        let gb = scene.signed_bounds_of(doc.get_element_by_id("grid").unwrap()).unwrap();
        let cb = scene.signed_bounds_of(doc.get_element_by_id("child").unwrap()).unwrap();
        assert_eq!(gb.3.round() as u32, expected_h, "f={f:.2} H={child_base_h} container h");
        assert_eq!(
            cb.3.round() as u32,
            gb.3.round() as u32,
            "f={f:.2} H={child_base_h}: child must match container (no fr^2 shrinkage)"
        );
        assert_ne!(cb.3.round() as u32, quad_h, "must not collapse to fr^2 * H");
    }

    let html_def = r#"<!doctype html><html><body style="margin:0">
      <div id="grid" style="display:grid;height:200px;grid-template-rows:0.1fr;width:240px">
        <div id="child" style="overflow:hidden"><div style="height:500px"></div></div>
      </div>
    </body></html>"#;
    let d_def = parse_html5(html_def);
    let s_def = layout_document_v2(&d_def, "", &env);
    let gb_def = s_def.signed_bounds_of(d_def.get_element_by_id("grid").unwrap()).unwrap();
    let cb_def = s_def.signed_bounds_of(d_def.get_element_by_id("child").unwrap()).unwrap();
    assert_eq!(gb_def.3.round() as u32, 200);
    assert_eq!(cb_def.3.round() as u32, 20);
    assert_ne!(gb_def.3.round() as u32, cb_def.3.round() as u32);
}

#[test]
fn law_grid_bounded_nonzero_overflow_clips_and_preserves_unbounded_clearfix() {
    let env = MediaEnv::new(800, 720);
    let tall_color = ColorRgba { r: 0x11, g: 0x77, b: 0xcc, a: 255 };
    let html_grid = r##"<!doctype html><html><body style="margin:0;font:16px sans-serif">
      <div style="display:grid;grid-template-rows:20px;width:240px">
        <div id="cell" style="overflow:hidden">
          <div style="width:180px;height:500px;background:#1177cc"></div>
          <div id="deep">DeepHiddenText</div>
        </div>
      </div>
    </body></html>"##;
    let d_grid = parse_html5(html_grid);
    let s_grid = layout_document_v2(&d_grid, "", &env);
    let cell_id = d_grid.get_element_by_id("cell").unwrap();
    let clip = s_grid.clip_bounds_of(cell_id).expect("grid-bounded cell clip");
    assert_eq!(clip.h, 20);
    assert_ne!(clip.h, u32::MAX / 2);
    let painted = fill_rects_of_color(&s_grid.paint_cmds, tall_color)[0];
    assert!(painted.h <= 20, "painted rect h {} must clip to 20px row", painted.h);
    assert!(!has_text(&s_grid.paint_cmds, "DeepHiddenText"));

    let html_cf = r##"<!doctype html><html><body style="margin:0">
      <div id="wrap" style="width:280px;overflow:hidden;height:auto">
        <div style="width:200px;height:240px;background:#1177cc"></div>
      </div>
    </body></html>"##;
    let d_cf = parse_html5(html_cf);
    let s_cf = layout_document_v2(&d_cf, "#wrap { max-height: none; }", &env);
    assert_eq!(
        s_cf.clip_bounds_of(d_cf.get_element_by_id("wrap").unwrap()).map(|r| r.h),
        Some(u32::MAX / 2),
        "unbounded narrow clearfix must retain horiz-only clip"
    );
}
