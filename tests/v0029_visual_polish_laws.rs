#![forbid(unsafe_code)]

use blindbrowser::css::css_supports_condition;
use blindbrowser::css_cascade::{
    compute_style_v2, parse_stylesheet_v2, DisplayV2, MediaEnv, RuleIndex, StyleV2,
};
use blindbrowser::css_grid_table::layout_document_v2_with_rules;
use blindbrowser::css_layout::{ColorRgba, LayoutScene, PaintCmd, RectU32};
use blindbrowser::css_text::{text_width_px, text_width_px_styled, wrap_text_lines_v2};
use blindbrowser::html5_tree::parse_html5;
use blindbrowser::svg_canvas::compile_svg_element;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn layout_html_css(
    html: &str,
    css: &str,
    env: &MediaEnv,
) -> (Vec<PaintCmd>, Vec<StyleV2>, LayoutScene) {
    let doc = parse_html5(html);
    let rules = parse_stylesheet_v2(css, env);
    let index = RuleIndex::build(&rules);
    let (scene, styles, _) = layout_document_v2_with_rules(&doc, &rules, Some(&index), env);
    let cmds = scene.paint_cmds.clone();
    (cmds, styles, scene)
}

#[test]
fn law_1a_svg_text_anchor_baseline_font_inheritance_counterfactual() {
    let mut rng = 0xA11CE_0001_u64;
    for _ in 0..8 {
        let x = 120 + (splitmix64(&mut rng) % 80) as u32;
        let y = 80 + (splitmix64(&mut rng) % 40) as u32;
        let fs_pt = 12 + (splitmix64(&mut rng) % 10) as u32;
        let svg_for = |anchor: &str, baseline: &str, bold: &str| {
            format!(
                "<svg width=\"320\" height=\"200\" viewBox=\"0 0 320 200\">\
                 <g font-weight=\"{bold}\" font-size=\"{fs_pt}pt\" text-anchor=\"{anchor}\" \
                 dominant-baseline=\"{baseline}\">\
                 <text x=\"{x}\" y=\"{y}\">SQLite Select</text></g></svg>"
            )
        };
        let compile = |html: &str| -> (u32, u32, u32, bool) {
            let doc = parse_html5(html);
            let svg_id = doc
                .nodes
                .iter()
                .find(|n| doc.element(n.id).is_some_and(|e| e.tag == "svg"))
                .unwrap()
                .id;
            let cmds = compile_svg_element(&doc, svg_id, RectU32 { x: 0, y: 0, w: 320, h: 200 });
            match cmds.into_iter().find(|c| matches!(c, PaintCmd::TextRun { .. })).unwrap() {
                PaintCmd::TextRun { x, y, font_size, bold, .. } => (x, y, font_size, bold),
                _ => unreachable!(),
            }
        };
        let (xs, ys, fss, bs) = compile(&svg_for("start", "auto", "normal"));
        let (xm, ym, fsm, bm) = compile(&svg_for("middle", "central", "bold"));
        let (xe, ye, _, _) = compile(&svg_for("end", "hanging", "700"));
        assert_ne!(xs, xm);
        assert_ne!(xm, xe);
        assert!(xs > xm && xm > xe);
        assert_ne!(ys, ym);
        assert_ne!(ym, ye);
        assert!(ye > ym && ym > ys);
        assert_ne!(bs, bm);
        assert!(bm);
        assert_eq!(fss, fsm);
        assert!(fss > fs_pt);
    }
    let clip_doc = parse_html5(
        "<svg width=\"200\" height=\"80\" viewBox=\"0 0 200 80\">\
         <text x=\"198\" y=\"30\" text-anchor=\"end\">RightAligned</text>\
         <text x=\"205\" y=\"30\" text-anchor=\"start\">OutOfBounds</text></svg>",
    );
    let svg_id = clip_doc
        .nodes
        .iter()
        .find(|n| clip_doc.element(n.id).is_some_and(|e| e.tag == "svg"))
        .unwrap()
        .id;
    let cmds = compile_svg_element(&clip_doc, svg_id, RectU32 { x: 0, y: 0, w: 200, h: 80 });
    let texts: Vec<String> = cmds
        .into_iter()
        .filter_map(|c| match c {
            PaintCmd::TextRun { text, .. } => Some(text),
            _ => None,
        })
        .collect();
    assert_eq!(texts, vec!["RightAligned".to_string()]);
}

#[test]
fn law_1b_supports_custom_prop_initial_and_light_dark_counterfactual() {
    let mut rng = 0xB10C_0002_u64;
    assert!(css_supports_condition("(color: light-dark(tan, tan))"));
    assert!(!css_supports_condition("not (color: light-dark(tan, tan))"));
    assert!(!css_supports_condition("selector(:has(*))"));
    assert!(!css_supports_condition("(display: flex) and (display: grid) or (color: red)"));

    for _ in 0..8 {
        let r1 = 10 + (splitmix64(&mut rng) % 100) as u8;
        let g1 = 20 + (splitmix64(&mut rng) % 100) as u8;
        let b1 = 30 + (splitmix64(&mut rng) % 100) as u8;
        let r2 = 140 + (splitmix64(&mut rng) % 100) as u8;
        let g2 = 150 + (splitmix64(&mut rng) % 100) as u8;
        let b2 = 160 + (splitmix64(&mut rng) % 100) as u8;

        let css = format!(
            "@supports not (color: light-dark(tan, tan)) {{ .probe {{ display: none; }} }}\n\
             @supports (color: light-dark(tan, tan)) {{ .probe {{ display: block; }} }}\n\
             .parent {{ --c: rgb({r1}, {g1}, {b1}); --ws: ; color: rgb({r1}, {g1}, {b1}); \
               background-color: rgb({r2}, {g2}, {b2}); }}\n\
             .tan-box {{ color: tan; }}\n\
             .reset-var {{ --c: initial; color: var(--c, rgb({r2}, {g2}, {b2})); \
               background-color: initial; }}\n\
             .keep-ws {{ --ws: ; --out: var(--ws, fallback); }}\n\
             .dark-box {{ color: light-dark(rgb({r1}, {g1}, {b1}), rgb({r2}, {g2}, {b2})); \
               color-scheme: dark; }}\n\
             .light-box {{ color-scheme: light; \
               color: light-dark(rgb({r1}, {g1}, {b1}), rgb({r2}, {g2}, {b2})); }}\n\
             .inherit-c {{ color: inherit; background-color: unset; }}"
        );
        let html = "<div class=\"parent\">\
            <div id=\"p\" class=\"probe\"></div>\
            <div id=\"tn\" class=\"tan-box\"></div>\
            <div id=\"rv\" class=\"reset-var\"></div>\
            <div id=\"ws\" class=\"keep-ws\"></div>\
            <div id=\"dk\" class=\"dark-box\"><span id=\"dkc\" class=\"inherit-c\">x</span></div>\
            <div id=\"lt\" class=\"light-box\"></div>\
        </div>";
        let env = MediaEnv::new(1280, 720);
        let doc = parse_html5(html);
        let rules = parse_stylesheet_v2(&css, &env);
        let by_id = |target: &str| {
            doc.nodes
                .iter()
                .find(|n| doc.get_attr(n.id, "id") == Some(target))
                .unwrap()
                .id
        };
        let root_st = StyleV2::default();
        let parent_id = doc
            .nodes
            .iter()
            .find(|n| doc.element(n.id).is_some_and(|e| e.classes.iter().any(|c| c == "parent")))
            .unwrap()
            .id;
        let p_st = compute_style_v2(&doc, parent_id, &root_st, &rules, 1280, 720, &env);
        let probe_st = compute_style_v2(&doc, by_id("p"), &p_st, &rules, 1280, 720, &env);
        let tan_st = compute_style_v2(&doc, by_id("tn"), &p_st, &rules, 1280, 720, &env);
        let rv_st = compute_style_v2(&doc, by_id("rv"), &p_st, &rules, 1280, 720, &env);
        let ws_st = compute_style_v2(&doc, by_id("ws"), &p_st, &rules, 1280, 720, &env);
        let dk_st = compute_style_v2(&doc, by_id("dk"), &p_st, &rules, 1280, 720, &env);
        let dkc_st = compute_style_v2(&doc, by_id("dkc"), &dk_st, &rules, 1280, 720, &env);
        let lt_st = compute_style_v2(&doc, by_id("lt"), &p_st, &rules, 1280, 720, &env);

        assert_eq!(probe_st.display, DisplayV2::Block);
        assert_eq!(tan_st.color, ColorRgba { r: 210, g: 180, b: 140, a: 255 });
        assert_ne!(rv_st.color, p_st.color);
        assert_eq!(rv_st.color, ColorRgba { r: r2, g: g2, b: b2, a: 255 });
        assert_eq!(rv_st.background, ColorRgba::TRANSPARENT);
        assert_eq!(ws_st.custom_vars.get("--out").map(String::as_str), Some(" "));
        assert_ne!(dk_st.color, lt_st.color);
        assert_eq!(dk_st.color, ColorRgba { r: r2, g: g2, b: b2, a: 255 });
        assert_eq!(lt_st.color, ColorRgba { r: r1, g: g1, b: b1, a: 255 });
        assert_eq!(dkc_st.color, dk_st.color);
        assert_eq!(dkc_st.background, ColorRgba::TRANSPARENT);
    }
}

#[test]
fn law_1c_proportional_mono_metrics_and_inline_ws_counterfactual() {
    let mut rng = 0xC10C_0003_u64;
    for _ in 0..8 {
        let fs = 12 + (splitmix64(&mut rng) % 10) as u32;
        let bold = (splitmix64(&mut rng) & 1) == 1;
        let narrow = "iiiiiii";
        let wide = "WWWWWWW";
        let wn_mono = text_width_px_styled(narrow, fs, bold, true);
        let ww_mono = text_width_px_styled(wide, fs, bold, true);
        assert_ne!(wn_mono, ww_mono);
        assert!(wn_mono < ww_mono);
        assert_eq!(wn_mono, text_width_px(narrow, fs, bold));
        assert_eq!(ww_mono, text_width_px(wide, fs, bold));
        assert_eq!(
            text_width_px_styled(".", fs, bold, true),
            text_width_px_styled("@", fs, bold, true)
        );
        assert_eq!(
            text_width_px_styled("a b", fs, bold, true),
            text_width_px("a b", fs, bold)
        );
        assert_eq!(
            wrap_text_lines_v2("Some(vec.push(x))", fs, bold, 90, false, false, true),
            wrap_text_lines_v2("Some(vec.push(x))", fs, bold, 90, false, false, false)
        );
    }

    let env = MediaEnv::new(800, 400);
    let css = "p { font-size: 16px; }";
    let find_word_x = |html: &str, needle: &str| -> u32 {
        let (cmds, _, _) = layout_html_css(html, css, &env);
        cmds.into_iter()
            .find_map(|c| match c {
                PaintCmd::TextRun { x, text, .. } if text == needle => Some(x),
                _ => None,
            })
            .unwrap()
    };
    let x_with_ws = find_word_x(
        "<p><span><em>alpha </em></span><span>beta</span></p>",
        "beta",
    );
    let x_without_ws = find_word_x(
        "<p><span><em>alpha</em></span><span>beta</span></p>",
        "beta",
    );
    assert_ne!(x_with_ws, x_without_ws);
    assert_eq!(
        x_with_ws.saturating_sub(x_without_ws),
        text_width_px(" ", 16, false)
    );
}

#[test]
fn law_1d_column_flex_basis_isolation_and_container_gate_counterfactual() {
    let mut rng = 0xD10C_0004_u64;
    for _ in 0..8 {
        let vw = 1040 + (splitmix64(&mut rng) % 240) as u32;
        let max_w = 600 + (splitmix64(&mut rng) % 260) as u32;
        let css = format!(
            ".col-parent {{ display: flex; flex-direction: column; width: 100%; }}\n\
             .col-wrap {{ display: flex; flex-direction: column; flex: 1 1 0; \
               width: 100%; max-width: {max_w}px; min-width: 1px; }}\n\
             .body {{ width: 100%; }}\n\
             @container pr-layout (width <= 1012px) {{ \
               .col-wrap {{ max-width: 240px; }} }}\n\
             @container (inline-size < 480px) {{ .body {{ display: none; }} }}\n\
             @container style(--compact: true) {{ .body {{ display: none; }} }}\n\
             @container (inline-size >= 600px) {{ .body {{ min-height: 24px; }} }}"
        );
        let html = "<div class=\"col-parent\">\
            <div id=\"cw\" class=\"col-wrap\">\
              <div id=\"bd\" class=\"body\">\
                <p>Serde derive support for generic associated types across large workspaces.</p>\
              </div>\
            </div>\
          </div>";

        let desktop_env = MediaEnv::new(vw, 720);
        let (_, _, desktop_scene) = layout_html_css(html, &css, &desktop_env);
        let doc = parse_html5(html);
        let cw_id = doc
            .nodes
            .iter()
            .find(|n| doc.get_attr(n.id, "id") == Some("cw"))
            .unwrap()
            .id;
        let bd_id = doc
            .nodes
            .iter()
            .find(|n| doc.get_attr(n.id, "id") == Some("bd"))
            .unwrap()
            .id;
        let cw_desk = desktop_scene.hit_regions.iter().find(|h| h.node_id == cw_id).unwrap();
        let bd_desk = desktop_scene.hit_regions.iter().find(|h| h.node_id == bd_id).unwrap();
        assert_eq!(cw_desk.w, max_w);
        assert_eq!(bd_desk.w, max_w);
        assert!(bd_desk.h >= 24);

        let mobile_env = MediaEnv::new(400, 720);
        let (_, _, mobile_scene) = layout_html_css(html, &css, &mobile_env);
        let cw_mob = mobile_scene.hit_regions.iter().find(|h| h.node_id == cw_id).unwrap();
        assert_ne!(cw_desk.w, cw_mob.w);
        assert_eq!(cw_mob.w, 240);
        assert!(mobile_scene.hit_regions.iter().all(|h| h.node_id != bd_id));
    }
}
