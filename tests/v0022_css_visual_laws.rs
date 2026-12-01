//! Counterfactual visual laws for CSS3 opacity, CSS 2.1 visibility inheritance,
//! signed CSS3 transform translation/culling, and SVG <use>/<g transform> rasterization.

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::MediaEnv;
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{ColorRgba, PaintCmd, RectU32};
use blindbrowser::html5_tree::parse_html5;
use blindbrowser::svg_canvas::compile_svg_element;

fn count_fill_color(cmds: &[PaintCmd], target: ColorRgba) -> usize {
    cmds.iter()
        .filter(|c| matches!(c, PaintCmd::FillRect { color, .. } if *color == target))
        .count()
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
    cmds.iter()
        .any(|c| matches!(c, PaintCmd::TextRun { text, .. } if text.contains(needle)))
}

#[test]
fn opacity_zero_and_fractional_subtree_alpha_scaling() {
    let html = r#"<!doctype html><html><body>
      <div id="op0" style="width:120px;height:40px;opacity:0;background:#112233;">
        <span style="color:#aa0000;">Hidden by opacity</span>
        <table><tr><td style="border:1px solid #223344;">Cell</td></tr></table>
      </div>
      <div id="after" style="width:120px;height:20px;background:#00aa44;">After</div>
      <div id="op50" style="width:100px;height:30px;opacity:0.5;background:#ff0000;
        border:1px solid #00ff00;">
        <div id="op25" style="width:60px;height:20px;opacity:50%;background:#0000ff;
          color:#ffffff;">Half</div>
      </div>
      <div id="op_pct" style="width:50px;height:10px;opacity:-0.5;background:#abcdef;">Neg</div>
      <div id="op_hi" style="width:50px;height:10px;opacity:2.5;background:#123456;">Hi</div>
    </body></html>"#;

    let env = MediaEnv::new(800, 600);
    let doc = parse_html5(html);
    let scene_op0 = layout_document_v2(&doc, "", &env);
    let scene_op1 = layout_document_v2(&doc, "#op0 { opacity: 1 !important; }", &env);

    // Zero-Opacity Conservation Law: opacity: 0 emits ZERO cmds for its entire subtree.
    let c112233 = ColorRgba { r: 0x11, g: 0x22, b: 0x33, a: 255 };
    assert_eq!(count_fill_color(&scene_op0.paint_cmds, c112233), 0);
    assert!(!has_text(&scene_op0.paint_cmds, "Hidden by opacity"));
    assert!(!has_text(&scene_op0.paint_cmds, "Cell"));
    assert_eq!(count_fill_color(&scene_op1.paint_cmds, c112233), 1);
    assert_ne!(scene_op0.paint_cmds, scene_op1.paint_cmds);

    // Layout geometry of #op0 is preserved so #after does not shift.
    let after_id = doc.get_element_by_id("after").expect("after");
    assert_eq!(
        scene_op0.bounds_of(after_id).map(|b| b.1),
        scene_op1.bounds_of(after_id).map(|b| b.1),
    );

    // Fractional opacity scales alpha and multiplies down the subtree (0.5 * 0.5 = 0.25).
    let r_half = ColorRgba { r: 0xff, g: 0x00, b: 0x00, a: 128 };
    let g_half = ColorRgba { r: 0x00, g: 0xff, b: 0x00, a: 128 };
    let b_qtr = ColorRgba { r: 0x00, g: 0x00, b: 0xff, a: 64 };
    let w_qtr = ColorRgba { r: 0xff, g: 0xff, b: 0xff, a: 64 };
    assert_eq!(count_fill_color(&scene_op0.paint_cmds, r_half), 1);
    assert!(scene_op0.paint_cmds.iter().any(
        |c| matches!(c, PaintCmd::StrokeRect { color, .. } if *color == g_half)
    ));
    assert_eq!(count_fill_color(&scene_op0.paint_cmds, b_qtr), 1);
    assert!(scene_op0.paint_cmds.iter().any(
        |c| matches!(c, PaintCmd::TextRun { text, color, .. } if text == "Half" && *color == w_qtr)
    ));

    // Explicit bounds without clamping: negative -> 0 (0 cmds), > 1.0 -> 1.0 (a=255).
    assert_eq!(
        count_fill_color(&scene_op0.paint_cmds, ColorRgba { r: 0xab, g: 0xcd, b: 0xef, a: 255 }),
        0,
    );
    assert_eq!(
        count_fill_color(&scene_op0.paint_cmds, ColorRgba { r: 0x12, g: 0x34, b: 0x56, a: 255 }),
        1,
    );
}

#[test]
fn visibility_hidden_preserves_box_geometry_and_allows_visible_descendant() {
    let html = r#"<!doctype html><html><body>
      <div id="hid" style="width:240px;height:80px;visibility:hidden;background:#222222;">
        <div id="inh" style="width:100px;height:20px;background:#333333;">HiddenChild</div>
        <div id="vis" style="width:100px;height:20px;visibility:visible;
          background:#44aa88;color:#ffffff;">VisibleChild</div>
      </div>
      <div id="sib" style="width:240px;height:30px;background:#556677;">Sibling</div>
    </body></html>"#;

    let env = MediaEnv::new(800, 600);
    let doc = parse_html5(html);
    let scene_hid = layout_document_v2(&doc, "", &env);
    let scene_vis = layout_document_v2(&doc, "#hid { visibility: visible !important; }", &env);
    let scene_all_hid = layout_document_v2(&doc, "#vis { visibility: hidden !important; }", &env);

    // Self (#222222) and inherited child (#333333 + "HiddenChild") emit ZERO cmds when hidden.
    assert_eq!(
        count_fill_color(&scene_hid.paint_cmds, ColorRgba { r: 0x22, g: 0x22, b: 0x22, a: 255 }),
        0,
    );
    assert_eq!(
        count_fill_color(&scene_hid.paint_cmds, ColorRgba { r: 0x33, g: 0x33, b: 0x33, a: 255 }),
        0,
    );
    assert!(!has_text(&scene_hid.paint_cmds, "HiddenChild"));

    // Descendant with visibility: visible still paints cleanly.
    assert_eq!(
        count_fill_color(&scene_hid.paint_cmds, ColorRgba { r: 0x44, g: 0xaa, b: 0x88, a: 255 }),
        1,
    );
    assert!(has_text(&scene_hid.paint_cmds, "VisibleChild"));
    assert_ne!(scene_hid.paint_cmds, scene_vis.paint_cmds);
    assert_ne!(scene_hid.paint_cmds, scene_all_hid.paint_cmds);

    // Box geometry is preserved: #sib starts at y=80 in both hidden and visible cases.
    let sib_id = doc.get_element_by_id("sib").expect("sib");
    assert_eq!(scene_hid.bounds_of(sib_id).map(|b| b.1), Some(80));
    assert_eq!(scene_hid.bounds_of(sib_id), scene_vis.bounds_of(sib_id));
}

#[test]
fn closed_drawer_scrim_and_ripple_overlays_emit_zero_paint_cmds() {
    let html = r#"<!doctype html><html><body>
      <div id="drawer" class="app-drawer">
        <div id="scrim" class="scrim"></div>
        <div id="contentContainer" class="drawer-panel">
          <div class="drawer-item">Guide</div>
        </div>
      </div>
      <div id="signin-btn" class="btn">
        <div id="ripple" class="touch-fill"></div>
        <span>Sign in</span>
      </div>
    </body></html>"#;
    let css = r#"
      .app-drawer { position: fixed; top: 0; right: 0; bottom: 0; left: 0; visibility: hidden; }
      .app-drawer[opened] { visibility: visible; }
      .scrim {
        position: absolute; top: 0; right: 0; bottom: 0; left: 0;
        opacity: 0; background: rgba(0,0,0,0.5);
      }
      .app-drawer[opened] .scrim { opacity: 1; }
      .drawer-panel {
        position: absolute; top: 0; bottom: 0; left: 0; width: 240px;
        background: #fefefe; transform: translate3d(-100%, 0, 0);
      }
      .app-drawer[opened] .drawer-panel { transform: translateZ(0); }
      .btn { position: relative; width: 100px; height: 40px; color: #065fd4; }
      .touch-fill {
        position: absolute; top: 0; right: 0; bottom: 0; left: 0;
        opacity: 0; background: #000000;
      }
    "#;

    let env = MediaEnv::new(1280, 720);
    let doc_closed = parse_html5(html);
    let scene_closed = layout_document_v2(&doc_closed, css, &env);

    // Closed drawer scrim, 240px white drawer panel, and opacity:0 ripple emit ZERO PaintCmds.
    let scrim_c = ColorRgba { r: 0, g: 0, b: 0, a: 128 };
    let panel_c = ColorRgba { r: 0xfe, g: 0xfe, b: 0xfe, a: 255 };
    let ripple_c = ColorRgba { r: 0, g: 0, b: 0, a: 255 };
    assert_eq!(count_fill_color(&scene_closed.paint_cmds, scrim_c), 0);
    assert_eq!(count_fill_color(&scene_closed.paint_cmds, panel_c), 0);
    assert_eq!(count_fill_color(&scene_closed.paint_cmds, ripple_c), 0);
    assert!(!has_text(&scene_closed.paint_cmds, "Guide"));
    assert!(has_text(&scene_closed.paint_cmds, "Sign in"));

    // Counterfactual: opening drawer + turning ripple opacity to 1 paints scrim, panel, and box.
    let mut doc_open = parse_html5(html);
    let drawer = doc_open.get_element_by_id("drawer").expect("drawer");
    let _ = doc_open.set_attr(drawer, "opened", "");
    let scene_open = layout_document_v2(
        &doc_open,
        &format!("{css}\n.touch-fill {{ opacity: 1 !important; }}"),
        &env,
    );
    assert_eq!(count_fill_color(&scene_open.paint_cmds, scrim_c), 1);
    assert_eq!(count_fill_color(&scene_open.paint_cmds, panel_c), 1);
    assert_eq!(count_fill_color(&scene_open.paint_cmds, ripple_c), 1);
    assert_ne!(scene_closed.paint_cmds, scene_open.paint_cmds);
}

#[test]
fn transform_translate_signed_negative_culling_and_subtree_propagation() {
    let html = r#"<!doctype html><html><body>
      <div id="off" style="width:240px;height:60px;transform:translate3d(-100%,0,0);
        background:#aa1122;">
        <div id="off_kid" style="width:80px;height:20px;background:#bb2233;">Gone</div>
      </div>
      <div id="partial" style="width:200px;height:40px;margin-left:50px;
        transform:translateX(-100px);background:#2244aa;">
        <div id="part_kid" style="width:80px;height:20px;margin-left:120px;
          background:#ffcc00;"></div>
      </div>
      <div id="multi" style="width:100px;height:30px;
        transform:translateX(20px) translateY(15px);background:#11aa55;"></div>
    </body></html>"#;

    let env = MediaEnv::new(800, 600);
    let doc = parse_html5(html);
    let scene_tf = layout_document_v2(&doc, "", &env);
    let scene_none = layout_document_v2(
        &doc,
        "#off, #partial, #multi { transform: none !important; }",
        &env,
    );

    // -100% of 240px shifts completely off-screen left -> ZERO cmds for #off and #off_kid.
    let off_c = ColorRgba { r: 0xaa, g: 0x11, b: 0x22, a: 255 };
    let kid_off_c = ColorRgba { r: 0xbb, g: 0x22, b: 0x33, a: 255 };
    assert_eq!(count_fill_color(&scene_tf.paint_cmds, off_c), 0);
    assert_eq!(count_fill_color(&scene_tf.paint_cmds, kid_off_c), 0);
    assert_eq!(count_fill_color(&scene_none.paint_cmds, off_c), 1);
    assert_ne!(scene_tf.paint_cmds, scene_none.paint_cmds);

    // Partial negative offset: box at x=50, w=200 shifted -100 -> [-50, 150) -> (0, 60, 150, 40).
    let part_rects = fill_rects_of_color(
        &scene_tf.paint_cmds,
        ColorRgba { r: 0x22, g: 0x44, b: 0xaa, a: 255 },
    );
    assert_eq!(part_rects, vec![RectU32 { x: 0, y: 60, w: 150, h: 40 }]);
    // Child at flow x=50+120=170 shifted by parent -100 lands at x=70 (not snapped to 0!).
    let kid_rects = fill_rects_of_color(
        &scene_tf.paint_cmds,
        ColorRgba { r: 0xff, g: 0xcc, b: 0x00, a: 255 },
    );
    assert_eq!(kid_rects, vec![RectU32 { x: 70, y: 60, w: 80, h: 20 }]);

    // Multi-function transform list: translateX(20px) translateY(15px).
    let multi_c = ColorRgba { r: 0x11, g: 0xaa, b: 0x55, a: 255 };
    let multi_rects = fill_rects_of_color(&scene_tf.paint_cmds, multi_c);
    let multi_none = fill_rects_of_color(&scene_none.paint_cmds, multi_c);
    assert_eq!(multi_rects[0].x, multi_none[0].x + 20);
    assert_eq!(multi_rects[0].y, multi_none[0].y + 15);
}

#[test]
fn zero_size_negative_offset_wrapper_and_fixed_relative_geometric_cliffs() {
    // 1. Zero-width/height negative-offset anchor wrapper must NOT cull visible children.
    let html_zero = r#"<!doctype html><html><body>
      <div id="wrap" style="position:relative;left:-10px;width:0px;height:20px;">
        <div id="vis_kid" style="width:200px;height:20px;background:#ee5522;">Visible</div>
      </div>
      <div id="wrap_tf" style="width:100px;height:0px;transform:translateY(-8px);">
        <div id="vis_kid2" style="width:120px;height:30px;background:#2299dd;">Shown</div>
      </div>
    </body></html>"#;
    let env = MediaEnv::new(800, 600);
    let doc_z = parse_html5(html_zero);
    let scene_z = layout_document_v2(&doc_z, "", &env);
    let c_kid = ColorRgba { r: 0xee, g: 0x55, b: 0x22, a: 255 };
    let c_kid2 = ColorRgba { r: 0x22, g: 0x99, b: 0xdd, a: 255 };
    assert_eq!(
        fill_rects_of_color(&scene_z.paint_cmds, c_kid),
        vec![RectU32 { x: 0, y: 0, w: 190, h: 20 }],
    );
    assert_eq!(
        fill_rects_of_color(&scene_z.paint_cmds, c_kid2),
        vec![RectU32 { x: 0, y: 12, w: 120, h: 30 }],
    );

    // 2. PositionV2::Fixed ignores non-transform negative absolute ancestor offset,
    //    but obeys a transformed ancestor containing block.
    let html_fix = r#"<!doctype html><html><body>
      <div id="abs_anc" style="position:absolute;left:-50px;top:-20px;width:200px;height:100px;">
        <div id="fix_ok" style="position:fixed;left:15px;top:25px;width:80px;height:30px;
          background:#10b981;">FixedOK</div>
      </div>
      <div id="tf_anc" style="position:absolute;left:100px;top:10px;width:200px;height:100px;
        transform:translateX(-40px);">
        <div id="fix_tf" style="position:fixed;left:15px;top:25px;width:80px;height:30px;
          background:#6366f1;">FixedTF</div>
      </div>
    </body></html>"#;
    let doc_f = parse_html5(html_fix);
    let scene_f = layout_document_v2(&doc_f, "", &env);
    let scene_f_no_tf = layout_document_v2(
        &doc_f,
        "#tf_anc { transform: none !important; }",
        &env,
    );
    let c_fix_ok = ColorRgba { r: 0x10, g: 0xb9, b: 0x81, a: 255 };
    let c_fix_tf = ColorRgba { r: 0x63, g: 0x66, b: 0xf1, a: 255 };
    assert_eq!(
        fill_rects_of_color(&scene_f.paint_cmds, c_fix_ok),
        vec![RectU32 { x: 15, y: 25, w: 80, h: 30 }],
    );
    // Inside transformed ancestor at (100 - 40 = 60, 10), left:15 top:25 -> (75, 35).
    assert_eq!(
        fill_rects_of_color(&scene_f.paint_cmds, c_fix_tf),
        vec![RectU32 { x: 75, y: 35, w: 80, h: 30 }],
    );
    // Without transform on #tf_anc, #fix_tf snaps back to viewport (15, 25).
    assert_eq!(
        fill_rects_of_color(&scene_f_no_tf.paint_cmds, c_fix_tf),
        vec![RectU32 { x: 15, y: 25, w: 80, h: 30 }],
    );

    // 3. PositionV2::Relative negative left/top folds into signed offset without saturating to 0.
    let html_rel = r#"<!doctype html><html><body>
      <div id="rel_part" style="position:relative;margin-left:10px;left:-30px;top:-15px;
        width:100px;height:40px;background:#f59e0b;">
        <div id="rel_kid" style="margin-left:50px;margin-top:20px;width:40px;height:10px;
          background:#ef4444;"></div>
      </div>
      <div id="rel_gone" style="position:relative;margin-left:10px;left:-30px;
        width:15px;height:20px;background:#3b82f6;"></div>
    </body></html>"#;
    let doc_r = parse_html5(html_rel);
    let scene_r = layout_document_v2(&doc_r, "", &env);
    let c_rel = ColorRgba { r: 0xf5, g: 0x9e, b: 0x0b, a: 255 };
    let c_rkid = ColorRgba { r: 0xef, g: 0x44, b: 0x44, a: 255 };
    let c_rgone = ColorRgba { r: 0x3b, g: 0x82, b: 0xf6, a: 255 };
    // bx=10 + left=-30 => -20; w=100 => [0, 80); by=0 + top=-15 => -15; h=40 => [0, 25).
    assert_eq!(
        fill_rects_of_color(&scene_r.paint_cmds, c_rel),
        vec![RectU32 { x: 0, y: 0, w: 80, h: 25 }],
    );
    // Child at (50, 20) + (-20, -15) => (30, 5, 40, 10) (would be (50, 20) if saturated to 0!).
    assert_eq!(
        fill_rects_of_color(&scene_r.paint_cmds, c_rkid),
        vec![RectU32 { x: 30, y: 5, w: 40, h: 10 }],
    );
    // 15px box at -20 => [-20, -5) completely off-screen left -> culled (0 cmds).
    assert_eq!(count_fill_color(&scene_r.paint_cmds, c_rgone), 0);
}

#[test]
fn svg_use_href_defs_symbol_g_transform_and_cycle_guard() {
    let html_use = r##"<!doctype html><html><body>
      <svg id="icon" viewBox="0 0 100 100" width="100" height="100">
        <defs>
          <symbol id="sym" viewBox="0 0 20 20">
            <rect x="2" y="2" width="10" height="10" fill="#2563eb"/>
          </symbol>
          <g id="grp">
            <rect x="0" y="0" width="12" height="12" fill="#dc2626"/>
          </g>
        </defs>
        <use href="#sym" x="10" y="10" width="20" height="20"/>
        <use xlink:href="#grp" x="30" y="40"/>
        <g transform="translate(4, 4) scale(2)">
          <rect x="1" y="2" width="5" height="6" fill="#16a34a"/>
        </g>
      </svg>
    </body></html>"##;

    let html_plain = r##"<!doctype html><html><body>
      <svg id="icon" viewBox="0 0 100 100" width="100" height="100">
        <g><rect x="1" y="2" width="5" height="6" fill="#16a34a"/></g>
      </svg>
    </body></html>"##;

    let html_empty = r##"<!doctype html><html><body>
      <svg id="icon" viewBox="0 0 100 100" width="100" height="100"></svg>
    </body></html>"##;

    let html_self_cycle = r##"<!doctype html><html><body>
      <svg id="selfcyc" viewBox="0 0 24 24" width="24" height="24">
        <use id="self_a" href="#self_a"/>
        <defs>
          <g id="self_g"><use href="#self_g"/><rect x="0" y="0" width="4" height="4"
            fill="#222222"/></g>
        </defs>
        <use href="#self_g"/>
      </svg>
    </body></html>"##;

    let html_cycle = r##"<!doctype html><html><body>
      <svg id="cyc" viewBox="0 0 24 24" width="24" height="24">
        <defs>
          <g id="a"><use href="#b"/></g>
          <g id="b"><use href="#a"/><rect x="0" y="0" width="4" height="4" fill="#111111"/></g>
        </defs>
        <use href="#a"/>
      </svg>
    </body></html>"##;

    let doc_use = parse_html5(html_use);
    let doc_plain = parse_html5(html_plain);
    let doc_empty = parse_html5(html_empty);
    let doc_self = parse_html5(html_self_cycle);
    let doc_cycle = parse_html5(html_cycle);
    let dst = RectU32 { x: 0, y: 0, w: 100, h: 100 };

    let icon_use = doc_use.get_element_by_id("icon").expect("icon");
    let icon_plain = doc_plain.get_element_by_id("icon").expect("icon");
    let icon_empty = doc_empty.get_element_by_id("icon").expect("icon");
    let cmds_use = compile_svg_element(&doc_use, icon_use, dst);
    let cmds_plain = compile_svg_element(&doc_plain, icon_plain, dst);
    let cmds_empty = compile_svg_element(&doc_empty, icon_empty, dst);

    assert_ne!(cmds_use, cmds_empty);
    assert_eq!(count_fill_color(&cmds_use, ColorRgba { r: 0x25, g: 0x63, b: 0xeb, a: 255 }), 1);
    assert_eq!(
        fill_rects_of_color(&cmds_use, ColorRgba { r: 0xdc, g: 0x26, b: 0x26, a: 255 }),
        vec![RectU32 { x: 30, y: 40, w: 12, h: 12 }],
    );

    let green = ColorRgba { r: 0x16, g: 0xa3, b: 0x4a, a: 255 };
    let tf_rects = fill_rects_of_color(&cmds_use, green);
    let pl_rects = fill_rects_of_color(&cmds_plain, green);
    assert_eq!(tf_rects, vec![RectU32 { x: 6, y: 8, w: 10, h: 12 }]);
    assert_ne!(tf_rects, pl_rects);

    // Self-cycle (#self_a -> #self_a, #self_g -> #self_g) and 2-node mutual cycle (#a -> #b -> #a)
    // both terminate cleanly within bounded depth (use_depth >= 8) without panicking.
    let self_id = doc_self.get_element_by_id("selfcyc").expect("selfcyc");
    let cmds_self = compile_svg_element(&doc_self, self_id, RectU32 { x: 0, y: 0, w: 24, h: 24 });
    assert!(!cmds_self.is_empty());
    assert!(cmds_self.len() <= 8);

    let cyc_id = doc_cycle.get_element_by_id("cyc").expect("cyc");
    let cmds_cyc = compile_svg_element(&doc_cycle, cyc_id, RectU32 { x: 0, y: 0, w: 24, h: 24 });
    assert!(!cmds_cyc.is_empty());
    assert!(cmds_cyc.len() <= 8);
}

#[test]
fn flex_shrink_row_overflow_min_width_floor_and_pct_child_width() {
    let html = r#"<!doctype html><html><body>
      <div id="masthead" style="display:flex;width:1108px;height:56px;">
        <div id="start" style="width:200px;flex-shrink:0;height:40px;background:#111111;"></div>
        <div id="center" style="flex:0 1 732px;min-width:0;height:40px;background:#222222;">
          <div id="search_wrap" style="width:100%;height:32px;background:#333333;">
            <div id="search_inner" style="width:100%;height:24px;background:#444444;">Search</div>
          </div>
        </div>
        <div id="end" style="min-width:225px;flex-shrink:0;height:40px;background:#555555;">
          <div id="signin" style="width:100px;height:32px;background:#065fd4;">Sign in</div>
        </div>
      </div>
      <div id="freeze_row" style="display:flex;width:500px;gap:10px;height:30px;">
        <div id="fa" style="flex:0 1 200px;min-width:180px;height:20px;background:#aa0000;"></div>
        <div id="fb" style="flex:0 2 300px;min-width:0;height:20px;background:#00aa00;"></div>
        <div id="fc" style="flex:none;width:100px;height:20px;background:#0000aa;"></div>
      </div>
      <div id="grow_row" style="display:flex;width:300px;height:20px;">
        <div id="g1" style="flex:1;height:20px;background:#123456;"></div>
        <div id="g2" style="flex:1;height:20px;background:#654321;"></div>
      </div>
    </body></html>"#;

    let env = MediaEnv::new(1108, 720);
    let doc = parse_html5(html);
    let scene_shrink = layout_document_v2(&doc, "", &env);
    let scene_noshrink = layout_document_v2(&doc, "#center { flex-shrink: 0 !important; }", &env);

    let start_id = doc.get_element_by_id("start").expect("start");
    let center_id = doc.get_element_by_id("center").expect("center");
    let wrap_id = doc.get_element_by_id("search_wrap").expect("search_wrap");
    let inner_id = doc.get_element_by_id("search_inner").expect("search_inner");
    let end_id = doc.get_element_by_id("end").expect("end");
    let signin_id = doc.get_element_by_id("signin").expect("signin");

    let b_start = scene_shrink.bounds_of(start_id).expect("start bounds");
    let b_center = scene_shrink.bounds_of(center_id).expect("center bounds");
    let b_wrap = scene_shrink.bounds_of(wrap_id).expect("wrap bounds");
    let b_inner = scene_shrink.bounds_of(inner_id).expect("inner bounds");
    let b_end = scene_shrink.bounds_of(end_id).expect("end bounds");
    let b_signin = scene_shrink.bounds_of(signin_id).expect("signin bounds");

    // 1108 - 200 - 225 = 683px: #center shrinks cleanly and children with width: 100% get 683px.
    assert_eq!((b_start.0, b_start.2), (0, 200));
    assert_eq!((b_center.0, b_center.2), (200, 683));
    assert_eq!(b_wrap.2, 683);
    assert_eq!(b_inner.2, 683);
    assert_eq!(b_end.0, 883);
    assert_eq!(b_end.2, 225);
    assert!(b_end.0 + b_end.2 <= 1108);
    assert!(b_signin.0 + b_signin.2 <= 1108);

    // Counterfactual: flex-shrink: 0 keeps #center at 732px and pushes #end past 1108px.
    let ns_center = scene_noshrink.bounds_of(center_id).expect("ns center");
    let ns_wrap = scene_noshrink.bounds_of(wrap_id).expect("ns wrap");
    let ns_end = scene_noshrink.bounds_of(end_id).expect("ns end");
    assert_eq!(ns_center.2, 732);
    assert_eq!(ns_wrap.2, 732);
    assert!(ns_end.0 + ns_end.2 > 1108);
    assert_ne!(b_center.2, ns_center.2);
    assert_ne!(b_wrap.2, ns_wrap.2);
    assert_ne!(b_end.0, ns_end.0);
    assert_ne!(scene_shrink.paint_cmds, scene_noshrink.paint_cmds);

    // Iterative freeze loop + flex: none + fractional flex-shrink + min-width floor + gap.
    let fa = scene_shrink.bounds_of(doc.get_element_by_id("fa").expect("fa")).expect("fa");
    let fb = scene_shrink.bounds_of(doc.get_element_by_id("fb").expect("fb")).expect("fb");
    let fc = scene_shrink.bounds_of(doc.get_element_by_id("fc").expect("fc")).expect("fc");
    assert_eq!((fa.0, fa.2), (0, 180));
    assert_eq!((fb.0, fb.2), (190, 200));
    assert_eq!((fc.0, fc.2), (400, 100));
    assert_eq!(fc.0 + fc.2, 500);

    // flex: 1 -> flex: 1 1 0 equal widths across 300px.
    let g1 = scene_shrink.bounds_of(doc.get_element_by_id("g1").expect("g1")).expect("g1");
    let g2 = scene_shrink.bounds_of(doc.get_element_by_id("g2").expect("g2")).expect("g2");
    assert_eq!((g1.0, g1.2), (0, 150));
    assert_eq!((g2.0, g2.2), (150, 150));
}

fn find_img_alpha(cmds: &[PaintCmd], src_needle: &str) -> Vec<u8> {
    cmds.iter()
        .filter_map(|c| match c {
            PaintCmd::DrawImage { src, alpha, .. } if src.contains(src_needle) => Some(*alpha),
            _ => None,
        })
        .collect()
}

#[test]
fn draw_image_opacity_scales_alpha_and_drops_zero() {
    let html = r#"<!doctype html><html><body>
      <img id="img0" src="https://example.test/zero.png"
        style="width:80px;height:40px;opacity:0;">
      <img id="img_tiny" src="https://example.test/tiny.png"
        style="width:80px;height:40px;opacity:0.0015;">
      <img id="img50" src="https://example.test/half.png"
        style="width:80px;height:40px;opacity:0.5;">
      <div style="opacity:0.5;">
        <img id="img25" src="https://example.test/quarter.png"
          style="width:80px;height:40px;opacity:0.5;">
      </div>
      <img id="img100" src="https://example.test/full.png"
        style="width:80px;height:40px;opacity:1;">
    </body></html>"#;

    let env = MediaEnv::new(800, 600);
    let doc = parse_html5(html);
    let scene = layout_document_v2(&doc, "", &env);
    let scene_op1 = layout_document_v2(&doc, "#img0 { opacity: 1 !important; }", &env);

    // opacity: 0 and sub-1/255 opacity emit ZERO DrawImage cmds.
    assert_eq!(find_img_alpha(&scene.paint_cmds, "zero.png"), Vec::<u8>::new());
    assert_eq!(find_img_alpha(&scene.paint_cmds, "tiny.png"), Vec::<u8>::new());

    // Counterfactual override to opacity: 1 emits DrawImage with alpha=255.
    assert_eq!(find_img_alpha(&scene_op1.paint_cmds, "zero.png"), vec![255]);
    assert_ne!(scene.paint_cmds, scene_op1.paint_cmds);

    // Fractional opacity scales DrawImage.alpha and multiplies down subtrees.
    let half = find_img_alpha(&scene.paint_cmds, "half.png");
    let quarter = find_img_alpha(&scene.paint_cmds, "quarter.png");
    let full = find_img_alpha(&scene.paint_cmds, "full.png");
    assert_eq!(half, vec![128]);
    assert_eq!(quarter, vec![64]);
    assert_eq!(full, vec![255]);
    assert_ne!(half, full);

    // Layout geometry of opacity: 0 <img> is preserved so #img100 does not shift.
    let img100_id = doc.get_element_by_id("img100").expect("img100");
    assert_eq!(scene.bounds_of(img100_id), scene_op1.bounds_of(img100_id));
}
