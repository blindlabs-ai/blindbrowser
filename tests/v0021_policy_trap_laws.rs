//! Counterfactual laws for BlindBrowser v0.0.2.1 Lane 1:
//! `JsPolicy::browser_default()` bounds vs `JsPolicy::default()`, zero-heap startup,
//! non-swallowing `load_page_faults()` / `hydration_faults()`, `PendingFetchReq` POST
//! round-trip with headers/body, `adopted_style_gen` cache key, and `EventLoopTick` layout.

use blindbrowser::agent_dom::{EventLoopTick, ScriptFault};
use blindbrowser::{
    BrowserTab, FetchHook, JsPolicy, JsTrap, JsVal, NetCapability, RegVm,
};

#[test]
fn law_browser_default_vs_test_default_and_zero_heap_startup() {
    let bare = RegVm::new(JsPolicy::browser_default());
    assert_eq!(bare.heap_len(), 0, "RegVm::new(browser_default()) must allocate zero heap objects");

    let prod = JsPolicy::browser_default();
    let test_def = JsPolicy::default();
    assert!(prod.max_fuel >= 20_000_000);
    assert!(prod.max_heap_objects >= 262_144);
    assert!(prod.max_call_depth >= 256);
    assert!(prod.max_script_bytes >= 16 * 1024 * 1024);
    assert_eq!(prod.net, NetCapability::default());

    let alloc_5k = r#"
        const keep = [];
        for (let i = 0; i < 5000; i++) {
            keep.push({ idx: i });
        }
        keep.length
    "#;

    let mut prod_vm = RegVm::new(prod);
    let prod_res = prod_vm.eval_ts(alloc_5k).map(|w| prod_vm.word_to_jsval(w));
    assert_eq!(prod_res, Ok(JsVal::Num(5000.0)));

    let mut small_vm = RegVm::new(test_def);
    let small_res = small_vm.eval_ts(alloc_5k);
    assert_eq!(small_res, Err(JsTrap::HeapLimitExceeded));
    assert_ne!(prod_res.is_ok(), small_res.is_ok());

    // Security invariants remain identical under browser_default()
    assert!(matches!(
        prod_vm.eval_ts("Object.prototype.polluted = 1;"),
        Err(JsTrap::PrototypePollutionBlocked)
    ));
    assert!(matches!(
        prod_vm.eval_ts("eval('1 + 1')"),
        Err(JsTrap::DynamicCodeForbidden)
    ));
    assert!(matches!(
        prod_vm.eval_ts("Function('return 1')()"),
        Err(JsTrap::DynamicCodeForbidden)
    ));
}

#[test]
fn law_load_page_and_external_script_never_swallow_traps() {
    let valid_html = r#"<!doctype html><html><body><div id="ok">hi</div><script>window.__x = 42;</script></body></html>"#;
    let throwing_html = r#"<!doctype html><html><body>
        <div id="bad">init</div>
        <script>window.__a = 1;</script>
        <script>throw new Error("hydration_boom");</script>
        <script src="/missing.js"></script>
    </body></html>"#;

    let mut clean_tab = BrowserTab::new(800, 600);
    let clean_rep = clean_tab
        .load_page("https://app.example.test/", valid_html, "", JsPolicy::browser_default())
        .expect("load valid page");
    assert_eq!(clean_rep.scripts_executed, 1);
    assert!(clean_tab.load_page_faults().is_empty());
    assert!(clean_tab.hydration_faults().is_empty());

    let mut fault_tab = BrowserTab::new(800, 600);
    fault_tab.set_script_loader(FetchHook::new(|u| Err(format!("404:{u}"))));
    let fault_rep = fault_tab
        .load_page("https://app.example.test/", throwing_html, "", JsPolicy::browser_default())
        .expect("load throwing page");

    assert_eq!(fault_rep.scripts_executed, 1);
    let faults: &[ScriptFault] = fault_tab.load_page_faults();
    assert_eq!(faults.len(), 2, "expected throw + missing.js faults, got {faults:?}");
    assert_eq!(fault_tab.hydration_faults().len(), faults.len());
    assert_ne!(faults.len(), clean_tab.load_page_faults().len());
    assert_eq!(faults[0].script_index, 1);
    assert_eq!(faults[0].src, "<inline>");
    assert!(faults[0].error.contains("hydration_boom") || !faults[0].error.is_empty());
    assert_eq!(faults[1].script_index, 2);
    assert_eq!(faults[1].src, "https://app.example.test/missing.js");
    assert!(faults[1].error.contains("script_fetch_failed"));
    assert!(!fault_rep.blocked_traps.is_empty());

    // execute_external_script trap and max_script_bytes enforcement must also record faults
    let ext_err = fault_tab.execute_external_script("/bad_ext.js", "throw new Error('ext_boom');");
    assert!(ext_err.is_err());
    assert_eq!(fault_tab.load_page_faults().len(), 3);
    assert_eq!(fault_tab.hydration_faults().len(), 3);

    // Reloading a clean page resets both fault logs
    let reset_rep = fault_tab
        .load_page("https://app.example.test/clean", valid_html, "", JsPolicy::browser_default())
        .expect("reload clean");
    assert_eq!(reset_rep.scripts_executed, 1);
    assert!(fault_tab.load_page_faults().is_empty());
    assert!(fault_tab.hydration_faults().is_empty());

    // max_script_bytes cap traps and records a fault instead of executing oversized script
    let mut tight = JsPolicy::browser_default();
    tight.max_script_bytes = 32;
    let big_html = r#"<script>const long_var_name_exceeding_32_bytes = 12345;</script>"#;
    let _ = fault_tab
        .load_page("https://app.example.test/big", big_html, "", tight)
        .expect("load big");
    assert_eq!(fault_tab.load_page_faults().len(), 1);
    assert!(fault_tab.load_page_faults()[0].error.contains("script_bytes_exceeded"));
}

#[test]
fn law_pending_fetch_post_headers_body_and_resolve_fetch_roundtrip() {
    assert_eq!(std::mem::size_of::<EventLoopTick>(), 128);
    assert_eq!(std::mem::align_of::<EventLoopTick>(), 64);

    let html = r#"<!doctype html><html><body>
        <div id="res">pending</div>
        <script>
            fetch("https://api.example.test/items", {
                method: "POST",
                headers: { "Content-Type": "application/json", "X-Trace": "v0021" },
                body: JSON.stringify({ kind: "post_check", count: 7 })
            })
            .then((r) => {
                window.__respStatus = r.status;
                window.__respHdr = r.headers.get("x-reply");
                return r.json();
            })
            .then((d) => {
                document.getElementById("res").textContent = d.accepted + ":" + d.id;
            });

            fetch("https://api.example.test/ping");
        </script>
    </body></html>"#;

    let mut tab = BrowserTab::new(1024, 768);
    tab.set_async_fetch_enabled(true);
    tab.set_cooperative_event_loop(true);
    tab.load_page("https://api.example.test/", html, "", JsPolicy::browser_default())
        .expect("load fetch page");

    let pending = tab.take_pending_fetches();
    assert_eq!(pending.len(), 2);

    let post_req = &pending[0];
    let get_req = &pending[1];
    assert_eq!(post_req.method, "POST");
    assert_eq!(get_req.method, "GET");
    assert_ne!(post_req.method, get_req.method);
    assert_ne!(post_req.body, get_req.body);
    assert!(post_req.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("content-type") && v == "application/json"));
    assert!(post_req.headers.iter().any(|(k, v)| k.eq_ignore_ascii_case("x-trace") && v == "v0021"));
    let body_str = String::from_utf8(post_req.body.clone()).expect("utf8 body");
    assert!(body_str.contains("\"kind\":\"post_check\""));
    assert!(body_str.contains("\"count\":7"));

    tab.resolve_fetch(
        post_req.id,
        201,
        vec![
            ("Content-Type".to_string(), "application/json".to_string()),
            ("X-Reply".to_string(), "pong-v0021".to_string()),
        ],
        br#"{"accepted":true,"id":99}"#.to_vec(),
    );
    tab.resolve_fetch(get_req.id, 200, vec![], b"ok".to_vec());

    let _ = tab.tick_event_loop(10, 1024.0, 768.0, 8_000);
    assert_eq!(tab.eval_zerojs("window.__respStatus").expect("status"), JsVal::Num(201.0));
    assert_eq!(
        tab.eval_zerojs("window.__respHdr").expect("hdr"),
        JsVal::Str("pong-v0021".to_string())
    );
    assert_eq!(
        tab.eval_zerojs("document.getElementById('res').textContent").expect("res"),
        JsVal::Str("true:99".to_string())
    );
}

#[test]
fn law_adopted_style_gen_invalidates_layout_gen() {
    let mut tab = BrowserTab::new(800, 600);
    tab.load_page(
        "https://css.example.test/",
        r#"<!doctype html><html><body><div id="box">styled</div></body></html>"#,
        "#box { color: #112233; }",
        JsPolicy::browser_default(),
    )
    .expect("load css page");

    let gen_before = tab.document().adopted_style_gen;
    let layout_before = tab.layout_dirty_gen();
    tab.document_mut()
        .set_doc_adopted_stylesheets(vec!["#box { color: #ff0000; }".to_string()]);
    assert_ne!(tab.document().adopted_style_gen, gen_before);
    let _ = tab.tick_event_loop(0, 800.0, 600.0, 8_000);
    assert_ne!(tab.layout_dirty_gen(), layout_before);
}
