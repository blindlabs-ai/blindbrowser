//! Counterfactual CSS 2.1 visibility, sizing, float/clear, <pre> IFC, and SVG coalescing laws.

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::{BoxSizingV2, ClearV2, FloatV2, MediaEnv};
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{ColorRgba, PaintCmd};
use blindbrowser::css_measure::compute_box_styles;
use blindbrowser::html5_tree::parse_html5;
use blindbrowser::svg_raster::rasterize_svg_rgba;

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
        lo + (self.next_u64() as u32 % (hi - lo + 1))
    }
}

fn find_text_xy(cmds: &[PaintCmd], needle: &str) -> Option<(u32, u32)> {
    cmds.iter().find_map(|c| match c {
        PaintCmd::TextRun { x, y, text, .. } if text.contains(needle) => Some((*x, *y)),
        _ => None,
    })
}

fn count_fill_color(cmds: &[PaintCmd], target: ColorRgba) -> usize {
    cmds.iter()
        .filter(|c| matches!(c, PaintCmd::FillRect { color, .. } if *color == target))
        .count()
}

#[test]
fn pre_inline_formatting_context_preserves_lines_and_inline_elements() {
    let mut rng = SplitMix64(0x5052_455F_4946_4331);
    let env = MediaEnv::new(1280, 720);
    for _ in 0..8 {
        let indent = rng.range_u32(2, 8) as usize;
        let pad = " ".repeat(indent);
        let tag_n = rng.range_u32(10, 99);
        let html = format!(
            concat!(
                "<!doctype html><html><body style=\"margin:0;\">",
                "<pre id=\"syn\" style=\"margin:0;font-size:16px;\">\n",
                "SELECT <em id=\"em1\"><code>col_{n}</code></em>\n",
                "{pad}FROM <var id=\"v1\">tbl_{n}</var>\n",
                "</pre>",
                "<div id=\"after\">AFTER_{n}</div>",
                "</body></html>"
            ),
            n = tag_n,
            pad = pad
        );
        let doc = parse_html5(&html);
        let sc_inline = layout_document_v2(&doc, "", &env);
        let sc_block = layout_document_v2(&doc, "em, var { display: block; }", &env);

        let sel_xy = find_text_xy(&sc_inline.paint_cmds, "SELECT").expect("SELECT");
        let col_xy = find_text_xy(&sc_inline.paint_cmds, &format!("col_{tag_n}")).expect("col");
        let from_xy = find_text_xy(&sc_inline.paint_cmds, "FROM").expect("FROM");
        let tbl_xy = find_text_xy(&sc_inline.paint_cmds, &format!("tbl_{tag_n}")).expect("tbl");

        // Inline children inside <pre> stay on the same line, and literal indent is preserved.
        assert_eq!(sel_xy.1, col_xy.1);
        assert!(col_xy.0 > sel_xy.0);
        assert!(from_xy.1 > sel_xy.1);
        assert_eq!(from_xy.1, tbl_xy.1);
        assert!(from_xy.0 > 0);
        assert!(tbl_xy.0 > from_xy.0);

        // Counterfactual: forcing inline tags to block drops #after lower than inline <pre>.
        let after_id = doc.get_element_by_id("after").expect("after");
        let y_in = sc_inline.bounds_of(after_id).expect("after inline").1;
        let y_bl = sc_block.bounds_of(after_id).expect("after block").1;
        assert!(y_in < y_bl);
        assert_ne!(y_in, y_bl);
    }
}

#[test]
fn float_clear_and_pseudo_clearfix_counterfactual_laws() {
    let mut rng = SplitMix64(0x464C_4F41_545F_434C);
    let env = MediaEnv::new(1280, 720);
    for _ in 0..8 {
        let lw = rng.range_u32(140, 240);
        let rw = rng.range_u32(180, 300);
        let lh = rng.range_u32(70, 120);
        let html = format!(
            concat!(
                "<!doctype html><html><body style=\"margin:0;\">",
                "<div id=\"wrap\" class=\"cf\" style=\"width:900px;\">",
                "<div id=\"logo\" style=\"float:left;width:{lw}px;height:{lh}px;",
                "background:#112233;\">L</div>",
                "<div id=\"tag\" style=\"float:right;width:{rw}px;height:40px;",
                "background:#223344;\">R</div>",
                "</div>",
                "<div id=\"menu\" class=\"menu\">",
                "<ul id=\"nav\" style=\"margin:0;padding:0;overflow:hidden;\">",
                "<li id=\"li1\" style=\"float:left;width:80px;height:30px;\">Home</li>",
                "<li id=\"li2\" style=\"float:left;width:90px;height:30px;\">Docs</li>",
                "<li id=\"li3\" style=\"float:right;width:100px;height:30px;\">Search</li>",
                "</ul>",
                "</div>",
                "<dl id=\"ids\" style=\"margin:0;\">",
                "<dt id=\"dt1\" style=\"float:left;clear:left;width:60px;height:22px;\">RFC:</dt>",
                "<dd id=\"dd1\" style=\"float:left;margin:0 0 0 12px;width:140px;height:22px;\">",
                "9110</dd>",
                "<dt id=\"dt2\" style=\"float:left;clear:left;width:60px;height:22px;\">Date:</dt>",
                "<dd id=\"dd2\" style=\"float:left;margin:0 0 0 12px;width:140px;height:22px;\">",
                "2022</dd>",
                "</dl>",
                "<h1 id=\"hdr\" style=\"clear:both;margin:0;\">Title</h1>",
                "</body></html>"
            ),
            lw = lw,
            lh = lh,
            rw = rw
        );
        let doc = parse_html5(&html);
        let css = concat!(
            "\u{feff}:root { color: #112233; }\n",
            ".cf::after { content: \"\"; display: table; clear: both; }",
            ".menu::before { content: \"\"; display: block; clear: both; }"
        );
        let st = compute_box_styles(&doc, css, &env);
        let sc_float = layout_document_v2(&doc, css, &env);
        let sc_none = layout_document_v2(
            &doc,
            &format!("{css}\n#logo, #tag, #nav li, #ids dt, #ids dd {{ float: none !important; }}"),
            &env,
        );

        let wrap_id = doc.get_element_by_id("wrap").expect("wrap");
        let logo_id = doc.get_element_by_id("logo").expect("logo");
        let tag_id = doc.get_element_by_id("tag").expect("tag");
        let menu_id = doc.get_element_by_id("menu").expect("menu");
        let nav_id = doc.get_element_by_id("nav").expect("nav");
        let li1_id = doc.get_element_by_id("li1").expect("li1");
        let li2_id = doc.get_element_by_id("li2").expect("li2");
        let li3_id = doc.get_element_by_id("li3").expect("li3");
        let dt1_id = doc.get_element_by_id("dt1").expect("dt1");
        let dd1_id = doc.get_element_by_id("dd1").expect("dd1");
        let dt2_id = doc.get_element_by_id("dt2").expect("dt2");
        let dd2_id = doc.get_element_by_id("dd2").expect("dd2");
        let hdr_id = doc.get_element_by_id("hdr").expect("hdr");

        assert_eq!(st[logo_id].float_mode, FloatV2::Left);
        assert_eq!(st[tag_id].float_mode, FloatV2::Right);
        assert_eq!(st[wrap_id].clear_after, ClearV2::Both);
        assert_eq!(st[menu_id].clear_before, ClearV2::Both);

        // Side-by-side floats and clearfix height expansion.
        let b_wrap = sc_float.bounds_of(wrap_id).expect("wrap");
        let b_logo = sc_float.bounds_of(logo_id).expect("logo");
        let b_tag = sc_float.bounds_of(tag_id).expect("tag");
        assert_eq!(b_logo.1, b_tag.1);
        assert_eq!(b_tag.0, 900 - rw);
        assert!(b_wrap.3 >= lh);

        // overflow:hidden nav bar contains all floated <li> items in a single horizontal row.
        let b_nav = sc_float.bounds_of(nav_id).expect("nav");
        let b_li1 = sc_float.bounds_of(li1_id).expect("li1");
        let b_li2 = sc_float.bounds_of(li2_id).expect("li2");
        let b_li3 = sc_float.bounds_of(li3_id).expect("li3");
        assert_eq!(b_li1.1, b_li2.1);
        assert_eq!(b_li1.1, b_li3.1);
        assert_eq!(b_li2.0, 80);
        assert_eq!(b_li3.0, 1280 - 100);
        assert_eq!(b_nav.3, 30);

        // dl dt/dd float + clear:left forms two compact rows; clear:both heading follows below.
        let b_dt1 = sc_float.bounds_of(dt1_id).expect("dt1");
        let b_dd1 = sc_float.bounds_of(dd1_id).expect("dd1");
        let b_dt2 = sc_float.bounds_of(dt2_id).expect("dt2");
        let b_dd2 = sc_float.bounds_of(dd2_id).expect("dd2");
        let b_hdr_f = sc_float.bounds_of(hdr_id).expect("hdr float");
        let b_hdr_n = sc_none.bounds_of(hdr_id).expect("hdr none");
        assert_eq!(b_dt1.1, b_dd1.1);
        assert_eq!(b_dt2.1, b_dd2.1);
        assert!(b_dt2.1 >= b_dt1.1 + 22);
        assert!(b_dd1.0 >= 60);
        assert!(b_dd2.0 >= 60);
        assert!(b_hdr_f.1 < b_hdr_n.1);
        assert_ne!(b_hdr_f.1, b_hdr_n.1);
    }
}

#[test]
fn box_sizing_fixed_pct_shrink_pct_and_img_height_only_laws() {
    let mut rng = SplitMix64(0x424F_585F_5349_5A45);
    let env = MediaEnv::new(1280, 720);
    for _ in 0..8 {
        let max_w = rng.range_u32(500, 740);
        let pad_r = rng.range_u32(180, 320);
        let img_h = rng.range_u32(20, 48);
        let html = format!(
            concat!(
                "<!doctype html><html><body style=\"margin:0;\">",
                "<div id=\"cb_box\" style=\"max-width:{max_w}px;padding-right:{pad_r}px;\">",
                "<div id=\"cb_kid\" style=\"background:#334455;\">Content</div>",
                "</div>",
                "<div id=\"toc\" style=\"position:fixed;width:25%;top:0;right:0;\">TOC</div>",
                "<header style=\"display:flex;width:1280px;\">",
                "<div id=\"mi1\" style=\"display:inline-flex;flex:none;\">",
                "<a id=\"a1\" href=\"/docs\" style=\"width:100%;\">Docs</a>",
                "</div>",
                "<div id=\"mi2\" style=\"display:inline-flex;flex:none;\">",
                "<a id=\"a2\" href=\"/pkg\" style=\"width:100%;\">Packages</a>",
                "</div>",
                "</header>",
                "<img id=\"logo_h\" src=\"logo.png\" style=\"height:{img_h}px;\"/>",
                "<img id=\"logo_bare\" src=\"bare.png\"/>",
                "</body></html>"
            ),
            max_w = max_w,
            pad_r = pad_r,
            img_h = img_h
        );
        let doc = parse_html5(&html);
        let sc_cb = layout_document_v2(&doc, "", &env);
        let sc_bb = layout_document_v2(&doc, "#cb_box { box-sizing: border-box; }", &env);
        let st_cb = compute_box_styles(&doc, "", &env);
        let st_bb = compute_box_styles(&doc, "#cb_box { box-sizing: border-box; }", &env);

        let cb_id = doc.get_element_by_id("cb_box").expect("cb_box");
        let kid_id = doc.get_element_by_id("cb_kid").expect("cb_kid");
        let toc_id = doc.get_element_by_id("toc").expect("toc");
        let mi1_id = doc.get_element_by_id("mi1").expect("mi1");
        let mi2_id = doc.get_element_by_id("mi2").expect("mi2");
        let logo_h_id = doc.get_element_by_id("logo_h").expect("logo_h");
        let logo_bare_id = doc.get_element_by_id("logo_bare").expect("logo_bare");

        assert_eq!(st_cb[cb_id].box_sizing, BoxSizingV2::ContentBox);
        assert_eq!(st_bb[cb_id].box_sizing, BoxSizingV2::BorderBox);

        // ContentBox gives kid full max_w; BorderBox subtracts pad_r from max_w.
        let w_kid_cb = sc_cb.bounds_of(kid_id).expect("kid_cb").2;
        let w_kid_bb = sc_bb.bounds_of(kid_id).expect("kid_bb").2;
        assert_eq!(w_kid_cb, max_w);
        assert_eq!(w_kid_bb, max_w - pad_r);
        assert_ne!(w_kid_cb, w_kid_bb);

        // position: fixed % width resolves against viewport_w (1280 * 25% = 320), not parent width.
        let toc_w = sc_cb.bounds_of(toc_id).expect("toc").2;
        assert_eq!(toc_w, 320);

        // shrink-to-fit inline-flex item ignores child width: 100% during intrinsic sizing.
        let b_mi1 = sc_cb.bounds_of(mi1_id).expect("mi1");
        let b_mi2 = sc_cb.bounds_of(mi2_id).expect("mi2");
        assert!(b_mi1.2 < 200);
        assert!(b_mi2.2 < 200);
        assert_eq!(b_mi2.0, b_mi1.0 + b_mi1.2);
        assert!(b_mi2.0 + b_mi2.2 < 1280);

        // height-only <img> scales width cleanly instead of defaulting to 300px; bare is 300x150.
        let b_lh = sc_cb.bounds_of(logo_h_id).expect("logo_h");
        let b_lb = sc_cb.bounds_of(logo_bare_id).expect("logo_bare");
        assert_eq!(b_lh.2, img_h * 2);
        assert_eq!(b_lh.3, img_h);
        assert_eq!((b_lb.2, b_lb.3), (300, 150));
        assert_ne!(b_lh.2, b_lb.2);
    }
}

#[test]
fn svg_line_and_scanline_coalescing_reduces_cmds_with_exact_raster() {
    let mut rng = SplitMix64(0x5356_475F_434F_414C);
    let env = MediaEnv::new(800, 600);
    for _ in 0..8 {
        let w = rng.range_u32(40, 100);
        let h = rng.range_u32(30, 80);
        let svg_xml = format!(
            concat!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" viewBox=\"0 0 100 100\">",
                "<line x1=\"5\" y1=\"10\" x2=\"95\" y2=\"10\" ",
                "stroke=\"#114477\" stroke-width=\"2\"/>",
                "<line x1=\"20\" y1=\"15\" x2=\"20\" y2=\"85\" ",
                "stroke=\"#114477\" stroke-width=\"2\"/>",
                "<polygon points=\"10,20 {w},20 {w},{h} 10,{h}\" fill=\"#22aa55\"/>",
                "</svg>"
            ),
            w = w,
            h = h
        );
        let html = format!(
            concat!(
                "<!doctype html><html><body style=\"margin:0;\">",
                "<div style=\"width:120px;height:120px;\">{svg}</div>",
                "<div style=\"width:120px;height:1px;overflow:hidden;\">{svg}</div>",
                "</body></html>"
            ),
            svg = svg_xml
        );
        let doc = parse_html5(&html);
        let sc = layout_document_v2(&doc, "", &env);

        let line_c = ColorRgba { r: 0x11, g: 0x44, b: 0x77, a: 255 };
        let poly_c = ColorRgba { r: 0x22, g: 0xaa, b: 0x55, a: 255 };
        // Two axis-aligned lines -> 2 FillRects; axis-aligned polygon -> 1 coalesced FillRect.
        // Plus clipped 1px-high container emits 0 SVG cmds.
        assert_eq!(count_fill_color(&sc.paint_cmds, line_c), 2);
        assert_eq!(count_fill_color(&sc.paint_cmds, poly_c), 1);

        let (_, _, rgba1) = rasterize_svg_rgba(&svg_xml, 100, 100).expect("raster1");
        let svg2 = svg_xml.replace("#22aa55", "#33bb66");
        let (_, _, rgba2) = rasterize_svg_rgba(&svg2, 100, 100).expect("raster2");
        assert_ne!(rgba1, rgba2);
        let green_px = rgba1
            .chunks_exact(4)
            .filter(|px| px[0] == 0x22 && px[1] == 0xaa && px[2] == 0x55 && px[3] == 255)
            .count();
        assert_eq!(green_px, ((w - 10) * (h - 20)) as usize);
    }
}
