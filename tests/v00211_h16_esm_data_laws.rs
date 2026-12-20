//! Counterfactual laws for ESM importmap `data:` JavaScript module URLs via
//! the `decode_data_js_url` SSOT (zero network egress, fail-closed on non-JS MIME).

#![forbid(unsafe_code)]

use blindbrowser::{BrowserTab, FetchHook, JsPolicy, JsTrap, JsVal};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn b64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = u32::from(chunk.get(1).copied().unwrap_or(0));
        let b2 = u32::from(chunk.get(2).copied().unwrap_or(0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn run_importmap_data_case(seed_x: u64, seed_y: u64, attach_hook: bool) -> (String, usize) {
    let html = format!(
        r##"<!doctype html><html><head>
        <script type="importmap">
        {{
          "imports": {{
            "/assets/layers.css": "data:application/javascript,",
            "/assets/mod.js": "data:application/javascript,export const x = {seed_x};",
            "/assets/tj.js": "data:text/javascript,export const y = {seed_y};"
          }}
        }}
        </script>
        <script type="module">
        import "/assets/layers.css";
        import {{ x }} from "/assets/mod.js";
        import {{ y }} from "/assets/tj.js";
        globalThis.__x = x;
        globalThis.__y = y;
        document.getElementById("out").textContent = x + ":" + y;
        </script>
        </head><body><div id="out">pending</div></body></html>"##
    );
    let mut tab = BrowserTab::new(800, 600);
    let calls = Arc::new(AtomicUsize::new(0));
    if attach_hook {
        let calls_ref = Arc::clone(&calls);
        let hook = FetchHook::new(move |u| {
            calls_ref.fetch_add(1, Ordering::SeqCst);
            Err(format!("unexpected_egress:{u}"))
        });
        tab.set_fetch_hook(hook.clone());
        tab.set_script_loader(hook);
    }
    tab.load_page("https://mock.test/setup", &html, "", JsPolicy::browser_default())
        .expect("load_page");
    tab.tick_event_loop(16, 800.0, 600.0, 500_000);
    assert!(tab.load_page_faults().is_empty(), "faults={:?}", tab.load_page_faults());
    assert!(tab.blocked_traps().is_empty(), "traps={:?}", tab.blocked_traps());
    assert!(tab.egress_attempts().is_empty(), "egress={:?}", tab.egress_attempts());
    let got_x = tab.eval_zerojs("String(globalThis.__x)").expect("x");
    let got_y = tab.eval_zerojs("String(globalThis.__y)").expect("y");
    let out = tab.eval_zerojs("document.getElementById('out').textContent").expect("out");
    assert_eq!(got_x, JsVal::Str(seed_x.to_string()));
    assert_eq!(got_y, JsVal::Str(seed_y.to_string()));
    let JsVal::Str(out_s) = out else { panic!("expected string, got {out:?}") };
    (out_s, calls.load(Ordering::SeqCst))
}

#[test]
fn law1_importmap_data_js_executes_with_zero_egress_counterfactual() {
    let mut rng = 0x2026_1220_0004_u64;
    let xa = splitmix64(&mut rng) & 0x00ff_ffff;
    let ya = splitmix64(&mut rng) & 0x00ff_ffff;
    let xb = splitmix64(&mut rng) & 0x00ff_ffff;
    let yb = splitmix64(&mut rng) & 0x00ff_ffff;
    assert_ne!(xa, xb);
    assert_ne!(ya, yb);

    let (out_a, calls_a) = run_importmap_data_case(xa, ya, true);
    let (out_b, calls_b) = run_importmap_data_case(xb, yb, false);
    assert_eq!(calls_a, 0, "data: modules must never trigger fetch/script_loader");
    assert_eq!(calls_b, 0);
    assert_eq!(out_a, format!("{xa}:{ya}"));
    assert_eq!(out_b, format!("{xb}:{yb}"));
    assert_ne!(out_a, out_b);
}

#[test]
fn law2_importmap_data_js_percent_and_base64_encodings() {
    let mut rng = 0x2026_1220_0042_u64;
    let va = splitmix64(&mut rng) & 0x00ff_ffff;
    let vb = splitmix64(&mut rng) & 0x00ff_ffff;
    assert_ne!(va, vb);

    let mut outs = Vec::new();
    for v in [va, vb] {
        let js_b64 = b64_encode(format!("export const b = {v};").as_bytes());
        let html = format!(
            r##"<!doctype html><html><head>
            <script type="importmap">
            {{
              "imports": {{
                "/pct.js": "data:text/javascript;charset=utf-8,export%20const%20p%20%3D%20{v}%3B",
                "/b64.js": "data:application/javascript;base64,{js_b64}"
              }}
            }}
            </script>
            <script type="module">
            import {{ p }} from "/pct.js";
            import {{ b }} from "/b64.js";
            globalThis.__pair = p + "|" + b;
            </script>
            </head><body></body></html>"##
        );
        let mut tab = BrowserTab::new(800, 600);
        tab.load_page("https://mock.test/enc", &html, "", JsPolicy::browser_default())
            .expect("load_page");
        tab.tick_event_loop(16, 800.0, 600.0, 500_000);
        assert!(tab.load_page_faults().is_empty(), "faults={:?}", tab.load_page_faults());
        assert!(tab.egress_attempts().is_empty(), "egress={:?}", tab.egress_attempts());
        let pair = tab.eval_zerojs("globalThis.__pair").expect("pair");
        assert_eq!(pair, JsVal::Str(format!("{v}|{v}")));
        outs.push(pair);
    }
    assert_ne!(outs[0], outs[1]);
}

#[test]
fn law3_importmap_data_non_js_mime_fails_closed() {
    let cases = [
        (r"data:text/html,<script>globalThis.__pwned=1;<\/script>", "scheme_denied:data:text/html"),
        ("data:image/svg+xml,<svg/>", "scheme_denied:data:image/svg+xml"),
        ("data:application/javascript", "scheme_denied:data_malformed"),
        ("data:application/javascript,<!doctype html><html></html>", "script_mime_rejected:text/html"),
    ];
    for (bad_url, expected_trap_substr) in cases {
        let html = format!(
            r##"<!doctype html><html><head>
            <script type="importmap">
            {{"imports":{{"/evil.js":"{bad_url}"}}}}
            </script>
            <script type="module">
            import "/evil.js";
            globalThis.__ran_after = true;
            </script>
            </head><body></body></html>"##
        );
        let mut tab = BrowserTab::new(800, 600);
        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ref = Arc::clone(&calls);
        let hook = FetchHook::new(move |u| {
            calls_ref.fetch_add(1, Ordering::SeqCst);
            Err(format!("unexpected_egress:{u}"))
        });
        tab.set_fetch_hook(hook.clone());
        tab.set_script_loader(hook);
        tab.load_page("https://mock.test/sec", &html, "", JsPolicy::browser_default())
            .expect("load_page");
        tab.tick_event_loop(16, 800.0, 600.0, 500_000);

        assert_eq!(calls.load(Ordering::SeqCst), 0, "denied data: URL must not egress");
        assert!(tab.egress_attempts().is_empty(), "egress={:?}", tab.egress_attempts());
        assert!(
            !tab.load_page_faults().is_empty(),
            "bad data URL {bad_url} must record fault"
        );
        assert!(
            tab.blocked_traps().iter().any(|t| match t {
                JsTrap::EgressBlocked(msg) => msg.contains(expected_trap_substr),
                _ => false,
            }),
            "expected {expected_trap_substr} in {:?}",
            tab.blocked_traps()
        );
        let pwned = tab.eval_zerojs("typeof globalThis.__pwned").expect("pwned");
        let ran = tab.eval_zerojs("typeof globalThis.__ran_after").expect("ran");
        assert_eq!(pwned, JsVal::Str("undefined".to_string()));
        assert_eq!(ran, JsVal::Str("undefined".to_string()));
    }
}

#[test]
fn law4_deliver_module_source_data_js_ssot_and_knockout() {
    let mut rng = 0x2026_1220_0099_u64;
    let sa = splitmix64(&mut rng) & 0x00ff_ffff;
    let sb = splitmix64(&mut rng) & 0x00ff_ffff;
    assert_ne!(sa, sb);

    let mut seen = Vec::new();
    for s in [sa, sb] {
        let data_url = format!("data:application/javascript,export const d = {s};");
        let html = format!(
            r##"<!doctype html><html><head>
            <script type="importmap">
            {{"imports":{{"/dyn.js":"{data_url}"}}}}
            </script>
            <script type="module">
            import {{ d }} from "/dyn.js";
            globalThis.__d = d;
            </script>
            </head><body></body></html>"##
        );
        let mut tab = BrowserTab::new(800, 600);
        tab.load_page("https://mock.test/del", &html, "", JsPolicy::browser_default())
            .expect("load_page");
        tab.deliver_module_source(&data_url, "");
        assert!(tab.load_page_faults().is_empty(), "faults={:?}", tab.load_page_faults());
        assert!(tab.egress_attempts().is_empty(), "egress={:?}", tab.egress_attempts());
        let d_val = tab.eval_zerojs("String(globalThis.__d)").expect("d");
        assert_eq!(d_val, JsVal::Str(s.to_string()));
        seen.push(d_val);
    }
    assert_ne!(seen[0], seen[1]);

    // Counterfactual: deliver_module_source with data:text/html must fail closed
    // even if caller supplies seemingly valid JS in the second argument.
    let mut tab = BrowserTab::new(800, 600);
    tab.load_page("https://mock.test/del-bad", "<html></html>", "", JsPolicy::browser_default())
        .expect("load_page");
    let bad_url = "data:text/html,<script>globalThis.__spoof=1;</script>";
    tab.deliver_module_source(bad_url, "globalThis.__spoof = 2;");
    assert!(tab.egress_attempts().is_empty(), "egress={:?}", tab.egress_attempts());
    assert!(
        tab.blocked_traps().iter().any(|t| match t {
            JsTrap::EgressBlocked(msg) => msg.contains("scheme_denied:data:text/html"),
            _ => false,
        }),
        "traps={:?}",
        tab.blocked_traps()
    );
    let spoof = tab.eval_zerojs("typeof globalThis.__spoof").expect("spoof");
    assert_eq!(spoof, JsVal::Str("undefined".to_string()));
}
