//! Counterfactual laws for SVG <foreignObject> HTML text & box-label painting
//! in src/render/svg_raster.rs (Mermaid v11 / flowchart labels).

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::MediaEnv;
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{ColorRgba, PaintCmd, RectU32};
use blindbrowser::css_text::text_width_px;
use blindbrowser::html5_tree::parse_html5;
use blindbrowser::html_dom::{NodeId, NodeKind};
use blindbrowser::svg_raster::compile_svg_element;

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn range_u32(&mut self, lo: u32, hi: u32) -> u32 {
        let span = hi.saturating_sub(lo).saturating_add(1);
        lo.saturating_add((self.next_u64() % u64::from(span)) as u32)
    }
}

fn find_first_svg(doc: &blindbrowser::html_dom::Document) -> NodeId {
    doc.nodes
        .iter()
        .find_map(|n| match &n.kind {
            NodeKind::Element(el) if el.tag == "svg" => Some(n.id),
            _ => None,
        })
        .expect("svg element")
}

fn blend_pixel(buf: &mut [u8], w: u32, h: u32, x: u32, y: u32, c: ColorRgba) {
    if x >= w || y >= h || c.a == 0 {
        return;
    }
    let idx = (y as usize * w as usize + x as usize) * 4;
    let a = u16::from(c.a);
    let inv = 255u16 - a;
    if let Some(px) = buf.get_mut(idx..idx + 4) {
        px[0] = ((u16::from(c.r) * a + u16::from(px[0]) * inv) / 255) as u8;
        px[1] = ((u16::from(c.g) * a + u16::from(px[1]) * inv) / 255) as u8;
        px[2] = ((u16::from(c.b) * a + u16::from(px[2]) * inv) / 255) as u8;
        px[3] = 255;
    }
}

/// Deterministic PaintCmd-to-RGBA rasterizer so tests assert real pixel diffs.
fn raster_cmds_rgba(cmds: &[PaintCmd], w: u32, h: u32) -> Vec<u8> {
    let mut buf = vec![255u8; w as usize * h as usize * 4];
    for cmd in cmds {
        match cmd {
            PaintCmd::FillRect { rect, color, .. } => {
                let x1 = rect.x.saturating_add(rect.w).min(w);
                let y1 = rect.y.saturating_add(rect.h).min(h);
                for y in rect.y..y1 {
                    for x in rect.x..x1 {
                        blend_pixel(&mut buf, w, h, x, y, *color);
                    }
                }
            }
            PaintCmd::TextRun { x, y, text, color, font_size, bold } => {
                let tw = text_width_px(text, *font_size, *bold).max(1);
                let step = if *bold { 1 } else { 2 };
                let x1 = x.saturating_add(tw).min(w);
                let y1 = y.saturating_add(*font_size).min(h);
                let mut row = *y;
                while row < y1 {
                    let mut col = *x;
                    while col < x1 {
                        if (col.wrapping_sub(*x) % 3) != 2 {
                            blend_pixel(&mut buf, w, h, col, row, *color);
                        }
                        col = col.saturating_add(1);
                    }
                    row = row.saturating_add(step);
                }
            }
            _ => {}
        }
    }
    buf
}

fn count_dark_pixels(buf: &[u8], w: u32, x0: u32, y0: u32, x1: u32, y1: u32) -> usize {
    let mut count = 0usize;
    for y in y0..y1 {
        for x in x0..x1 {
            let idx = (y as usize * w as usize + x as usize) * 4;
            if let Some(px) = buf.get(idx..idx + 3) {
                if px[0] < 64 && px[1] < 64 && px[2] < 64 {
                    count = count.saturating_add(1);
                }
            }
        }
    }
    count
}

#[test]
fn foreign_object_paints_dark_label_inside_cyan_rect() {
    let svg_label = r##"<svg width="200" height="80"><rect width="200" height="80" fill="#e0f7fa"/><g transform="translate(20, 20)"><foreignObject width="160" height="40"><div><span style="color:#111">Client</span></div></foreignObject></g></svg>"##;
    let svg_empty = r##"<svg width="200" height="80"><rect width="200" height="80" fill="#e0f7fa"/><g transform="translate(20, 20)"><foreignObject width="160" height="40"></foreignObject></g></svg>"##;

    let doc_label = parse_html5(svg_label);
    let doc_empty = parse_html5(svg_empty);
    let fo_elem = doc_label.nodes.iter().find_map(|n| match &n.kind {
        NodeKind::Element(el) if el.tag.eq_ignore_ascii_case("foreignobject") => {
            Some(el.tag.clone())
        }
        _ => None,
    });
    assert_eq!(fo_elem.as_deref(), Some("foreignObject"));

    let dst = RectU32 { x: 0, y: 0, w: 200, h: 80 };
    let cmds_label = compile_svg_element(&doc_label, find_first_svg(&doc_label), dst);
    let cmds_empty = compile_svg_element(&doc_empty, find_first_svg(&doc_empty), dst);

    let px_label = raster_cmds_rgba(&cmds_label, 200, 80);
    let px_empty = raster_cmds_rgba(&cmds_empty, 200, 80);
    assert_ne!(px_label, px_empty, "foreignObject label must alter rendered pixels");

    let dark_in_box = count_dark_pixels(&px_label, 200, 20, 20, 180, 60);
    let dark_empty = count_dark_pixels(&px_empty, 200, 20, 20, 180, 60);
    assert_eq!(dark_empty, 0);
    assert!(dark_in_box > 20, "expected dark text pixels inside box, got {}", dark_in_box);

    let run = cmds_label.iter().find_map(|c| match c {
        PaintCmd::TextRun { x, y, text, color, .. } => Some((*x, *y, text.as_str(), *color)),
        _ => None,
    });
    let (tx, ty, text, color) = run.expect("TextRun for Client");
    assert_eq!(text, "Client");
    assert_eq!(color, ColorRgba { r: 0x11, g: 0x11, b: 0x11, a: 255 });
    assert!((20..180).contains(&tx), "tx={} outside box", tx);
    assert!((20..60).contains(&ty), "ty={} outside box", ty);
}

#[test]
fn foreign_object_honors_splitmix_translations_and_scale() {
    let mut rng = SplitMix64(0x2026_1220_0022_f002);
    let dst = RectU32 { x: 0, y: 0, w: 320, h: 200 };

    for _ in 0..16 {
        let dx1 = rng.range_u32(4, 90);
        let dy1 = rng.range_u32(4, 60);
        let dx2 = dx1.saturating_add(rng.range_u32(40, 110));
        let dy2 = dy1.saturating_add(rng.range_u32(30, 70));

        let s1 = format!(
            r##"<svg width="320" height="200"><rect width="320" height="200" fill="#e0f7fa"/><g transform="translate({}, {})"><foreignObject width="100" height="36"><div><span style="color:#102030">Node</span></div></foreignObject></g></svg>"##,
            dx1, dy1
        );
        let s2 = format!(
            r##"<svg width="320" height="200"><rect width="320" height="200" fill="#e0f7fa"/><g transform="translate({}, {})"><foreignObject width="100" height="36"><div><span style="color:#102030">Node</span></div></foreignObject></g></svg>"##,
            dx2, dy2
        );

        let d1 = parse_html5(&s1);
        let d2 = parse_html5(&s2);
        let c1 = compile_svg_element(&d1, find_first_svg(&d1), dst);
        let c2 = compile_svg_element(&d2, find_first_svg(&d2), dst);
        let p1 = raster_cmds_rgba(&c1, 320, 200);
        let p2 = raster_cmds_rgba(&c2, 320, 200);
        assert_ne!(p1, p2);

        let xy1 = c1.iter().find_map(|c| match c {
            PaintCmd::TextRun { x, y, .. } => Some((*x, *y)),
            _ => None,
        });
        let xy2 = c2.iter().find_map(|c| match c {
            PaintCmd::TextRun { x, y, .. } => Some((*x, *y)),
            _ => None,
        });
        let (x1, y1) = xy1.expect("first translated label");
        let (x2, y2) = xy2.expect("second translated label");
        assert_eq!(x2.saturating_sub(x1), dx2.saturating_sub(dx1));
        assert_eq!(y2.saturating_sub(y1), dy2.saturating_sub(dy1));
    }

    let scaled = r##"<svg width="320" height="200"><g transform="translate(10, 10) scale(2, 2)"><foreignObject width="80" height="30"><div><span>Big</span></div></foreignObject></g></svg>"##;
    let ds = parse_html5(scaled);
    let cs = compile_svg_element(&ds, find_first_svg(&ds), dst);
    let fs = cs.iter().find_map(|c| match c {
        PaintCmd::TextRun { font_size, .. } => Some(*font_size),
        _ => None,
    });
    assert_eq!(fs, Some(28));
}

#[test]
fn foreign_object_suppresses_style_script_template_and_hidden_subtrees() {
    let svg_visible = r##"<svg width="220" height="80"><rect width="220" height="80" fill="#ffffff"/><foreignObject x="10" y="10" width="200" height="60"><div><style>.a{color:red}</style><script>window.x=1</script><template>Tpl</template><noscript>Ns</noscript><span style="display:none">Hidden</span><span style="visibility:hidden">Invis</span><span style="opacity:0">Zero</span><span>Shown</span></div></foreignObject></svg>"##;
    let svg_hidden_only = r##"<svg width="220" height="80"><rect width="220" height="80" fill="#ffffff"/><foreignObject x="10" y="10" width="200" height="60"><div><style>.a{color:red}</style><script>window.x=1</script><template>Tpl</template><noscript>Ns</noscript><span style="display:none">Hidden</span><span style="visibility:hidden">Invis</span><span style="opacity:0">Zero</span></div></foreignObject></svg>"##;
    let svg_empty = r##"<svg width="220" height="80"><rect width="220" height="80" fill="#ffffff"/><foreignObject x="10" y="10" width="200" height="60"></foreignObject></svg>"##;

    let dst = RectU32 { x: 0, y: 0, w: 220, h: 80 };
    let dv = parse_html5(svg_visible);
    let dh = parse_html5(svg_hidden_only);
    let de = parse_html5(svg_empty);
    let cv = compile_svg_element(&dv, find_first_svg(&dv), dst);
    let ch = compile_svg_element(&dh, find_first_svg(&dh), dst);
    let ce = compile_svg_element(&de, find_first_svg(&de), dst);

    assert_ne!(raster_cmds_rgba(&cv, 220, 80), raster_cmds_rgba(&ch, 220, 80));
    assert_eq!(raster_cmds_rgba(&ch, 220, 80), raster_cmds_rgba(&ce, 220, 80));

    let texts: Vec<&str> = cv
        .iter()
        .filter_map(|c| match c {
            PaintCmd::TextRun { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, vec!["Shown"]);
}

#[test]
fn foreign_object_multiline_bg_font_and_css_cascade() {
    let svg = "<svg width=\"240\" height=\"100\"><g fill=\"none\"><foreignObject x=\"10\" y=\"10\" width=\"220\" height=\"80\"><div style=\"background-color:#eef2ff;text-align:left\"><p style=\"font-size:16px;font-weight:bold;color:#123456\">First   line<br/>Second\tline</p><span style=\"background-color:#fef08a;color:#0f172a\">Edge</span></div></foreignObject></g></svg>";
    let doc = parse_html5(svg);
    let dst = RectU32 { x: 0, y: 0, w: 240, h: 100 };
    let cmds = compile_svg_element(&doc, find_first_svg(&doc), dst);

    let box_bg = ColorRgba { r: 0xee, g: 0xf2, b: 0xff, a: 255 };
    let edge_bg = ColorRgba { r: 0xfe, g: 0xf0, b: 0x8a, a: 255 };
    let first_bg_idx = cmds
        .iter()
        .position(|c| matches!(c, PaintCmd::FillRect { color, .. } if *color == box_bg))
        .expect("block background rect");
    let first_text_idx = cmds
        .iter()
        .position(|c| matches!(c, PaintCmd::TextRun { .. }))
        .expect("first text run");
    assert!(first_bg_idx < first_text_idx, "background rect must precede text");
    assert!(cmds
        .iter()
        .any(|c| matches!(c, PaintCmd::FillRect { color, .. } if *color == edge_bg)));

    let runs: Vec<(&str, u32, bool, ColorRgba, u32)> = cmds
        .iter()
        .filter_map(|c| match c {
            PaintCmd::TextRun { text, font_size, bold, color, y, .. } => {
                Some((text.as_str(), *font_size, *bold, *color, *y))
            }
            _ => None,
        })
        .collect();
    assert_eq!(runs.len(), 3);
    assert_eq!(runs[0].0, "First line");
    assert_eq!(runs[0].1, 16);
    assert!(runs[0].2);
    assert_eq!(runs[0].3, ColorRgba { r: 0x12, g: 0x34, b: 0x56, a: 255 });
    assert_eq!(runs[1].0, "Second line");
    assert!(runs[1].4 > runs[0].4, "br must advance y");
    assert_eq!(runs[2].0, "Edge");
    assert_eq!(runs[2].3, ColorRgba { r: 0x0f, g: 0x17, b: 0x2a, a: 255 });

    // Full stylesheet cascade path: fill="none" on <g> must NOT hide HTML text.
    let html = r##"<!doctype html><html><head><style>.nodeLabel{color:#224466;}.secret{display:none;}</style></head><body><svg width="200" height="80"><rect width="200" height="80" fill="#e0f7fa"/><g fill="none" transform="translate(10, 10)"><foreignObject width="180" height="60"><div><span class="nodeLabel">Gateway</span><span class="secret">Nope</span></div></foreignObject></g></svg></body></html>"##;
    let hdoc = parse_html5(html);
    let scene = layout_document_v2(&hdoc, "", &MediaEnv::new(400, 200));
    let gw = scene.paint_cmds.iter().find_map(|c| match c {
        PaintCmd::TextRun { text, color, .. } if text == "Gateway" => Some(*color),
        _ => None,
    });
    assert_eq!(gw, Some(ColorRgba { r: 0x22, g: 0x44, b: 0x66, a: 255 }));
    assert!(!scene
        .paint_cmds
        .iter()
        .any(|c| matches!(c, PaintCmd::TextRun { text, .. } if text.contains("Nope"))));
}

#[test]
fn foreign_object_zero_extent_and_transparent_color_fallback() {
    let svg = r##"<svg width="200" height="80"><foreignObject x="12" y="14" width="0" height="0"><div><span>ZeroBox</span></div></foreignObject></svg>"##;
    let doc = parse_html5(svg);
    let dst = RectU32 { x: 0, y: 0, w: 200, h: 80 };
    let cmds = blindbrowser::svg_raster::compile_svg_element_with_color(
        &doc,
        find_first_svg(&doc),
        dst,
        ColorRgba::TRANSPARENT,
    );
    let run = cmds.iter().find_map(|c| match c {
        PaintCmd::TextRun { x, y, text, color, .. } => Some((*x, *y, text.as_str(), *color)),
        _ => None,
    });
    assert_eq!(run, Some((12, 14, "ZeroBox", ColorRgba { r: 0x1e, g: 0x29, b: 0x3b, a: 255 })));
}
