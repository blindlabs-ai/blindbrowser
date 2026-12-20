//! ECMA-262 Sec 10.1.10 `OrdinaryDelete` descriptor-flag cleanup laws.
//!
//! Ensures deleting a configurable own property clears `prop_flags` (and keeps
//! `non_writable_oids` / `non_writable_syms` synchronized) while non-configurable
//! properties reject deletion with all descriptor metadata preserved.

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
        "https://wpt.test/del-flags.html",
        "<!doctype html><html><body>ok</body></html>",
        "",
        pol.clone(),
    )
    .expect("load base html");
    tab.vm_mut().policy = pol;
    tab
}

fn eval_str(tab: &mut BrowserTab, script: &str) -> String {
    match tab.eval_zerojs(script) {
        Ok(JsVal::Str(s)) => s,
        other => panic!("unexpected eval result: {other:?}\nscript: {script}"),
    }
}

#[test]
fn vike_bn_configurable_getter_delete_reassign_splitmix64() {
    let mut rng = 0xD31E_F1A6_2026_1220u64;
    let mut tab = new_tab();
    for i in 0..16 {
        let kseed = (splitmix64(&mut rng) & 0x1FFF_FFFF) as u32;
        let vseed = (splitmix64(&mut rng) & 0x1FFF_FFFF) as u32;
        let key = format!("k_{i}_{kseed}");
        let val = format!("/route/{i}/{vseed}");

        let cfg_script = format!(
            r#"(() => {{
                const e = {{ a: 1, b: 2 }};
                const k = "{key}";
                const target = "{val}";
                Object.defineProperty(e, k, {{
                    get() {{ return target; }},
                    enumerable: true,
                    configurable: true,
                }});
                const entries = Object.entries(e);
                let deleted = false;
                for (const [ek, ev] of entries) {{
                    const ok = delete e[ek];
                    if (ek === k) deleted = ok;
                    e[ek] = ev;
                }}
                if (!deleted) return "del-false";
                if (!(k in e)) return "missing-after-reassign";
                if (e[k] !== target) return "bad-val:" + e[k];
                const d = Object.getOwnPropertyDescriptor(e, k);
                if (!d) return "missing-desc";
                if (d.value !== target) return "desc-val:" + d.value;
                if (d.writable !== true) return "desc-not-writable";
                if (d.enumerable !== true) return "desc-not-enumerable";
                if (d.configurable !== true) return "desc-not-configurable";
                if ("get" in d || "set" in d) return "ghost-accessor";
                return "reassigned:" + e[k];
            }})()"#
        );

        let noncfg_script = format!(
            r#"(() => {{
                const e = {{ a: 1 }};
                const k = "{key}";
                const target = "{val}";
                Object.defineProperty(e, k, {{
                    get() {{ return target; }},
                    enumerable: true,
                    configurable: false,
                }});
                const ok = delete e[k];
                e[k] = "OVERWRITTEN";
                if (ok !== false) return "noncfg-deleted";
                if (!(k in e)) return "noncfg-missing";
                if (e[k] !== target) return "noncfg-val:" + e[k];
                const d = Object.getOwnPropertyDescriptor(e, k);
                if (!d) return "noncfg-missing-desc";
                if (typeof d.get !== "function") return "noncfg-lost-getter";
                if (d.configurable !== false) return "noncfg-became-cfg";
                if (d.enumerable !== true) return "noncfg-lost-enum";
                return "preserved:" + e[k];
            }})()"#
        );

        let cfg_res = eval_str(&mut tab, &cfg_script);
        let noncfg_res = eval_str(&mut tab, &noncfg_script);
        assert_eq!(cfg_res, format!("reassigned:{val}"), "iter {i}");
        assert_eq!(noncfg_res, format!("preserved:{val}"), "iter {i}");
        assert_ne!(cfg_res, noncfg_res, "counterfactual collapsed at iter {i}");
    }
}

#[test]
fn configurable_non_writable_and_non_enumerable_flags_cleared() {
    let mut tab = new_tab();
    let nw_res = eval_str(
        &mut tab,
        r#"(() => {
            const e = {};
            Object.defineProperty(e, "p", { value: 1, writable: false, enumerable: true, configurable: true });
            e.p = 2;
            const before = e.p;
            const ok = delete e.p;
            e.p = 2;
            const after = e.p;
            const d = Object.getOwnPropertyDescriptor(e, "p");
            if (before !== 1) return "before:" + before;
            if (ok !== true) return "del-false";
            if (after !== 2) return "after:" + after;
            if (!d || d.value !== 2 || d.writable !== true || d.enumerable !== true || d.configurable !== true) {
                return "bad-desc";
            }
            return before + "->" + after;
        })()"#,
    );
    assert_eq!(nw_res, "1->2");

    let ne_res = eval_str(
        &mut tab,
        r#"(() => {
            const e = {};
            Object.defineProperty(e, "h", { value: 1, writable: true, enumerable: false, configurable: true });
            const keysBefore = Object.keys(e).join(",");
            const ok = delete e.h;
            e.h = 2;
            const keysAfter = Object.keys(e).join(",");
            const d = Object.getOwnPropertyDescriptor(e, "h");
            if (keysBefore !== "") return "keys-before:" + keysBefore;
            if (ok !== true) return "del-false";
            if (keysAfter !== "h") return "keys-after:" + keysAfter;
            if (!d || d.value !== 2 || d.writable !== true || d.enumerable !== true || d.configurable !== true) {
                return "bad-desc";
            }
            return "ok";
        })()"#,
    );
    assert_eq!(ne_res, "ok");

    let fast_set_res = eval_str(
        &mut tab,
        r#"(() => {
            const e = {};
            Object.defineProperty(e, "a", { value: 1, writable: false, configurable: true });
            Object.defineProperty(e, "b", { value: 9, writable: false, configurable: false });
            const delA = delete e.a;
            const delB = delete e.b;
            e.a = 10;
            e.b = 20;
            if (delA !== true) return "delA-false";
            if (delB !== false) return "delB-true";
            if (e.a !== 10) return "a:" + e.a;
            if (e.b !== 9) return "b:" + e.b;
            const da = Object.getOwnPropertyDescriptor(e, "a");
            const db = Object.getOwnPropertyDescriptor(e, "b");
            if (!da || da.writable !== true || da.enumerable !== true || da.configurable !== true) return "da";
            if (!db || db.writable !== false || db.configurable !== false) return "db";
            return "ok";
        })()"#,
    );
    assert_eq!(fast_set_res, "ok");
}

#[test]
fn reflect_delete_property_matches_delete_operator() {
    let mut rng = 0x9E37_79B9_1234_5678u64;
    let mut tab = new_tab();
    for i in 0..8 {
        let seed = (splitmix64(&mut rng) & 0xFFFF_FFFF) as u32;
        let script = format!(
            r#"(() => {{
                const k = "rp_{i}_{seed}";
                const e1 = {{}};
                const e2 = {{}};
                const val = "v_{seed}";
                Object.defineProperty(e1, k, {{ get() {{ return val; }}, enumerable: true, configurable: true }});
                Object.defineProperty(e2, k, {{ get() {{ return val; }}, enumerable: true, configurable: true }});
                const ok1 = delete e1[k];
                const ok2 = Reflect.deleteProperty(e2, k);
                e1[k] = val;
                e2[k] = val;
                if (ok1 !== true || ok2 !== true) return "ok-mismatch:" + ok1 + "," + ok2;
                if (e1[k] !== val || e2[k] !== val) return "val-mismatch:" + e1[k] + "," + e2[k];
                const d1 = Object.getOwnPropertyDescriptor(e1, k);
                const d2 = Object.getOwnPropertyDescriptor(e2, k);
                if (!d1 || !d2) return "desc-missing";
                if (d1.writable !== d2.writable || d1.enumerable !== d2.enumerable || d1.configurable !== d2.configurable) {{
                    return "desc-mismatch";
                }}
                if (!d2.writable || !d2.enumerable || !d2.configurable) return "flags-stuck";

                const nc = {{}};
                Object.defineProperty(nc, k, {{ value: 7, writable: false, configurable: false }});
                const okNc = Reflect.deleteProperty(nc, k);
                nc[k] = 99;
                if (okNc !== false || nc[k] !== 7) return "nc-broken:" + okNc + "," + nc[k];

                const dg = {{}};
                dg.__defineGetter__(k, function() {{ return val; }});
                const okDg = Reflect.deleteProperty(dg, k);
                if (okDg !== true || (k in dg)) return "dg-not-deleted";
                dg[k] = "after";
                if (dg[k] !== "after") return "dg-after:" + dg[k];
                return "ok";
            }})()"#
        );
        assert_eq!(eval_str(&mut tab, &script), "ok", "iter {i}");
    }
}
