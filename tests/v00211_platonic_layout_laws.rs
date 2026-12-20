#![forbid(unsafe_code)]

use blindbrowser::css_cascade::MediaEnv;
use blindbrowser::css_grid_table::{compute_box_styles, layout_document_v2};
use blindbrowser::html5_tree::parse_html5;

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn range_u32(&mut self, lo: u32, hi: u32) -> u32 {
        lo + (self.next_u64() % u64::from(hi - lo + 1)) as u32
    }

    fn range_i32(&mut self, lo: i32, hi: i32) -> i32 {
        let span = (hi - lo + 1) as u64;
        lo + (self.next_u64() % span) as i32
    }
}

#[test]
fn law1_available_space_non_blowup_on_indefinite_grid_span() {
    let mut rng = SplitMix64(0x211A_0001);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let span_n = rng.range_u32(2, 5);
        let w1 = rng.range_u32(40, 120);
        let w2 = rng.range_u32(140, 260);
        let mk = |item_w: u32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div id="g" style="display:grid;">
                    <div id="c" style="grid-column:span {span_n};
                        width:{item_w}px;height:24px;">Item</div>
                  </div>
                </body></html>"#
            )
        };
        let d1 = parse_html5(&mk(w1));
        let d2 = parse_html5(&mk(w2));
        let s1 = layout_document_v2(&d1, "", &env);
        let s2 = layout_document_v2(&d2, "", &env);
        let b1 = s1.bounds_of(d1.get_element_by_id("c").unwrap()).unwrap();
        let b2 = s2.bounds_of(d2.get_element_by_id("c").unwrap()).unwrap();
        assert!(b1.2 <= 1024, "grid span must not blow up to 999980: {}", b1.2);
        assert!(b2.2 <= 1024, "grid span must not blow up to 999980: {}", b2.2);
        assert_ne!(b1.2, b2.2, "counterfactual item widths must diverge");
        assert!(b2.2 > b1.2);
    }
}

#[test]
fn law2_negative_margins_z_torsor_shift_and_collapse() {
    let mut rng = SplitMix64(0x211A_0002);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let h1 = rng.range_u32(30, 60);
        let neg_mt = rng.range_i32(-20, -4);
        let pos_mt = rng.range_u32(4, 18);
        let neg_ml = rng.range_i32(-14, -2);
        let mk = |mt: i32, ml: i32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div id="wrap" style="padding:24px;">
                    <div id="a" style="height:{h1}px;margin:0;"></div>
                    <div id="b" style="height:20px;margin:{mt}px 0 0 {ml}px;"></div>
                  </div>
                </body></html>"#
            )
        };
        let d_neg = parse_html5(&mk(neg_mt, neg_ml));
        let d_pos = parse_html5(&mk(pos_mt as i32, 0));
        let s_neg = layout_document_v2(&d_neg, "", &env);
        let s_pos = layout_document_v2(&d_pos, "", &env);
        let a_n = s_neg.bounds_of(d_neg.get_element_by_id("a").unwrap()).unwrap();
        let b_n = s_neg.bounds_of(d_neg.get_element_by_id("b").unwrap()).unwrap();
        let b_p = s_pos.bounds_of(d_pos.get_element_by_id("b").unwrap()).unwrap();

        assert!(b_n.1 < a_n.1 + h1, "negative margin-top must pull box upward");
        assert!(b_n.0 < b_p.0, "negative margin-left must shift box left");
        assert!(b_n.1 < b_p.1, "counterfactual negative vs positive margin-top must diverge");
    }
}

#[test]
fn law3_multiside_border_width_and_table_cell_border_box() {
    let mut rng = SplitMix64(0x211A_0003);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let bw_v = rng.range_u32(2, 8);
        let bw_h = bw_v + rng.range_u32(4, 12);
        let cell_w = rng.range_u32(120, 200);
        let pad_h = rng.range_u32(6, 16);
        let mk = |bs: &str| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div id="box" style="box-sizing:{bs};width:{cell_w}px;height:40px;
                    border-style:solid;border-width:{bw_v}px {bw_h}px;
                    padding:4px {pad_h}px;"></div>
                  <div style="display:table;">
                    <div id="td" style="display:table-cell;box-sizing:{bs};
                      width:{cell_w}px;padding:4px {pad_h}px;border-style:solid;
                      border-width:{bw_v}px {bw_h}px;">Cell</div>
                  </div>
                </body></html>"#
            )
        };
        let d_bb = parse_html5(&mk("border-box"));
        let d_cb = parse_html5(&mk("content-box"));
        let st_bb = compute_box_styles(&d_bb, "", &env);
        let box_id = d_bb.get_element_by_id("box").unwrap();
        assert_eq!(st_bb[box_id].border_widths, [bw_v, bw_h, bw_v, bw_h]);

        let s_bb = layout_document_v2(&d_bb, "", &env);
        let s_cb = layout_document_v2(&d_cb, "", &env);
        let b_bb = s_bb.bounds_of(box_id).unwrap();
        let b_cb = s_cb.bounds_of(d_cb.get_element_by_id("box").unwrap()).unwrap();
        let td_bb = s_bb.bounds_of(d_bb.get_element_by_id("td").unwrap()).unwrap();
        let td_cb = s_cb.bounds_of(d_cb.get_element_by_id("td").unwrap()).unwrap();

        assert_eq!(b_bb.2, cell_w);
        assert_eq!(b_cb.2, cell_w + 2 * pad_h + 2 * bw_h);
        assert_eq!(td_bb.2, cell_w, "table-cell border-box must keep explicit width");
        assert!(td_cb.2 > td_bb.2, "table-cell content-box must exceed border-box width");
    }
}

#[test]
fn law4_reverse_flex_align_self_and_grid_align_self() {
    let mut rng = SplitMix64(0x211A_0004);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let w1 = rng.range_u32(40, 80);
        let w2 = rng.range_u32(50, 90);
        let row_h = rng.range_u32(80, 140);
        let html = format!(
            r#"<!doctype html><html><body style="margin:0;">
              <div style="display:flex;flex-direction:row-reverse;width:400px;
                height:{row_h}px;align-items:flex-start;">
                <div id="f1" style="width:{w1}px;height:20px;">A</div>
                <div id="f2" style="width:{w2}px;height:20px;align-self:flex-end;">B</div>
              </div>
              <div style="display:flex;flex-direction:column-reverse;width:200px;
                height:{row_h}px;">
                <div id="c1" style="height:20px;">C1</div>
                <div id="c2" style="height:20px;">C2</div>
              </div>
              <div style="display:grid;grid-template-columns:100px 100px;
                grid-template-rows:{row_h}px;">
                <div id="g1" style="height:20px;align-self:start;">G1</div>
                <div id="g2" style="height:20px;align-self:end;">G2</div>
              </div>
            </body></html>"#
        );
        let doc = parse_html5(&html);
        let sc = layout_document_v2(&doc, "", &env);
        let f1 = sc.bounds_of(doc.get_element_by_id("f1").unwrap()).unwrap();
        let f2 = sc.bounds_of(doc.get_element_by_id("f2").unwrap()).unwrap();
        let c1 = sc.bounds_of(doc.get_element_by_id("c1").unwrap()).unwrap();
        let c2 = sc.bounds_of(doc.get_element_by_id("c2").unwrap()).unwrap();
        let g1 = sc.bounds_of(doc.get_element_by_id("g1").unwrap()).unwrap();
        let g2 = sc.bounds_of(doc.get_element_by_id("g2").unwrap()).unwrap();

        assert!(f1.0 > f2.0, "row-reverse must place first item to the right of second");
        assert!(f2.1 > f1.1, "align-self:flex-end must sit below align-items:flex-start");
        assert!(c1.1 > c2.1, "column-reverse must place first item below second");
        assert!(g2.1 > g1.1, "grid align-self:end must sit below align-self:start");
    }
}

#[test]
fn law5_percentage_height_resolution_in_definite_and_oof_cb() {
    let mut rng = SplitMix64(0x211A_0005);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let cb_h = rng.range_u32(160, 320);
        let pct_a = rng.range_u32(25, 45);
        let pct_b = rng.range_u32(60, 85);
        let mk = |pct: u32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div id="parent" style="position:relative;width:300px;height:{cb_h}px;">
                    <div id="flow" style="width:100px;height:{pct}%;"></div>
                    <div id="abs" style="position:absolute;top:0;left:0;
                      width:50px;height:{pct}%;"></div>
                  </div>
                </body></html>"#
            )
        };
        let da = parse_html5(&mk(pct_a));
        let db = parse_html5(&mk(pct_b));
        let sa = layout_document_v2(&da, "", &env);
        let sb = layout_document_v2(&db, "", &env);
        let fa = sa.bounds_of(da.get_element_by_id("flow").unwrap()).unwrap();
        let fb = sb.bounds_of(db.get_element_by_id("flow").unwrap()).unwrap();
        let aa = sa.bounds_of(da.get_element_by_id("abs").unwrap()).unwrap();
        let ab = sb.bounds_of(db.get_element_by_id("abs").unwrap()).unwrap();

        let exp_a = ((f64::from(cb_h) * f64::from(pct_a)) / 100.0).round() as u32;
        let exp_b = ((f64::from(cb_h) * f64::from(pct_b)) / 100.0).round() as u32;
        assert_eq!(fa.3, exp_a);
        assert_eq!(fb.3, exp_b);
        assert_eq!(aa.3, exp_a);
        assert_eq!(ab.3, exp_b);
        assert_ne!(fa.3, fb.3);
    }
}

#[test]
fn law6_flex_and_inline_flex_definite_height_cap() {
    let mut rng = SplitMix64(0x211A_0006);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let cap_h = rng.range_u32(40, 96);
        let alt_h = cap_h + rng.range_u32(30, 80);
        let mk = |disp: &str, h: u32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div id="box" style="display:{disp};flex-direction:column;
                    width:160px;height:{h}px;">
                    <div style="height:120px;">A</div>
                    <div style="height:120px;">B</div>
                    <div style="height:120px;">C</div>
                  </div>
                </body></html>"#
            )
        };
        for disp in ["flex", "inline-flex"] {
            let d1 = parse_html5(&mk(disp, cap_h));
            let d2 = parse_html5(&mk(disp, alt_h));
            let s1 = layout_document_v2(&d1, "", &env);
            let s2 = layout_document_v2(&d2, "", &env);
            let b1 = s1.bounds_of(d1.get_element_by_id("box").unwrap()).unwrap();
            let b2 = s2.bounds_of(d2.get_element_by_id("box").unwrap()).unwrap();
            assert_eq!(b1.3, cap_h, "{disp} must cap at explicit height");
            assert_eq!(b2.3, alt_h, "{disp} counterfactual height must match");
            assert_ne!(b1.3, b2.3);
        }
    }
}

#[test]
fn law7_column_reverse_inside_definite_height_and_overflow() {
    let mut rng = SplitMix64(0x211A_0007);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let cont_h = rng.range_u32(100, 180);
        let small_h = rng.range_u32(20, 36);
        let mk = |h_prop: &str, h_val: u32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="height:240px;"></div>
                  <div id="col" style="display:flex;flex-direction:column-reverse;
                    width:200px;{h_prop}:{h_val}px;">
                    <div id="first" style="height:24px;flex-shrink:0;">First</div>
                    <div id="second" style="height:24px;flex-shrink:0;">Second</div>
                  </div>
                </body></html>"#
            )
        };
        let d_fit = parse_html5(&mk("height", cont_h));
        let d_min = parse_html5(&mk("min-height", cont_h));
        let d_ovf = parse_html5(&mk("height", small_h));
        let s_fit = layout_document_v2(&d_fit, "", &env);
        let s_min = layout_document_v2(&d_min, "", &env);
        let s_ovf = layout_document_v2(&d_ovf, "", &env);

        let col_fit = s_fit.bounds_of(d_fit.get_element_by_id("col").unwrap()).unwrap();
        let f_fit = s_fit.bounds_of(d_fit.get_element_by_id("first").unwrap()).unwrap();
        let s_fit_b = s_fit.bounds_of(d_fit.get_element_by_id("second").unwrap()).unwrap();
        assert_eq!(f_fit.1 + f_fit.3, col_fit.1 + cont_h);
        assert_eq!(s_fit_b.1 + s_fit_b.3, f_fit.1);

        let col_min = s_min.bounds_of(d_min.get_element_by_id("col").unwrap()).unwrap();
        let f_min = s_min.bounds_of(d_min.get_element_by_id("first").unwrap()).unwrap();
        assert_eq!(f_min.1 + f_min.3, col_min.1 + cont_h);

        let col_ovf = s_ovf.bounds_of(d_ovf.get_element_by_id("col").unwrap()).unwrap();
        let f_ovf = s_ovf.bounds_of(d_ovf.get_element_by_id("first").unwrap()).unwrap();
        let s_ovf_b = s_ovf.bounds_of(d_ovf.get_element_by_id("second").unwrap()).unwrap();
        assert_eq!(f_ovf.1 + f_ovf.3, col_ovf.1 + small_h);
        assert!(s_ovf_b.1 < f_ovf.1);
        assert_ne!(f_fit.1, f_ovf.1);
    }
}

#[test]
fn law8_empty_grid_row_sizing_matches_explicit_zero() {
    let mut rng = SplitMix64(0x211A_0008);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let row_px = rng.range_u32(40, 120);
        let mk = |with_child: bool| {
            let child = if with_child {
                r#"<div style="height:20px;">X</div>"#
            } else {
                ""
            };
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div id="g" style="display:grid;grid-template-rows:auto {row_px}px;">
                    {child}
                  </div>
                </body></html>"#
            )
        };
        let d_empty = parse_html5(&mk(false));
        let d_child = parse_html5(&mk(true));
        let s_empty = layout_document_v2(&d_empty, "", &env);
        let s_child = layout_document_v2(&d_child, "", &env);
        let g_empty = s_empty.bounds_of(d_empty.get_element_by_id("g").unwrap()).unwrap();
        let g_child = s_child.bounds_of(d_child.get_element_by_id("g").unwrap()).unwrap();
        assert_eq!(g_empty.3, 0, "empty grid container must have 0 height");
        assert_eq!(g_child.3, 20 + row_px, "non-empty grid keeps explicit trailing rows");
        assert_ne!(g_empty.3, g_child.3);
    }
}

#[test]
fn law9_definite_height_gating_on_auto_vs_explicit_flex() {
    let mut rng = SplitMix64(0x211A_0009);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let def_h = rng.range_u32(180, 320);
        let pct_h = rng.range_u32(35, 65);
        let mk = |h_css: &str| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div id="row" style="display:flex;width:400px;{h_css}">
                    <div id="item" style="width:120px;height:{pct_h}%;">
                      <div style="height:36px;">inner</div>
                    </div>
                  </div>
                </body></html>"#
            )
        };
        let d_auto = parse_html5(&mk(""));
        let d_def = parse_html5(&mk(&format!("height:{def_h}px;")));
        let s_auto = layout_document_v2(&d_auto, "", &env);
        let s_def = layout_document_v2(&d_def, "", &env);
        let i_auto = s_auto.bounds_of(d_auto.get_element_by_id("item").unwrap()).unwrap();
        let i_def = s_def.bounds_of(d_def.get_element_by_id("item").unwrap()).unwrap();
        let exp_def = ((f64::from(def_h) * f64::from(pct_h)) / 100.0).round() as u32;
        assert_eq!(i_auto.3, 36, "auto flex parent must not resolve pct height");
        assert_eq!(i_def.3, exp_def, "definite flex parent must resolve pct height");
        assert_ne!(i_auto.3, i_def.3);
    }
}

#[test]
fn law10_aspect_ratio_definite_vs_auto_stretched_flex_grid() {
    let mut rng = SplitMix64(0x211A_0010);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let exp_w = rng.range_u32(180, 320);
        let mk = |w_css: &str| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div id="fg" style="display:flex;{w_css}aspect-ratio:2/1;">
                    <div style="width:40px;height:28px;">leaf</div>
                  </div>
                </body></html>"#
            )
        };
        let d_auto = parse_html5(&mk(""));
        let d_def = parse_html5(&mk(&format!("width:{exp_w}px;")));
        let s_auto = layout_document_v2(&d_auto, "", &env);
        let s_def = layout_document_v2(&d_def, "", &env);
        let b_auto = s_auto.bounds_of(d_auto.get_element_by_id("fg").unwrap()).unwrap();
        let b_def = s_def.bounds_of(d_def.get_element_by_id("fg").unwrap()).unwrap();
        assert_eq!(b_auto.3, 28, "auto-width block-stretched flex must not synthesize AR height");
        let exp_h = (f64::from(exp_w) / 2.0).round() as u32;
        assert_eq!(b_def.3, exp_h, "explicit-width flex must synthesize AR height");
        assert_ne!(b_auto.3, b_def.3);
    }
}

#[test]
fn law11_grid_negative_end_line_and_implicit_col_span() {
    let mut rng = SplitMix64(0x211A_0011);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let c1 = rng.range_u32(60, 110);
        let c2 = rng.range_u32(80, 140);
        let mk = |gc: &str| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div id="g" style="display:grid;grid-template-columns:{c1}px {c2}px;">
                    <div id="a" style="grid-column:{gc};height:24px;">A</div>
                    <div id="b" style="height:24px;">B</div>
                  </div>
                </body></html>"#
            )
        };
        let d_neg = parse_html5(&mk("1 / -1"));
        let d_imp = parse_html5(&mk("2 / span 2"));
        let s_neg = layout_document_v2(&d_neg, "", &env);
        let s_imp = layout_document_v2(&d_imp, "", &env);
        let a_neg = s_neg.bounds_of(d_neg.get_element_by_id("a").unwrap()).unwrap();
        let a_imp = s_imp.bounds_of(d_imp.get_element_by_id("a").unwrap()).unwrap();
        let b_imp = s_imp.bounds_of(d_imp.get_element_by_id("b").unwrap()).unwrap();
        assert_eq!(a_neg.2, c1 + c2, "grid-column 1/-1 must span both columns");
        assert_eq!(a_imp.0, c1, "grid-column 2/span 2 must start at col 2");
        assert!(b_imp.1 >= 24, "non-dense cursor must advance past col 2");
        assert_ne!(a_neg.0, a_imp.0);
    }
}

#[test]
fn law12_flex_grow_order_and_stretch_with_aspect_ratio() {
    let mut rng = SplitMix64(0x211A_0012);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let cont_w = rng.range_u32(400, 520);
        let fixed_w = rng.range_u32(60, 100);
        let html = format!(
            r#"<!doctype html><html><body style="margin:0;">
              <div style="display:flex;width:{cont_w}px;height:140px;align-items:stretch;">
                <div id="grow" style="flex:1;order:2;aspect-ratio:2/1;">G</div>
                <div id="fix" style="width:{fixed_w}px;order:1;height:30px;">F</div>
              </div>
            </body></html>"#
        );
        let doc = parse_html5(&html);
        let sc = layout_document_v2(&doc, "", &env);
        let g = sc.bounds_of(doc.get_element_by_id("grow").unwrap()).unwrap();
        let f = sc.bounds_of(doc.get_element_by_id("fix").unwrap()).unwrap();
        assert_eq!(f.0, 0, "order:1 must precede order:2");
        assert_eq!(g.0, fixed_w, "order:2 starts after fixed item");
        assert_eq!(g.2, cont_w - fixed_w, "flex:1 fills remaining main axis");
        assert_eq!(g.3, 140, "align-self:stretch still stretches auto cross with aspect-ratio");
        assert_ne!(g.0, f.0);
    }
}

#[test]
fn law13_signed_hit_region_negative_margins_no_truncation() {
    let mut rng = SplitMix64(0x211A_0013);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let neg_x1 = rng.range_i32(-28, -4);
        let neg_y1 = rng.range_i32(-24, -5);
        let mut neg_x2 = rng.range_i32(-28, -4);
        if neg_x2 == neg_x1 {
            neg_x2 -= 3;
        }
        let mk = |mx: i32, my: i32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div id="neg" style="margin:{my}px 0 0 {mx}px;width:100px;height:40px;">N</div>
                </body></html>"#
            )
        };
        let d1 = parse_html5(&mk(neg_x1, neg_y1));
        let d2 = parse_html5(&mk(neg_x2, neg_y1));
        let s1 = layout_document_v2(&d1, "", &env);
        let s2 = layout_document_v2(&d2, "", &env);
        let id1 = d1.get_element_by_id("neg").unwrap();
        let id2 = d2.get_element_by_id("neg").unwrap();

        let clipped = s1.bounds_of(id1).unwrap();
        assert_eq!(clipped.0, 0);
        assert_eq!(clipped.1, 0);

        let raw1 = s1.signed_bounds_of(id1).unwrap();
        let raw2 = s2.signed_bounds_of(id2).unwrap();
        assert!((raw1.0 - neg_x1 as f32).abs() < 0.01, "raw1={raw1:?} neg=({neg_x1},{neg_y1})");
        assert!((raw1.1 - neg_y1 as f32).abs() < 0.01, "raw1={raw1:?} neg=({neg_x1},{neg_y1})");
        assert!((raw1.2 - 100.0).abs() < 0.01);
        assert!((raw1.3 - 40.0).abs() < 0.01);
        assert!((raw2.0 - neg_x2 as f32).abs() < 0.01);
        assert_ne!(raw1.0, raw2.0, "signed raw_x must distinguish negative margins");
    }
}

#[test]
fn law14_flex_wrap_reverse_cross_stacking_and_min_content_wrap() {
    let mut rng = SplitMix64(0x211A_0014);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let box_h = rng.range_u32(16, 26);
        let pad_v = rng.range_u32(6, 12);
        let mk = |wrap_val: &str| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div id="fl" style="display:flex;flex-wrap:{wrap_val};height:{box_h}px;">
                    <div id="a" style="padding:{pad_v}px 4px;">x</div>
                    <div id="b"></div>
                  </div>
                </body></html>"#
            )
        };
        let d_norm = parse_html5(&mk("wrap"));
        let d_rev = parse_html5(&mk("wrap-reverse"));
        let s_norm = layout_document_v2(&d_norm, "", &env);
        let s_rev = layout_document_v2(&d_rev, "", &env);
        let a_norm = s_norm.signed_bounds_of(d_norm.get_element_by_id("a").unwrap()).unwrap();
        let a_rev = s_rev.signed_bounds_of(d_rev.get_element_by_id("a").unwrap()).unwrap();
        assert!((a_norm.1 - 0.0).abs() < 0.01, "wrap keeps y=0: {a_norm:?}");
        assert!(
            a_rev.1 < 0.0,
            "wrap-reverse with overflowing cross line must stack upward (y<0): {a_rev:?}"
        );
        assert!(
            (a_rev.1 + a_rev.3 - box_h as f32).abs() < 0.1,
            "wrap-reverse line bottom must align to container cross-start: {a_rev:?}"
        );
        assert_ne!(a_norm.1, a_rev.1);
    }
}

#[test]
fn law15_grid_max_width_clamping_and_implicit_row_placement() {
    let mut rng = SplitMix64(0x211A_0015);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let mw = rng.range_u32(110, 220);
        let h_a = rng.range_u32(18, 30);
        let h_b = rng.range_u32(22, 34);
        let mk = |max_attr: &str| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div id="g" style="display:grid;{max_attr}">
                    <div id="c1" style="height:{h_a}px;">A</div>
                    <div id="c2" style="height:{h_b}px;">B</div>
                    <div id="sp" style="grid-row:1 / 3;">S</div>
                  </div>
                </body></html>"#
            )
        };
        let d_unbounded = parse_html5(&mk(""));
        let d_capped = parse_html5(&mk(&format!("max-width:{mw}px;")));
        let s_unb = layout_document_v2(&d_unbounded, "", &env);
        let s_cap = layout_document_v2(&d_capped, "", &env);
        let c1_unb = s_unb.bounds_of(d_unbounded.get_element_by_id("c1").unwrap()).unwrap();
        let c1_cap = s_cap.bounds_of(d_capped.get_element_by_id("c1").unwrap()).unwrap();
        let sp_cap = s_cap.bounds_of(d_capped.get_element_by_id("sp").unwrap()).unwrap();
        assert_eq!(c1_cap.2, mw, "grid child must respect parent max-width");
        assert_ne!(c1_unb.2, c1_cap.2);
        assert_eq!(sp_cap.1, 0, "grid-row 1/3 starts at row 0");
        assert!(c1_cap.1 >= sp_cap.3, "auto-placed item placed after spanned rows");
    }
}

#[test]
fn law16_flex_pct_height_non_stretch_and_baseline_cross() {
    let mut rng = SplitMix64(0x211A_0016);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let sib_h = rng.range_u32(60, 110);
        let pct_h = rng.range_u32(30, 75);
        let def_h = rng.range_u32(120, 200);
        let mt1 = rng.range_u32(4, 16);
        let mt2 = mt1 + rng.range_u32(10, 24);
        let mk_pct = |ch: &str| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="display:flex;{ch}width:300px;">
                    <div id="sib" style="width:40px;height:{sib_h}px;"></div>
                    <div id="pct" style="width:40px;height:{pct_h}%;"></div>
                  </div>
                </body></html>"#
            )
        };
        let d_auto = parse_html5(&mk_pct(""));
        let d_def = parse_html5(&mk_pct(&format!("height:{def_h}px;")));
        let s_auto = layout_document_v2(&d_auto, "", &env);
        let s_def = layout_document_v2(&d_def, "", &env);
        let p_auto = s_auto.bounds_of(d_auto.get_element_by_id("pct").unwrap()).unwrap();
        let p_def = s_def.bounds_of(d_def.get_element_by_id("pct").unwrap()).unwrap();
        assert_eq!(p_auto.3, 0, "pct height under auto flex must not stretch");
        assert_ne!(p_auto.3, p_def.3);

        let mk_bl = |mt: u32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div id="row" style="display:flex;align-items:baseline;width:300px;">
                    <div id="a" style="width:50px;height:40px;">A</div>
                    <div id="b" style="width:50px;height:40px;margin-top:{mt}px;"></div>
                  </div>
                </body></html>"#
            )
        };
        let d1 = parse_html5(&mk_bl(mt1));
        let d2 = parse_html5(&mk_bl(mt2));
        let r1 = layout_document_v2(&d1, "", &env)
            .bounds_of(d1.get_element_by_id("row").unwrap())
            .unwrap();
        let r2 = layout_document_v2(&d2, "", &env)
            .bounds_of(d2.get_element_by_id("row").unwrap())
            .unwrap();
        assert!(r2.3 > r1.3, "baseline shift must expand row cross size");
        assert_ne!(r1.3, r2.3);
    }
}

#[test]
fn law17_grid_fit_content_aspect_ratio_and_auto_row_pct() {
    let mut rng = SplitMix64(0x211A_0017);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let cw1 = rng.range_u32(70, 120);
        let cw2 = cw1 + rng.range_u32(40, 80);
        let pct_h = rng.range_u32(40, 85);
        let row_h = rng.range_u32(120, 200);
        let mk_fit = |cw: u32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="display:grid;width:600px;">
                    <div id="it" style="width:fit-content;aspect-ratio:1/1;">
                      <div style="width:{cw}px;height:20px;"></div>
                    </div>
                  </div>
                </body></html>"#
            )
        };
        let d1 = parse_html5(&mk_fit(cw1));
        let d2 = parse_html5(&mk_fit(cw2));
        let b1 = layout_document_v2(&d1, "", &env)
            .bounds_of(d1.get_element_by_id("it").unwrap())
            .unwrap();
        let b2 = layout_document_v2(&d2, "", &env)
            .bounds_of(d2.get_element_by_id("it").unwrap())
            .unwrap();
        assert_eq!(b1.2, cw1, "fit-content grid item must not stretch to 600px");
        assert_ne!(b1.2, b2.2);

        let mk_row = |gtr: &str| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="display:grid;width:300px;{gtr}">
                    <div id="p" style="height:{pct_h}%;border:3px solid #333;"></div>
                  </div>
                </body></html>"#
            )
        };
        let da = parse_html5(&mk_row(""));
        let dd = parse_html5(&mk_row(&format!("grid-template-rows:{row_h}px;")));
        let pa = layout_document_v2(&da, "", &env)
            .bounds_of(da.get_element_by_id("p").unwrap())
            .unwrap();
        let pd = layout_document_v2(&dd, "", &env)
            .bounds_of(dd.get_element_by_id("p").unwrap())
            .unwrap();
        assert!(pa.3 <= 12, "auto-row pct height must not blow up: {}", pa.3);
        assert_ne!(pa.3, pd.3);
    }
}

#[test]
fn law18_flex_negative_cross_auto_margin_centering() {
    let mut rng = SplitMix64(0x211A_0018);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let cont_w = rng.range_u32(60, 100);
        let cw1 = cont_w + rng.range_u32(80, 140);
        let cw2 = cw1 + rng.range_u32(40, 90);
        let mk = |cw: u32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="display:flex;flex-direction:column;width:{cont_w}px;">
                    <div id="ov" style="width:{cw}px;height:30px;margin:-5px auto;"></div>
                  </div>
                </body></html>"#
            )
        };
        let d1 = parse_html5(&mk(cw1));
        let d2 = parse_html5(&mk(cw2));
        let s1 = layout_document_v2(&d1, "", &env);
        let s2 = layout_document_v2(&d2, "", &env);
        let b1 = s1.signed_bounds_of(d1.get_element_by_id("ov").unwrap()).unwrap();
        let b2 = s2.signed_bounds_of(d2.get_element_by_id("ov").unwrap()).unwrap();
        let exp1 = (cont_w as f32 - cw1 as f32) / 2.0;
        assert!(b1.0 < 0.0, "overflowing cross auto margin must center negatively");
        assert!((b1.0 - exp1).abs() < 0.1);
        assert_ne!(b1.0, b2.0);
    }
}

#[test]
fn law19_abspos_inset_aspect_ratio_precedence() {
    let mut rng = SplitMix64(0x211A_0019);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let cb_h = rng.range_u32(300, 500);
        let pct_h = rng.range_u32(30, 60);
        let ix1 = rng.range_u32(10, 30);
        let ix2 = ix1 + rng.range_u32(15, 35);
        let h_html = format!(
            r#"<!doctype html><html><body style="margin:0;">
              <div style="position:relative;width:600px;height:{cb_h}px;">
                <div id="a" style="position:absolute;top:-10px;bottom:-10px;
                  left:22px;right:22px;height:{pct_h}%;aspect-ratio:1/1;"></div>
              </div>
            </body></html>"#
        );
        let dh = parse_html5(&h_html);
        let bh = layout_document_v2(&dh, "", &env)
            .signed_bounds_of(dh.get_element_by_id("a").unwrap())
            .unwrap();
        let exp_h = ((f64::from(cb_h) * f64::from(pct_h)) / 100.0).round() as u32;
        assert_eq!(
            bh.2.round() as u32,
            exp_h,
            "height+AR must derive width instead of stretching insets"
        );
        assert_eq!(bh.3.round() as u32, exp_h);

        let mk_w = |ix: u32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="position:relative;width:600px;height:300px;">
                    <div id="b" style="position:absolute;top:-10px;bottom:-10px;
                      left:{ix}px;right:{ix}px;aspect-ratio:1/1;"></div>
                  </div>
                </body></html>"#
            )
        };
        let dw1 = parse_html5(&mk_w(ix1));
        let dw2 = parse_html5(&mk_w(ix2));
        let bw1 = layout_document_v2(&dw1, "", &env)
            .signed_bounds_of(dw1.get_element_by_id("b").unwrap())
            .unwrap();
        let bw2 = layout_document_v2(&dw2, "", &env)
            .signed_bounds_of(dw2.get_element_by_id("b").unwrap())
            .unwrap();
        assert_eq!(bw1.2.round() as u32, 600 - 2 * ix1);
        assert_eq!(bw1.3.round() as u32, 600 - 2 * ix1, "horiz inset+AR must derive height");
        assert_ne!(bw1.3.round() as u32, bw2.3.round() as u32);
    }
}

#[test]
fn law20_word_wrap_rel_right_bottom_and_grid_fr_row_pct() {
    let mut rng = SplitMix64(0x211A_0020);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let rx1 = rng.range_u32(4, 24) as i32;
        let rx2 = rx1 + rng.range_u32(6, 20) as i32;
        let by1 = rng.range_u32(3, 18) as i32;
        let pct_h = rng.range_u32(40, 85);
        let h_bot = rng.range_u32(100, 180);

        let mk_rel = |rx: i32, by: i32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="width:300px;height:100px;">
                    <div id="r" style="position:relative;right:{rx}px;bottom:{by}px;
                      width:40px;height:20px;"></div>
                  </div>
                </body></html>"#
            )
        };
        let dr1 = parse_html5(&mk_rel(rx1, by1));
        let dr2 = parse_html5(&mk_rel(rx2, by1));
        let br1 = layout_document_v2(&dr1, "", &env)
            .signed_bounds_of(dr1.get_element_by_id("r").unwrap())
            .unwrap();
        let br2 = layout_document_v2(&dr2, "", &env)
            .signed_bounds_of(dr2.get_element_by_id("r").unwrap())
            .unwrap();
        assert_eq!(br1.0.round() as i32, -rx1);
        assert_eq!(br1.1.round() as i32, -by1);
        assert_ne!(br1.0, br2.0);

        let g_html = format!(
            r#"<!doctype html><html><body style="margin:0;">
              <div style="display:grid;grid-template-rows:40px 1fr;width:300px;">
                <div id="spanner" style="height:{pct_h}%;grid-row:1 / 3;">flex grid</div>
                <div style="height:{h_bot}px;grid-row:2;"></div>
              </div>
            </body></html>"#
        );
        let dg = parse_html5(&g_html);
        let bg = layout_document_v2(&dg, "", &env)
            .signed_bounds_of(dg.get_element_by_id("spanner").unwrap())
            .unwrap();
        let exp_h = ((40.0 + f64::from(h_bot)) * f64::from(pct_h) / 100.0).round() as u32;
        assert_eq!(bg.3.round() as u32, exp_h);

        let df = parse_html5(
            r#"<!doctype html><html><body style="margin:0;">
              <div style="display:flex;width:33px;">gamma</div>
            </body></html>"#,
        );
        let sc_f = layout_document_v2(&df, "", &env);
        assert!(sc_f.content_h <= 720, "word-only wrap must not tower vertically");
    }
}
