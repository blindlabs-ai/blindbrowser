//! BlindBrowser V2 Web Platform Laws: HTML5, Entities, SVG/Canvas2D, CSS3, Grid/Table, Chrome/Storage.

use blindbrowser::browser_chrome::{
    dispatch_dom_event, extract_origin, normalize_omnibox_url, BrowserWorkspace, DevToolsInspector,
    EventPhase,
};
use blindbrowser::css_cascade::{
    compute_style_v2, eval_length_px, parse_stylesheet_v2, resolve_var_expr, selector_matches_v2,
    selector_specificity, MediaEnv, StyleV2,
};
use blindbrowser::css_grid_table::{layout_document_v2, wrap_text_lines};
use blindbrowser::css_layout::{ColorRgba, PaintCmd, RectU32};
use blindbrowser::html5_tree::{decode_html_entities, extract_forms, parse_html5};
use blindbrowser::svg_canvas::{compile_svg_element, Canvas2dContext};
use blindbrowser::JsPolicy;
use std::collections::BTreeMap;

#[test]
fn html5_implicit_close_forms_and_single_pass_entities() {
    assert_eq!(decode_html_entities("&amp;lt;&mdash;&rarr;&#65;&#x2713;&copy;&bull;"), "&lt;\u{2014}\u{2192}A\u{2713}\u{00A9}\u{2022}");
    let html = r#"
        <div id="wrap">
            <p id="p1">First &amp; bold<p id="p2">Second
            <ul><li id="l1">One<li id="l2">Two</ul>
            <table><thead><tr><th>K<th>V<tbody><tr><td id="c1">A<td id="c2">B</table>
            <form action="/submit" method="POST">
                <input name="email" type="email" value="a@b.c">
                <input name="agree" type="checkbox" checked>
                <textarea name="bio">Hello &mdash; world</textarea>
                <select name="tier"><option value="free">Free<option value="pro" selected>Pro</select>
            </form>
            <iframe src="https://evil.example"></iframe>
        </div>
    "#;
    let doc = parse_html5(html);
    let p1 = doc.get_element_by_id("p1").expect("p1");
    let p2 = doc.get_element_by_id("p2").expect("p2");
    assert_eq!(doc.node(p1).and_then(|n| n.parent), doc.node(p2).and_then(|n| n.parent));
    let l1 = doc.get_element_by_id("l1").expect("l1");
    let l2 = doc.get_element_by_id("l2").expect("l2");
    assert_eq!(doc.node(l1).and_then(|n| n.parent), doc.node(l2).and_then(|n| n.parent));
    assert_ne!(doc.node(l2).and_then(|n| n.parent), Some(l1));
    let forms = extract_forms(&doc);
    assert_eq!(forms.len(), 1);
    assert_eq!(forms[0].method, "post");
    assert_eq!(forms[0].fields.len(), 4);
    assert!(forms[0].fields[1].checked);
    assert_eq!(forms[0].fields[2].value, "Hello \u{2014} world");
    assert_eq!(forms[0].fields[3].value, "pro");
    assert_eq!(doc.stats.stripped_tags, 1);
}

#[test]
fn inline_svg_and_canvas2d_lower_to_stage1_paint_cmds() {
    let html = r##"
        <svg id="chart" viewBox="0 0 100 100" width="200" height="200">
            <rect x="5" y="5" width="40" height="20" rx="4" fill="#2563eb" stroke="black" />
            <circle cx="70" cy="30" r="15" fill="green" />
            <line x1="0" y1="80" x2="100" y2="80" stroke="red" stroke-width="2" />
            <polyline points="10,60 40,50 80,70" stroke="navy" fill="none" />
            <polygon points="10,90 30,70 50,90" fill="orange" />
            <path d="M 60 60 L 90 60 V 90 H 60 Z" fill="cyan" stroke="black" />
            <text x="10" y="20" fill="white">KPI</text>
        </svg>
    "##;
    let doc = parse_html5(html);
    let svg_id = doc.get_element_by_id("chart").expect("svg");
    let cmds = compile_svg_element(&doc, svg_id, RectU32 { x: 10, y: 10, w: 200, h: 200 });
    assert!(cmds.iter().any(|c| matches!(c, PaintCmd::FillRect { radius: 8, .. })));
    assert!(cmds.iter().any(|c| matches!(c, PaintCmd::FillRect { radius: 30, .. })));
    assert!(cmds.iter().any(|c| matches!(c, PaintCmd::TextRun { text, .. } if text == "KPI")));
    assert!(cmds.len() >= 20);

    let mut ctx = Canvas2dContext::new(200, 120);
    assert!(ctx.set_fill_style_css("#16a34a"));
    ctx.fill_rect(10.0, 10.0, 40.0, 20.0);
    ctx.stroke_rect(10.0, 10.0, 40.0, 20.0);
    ctx.clear_rect(15.0, 15.0, 10.0, 10.0);
    ctx.begin_path();
    ctx.move_to(60.0, 20.0);
    ctx.line_to(110.0, 20.0);
    ctx.line_to(85.0, 60.0);
    ctx.close_path();
    ctx.fill();
    ctx.begin_path();
    ctx.arc(150.0, 60.0, 20.0, 0.0, core::f32::consts::TAU);
    ctx.stroke();
    ctx.fill_text("Canvas2D", 12.0, 95.0);
    assert!(ctx.commands().iter().any(|c| matches!(c, PaintCmd::TextRun { text, .. } if text == "Canvas2D")));
    assert!(ctx.commands().len() >= 30);
}

#[test]
fn css3_specificity_combinators_vars_media_and_calc() {
    assert!(selector_specificity("#hero") > selector_specificity(".card.active"));
    assert!(selector_specificity("div.card[data-k=1]:hover") == (0, 3, 1));
    let html = r#"
        <html id="root">
            <div class="box">
                <h1 id="t1">Head</h1>
                <p id="p1" class="lead" data-role="primary" style="color: red;">Lead</p>
                <p id="p2" class="lead">Second</p>
                <input id="chk" type="checkbox" checked />
            </div>
        </html>
    "#;
    let doc = parse_html5(html);
    let css = r#"
        :root { --brand: #2563eb; --gap-w: 40px; }
        .box > p.lead[data-role="primary"] { color: var(--missing, var(--brand)) !important; width: calc(100% - var(--gap-w)); }
        h1 + p { font-size: 2rem; }
        .box p:nth-child(odd) { font-weight: bold; }
        input:checked { background: green; }
        @media (max-width: 600px) and (prefers-color-scheme: dark) {
            #p2 { background: #111827; color: white; }
        }
    "#;
    let mut env = MediaEnv::new(500, 800);
    env.dark_mode = true;
    let rules = parse_stylesheet_v2(css, &env);
    let root_id = doc.get_element_by_id("root").expect("root");
    let p1_id = doc.get_element_by_id("p1").expect("p1");
    let p2_id = doc.get_element_by_id("p2").expect("p2");
    let chk_id = doc.get_element_by_id("chk").expect("chk");
    let root_st = compute_style_v2(&doc, root_id, &StyleV2::default(), &rules, 500, 800, &env);
    let p1_st = compute_style_v2(&doc, p1_id, &root_st, &rules, 500, 800, &env);
    let p2_st = compute_style_v2(&doc, p2_id, &root_st, &rules, 500, 800, &env);
    let chk_st = compute_style_v2(&doc, chk_id, &root_st, &rules, 500, 800, &env);
    assert_eq!(p1_st.color, ColorRgba { r: 37, g: 99, b: 235, a: 255 });
    assert_eq!(p1_st.width, Some(460));
    assert_eq!(p1_st.font_size, 32);
    assert_eq!(p2_st.color, ColorRgba::WHITE);
    assert_eq!(chk_st.background, ColorRgba { r: 22, g: 163, b: 74, a: 255 });
    assert!(selector_matches_v2(&doc, p2_id, ".box p:nth-child(odd)", &env));
    assert_eq!(eval_length_px("calc(50vw - 10px)", 500, 16, &env), Some(240));
    let mut cyc = BTreeMap::new();
    cyc.insert("--a".to_string(), "var(--b)".to_string());
    cyc.insert("--b".to_string(), "var(--a)".to_string());
    assert!(resolve_var_expr("var(--a)", &cyc, 0).is_empty());
    assert_eq!(resolve_var_expr("var(--a, #123456)", &cyc, 0), "#123456");
}

#[test]
fn layout_v2_grid_table_word_wrap_and_z_index_hit_test() {
    let wrapped = wrap_text_lines("BlindBrowser renders crisp wrapped text across columns", 16, 120);
    assert!(wrapped.len() >= 3);
    let html = r#"
        <div id="grid" style="display: grid; grid-template-columns: repeat(3, 1fr); gap: 10px; width: 320px;">
            <div id="g1" style="grid-column: span 2; height: 40px;">Wide</div>
            <div id="g2" style="height: 40px;">Cell</div>
        </div>
        <table id="tbl" style="width: 300px;">
            <tr><th id="th1">Metric</th><th id="th2">Value</th></tr>
            <tr><td id="td1">Latency</td><td id="td2">1.2ms</td></tr>
        </table>
        <div id="stage" style="position: relative; width: 200px; height: 100px;">
            <div id="top" style="position: absolute; top: 10px; left: 10px; width: 80px; height: 40px; z-index: 10; background: red;">Top</div>
            <div id="bot" style="position: absolute; top: 10px; left: 10px; width: 80px; height: 40px; z-index: 1; background: blue;">Bot</div>
        </div>
    "#;
    let doc = parse_html5(html);
    let scene = layout_document_v2(&doc, "", &MediaEnv::new(800, 600));
    let g1 = scene.bounds_of(doc.get_element_by_id("g1").expect("g1")).expect("g1 bounds");
    let g2 = scene.bounds_of(doc.get_element_by_id("g2").expect("g2")).expect("g2 bounds");
    assert_eq!(g1.2, 210);
    assert_eq!(g2.0, 220);
    let th1 = scene.bounds_of(doc.get_element_by_id("th1").expect("th1")).expect("th1");
    let td2 = scene.bounds_of(doc.get_element_by_id("td2").expect("td2")).expect("td2");
    assert!(td2.0 > th1.0 && td2.1 > th1.1);
    let top_id = doc.get_element_by_id("top").expect("top");
    let bot_id = doc.get_element_by_id("bot").expect("bot");
    let top_b = scene.bounds_of(top_id).expect("top bounds");
    let hit = scene.hit_test(top_b.0 + 10, top_b.1 + 10);
    assert_eq!(hit, Some(top_id));
    assert_ne!(hit, Some(bot_id));
}

#[test]
fn browser_chrome_origin_isolation_events_and_devtools_cow_diff() {
    assert_eq!(normalize_omnibox_url("javascript:alert(1)"), "about:blank");
    assert_eq!(normalize_omnibox_url("example.com/docs"), "https://example.com/docs");
    assert_eq!(extract_origin("HTTPS://App.Example:8443/path"), "https://app.example:8443");

    let mut ws = BrowserWorkspace::new(1024, 768);
    let t1 = ws.open_tab("https://alpha.example/home");
    ws.navigate_active("https://alpha.example/home", "<div id=\"a\"><button id=\"btn\">Go</button></div>", "", JsPolicy::default()).expect("nav1");
    ws.navigate_active("https://alpha.example/next", "<div id=\"b\">Next</div>", "", JsPolicy::default()).expect("nav2");
    assert!(ws.active_tab().expect("t1").history.can_go_back());
    assert_eq!(ws.active_tab_mut().expect("t1").history.back(), Some("https://alpha.example/home"));
    assert_eq!(ws.active_tab_mut().expect("t1").history.forward(), Some("https://alpha.example/next"));
    assert_eq!(ws.active_tab().expect("t1").history.reload(), Some("https://alpha.example/next"));

    let t2 = ws.open_tab("https://evil.example/steal");
    assert!(ws.local_storage_set(t1, "token", "secret-alpha"));
    assert_eq!(ws.local_storage_get(t1, "token"), Some("secret-alpha"));
    assert_ne!(ws.local_storage_get(t2, "token"), Some("secret-alpha"));
    assert_eq!(ws.local_storage_get(t2, "token"), None);
    assert!(ws.session_storage_set(t1, "step", "2"));
    assert_eq!(ws.session_storage_get(t2, "step"), None);

    ws.cookies_mut().set_cookie("https://alpha.example", "sid", "k9", true, true);
    ws.cookies_mut().set_cookie("https://alpha.example", "theme", "dark", true, false);
    assert_eq!(ws.cookies().get_for_script("https://alpha.example", "https://alpha.example"), vec![("theme".to_string(), "dark".to_string())]);
    assert!(ws.cookies().get_for_script("https://evil.example", "https://alpha.example").is_empty());
    assert_eq!(ws.cookies().get_for_request("https://alpha.example", "https://alpha.example").len(), 2);
    assert!(ws.cookies().get_for_request("https://evil.example", "https://alpha.example").is_empty());

    let doc = parse_html5("<section id=\"s\"><div id=\"d\"><button id=\"b\">Click</button></div></section>");
    let btn = doc.get_element_by_id("b").expect("b");
    let div = doc.get_element_by_id("d").expect("d");
    let ev = dispatch_dom_event(&doc, btn, "click", |step, st| {
        if step.phase == EventPhase::Target { st.prevent_default(); }
        if step.phase == EventPhase::Bubble && step.node_id == div { st.stop_propagation(); }
    });
    assert!(ev.default_prevented && ev.propagation_stopped);
    assert_eq!(ev.visited.first().map(|s| s.phase), Some(EventPhase::Capture));
    assert!(ev.visited.iter().any(|s| s.phase == EventPhase::Target && s.node_id == btn));
    assert_eq!(ev.visited.last().map(|s| (s.phase, s.node_id)), Some((EventPhase::Bubble, div)));

    let mut fork = doc.clone();
    assert!(fork.set_text_content(btn, "Clicked"));
    assert!(!DevToolsInspector::agent_cow_diff(&doc, &fork).is_empty());
    assert!(!DevToolsInspector::elements_tree(&doc).is_empty());
    ws.add_bookmark("Alpha", "https://alpha.example");
    assert_eq!(ws.bookmarks().len(), 1);
    assert!(!ws.network_log().is_empty());
    assert!(ws.close_tab(t2));
    assert_eq!(ws.active_tab_id(), Some(t1));
}
