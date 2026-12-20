//! Counterfactual ECMA-262 canonical numeric string-key read laws.
//!
//! Verifies that canonical array index strings (`"0"` or `[1-9][0-9]*` `< 2^32 - 1`)
//! resolve element reads on `Array`, `Uint8Array`, and non-`Symbol` `String` values
//! via object-pattern destructuring, bracket string-key reads, and `Reflect.get`,
//! while sparse holes fall through and non-canonical keys (`"00"`, `"01"`, `"-0"`,
//! `"+0"`, `"1.0"`, `" 0"`, `"4294967295"`) stay non-index properties.

#![forbid(unsafe_code)]

use blindbrowser::{BrowserTab, JsPolicy, JsVal};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn new_tab() -> BrowserTab {
    let mut tab = BrowserTab::new(800, 600);
    let policy = JsPolicy {
        max_heap_objects: 8_000,
        max_fuel: 2_000_000,
        ..JsPolicy::browser_default()
    };
    tab.load_page(
        "https://example.invalid/",
        "<!doctype html><html><body></body></html>",
        "",
        policy,
    )
    .expect("load page");
    tab
}

fn eval_str(tab: &mut BrowserTab, js: &str) -> String {
    match tab.eval_zerojs(js).expect("eval_zerojs") {
        JsVal::Str(s) => s,
        other => panic!("expected JsVal::Str, got {other:?}"),
    }
}

#[test]
fn canonical_array_index_destructuring_and_non_canonical_rejection() {
    let mut rng = 0x1717_A881_0001_2026u64;
    let mut tab = new_tab();
    let mut prev_out = String::new();
    for iter in 0..16usize {
        let seed = (splitmix64(&mut rng) % 100_000) + 1;
        let js = format!(
            r#"(() => {{
                const obj = {{ x: {seed} }};
                const fn = (v) => v + 1;
                const arr = [obj, fn];
                const {{0: e, 1: n}} = arr;
                const [ea, na] = arr;
                return [
                    e === obj,
                    e === ea,
                    e.x,
                    n({seed}),
                    n === na,
                    arr["0"] === obj,
                    arr["1"] === fn,
                    arr["2"] === undefined,
                    arr["00"] === undefined,
                    arr["01"] === undefined,
                    arr["-0"] === undefined,
                    arr["+0"] === undefined,
                    arr["1.0"] === undefined,
                    arr[" 0"] === undefined,
                    arr["0 "] === undefined,
                    arr["4294967295"] === undefined,
                    arr["4294967296"] === undefined,
                    Reflect.get(arr, "0") === obj,
                    Reflect.get(arr, "1") === fn,
                    Reflect.get(arr, "01") === undefined,
                    Reflect.get(arr, "-0") === undefined,
                    Reflect.get(arr, "1.0") === undefined
                ].join("|");
            }})()"#
        );
        let out = eval_str(&mut tab, &js);
        let expected = format!(
            "true|true|{seed}|{}|true|true|true|true|true|true|true|true|true|true|true|true|true|true|true|true|true|true",
            seed + 1
        );
        assert_eq!(out, expected, "iter={iter} seed={seed}");
        if iter > 0 {
            assert_ne!(out, prev_out, "counterfactual seed must perturb output");
        }
        prev_out = out;
    }
}

#[test]
fn sparse_hole_and_expando_non_index_separation() {
    let mut rng = 0x1717_A881_0002_2026u64;
    let mut tab = new_tab();
    let mut prev_out = String::new();
    for iter in 0..16usize {
        let seed = (splitmix64(&mut rng) % 10_000) + 17;
        let sentinel = seed + 999;
        let js = format!(
            r#"(() => {{
                const sp = [, {seed}];
                const exp = [{seed}, {seed} + 1];
                exp["01"] = {sentinel};
                exp["-0"] = {sentinel} + 1;
                return [
                    sp["0"] === undefined,
                    sp["1"],
                    sp["0"] === sp["1"],
                    Reflect.get(sp, "0") === undefined,
                    Reflect.get(sp, "1"),
                    exp["0"],
                    exp["1"],
                    exp["01"],
                    exp["-0"],
                    exp["0"] !== exp["-0"],
                    exp["1"] !== exp["01"]
                ].join("|");
            }})()"#
        );
        let out = eval_str(&mut tab, &js);
        let expected = format!(
            "true|{seed}|false|true|{seed}|{seed}|{}|{sentinel}|{}|true|true",
            seed + 1,
            sentinel + 1
        );
        assert_eq!(out, expected, "iter={iter} seed={seed}");
        if iter > 0 {
            assert_ne!(out, prev_out, "counterfactual seed must perturb output");
        }
        prev_out = out;
    }
}

#[test]
fn typed_array_and_string_canonical_index_reads() {
    let mut rng = 0x1717_A881_0003_2026u64;
    let mut tab = new_tab();
    let mut prev_out = String::new();
    for iter in 0..16usize {
        let seed = splitmix64(&mut rng);
        let b0 = (seed & 0xFF) as u8;
        let b1 = ((seed >> 8) & 0xFF) as u8;
        let js = format!(
            r#"(() => {{
                const u8 = new Uint8Array([{b0}, {b1}]);
                const s = "abc";
                const emoji = "a\u{{1F600}}b";
                const sym = Symbol("abc");
                const {{0: u0, 1: u1}} = u8;
                return [
                    u8["0"],
                    u8["1"],
                    u8["1"] === u8[1],
                    u0 === u8[0],
                    u1 === u8[1],
                    u8["01"] === undefined,
                    u8["-0"] === undefined,
                    u8["+0"] === undefined,
                    u8["1.0"] === undefined,
                    u8["9"] === undefined,
                    Reflect.get(u8, "1"),
                    s["1"],
                    s["01"] === undefined,
                    s["-0"] === undefined,
                    s["9"] === undefined,
                    emoji["0"],
                    emoji["1"].charCodeAt(0),
                    emoji["2"].charCodeAt(0),
                    emoji["3"],
                    sym["0"] === undefined
                ].join("|");
            }})()"#
        );
        let out = eval_str(&mut tab, &js);
        let expected = format!(
            "{b0}|{b1}|true|true|true|true|true|true|true|true|{b1}|b|true|true|true|a|55357|56832|b|true"
        );
        assert_eq!(out, expected, "iter={iter} b0={b0} b1={b1}");
        if iter > 0 {
            assert_ne!(out, prev_out, "counterfactual seed must perturb output");
        }
        prev_out = out;
    }
}
