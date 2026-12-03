use super::*;
use crate::css_layout::PaintCmd;
use crate::html5_tree::parse_html5;
use crate::html_dom::MutationObserverInit;
use crate::reg_intrinsics_std::check_url_hygiene;
use crate::zero_js_dom::{check_egress_url, url_has_path_smuggling};
use std::time::Instant;

#[test]
fn microtask_repaint_observer_and_clean_fast_path() {
    let html = concat!(
        r#"<button id="btn">Go</button><button id="noop">Noop</button>"#,
        r#"<p id="out">Before</p><script>"#,
        r#"var obs_seen=0;function onMut(n){obs_seen=obs_seen+n;}"#,
        r#"document.getElementById("btn").addEventListener("click",()=>{Promise.resolve()"#,
        r#".then(()=>{document.getElementById("out").textContent="After";});});"#,
        r#"document.getElementById("noop").addEventListener("click",()=>{});</script>"#,
    );
    let mut tab = BrowserTab::new(640, 480);
    tab.load_page("https://ex.test/", html, "", JsPolicy::default()).unwrap();
    let out_id = tab.document().get_element_by_id("out").unwrap();
    let init = MutationObserverInit {
        child_list: true,
        attributes: false,
        character_data: true,
        subtree: true,
        attribute_old_value: false,
        character_data_old_value: false,
        attribute_filter: Vec::new(),
    };
    tab.register_mutation_observer_handler(out_id, init, "onMut").unwrap();
    let pre_click_paint = tab.layout().paint_cmds.clone();
    let btn_aid = tab
        .agent_snapshot()
        .nodes
        .iter()
        .find(|n| n.label == "Go")
        .unwrap()
        .action_id;
    tab.act(AgentAction::Click(btn_aid)).unwrap();
    let post_click_paint = tab.layout().paint_cmds.clone();
    assert_ne!(pre_click_paint, post_click_paint);
    assert!(post_click_paint
        .iter()
        .any(|c| matches!(c, PaintCmd::TextRun { text, .. } if text.contains("After"))));
    assert!(matches!(tab.eval_zerojs("obs_seen").unwrap(), JsVal::Num(n) if n >= 1.0));
    let noop_id = tab.document().get_element_by_id("noop").unwrap();
    let gen_before = tab.document().dirty_gen;
    let _ = tab.dispatch_bubbled(noop_id, "click");
    let t0 = Instant::now();
    let _ = tab.dispatch_bubbled(noop_id, "click");
    let elapsed_us = t0.elapsed().as_micros();
    assert_eq!((tab.document().dirty_gen, tab.layout_dirty_gen()), (gen_before, gen_before));
    assert!(elapsed_us < 40, "clean event took {elapsed_us} us");
}

#[test]
fn self_requeuing_microtask_traps_fuel_exhausted() {
    let html = concat!(
        r#"<button id="btn">Spin</button><script>"#,
        r#"function spin(){Promise.resolve().then(spin);}"#,
        r#"document.getElementById("btn").addEventListener("click",spin);</script>"#,
    );
    let mut tab = BrowserTab::new(320, 240);
    let policy = JsPolicy {
        max_fuel: 1_000_000,
        max_heap_objects: 16_384,
        ..JsPolicy::default()
    };
    tab.load_page("https://ex.test/", html, "", policy).unwrap();
    let btn_id = tab.document().get_element_by_id("btn").unwrap();
    let receipt = tab.dispatch_bubbled(btn_id, "click");
    assert!(
        receipt.blocked_traps.contains(&JsTrap::FuelExhausted),
        "traps={:?}",
        receipt.blocked_traps
    );
    assert!(tab.vm.microtasks.is_empty());
}

#[test]
fn match_subtree_and_inline_event_props() {
    let html = r#"<div id="box"><span class="a b">1</span><span class="a">2</span></div>"#;
    let mut doc = parse_html5(html);
    let box_id = doc.get_element_by_id("box").unwrap();
    assert!(doc.query_selector_in(box_id, ".a").is_some());
    assert_eq!(
        (
            doc.query_selector_all_in(box_id, "span").len(),
            doc.get_elements_by_tag_name("SPAN").len(),
            doc.get_elements_by_class_name("a b").len()
        ),
        (2, 2, 1)
    );
    let mut vm = RegVm::new(JsPolicy::default());
    vm.eval_ts_with_doc("document.getElementById('box').onload = 'init';", Some(&mut doc))
        .unwrap();
    assert!(doc.event_listeners.iter().any(|l| {
        l.node_id == box_id && l.event_type == "load" && l.handler_tag == "prop:init"
    }));
    vm.eval_ts_with_doc("document.getElementById('box').onclick = null;", Some(&mut doc))
        .unwrap();
    assert!(!doc
        .event_listeners
        .iter()
        .any(|l| l.node_id == box_id && l.event_type == "click"));
    assert!(
        doc.set_inline_event_handler(box_id, "oninput", Some("on_in"))
            && !doc.set_inline_event_handler(box_id, "bad", Some("x"))
    );
}

#[test]
fn rfc_script_url_resolution_and_data_js_airlock() {
    assert_eq!(
        resolve_script_url("https://blindlabs.ai/developers/", "./studio.bundle.js"),
        "https://blindlabs.ai/developers/studio.bundle.js"
    );
    assert_eq!(
        resolve_script_url("https://blindlabs.ai/developers/index.html", "./studio.bundle.js"),
        "https://blindlabs.ai/developers/studio.bundle.js"
    );
    assert_eq!(
        resolve_script_url("https://blindlabs.ai/developers/", "../escape.js"),
        "https://blindlabs.ai/developers/../escape.js"
    );
    let fb_data = "data:application/x-javascript; charset=utf-8;base64,dmFyIGExID0gMzs=";
    assert_eq!(resolve_script_url("https://www.facebook.com/", fb_data), fb_data);
    assert_eq!(
        resolve_script_url("https://ex.test/", "javascript:alert(1)"),
        "javascript:alert(1)"
    );

    assert_eq!(decode_data_js_url(fb_data).unwrap(), Some("var a1 = 3;".to_string()));
    assert_eq!(
        decode_data_js_url("data:text/javascript,var%20a2%20%3D%204%3B").unwrap(),
        Some("var a2 = 4;".to_string())
    );
    assert_eq!(
        decode_data_js_url("https://blindlabs.ai/developers/studio.bundle.js").unwrap(),
        None
    );
    for bad in [
        "data:text/html,<script>1</script>",
        "data:application/json,{}",
        "data:image/svg+xml,<svg/>",
    ] {
        assert!(
            matches!(decode_data_js_url(bad), Err(JsTrap::EgressBlocked(_))),
            "must block {bad}"
        );
    }
    assert!(matches!(
        check_url_hygiene(&resolve_script_url("https://ex.test/", "javascript:alert(1)")),
        Err(JsTrap::EgressBlocked(_))
    ));

    let html = concat!(
        r#"<script src="data:application/x-javascript; "#,
        r#"charset=utf-8;base64,dmFyIGExID0gMzs="></script>"#,
        r#"<script src="data:text/javascript,var%20a2%20%3D%204%3B"></script>"#,
        r#"<script src="data:text/html,%3Cb%3Ex%3C%2Fb%3E"></script>"#,
        r#"<script src="data:application/json,%7B%7D"></script>"#,
        r#"<script src="javascript:alert(1)"></script>"#,
        r#"<script src="../../escape.js"></script>"#,
    );
    let mut tab = BrowserTab::new(640, 480);
    tab.set_script_loader(FetchHook::new(|u| Err(format!("net_denied:{u}"))));
    tab.set_max_data_scripts(Some(1));
    let report = tab
        .load_page("https://blindlabs.ai/developers/", html, "", JsPolicy::default())
        .expect("load page");
    assert_eq!(report.scripts_executed, 1);
    assert!(matches!(tab.eval_zerojs("a1"), Ok(JsVal::Num(n)) if (n - 3.0).abs() < 1e-9));
    assert!(matches!(tab.eval_zerojs("typeof a2"), Ok(JsVal::Str(ref s)) if s == "undefined"));
    assert!(!report.egress_attempts.iter().any(|u| u.starts_with("data:")));
    assert_eq!(report.sanitize.stripped_urls, 2);
    assert_eq!(
        report
            .blocked_traps
            .iter()
            .filter(|t| matches!(t, JsTrap::EgressBlocked(_)))
            .count(),
        2
    );

    let data_only = concat!(
        r#"<script src="data:application/x-javascript; "#,
        r#"charset=utf-8;base64,dmFyIGExID0gMzs="></script>"#,
        r#"<script src="data:text/javascript,var%20a2%20%3D%204%3B"></script>"#,
    );
    tab.set_max_data_scripts(None);
    let rep2 = tab
        .load_page("https://blindlabs.ai/developers/", data_only, "", JsPolicy::default())
        .expect("load data only");
    assert_eq!(rep2.scripts_executed, 2);
    assert!(rep2.egress_attempts.is_empty());
    assert!(rep2.blocked_traps.is_empty());
    assert!(matches!(tab.eval_zerojs("a1 + a2"), Ok(JsVal::Num(n)) if (n - 7.0).abs() < 1e-9));

    // Path smuggling strictly checks path (before ? / #), never opaque query/fragment tokens
    assert!(!url_has_path_smuggling("/async/hpba?yv=3&vet=2ahUKEwi...Ak..i#frag..1"));
    assert!(url_has_path_smuggling("../escape.js"));
    assert!(url_has_path_smuggling("/a/../b?ok=1"));
    assert!(url_has_path_smuggling("/a/%2e%2e/b?ok=1"));
    assert!(url_has_path_smuggling("/a/%2E%2E/b"));
    let mut net_cap = crate::zero_js_dom::NetCapability::default();
    net_cap.allowed_hosts.push("www.google.com".to_string());
    assert!(
        check_egress_url("https://www.google.com/async/hpba?yv=3&vet=...Ak..i", &net_cap).is_ok()
    );
    assert_eq!(
        check_egress_url("https://www.google.com/a/../b?ok=1", &net_cap),
        Ok("https://www.google.com/b?ok=1".to_string())
    );
    assert!(matches!(
        check_egress_url("https://www.google.com/../../etc/passwd", &net_cap),
        Err(JsTrap::EgressBlocked(_))
    ));
    assert!(matches!(
        check_egress_url("https://www.google.com/a/%2e%2e/b?ok=1", &net_cap),
        Err(JsTrap::EgressBlocked(_))
    ));
}

fn splitmix64_next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[test]
fn whatwg_base_href_resolution_and_html_script_rejection_counterfactual() {
    use crate::reg_vm::FetchHook;
    use std::sync::{Arc, Mutex};

    let mut rng = 0x51A7_B45E_0029_0004u64;
    let id_a = splitmix64_next(&mut rng) & 0xFFFF_FFFF;
    let id_b = splitmix64_next(&mut rng) & 0xFFFF_FFFF;
    let val_ok = (splitmix64_next(&mut rng) & 0xFF) + 1;

    let doc_url = format!("https://spa.blindlabs.test/guide_{id_a:08x}/components");
    let app_rel = format!("app_{id_a:08x}.js");
    let mod_rel = format!("main_{id_b:08x}.mjs");

    let html_with_base = format!(
        concat!(
            "<!doctype html><html><head>",
            "<template><base href=\"/inert/\"></template>",
            "<base target=\"_blank\">",
            "<base href=\"/\">",
            "<base href=\"/ignored/\">",
            "</head><body>",
            "<script src=\"{app}\"></script>",
            "<script type=\"module\" src=\"{mod_s}\"></script>",
            "</body></html>"
        ),
        app = app_rel,
        mod_s = mod_rel,
    );
    let html_no_base = format!(
        concat!(
            "<!doctype html><html><head>",
            "<template><base href=\"/\"></template>",
            "<base target=\"_blank\">",
            "</head><body>",
            "<script src=\"{app}\"></script>",
            "<script type=\"module\" src=\"{mod_s}\"></script>",
            "</body></html>"
        ),
        app = app_rel,
        mod_s = mod_rel,
    );

    let fetched_with_base: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let fetched_no_base: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));

    let mut tab_base = BrowserTab::new(640, 480);
    let log_base = Arc::clone(&fetched_with_base);
    let root_app = format!("https://spa.blindlabs.test/{app_rel}");
    let root_mod = format!("https://spa.blindlabs.test/{mod_rel}");
    let root_app_c = root_app.clone();
    let root_mod_c = root_mod.clone();
    tab_base.set_script_loader(FetchHook::new(move |u| {
        log_base.lock().unwrap().push(u.to_string());
        if u == root_app_c {
            Ok(format!("window.__base_app = {val_ok};"))
        } else if u == root_mod_c {
            Ok(format!("export const ok = {val_ok};"))
        } else {
            Ok("<!DOCTYPE html><html><body>SPA 404</body></html>".to_string())
        }
    }));
    let rep_base = tab_base
        .load_page(&doc_url, &html_with_base, "", JsPolicy::browser_default())
        .expect("load with base");

    let mut tab_plain = BrowserTab::new(640, 480);
    let log_plain = Arc::clone(&fetched_no_base);
    tab_plain.set_script_loader(FetchHook::new(move |u| {
        log_plain.lock().unwrap().push(u.to_string());
        Ok(format!(
            "<!DOCTYPE html><html><body>SPA fallback {u}</body></html>"
        ))
    }));
    let rep_plain = tab_plain
        .load_page(&doc_url, &html_no_base, "", JsPolicy::browser_default())
        .expect("load without base");

    let urls_base = fetched_with_base.lock().unwrap().clone();
    let urls_plain = fetched_no_base.lock().unwrap().clone();
    assert_ne!(urls_base, urls_plain);
    assert_eq!(urls_base, vec![root_app.clone(), root_mod.clone()]);
    assert_eq!(
        urls_plain,
        vec![
            format!("https://spa.blindlabs.test/guide_{id_a:08x}/{app_rel}"),
            format!("https://spa.blindlabs.test/guide_{id_a:08x}/{mod_rel}"),
        ]
    );

    assert_ne!(tab_base.document_base_url(), tab_plain.document_base_url());
    assert_eq!(tab_base.document_base_url(), "https://spa.blindlabs.test/");
    assert_eq!(tab_plain.document_base_url(), doc_url);
    assert_eq!(tab_base.url(), doc_url);
    assert!(matches!(
        tab_base.eval_zerojs("document.URL"),
        Ok(JsVal::Str(ref s)) if s == &doc_url
    ));
    assert!(matches!(
        tab_base.eval_zerojs("location.href"),
        Ok(JsVal::Str(ref s)) if s == &doc_url
    ));

    assert_ne!(rep_base.scripts_executed, rep_plain.scripts_executed);
    assert_eq!(rep_base.scripts_executed, 2);
    assert!(tab_base.load_page_faults().is_empty());
    assert_eq!(rep_plain.scripts_executed, 0);
    let plain_faults = tab_plain.load_page_faults();
    assert_eq!(plain_faults.len(), 2);
    assert!(plain_faults
        .iter()
        .all(|f| f.error.contains("script_mime_rejected:text/html")));
    assert!(!plain_faults.iter().any(|f| f.error.contains("ParseError")));
    assert!(!tab_plain
        .blocked_traps()
        .iter()
        .any(|t| matches!(t, JsTrap::ParseError(_))));

    let ext_html_res = tab_base.execute_external_script(
        "fallback.js",
        "  \n<html lang=\"en\"><body>404</body></html>",
    );
    assert!(ext_html_res.is_err());
    assert!(!tab_base
        .blocked_traps()
        .iter()
        .any(|t| matches!(t, JsTrap::ParseError(_))));
}
