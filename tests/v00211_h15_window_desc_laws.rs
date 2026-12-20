//! WHATWG HTML Sec 7.2.2 / WebIDL Sec 3.7.4 `[LegacyUnforgeable]` own accessor
//! descriptor laws for `globalThis.window` (and `window.window`).

use blindbrowser::agent_dom::BrowserTab;
use blindbrowser::{JsPolicy, JsVal};

const SPLITMIX_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;
const SPLITMIX_MUL1: u64 = 0xBF58_476D_1CE4_E5B9;
const SPLITMIX_MUL2: u64 = 0x94D0_49BB_1331_11EB;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(SPLITMIX_GAMMA);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(SPLITMIX_MUL1);
    z = (z ^ (z >> 27)).wrapping_mul(SPLITMIX_MUL2);
    z ^ (z >> 31)
}

fn new_tab() -> BrowserTab {
    let mut tab = BrowserTab::new(1280, 720);
    let mut pol = JsPolicy::browser_default();
    pol.max_fuel = 10_000_000;
    pol.max_heap_objects = 32_768;
    tab.load_page(
        "https://wpt.test/window-desc.html",
        "<!doctype html><html><body>ok</body></html>",
        "",
        pol.clone(),
    )
    .expect("load base html");
    tab.vm_mut().policy = pol;
    tab
}

#[test]
fn window_own_accessor_descriptor_whatwg_law() {
    let mut tab = new_tab();
    let res = tab.eval_zerojs(
        r#"(() => {
            const d1 = Object.getOwnPropertyDescriptor(globalThis, "window");
            const d2 = Reflect.getOwnPropertyDescriptor(window, "window");
            if (!d1 || !d2) return "missing-desc";
            if (typeof d1.get !== "function") return "get-not-fn:" + typeof d1.get;
            if (d1.get !== d2.get) return "get-not-stable";
            if (d1.set !== undefined || d2.set !== undefined) return "set-not-undef";
            if (d1.enumerable !== true || d2.enumerable !== true) return "not-enum";
            if (d1.configurable !== false || d2.configurable !== false) return "configurable";
            if ("value" in d1 || "writable" in d1) return "has-data-keys";
            if ("value" in d2 || "writable" in d2) return "has-data-keys-2";
            if (!("get" in d1) || !("set" in d1)) return "missing-acc-keys";
            const bareGet = d1.get;
            if (bareGet() !== globalThis) return "bare-call-mismatch";
            if (d1.get.call(globalThis) !== globalThis) return "call-this-mismatch";
            if (d1.get.call(window) !== window) return "call-window-mismatch";
            let methodRecvThrew = false;
            try { d1.get(); } catch (e) { methodRecvThrew = (e && e.name === "TypeError"); }
            if (!methodRecvThrew) return "method-recv-did-not-throw";
            if (d1.get.name !== "get window") return "bad-name:" + d1.get.name;
            if (d1.get.length !== 0) return "bad-length:" + d1.get.length;
            const s = d1.get.toString();
            if (!s.includes("[native code]")) return "no-native-code:" + s;
            const fs = Function.prototype.toString.call(d1.get);
            if (!fs.includes("[native code]")) return "no-fn-proto-native-code:" + fs;
            if (s !== fs) return "fn-tostring-mismatch:" + s + "!=" + fs;
            const customFn = function() {};
            customFn.toString = () => "custom-override";
            if (customFn.toString() !== "custom-override") return "own-tostring-override-lost:" + customFn.toString();
            const vikeProbe = Boolean(
                Object.getOwnPropertyDescriptor(globalThis, "window")
                    ?.get?.toString()
                    .includes("[native code]")
            );
            if (!vikeProbe) return "vike-probe-false";
            let badRecvThrew = false;
            try { d1.get.call({}); } catch (e) { badRecvThrew = (e && e.name === "TypeError"); }
            if (!badRecvThrew) return "bad-recv-did-not-throw";
            return "ok";
        })()"#,
    );
    assert_eq!(res, Ok(JsVal::Str("ok".to_string())));
}

#[test]
fn window_accessor_vs_user_data_global_counterfactual_splitmix64() {
    let mut rng = 0x51A7_C0DE_2026_1220u64;
    let mut tab = new_tab();
    for i in 0..32 {
        let seed = (splitmix64(&mut rng) & 0x1FFF_FFFF) as u32;
        let prop = format!("__cf_user_{i}_{seed}");
        let script = format!(
            r#"(() => {{
                globalThis.{prop} = {seed};
                const dw = Object.getOwnPropertyDescriptor(globalThis, "window");
                const du = Object.getOwnPropertyDescriptor(globalThis, "{prop}");
                return [
                    typeof dw.get,
                    "value" in dw,
                    dw.enumerable,
                    dw.configurable,
                    typeof du.get,
                    "value" in du,
                    du.value,
                    du.writable,
                    du.enumerable,
                    du.configurable,
                    globalThis.{prop}
                ].join("|");
            }})()"#
        );
        let out = match tab.eval_zerojs(&script) {
            Ok(JsVal::Str(s)) => s,
            other => panic!("unexpected counterfactual result: {other:?}"),
        };
        let parts: Vec<&str> = out.split('|').collect();
        assert_eq!(parts.len(), 11, "parts={parts:?}");
        // Window descriptor is an unforgeable enumerable accessor descriptor.
        assert_eq!(parts[0], "function");
        assert_eq!(parts[1], "false");
        assert_eq!(parts[2], "true");
        assert_eq!(parts[3], "false");
        // User-defined global is a distinct writable data descriptor carrying the exact seed.
        assert_eq!(parts[4], "undefined");
        assert_eq!(parts[5], "true");
        assert_eq!(parts[6], seed.to_string());
        assert_eq!(parts[7], "true");
        assert_eq!(parts[8], "false");
        assert_eq!(parts[9], "true");
        assert_eq!(parts[10], seed.to_string());
        assert_ne!(parts[0], parts[4]);
        assert_ne!(parts[1], parts[5]);
        assert_ne!(parts[3], parts[9]);
    }
}

#[test]
fn window_unforgeable_delete_and_assign_laws() {
    let mut tab = new_tab();
    let res = tab.eval_zerojs(
        r#"(() => {
            const orig = globalThis.window;
            const deleted = delete globalThis.window;
            if (deleted !== false) return "delete-returned:" + deleted;
            if (globalThis.window !== orig) return "window-changed-after-delete";
            globalThis.window = 42;
            if (globalThis.window !== orig) return "sloppy-assign-clobbered:" + globalThis.window;
            let strictThrew = false;
            try {
                (function() {
                    "use strict";
                    globalThis.window = 99;
                })();
            } catch (e) {
                strictThrew = (e && e.name === "TypeError");
            }
            if (!strictThrew) return "strict-assign-did-not-throw";
            if (globalThis.window !== orig) return "strict-assign-clobbered";
            const dAfter = Object.getOwnPropertyDescriptor(globalThis, "window");
            const gAfter = dAfter.get;
            if (typeof gAfter !== "function" || gAfter() !== orig || dAfter.get.call(globalThis) !== orig) {
                return "desc-corrupted-after-mutations";
            }
            return "ok";
        })()"#,
    );
    assert_eq!(res, Ok(JsVal::Str("ok".to_string())));
}
