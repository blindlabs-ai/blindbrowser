//! Counterfactual SplitMix64 laws for BlindBrowser v0.0.2.11 SIN 3:
//! WHATWG HTML Sec 4.12.1.1 external `<script src>` non-bubbling, non-cancelable
//! DOM `Event("error")` / `Event("load")` dispatch without hiding faults or breaking W^X.

#![forbid(unsafe_code)]

use blindbrowser::{BrowserTab, FetchHook, JsPolicy, JsTrap, JsVal, NetCapability};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn policy_with_hosts(hosts: &[&str]) -> JsPolicy {
    let mut p = JsPolicy::browser_default();
    p.net = NetCapability {
        allowed_hosts: hosts.iter().map(|h| (*h).to_string()).collect(),
    };
    p
}

#[test]
fn law_external_script_error_vs_load_counterfactual_and_subsequent_script_execution() {
    for seed in [0x51A3_0001_u64, 0x51A3_0002_u64, 0xDEAD_BEEF_CAFE_0003_u64] {
        let r1 = splitmix64(seed);
        let r2 = splitmix64(r1);
        let tok = format!("{:08x}", r1 as u32);
        let ok_val = ((r2 & 0x7FFF) + 17) as f64;
        let after_val = (((r2 >> 16) & 0x7FFF) + 33) as f64;
        let missing_url = format!("https://cdn.example/missing_{tok}.js");

        let html = format!(
            concat!(
                "<!doctype html><html><body><div id=\"wrap\">",
                "<script>",
                "window.__err_fired = 0;",
                "window.__err_ael = 0;",
                "window.__load_fired = 0;",
                "window.__load_ael = 0;",
                "window.__wrap_err = 0;",
                "window.__wrap_load = 0;",
                "window.__ev_meta = '';",
                "const wrap = document.getElementById('wrap');",
                "wrap.addEventListener('error', function() {{ window.__wrap_err += 1; }}, false);",
                "wrap.addEventListener('load', function() {{ window.__wrap_load += 1; }}, false);",
                "const s = document.getElementById('target_script');",
                "s.onerror = function(ev) {{",
                "  window.__err_fired += 1;",
                "  window.__ev_meta += 'on:' + ev.type + ':' + (ev.bubbles === false) + ':' + (ev.cancelable === false) + ':' + (ev.target === s) + ':' + (ev.currentTarget === s) + ';';",
                "}};",
                "s.addEventListener('error', function(ev) {{",
                "  window.__err_ael += 1;",
                "  window.__ev_meta += 'ael:' + ev.type + ':' + (ev.bubbles === false) + ':' + (ev.cancelable === false) + ';';",
                "}});",
                "s.onload = function(ev) {{",
                "  window.__load_fired += 1;",
                "  window.__ev_meta += 'load:' + ev.type + ':' + (ev.bubbles === false) + ':' + (ev.cancelable === false) + ';';",
                "}};",
                "s.addEventListener('load', function(ev) {{",
                "  window.__load_ael += 1;",
                "  window.__ev_meta += 'lael:' + ev.type + ':' + (ev.bubbles === false) + ':' + (ev.cancelable === false) + ';';",
                "}});",
                "</script>",
                "<script id=\"target_script\" src=\"{missing_url}\"></script>",
                "<script>window.__after_ok = {after_val};</script>",
                "</div></body></html>"
            ),
            missing_url = missing_url,
            after_val = after_val as u64,
        );

        // Counterfactual A: external fetch fails -> error event fires, onload does not,
        // script_fetch_failed fault is recorded, and subsequent <script> executes cleanly.
        let mut fail_tab = BrowserTab::new(800, 600);
        fail_tab.set_script_loader(FetchHook::new(|u| Err(format!("404:{u}"))));
        let fail_rep = fail_tab
            .load_page(
                "https://cdn.example/app",
                &html,
                "",
                policy_with_hosts(&["cdn.example"]),
            )
            .expect("fail_tab load_page");

        assert_eq!(fail_rep.scripts_executed, 2);
        assert_eq!(fail_tab.eval_zerojs("window.__err_fired"), Ok(JsVal::Num(1.0)));
        assert_eq!(fail_tab.eval_zerojs("window.__err_ael"), Ok(JsVal::Num(1.0)));
        assert_eq!(fail_tab.eval_zerojs("window.__load_fired"), Ok(JsVal::Num(0.0)));
        assert_eq!(fail_tab.eval_zerojs("window.__load_ael"), Ok(JsVal::Num(0.0)));
        assert_eq!(fail_tab.eval_zerojs("window.__wrap_err"), Ok(JsVal::Num(0.0)));
        assert_eq!(fail_tab.eval_zerojs("window.__wrap_load"), Ok(JsVal::Num(0.0)));
        assert_eq!(fail_tab.eval_zerojs("window.__after_ok"), Ok(JsVal::Num(after_val)));
        assert_eq!(
            fail_tab.eval_zerojs("window.__ev_meta"),
            Ok(JsVal::Str(
                "on:error:true:true:true:true;ael:error:true:true;".to_string()
            ))
        );
        assert_eq!(fail_tab.load_page_faults().len(), 1);
        assert!(fail_tab.load_page_faults()[0]
            .error
            .contains("script_fetch_failed"));

        // Counterfactual B: same HTML, same URL, loader returns valid JS -> onload fires,
        // onerror does NOT fire, zero faults recorded.
        let mut ok_tab = BrowserTab::new(800, 600);
        let ok_js = format!("window.__ok = {ok_val};", ok_val = ok_val as u64);
        ok_tab.set_script_loader(FetchHook::new(move |_| Ok(ok_js.clone())));
        let ok_rep = ok_tab
            .load_page(
                "https://cdn.example/app",
                &html,
                "",
                policy_with_hosts(&["cdn.example"]),
            )
            .expect("ok_tab load_page");

        assert_eq!(ok_rep.scripts_executed, 3);
        assert_eq!(ok_tab.eval_zerojs("window.__ok"), Ok(JsVal::Num(ok_val)));
        assert_eq!(ok_tab.eval_zerojs("window.__err_fired"), Ok(JsVal::Num(0.0)));
        assert_eq!(ok_tab.eval_zerojs("window.__err_ael"), Ok(JsVal::Num(0.0)));
        assert_eq!(ok_tab.eval_zerojs("window.__load_fired"), Ok(JsVal::Num(1.0)));
        assert_eq!(ok_tab.eval_zerojs("window.__load_ael"), Ok(JsVal::Num(1.0)));
        assert_eq!(ok_tab.eval_zerojs("window.__wrap_err"), Ok(JsVal::Num(0.0)));
        assert_eq!(ok_tab.eval_zerojs("window.__wrap_load"), Ok(JsVal::Num(0.0)));
        assert_eq!(ok_tab.eval_zerojs("window.__after_ok"), Ok(JsVal::Num(after_val)));
        assert_eq!(
            ok_tab.eval_zerojs("window.__ev_meta"),
            Ok(JsVal::Str("load:load:true:true;lael:load:true:true;".to_string()))
        );
        assert!(ok_tab.load_page_faults().is_empty());

        assert_ne!(
            fail_tab.eval_zerojs("window.__err_fired"),
            ok_tab.eval_zerojs("window.__err_fired")
        );
        assert_ne!(
            fail_tab.eval_zerojs("window.__load_fired"),
            ok_tab.eval_zerojs("window.__load_fired")
        );
        assert_ne!(fail_tab.load_page_faults().len(), ok_tab.load_page_faults().len());
    }
}

#[test]
fn law_wx_inline_onerror_attr_stays_stripped_and_airlock_ssrf_blocks_remain_recorded() {
    let tok = format!("{:08x}", splitmix64(0xBADC_0FFE_E001) as u32);
    let loader_calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = Arc::clone(&loader_calls);

    let html = format!(
        concat!(
            "<!doctype html><html><body>",
            "<script>",
            "window.__ssrf_err = 0;",
            "window.__smuggle_err = 0;",
            "window.__mime_err = 0;",
            "const s1 = document.getElementById('s_ssrf');",
            "s1.onerror = function(e) {{ if (e.type === 'error' && e.bubbles === false) window.__ssrf_err += 1; }};",
            "const s2 = document.getElementById('s_smuggle');",
            "s2.addEventListener('error', function(e) {{ if (e.type === 'error' && e.bubbles === false && e.cancelable === false) window.__smuggle_err += 1; }});",
            "const s3 = document.getElementById('s_mime');",
            "s3.onerror = function(e) {{ if (e.type === 'error' && e.bubbles === false) window.__mime_err += 1; }};",
            "</script>",
            "<script id=\"s_ssrf\" src=\"http://127.0.0.1/meta_{tok}.js\" onerror=\"window.__wx_pwn = 1\"></script>",
            "<script id=\"s_smuggle\" src=\"../../etc/passwd_{tok}.js\"></script>",
            "<script id=\"s_mime\" src=\"https://cdn.example/html_fallback_{tok}.js\"></script>",
            "<script>window.__after_airlock = 1;</script>",
            "</body></html>"
        ),
        tok = tok,
    );

    let mut tab = BrowserTab::new(800, 600);
    tab.set_script_loader(FetchHook::new(move |u| {
        calls_ref.fetch_add(1, Ordering::AcqRel);
        if u.contains("html_fallback") {
            Ok("<!DOCTYPE html><html><body>404</body></html>".to_string())
        } else {
            Ok("window.__pwned = 1;".to_string())
        }
    }));

    let rep = tab
        .load_page(
            "https://cdn.example/sub/page",
            &html,
            "",
            policy_with_hosts(&["cdn.example"]),
        )
        .expect("load airlock test");

    // W^X invariant: inline HTML `onerror="..."` attribute was stripped and never evaluated.
    assert!(rep.sanitize.stripped_attrs >= 1);
    let s1_id = tab.document().get_element_by_id("s_ssrf").expect("s_ssrf");
    assert_eq!(tab.document().get_attr(s1_id, "onerror"), None);
    assert_eq!(
        tab.eval_zerojs("typeof window.__wx_pwn"),
        Ok(JsVal::Str("undefined".to_string()))
    );

    // SSRF & path-smuggling scripts never hit the loader; only html_fallback did.
    assert_eq!(loader_calls.load(Ordering::Acquire), 1);
    assert_eq!(tab.eval_zerojs("window.__ssrf_err"), Ok(JsVal::Num(1.0)));
    assert_eq!(tab.eval_zerojs("window.__smuggle_err"), Ok(JsVal::Num(1.0)));
    assert_eq!(tab.eval_zerojs("window.__mime_err"), Ok(JsVal::Num(1.0)));
    assert_eq!(tab.eval_zerojs("window.__after_airlock"), Ok(JsVal::Num(1.0)));

    // Airlock/SSRF/MIME traps and script_faults remain strictly recorded.
    assert_eq!(tab.load_page_faults().len(), 3);
    assert!(rep
        .blocked_traps
        .iter()
        .filter(|t| matches!(t, JsTrap::EgressBlocked(_)))
        .count()
        >= 3);
    assert!(tab.load_page_faults()[2]
        .error
        .contains("script_mime_rejected:text/html"));
}

#[test]
fn law_dynamic_script_chunk_dispatches_non_bubbling_error_and_load_events() {
    let tok = format!("{:08x}", splitmix64(0x7711_2233_4455) as u32);
    let html = format!(
        concat!(
            "<!doctype html><html><body><div id=\"wrap\"></div><script>",
            "window.__dyn_err = 0;",
            "window.__dyn_load = 0;",
            "window.__dyn_wrap_err = 0;",
            "const wrap = document.getElementById('wrap');",
            "wrap.addEventListener('error', function() {{ window.__dyn_wrap_err += 1; }}, false);",
            "const bad = document.createElement('script');",
            "bad.src = 'https://cdn.example/dyn_missing_{tok}.js';",
            "bad.onerror = function(ev) {{",
            "  if (ev.type === 'error' && ev.bubbles === false && ev.cancelable === false) window.__dyn_err += 1;",
            "}};",
            "bad.addEventListener('error', function(ev) {{",
            "  if (ev.type === 'error' && ev.bubbles === false && ev.cancelable === false) window.__dyn_err += 1;",
            "}});",
            "wrap.appendChild(bad);",
            "const good = document.createElement('script');",
            "good.src = 'https://cdn.example/dyn_ok_{tok}.js';",
            "good.onload = function(ev) {{",
            "  if (ev.type === 'load' && ev.bubbles === false && ev.cancelable === false) window.__dyn_load += 1;",
            "}};",
            "wrap.appendChild(good);",
            "</script></body></html>"
        ),
        tok = tok,
    );

    let mut tab = BrowserTab::new(800, 600);
    tab.set_cooperative_event_loop(true);
    tab.set_script_loader(FetchHook::new(|u| {
        if u.contains("dyn_ok") {
            Ok("window.__dyn_ok_ran = 1;".to_string())
        } else {
            Err(format!("404:{u}"))
        }
    }));

    tab.load_page(
        "https://cdn.example/dyn",
        &html,
        "",
        policy_with_hosts(&["cdn.example"]),
    )
    .expect("load dyn");
    let _ = tab.tick_event_loop(16, 800.0, 600.0, 100_000);

    assert_eq!(tab.eval_zerojs("window.__dyn_ok_ran"), Ok(JsVal::Num(1.0)));
    assert_eq!(tab.eval_zerojs("window.__dyn_err"), Ok(JsVal::Num(2.0)));
    assert_eq!(tab.eval_zerojs("window.__dyn_load"), Ok(JsVal::Num(1.0)));
    assert_eq!(tab.eval_zerojs("window.__dyn_wrap_err"), Ok(JsVal::Num(0.0)));
}
