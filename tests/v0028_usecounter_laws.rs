//! Counterfactual UseCounter laws for v0.0.2.8:
//! zero-overhead disabled default (`None`), opt-in caught `try/catch` exception
//! recording, opt-in `undefined` property lookup recording across `Window`,
//! `Document`, `Element`, and `Object`, internal/numeric filtering,
//! `MAX_USECOUNTER_KEYS` boundedness under 2,000-key sprays, and RAII thread guard.

#![forbid(unsafe_code)]

use blindbrowser::vm::use_counter::{UseCounter, UseCounterThreadGuard, MAX_USECOUNTER_KEYS};
use blindbrowser::{BrowserTab, Document, JsPolicy, RegVm};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn gen_ident(state: &mut u64, prefix: &str) -> String {
    let v = splitmix64(state);
    format!("{prefix}_{:016x}", v)
}

#[test]
fn law1_default_use_counter_is_none_and_zero_leak() {
    let mut vm = RegVm::new(JsPolicy::default());
    assert!(vm.take_use_counter_json().is_none());

    let res = vm
        .eval_ts(
            "let hits = 0;\
             try { (null).boom(); } catch (e) { hits += 1; }\
             const missing = window.nonExistentApiProbe;\
             hits + (missing === undefined ? 10 : 0);",
        )
        .expect("eval_ts");
    assert_eq!(vm.format_word(res), "11");
    assert!(vm.take_use_counter_json().is_none());
}

#[test]
fn law2_caught_exceptions_counterfactual_and_clean_exclusion() {
    let mut seed = 0x517C_C1B7_2722_0A95u64;
    let msg1 = gen_ident(&mut seed, "errA");
    let msg2 = gen_ident(&mut seed, "errB");
    assert_ne!(msg1, msg2);

    let run_case = |tag: &str| -> String {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.enable_use_counter();
        let script = format!(
            "let caught = 0;\
             try {{ (undefined).x_{tag}(); }} catch (e) {{ caught += 1; }}\
             try {{ throw new TypeError('probe_{tag}'); }} catch (e) {{ caught += 1; }}\
             try {{ const ok = 1 + 2; caught += ok; }} catch (e) {{ caught += 100; }}\
             caught;"
        );
        let res = vm.eval_ts(&script).expect("eval_ts");
        assert_eq!(vm.format_word(res), "5");
        vm.take_use_counter_json().expect("use_counter json")
    };

    let json1 = run_case(&msg1);
    let json2 = run_case(&msg2);
    assert_ne!(json1, json2);
    assert!(json1.contains("TypeError:"));
    assert!(json1.contains(&format!("probe_{msg1}")));
    assert!(json2.contains(&format!("probe_{msg2}")));
    assert!(json1.contains("\"caught_exceptions_total\": 2"));
    assert!(json2.contains("\"caught_exceptions_total\": 2"));
}

#[test]
fn law3_undefined_props_counterfactual_across_receivers_and_defined_excluded() {
    let mut seed = 0xA24B_AED4_963E_E407u64;
    let p1 = gen_ident(&mut seed, "win");
    let p2 = gen_ident(&mut seed, "win");
    let e1 = gen_ident(&mut seed, "elem");
    let e2 = gen_ident(&mut seed, "elem");
    let o1 = gen_ident(&mut seed, "obj");
    let o2 = gen_ident(&mut seed, "obj");
    assert_ne!(p1, p2);
    assert_ne!(e1, e2);
    assert_ne!(o1, o2);

    let run_probe = |wp: &str, ep: &str, op: &str| -> String {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.enable_use_counter();
        let mut doc = Document::empty();
        let script = format!(
            "const el = document.createElement('div');\
             const obj = {{ definedVal: 42, definedUndef: undefined }};\
             const arr = [10, 20];\
             const a = window.{wp};\
             const b = document.{wp};\
             const c = el.{ep};\
             const d = obj.{op};\
             const e = obj.definedVal;\
             const f = obj.definedUndef;\
             const g = arr[0];\
             const h = arr[99];\
             const i = arr.length;\
             [a === undefined, b === undefined, c === undefined, d === undefined, \
              e === 42, f === undefined, g === 10, h === undefined, i === 2]\
              .every(Boolean);"
        );
        let res = vm.eval_ts_with_doc(&script, Some(&mut doc)).expect("eval_ts_with_doc");
        assert_eq!(vm.format_word(res), "true");
        vm.take_use_counter_json().expect("use_counter json")
    };

    let json1 = run_probe(&p1, &e1, &o1);
    let json2 = run_probe(&p2, &e2, &o2);
    assert_ne!(json1, json2);

    assert!(json1.contains(&format!("Window.{p1}")));
    assert!(json1.contains(&format!("Document.{p1}")));
    assert!(json1.contains(&format!("Element.{e1}")));
    assert!(json1.contains(&format!("Object.{o1}")));
    assert!(!json1.contains("definedVal"));
    assert!(!json1.contains("definedUndef"));
    assert!(!json1.contains(".length"));
    assert!(!json1.contains(".99"));
    assert!(!json1.contains(".0"));
}

#[test]
fn law4_bounded_cap_holds_under_2000_key_spray() {
    let mut uc = UseCounter::new();
    let mut seed = 0xD1B5_4A32_D192_ED03u64;
    let first_prop = gen_ident(&mut seed, "k");
    let first_exc = gen_ident(&mut seed, "e");
    uc.record_undefined_prop("Window", &first_prop);
    uc.record_caught_exception("TypeError", &first_exc);

    for _ in 0..2_000 {
        let k = gen_ident(&mut seed, "spray");
        let e = gen_ident(&mut seed, "espray");
        uc.record_undefined_prop("Object", &k);
        uc.record_caught_exception("TypeError", &e);
        uc.record_undefined_prop("Element", "\x01internalKey");
        uc.record_undefined_prop("Array", "12345");
    }

    // Existing keys continue counting even after MAX_USECOUNTER_KEYS is reached.
    uc.record_undefined_prop("Window", &first_prop);
    uc.record_caught_exception("TypeError", &first_exc);

    assert_eq!(uc.undefined_props.len(), MAX_USECOUNTER_KEYS);
    assert_eq!(uc.caught_exceptions.len(), MAX_USECOUNTER_KEYS);
    assert_eq!(uc.overflow_undefined_props, 2_001 - MAX_USECOUNTER_KEYS as u64);
    assert_eq!(
        uc.overflow_caught_exceptions,
        2_001 - MAX_USECOUNTER_KEYS as u64
    );
    assert_eq!(
        uc.undefined_props.get(&format!("Window.{first_prop}")).copied(),
        Some(2)
    );
    assert_eq!(
        uc.caught_exceptions
            .get(&format!("TypeError: {first_exc}"))
            .copied(),
        Some(2)
    );
    let json = uc.to_json();
    assert!(json.contains(&format!("\"max_keys\": {MAX_USECOUNTER_KEYS}")));
}

#[test]
fn law5_thread_guard_captures_browser_tab_load_and_restores_default() {
    let mut seed = 0x94D0_49BB_1331_11EBu64;
    let prop = gen_ident(&mut seed, "tabApi");
    let html = format!(
        "<html><body><div id='r'>ok</div><script>\
         try {{ (null).tabFail_{prop}(); }} catch (e) {{}}\
         window.missing_{prop};\
         </script></body></html>"
    );

    let json = {
        let _guard = UseCounterThreadGuard::enable();
        let mut tab = BrowserTab::new(800, 600);
        tab.load_page("https://usecounter.test/", &html, "", JsPolicy::default())
            .expect("load_page");
        tab.vm_mut().take_use_counter_json().expect("tab use_counter")
    };

    assert!(json.contains(&format!("Window.missing_{prop}")));
    assert!(json.contains("TypeError:"));

    // Guard dropped: subsequent tabs and VMs return to zero-overhead None default.
    let mut clean_tab = BrowserTab::new(800, 600);
    clean_tab
        .load_page("https://clean.test/", &html, "", JsPolicy::default())
        .expect("clean load_page");
    assert!(clean_tab.vm_mut().take_use_counter_json().is_none());
}
