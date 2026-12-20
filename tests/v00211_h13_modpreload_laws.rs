//! SplitMix64 counterfactual laws for WHATWG HTML Sec 4.6.6.11 `<link rel="modulepreload">`
//! destination filtering (`.css` / non-script `as`) and non-fatal speculative preload handling.

use blindbrowser::agent_dom::BrowserTab;
use blindbrowser::js_policy::{JsPolicy, JsTrap, JsVal};
use blindbrowser::reg_vm::FetchHook;
use std::sync::{Arc, Mutex};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[test]
fn law1_css_and_non_script_as_modulepreload_skipped_while_js_preloads() {
    let mut rng = 0xD00D_F00D_1337_BEEFu64;
    let mut prev_val: Option<JsVal> = None;

    for i in 0..8u64 {
        let h1 = splitmix64(&mut rng) & 0xFFFF_FFFF;
        let h2 = splitmix64(&mut rng) & 0xFFFF_FFFF;
        let expected = ((splitmix64(&mut rng) % 50_000) + 1) as f64;
        let fetched: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let fetched_cb = Arc::clone(&fetched);
        let app_url = format!("https://preload.test/app_{h1}.js");
        let worker_url = format!("https://preload.test/worker_{h2}.js");
        let app_src = format!("window.__val = {expected};");
        let worker_src = "export const ok = 1;".to_string();
        let app_url_cb = app_url.clone();
        let worker_url_cb = worker_url.clone();

        let mut tab = BrowserTab::new(1024, 720);
        tab.set_fetch_hook(FetchHook(Arc::new(move |url: &str| {
            if let Ok(mut g) = fetched_cb.lock() {
                g.push(url.to_string());
            }
            if url == app_url_cb {
                Ok(app_src.clone())
            } else if url == worker_url_cb {
                Ok(worker_src.clone())
            } else {
                Err(format!("unexpected_non_script_preload:{url}"))
            }
        })));

        let html = format!(
            r#"<!doctype html><html><head>
                <link rel="modulepreload" href="/assets/0.{h1:08x}.css">
                <link rel="modulepreload" href="/assets/1.{h2:08x}.CSS?v={i}#frag">
                <link rel="modulepreload" as="style" href="/styles/theme_{h1:08x}">
                <link rel="modulepreload" as="font" href="/fonts/a_{h2:08x}.woff2">
                <link rel="modulepreload" as="image" href="/img/logo_{h1:08x}.png">
                <link rel="modulepreload" as="document" href="/doc_{h2:08x}">
                <link rel="modulepreload" as="fetch" href="/data_{h1:08x}">
                <link rel="modulepreload" href="/app_{h1}.js">
                <link rel="modulepreload" as="script" href="/worker_{h2}.js">
                <script type="module" src="/app_{h1}.js"></script>
            </head><body>ok</body></html>"#
        );

        let rep = tab
            .load_page("https://preload.test/", &html, "", JsPolicy::default())
            .expect("load_page");
        assert!(
            tab.load_page_faults().is_empty(),
            "CSS and non-script modulepreload hints must emit 0 faults, got: {:?}",
            tab.load_page_faults()
        );
        assert!(rep.blocked_traps.is_empty(), "unexpected traps: {:?}", rep.blocked_traps);

        let got = tab.eval_zerojs("window.__val").expect("window.__val");
        assert_eq!(got, JsVal::Num(expected));
        assert_ne!(prev_val.as_ref(), Some(&got));
        prev_val = Some(got);

        let log = fetched.lock().expect("fetched");
        assert_eq!(
            log.iter().filter(|u| *u == &app_url).count(),
            1,
            "app modulepreload must be fetched once and reused: {log:?}"
        );
        assert!(
            log.iter().any(|u| u == &worker_url),
            "as=script modulepreload must still prefetch: {log:?}"
        );
        assert!(
            !log.iter().any(|u| {
                u.contains(".css")
                    || u.contains(".CSS")
                    || u.contains("/styles/")
                    || u.contains("/fonts/")
                    || u.contains("/img/")
                    || u.contains("/doc_")
                    || u.contains("/data_")
            }),
            "non-script/CSS modulepreload URL must not be fetched: {log:?}"
        );
    }
}

#[test]
fn law2_speculative_js_preload_failure_non_fatal_vs_module_script_fatal_counterfactual() {
    let mut rng = 0xCAFE_BABE_1234_5678u64;
    let policy = JsPolicy::default();
    let max_bytes = policy.max_script_bytes;

    for _ in 0..4 {
        let t = splitmix64(&mut rng) & 0xFFFF_FFFF;
        let hint_404 = format!("https://spec.test/hint_404_{t}.js");
        let hint_html = format!("https://spec.test/hint_html_{t}.js");
        let hint_big = format!("https://spec.test/hint_big_{t}.js");
        let bad_404 = format!("https://spec.test/bad_404_{t}.js");
        let bad_html = format!("https://spec.test/bad_html_{t}.js");

        let mk_hook = |h404: String, hhtml: String, hbig: String, b404: String, bhtml: String| {
            FetchHook(Arc::new(move |url: &str| {
                if url == h404 || url == b404 {
                    Err("http_404".to_string())
                } else if url == hhtml || url == bhtml {
                    Ok("<!doctype html><html><body>not js</body></html>".to_string())
                } else if url == hbig {
                    Ok("a".repeat(max_bytes.saturating_add(16)))
                } else {
                    Err(format!("unexpected:{url}"))
                }
            }))
        };

        let mut tab_hint = BrowserTab::new(1024, 720);
        tab_hint.set_fetch_hook(mk_hook(
            hint_404.clone(),
            hint_html.clone(),
            hint_big.clone(),
            bad_404.clone(),
            bad_html.clone(),
        ));
        let html_hint = format!(
            r#"<!doctype html><html><head>
                <link rel="modulepreload" href="/hint_404_{t}.js">
                <link rel="modulepreload" href="/hint_html_{t}.js">
                <link rel="modulepreload" href="/hint_big_{t}.js">
            </head><body>ok</body></html>"#
        );
        let rep_hint = tab_hint
            .load_page("https://spec.test/", &html_hint, "", policy.clone())
            .expect("load hint page");
        assert!(
            tab_hint.load_page_faults().is_empty(),
            "speculative preload failures must be non-fatal: {:?}",
            tab_hint.load_page_faults()
        );
        assert!(
            rep_hint.blocked_traps.is_empty(),
            "speculative preload fetch/MIME/size mismatch must not trap: {:?}",
            rep_hint.blocked_traps
        );
        assert!(
            tab_hint.pending_module_urls().is_empty(),
            "dropped speculative preloads must not linger in pending: {:?}",
            tab_hint.pending_module_urls()
        );

        let mut tab_real = BrowserTab::new(1024, 720);
        tab_real.set_fetch_hook(mk_hook(
            hint_404,
            hint_html,
            hint_big,
            bad_404,
            bad_html,
        ));
        let html_real = format!(
            r#"<!doctype html><html><head>
                <script type="module" src="/bad_404_{t}.js"></script>
                <script type="module" src="/bad_html_{t}.js"></script>
            </head><body>bad</body></html>"#
        );
        let _ = tab_real
            .load_page("https://spec.test/", &html_real, "", policy.clone())
            .expect("load real failing module page");
        let real_faults = tab_real.load_page_faults();
        assert!(
            real_faults.iter().any(|f| f.error.contains("module_fetch_failed:http_404")),
            "actual <script type=module> 404 must still record fault: {real_faults:?}"
        );
        assert!(
            real_faults.iter().any(|f| f.error.contains("script_mime_rejected:text/html")),
            "actual <script type=module> HTML fallback must still record fault: {real_faults:?}"
        );
        assert_ne!(tab_hint.load_page_faults().len(), real_faults.len());
    }
}

#[test]
fn law3_promoted_speculative_preload_still_faults_when_later_imported() {
    let mut rng = 0x51A7_E991_2233_4455u64;
    let t = splitmix64(&mut rng) & 0xFFFF_FFFF;
    let shared_url = format!("https://promo.test/shared_{t}.js");
    let shared_cb = shared_url.clone();
    let hits: Arc<Mutex<usize>> = Arc::new(Mutex::new(0));
    let hits_cb = Arc::clone(&hits);

    let mut tab = BrowserTab::new(1024, 720);
    tab.set_fetch_hook(FetchHook(Arc::new(move |url: &str| {
        if url == shared_cb {
            if let Ok(mut g) = hits_cb.lock() {
                *g = g.saturating_add(1);
            }
            Err("http_503".to_string())
        } else {
            Err(format!("unexpected:{url}"))
        }
    })));

    let html = format!(
        r#"<!doctype html><html><head>
            <link rel="modulepreload" href="/shared_{t}.js">
            <script type="module" src="/shared_{t}.js"></script>
        </head><body>ok</body></html>"#
    );
    let _ = tab
        .load_page("https://promo.test/", &html, "", JsPolicy::default())
        .expect("load promoted page");
    let faults = tab.load_page_faults();
    assert!(
        faults.iter().any(|f| f.src == shared_url && f.error.contains("module_fetch_failed:http_503")),
        "mandatory <script type=module> must fault even after speculative preload failed: {faults:?}"
    );
    assert!(*hits.lock().expect("hits") >= 1);
}

#[test]
fn law4_speculative_preload_root_escape_still_blocked_and_trapped() {
    let mut rng = 0x1234_ABCD_5678_EF01u64;
    let t = splitmix64(&mut rng) & 0xFFFF_FFFF;
    let fetched: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
    let fetched_cb = Arc::clone(&fetched);

    let mut tab = BrowserTab::new(1024, 720);
    tab.set_fetch_hook(FetchHook(Arc::new(move |url: &str| {
        if let Ok(mut g) = fetched_cb.lock() {
            g.push(url.to_string());
        }
        Ok(format!("window.__ok = {t};"))
    })));

    let mut policy = JsPolicy::default();
    policy.net.allowed_hosts.push("safe.test".to_string());
    let html = format!(
        r#"<!doctype html><html><head>
            <link rel="modulepreload" href="../../../etc/passwd">
            <link rel="modulepreload" href="https://evil.test/blocked_{t}.js">
            <link rel="modulepreload" href="/ok_{t}.js">
            <script type="module" src="/ok_{t}.js"></script>
        </head><body>ok</body></html>"#
    );
    let rep = tab
        .load_page("https://safe.test/a/b/index.html", &html, "", policy)
        .expect("load safe page");
    let log = fetched.lock().expect("fetched");
    assert!(!log.iter().any(|u| u.contains("passwd")), "root escape must never be fetched: {log:?}");
    assert!(!log.iter().any(|u| u.contains("evil.test")), "disallowed-host preload must never be fetched: {log:?}");
    assert!(
        rep.blocked_traps.iter().any(|tr| matches!(tr, JsTrap::EgressBlocked(_))),
        "disallowed-host preload must still trigger EgressBlocked trap: {:?}",
        rep.blocked_traps
    );
    assert!(
        rep.egress_attempts.iter().any(|u| u.contains("evil.test")),
        "disallowed-host preload must still be recorded in egress_attempts: {:?}",
        rep.egress_attempts
    );
    assert!(
        tab.load_page_faults().is_empty(),
        "speculative preload egress block must not record fatal load_page_fault: {:?}",
        tab.load_page_faults()
    );
    assert_eq!(tab.eval_zerojs("window.__ok").expect("ok"), JsVal::Num(t as f64));
}
