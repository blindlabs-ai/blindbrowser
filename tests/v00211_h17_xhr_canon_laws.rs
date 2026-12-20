//! SplitMix64 counterfactual laws for RFC 3986 `CanonicalHttpUrl::resolve` SSOT on
//! `XMLHttpRequest` and `history.{pushState,replaceState}` (Lane H17-L3).

use blindbrowser::js_policy::{JsPolicy, JsTrap, JsVal, NetCapability};
use blindbrowser::reg_vm::RegVm;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn new_vm(page_url: &str, allowed_hosts: &[&str]) -> RegVm {
    let mut vm = RegVm::new(JsPolicy {
        net: NetCapability {
            allowed_hosts: allowed_hosts.iter().map(|s| (*s).to_string()).collect(),
        },
        ..JsPolicy::browser_default()
    });
    if !page_url.is_empty() {
        vm.set_page_url(page_url);
    }
    vm.install_web_apis();
    vm
}

#[test]
fn xhr_resolves_legal_parent_relative_and_blocks_smuggling_counterfactual() {
    let base = "https://docs.example.org/a/b/c/page.html";
    let mut rng = 0x517C_C1B7_2722_0A95u64;

    for _ in 0..8 {
        let s1 = (splitmix64(&mut rng) % 90_000).saturating_add(10_000);
        let s2 = (splitmix64(&mut rng) % 90_000).saturating_add(100_000);
        assert_ne!(s1, s2);

        let mut vm = new_vm(base, &["docs.example.org"]);
        let target1 = format!("https://docs.example.org/v_{s1}.json");
        let target2 = format!("https://docs.example.org/v_{s2}.json");
        let body1 = format!("{{\"v\":{s1}}}");
        let body2 = format!("{{\"v\":{s2}}}");
        vm.register_fetch_fixture(&target1, &body1);
        vm.register_fetch_fixture(&target2, &body2);

        let ok1 = vm
            .eval_ts(&format!(
                r#"
const x = new XMLHttpRequest();
x.open("GET", "../../../v_{s1}.json", false);
x.send();
x.status + "|" + x.responseURL + "|" + x.responseText
"#
            ))
            .expect("legal depth-3 ../../../ must resolve cleanly");
        assert_eq!(vm.word_to_jsval(ok1), JsVal::Str(format!("200|{target1}|{body1}")));

        let ok2 = vm
            .eval_ts(&format!(
                r#"
const x2 = new XMLHttpRequest();
x2.open("GET", "../../../v_{s2}.json", false);
x2.send();
x2.status + "|" + x2.responseURL + "|" + x2.responseText
"#
            ))
            .expect("second counterfactual ../../../ must resolve cleanly");
        assert_eq!(vm.word_to_jsval(ok2), JsVal::Str(format!("200|{target2}|{body2}")));
        assert_ne!(vm.word_to_jsval(ok1), vm.word_to_jsval(ok2));

        let bad_urls = [
            "../../../../etc/passwd".to_string(),
            format!("%2e%2e/secret_{s1}.json"),
            format!("../%2E%2E/secret_{s1}.json"),
            format!("..\\secret_{s1}.json"),
            format!("../../../v_{s1}.json%00.png"),
            format!("../../../tok_secret_{s1}.json"),
            "../..;/etc/passwd".to_string(),
            "javascript:alert(1)".to_string(),
            "http://127.0.0.1/admin".to_string(),
        ];
        for bad in &bad_urls {
            let err = vm.eval_ts(&format!(
                r#"
const xb = new XMLHttpRequest();
xb.open("GET", {bad:?}, false);
xb.send();
"#
            ));
            assert!(
                matches!(err, Err(JsTrap::EgressBlocked(_))),
                "XHR must fail closed on {bad:?}, got {err:?}"
            );
            assert_ne!(matches!(vm.word_to_jsval(ok1), JsVal::Str(_)), err.is_ok());
        }
    }
}

#[test]
fn xhr_empty_page_url_keeps_raw_smuggling_fallback() {
    let mut vm = new_vm("", &["docs.example.org"]);
    let err = vm.eval_ts(
        r#"
const x = new XMLHttpRequest();
x.open("GET", "../secret.json", false);
x.send();
"#,
    );
    assert!(matches!(err, Err(JsTrap::EgressBlocked(_))));
}

#[test]
fn xhr_blocks_secret_prefix_in_base_url_and_disallowed_origin() {
    let mut vm = new_vm("https://docs.example.org/tok_dir/page.html", &["docs.example.org"]);
    let err = vm.eval_ts(
        r#"
const x = new XMLHttpRequest();
x.open("GET", "next.json", false);
x.send();
"#,
    );
    assert!(matches!(err, Err(JsTrap::EgressBlocked(_))));

    let mut vm2 = new_vm("https://docs.example.org/a/b/page.html", &["docs.example.org"]);
    let err2 = vm2.eval_ts(
        r#"
const x = new XMLHttpRequest();
x.open("GET", "https://evil.example/data.json", false);
x.send();
"#,
    );
    assert!(matches!(err2, Err(JsTrap::EgressBlocked(_))));
}

#[test]
fn xhr_blocks_acl_bypass_dotdot_while_allowing_pure_leading_parent_relative() {
    let base = "https://docs.example.org/a/b/c/intro.html";
    let mut rng = 0xD1B5_4A32_D192_ED03u64;

    let mut vm_fixed = new_vm(base, &["docs.example.org"]);
    let fixed_target = "https://docs.example.org/versions.json";
    vm_fixed.register_fetch_fixture(fixed_target, "{\"versions\":[1,2,3]}");
    vm_fixed.register_fetch_fixture("https://docs.example.org/b?ok=1", "BYPASS_LEAK");
    let fixed_ok = vm_fixed
        .eval_ts(
            r#"
const x = new XMLHttpRequest();
x.open("GET", "../../../versions.json", false);
x.send();
x.responseURL
"#,
        )
        .expect("pure leading ../../../versions.json must resolve cleanly");
    assert_eq!(vm_fixed.word_to_jsval(fixed_ok), JsVal::Str(fixed_target.to_string()));

    for _ in 0..8 {
        let s1 = (splitmix64(&mut rng) % 90_000).saturating_add(10_000);
        let s2 = (splitmix64(&mut rng) % 90_000).saturating_add(100_000);
        assert_ne!(s1, s2);

        let mut vm = new_vm(base, &["docs.example.org"]);
        let target = format!("https://docs.example.org/v_{s1}.json");
        vm.register_fetch_fixture(&target, &format!("{{\"v\":{s1}}}"));
        vm.register_fetch_fixture(&format!("https://docs.example.org/b_{s2}?ok=1"), "BYPASS_LEAK");
        vm.register_fetch_fixture(&format!("https://docs.example.org/b_{s2}"), "BYPASS_LEAK");
        vm.register_fetch_fixture(&format!("https://docs.example.org/a/b/c/b_{s2}"), "BYPASS_LEAK");

        let ok = vm
            .eval_ts(&format!(
                r#"
const x = new XMLHttpRequest();
x.open("GET", "../../../v_{s1}.json", false);
x.send();
x.responseURL
"#
            ))
            .expect("pure leading ../../../ must resolve cleanly");
        let ok_val = vm.word_to_jsval(ok);
        assert_eq!(ok_val, JsVal::Str(target));

        let blocked_cases = [
            "/a/../b?ok=1".to_string(),
            format!("/a/../b_{s2}?ok=1"),
            format!("/../b_{s2}"),
            format!("a/../b_{s2}"),
            format!("a_{s1}/.."),
            format!("../a/../b_{s2}"),
            format!("..//../b_{s2}"),
            format!("./../b_{s2}"),
            format!(".././../b_{s2}"),
            format!("https://docs.example.org/a/../b_{s2}"),
            format!("//docs.example.org/a/../b_{s2}"),
            format!("foo:../b_{s2}"),
            format!(" /a/../b_{s2}?ok=1"),
        ];
        for bad in &blocked_cases {
            let err = vm.eval_ts(&format!(
                r#"
const xb = new XMLHttpRequest();
xb.open("GET", {bad:?}, false);
xb.send();
"#
            ));
            assert!(
                matches!(err, Err(JsTrap::EgressBlocked(_))),
                "XHR must block ACL-bypass traversal {bad:?}, got {err:?}"
            );
            assert_ne!(matches!(ok_val, JsVal::Str(_)), err.is_ok());
        }

        for hist_bad in ["/a/../b?ok=1".to_string(), format!("a/../b_{s2}")] {
            let err_rep = vm.eval_ts(&format!(r#"history.replaceState(null, "", {hist_bad:?})"#));
            assert!(
                matches!(err_rep, Err(JsTrap::EgressBlocked(_))),
                "history.replaceState must block {hist_bad:?}, got {err_rep:?}"
            );
            let err_push = vm.eval_ts(&format!(r#"history.pushState(null, "", {hist_bad:?})"#));
            assert!(
                matches!(err_push, Err(JsTrap::EgressBlocked(_))),
                "history.pushState must block {hist_bad:?}, got {err_push:?}"
            );
        }
    }
}

#[test]
fn history_push_and_replace_state_canonical_and_security_counterfactual() {
    let base = "https://docs.example.org/a/b/c/page.html";
    let mut rng = 0xA24B_ED19_73C0_88F1u64;

    for _ in 0..8 {
        let s1 = (splitmix64(&mut rng) % 90_000).saturating_add(10_000);
        let s2 = (splitmix64(&mut rng) % 90_000).saturating_add(100_000);
        assert_ne!(s1, s2);

        let mut vm = new_vm(base, &["docs.example.org"]);
        let ok_rep = vm
            .eval_ts(&format!(
                r#"
history.replaceState({{ s: {s1} }}, "", "../../ok_{s1}");
location.href
"#
            ))
            .expect("replaceState ../../ must resolve cleanly");
        assert_eq!(
            vm.word_to_jsval(ok_rep),
            JsVal::Str(format!("https://docs.example.org/a/ok_{s1}"))
        );

        let ok_noop = vm
            .eval_ts(r#"history.replaceState(null, "", ""); location.href"#)
            .expect("replaceState empty string must remain a no-op");
        assert_eq!(
            vm.word_to_jsval(ok_noop),
            JsVal::Str(format!("https://docs.example.org/a/ok_{s1}"))
        );

        let ok_push = vm
            .eval_ts(&format!(
                r#"
history.pushState({{ s: {s2} }}, "", "../sub/ok_{s2}");
location.href
"#
            ))
            .expect("pushState ../sub must resolve cleanly");
        assert_eq!(
            vm.word_to_jsval(ok_push),
            JsVal::Str(format!("https://docs.example.org/sub/ok_{s2}"))
        );
        assert_ne!(vm.word_to_jsval(ok_rep), vm.word_to_jsval(ok_push));

        let cross_origin = vm.eval_ts(r#"history.replaceState(null, "", "https://evil.example/x")"#);
        assert!(matches!(cross_origin, Err(JsTrap::TypeError(_))));

        let proto_cross = vm.eval_ts(r#"history.pushState(null, "", "//evil.example/x")"#);
        assert!(matches!(proto_cross, Err(JsTrap::TypeError(_))));

        for bad in [
            "../../../etc/passwd",
            "%2e%2e/secret",
            "..\\secret",
            "../tok_secret",
            "../ok%00.html",
            "javascript:alert(1)",
            "   ",
        ] {
            let err = vm.eval_ts(&format!(r#"history.replaceState(null, "", {bad:?})"#));
            assert!(
                matches!(err, Err(JsTrap::EgressBlocked(_))),
                "history.replaceState must fail closed on {bad:?}, got {err:?}"
            );
        }
        assert_eq!(vm.page_url, format!("https://docs.example.org/sub/ok_{s2}"));
    }
}
