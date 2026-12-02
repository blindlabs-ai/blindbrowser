//! SplitMix64 counterfactual laws for LCF-sealed `CanonicalHttpUrl` resolution,
//! dot-segment collapse, root-escape rejection, smuggling gates, and SSRF blocks.

use blindbrowser::agent_dom::{resolve_script_url, BrowserTab, CanonicalHttpUrl};
use blindbrowser::js_policy::{url_has_path_smuggling, JsPolicy, JsTrap, JsVal};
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
fn canonical_http_url_legal_parent_relative_vs_root_escape_counterfactual() {
    let mut rng = 0x517C_C1B7_2722_0A95u64;
    for _ in 0..8 {
        let t1 = (splitmix64(&mut rng) % 90_000).saturating_add(10_000);
        let t2 = (splitmix64(&mut rng) % 90_000).saturating_add(100_000);

        let py_base = "https://docs.python.org/3/library/json.html";
        let ok_py1 = CanonicalHttpUrl::resolve(py_base, &format!("../_static/app_{t1}.js"))
            .expect("legal depth-2 ../_static must resolve");
        let ok_py2 = CanonicalHttpUrl::resolve(py_base, &format!("../_static/app_{t2}.js"))
            .expect("legal depth-2 ../_static 2 must resolve");
        assert_eq!(ok_py1.as_str(), format!("https://docs.python.org/3/_static/app_{t1}.js"));
        assert_ne!(ok_py1.as_str(), ok_py2.as_str());

        let rs_base = "https://docs.rs/serde/latest/serde/";
        let ok_rs = CanonicalHttpUrl::resolve(rs_base, &format!("../../static.files/main_{t1}.css"))
            .expect("legal depth-3 ../../ must resolve");
        assert_eq!(ok_rs.as_str(), format!("https://docs.rs/serde/static.files/main_{t1}.css"));

        let escape_py = CanonicalHttpUrl::resolve(py_base, &format!("../../../etc/passwd_{t1}"));
        let escape_rs = CanonicalHttpUrl::resolve(rs_base, &format!("../../../../escape_{t1}.js"));
        assert!(matches!(escape_py, Err(JsTrap::EgressBlocked(_))));
        assert!(matches!(escape_rs, Err(JsTrap::EgressBlocked(_))));
        assert_ne!(ok_py1.as_str().is_empty(), escape_py.is_err());

        // Legacy compat invariants remain untouched
        let legacy = resolve_script_url("https://blindlabs.ai/developers/", "../escape.js");
        assert!(legacy.contains(".."));
        assert!(url_has_path_smuggling("../_static/app.js"));
    }
}

#[test]
fn canonical_http_url_rejects_smuggling_ssrf_and_excess_depth_counterfactual() {
    let base = "https://docs.python.org/3/library/json.html";
    let mut rng = 0xA24B_ED19_73C0_88F1u64;
    let tok = splitmix64(&mut rng) % 10_000;

    let bad_inputs = [
        format!("../%2e%2e/secret_{tok}.js"),
        format!("../.%2e/secret_{tok}.js"),
        format!("../%2e./secret_{tok}.js"),
        format!("../_static%2fapp_{tok}.js"),
        format!("..\\..\\escape_{tok}.js"),
        format!("../%5c/escape_{tok}.js"),
        format!("../_static/app_{tok}.js%00.png"),
        format!("../..;/etc/passwd_{tok}"),
        format!("../..%3b/etc/passwd_{tok}"),
        format!("../_static/tok_secret_{tok}.js"),
        format!("../_static/bad\x07_{tok}.js"),
        format!("https://user:pass@example.com/app_{tok}.js"),
        format!("javascript:alert({tok})"),
        format!("data:text/javascript,window.x={tok}"),
        "".to_string(),
        "   ".to_string(),
        format!("https://example.com/a b/{tok}.js"),
        format!("https://example.com/{}", "seg/".repeat(65)),
    ];
    for bad in &bad_inputs {
        let res = CanonicalHttpUrl::resolve(base, bad);
        assert!(
            matches!(res, Err(JsTrap::EgressBlocked(_))),
            "must reject smuggled/unsafe input {bad:?}, got {res:?}"
        );
    }

    let ssrf_hosts = [
        "http://localhost/a.js",
        "https://sub.localhost./a.js",
        "https://printer.local/a.js",
        "https://metadata.internal/a.js",
        "http://127.0.0.1/a.js",
        "http://127.255.0.1/a.js",
        "http://10.0.0.1/a.js",
        "http://172.16.5.4/a.js",
        "http://192.168.1.10/a.js",
        "http://169.254.169.254/latest/meta-data",
        "http://0.0.0.0/a.js",
        "http://100.64.0.1/a.js",
        "http://[::1]/a.js",
        "http://[::]/a.js",
        "http://[fc00::1]/a.js",
        "http://[fe80::1]/a.js",
        "http://[::ffff:127.0.0.1]/a.js",
        "http://[::ffff:169.254.169.254]/a.js",
    ];
    let ok_pub = CanonicalHttpUrl::resolve(base, "https://cdn.example.org/assets/../app.js")
        .expect("public CDN URL must resolve");
    assert_eq!(ok_pub.as_str(), "https://cdn.example.org/app.js");
    for bad_host in ssrf_hosts {
        let res = CanonicalHttpUrl::resolve(base, bad_host);
        assert!(
            matches!(res, Err(JsTrap::EgressBlocked(_))),
            "must block SSRF host {bad_host}, got {res:?}"
        );
        assert_ne!(ok_pub.as_str().is_empty(), res.is_err());
    }
}

#[test]
fn browser_tab_executes_legal_parent_scripts_and_blocks_root_escape_counterfactual() {
    let mut rng = 0x1357_9BDF_2468_ACE0u64;
    let val_a = (splitmix64(&mut rng) % 9_000).saturating_add(1_000);
    let val_b = (splitmix64(&mut rng) % 9_000).saturating_add(10_000);

    let fetched = Arc::new(Mutex::new(Vec::<String>::new()));
    let fetched_c = Arc::clone(&fetched);

    let mut tab = BrowserTab::new(800, 600);
    tab.set_script_loader(FetchHook::new(move |url| {
        fetched_c.lock().expect("lock").push(url.to_string());
        match url {
            "https://docs.python.org/3/_static/boot.js" => {
                Ok(format!("window.__boot = {val_a};"))
            }
            "https://docs.python.org/3/_static/mod.js" => Ok(format!(
                "import {{ bump }} from '../_static/dep.js'; window.__mod = bump({val_b});"
            )),
            "https://docs.python.org/3/_static/dep.js" => {
                Ok("export function bump(x) { return x + 7; }".to_string())
            }
            "https://docs.python.org/3/_static/pre.js" => {
                Ok("export const pre = 1;".to_string())
            }
            other => Err(format!("unexpected_fetch:{other}")),
        }
    }));

    let html = r#"<!doctype html><html><head>
        <link rel="modulepreload" href="../_static/pre.js">
        <script src="../_static/boot.js"></script>
        <script src="../../../etc/passwd"></script>
        <script type="module" src="../_static/mod.js"></script>
    </head><body>ok</body></html>"#;

    let rep = tab
        .load_page("https://docs.python.org/3/library/json.html", html, "", JsPolicy::default())
        .expect("load_page");

    let boot_v = tab.eval_zerojs("window.__boot").expect("boot");
    let mod_v = tab.eval_zerojs("window.__mod").expect("mod");
    assert_eq!(boot_v, JsVal::Num(val_a as f64));
    assert_eq!(mod_v, JsVal::Num((val_b + 7) as f64));
    assert_ne!(boot_v, mod_v);

    let log = fetched.lock().expect("lock");
    assert!(log.iter().any(|u| u == "https://docs.python.org/3/_static/boot.js"));
    assert!(log.iter().any(|u| u == "https://docs.python.org/3/_static/dep.js"));
    assert!(!log.iter().any(|u| u.contains("passwd")));
    assert!(rep.blocked_traps.iter().any(|t| matches!(t, JsTrap::EgressBlocked(_))));
    assert!(rep.egress_attempts.iter().any(|u| u.contains("passwd")));
}
