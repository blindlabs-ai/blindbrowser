#![forbid(unsafe_code)]

use blindbrowser::css::css_supports_declaration;
use blindbrowser::css_cascade::{BgImageV2, BgSizeV2, DisplayV2, MediaEnv};
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{ColorRgba, PaintCmd};
use blindbrowser::css_measure::compute_box_styles;
use blindbrowser::html5_tree::parse_html5;

fn splitmix_next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn b64_encode(bytes: &[u8]) -> String {
    const TBL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = *chunk.get(1).unwrap_or(&0);
        let b2 = *chunk.get(2).unwrap_or(&0);
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(TBL[((n >> 18) & 0x3f) as usize] as char);
        out.push(TBL[((n >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 { TBL[((n >> 6) & 0x3f) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TBL[(n & 0x3f) as usize] as char } else { '=' });
    }
    out
}

fn elem_display(html: &str, css: &str, id: &str) -> DisplayV2 {
    let doc = parse_html5(html);
    let env = MediaEnv::new(1280, 720);
    let styles = compute_box_styles(&doc, css, &env);
    let nid = doc.get_element_by_id(id).expect("missing element id");
    styles[nid].display
}

#[test]
fn law_sin4_display_revert_restores_tag_ua_display_counterfactual() {
    assert_eq!(
        elem_display(
            r#"<!doctype html><html><body>
                <div id="d_show" class="show"></div>
                <div id="d_init" class="init"></div>
                <div id="d_unset" class="unset"></div>
                <span id="s_rev" class="rev"></span>
            </body></html>"#,
            r#"
                div { display: none; }
                div.show { display: revert; }
                div.init { display: initial; }
                div.unset { display: unset; }
                span { display: none; }
                span.rev { display: revert; }
            "#,
            "d_show",
        ),
        DisplayV2::Block
    );
    assert_eq!(
        elem_display(
            r#"<!doctype html><html><body><div id="d_init" class="init"></div></body></html>"#,
            "div { display: none; } div.init { display: initial; }",
            "d_init",
        ),
        DisplayV2::Inline
    );
    assert_eq!(
        elem_display(
            r#"<!doctype html><html><body><div id="d_unset" class="unset"></div></body></html>"#,
            "div { display: none; } div.unset { display: unset; }",
            "d_unset",
        ),
        DisplayV2::Inline
    );
    assert_eq!(
        elem_display(
            r#"<!doctype html><html><body><span id="s_rev" class="rev"></span></body></html>"#,
            "span { display: none; } span.rev { display: revert; }",
            "s_rev",
        ),
        DisplayV2::Inline
    );

    // Inline-flex reset check when reverting.
    let doc_if = parse_html5(r#"<!doctype html><html><body><div id="x" class="r"></div></body></html>"#);
    let st_if = compute_box_styles(
        &doc_if,
        "div { display: inline-flex; } div.r { display: revert; }",
        &MediaEnv::new(1280, 720),
    );
    let xid = doc_if.get_element_by_id("x").unwrap();
    assert_eq!(st_if[xid].display, DisplayV2::Block);
    assert!(!st_if[xid].inline_flex);

    // Hidden attribute UA rule preservation on display: revert.
    assert_eq!(
        elem_display(
            r#"<!doctype html><html><body><div id="h" hidden style="display: revert"></div></body></html>"#,
            "",
            "h",
        ),
        DisplayV2::None
    );

    let cases: &[(&str, DisplayV2)] = &[
        ("div", DisplayV2::Block),
        ("p", DisplayV2::Block),
        ("h1", DisplayV2::Block),
        ("h2", DisplayV2::Block),
        ("h3", DisplayV2::Block),
        ("h4", DisplayV2::Block),
        ("h5", DisplayV2::Block),
        ("h6", DisplayV2::Block),
        ("section", DisplayV2::Block),
        ("header", DisplayV2::Block),
        ("nav", DisplayV2::Block),
        ("main", DisplayV2::Block),
        ("footer", DisplayV2::Block),
        ("ul", DisplayV2::Block),
        ("ol", DisplayV2::Block),
        ("li", DisplayV2::Block),
        ("article", DisplayV2::Block),
        ("aside", DisplayV2::Block),
        ("form", DisplayV2::Block),
        ("pre", DisplayV2::Block),
        ("blockquote", DisplayV2::Block),
        ("figure", DisplayV2::Block),
        ("figcaption", DisplayV2::Block),
        ("dl", DisplayV2::Block),
        ("dt", DisplayV2::Block),
        ("dd", DisplayV2::Block),
        ("hr", DisplayV2::Block),
        ("address", DisplayV2::Block),
        ("fieldset", DisplayV2::Block),
        ("details", DisplayV2::Block),
        ("summary", DisplayV2::Block),
        ("table", DisplayV2::Table),
        ("thead", DisplayV2::TableHeaderGroup),
        ("tbody", DisplayV2::TableRowGroup),
        ("tfoot", DisplayV2::TableFooterGroup),
        ("tr", DisplayV2::TableRow),
        ("td", DisplayV2::TableCell),
        ("th", DisplayV2::TableCell),
        ("caption", DisplayV2::TableCaption),
        ("colgroup", DisplayV2::TableColumnGroup),
        ("col", DisplayV2::TableColumn),
        ("span", DisplayV2::Inline),
        ("a", DisplayV2::Inline),
        ("img", DisplayV2::Inline),
        ("strong", DisplayV2::Inline),
        ("em", DisplayV2::Inline),
        ("code", DisplayV2::Inline),
        ("label", DisplayV2::Inline),
        ("small", DisplayV2::Inline),
        ("b", DisplayV2::Inline),
        ("i", DisplayV2::Inline),
        ("u", DisplayV2::Inline),
        ("br", DisplayV2::Inline),
        ("svg", DisplayV2::InlineBlock),
        ("button", DisplayV2::InlineBlock),
        ("input", DisplayV2::InlineBlock),
        ("select", DisplayV2::InlineBlock),
        ("textarea", DisplayV2::InlineBlock),
    ];

    let mut seed = 0x51A4_0001_u64;
    for _ in 0..48 {
        let idx = (splitmix_next(&mut seed) as usize) % cases.len();
        let (tag, expected_ua) = cases[idx];
        let is_void = matches!(tag, "hr" | "br" | "img" | "col" | "input");
        let el_html = if is_void {
            format!("<{tag} id=\"t\" class=\"k\"/>")
        } else {
            format!("<{tag} id=\"t\" class=\"k\">x</{tag}>")
        };
        let html = match tag {
            "thead" | "tbody" | "tfoot" | "caption" | "colgroup" => {
                format!("<!doctype html><html><body><table>{el_html}</table></body></html>")
            }
            "col" => format!("<!doctype html><html><body><table><colgroup>{el_html}</colgroup></table></body></html>"),
            "tr" => format!("<!doctype html><html><body><table><tbody>{el_html}</tbody></table></body></html>"),
            "td" | "th" => format!("<!doctype html><html><body><table><tbody><tr>{el_html}</tr></tbody></table></body></html>"),
            _ => format!("<!doctype html><html><body>{el_html}</body></html>"),
        };
        let css_rev = ".k { display: none; } #t { display: revert; }";
        let css_init = ".k { display: none; } #t { display: initial; }";
        let css_unset = ".k { display: none; } #t { display: unset; }";
        assert_eq!(elem_display(&html, css_rev, "t"), expected_ua, "tag={tag} revert");
        assert_eq!(elem_display(&html, css_init, "t"), DisplayV2::Inline, "tag={tag} initial");
        assert_eq!(elem_display(&html, css_unset, "t"), DisplayV2::Inline, "tag={tag} unset");
    }
}

#[test]
fn law_sin4_background_image_svg_data_uri_cover_and_counterfactuals() {
    assert!(css_supports_declaration("background-image", "none"));
    assert!(css_supports_declaration(
        "background-image",
        "url(data:image/svg+xml;base64,PHN2Zy8+)"
    ));
    assert!(css_supports_declaration("background-size", "cover"));
    assert!(css_supports_declaration("background-position", "bottom"));
    assert!(!css_supports_declaration("background-size", "not-a-size"));

    let env = MediaEnv::new(1280, 720);
    let mut seed = 0x51A4_0002_u64;
    for _ in 0..6 {
        let r = ((splitmix_next(&mut seed) % 160) + 20) as u8;
        let g = ((splitmix_next(&mut seed) % 160) + 20) as u8;
        let b = ((splitmix_next(&mut seed) % 160) + 20) as u8;
        let hex = format!("#{r:02x}{g:02x}{b:02x}");
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="-1156 0 2604 100.5"><path fill="{hex}" d="M-195 0h-942 2604-555L-49 100l-4.5-6.5-61 7-50-70-7 1z"/></svg>"#
        );
        let b64 = b64_encode(svg.as_bytes());
        let html = r#"<!doctype html><html><body style="margin:0;">
            <div id="hero" class="hero"><h1 style="color:#fff;margin:0;">Learn</h1></div>
        </body></html>"#;
        let css_on = format!(
            r#"
            .hero {{ background-color: oklch(45% .09 264); padding-block: 64px; }}
            @media (width >= 768px) {{
                .hero {{
                    background-color: #0000;
                    background-image: url(data:image/svg+xml;base64,{b64});
                    background-size: cover;
                    background-position: bottom;
                    background-repeat: no-repeat;
                    padding-block: 96px;
                }}
            }}
            "#
        );
        let css_off = r#"
            .hero { background-color: oklch(45% .09 264); padding-block: 64px; }
            @media (width >= 768px) {
                .hero { background-color: #0000; background-image: none; padding-block: 96px; }
            }
        "#;

        let doc = parse_html5(html);
        let hero_id = doc.get_element_by_id("hero").unwrap();
        let styles_on = compute_box_styles(&doc, &css_on, &env);
        assert!(matches!(styles_on[hero_id].bg_image, BgImageV2::SvgData(_)));
        assert_eq!(styles_on[hero_id].bg_size, BgSizeV2::Cover);
        assert_eq!(styles_on[hero_id].bg_pos, Some((1, 2)));
        assert_eq!(styles_on[hero_id].background, ColorRgba::TRANSPARENT);

        let scene_on = layout_document_v2(&doc, &css_on, &env);
        let scene_off = layout_document_v2(&doc, css_off, &env);
        let bounds = scene_on.bounds_of(hero_id).expect("hero bounds");
        assert!(bounds.2 >= 1200 && bounds.3 >= 192);

        let target_c = ColorRgba { r, g, b, a: 255 };
        let fills_on: Vec<_> = scene_on
            .paint_cmds
            .iter()
            .filter_map(|cmd| match cmd {
                PaintCmd::FillRect { rect, color, .. } if *color == target_c => Some(*rect),
                _ => None,
            })
            .collect();
        let fills_off = scene_off
            .paint_cmds
            .iter()
            .filter(|cmd| matches!(cmd, PaintCmd::FillRect { color, .. } if *color == target_c))
            .count();
        assert!(!fills_on.is_empty(), "base64 svg bg must emit FillRects in {hex}");
        assert_eq!(fills_off, 0, "counterfactual background-image:none must emit 0 svg fills");
        for fr in fills_on {
            assert!(fr.x >= bounds.0 && fr.x + fr.w <= bounds.0 + bounds.2);
            assert!(fr.y >= bounds.1 && fr.y + fr.h <= bounds.1 + bounds.3);
        }
    }

    // Percent-encoded SVG data URI (longhand + background shorthand) + gradient + bg-clip-text.
    // Delivered via <style> stylesheet (sanitize_inline_style intentionally strips url() in style="...").
    let pct_uri = "data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20viewBox%3D%220%200%2010%2010%22%3E%3Crect%20width%3D%2210%22%20height%3D%2210%22%20fill%3D%22%231e40af%22%2F%3E%3C%2Fsvg%3E";
    let pct_html = r#"<!doctype html><html><body style="margin:0;">
        <div id="pct"></div>
        <div id="sh"></div>
        <div id="grad" style="width:100px;height:40px;background-image:linear-gradient(to right, #0f766e, #14b8a6);"></div>
        <span id="clip" style="background-image:linear-gradient(90deg, #be123c, #fb7185);-webkit-background-clip:text;color:transparent;">Hi</span>
    </body></html>"#;
    let pct_css = format!(
        r#"
        #pct {{ width: 120px; height: 60px; background-image: url('{pct_uri}'); }}
        #sh {{ width: 120px; height: 60px; background: url("{pct_uri}"); }}
        "#
    );
    let doc_pct = parse_html5(pct_html);
    let st_pct = compute_box_styles(&doc_pct, &pct_css, &env);
    let pct_id = doc_pct.get_element_by_id("pct").unwrap();
    let sh_id = doc_pct.get_element_by_id("sh").unwrap();
    assert_eq!(st_pct[pct_id].bg_image, st_pct[sh_id].bg_image, "background shorthand must match longhand");
    let scene_pct = layout_document_v2(&doc_pct, &pct_css, &env);
    let blue_fills = scene_pct
        .paint_cmds
        .iter()
        .filter(|c| {
            matches!(c, PaintCmd::FillRect { color: ColorRgba { r: 0x1e, g: 0x40, b: 0xaf, a: 255 }, .. })
        })
        .count();
    let has_teal = scene_pct.paint_cmds.iter().any(|c| {
        matches!(c, PaintCmd::FillRect { color: ColorRgba { r: 0x0f, g: 0x76, b: 0x6e, a: 255 }, .. })
    });
    assert!(blue_fills >= 2, "percent-encoded data:image/svg+xml must paint in both longhand and shorthand (got {blue_fills})");
    assert!(has_teal, "background-image linear-gradient must paint");
    let clip_id = doc_pct.get_element_by_id("clip").unwrap();
    assert_eq!(st_pct[clip_id].color, ColorRgba { r: 0xbe, g: 0x12, b: 0x3c, a: 255 });

    // Fail-closed malformed / non-UTF-8 / oversized data:image/svg+xml via stylesheet must never panic or paint.
    let huge_b64 = "A".repeat(400 * 1024);
    let bad_html = r#"<!doctype html><html><body style="margin:0;">
        <div id="b1"></div>
        <div id="b2"></div>
        <div id="b3"></div>
        <div id="b4"></div>
    </body></html>"#;
    let bad_css = format!(
        r#"
        #b1 {{ width: 80px; height: 40px; background-image: url(data:image/svg+xml;base64,!!!); }}
        #b2 {{ width: 80px; height: 40px; background-image: url(data:image/svg+xml;base64,/w==); }}
        #b3 {{ width: 80px; height: 40px; background-image: url(data:image/svg+xml;base64,{huge_b64}); }}
        #b4 {{ width: 80px; height: 40px; background-image: url(https://example.invalid/remote.svg); }}
        "#
    );
    let doc_bad = parse_html5(bad_html);
    let st_bad = compute_box_styles(&doc_bad, &bad_css, &env);
    let b4_id = doc_bad.get_element_by_id("b4").unwrap();
    assert_eq!(st_bad[b4_id].bg_image, BgImageV2::None, "remote url() must never be fetched or stored as SvgData");
    let scene_bad = layout_document_v2(&doc_bad, &bad_css, &env);
    let scene_bad_clean = layout_document_v2(&doc_bad, "", &env);
    let bad_fills: Vec<_> = scene_bad
        .paint_cmds
        .iter()
        .filter(|c| matches!(c, PaintCmd::FillRect { .. }))
        .collect();
    let clean_fills: Vec<_> = scene_bad_clean
        .paint_cmds
        .iter()
        .filter(|c| matches!(c, PaintCmd::FillRect { .. }))
        .collect();
    assert_eq!(
        bad_fills, clean_fills,
        "malformed/oversized/remote svg background-image must emit 0 FillRects beyond canvas bg"
    );
}
