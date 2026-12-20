#![forbid(unsafe_code)]

use blindbrowser::css_cascade::MediaEnv;
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::html5_tree::parse_html5;

fn next_range_u32(state: &mut u64, lo: u32, hi: u32) -> u32 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    lo + ((z ^ (z >> 31)) % u64::from(hi - lo + 1)) as u32
}

#[test]
fn law21_dim_auto_vs_pct_and_ar_counterfactual() {
    let mut seed = 0x211A_0021u64;
    let env = MediaEnv::new(800, 600);
    for _ in 0..8 {
        let w_pct = next_range_u32(&mut seed, 25, 60);
        let h_pct = next_range_u32(&mut seed, 45, 80);
        let mk = |h_decl: &str| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="display:flex;width:600px;min-height:200px;">
                    <div id="c" style="width:{w_pct}%;{h_decl}aspect-ratio:4/3;flex:1;"></div>
                  </div>
                </body></html>"#
            )
        };
        let d_auto = parse_html5(&mk(""));
        let d_pct = parse_html5(&mk(&format!("height:{h_pct}%;")));
        let b_auto = layout_document_v2(&d_auto, "", &env)
            .signed_bounds_of(d_auto.get_element_by_id("c").unwrap())
            .unwrap();
        let b_pct = layout_document_v2(&d_pct, "", &env)
            .signed_bounds_of(d_pct.get_element_by_id("c").unwrap())
            .unwrap();
        assert!(
            (b_pct.3 - 450.0).abs() < 2.0,
            "unresolved pct height + AR 4/3 must derive 450px: {}",
            b_pct.3
        );
        assert!((b_auto.3 - b_pct.3).abs() < 2.0);

        let d_small = parse_html5(&format!(
            r#"<!doctype html><html><body style="margin:0;">
              <div style="display:flex;width:240px;min-height:200px;">
                <div id="s" style="width:{w_pct}%;height:{h_pct}%;aspect-ratio:4/3;flex:1;"></div>
              </div>
            </body></html>"#
        ));
        let b_small = layout_document_v2(&d_small, "", &env)
            .signed_bounds_of(d_small.get_element_by_id("s").unwrap())
            .unwrap();
        assert_ne!(b_pct.3.round() as u32, b_small.3.round() as u32);
    }
}

#[test]
fn law22_fit_content_min_content_floor_w3c() {
    let mut seed = 0x211A_0022u64;
    let env = MediaEnv::new(800, 600);
    for _ in 0..8 {
        let col_w = next_range_u32(&mut seed, 40, 80);
        let child_w1 = col_w + next_range_u32(&mut seed, 40, 100);
        let child_w2 = child_w1 + next_range_u32(&mut seed, 30, 80);
        let mk = |cw: u32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="display:grid;grid-template-columns:{col_w}px 1fr;">
                    <div id="fc" style="width:fit-content;border:5px solid #333;">
                      <div style="width:{cw}px;height:20px;"></div>
                    </div>
                  </div>
                </body></html>"#
            )
        };
        let d1 = parse_html5(&mk(child_w1));
        let d2 = parse_html5(&mk(child_w2));
        let b1 = layout_document_v2(&d1, "", &env)
            .signed_bounds_of(d1.get_element_by_id("fc").unwrap())
            .unwrap();
        let b2 = layout_document_v2(&d2, "", &env)
            .signed_bounds_of(d2.get_element_by_id("fc").unwrap())
            .unwrap();
        assert_eq!(b1.2.round() as u32, child_w1 + 10);
        assert_eq!(b2.2.round() as u32, child_w2 + 10);
        assert_ne!(b1.2.round() as u32, b2.2.round() as u32);
    }
}

#[test]
fn law23_grid_auto_row_indefinite_pct_vs_px_row() {
    let mut seed = 0x211A_0023u64;
    let env = MediaEnv::new(800, 600);
    for _ in 0..8 {
        let grid_h = next_range_u32(&mut seed, 20, 40);
        let px_row_h = next_range_u32(&mut seed, 80, 140);
        let pct_h = next_range_u32(&mut seed, 60, 90);
        let mk = |rows: &str| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="display:grid;grid-template-columns:120px;grid-template-rows:{rows};
                    height:{grid_h}px;box-sizing:border-box;">
                    <div id="item" style="height:{pct_h}%;border:4px solid #333;">
                      <div style="width:40px;height:36px;"></div>
                    </div>
                  </div>
                </body></html>"#
            )
        };
        let d_auto = parse_html5(&mk("auto 60px"));
        let d_px = parse_html5(&mk(&format!("{px_row_h}px 60px")));
        let b_auto = layout_document_v2(&d_auto, "", &env)
            .signed_bounds_of(d_auto.get_element_by_id("item").unwrap())
            .unwrap();
        let b_px = layout_document_v2(&d_px, "", &env)
            .signed_bounds_of(d_px.get_element_by_id("item").unwrap())
            .unwrap();
        assert_eq!(
            b_auto.3.round() as u32,
            44,
            "auto row must not shrink pct child to grid height"
        );
        assert_ne!(b_auto.3.round() as u32, b_px.3.round() as u32);
    }
}

#[test]
fn law24_flex_wrap_min_content_preserves_explicit_width() {
    let mut seed = 0x211A_0024u64;
    let env = MediaEnv::new(800, 600);
    for _ in 0..8 {
        let min_w = next_range_u32(&mut seed, 30, 55);
        let w1 = next_range_u32(&mut seed, 120, 180);
        let w2 = w1 + next_range_u32(&mut seed, 30, 70);
        let mk = |cw: u32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="display:flex;width:72px;">
                    <div id="wrap" style="display:flex;flex-wrap:wrap;flex-grow:1;flex-basis:0px;
                      padding:0 10px;">
                      <div id="ch" style="width:{cw}px;min-width:{min_w}px;height:20px;"></div>
                    </div>
                  </div>
                </body></html>"#
            )
        };
        let d1 = parse_html5(&mk(w1));
        let d2 = parse_html5(&mk(w2));
        let s1 = layout_document_v2(&d1, "", &env);
        let s2 = layout_document_v2(&d2, "", &env);
        let b1 = s1.signed_bounds_of(d1.get_element_by_id("wrap").unwrap()).unwrap();
        let b2 = s2.signed_bounds_of(d2.get_element_by_id("wrap").unwrap()).unwrap();
        assert_eq!(b1.2.round() as u32, w1 + 20);
        assert_eq!(b2.2.round() as u32, w2 + 20);
        assert_ne!(b1.2.round() as u32, b2.2.round() as u32);
    }
}

#[test]
fn law25_justify_overflow_safe_fallback_and_pref_main_contrib() {
    let mut seed = 0x211A_0025u64;
    let env = MediaEnv::new(800, 600);
    for _ in 0..8 {
        let box_h = next_range_u32(&mut seed, 20, 45);
        let child_h = box_h + next_range_u32(&mut seed, 80, 180);
        let mk_overflow = |jc: &str| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="display:flex;flex-direction:column;justify-content:{jc};
                    width:120px;height:{box_h}px;">
                    <div id="ch" style="width:60px;height:{child_h}px;flex-shrink:0;"></div>
                  </div>
                </body></html>"#
            )
        };
        let d_se = parse_html5(&mk_overflow("space-evenly"));
        let d_ce = parse_html5(&mk_overflow("center"));
        let b_se = layout_document_v2(&d_se, "", &env)
            .signed_bounds_of(d_se.get_element_by_id("ch").unwrap())
            .unwrap();
        let b_ce = layout_document_v2(&d_ce, "", &env)
            .signed_bounds_of(d_ce.get_element_by_id("ch").unwrap())
            .unwrap();
        assert!(
            (b_se.1 - 0.0).abs() < 0.1,
            "space-evenly overflow must stay at y=0: {}",
            b_se.1
        );
        assert_ne!(b_se.1.round() as i32, b_ce.1.round() as i32);

        let pref_h = next_range_u32(&mut seed, 60, 110);
        let d_pref = parse_html5(&format!(
            r#"<!doctype html><html><body style="margin:0;">
              <div id="col" style="display:flex;flex-direction:column;width:140px;">
                <div id="it" style="height:{pref_h}px;aspect-ratio:4/3;flex:1 0 0px;">x</div>
              </div>
            </body></html>"#
        ));
        let b_it = layout_document_v2(&d_pref, "", &env)
            .signed_bounds_of(d_pref.get_element_by_id("it").unwrap())
            .unwrap();
        assert_eq!(b_it.3.round() as u32, pref_h);
    }
}

#[test]
fn law26_leaf_content_size_aspect_ratio_indefinite_ortho_non_blowup() {
    let mut seed = 0x211A_0026u64;
    let env = MediaEnv::new(1024, 720);
    for _ in 0..8 {
        let wrap_h = next_range_u32(&mut seed, 240, 480);
        let exp_h = next_range_u32(&mut seed, 70, 130);
        let mk = |h_decl: &str| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="display:flex;flex-wrap:wrap;height:{wrap_h}px;">
                    <div id="leaf" style="{h_decl}aspect-ratio:1/1;">beta</div>
                  </div>
                </body></html>"#
            )
        };
        let d_auto = parse_html5(&mk(""));
        let d_def = parse_html5(&mk(&format!("height:{exp_h}px;")));
        let b_auto = layout_document_v2(&d_auto, "", &env)
            .signed_bounds_of(d_auto.get_element_by_id("leaf").unwrap())
            .unwrap();
        let b_def = layout_document_v2(&d_def, "", &env)
            .signed_bounds_of(d_def.get_element_by_id("leaf").unwrap())
            .unwrap();
        assert!(
            b_auto.2 < 120.0,
            "wrap leaf AR width must not blow up to wrap_h={wrap_h}: {}",
            b_auto.2
        );
        assert_eq!(b_def.2.round() as u32, exp_h);
        assert_ne!(b_auto.2.round() as u32, b_def.2.round() as u32);
    }
}

#[test]
fn law27_stretched_flex_item_cross_size_is_definite_w3c_sec9_8() {
    let mut seed = 0x211A_0027u64;
    let env = MediaEnv::new(1024, 720);
    for _ in 0..8 {
        let sib_h = next_range_u32(&mut seed, 160, 300);
        let pct1 = next_range_u32(&mut seed, 35, 60);
        let pct2 = pct1 + next_range_u32(&mut seed, 15, 30);
        let mk = |pct: u32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="display:flex;flex-wrap:wrap;width:400px;">
                    <div style="width:100px;height:{sib_h}px;"></div>
                    <div style="width:120px;align-self:stretch;">
                      <div id="kid" style="width:40px;height:{pct}%;"></div>
                    </div>
                  </div>
                </body></html>"#
            )
        };
        let d1 = parse_html5(&mk(pct1));
        let d2 = parse_html5(&mk(pct2));
        let b1 = layout_document_v2(&d1, "", &env)
            .signed_bounds_of(d1.get_element_by_id("kid").unwrap())
            .unwrap();
        let b2 = layout_document_v2(&d2, "", &env)
            .signed_bounds_of(d2.get_element_by_id("kid").unwrap())
            .unwrap();
        let exp1 = (f64::from(sib_h) * f64::from(pct1) / 100.0).round() as u32;
        let exp2 = (f64::from(sib_h) * f64::from(pct2) / 100.0).round() as u32;
        assert_eq!(b1.3.round() as u32, exp1);
        assert_eq!(b2.3.round() as u32, exp2);
        assert_ne!(b1.3.round() as u32, b2.3.round() as u32);
    }
}

#[test]
fn law28_grid_stretched_height_transfers_ar_preserving_fit_content() {
    let mut seed = 0x211A_0028u64;
    let env = MediaEnv::new(1024, 720);
    for _ in 0..8 {
        let row_h = next_range_u32(&mut seed, 90, 180);
        let cw = next_range_u32(&mut seed, 45, 95);
        let mk = |w_decl: &str, inner: &str| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="display:grid;grid-template-columns:400px;
                    grid-template-rows:{row_h}px;">
                    <div id="it" style="{w_decl}margin:0 auto;align-self:stretch;
                      aspect-ratio:16/9;">{inner}</div>
                  </div>
                </body></html>"#
            )
        };
        let d_auto = parse_html5(&mk("", ""));
        let d_fit = parse_html5(&mk(
            "width:fit-content;",
            &format!(r#"<div style="width:{cw}px;height:20px;"></div>"#),
        ));
        let b_auto = layout_document_v2(&d_auto, "", &env)
            .signed_bounds_of(d_auto.get_element_by_id("it").unwrap())
            .unwrap();
        let b_fit = layout_document_v2(&d_fit, "", &env)
            .signed_bounds_of(d_fit.get_element_by_id("it").unwrap())
            .unwrap();
        let exp_w = (f64::from(row_h) * 16.0 / 9.0).round() as u32;
        assert_eq!(b_auto.2.round() as u32, exp_w);
        assert_eq!(b_fit.2.round() as u32, cw);
        assert_ne!(b_auto.2.round() as u32, b_fit.2.round() as u32);
    }
}

#[test]
fn law29_flex_ar_stretched_cross_and_auto_min_counterfactual() {
    let mut seed = 0x211A_0029u64;
    let env = MediaEnv::new(1024, 720);
    for _ in 0..8 {
        let stretch_h1 = next_range_u32(&mut seed, 160, 220);
        let stretch_h2 = stretch_h1 + next_range_u32(&mut seed, 40, 80);
        let max_w = next_range_u32(&mut seed, 90, 140);
        let mk_stretch = |ch: u32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="display:flex;width:300px;height:{ch}px;">
                    <div id="it" style="max-width:{max_w}px;aspect-ratio:16/9;
                      align-self:stretch;flex:0 0 24px;"></div>
                  </div>
                </body></html>"#
            )
        };
        let d1 = parse_html5(&mk_stretch(stretch_h1));
        let d2 = parse_html5(&mk_stretch(stretch_h2));
        let b1 = layout_document_v2(&d1, "", &env)
            .signed_bounds_of(d1.get_element_by_id("it").unwrap())
            .unwrap();
        let b2 = layout_document_v2(&d2, "", &env)
            .signed_bounds_of(d2.get_element_by_id("it").unwrap())
            .unwrap();
        assert_eq!(b1.3.round() as u32, stretch_h1);
        assert_eq!(b2.3.round() as u32, stretch_h2);
        assert_ne!(b1.3.round() as u32, b2.3.round() as u32);
    }
}

#[test]
fn law30_grid_pct_child_defers_to_resolved_fr_col_width_counterfactual() {
    let mut seed = 0x211A_0030u64;
    let env = MediaEnv::new(1024, 720);
    for _ in 0..8 {
        let grid_w = next_range_u32(&mut seed, 480, 720);
        let pct_w = next_range_u32(&mut seed, 40, 80);
        let px_col = next_range_u32(&mut seed, 90, 150);
        let mk = |cols: &str| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="display:grid;width:{grid_w}px;grid-template-columns:{cols};">
                    <div id="c0" style="width:{pct_w}%;height:24px;"></div>
                    <div style="height:24px;"></div>
                  </div>
                </body></html>"#
            )
        };
        let d_fr = parse_html5(&mk("1fr 2fr"));
        let d_px = parse_html5(&mk(&format!("{px_col}px 2fr")));
        let b_fr = layout_document_v2(&d_fr, "", &env)
            .signed_bounds_of(d_fr.get_element_by_id("c0").unwrap())
            .unwrap();
        let b_px = layout_document_v2(&d_px, "", &env)
            .signed_bounds_of(d_px.get_element_by_id("c0").unwrap())
            .unwrap();
        let exp_fr = (f64::from(grid_w) / 3.0 * f64::from(pct_w) / 100.0).round() as u32;
        let exp_px = (f64::from(px_col) * f64::from(pct_w) / 100.0).round() as u32;
        assert!((b_fr.2 as i32 - exp_fr as i32).abs() <= 1);
        assert!((b_px.2 as i32 - exp_px as i32).abs() <= 1);
        assert_ne!(b_fr.2.round() as u32, b_px.2.round() as u32);
    }
}

#[test]
fn law31_css_nesting_media_source_order_and_logical_margin_counterfactual() {
    use blindbrowser::PaintCmd;
    let mut seed = 0x211A_0031u64;
    for _ in 0..8 {
        let sidebar_w = next_range_u32(&mut seed, 180, 280);
        let col3_w = next_range_u32(&mut seed, 36, 72);
        let vp_w = next_range_u32(&mut seed, 1080, 1440);
        let css = format!(
            r#"
            .ContentLayoutRoot {{
                display: grid;
                --sidebar: {sidebar_w}px;
                grid-template-columns: 1fr;
                @media (min-width: 64rem) {{
                    grid-template-columns: var(--sidebar) 1fr {col3_w}px;
                }}
            }}
            .ContentLayoutMain {{ grid-column: 2; height: 40px; }}
            "#
        );
        let html = r#"<!doctype html><html><body style="margin:0;">
            <div class="ContentLayoutRoot">
                <aside style="height:40px;"></aside>
                <main id="main" class="ContentLayoutMain"></main>
                <nav style="height:40px;"></nav>
            </div>
        </body></html>"#;
        let doc = parse_html5(html);
        let main_id = doc.get_element_by_id("main").unwrap();
        let b_wide = layout_document_v2(&doc, &css, &MediaEnv::new(vp_w, 800))
            .signed_bounds_of(main_id)
            .unwrap();
        let b_narrow = layout_document_v2(&doc, &css, &MediaEnv::new(640, 800))
            .signed_bounds_of(main_id)
            .unwrap();
        assert_eq!(b_wide.0.round() as u32, sidebar_w);
        assert_eq!(b_wide.2.round() as u32, vp_w - sidebar_w - col3_w);
        assert_eq!(b_narrow.0.round() as u32, 640);
        assert_ne!(b_wide.0.round() as u32, b_narrow.0.round() as u32);

        let r1 = next_range_u32(&mut seed, 120, 240) as u8;
        let b1 = next_range_u32(&mut seed, 120, 240) as u8;
        let color_probe = |css_src: &str| {
            let d = parse_html5(r#"<!doctype html><html><body><div class="box">PROBE</div></body></html>"#);
            let s = layout_document_v2(&d, css_src, &MediaEnv::new(800, 600));
            s.paint_cmds
                .iter()
                .find_map(|cmd| match cmd {
                    PaintCmd::TextRun { text, color, .. } if text.contains("PROBE") => {
                        Some((color.r, color.g, color.b))
                    }
                    _ => None,
                })
                .unwrap()
        };
        let c_media_wins = color_probe(&format!(
            ".box {{ color: rgb({r1},10,10); @media (min-width: 100px) {{ color: rgb(10,40,{b1}); }} }}"
        ));
        let c_trailing_wins = color_probe(&format!(
            ".box {{ @media (min-width: 100px) {{ color: rgb(10,40,{b1}); }} color: rgb({r1},10,10); }}"
        ));
        assert_eq!(c_media_wins, (10, 40, b1));
        assert_eq!(c_trailing_wins, (r1, 10, 10));
        assert_ne!(c_media_wins, c_trailing_wins);

        let parent_w = next_range_u32(&mut seed, 400, 640) & !1;
        let box_w = next_range_u32(&mut seed, 100, 200) & !1;
        let mi_start = next_range_u32(&mut seed, 12, 48);
        let mb_start = next_range_u32(&mut seed, 14, 42);
        let mb_end = next_range_u32(&mut seed, 16, 44);
        let d_center = parse_html5(&format!(
            r#"<!doctype html><html><body style="margin:0;">
              <div style="width:{parent_w}px;">
                <div id="c" style="width:{box_w}px;height:20px;margin-inline:auto;margin-block:{mb_start}px {mb_end}px;"></div>
                <div id="sib" style="width:40px;height:10px;"></div>
              </div>
            </body></html>"#
        ));
        let d_fixed = parse_html5(&format!(
            r#"<!doctype html><html><body style="margin:0;">
              <div style="width:{parent_w}px;">
                <div id="c" style="width:{box_w}px;height:20px;margin-inline-start:{mi_start}px;margin-block-start:{mb_start}px;"></div>
              </div>
            </body></html>"#
        ));
        let sc_center = layout_document_v2(&d_center, "", &MediaEnv::new(800, 600));
        let sc_fixed = layout_document_v2(&d_fixed, "", &MediaEnv::new(800, 600));
        let bc = sc_center.signed_bounds_of(d_center.get_element_by_id("c").unwrap()).unwrap();
        let bsib = sc_center.signed_bounds_of(d_center.get_element_by_id("sib").unwrap()).unwrap();
        let bf = sc_fixed.signed_bounds_of(d_fixed.get_element_by_id("c").unwrap()).unwrap();
        assert_eq!(bc.0.round() as u32, (parent_w - box_w) / 2);
        assert_eq!(bc.1.round() as u32, mb_start);
        assert_eq!(bsib.1.round() as u32, mb_start + 20 + mb_end);
        assert_eq!(bf.0.round() as u32, mi_start);
        assert_eq!(bf.1.round() as u32, mb_start);
        assert_ne!(bc.0.round() as u32, bf.0.round() as u32);
    }
}
