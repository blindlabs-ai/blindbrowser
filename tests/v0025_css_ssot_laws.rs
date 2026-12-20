//! Counterfactual SSOT laws for v0.0.2.5 Lane 1:
//! 1. Dynamic :root/html root_font_px propagation (including 6-7px without 8px clamp) + em headings
//! 2. css_supports_declaration SSOT parity (SplitMix64 unknown props & subgrid -> false)
//! 3. UA form controls (input type="hidden", flex sizing, complete border clearing)
//! 4. Input/select vertical centering + muted contrast placeholder color vs textarea top-align
//! 5. MDN-style min-content + 1fr / minmax(0, 1fr) Grid article track non-collapse

#![forbid(unsafe_code)]

use blindbrowser::css::{css_supports_declaration, css_cascade::DisplayV2};
use blindbrowser::css_cascade::MediaEnv;
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{ColorRgba, PaintCmd};
use blindbrowser::css_measure::compute_box_styles;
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
        let span = hi.saturating_sub(lo).saturating_add(1);
        lo.saturating_add((self.next_u64() % u64::from(span)) as u32)
    }
}

fn find_text_run(cmds: &[PaintCmd], needle: &str) -> Option<(u32, u32, ColorRgba)> {
    cmds.iter().find_map(|c| match c {
        PaintCmd::TextRun { x, y, text, color, .. } if text.contains(needle) => {
            Some((*x, *y, *color))
        }
        _ => None,
    })
}

fn count_stroke_rects(cmds: &[PaintCmd]) -> usize {
    cmds.iter().filter(|c| matches!(c, PaintCmd::StrokeRect { .. })).count()
}

#[test]
fn dynamic_root_font_px_rem_and_em_heading_counterfactual_laws() {
    let mut rng = SplitMix64(0x5630_3032_355F_5245);
    let env = MediaEnv::new(1280, 800);
    let html = r#"<!doctype html><html><body id="bd">
      <div id="box">RemBox</div>
      <h1 id="h1">H1</h1>
      <h2 id="h2">H2</h2>
      <h3 id="h3">H3</h3>
    </body></html>"#;
    let doc = parse_html5(html);
    let box_id = doc.get_element_by_id("box").expect("box");
    let bd_id = doc.get_element_by_id("bd").expect("bd");
    let h1_id = doc.get_element_by_id("h1").expect("h1");
    let h2_id = doc.get_element_by_id("h2").expect("h2");
    let h3_id = doc.get_element_by_id("h3").expect("h3");

    // Verify 6px and 7px root font sizes are NOT clamped up to 8px.
    let s6 = compute_box_styles(
        &doc,
        ":root { font-size: 6px; } #box { font-size: 2rem; width: 10rem; }",
        &env,
    );
    assert_eq!(s6[box_id].font_size, 12);
    assert_eq!(s6[box_id].width, Some(60));

    let s7 = compute_box_styles(
        &doc,
        "html { font-size: 7px; } #box { font-size: 2rem; width: 10rem; }",
        &env,
    );
    assert_eq!(s7[box_id].font_size, 14);
    assert_eq!(s7[box_id].width, Some(70));
    assert_ne!(s6[box_id].width, s7[box_id].width);

    for trial in 0..12u32 {
        let r1 = rng.range_u32(6, 48);
        let mut r2 = rng.range_u32(6, 48);
        if r2 == r1 {
            r2 = if r1 < 48 { r1 + 1 } else { r1 - 1 };
        }
        let sel = if trial % 2 == 0 { ":root" } else { "html" };
        let css1 = format!(
            "{sel} {{ font-size: {r1}px; }} #box {{ font-size: 1.6rem; width: 10rem; }} \
             body {{ font-size: {r1}px; }}"
        );
        let css2 = format!(
            "{sel} {{ font-size: {r2}px; }} #box {{ font-size: 1.6rem; width: 10rem; }} \
             body {{ font-size: {r2}px; }}"
        );
        let st1 = compute_box_styles(&doc, &css1, &env);
        let st2 = compute_box_styles(&doc, &css2, &env);

        assert_eq!(st1[box_id].font_size, ((f64::from(r1) * 1.6).round() as u32).max(1));
        assert_eq!(st2[box_id].font_size, ((f64::from(r2) * 1.6).round() as u32).max(1));
        assert_eq!(st1[box_id].width, Some(r1 * 10));
        assert_eq!(st2[box_id].width, Some(r2 * 10));
        assert_ne!(st1[box_id].width, st2[box_id].width);
        assert_ne!(st1[box_id].font_size, st2[box_id].font_size);

        // UA h1/h2/h3 scale proportionally in ems relative to parent body font_size.
        assert_eq!(st1[bd_id].font_size, r1);
        assert_eq!(st1[h1_id].font_size, r1 * 2);
        assert_eq!(st1[h2_id].font_size, (f32::from(r1 as u16) * 1.5).round() as u32);
        assert_eq!(st1[h3_id].font_size, (f32::from(r1 as u16) * 1.17).round() as u32);
        assert_ne!(st1[h1_id].font_size, st2[h1_id].font_size);
    }
}

#[test]
fn css_supports_declaration_ssot_splitmix64_counterfactual_laws() {
    assert!(css_supports_declaration("display", "flex"));
    assert!(css_supports_declaration("display", "grid"));
    assert!(css_supports_declaration("display", "inline-grid"));
    assert!(css_supports_declaration("opacity", "0.5"));
    assert!(css_supports_declaration("opacity", "50% !important"));
    assert!(css_supports_declaration("grid-template-columns", "min-content 1fr"));
    assert!(css_supports_declaration("overflow-x", "visible"));
    assert!(css_supports_declaration("border", "0px"));
    assert!(css_supports_declaration("border-style", "none"));
    assert!(css_supports_declaration("--brand-accent", "#38bdf8"));

    assert!(!css_supports_declaration("display", "subgrid"));
    assert!(!css_supports_declaration("grid-template-columns", "subgrid"));
    assert!(!css_supports_declaration("position", "orbital"));
    assert!(!css_supports_declaration("opacity", "not-a-number"));
    assert!(!css_supports_declaration("color", "notacolor"));
    assert!(!css_supports_declaration("", "flex"));
    assert!(!css_supports_declaration("display", ""));
    assert!(!css_supports_declaration("display", "!important"));
    assert!(!css_supports_declaration("bad prop", "flex"));

    let mut rng = SplitMix64(0x5355_5050_4F52_5453);
    for _ in 0..32 {
        let tok = rng.next_u64();
        let rand_prop = format!("x-unknown-{tok:016x}");
        let rand_val = format!("val-{tok:016x}");
        assert!(!css_supports_declaration(&rand_prop, "10px"));
        assert!(!css_supports_declaration("display", &rand_val));
        assert!(!css_supports_declaration("grid-template-columns", &rand_val));
        let custom_prop = format!("--var-{tok:016x}");
        assert!(css_supports_declaration(&custom_prop, &rand_val));
    }
}

#[test]
fn ua_form_controls_hidden_flex_sizing_and_complete_border_clearing_laws() {
    let html = r#"<!doctype html><html style="margin:0;"><body style="margin:0;">
      <input id="hid" type="hidden" value="secret">
      <div id="row" style="display:flex;width:500px;">
        <input id="flex_in" type="text" value="stretch" style="flex:1;border:0px;">
      </div>
      <input id="def_in" type="text" value="def">
    </body></html>"#;
    let doc = parse_html5(html);
    let env = MediaEnv::new(800, 600);
    let styles = compute_box_styles(&doc, "", &env);
    let scene = layout_document_v2(&doc, "", &env);

    let hid_id = doc.get_element_by_id("hid").expect("hid");
    let flex_id = doc.get_element_by_id("flex_in").expect("flex_in");
    let def_id = doc.get_element_by_id("def_in").expect("def_in");

    assert_eq!(styles[hid_id].display, DisplayV2::None);
    assert!(scene.bounds_of(hid_id).is_none());

    // UA input omits fixed width/height in StyleV2 so flex-grow stretches it to 500px.
    assert_eq!(styles[def_id].width, None);
    assert_eq!(styles[def_id].height, None);
    let b_flex = scene.bounds_of(flex_id).expect("flex_in bounds");
    let b_def = scene.bounds_of(def_id).expect("def_in bounds");
    assert_eq!(b_flex.1, 0);
    assert_eq!(b_flex.2, 500);
    assert_eq!(b_def.2, 220);
    assert_ne!(b_flex.2, b_def.2);

    // Every zero/none border declaration must clear BOTH border_color and border_width.
    let clear_forms = [
        "border: none;",
        "border: 0;",
        "border: 0px;",
        "border: 0 none;",
        "border: 0px solid #ff0000;",
        "border-style: none;",
        "border-style: hidden;",
        "border-width: 0;",
        "border-width: 0px;",
        "border-top: none;",
        "border-bottom: 0px;",
        "border-left-style: none;",
        "border-right-width: 0;",
    ];
    let probe_doc = parse_html5(
        r#"<!doctype html><html><body><input id="p" type="text"></body></html>"#,
    );
    let pid = probe_doc.get_element_by_id("p").expect("p");
    let s_default = compute_box_styles(&probe_doc, "", &env);
    let sc_default = layout_document_v2(&probe_doc, "", &env);
    assert_eq!(s_default[pid].border_width, 1);
    assert!(s_default[pid].border_color.is_some());
    assert_eq!(count_stroke_rects(&sc_default.paint_cmds), 1);

    for decl in clear_forms {
        let css = format!("#p {{ {decl} }}");
        let st = compute_box_styles(&probe_doc, &css, &env);
        let sc = layout_document_v2(&probe_doc, &css, &env);
        assert_eq!(st[pid].border_width, 0, "failed border_width clear for `{decl}`");
        assert_eq!(st[pid].border_color, None, "failed border_color clear for `{decl}`");
        assert_eq!(count_stroke_rects(&sc.paint_cmds), 0, "unexpected StrokeRect for `{decl}`");
        assert_ne!(sc.paint_cmds, sc_default.paint_cmds);
    }
}

#[test]
fn input_placeholder_vertical_centering_and_muted_contrast_laws() {
    let mut rng = SplitMix64(0x494E_5055_545F_5943);
    let env = MediaEnv::new(800, 600);
    let fg = ColorRgba { r: 0x0f, g: 0x17, b: 0x2a, a: 255 };
    let html = r#"<!doctype html><html style="margin:0;"><body style="margin:0;">
      <input id="ph_in" placeholder="SearchDocs"
        style="color:#0f172a;background:#ffffff;padding:0 12px;">
      <input id="val_in" value="LiveText"
        style="color:#0f172a;background:#ffffff;padding:0 12px;">
      <textarea id="ta" placeholder="NotesArea"
        style="height:80px;padding:8px;font-size:16px;color:#0f172a;"></textarea>
    </body></html>"#;
    let doc = parse_html5(html);
    let ph_id = doc.get_element_by_id("ph_in").expect("ph_in");
    let ta_id = doc.get_element_by_id("ta").expect("ta");

    for _ in 0..8 {
        let h1 = rng.range_u32(28, 60);
        let mut h2 = rng.range_u32(28, 60);
        if h2 == h1 {
            h2 = if h1 < 60 { h1 + 4 } else { h1 - 4 };
        }
        let fs = rng.range_u32(12, 20);
        let css1 = format!("#ph_in, #val_in {{ height: {h1}px; font-size: {fs}px; }}");
        let css2 = format!("#ph_in, #val_in {{ height: {h2}px; font-size: {fs}px; }}");
        let sc1 = layout_document_v2(&doc, &css1, &env);
        let sc2 = layout_document_v2(&doc, &css2, &env);

        let b_ph1 = sc1.bounds_of(ph_id).expect("b_ph1");
        let b_ph2 = sc2.bounds_of(ph_id).expect("b_ph2");
        let (_, y1, col_ph) = find_text_run(&sc1.paint_cmds, "SearchDocs").expect("ph1");
        let (_, y2, _) = find_text_run(&sc2.paint_cmds, "SearchDocs").expect("ph2");
        let (_, _, col_val) = find_text_run(&sc1.paint_cmds, "LiveText").expect("val");

        assert_eq!(y1, b_ph1.1 + (h1 - fs) / 2);
        assert_eq!(y2, b_ph2.1 + (h2 - fs) / 2);
        assert_ne!(y1, y2);
        assert_eq!(col_val, fg);
        assert_ne!(col_ph, fg);
        assert_ne!(col_ph, ColorRgba::WHITE);

        // Textarea remains top-aligned with padding.
        let b_ta = sc1.bounds_of(ta_id).expect("b_ta");
        let (_, ta_ty, col_ta) = find_text_run(&sc1.paint_cmds, "NotesArea").expect("ta_ph");
        assert_eq!(ta_ty, b_ta.1 + 8);
        assert_ne!(col_ta, fg);
    }
}

#[test]
fn mdn_grid_min_content_and_fr_prose_non_collapse_counterfactual_laws() {
    let mut rng = SplitMix64(0x4D44_4E5F_4752_4944);
    let env = MediaEnv::new(1440, 900);
    let html = r#"<!doctype html><html style="margin:0;"><body style="margin:0;">
      <div id="grid">
        <aside id="sidebar">
          <div style="width:100%;overflow-y:auto;">
            <input type="search" style="width:100%;" placeholder="Filter">
            <nav style="width:100%;">
              <div>CSS Grid Layout Guide</div>
              <div>Subgrid and Track Sizing</div>
            </nav>
          </div>
        </aside>
        <main id="article">
          <p>Main MDN reference documentation prose column that must stay wide and readable.</p>
        </main>
        <aside id="toc">
          <div style="width:100%;">On this page</div>
        </aside>
      </div>
    </body></html>"#;
    let doc = parse_html5(html);
    let side_id = doc.get_element_by_id("sidebar").expect("sidebar");
    let art_id = doc.get_element_by_id("article").expect("article");
    let toc_id = doc.get_element_by_id("toc").expect("toc");

    for _ in 0..6 {
        let w1 = rng.range_u32(1000, 1250);
        let w2 = rng.range_u32(1300, 1600);
        let css1 = format!(
            "#grid {{ display:grid; width:{w1}px; gap:16px; \
             grid-template-columns: min-content minmax(0, 1fr) min-content; }}"
        );
        let css2 = format!(
            "#grid {{ display:grid; width:{w2}px; gap:16px; \
             grid-template-columns: min-content minmax(0, 1fr) min-content; }}"
        );
        let css_blk = format!("{css1} #grid {{ display: block !important; }}");

        let sc1 = layout_document_v2(&doc, &css1, &env);
        let sc2 = layout_document_v2(&doc, &css2, &env);
        let sc_blk = layout_document_v2(&doc, &css_blk, &env);

        let b_side = sc1.bounds_of(side_id).expect("side");
        let b_art1 = sc1.bounds_of(art_id).expect("art1");
        let b_art2 = sc2.bounds_of(art_id).expect("art2");
        let b_toc = sc1.bounds_of(toc_id).expect("toc");
        let b_blk_art = sc_blk.bounds_of(art_id).expect("blk_art");

        // Side-by-side layout and prose column non-collapse (must not collapse to ~120px).
        assert!(b_art1.0 > b_side.0 && b_art1.1 == b_side.1);
        assert!(b_toc.0 > b_art1.0 && b_toc.1 == b_art1.1);
        assert!(b_art1.2 >= 600, "article collapsed to {}px", b_art1.2);
        assert!(
            b_art2.2 > b_art1.2,
            "article did not scale with width: {} vs {}",
            b_art1.2,
            b_art2.2
        );
        assert!(b_blk_art.1 > b_side.1);
        assert_ne!(b_art1, b_blk_art);
    }

    // Also verify `auto` + `1fr` does not let a wrapped `auto` sidebar starve `1fr`.
    let auto_html = r#"<!doctype html><html style="margin:0;"><body style="margin:0;">
      <div id="ag" style="display:grid;width:1200px;grid-template-columns:auto 1fr;gap:16px;">
        <aside id="a_side">
          Sidebar navigation list with many wrapped words spanning several lines
        </aside>
        <main id="a_main">Primary documentation content</main>
      </div>
    </body></html>"#;
    let a_doc = parse_html5(auto_html);
    let sc_auto = layout_document_v2(&a_doc, "", &env);
    let a_main_id = a_doc.get_element_by_id("a_main").expect("a_main");
    let b_amain = sc_auto.bounds_of(a_main_id).expect("am");
    assert!(b_amain.2 >= 800, "auto+1fr starved 1fr column to {}px", b_amain.2);
}

#[test]
fn grid_named_lines_and_sec11_5_maximize_tracks_counterfactual_laws() {
    assert!(css_supports_declaration(
        "grid-template-columns",
        "[a-start] minmax(15rem, 1fr) [a-end] 2rem [c-start] minmax(0, 48rem) [c-end]"
    ));
    assert!(css_supports_declaration(
        "grid-template-columns",
        "[a]1fr[b]2rem[c]repeat(2,[d]100px[e])"
    ));
    assert!(css_supports_declaration(
        "grid-template-rows",
        "[r-start] min-content [r-mid] 1fr [r-end]"
    ));
    assert!(css_supports_declaration(
        "grid-template",
        "[r1] \"a b\" 40px [r2] / [c1] 1fr [c2] 2fr [c3]"
    ));
    assert!(!css_supports_declaration("grid-template-columns", "[unclosed 1fr"));
    assert!(!css_supports_declaration("grid-template-columns", "[only-names]"));

    let mut rng = SplitMix64(0x4D44_4E5F_3131_354D);
    let html = r#"<!doctype html><html style="margin:0;"><body style="margin:0;">
      <div id="g">
        <aside id="left">Left sidebar</aside>
        <div id="gap1"></div>
        <main id="mid">
          <p>MDN reference documentation article prose must expand to finite track limit.</p>
        </main>
        <div id="gap2"></div>
        <aside id="right">Right sidebar</aside>
      </div>
      <div id="gt">
        <div id="gt_a">A</div>
        <div id="gt_b">B</div>
      </div>
      <div id="rep">
        <div id="r0">R0</div>
        <div id="r1">R1</div>
      </div>
    </body></html>"#;
    let doc = parse_html5(html);
    let left_id = doc.get_element_by_id("left").expect("left");
    let mid_id = doc.get_element_by_id("mid").expect("mid");
    let right_id = doc.get_element_by_id("right").expect("right");
    let gt_id = doc.get_element_by_id("gt").expect("gt");
    let gt_a_id = doc.get_element_by_id("gt_a").expect("gt_a");
    let gt_b_id = doc.get_element_by_id("gt_b").expect("gt_b");
    let r0_id = doc.get_element_by_id("r0").expect("r0");
    let r1_id = doc.get_element_by_id("r1").expect("r1");

    let env1280 = MediaEnv::new(1280, 800);
    let env1440 = MediaEnv::new(1440, 900);
    for _ in 0..16 {
        let m1 = rng.range_u32(400, 620);
        let mut m2 = rng.range_u32(640, 800);
        if m2 == m1 {
            m2 = m1 + 20;
        }
        let css1 = format!(
            "#g {{ display:grid; width:100%; \
             grid-template-columns: [a-start] minmax(15rem, 1fr) [a-end] 2rem \
             [c-start] minmax(0, {m1}px) [c-end] 2rem [b-start] minmax(15rem, 1fr) [b-end]; }} \
             #gt {{ display:grid; width:800px; \
             grid-template: [r1] \"ga gb\" 40px [r2] / [c1]{m1}px[c2]1fr[c3]; }} \
             #gt_a {{ grid-area: ga; }} #gt_b {{ grid-area: gb; }} \
             #rep {{ display:grid; width:800px; \
             grid-template-columns: repeat(2, [col-s]minmax(0, {m1}px)[col-e]); }}"
        );
        let css2 = format!(
            "#g {{ display:grid; width:100%; \
             grid-template-columns: [a-start] minmax(15rem, 1fr) [a-end] 2rem \
             [c-start] minmax(0, {m2}px) [c-end] 2rem [b-start] minmax(15rem, 1fr) [b-end]; }} \
             #gt {{ display:grid; width:800px; \
             grid-template: [r1] \"ga gb\" 40px [r2] / [c1]{m2}px[c2]1fr[c3]; }} \
             #gt_a {{ grid-area: ga; }} #gt_b {{ grid-area: gb; }} \
             #rep {{ display:grid; width:800px; \
             grid-template-columns: repeat(2, [col-s]minmax(0, {m2}px)[col-e]); }}"
        );

        let sc1_1280 = layout_document_v2(&doc, &css1, &env1280);
        let sc2_1280 = layout_document_v2(&doc, &css2, &env1280);
        let b_mid1_1280 = sc1_1280.bounds_of(mid_id).expect("mid1_1280");
        let b_mid2_1280 = sc2_1280.bounds_of(mid_id).expect("mid2_1280");
        let b_left_1280 = sc1_1280.bounds_of(left_id).expect("left_1280");
        let b_right_1280 = sc1_1280.bounds_of(right_id).expect("right_1280");
        assert_eq!(b_mid1_1280.2, m1);
        assert_eq!(b_mid2_1280.2, m2.min(736));
        assert_ne!(b_mid1_1280.2, b_mid2_1280.2);
        assert!(b_mid1_1280.2 >= 400 && b_mid2_1280.2 >= 400);
        assert_eq!(b_left_1280.2, ((1280 - 64 - b_mid1_1280.2) as f32 / 2.0).round() as u32);
        assert_eq!(b_right_1280.2, b_left_1280.2);

        let sc1_1440 = layout_document_v2(&doc, &css1, &env1440);
        let sc2_1440 = layout_document_v2(&doc, &css2, &env1440);
        let b_mid1_1440 = sc1_1440.bounds_of(mid_id).expect("mid1_1440");
        let b_mid2_1440 = sc2_1440.bounds_of(mid_id).expect("mid2_1440");
        assert_eq!(b_mid1_1440.2, m1);
        assert_eq!(b_mid2_1440.2, m2);
        assert_ne!(b_mid1_1440.2, b_mid2_1440.2);

        let b_gt = sc1_1280.bounds_of(gt_id).expect("gt");
        let b_gta = sc1_1280.bounds_of(gt_a_id).expect("gt_a");
        let b_gtb = sc1_1280.bounds_of(gt_b_id).expect("gt_b");
        assert_eq!(b_gt.3, 40);
        assert_eq!(b_gta.2, m1);
        assert_eq!(b_gtb.2, 800 - m1);

        let b_r0 = sc1_1280.bounds_of(r0_id).expect("r0");
        let b_r1 = sc1_1280.bounds_of(r1_id).expect("r1");
        assert_eq!(b_r0.2, m1.min(400));
        assert_eq!(b_r1.2, m1.min(400));
    }
}

#[test]
fn display_contents_mdn_grid_and_inheritance_counterfactual_laws() {
    assert!(css_supports_declaration("display", "contents"));

    let mut rng = SplitMix64(0x434F_4E54_454E_5453);
    let html = r#"<!doctype html><html style="margin:0;"><body style="margin:0;">
      <div id="grid" class="layout__2-sidebars-inline">
        <aside id="left">Left sidebar</aside>
        <main id="main">
          <header id="hdr">Header</header>
          <article id="body">
            <p id="prose">MDN article body content promoted through display:contents.</p>
          </article>
          <aside id="right">Right sidebar</aside>
          <div id="abs">ABS</div>
        </main>
      </div>
    </body></html>"#;
    let doc = parse_html5(html);
    let left_id = doc.get_element_by_id("left").expect("left");
    let main_id = doc.get_element_by_id("main").expect("main");
    let hdr_id = doc.get_element_by_id("hdr").expect("hdr");
    let body_id = doc.get_element_by_id("body").expect("body");
    let prose_id = doc.get_element_by_id("prose").expect("prose");
    let right_id = doc.get_element_by_id("right").expect("right");
    let abs_id = doc.get_element_by_id("abs").expect("abs");

    let env = MediaEnv::new(1440, 900);
    let inh_color = ColorRgba { r: 0x12, g: 0x34, b: 0x56, a: 255 };
    let forbidden_bg = ColorRgba { r: 0xEF, g: 0x44, b: 0x44, a: 255 };
    let forbidden_bd = ColorRgba { r: 0x3B, g: 0x82, b: 0xF6, a: 255 };

    for _ in 0..16 {
        let m1 = rng.range_u32(400, 620);
        let mut m2 = rng.range_u32(640, 800);
        if m2 == m1 {
            m2 = m1 + 20;
        }
        let make_css = |limit: u32, main_disp: &str| {
            format!(
                ":root {{ --layout-2-sidebars: [full-start left-sidebar-start] \
                 minmax(15rem, 1fr) [left-sidebar-end] 2rem [content-start] \
                 minmax(0, {limit}px) [content-end] 2rem [right-sidebar-start] \
                 minmax(15rem, 1fr) [full-end right-sidebar-end]; }} \
                 .layout__2-sidebars-inline {{ display: grid; width: 100%; \
                 grid-template-columns: var(--layout-2-sidebars); \
                 grid-template-areas: \"left-sidebar . header . right-sidebar\" \
                 \"left-sidebar . body . right-sidebar\"; }} \
                 #left {{ grid-area: left-sidebar; }} \
                 #main {{ display: {main_disp}; position: relative; width: 42px; height: 24px; \
                 background: #ef4444; border: 4px solid #3b82f6; color: #123456; \
                 font-size: 20px; }} \
                 #hdr {{ grid-area: header; }} #body {{ grid-area: body; }} \
                 #right {{ grid-area: right-sidebar; }} \
                 #abs {{ position: absolute; top: 10%; left: 12px; width: 40px; height: 50%; }}"
            )
        };

        let css1 = make_css(m1, "contents");
        let css2 = make_css(m2, "contents");
        let css_blk = make_css(m1, "block");

        let sc1 = layout_document_v2(&doc, &css1, &env);
        let sc2 = layout_document_v2(&doc, &css2, &env);
        let sc_blk = layout_document_v2(&doc, &css_blk, &env);

        let b_left = sc1.bounds_of(left_id).expect("left");
        let b_hdr = sc1.bounds_of(hdr_id).expect("hdr");
        let b_body1 = sc1.bounds_of(body_id).expect("body1");
        let b_body2 = sc2.bounds_of(body_id).expect("body2");
        let b_right = sc1.bounds_of(right_id).expect("right");
        let b_blk_body = sc_blk.bounds_of(body_id).expect("blk_body");
        let b_abs = sc1.bounds_of(abs_id).expect("abs");

        // w(contents, M) == M, w(contents, M1) != w(contents, M2), w(contents, M) != w(block, M).
        assert_eq!(b_body1.2, m1);
        assert_eq!(b_hdr.2, m1);
        assert_eq!(b_body2.2, m2);
        assert_ne!(b_body1.2, b_body2.2);
        assert_ne!(b_body1.2, b_blk_body.2);
        assert!(b_body1.0 > b_left.0 && b_right.0 > b_body1.0);
        assert_eq!(b_hdr.1, b_left.1);
        assert_eq!(b_right.1, b_left.1);
        assert!(b_body1.1 > b_hdr.1);

        // Zero self-paint / zero hit-box on <main style="display: contents">.
        assert!(sc1.bounds_of(main_id).is_none());
        let has_main_paint = sc1.paint_cmds.iter().any(|cmd| match cmd {
            PaintCmd::FillRect { color, .. } => *color == forbidden_bg,
            PaintCmd::StrokeRect { color, .. } => *color == forbidden_bd,
            _ => false,
        });
        assert!(!has_main_paint, "<main display:contents> must not self-paint");

        // Enclosing containing block preserved for out-of-flow descendant inside <main>.
        assert_eq!(b_abs, (12, 90, 40, 450));
        let abs_hits = sc1.hit_regions.iter().filter(|h| h.node_id == abs_id).count();
        assert_eq!(abs_hits, 1);

        // Inherited color & font-size cascade through <main> to promoted descendants.
        let st1 = compute_box_styles(&doc, &css1, &env);
        assert_eq!(st1[main_id].display, DisplayV2::Contents);
        assert_eq!(st1[hdr_id].color, inh_color);
        assert_eq!(st1[hdr_id].font_size, 20);
        assert_eq!(st1[prose_id].color, inh_color);
        assert_eq!(st1[prose_id].font_size, 20);
        let (_, _, run_col) = find_text_run(&sc1.paint_cmds, "MDN article").expect("prose_run");
        assert_eq!(run_col, inh_color);
    }
}
