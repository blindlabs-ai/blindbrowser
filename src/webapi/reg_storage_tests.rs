use super::reg_storage::OriginStorageJar;
use crate::reg_vm::RegVm;
use crate::zero_js_dom::{JsPolicy, JsVal};

#[test]
fn origin_storage_jar_isolates_origins_and_stealth_burns_zero_trace() {
    let mut jar = OriginStorageJar::new(false);
    assert!(jar.local_set("https://alpha.example:443/app", "token", "secret_alpha"));
    assert!(jar.local_set("https://beta.example/app", "token", "secret_beta"));
    assert!(jar.session_set("https://alpha.example/p2", "tab", "s1"));
    assert!(jar.set_cookie("https://alpha.example/", "sid=abc123; Path=/; Secure; SameSite=Strict", false));
    assert!(jar.set_cookie("https://alpha.example/", "priv=hidden; HttpOnly; Secure", true));
    assert!(!jar.set_cookie("http://alpha.example/", "bad=1; Secure", false));

    // Same origin across default port and different path shares storage
    assert_eq!(jar.local_get("https://alpha.example/other", "token"), Some("secret_alpha"));
    assert_eq!(jar.local_key("https://alpha.example/", 0), Some("token"));
    assert_eq!(jar.session_get("https://alpha.example/", "tab"), Some("s1"));
    jar.session_remove("https://alpha.example/", "tab");
    assert_eq!(jar.session_get("https://alpha.example/", "tab"), None);
    assert!(jar.session_set("https://alpha.example/p2", "tab", "s1"));
    assert!(jar.local_set("https://beta.example/app", "tmp", "1"));
    jar.local_remove("https://beta.example/app", "tmp");
    assert_eq!(jar.local_len("https://beta.example/"), 1);
    jar.session_clear("https://alpha.example/");
    assert_eq!(jar.session_len("https://alpha.example/"), 0);
    assert!(jar.session_set("https://alpha.example/p2", "tab", "s1"));
    assert!(jar.local_set("https://gamma.example/", "k", "v"));
    jar.local_clear("https://gamma.example/");
    assert_eq!(jar.local_len("https://gamma.example/"), 0);
    // Cross-origin and scheme mismatch have zero bleed
    assert_eq!(jar.local_get("https://beta.example/", "token"), Some("secret_beta"));
    assert_ne!(
        jar.local_get("https://alpha.example/", "token"),
        jar.local_get("https://beta.example/", "token")
    );
    assert_eq!(jar.local_get("http://alpha.example/", "token"), None);
    assert_eq!(jar.local_len("https://alpha.example/"), 1);
    assert_eq!(jar.local_len("http://alpha.example/"), 0);

    // HttpOnly cookie is hidden from document.cookie and cannot be overwritten by script
    assert_eq!(jar.document_cookie("https://alpha.example/"), "sid=abc123");
    assert!(!jar.set_cookie("https://alpha.example/", "priv=pwned", false));
    assert_eq!(jar.document_cookie("https://beta.example/"), "");
    assert_ne!(
        jar.document_cookie("https://alpha.example/"),
        jar.document_cookie("https://beta.example/")
    );

    // Max-Age=0 deletes cookie
    assert!(jar.set_cookie("https://alpha.example/", "sid=; Max-Age=0", false));
    assert_eq!(jar.document_cookie("https://alpha.example/"), "");

    // Re-populate and prove Stealth mode zero-trace burn
    assert!(jar.set_cookie("https://alpha.example/", "k=v; Secure", false));
    let before = jar.local_get("https://alpha.example/", "token").map(str::to_string);
    jar.set_stealth(true);
    assert!(jar.is_stealth());
    let after = jar.local_get("https://alpha.example/", "token").map(str::to_string);
    assert_ne!(before, after);
    assert_eq!(after, None);
    assert_eq!(jar.local_len("https://alpha.example/"), 0);
    assert_eq!(jar.local_len("https://beta.example/"), 0);
    assert_eq!(jar.session_len("https://alpha.example/"), 0);
    assert_eq!(jar.document_cookie("https://alpha.example/"), "");
}

#[test]
fn reg_vm_local_session_storage_and_cookie_origin_isolation_counterfactual() {
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    vm.set_page_url("https://site-a.test/home");
    vm.eval_ts(r#"
localStorage.setItem("user", "alice");
localStorage.setItem("theme", "dark");
sessionStorage.setItem("draft", "hello");
document["cookie"] = "auth=tokA; Path=/; Secure; SameSite=Strict";
"#)
        .expect("write origin A");

    let a_read = vm
        .eval_ts(r#"localStorage.getItem("user") + "|" + localStorage.length + "|" + sessionStorage.getItem("draft") + "|" + document.cookie"#)
        .expect("read origin A");
    assert_eq!(
        vm.word_to_jsval(a_read),
        JsVal::Str("alice|2|hello|auth=tokA".to_string())
    );

    // Switch to origin B: zero cross-origin bleed
    vm.set_page_url("https://site-b.test/home");
    let b_read = vm
        .eval_ts(r#"localStorage.getItem("user") + "|" + localStorage.length + "|" + sessionStorage.getItem("draft") + "|" + document.cookie"#)
        .expect("read origin B");
    assert_eq!(
        vm.word_to_jsval(b_read),
        JsVal::Str("null|0|null|".to_string())
    );
    assert_ne!(vm.word_to_jsval(a_read), vm.word_to_jsval(b_read));

    // Origin B writes and clears only origin B; origin A remains intact
    vm.eval_ts(r#"localStorage.setItem("user", "mallory"); localStorage.clear();"#)
        .expect("clear origin B");
    vm.set_page_url("https://site-a.test/settings");
    let a_still = vm
        .eval_ts(r#"localStorage.getItem("user") + "|" + localStorage.length"#)
        .expect("origin A intact");
    assert_eq!(vm.word_to_jsval(a_still), JsVal::Str("alice|2".to_string()));

    // removeItem updates length
    vm.eval_ts(r#"localStorage.removeItem("theme");"#).expect("removeItem");
    let a_after_rm = vm
        .eval_ts(r#"localStorage.getItem("theme") + "|" + localStorage.length"#)
        .expect("after remove");
    assert_eq!(vm.word_to_jsval(a_after_rm), JsVal::Str("null|1".to_string()));

    // Stealth zero-trace burn wipes all origins immediately
    let wiped = vm.stealth_clear();
    assert!(wiped >= 3, "expected >=3 wiped entries, got {wiped}");
    let a_burned = vm
        .eval_ts(r#"localStorage.getItem("user") + "|" + localStorage.length + "|" + document.cookie"#)
        .expect("after stealth burn");
    assert_eq!(vm.word_to_jsval(a_burned), JsVal::Str("null|0|".to_string()));
    assert_ne!(vm.word_to_jsval(a_still), vm.word_to_jsval(a_burned));
}
