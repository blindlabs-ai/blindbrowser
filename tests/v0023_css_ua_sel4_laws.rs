//! Counterfactual laws for CSS MQ4, calc(), WHATWG Sec 15 UA defaults, Selectors L4,
//! Flexbox 4.5 automatic min-width, Table shrink/borderless layout, CSS 2.1 IFC, and
//! zero-height overflow clipping.

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::{parse_stylesheet_v2, DisplayV2, MediaEnv, RuleIndex};
use blindbrowser::css_grid_table::{layout_document_v2, layout_document_v2_with_rules};
use blindbrowser::css_layout::{ColorRgba, PaintCmd};
use blindbrowser::css_measure::compute_box_styles;
use blindbrowser::html5_tree::parse_html5;
use std::time::Instant;

fn has_text(cmds: &[PaintCmd], needle: &str) -> bool {
    cmds.iter()
        .any(|c| matches!(c, PaintCmd::TextRun { text, .. } if text.contains(needle)))
}

fn find_text_run(cmds: &[PaintCmd], needle: &str) -> Option<(u32, u32, String)> {
    cmds.iter().find_map(|c| match c {
        PaintCmd::TextRun { x, y, text, .. } if text.contains(needle) => Some((*x, *y, text.clone())),
        _ => None,
    })
}

fn count_fill_color(cmds: &[PaintCmd], target: ColorRgba) -> usize {
    cmds.iter()
        .filter(|c| matches!(c, PaintCmd::FillRect { color, .. } if *color == target))
        .count()
}

fn count_stroke_rects(cmds: &[PaintCmd]) -> usize {
    cmds.iter().filter(|c| matches!(c, PaintCmd::StrokeRect { .. })).count()
}

#[test]
fn mq4_range_f64_boundary_and_fail_closed_laws() {
    let html = r#"<!doctype html><html><head id="hd">
      <style>
        #p { color: #001122; }
        #rng, #dbl { width: 100px; height: 20px; background: #eeeeee; }
        #bad { width: 100px; height: 20px; background: #00aa44; }
        #dark, #frac { width: 100px; height: 20px; background: #dddddd; }
      </style>
    </head><body>
      <div id="p">PrintCheck</div>
      <div id="rng">Range</div>
      <div id="dbl">Double</div>
      <div id="bad">BadMQ</div>
      <div id="dark">Dark</div>
      <div id="frac">Frac</div>
    </body></html>"#;

    let css = r#"
      @media (prefers-color-scheme: dark) and (hover: hover) and (not (forced-colors: active)) {
        #dark { background: #102030; }
      }
      @media (min-width: 1011.98px) {
        #frac { background: #445566; }
      }
      @media print { #p { color: #ff0000; } }
      @media (unknown-feature: foo) { #bad { background: #990000; } }
    "#;

    let mut doc = parse_html5(html);
    let head_id = doc.get_element_by_id("hd").expect("hd");
    for (media, body) in [
        ("print", "#p { color: #ff0000; }"),
        ("(width >= 1012px)", "#rng { background: #112233; }"),
        ("(600px <= width <= 1012px)", "#dbl { background: #223344; }"),
        ("(unknown-feature: foo)", "#bad { background: #990000; }"),
    ] {
        let st_el = doc.create_element("style");
        let _ = doc.set_attr(st_el, "media", media);
        let txt = doc.create_text(body);
        let _ = doc.append_child(st_el, txt);
        let _ = doc.append_child(head_id, st_el);
    }
    let mut env_wide = MediaEnv::new(1012, 700);
    env_wide.dark_mode = true;
    let mut env_narrow = MediaEnv::new(1011, 700);
    env_narrow.dark_mode = false;

    let st_wide = compute_box_styles(&doc, css, &env_wide);
    let st_narrow = compute_box_styles(&doc, css, &env_narrow);

    let p_id = doc.get_element_by_id("p").expect("p");
    let rng_id = doc.get_element_by_id("rng").expect("rng");
    let dbl_id = doc.get_element_by_id("dbl").expect("dbl");
    let bad_id = doc.get_element_by_id("bad").expect("bad");
    let dark_id = doc.get_element_by_id("dark").expect("dark");
    let frac_id = doc.get_element_by_id("frac").expect("frac");

    // media="print" never matches screen; unrecognized feature fails closed.
    assert_eq!(st_wide[p_id].color, ColorRgba { r: 0x00, g: 0x11, b: 0x22, a: 255 });
    assert_eq!(st_wide[bad_id].background, ColorRgba { r: 0x00, g: 0xaa, b: 0x44, a: 255 });

    // (width >= 1012px) and (min-width: 1011.98px) match at 1012, fail at 1011.
    assert_eq!(st_wide[rng_id].background, ColorRgba { r: 0x11, g: 0x22, b: 0x33, a: 255 });
    assert_eq!(st_narrow[rng_id].background, ColorRgba { r: 0xee, g: 0xee, b: 0xee, a: 255 });
    assert_ne!(st_wide[rng_id].background, st_narrow[rng_id].background);

    assert_eq!(st_wide[frac_id].background, ColorRgba { r: 0x44, g: 0x55, b: 0x66, a: 255 });
    assert_eq!(st_narrow[frac_id].background, ColorRgba { r: 0xdd, g: 0xdd, b: 0xdd, a: 255 });
    assert_ne!(st_wide[frac_id].background, st_narrow[frac_id].background);

    // Chained double range (600px <= width <= 1012px) matches both 1011 and 1012, fails at 1200.
    let env_over = MediaEnv::new(1200, 700);
    let st_over = compute_box_styles(&doc, css, &env_over);
    assert_eq!(st_wide[dbl_id].background, ColorRgba { r: 0x22, g: 0x33, b: 0x44, a: 255 });
    assert_eq!(st_over[dbl_id].background, ColorRgba { r: 0xee, g: 0xee, b: 0xee, a: 255 });
    assert_ne!(st_wide[dbl_id].background, st_over[dbl_id].background);

    // Dark + hover + not forced-colors compound MQ4.
    assert_eq!(st_wide[dark_id].background, ColorRgba { r: 0x10, g: 0x20, b: 0x30, a: 255 });
    assert_eq!(st_narrow[dark_id].background, ColorRgba { r: 0xdd, g: 0xdd, b: 0xdd, a: 255 });
    assert_ne!(st_wide[dark_id].background, st_narrow[dark_id].background);
}

#[test]
fn calc_expression_unary_minus_and_css21_auto_pct_height_laws() {
    let html = r#"<!doctype html><html><body style="margin:0;">
      <div id="prec" style="width:calc(10px + 20px * 2);height:calc((10px + 20px) * 2);background:#123456;"></div>
      <div id="neg" style="position:relative;top:calc(20em*-1);width:calc(120px / 3);height:20px;"></div>
      <div id="auto_wrap" style="height:auto;">
        <a id="auto_pct" style="display:block;height:100%;background:#11aa22;">WikiLink</a>
      </div>
      <div id="def_wrap" style="height:200px;">
        <a id="def_pct" style="display:block;height:100%;background:#22bb33;">DefLink</a>
      </div>
      <div id="vh_box" style="height:auto;">
        <div id="vh_kid" style="height:100vh;">VH</div>
      </div>
      <div id="fixed_pct" style="position:fixed;height:50%;">Fixed</div>
    </body></html>"#;

    let doc = parse_html5(html);
    let env = MediaEnv::new(800, 600);
    let scene = layout_document_v2(&doc, "", &env);
    let styles = compute_box_styles(&doc, "", &env);

    let prec_id = doc.get_element_by_id("prec").expect("prec");
    let neg_id = doc.get_element_by_id("neg").expect("neg");
    let auto_pct_id = doc.get_element_by_id("auto_pct").expect("auto_pct");
    let def_pct_id = doc.get_element_by_id("def_pct").expect("def_pct");
    let vh_kid_id = doc.get_element_by_id("vh_kid").expect("vh_kid");
    let fixed_pct_id = doc.get_element_by_id("fixed_pct").expect("fixed_pct");

    assert_eq!(styles[prec_id].width, Some(50));
    assert_eq!(styles[prec_id].height, Some(60));
    assert_eq!(styles[neg_id].top, Some(-320));
    assert_eq!(styles[neg_id].width, Some(40));

    // CSS 2.1 10.5: height: 100% inside height: auto computes to None (auto), NOT viewport_h.
    assert_eq!(styles[auto_pct_id].height, None);
    assert_eq!(styles[def_pct_id].height, Some(200));
    let auto_h = scene.bounds_of(auto_pct_id).expect("auto bounds").3;
    let def_h = scene.bounds_of(def_pct_id).expect("def bounds").3;
    assert!(auto_h < 60, "auto_pct should shrink to text height, got {auto_h}");
    assert_eq!(def_h, 200);
    assert_ne!(auto_h, def_h);

    // 100vh and position: fixed percentage heights still resolve against viewport_h.
    assert_eq!(styles[vh_kid_id].height, Some(600));
    assert_eq!(styles[fixed_pct_id].height, Some(300));
}

#[test]
fn whatwg_ua_defaults_and_sr_clip_counterfactual_laws() {
    let html = r#"<!doctype html><html><body>
      <datalist><option>HiddenOpt</option></datalist>
      <div id="hid_el" hidden>AttrHidden</div>
      <div id="until_el" hidden="until-found">UntilFoundVisible</div>
      <dialog id="dlg_closed">ClosedDialog</dialog>
      <dialog id="dlg_open" open>OpenDialog</dialog>
      <div id="pop_closed" popover>ClosedPopover</div>
      <div id="pop_open" popover popover-open>OpenPopover</div>
      <details id="det_closed"><summary>DetSummary</summary><p>DetSecret</p>RawSecret</details>
      <details id="det_open" open><summary>OpenSummary</summary><p>DetShown</p></details>
      <span id="sr1" style="position:absolute;clip:rect(1px, 1px, 1px, 1px);">SrClipRect</span>
      <span id="sr2" style="clip-path:inset(50%);">SrClipPath</span>
      <div id="tiny" style="width:1px;height:1px;overflow:hidden;">TinyBox</div>
      <div id="ov_vis" style="width:80px;height:20px;overflow:hidden;overflow-x:visible;background:#334455;">OvBox</div>
    </body></html>"#;

    let doc = parse_html5(html);
    let env = MediaEnv::new(800, 600);
    let scene_base = layout_document_v2(&doc, "", &env);
    let scene_unhid = layout_document_v2(
        &doc,
        "#sr1 { clip: auto !important; } #sr2 { clip-path: none !important; }",
        &env,
    );
    let styles = compute_box_styles(&doc, "", &env);

    assert!(!has_text(&scene_base.paint_cmds, "HiddenOpt"));
    assert!(!has_text(&scene_base.paint_cmds, "AttrHidden"));
    assert!(has_text(&scene_base.paint_cmds, "UntilFoundVisible"));
    assert!(!has_text(&scene_base.paint_cmds, "ClosedDialog"));
    assert!(has_text(&scene_base.paint_cmds, "OpenDialog"));
    assert!(!has_text(&scene_base.paint_cmds, "ClosedPopover"));
    assert!(has_text(&scene_base.paint_cmds, "OpenPopover"));
    assert!(has_text(&scene_base.paint_cmds, "DetSummary"));
    assert!(!has_text(&scene_base.paint_cmds, "DetSecret"));
    assert!(!has_text(&scene_base.paint_cmds, "RawSecret"));
    assert!(has_text(&scene_base.paint_cmds, "DetShown"));
    assert!(!has_text(&scene_base.paint_cmds, "SrClipRect"));
    assert!(!has_text(&scene_base.paint_cmds, "SrClipPath"));
    assert!(!has_text(&scene_base.paint_cmds, "TinyBox"));

    // Counterfactual: clip: auto / clip-path: none restores SR-clipped elements.
    assert!(has_text(&scene_unhid.paint_cmds, "SrClipRect"));
    assert!(has_text(&scene_unhid.paint_cmds, "SrClipPath"));
    assert_ne!(scene_base.paint_cmds, scene_unhid.paint_cmds);

    // overflow: hidden is not clobbered by overflow-x: visible.
    let ov_id = doc.get_element_by_id("ov_vis").expect("ov_vis");
    assert!(styles[ov_id].overflow_hidden);

    // Elements with hidden/closed defaults map to DisplayV2::None.
    assert_eq!(styles[doc.get_element_by_id("hid_el").expect("h")].display, DisplayV2::None);
    assert_ne!(styles[doc.get_element_by_id("until_el").expect("u")].display, DisplayV2::None);
    assert_eq!(styles[doc.get_element_by_id("dlg_closed").expect("dc")].display, DisplayV2::None);
    assert_ne!(styles[doc.get_element_by_id("dlg_open").expect("do")].display, DisplayV2::None);
    assert_eq!(styles[doc.get_element_by_id("pop_closed").expect("pc")].display, DisplayV2::None);
    assert_ne!(styles[doc.get_element_by_id("pop_open").expect("po")].display, DisplayV2::None);
}

#[test]
fn selectors_level4_case_insensitive_nth_anb_and_states_laws() {
    let html = r#"<!doctype html><html><body>
      <div id="ci" data-role="nav">CI</div>
      <div id="cs" data-role="nav">CS</div>
      <button id="btn_dis" disabled>Dis</button>
      <button id="btn_en">En</button>
      <div id="emp"></div>
      <div id="non_emp"><span>x</span></div>
      <div id="pop" popover popover-open>Pop</div>
      <div id="only_wrap"><span id="only_kid">Only</span></div>
      <ul id="list">
        <li id="li1">1</li>
        <li id="li2">2</li>
        <li id="li3">3</li>
        <li id="li4">4</li>
      </ul>
      <select><option id="opt_sel" selected>A</option><option id="opt_unsel">B</option></select>
    </body></html>"#;

    let css = r#"
      [data-role="Nav" i] { color: #118822; }
      #cs[data-role="Nav" s] { color: #cc0000; }
      button:disabled { background: #991111; }
      button:enabled { background: #119933; }
      #emp:empty { background: #224466; }
      #non_emp:empty { background: #cc0000; }
      div:popover-open { color: #336699; }
      span:only-child { color: #aa44bb; }
      #list > li:nth-child(2n+1) { color: #1010aa; }
      #list > li:nth-child(-n+2) { background: #abcdef; }
      #list > li:last-of-type { background: #654321; }
      option:checked { color: #0088aa; }
    "#;

    let mut doc = parse_html5(html);
    let env = MediaEnv::new(800, 600);
    let st_a = compute_box_styles(&doc, css, &env);

    let ci_id = doc.get_element_by_id("ci").expect("ci");
    let cs_id = doc.get_element_by_id("cs").expect("cs");
    let btn_dis = doc.get_element_by_id("btn_dis").expect("btn_dis");
    let btn_en = doc.get_element_by_id("btn_en").expect("btn_en");
    let emp_id = doc.get_element_by_id("emp").expect("emp");
    let non_emp_id = doc.get_element_by_id("non_emp").expect("non_emp");
    let pop_id = doc.get_element_by_id("pop").expect("pop");
    let only_id = doc.get_element_by_id("only_kid").expect("only_kid");
    let li1 = doc.get_element_by_id("li1").expect("li1");
    let li2 = doc.get_element_by_id("li2").expect("li2");
    let li3 = doc.get_element_by_id("li3").expect("li3");
    let li4 = doc.get_element_by_id("li4").expect("li4");
    let opt_sel = doc.get_element_by_id("opt_sel").expect("opt_sel");
    let opt_unsel = doc.get_element_by_id("opt_unsel").expect("opt_unsel");

    assert_eq!(st_a[ci_id].color, ColorRgba { r: 0x11, g: 0x88, b: 0x22, a: 255 });
    assert_ne!(st_a[cs_id].color, ColorRgba { r: 0xcc, g: 0x00, b: 0x00, a: 255 });
    assert_eq!(st_a[btn_dis].background, ColorRgba { r: 0x99, g: 0x11, b: 0x11, a: 255 });
    assert_eq!(st_a[btn_en].background, ColorRgba { r: 0x11, g: 0x99, b: 0x33, a: 255 });
    assert_ne!(st_a[btn_dis].background, st_a[btn_en].background);
    assert_eq!(st_a[emp_id].background, ColorRgba { r: 0x22, g: 0x44, b: 0x66, a: 255 });
    assert_ne!(st_a[non_emp_id].background, ColorRgba { r: 0xcc, g: 0x00, b: 0x00, a: 255 });
    assert_eq!(st_a[pop_id].color, ColorRgba { r: 0x33, g: 0x66, b: 0x99, a: 255 });
    assert_eq!(st_a[only_id].color, ColorRgba { r: 0xaa, g: 0x44, b: 0xbb, a: 255 });
    assert_eq!(st_a[li1].color, ColorRgba { r: 0x10, g: 0x10, b: 0xaa, a: 255 });
    assert_eq!(st_a[li3].color, ColorRgba { r: 0x10, g: 0x10, b: 0xaa, a: 255 });
    assert_ne!(st_a[li2].color, ColorRgba { r: 0x10, g: 0x10, b: 0xaa, a: 255 });
    assert_eq!(st_a[li2].background, ColorRgba { r: 0xab, g: 0xcd, b: 0xef, a: 255 });
    assert_eq!(st_a[li4].background, ColorRgba { r: 0x65, g: 0x43, b: 0x21, a: 255 });
    assert_eq!(st_a[opt_sel].color, ColorRgba { r: 0x00, g: 0x88, b: 0xaa, a: 255 });
    assert_ne!(st_a[opt_sel].color, st_a[opt_unsel].color);

    // Counterfactual DOM mutation: adding a sibling invalidates :only-child.
    let only_wrap = doc.get_element_by_id("only_wrap").expect("only_wrap");
    let extra = doc.create_element("span");
    let _ = doc.append_child(only_wrap, extra);
    let st_b = compute_box_styles(&doc, css, &env);
    assert_ne!(st_a[only_id].color, st_b[only_id].color);
}

#[test]
fn flexbox_auto_min_width_and_table_shrink_borderless_laws() {
    let html = r#"<!doctype html><html><body style="margin:0;">
      <div id="flex_row" style="display:flex;width:160px;">
        <div id="nav_item" style="flex-shrink:1;">Documentation</div>
        <div id="ov_item" style="flex-shrink:1;overflow:hidden;">ReferencesExtraLongToken</div>
      </div>
      <table id="tbl_clean" border="0">
        <tr><td id="c1">1</td><td id="c2">2</td></tr>
      </table>
      <table id="tbl_wide" style="width:400px;" border="1">
        <tr><td id="w1">A</td><td id="w2">B</td></tr>
      </table>
    </body></html>"#;

    let doc = parse_html5(html);
    let env = MediaEnv::new(800, 600);
    let scene_clean = layout_document_v2(&doc, "", &env);

    let nav_id = doc.get_element_by_id("nav_item").expect("nav_item");
    let ov_id = doc.get_element_by_id("ov_item").expect("ov_item");
    let c1_id = doc.get_element_by_id("c1").expect("c1");
    let tbl_clean_id = doc.get_element_by_id("tbl_clean").expect("tbl_clean");
    let tbl_wide_id = doc.get_element_by_id("tbl_wide").expect("tbl_wide");

    let nav_w = scene_clean.bounds_of(nav_id).expect("nav").2;
    let ov_w = scene_clean.bounds_of(ov_id).expect("ov").2;
    assert!(nav_w >= 90, "non-overflow flex item must preserve min-content width, got {nav_w}");
    assert!(ov_w < nav_w, "overflow:hidden flex item must shrink below min-content, got {ov_w} vs {nav_w}");

    // Counterfactual: setting min-width: 0 on #nav_item shrinks #nav_item.
    let scene_min0 = layout_document_v2(&doc, "#nav_item { min-width: 0; }", &env);
    let nav_w_min0 = scene_min0.bounds_of(nav_id).expect("nav min0").2;
    assert_ne!(nav_w, nav_w_min0);

    // Table with border="0" shrinks columns below 40px and emits 0 StrokeRects on its own.
    let c1_w = scene_clean.bounds_of(c1_id).expect("c1").2;
    let tbl_clean_w = scene_clean.bounds_of(tbl_clean_id).expect("tbl_clean").2;
    let tbl_wide_w = scene_clean.bounds_of(tbl_wide_id).expect("tbl_wide").2;
    assert!(c1_w < 40, "shrink-to-fit table cell should be < 40px, got {c1_w}");
    assert!(tbl_clean_w < 80, "shrink-to-fit table should be < 80px, got {tbl_clean_w}");
    assert_eq!(tbl_wide_w, 400);
    assert_ne!(tbl_clean_w, tbl_wide_w);

    let doc_no_border = parse_html5(r#"<!doctype html><html><body><table><tr><td>X</td><td>Y</td></tr></table></body></html>"#);
    let doc_with_border = parse_html5(r#"<!doctype html><html><body><table border="1"><tr><td>X</td><td>Y</td></tr></table></body></html>"#);
    let s_nb = layout_document_v2(&doc_no_border, "", &env);
    let s_wb = layout_document_v2(&doc_with_border, "", &env);
    assert_eq!(count_stroke_rects(&s_nb.paint_cmds), 0);
    assert_eq!(count_stroke_rects(&s_wb.paint_cmds), 2);
    assert_ne!(s_nb.paint_cmds, s_wb.paint_cmds);

    // O(N) memoized measure_min_content_w stays fast on deeply nested flex trees.
    let mut deep_html = String::from("<!doctype html><html><body>");
    for _ in 0..24 {
        deep_html.push_str(r#"<div style="display:flex;"><div style="display:flex;"><span>a</span><span>b</span></div>"#);
    }
    deep_html.push_str("<span>leaf</span>");
    for _ in 0..24 {
        deep_html.push_str("</div>");
    }
    deep_html.push_str("</body></html>");
    let deep_doc = parse_html5(&deep_html);
    let rules = parse_stylesheet_v2("", &env);
    let idx = RuleIndex::build(&rules);
    let t0 = Instant::now();
    let _ = layout_document_v2_with_rules(&deep_doc, &rules, Some(&idx), &env);
    assert!(t0.elapsed().as_millis() < 100, "deep flex took too long");
}

#[test]
fn css21_ifc_wrapping_and_zero_height_overflow_clip_laws() {
    let html_ifc = r#"<!doctype html><html><body style="margin:0;">
      <div id="p1" style="width:320px;">Hello <b>world</b> and <span>friends</span></div>
      <div id="p2" style="width:90px;">First SupercalifragilisticToken</div>
    </body></html>"#;
    let doc_ifc = parse_html5(html_ifc);
    let env = MediaEnv::new(800, 600);
    let scene_ifc = layout_document_v2(&doc_ifc, "", &env);

    let (hx, hy, _) = find_text_run(&scene_ifc.paint_cmds, "Hello").expect("Hello");
    let (wx, wy, _) = find_text_run(&scene_ifc.paint_cmds, "world").expect("world");
    let (ax, ay, _) = find_text_run(&scene_ifc.paint_cmds, "and").expect("and");
    let (fx, fy, _) = find_text_run(&scene_ifc.paint_cmds, "friends").expect("friends");
    assert_eq!(hy, wy);
    assert_eq!(wy, ay);
    assert_eq!(ay, fy);
    assert!(hx < wx && wx < ax && ax < fx, "IFC must advance left-to-right: {hx},{wx},{ax},{fx}");

    // Wrapped line must align cleanly at x=0 (pending_space = false, no leading space indent).
    let (tok_x, tok_y, _) = find_text_run(&scene_ifc.paint_cmds, "SupercalifragilisticToken").expect("token");
    let (first_x, first_y, _) = find_text_run(&scene_ifc.paint_cmds, "First").expect("First");
    assert_eq!(first_x, 0);
    assert_eq!(tok_x, 0);
    assert!(tok_y > first_y);

    // Zero-height overflow: hidden suppresses ALL descendant PaintCmds (Wikipedia collapsed menu).
    let html_clip = r#"<!doctype html><html><body style="margin:0;">
      <div id="dropdown" style="height:0;overflow:hidden auto;border:1px solid #112233;">
        <span style="color:#ff0000;">DropdownItem</span>
        <div style="position:absolute;top:20px;width:100px;height:40px;background:#00ffaa;">PopupBox</div>
      </div>
    </body></html>"#;
    let doc_clip = parse_html5(html_clip);
    let scene_closed = layout_document_v2(&doc_clip, "", &env);
    let scene_open = layout_document_v2(&doc_clip, "#dropdown { height: 120px !important; }", &env);

    let c_popup = ColorRgba { r: 0x00, g: 0xff, b: 0xaa, a: 255 };
    assert!(!has_text(&scene_closed.paint_cmds, "DropdownItem"));
    assert_eq!(count_fill_color(&scene_closed.paint_cmds, c_popup), 0);
    assert_eq!(count_stroke_rects(&scene_closed.paint_cmds), 0);

    assert!(has_text(&scene_open.paint_cmds, "DropdownItem"));
    assert_eq!(count_fill_color(&scene_open.paint_cmds, c_popup), 1);
    assert_ne!(scene_closed.paint_cmds, scene_open.paint_cmds);
}

#[test]
fn mq4_calc_min_max_clamp_inside_media_counterfactual_laws() {
    let html = r#"<!doctype html><html><body style="margin:0;">
      <div id="calc_box">C</div>
      <div id="min_box">Min</div>
      <div id="max_box">Max</div>
      <div id="clamp_box">Clamp</div>
    </body></html>"#;
    let css = r#"
      #calc_box, #min_box, #max_box, #clamp_box { width: 40px; height: 20px; background: #111111; }
      @media screen and (max-width:calc(1120px - 1px)) {
        #calc_box { background: #22aa44; }
      }
      @media (min-width: min(900px, 1200px)) {
        #min_box { background: #3366cc; }
      }
      @media (max-width: max(600px, 950px)) {
        #max_box { background: #dd7722; }
      }
      @media (min-width: clamp(800px, 1000px, 1100px)) {
        #clamp_box { background: #aa3399; }
      }
    "#;
    let doc = parse_html5(html);
    let scene_1119 = layout_document_v2(&doc, css, &MediaEnv::new(1119, 720));
    let scene_1120 = layout_document_v2(&doc, css, &MediaEnv::new(1120, 720));
    let scene_850 = layout_document_v2(&doc, css, &MediaEnv::new(850, 720));

    let c_calc = ColorRgba { r: 0x22, g: 0xaa, b: 0x44, a: 255 };
    let c_min = ColorRgba { r: 0x33, g: 0x66, b: 0xcc, a: 255 };
    let c_max = ColorRgba { r: 0xdd, g: 0x77, b: 0x22, a: 255 };
    let c_clamp = ColorRgba { r: 0xaa, g: 0x33, b: 0x99, a: 255 };

    // Counterfactual: max-width:calc(1120px - 1px) matches at 1119px and misses at 1120px.
    assert_eq!(count_fill_color(&scene_1119.paint_cmds, c_calc), 1);
    assert_eq!(count_fill_color(&scene_1120.paint_cmds, c_calc), 0);
    assert_ne!(
        count_fill_color(&scene_1119.paint_cmds, c_calc),
        count_fill_color(&scene_1120.paint_cmds, c_calc)
    );

    // min(900px, 1200px) = 900px: matches at 1119px, misses at 850px.
    assert_eq!(count_fill_color(&scene_1119.paint_cmds, c_min), 1);
    assert_eq!(count_fill_color(&scene_850.paint_cmds, c_min), 0);
    assert_ne!(
        count_fill_color(&scene_1119.paint_cmds, c_min),
        count_fill_color(&scene_850.paint_cmds, c_min)
    );

    // max(600px, 950px) = 950px: matches at 850px, misses at 1119px.
    assert_eq!(count_fill_color(&scene_850.paint_cmds, c_max), 1);
    assert_eq!(count_fill_color(&scene_1119.paint_cmds, c_max), 0);
    assert_ne!(
        count_fill_color(&scene_850.paint_cmds, c_max),
        count_fill_color(&scene_1119.paint_cmds, c_max)
    );

    // clamp(800px, 1000px, 1100px) = 1000px: matches at 1119px, misses at 850px.
    assert_eq!(count_fill_color(&scene_1119.paint_cmds, c_clamp), 1);
    assert_eq!(count_fill_color(&scene_850.paint_cmds, c_clamp), 0);
    assert_ne!(
        count_fill_color(&scene_1119.paint_cmds, c_clamp),
        count_fill_color(&scene_850.paint_cmds, c_clamp)
    );
}

#[test]
fn overflow_hidden_auto_height_narrow_container_preserves_absolute_child_bounds_laws() {
    let html = r#"<!doctype html><html><body style="margin:0;">
      <div id="grid" style="display:grid;grid-template-columns:50px 1fr;">
        <div id="rail">Rail</div>
        <div id="host" style="position:relative;overflow:hidden;">
          <div id="abs_child" style="position:absolute;top:0;left:0;right:0;bottom:0;background:#123456;">AbsView</div>
        </div>
      </div>
    </body></html>"#;
    let doc = parse_html5(html);
    let abs_id = doc.get_element_by_id("abs_child").expect("abs_child");
    let env = MediaEnv::new(1160, 720);

    // height:auto; overflow:hidden narrow container (bw < viewport_w, bh == 0) preserves child bounds & paint.
    let scene_auto = layout_document_v2(&doc, "", &env);
    let scene_zero = layout_document_v2(&doc, "#host { height: 0; }", &env);

    assert!(
        scene_auto.bounds_of(abs_id).is_some(),
        "auto-height overflow:hidden narrow container must preserve position:absolute child bounds"
    );
    assert!(
        scene_zero.bounds_of(abs_id).is_none(),
        "explicit height:0 overflow:hidden container must suppress position:absolute child bounds"
    );
    assert_ne!(
        scene_auto.bounds_of(abs_id).is_some(),
        scene_zero.bounds_of(abs_id).is_some()
    );
    assert!(has_text(&scene_auto.paint_cmds, "AbsView"));
    assert!(!has_text(&scene_zero.paint_cmds, "AbsView"));
}
