//! Counterfactual & W^X security laws for static-document `<body onload=...>` provenance.

#![forbid(unsafe_code)]

use blindbrowser::{BrowserTab, JsPolicy, JsTrap, JsVal, PaintCmd};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn count_text_runs(tab: &BrowserTab) -> usize {
    tab.layout()
        .paint_cmds
        .iter()
        .filter(|c| matches!(c, PaintCmd::TextRun { .. }))
        .count()
}

fn has_text_marker(tab: &BrowserTab, marker: &str) -> bool {
    tab.layout().paint_cmds.iter().any(|c| match c {
        PaintCmd::TextRun { text, .. } => text.contains(marker),
        _ => false,
    })
}

fn load_and_tick(html: &str) -> (BrowserTab, blindbrowser::PageLoadReport) {
    let mut tab = BrowserTab::new(800, 600);
    let report = tab
        .load_page("https://example.test/page", html, "", JsPolicy::browser_default())
        .expect("load_page");
    let _ = tab.tick_event_loop(20, 800.0, 600.0, 50_000);
    (tab, report)
}

#[test]
fn law_static_body_onload_reveals_hidden_page_variants() {
    let variants = [
        ("unquoted", "<body onload=showBody() style=visibility:hidden>"),
        ("double_quoted", "<body onload=\"showBody()\" style=\"visibility:hidden\">"),
        ("single_quoted", "<body onload='showBody()' style='visibility:hidden'>"),
        (
            "entity_encoded",
            "<body onload=\"window.__e=&quot;ok&quot; &amp;&amp; showBody()\" style=\"visibility:hidden\">",
        ),
        (
            "gt_in_quotes",
            "<body data-x=\"a>b\" onload=\"window.__gt=1; showBody()\" style=\"visibility:hidden\">",
        ),
    ];

    let no_onload_html = "<!doctype html><html><head>\
        <script>function showBody(){document.body.style.visibility='visible';}</script>\
        </head><body style=visibility:hidden><p>HELLO_VECTOR_2026</p></body></html>";
    let (cf_tab, _) = load_and_tick(no_onload_html);
    let cf_text = count_text_runs(&cf_tab);
    let cf_paint = cf_tab.layout().paint_cmds.len();
    assert_eq!(cf_text, 0, "counterfactual without onload must stay hidden");

    for (label, body_tag) in variants {
        let html = format!(
            "<!doctype html><html><head>\
             <script>window.__runs=0;function showBody(){{window.__runs++;document.body.style.visibility='visible';return true;}}</script>\
             </head>{body_tag}<p>HELLO_VECTOR_2026</p></body></html>"
        );
        let (mut tab, report) = load_and_tick(&html);
        assert!(
            report.sanitize.stripped_attrs >= 1,
            "{label}: html_sanitize::is_blocked_attr must stay untouched and count stripped onload"
        );
        let tr = count_text_runs(&tab);
        let pc = tab.layout().paint_cmds.len();
        assert_ne!(tr, cf_text, "{label}: text_runs must flip from hidden to visible");
        assert_ne!(pc, cf_paint, "{label}: paint_cmds must flip from hidden to visible");
        assert!(tr > 0, "{label}: expected visible text runs");
        assert!(has_text_marker(&tab, "HELLO_VECTOR_2026"), "{label}: marker text missing");
        assert_eq!(
            tab.eval_zerojs("window.__runs").expect("runs"),
            JsVal::Num(1.0),
            "{label}: static body onload must fire once"
        );
        for t in [40u64, 60, 80] {
            let _ = tab.tick_event_loop(t, 800.0, 600.0, 50_000);
        }
        assert_eq!(
            tab.eval_zerojs("window.__runs").expect("runs after extra ticks"),
            JsVal::Num(1.0),
            "{label}: static body onload must not re-fire"
        );
        if label == "entity_encoded" {
            assert_eq!(
                tab.eval_zerojs("window.__e").expect("entity decoded"),
                JsVal::Bool(true)
            );
        }
        if label == "gt_in_quotes" {
            assert_eq!(
                tab.eval_zerojs("window.__gt").expect("gt in quotes"),
                JsVal::Num(1.0)
            );
        }
    }
}

#[test]
fn law_static_body_onload_ignores_comments_and_inert_blocks() {
    let html = "<!doctype html><html><head>\
        <!-- <body onload=\"window.__bad_comment=1\"> -->\
        <script>var s = '<body onload=\"window.__bad_script=1\">';</script>\
        <style>/* <body onload=\"window.__bad_style=1\"> */</style>\
        <title><body onload=\"window.__bad_title=1\"></title>\
        <textarea><body onload=\"window.__bad_ta=1\"></textarea>\
        <noscript><body onload=\"window.__bad_ns=1\"></noscript>\
        <template><template><body onload=\"window.__bad_tpl=1\"></template></template>\
        <svg/><svg><!-- </svg> --><body onload=\"window.__bad_svg=1\"></svg>\
        <bodyx onload=\"window.__bad_prefix=1\"></bodyx>\
        <script>window.__good=0;</script>\
        </head>\
        <body onload=\"window.__good=42\"><p>OK</p></body></html>";
    let (mut tab, _) = load_and_tick(html);
    assert_eq!(tab.eval_zerojs("window.__good").expect("good"), JsVal::Num(42.0));
    for name in [
        "__bad_comment",
        "__bad_script",
        "__bad_style",
        "__bad_title",
        "__bad_ta",
        "__bad_ns",
        "__bad_tpl",
        "__bad_svg",
        "__bad_prefix",
    ] {
        assert_eq!(
            tab.eval_zerojs(&format!("typeof window.{name}")).expect(name),
            JsVal::Str("undefined".to_string()),
            "inert/comment decoy {name} must never fire"
        );
    }

    let decoy_only = "<!doctype html><html><head>\
        <!-- <body onload=\"window.__bad=1\"> -->\
        <script>var x = '<body onload=\"window.__bad=2\">';</script>\
        <template><body onload=\"window.__bad=3\"></template>\
        <noscript><body onload=\"window.__bad=4\"></noscript>\
        </head><body style=visibility:hidden><p>HIDDEN</p></body></html>";
    let (mut tab2, _) = load_and_tick(decoy_only);
    assert_eq!(
        tab2.eval_zerojs("typeof window.__bad").expect("bad undef"),
        JsVal::Str("undefined".to_string())
    );
    assert_eq!(count_text_runs(&tab2), 0);
}

#[test]
fn law_window_onload_override_and_null_suppress_static_body_onload() {
    let base = "<!doctype html><html><head>\
        <script>window.__body=0;function showBody(){window.__body=1;document.body.style.visibility='visible';}</script>\
        </head><body onload=showBody() style=visibility:hidden><p>VISIBLE_NOW</p></body></html>";
    let (mut default_tab, _) = load_and_tick(base);
    assert_eq!(default_tab.eval_zerojs("window.__body").expect("body"), JsVal::Num(1.0));
    assert!(count_text_runs(&default_tab) > 0);

    let override_html = "<!doctype html><html><head>\
        <script>window.__body=0;window.__ovr=0;function showBody(){window.__body=1;document.body.style.visibility='visible';}\
        window.onload=()=>{window.__ovr=1;};</script>\
        </head><body onload=showBody() style=visibility:hidden><p>VISIBLE_NOW</p></body></html>";
    let (mut ovr_tab, _) = load_and_tick(override_html);
    assert_eq!(ovr_tab.eval_zerojs("window.__ovr").expect("ovr"), JsVal::Num(1.0));
    assert_eq!(ovr_tab.eval_zerojs("window.__body").expect("body"), JsVal::Num(0.0));
    assert_ne!(
        count_text_runs(&ovr_tab),
        count_text_runs(&default_tab),
        "window.onload override must suppress static body onload"
    );

    let null_html = "<!doctype html><html><head>\
        <script>window.__body=0;function showBody(){window.__body=1;document.body.style.visibility='visible';}\
        window.onload=null;</script>\
        </head><body onload=showBody() style=visibility:hidden><p>VISIBLE_NOW</p></body></html>";
    let (mut null_tab, _) = load_and_tick(null_html);
    assert_eq!(null_tab.eval_zerojs("window.__body").expect("body"), JsVal::Num(0.0));
    assert_eq!(count_text_runs(&null_tab), 0);
    assert_ne!(
        count_text_runs(&null_tab),
        count_text_runs(&default_tab),
        "window.onload = null must suppress static body onload"
    );

    let listener_html = "<!doctype html><html><head>\
        <script>window.__body=0;window.__ev=0;function showBody(){window.__body=1;document.body.style.visibility='visible';}\
        window.addEventListener('load',()=>{window.__ev=1;});</script>\
        </head><body onload=showBody() style=visibility:hidden><p>VISIBLE_NOW</p></body></html>";
    let (mut ev_tab, _) = load_and_tick(listener_html);
    assert_eq!(ev_tab.eval_zerojs("window.__ev").expect("ev"), JsVal::Num(1.0));
    assert_eq!(ev_tab.eval_zerojs("window.__body").expect("body"), JsVal::Num(1.0));
    assert!(count_text_runs(&ev_tab) > 0);
}

#[test]
fn law_wx_security_invariants_preserved() {
    let mut tab = BrowserTab::new(800, 600);
    let clean = "<!doctype html><html><body><div id='d'>x</div></body></html>";
    let r0 = tab
        .load_page("https://example.test/wx", clean, "", JsPolicy::browser_default())
        .expect("load clean");
    assert_eq!(r0.sanitize.stripped_attrs, 0);

    tab.eval_zerojs(
        "document.body.innerHTML = \"<body onload='window.__xss_ih=1'><p>hi</p>\";\
         document.body.setAttribute('onload', 'window.__xss_sa=1');",
    )
    .expect("inject inert onload");
    let _ = tab.tick_event_loop(20, 800.0, 600.0, 50_000);
    assert_eq!(
        tab.eval_zerojs("typeof window.__xss_ih").expect("ih"),
        JsVal::Str("undefined".to_string())
    );
    assert_eq!(
        tab.eval_zerojs("typeof window.__xss_sa").expect("sa"),
        JsVal::Str("undefined".to_string())
    );
    assert_eq!(
        tab.eval_zerojs("document.body.hasAttribute('onload')").expect("hasAttr"),
        JsVal::Bool(false)
    );

    let (eval_tab, eval_report) = load_and_tick(
        "<!doctype html><html><body onload=\"eval('window.__pwn=1')\"><p>e</p></body></html>",
    );
    assert!(eval_report.sanitize.stripped_attrs >= 1);
    assert!(
        eval_tab
            .blocked_traps()
            .iter()
            .any(|t| matches!(t, JsTrap::DynamicCodeForbidden)),
        "eval in static body onload must trap DynamicCodeForbidden"
    );

    let (fn_tab, _) = load_and_tick(
        "<!doctype html><html><body onload=\"new Function('return 1')()\"><p>f</p></body></html>",
    );
    assert!(
        fn_tab
            .blocked_traps()
            .iter()
            .any(|t| matches!(t, JsTrap::DynamicCodeForbidden)),
        "new Function in static body onload must trap DynamicCodeForbidden"
    );

    let mut reload_tab = BrowserTab::new(800, 600);
    reload_tab
        .load_page(
            "https://example.test/p1",
            "<!doctype html><html><body onload=\"window.__leaked=1\"><p>1</p></body></html>",
            "",
            JsPolicy::browser_default(),
        )
        .expect("load p1");
    reload_tab
        .load_page(
            "https://example.test/p2",
            "<!doctype html><html><body><p>2</p></body></html>",
            "",
            JsPolicy::browser_default(),
        )
        .expect("load p2");
    let _ = reload_tab.tick_event_loop(20, 800.0, 600.0, 50_000);
    assert_eq!(
        reload_tab
            .eval_zerojs("typeof window.__leaked")
            .expect("leaked"),
        JsVal::Str("undefined".to_string())
    );

    let big_code = format!("window.__big=1;{}", "/*x*/".repeat(820));
    assert!(big_code.len() > 4096);
    let big_html = format!(
        "<!doctype html><html><body onload=\"{big_code}\"><p>big</p></body></html>"
    );
    let (mut big_tab, _) = load_and_tick(&big_html);
    assert_eq!(
        big_tab.eval_zerojs("typeof window.__big").expect("big"),
        JsVal::Str("undefined".to_string())
    );
}

#[test]
fn law_splitmix64_randomized_handler_and_marker_counterfactual() {
    let mut state = 0x517C_C1B7_2722_0A95u64;
    for _ in 0..8 {
        let tok = splitmix64(&mut state);
        let handler = format!("reveal_{tok:016x}");
        let marker = format!("M_{:016x}", splitmix64(&mut state));

        let with_onload = format!(
            "<!doctype html><html><head>\
             <script>function {handler}(){{document.body.style.visibility='visible';Promise.resolve().then(()=>{{window.__mt_{tok:016x}=1;}});}}</script>\
             </head><body onload={handler}() style=visibility:hidden><p>{marker}</p></body></html>"
        );
        let without_onload = format!(
            "<!doctype html><html><head>\
             <script>function {handler}(){{document.body.style.visibility='visible';}}</script>\
             </head><body style=visibility:hidden><p>{marker}</p></body></html>"
        );

        let mut tab_on = BrowserTab::new(800, 600);
        tab_on.set_cooperative_event_loop(true);
        tab_on
            .load_page(
                "https://example.test/rand",
                &with_onload,
                "",
                JsPolicy::browser_default(),
            )
            .expect("load_page with_onload");
        assert_eq!(
            count_text_runs(&tab_on),
            0,
            "cooperative mode must wait until window load tick before running body onload"
        );
        let _ = tab_on.tick_event_loop(16, 800.0, 600.0, 50_000);

        let (tab_off, _) = load_and_tick(&without_onload);
        assert_ne!(count_text_runs(&tab_on), count_text_runs(&tab_off));
        assert_ne!(tab_on.layout().paint_cmds.len(), tab_off.layout().paint_cmds.len());
        assert!(has_text_marker(&tab_on, &marker));
        assert!(!has_text_marker(&tab_off, &marker));
        assert_eq!(
            tab_on
                .eval_zerojs(&format!("window.__mt_{tok:016x}"))
                .expect("microtask drained"),
            JsVal::Num(1.0)
        );
    }
}
