//! Holdout_8 VM counterfactual laws: Window.name HTML spec & PrimordialCore/WebIdlIface invariants.

use blindbrowser::reg_vm::RegVm;
use blindbrowser::zero_js_ast::{JsPolicy, JsTrap};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn new_browser_vm() -> RegVm {
    let mut vm = RegVm::new(JsPolicy::browser_default());
    vm.install_web_apis();
    vm
}

#[test]
fn window_name_defaults_to_empty_and_coerces_domstring_counterfactual() {
    let mut rng = 0x5EED_0008_CAFE_BABEu64;
    let s1 = splitmix64(&mut rng) & 0xFFFF;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) ^ 0x1234;
    let code = format!(
        r#"
        const initEmpty = window.name === "" && typeof window.name === "string";
        const idxMiss = ~window.name.indexOf("NG_DEFER_BOOTSTRAP");
        const hasOwnInit = Object.prototype.hasOwnProperty.call(window, "name");
        window.name = {s1};
        const a = window.name;
        window.name = "tag_" + {s2};
        const b = window.name;
        JSON.stringify([initEmpty, idxMiss, hasOwnInit, typeof a, a, b]);
        "#
    );
    let mut vm = new_browser_vm();
    let res = vm.eval_ts(&code).expect("window.name script must succeed");
    let got = vm.format_word(res);
    let expected = format!("[true,0,true,\"string\",\"{s1}\",\"tag_{s2}\"]");
    assert_eq!(got, expected);
    assert_ne!(format!("\"{s1}\""), format!("\"tag_{s2}\""));
}

#[test]
fn primordial_and_webidl_prototype_monkeypatch_remains_blocked() {
    let cases = [
        "Object.prototype.toString = function() { return 'pwn'; };",
        "EventTarget.prototype.__zone_symbol__eventListeners = undefined;",
        "XMLHttpRequest.prototype.__zone_symbol__onreadystatechangePatched = true;",
    ];
    for src in cases {
        let mut vm = new_browser_vm();
        let err = vm.eval_ts(src);
        assert_eq!(
            err,
            Err(JsTrap::PrototypePollutionBlocked),
            "must remain blocked: {src}"
        );
    }
}

#[test]
fn lexical_dynamic_import_referrer_and_import_meta_counterfactual() {
    let mut rng = 0xD1A0_0008_CAFE_1234u64;
    let s1 = splitmix64(&mut rng) & 0xFFFF;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) ^ 0x5A5A;
    let run_case = |seed: u64| -> (Vec<String>, String) {
        let mut vm = new_browser_vm();
        vm.set_page_url("https://example.test/root/index.html");
        let entry_url = "https://example.test/a/b/entry.js";
        let caller_url = "https://example.test/x/y/caller.js";
        let entry_src = format!(
            "export const makeImp = () => import('../c/chunk_{seed}.js');\
             export const getMeta = () => import.meta.url;"
        );
        let caller_src = format!(
            "import {{ makeImp, getMeta }} from '{entry_url}';\
             globalThis.__meta = getMeta();\
             globalThis.__p = makeImp();\
             export const ok = true;"
        );
        vm.register_module_source(entry_url.to_string(), entry_src.clone());
        vm.register_module_source(caller_url.to_string(), caller_src.clone());
        let _ = vm.eval_module(caller_url, &caller_src).expect("caller eval");
        let reqs = vm.drain_requested_modules();
        let meta = vm
            .eval_ts("globalThis.__meta")
            .map(|w| vm.format_word(w))
            .unwrap_or_default();
        (reqs, meta)
    };
    let (r1, m1) = run_case(s1);
    let (r2, m2) = run_case(s2);
    assert_eq!(r1, vec![format!("https://example.test/a/c/chunk_{s1}.js")]);
    assert_eq!(r2, vec![format!("https://example.test/a/c/chunk_{s2}.js")]);
    assert_ne!(r1, r2);
    assert_eq!(m1, "https://example.test/a/b/entry.js");
    assert_eq!(m2, "https://example.test/a/b/entry.js");
}

#[test]
fn structured_clone_deep_cycle_and_builtins_counterfactual() {
    let mut rng = 0xC10E_0008_BEEF_9876u64;
    let s1 = splitmix64(&mut rng) & 0xFFFF;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) ^ 0x3C3C;
    let eval_clone = |seed: u64| -> String {
        let mut vm = new_browser_vm();
        let code = format!(
            r#"
            const orig = {{
                n: {seed},
                arr: [1, {seed}],
                buf: new Uint8Array([({seed} & 255), 7]),
                dt: new Date(1700000000000 + {seed}),
                rx: /ab{seed}/gi,
                m: new Map([["k", {seed}]]),
                s: new Set(["v" + {seed}]),
            }};
            orig.self = orig;
            const c = structuredClone(orig);
            orig.n = 0;
            orig.arr.push(999);
            orig.buf[0] = 0;
            const cycleOk = c.self === c && c !== orig;
            let fnBlocked = false;
            try {{ structuredClone(() => 1); }} catch (e) {{
                fnBlocked = String(e && e.name || e).includes("DataCloneError");
            }}
            let symBlocked = false;
            try {{ structuredClone(Symbol("x")); }} catch (e) {{
                symBlocked = String(e && e.name || e).includes("DataCloneError");
            }}
            JSON.stringify([
                cycleOk, c.n, c.arr, c.buf[0], c.dt.getTime(),
                c.rx.source, c.rx.flags, c.m.get("k"), c.s.has("v" + {seed}),
                fnBlocked, symBlocked
            ]);
            "#
        );
        let res = vm.eval_ts(&code).expect("structuredClone eval");
        vm.format_word(res)
    };
    let out1 = eval_clone(s1);
    let out2 = eval_clone(s2);
    assert_ne!(out1, out2);
    assert!(out1.starts_with("[true,"));
    assert!(out1.ends_with(",true,true]"));
}

#[test]
fn sloppy_primitive_put_value_and_strict_typeerror_counterfactual() {
    let mut rng = 0x6245_0008_FEED_4321u64;
    let s1 = splitmix64(&mut rng) & 0xFFFF;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) ^ 0x7E7E;
    let run_sloppy = |seed: u64| -> String {
        let mut vm = new_browser_vm();
        let code = format!(
            r#"
            let num = {seed};
            let str = "tag_" + {seed};
            let flag = true;
            let sym = Symbol("k" + {seed});
            let big = 10n + BigInt({seed});
            num.p = {seed};
            str.p = {seed};
            flag.p = {seed};
            sym.p = {seed};
            big.p = {seed};
            let strictThrows = false;
            try {{ (function() {{ "use strict"; (42).p = {seed}; }})(); }}
            catch (e) {{ strictThrows = String(e).includes("TypeError"); }}
            let nullThrows = false;
            try {{ null.p = {seed}; }}
            catch (e) {{ nullThrows = String(e).includes("TypeError"); }}
            let undefThrows = false;
            try {{ undefined.p = {seed}; }}
            catch (e) {{ undefThrows = String(e).includes("TypeError"); }}
            JSON.stringify([num.p === undefined, str.p === undefined, flag.p === undefined,
                sym.p === undefined, big.p === undefined, strictThrows, nullThrows, undefThrows,
                num, str]);
            "#
        );
        let res = vm.eval_ts(&code).expect("sloppy PutValue eval");
        vm.format_word(res)
    };
    let o1 = run_sloppy(s1);
    let o2 = run_sloppy(s2);
    assert_ne!(o1, o2);
    assert!(o1.starts_with("[true,true,true,true,true,true,true,true,"));
}

#[test]
fn nested_closure_dynamic_import_and_script_loader_flag_counterfactual() {
    let mut rng = 0x9E57_0008_D1A0_5555u64;
    let s1 = splitmix64(&mut rng) & 0xFFFF;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) ^ 0x4B4B;
    let run_nested = |seed: u64, with_loader_flag: bool| -> (Vec<String>, String, bool) {
        let mut vm = new_browser_vm();
        vm.set_page_url("https://ex.test/root/page.html");
        let true_w = vm.eval_ts("true").expect("true literal");
        if with_loader_flag {
            let sym = vm.syms.intern("\x01script_loader");
            vm.globals.insert(sym, true_w);
        }
        let mod_url = "https://ex.test/a/b/m.js";
        let mod_src = format!(
            "const f = () => (() => import('../c/k_{seed}.js'))();\
             globalThis.__nested_p = f();\
             export const seed = {seed};"
        );
        vm.eval_module(mod_url, &mod_src).expect("nested module eval");
        let reqs = vm.drain_requested_modules();
        let _ = vm.eval_ts(
            "globalThis.__state = 'init';\
             Promise.race([globalThis.__nested_p, Promise.resolve('PENDING')])\
               .then(v => { globalThis.__state = String(v); },\
                     e => { globalThis.__state = 'REJECTED:' + String(e); });",
        );
        let state = vm
            .eval_ts("globalThis.__state")
            .map(|w| vm.format_word(w))
            .unwrap_or_default();
        let async_fetch_on = vm
            .syms
            .get("\x01async_fetch")
            .and_then(|s| vm.globals.get(&s))
            .copied()
            == Some(true_w);
        (reqs, state, async_fetch_on)
    };
    let (r1, st1, af1) = run_nested(s1, true);
    let (r2, st2, af2) = run_nested(s2, true);
    assert_eq!(r1, vec![format!("https://ex.test/a/c/k_{s1}.js")]);
    assert_eq!(r2, vec![format!("https://ex.test/a/c/k_{s2}.js")]);
    assert_ne!(r1, r2);
    assert_eq!(st1, "PENDING");
    assert_eq!(st2, "PENDING");
    assert!(!af1 && !af2);

    let (r_off, st_off, _) = run_nested(s1, false);
    assert_eq!(r_off, vec![format!("https://ex.test/a/c/k_{s1}.js")]);
    assert!(st_off.starts_with("REJECTED:"), "expected rejection, got {st_off}");
}

#[test]
fn sloppy_indexed_primitive_write_counterfactual() {
    let mut rng = 0x1D08_0008_CAFE_9999u64;
    let s1 = splitmix64(&mut rng) & 0xFFFF;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) ^ 0x2D2D;
    let run_idx = |seed: u64| -> String {
        let mut vm = new_browser_vm();
        let code = format!(
            r#"
            let n = {seed};
            let s = "abc_" + {seed};
            n[0] = {seed};
            s[0] = "Z";
            let strictThrows = false;
            try {{ (function() {{ "use strict"; (1)[0] = {seed}; }})(); }}
            catch (e) {{ strictThrows = String(e).includes("TypeError"); }}
            let nullThrows = false;
            try {{ null[0] = {seed}; }}
            catch (e) {{ nullThrows = String(e).includes("TypeError"); }}
            let undefThrows = false;
            try {{ undefined[0] = {seed}; }}
            catch (e) {{ undefThrows = String(e).includes("TypeError"); }}
            JSON.stringify([n[0] === undefined, s[0] === "a",
                strictThrows, nullThrows, undefThrows, n, s]);
            "#
        );
        let res = vm.eval_ts(&code).expect("indexed primitive eval");
        vm.format_word(res)
    };
    let o1 = run_idx(s1);
    let o2 = run_idx(s2);
    assert_ne!(o1, o2);
    assert!(o1.starts_with("[true,true,true,true,true,"));
}
