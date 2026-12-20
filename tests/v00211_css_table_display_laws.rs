#![forbid(unsafe_code)]

use blindbrowser::css_cascade::MediaEnv;
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{LayoutScene, PaintCmd};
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
}

fn text_pos(scene: &LayoutScene, needle: &str) -> Option<(u32, u32)> {
    scene.paint_cmds.iter().find_map(|cmd| match cmd {
        PaintCmd::TextRun { x, y, text, .. } if text.contains(needle) => Some((*x, *y)),
        _ => None,
    })
}

fn has_text(scene: &LayoutScene, needle: &str) -> bool {
    text_pos(scene, needle).is_some()
}

#[test]
fn law1_anon_table_row_wraps_direct_table_cells_side_by_side() {
    let mut rng = SplitMix64(0x5630_3032_3131_0001);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let s1 = rng.range_u32(100, 999);
        let s2 = rng.range_u32(1000, 9999);
        let a_lbl = format!("AlphaCell_{s1}");
        let b_lbl = format!("BetaCell_{s2}");
        let mk_html = |tbl_disp: &str, cell_disp: &str| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div id="row" style="display:{tbl_disp}">
                    <div id="ca" style="display:{cell_disp}">{a_lbl}</div>
                    <div id="cb" style="display:{cell_disp}">{b_lbl}</div>
                  </div>
                </body></html>"#
            )
        };

        let doc_tbl = parse_html5(&mk_html("table", "table-cell"));
        let sc_tbl = layout_document_v2(&doc_tbl, "", &env);
        let ca_b = sc_tbl.bounds_of(doc_tbl.get_element_by_id("ca").unwrap()).unwrap();
        let cb_b = sc_tbl.bounds_of(doc_tbl.get_element_by_id("cb").unwrap()).unwrap();
        let (xa, ya) = text_pos(&sc_tbl, &a_lbl).expect("cell A text");
        let (xb, yb) = text_pos(&sc_tbl, &b_lbl).expect("cell B text");

        assert!(cb_b.0 > ca_b.0, "cell B x={} must be > cell A x={}", cb_b.0, ca_b.0);
        assert_eq!(cb_b.1, ca_b.1, "cells in anonymous row must share y");
        assert!(xb > xa, "text B x={xb} must be > text A x={xa}");
        assert_eq!(yb, ya, "side-by-side text runs must share baseline y");

        let doc_blk = parse_html5(&mk_html("block", "block"));
        let sc_blk = layout_document_v2(&doc_blk, "", &env);
        let (xb_blk, yb_blk) = text_pos(&sc_blk, &b_lbl).expect("block B text");
        assert_ne!(
            (xb, yb),
            (xb_blk, yb_blk),
            "display:table must differ from stacked display:block"
        );
        assert!(yb_blk > yb, "block B y={yb_blk} must stack below table B y={yb}");
        assert_ne!(sc_tbl.paint_cmds, sc_blk.paint_cmds);
    }
}

#[test]
fn law2_explicit_css_table_row_group_and_row_multi_row_grid() {
    let mut rng = SplitMix64(0x5630_3032_3131_0002);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..8 {
        let k1 = rng.range_u32(100, 999);
        let k2 = rng.range_u32(1000, 9999);
        assert_ne!(k1, k2);
        let mk_html = |seed: u32, w1: u32| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <section style="display:table;">
                    <div style="display:table-header-group;">
                      <div style="display:table-row;">
                        <div id="h1" style="display:table-cell;width:{w1}px;">HdrA_{seed}</div>
                        <div id="h2" style="display:table-cell;">HdrB_{seed}</div>
                      </div>
                    </div>
                    <div style="display:table-row-group;">
                      <div id="r2" style="display:table-row;">
                        <div id="c1" style="display:table-cell;">Row2A_{seed}</div>
                        <div id="c2" style="display:table-cell;">Row2B_{seed}</div>
                      </div>
                    </div>
                  </section>
                </body></html>"#
            )
        };
        let w_s1 = rng.range_u32(90, 140);
        let w_s2 = rng.range_u32(180, 260);
        let d1 = parse_html5(&mk_html(k1, w_s1));
        let d2 = parse_html5(&mk_html(k2, w_s2));
        let s1 = layout_document_v2(&d1, "", &env);
        let s2 = layout_document_v2(&d2, "", &env);

        let h1_b = s1.bounds_of(d1.get_element_by_id("h1").unwrap()).unwrap();
        let h2_b = s1.bounds_of(d1.get_element_by_id("h2").unwrap()).unwrap();
        let c1_b = s1.bounds_of(d1.get_element_by_id("c1").unwrap()).unwrap();
        let c2_b = s1.bounds_of(d1.get_element_by_id("c2").unwrap()).unwrap();

        assert!(h2_b.0 > h1_b.0, "header col 2 must sit right of col 1");
        assert!(c2_b.0 > c1_b.0, "body col 2 must sit right of col 1");
        assert_eq!(c1_b.0, h1_b.0, "body col 1 must align with header col 1");
        assert_eq!(c2_b.0, h2_b.0, "body col 2 must align with header col 2");
        assert!(c1_b.1 > h1_b.1, "row 2 y={} must be > row 1 y={}", c1_b.1, h1_b.1);
        assert_ne!(s1.paint_cmds, s2.paint_cmds);
        let h2_b2 = s2.bounds_of(d2.get_element_by_id("h2").unwrap()).unwrap();
        assert!(h2_b2.0 > h2_b.0, "wider col1 must push col2 further right");
    }
}

#[test]
fn law3_html_tables_and_mixed_css_table_cells_preserve_alignment() {
    let mut rng = SplitMix64(0x5630_3032_3131_0003);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..6 {
        let n = rng.range_u32(10, 99);
        let html = format!(
            r#"<!doctype html><html><body style="margin:0;">
              <table cellspacing="0" cellpadding="0">
                <thead>
                  <tr><th id="th1">Key_{n}</th><th id="th2">Val_{n}</th></tr>
                </thead>
                <tbody>
                  <tr>
                    <td id="td1">Item_{n}</td>
                    <td>
                      <div style="display:table;">
                        <div style="display:table-cell;" id="in1">L_{n}</div>
                        <div style="display:table-cell;" id="in2">R_{n}</div>
                      </div>
                    </td>
                  </tr>
                </tbody>
              </table>
              <div style="display:table;width:100%;">
                <div id="mix_c" style="display:table-cell;">CellPart_{n}</div>
                <div id="mix_b" style="display:block;">BlockPart_{n}</div>
              </div>
            </body></html>"#
        );
        let doc = parse_html5(&html);
        let scene = layout_document_v2(&doc, "", &env);

        let th1 = scene.bounds_of(doc.get_element_by_id("th1").unwrap()).unwrap();
        let th2 = scene.bounds_of(doc.get_element_by_id("th2").unwrap()).unwrap();
        let td1 = scene.bounds_of(doc.get_element_by_id("td1").unwrap()).unwrap();
        let in1 = scene.bounds_of(doc.get_element_by_id("in1").unwrap()).unwrap();
        let in2 = scene.bounds_of(doc.get_element_by_id("in2").unwrap()).unwrap();
        let mix_c = scene.bounds_of(doc.get_element_by_id("mix_c").unwrap()).unwrap();
        let mix_b = scene.bounds_of(doc.get_element_by_id("mix_b").unwrap()).unwrap();

        assert!(th2.0 > th1.0);
        assert!(td1.1 > th1.1);
        assert!(in2.0 > in1.0);
        assert!(mix_b.0 > mix_c.0, "non-cell block inside table wraps in anon cell beside cell");
        assert!(has_text(&scene, &format!("BlockPart_{n}")));
    }
}

#[test]
fn law4_display_none_table_cell_excluded_cleanly() {
    let mut rng = SplitMix64(0x5630_3032_3131_0004);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..6 {
        let tag = rng.range_u32(100, 999);
        let mk_html = |mid_disp: &str| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <div style="display:table;">
                    <div id="c1" style="display:table-cell;">First_{tag}</div>
                    <div id="cm" style="display:{mid_disp};">MiddleWideToken_{tag}</div>
                    <div id="c2" style="display:table-cell;">Last_{tag}</div>
                  </div>
                </body></html>"#
            )
        };
        let doc_vis = parse_html5(&mk_html("table-cell"));
        let doc_hid = parse_html5(&mk_html("none"));
        let sc_vis = layout_document_v2(&doc_vis, "", &env);
        let sc_hid = layout_document_v2(&doc_hid, "", &env);

        assert!(has_text(&sc_vis, &format!("MiddleWideToken_{tag}")));
        assert!(!has_text(&sc_hid, &format!("MiddleWideToken_{tag}")));
        assert!(has_text(&sc_hid, &format!("First_{tag}")));
        assert!(has_text(&sc_hid, &format!("Last_{tag}")));

        let c1_hid = sc_hid.bounds_of(doc_hid.get_element_by_id("c1").unwrap()).unwrap();
        let c2_hid = sc_hid.bounds_of(doc_hid.get_element_by_id("c2").unwrap()).unwrap();
        let c2_vis = sc_vis.bounds_of(doc_vis.get_element_by_id("c2").unwrap()).unwrap();

        assert!(c2_hid.0 > c1_hid.0);
        assert!(c2_hid.0 < c2_vis.0, "hiding middle cell must pull Last cell left");
        assert_ne!(sc_vis.paint_cmds, sc_hid.paint_cmds);
    }
}

#[test]
fn law5_htmx_style_media_table_layout_and_inline_table() {
    let mut rng = SplitMix64(0x5630_3032_3131_0005);
    let css = r#"
      @media (min-width: 45em) {
        .col { display: table-cell; }
        .nav { width: 12rem; }
        .row { display: table; width: 100%; }
      }
      .inline-t { display: inline-table; }
      .inline-c { display: table-cell; }
    "#;

    for _ in 0..4 {
        let id_num = rng.range_u32(1000, 9999);
        let html = format!(
            r#"<!doctype html><html><body style="margin:0;">
              <main>
                <div class="row">
                  <div id="nav" class="2 col nav">NavHeading_{id_num}</div>
                  <div id="body" class="10 col">DocumentationBody_{id_num}</div>
                </div>
                <div>
                  <span>Lead</span>
                  <span class="inline-t">
                    <span class="inline-c" id="it1">T1</span>
                    <span class="inline-c" id="it2">T2</span>
                  </span>
                </div>
              </main>
            </body></html>"#
        );
        let doc = parse_html5(&html);
        let sc_wide = layout_document_v2(&doc, css, &MediaEnv::new(1280, 720));
        let sc_narrow = layout_document_v2(&doc, css, &MediaEnv::new(480, 720));

        let nav_w = sc_wide.bounds_of(doc.get_element_by_id("nav").unwrap()).unwrap();
        let body_w = sc_wide.bounds_of(doc.get_element_by_id("body").unwrap()).unwrap();
        let nav_n = sc_narrow.bounds_of(doc.get_element_by_id("nav").unwrap()).unwrap();
        let body_n = sc_narrow.bounds_of(doc.get_element_by_id("body").unwrap()).unwrap();
        let it1 = sc_wide.bounds_of(doc.get_element_by_id("it1").unwrap()).unwrap();
        let it2 = sc_wide.bounds_of(doc.get_element_by_id("it2").unwrap()).unwrap();

        assert!(body_w.0 > nav_w.0, "desktop docs body must sit right of nav");
        assert_eq!(body_w.1, nav_w.1, "desktop docs row cells must align on y");
        assert!(body_n.1 > nav_n.1, "mobile docs body must stack below nav");
        assert!(it2.0 > it1.0, "inline-table cells must lay out side-by-side");
        assert!(has_text(&sc_wide, &format!("DocumentationBody_{id_num}")));
        assert_ne!(sc_wide.paint_cmds, sc_narrow.paint_cmds);
    }
}

#[test]
fn law6_adjacent_sibling_block_margin_collapsing() {
    let mut rng = SplitMix64(0x211A_9006);
    let env = MediaEnv::new(1280, 720);
    for _ in 0..8 {
        let h1 = rng.range_u32(18, 40);
        let mb1 = rng.range_u32(8, 24);
        let mt2 = rng.range_u32(10, 30);
        let mt_mid = rng.range_u32(4, 18);
        let mb_mid = rng.range_u32(6, 20);
        let h2 = rng.range_u32(16, 36);
        let html = format!(
            r#"<!doctype html><html><body style="margin:0;">
              <div id="wrap" style="margin:0;padding:1px;">
                <div id="b1" style="height:{h1}px;margin:0 0 {mb1}px 0;"></div>
                <div id="empty" style="margin:{mt_mid}px 0 {mb_mid}px 0;"></div>
                <div id="b2" style="height:{h2}px;margin:{mt2}px 0 0 0;"></div>
              </div>
            </body></html>"#
        );
        let doc = parse_html5(&html);
        let sc = layout_document_v2(&doc, "", &env);
        let b1 = sc.bounds_of(doc.get_element_by_id("b1").unwrap()).unwrap();
        let b2 = sc.bounds_of(doc.get_element_by_id("b2").unwrap()).unwrap();
        let wrap = sc.bounds_of(doc.get_element_by_id("wrap").unwrap()).unwrap();
        let expected_gap = mb1.max(mt_mid).max(mb_mid).max(mt2);
        assert_eq!(
            b2.1 - (b1.1 + h1),
            expected_gap,
            "adjacent block margins through empty sibling must collapse to max"
        );
        assert_eq!(wrap.3, h1 + expected_gap + h2 + 2);
    }
}
