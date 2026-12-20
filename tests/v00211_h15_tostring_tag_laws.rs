//! H15-TOSTRING laws: cold-VM `@@toStringTag` commutativity and `Function.prototype.toString`
//! structural headers for user closures, arrows, async arrows, generators, natives, and WebIDL
//! accessors.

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
        "https://wpt.test/h15-tostring-tag.html",
        "<!doctype html><html><body>ok</body></html>",
        "",
        pol.clone(),
    )
    .expect("load base html");
    tab.vm_mut().policy = pol;
    tab
}

fn eval_str(tab: &mut BrowserTab, src: &str) -> String {
    match tab.eval_zerojs(src) {
        Ok(JsVal::Str(s)) => s,
        other => panic!("expected string from `{src}`, got {other:?}"),
    }
}

#[test]
fn cold_vs_warm_tostringtag_commutativity_builtins() {
    let cases = [
        ("Reflect.toString()", "[object Reflect]"),
        ("Object.prototype.toString.call(Reflect)", "[object Reflect]"),
        ("Object.prototype.toString.call(Math)", "[object Math]"),
        ("Object.prototype.toString.call(JSON)", "[object JSON]"),
        ("Object.prototype.toString.call(new Map())", "[object Map]"),
        ("Object.prototype.toString.call(new Set())", "[object Set]"),
        (
            "Object.prototype.toString.call(Promise.resolve(1))",
            "[object Promise]",
        ),
        (
            "Object.prototype.toString.call(new Uint8Array(4))",
            "[object Uint8Array]",
        ),
    ];

    for (expr, expected) in cases {
        let mut cold = new_tab();
        assert!(
            !cold.vm_mut().well_known_syms.contains_key("toStringTag"),
            "cold VM must not pre-populate toStringTag before first eval"
        );
        let cold_out = eval_str(&mut cold, expr);
        let plain_cold = eval_str(&mut cold, "Object.prototype.toString.call({})");

        let mut warm = new_tab();
        let _ = eval_str(&mut warm, "typeof Symbol.toStringTag");
        assert!(
            warm.vm_mut().well_known_syms.contains_key("toStringTag"),
            "warm VM must have toStringTag materialized"
        );
        let warm_out = eval_str(&mut warm, expr);

        assert_eq!(cold_out, expected, "cold mismatch for {expr}");
        assert_eq!(cold_out, warm_out, "cold vs warm non-commutativity for {expr}");
        assert_ne!(cold_out, plain_cold, "must differ from plain object for {expr}");
        assert_eq!(plain_cold, "[object Object]");
    }
}

#[test]
fn custom_tostringtag_splitmix64_counterfactual() {
    let mut rng = 0x51A7_C0DE_2026_1220u64;
    let mut tab = new_tab();
    let plain = eval_str(&mut tab, "Object.prototype.toString.call({})");
    assert_eq!(plain, "[object Object]");

    for _ in 0..32 {
        let seed = splitmix64(&mut rng) & 0xFFFF_FFFF;
        let script = format!(
            "(() => {{ const o = {{ [Symbol.toStringTag]: 'Tag_{seed}' }}; \
             return Object.prototype.toString.call(o); }})()"
        );
        let out = eval_str(&mut tab, &script);
        let expected = format!("[object Tag_{seed}]");
        assert_eq!(out, expected);
        assert_ne!(out, plain);
    }
}

#[test]
fn format_fn_to_string_structural_headers_and_native_separation() {
    let mut rng = 0xA11C_E026_1500_0001u64;
    let seed = rng ^ splitmix64(&mut rng);
    let k = (seed % 89) + 11;

    let mut tab = new_tab();
    let top_add = eval_str(
        &mut tab,
        &format!("function add(a, b) {{ return a + b + {k}; }} add.toString()"),
    );
    let arrow = eval_str(&mut tab, &format!("const arr = (x) => x + {k}; arr.toString()"));
    let async_arrow = eval_str(
        &mut tab,
        &format!("const aa = async (x) => x + {k}; aa.toString()"),
    );
    let gen_fn = eval_str(
        &mut tab,
        &format!("function* gen() {{ yield {k}; }} gen.toString()"),
    );
    let async_fn = eval_str(
        &mut tab,
        &format!("async function af() {{ return {k}; }} af.toString()"),
    );
    let async_gen = eval_str(
        &mut tab,
        &format!("async function* ag() {{ yield {k}; }} ag.toString()"),
    );
    let native_is_array = eval_str(&mut tab, "Array.isArray.toString()");
    let win_getter = eval_str(
        &mut tab,
        "Object.getOwnPropertyDescriptor(globalThis, 'window').get.toString()",
    );
    let proto_user_arrow = eval_str(
        &mut tab,
        &format!(
            "(() => {{ const g = () => {k}; g.toString = () => 'ov_{k}'; \
             const ov = g.toString(); const ok = delete g.toString; \
             return ov + '|' + ok + '|' + g.toString(); }})()"
        ),
    );
    let anon_fn = eval_str(
        &mut tab,
        &format!("const f = function() {{ return {k}; }}; Function.prototype.toString.call(f)"),
    );

    assert!(top_add.contains("function add"), "top_add={top_add}");
    assert_eq!(arrow, "() => {}");
    assert!(arrow.contains("=>"), "arrow={arrow}");
    assert_eq!(async_arrow, "async () => {}");
    assert!(
        async_arrow.contains("async") && async_arrow.contains("=>"),
        "async_arrow={async_arrow}"
    );
    assert!(gen_fn.contains("function*"), "gen_fn={gen_fn}");
    assert!(async_fn.contains("async function"), "async_fn={async_fn}");
    assert!(async_gen.contains("async function*"), "async_gen={async_gen}");
    assert!(
        native_is_array.contains("[native code]"),
        "native_is_array={native_is_array}"
    );
    assert!(win_getter.contains("[native code]"), "win_getter={win_getter}");
    assert_ne!(win_getter, top_add);
    assert_ne!(win_getter, anon_fn);
    assert!(anon_fn.contains("function"), "anon_fn={anon_fn}");
    assert!(!anon_fn.contains("[native code]"), "anon_fn={anon_fn}");

    let local_named = eval_str(
        &mut tab,
        &format!(
            "(() => {{ \
               function localAdd(a, b) {{ return a + b + {k}; }} \
               const nfe = function innerExpr() {{ return {k}; }}; \
               function* localGen() {{ yield {k}; }} \
               async function localAsync() {{ return {k}; }} \
               return [localAdd.toString(), nfe.toString(), localGen.toString(), localAsync.toString()].join('|'); \
             }})()"
        ),
    );
    let lp: Vec<&str> = local_named.split('|').collect();
    assert_eq!(lp.len(), 4, "local_named={local_named}");
    assert_eq!(lp[0], "function localAdd() {}");
    assert_eq!(lp[1], "function innerExpr() {}");
    assert_eq!(lp[2], "function* localGen() {}");
    assert_eq!(lp[3], "async function localAsync() {}");

    let parts: Vec<&str> = proto_user_arrow.split('|').collect();
    assert_eq!(parts.len(), 3, "proto_user_arrow={proto_user_arrow}");
    assert_eq!(parts[0], format!("ov_{k}"));
    assert_eq!(parts[1], "true");
    assert!(parts[2].contains("=>"), "afterDel={}", parts[2]);
}
