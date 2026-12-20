//! H21-WIN-OBJPROTO laws: Window/globalThis/self/bare-global inheritance of
//! `Object.prototype` methods, exact MDX/Docusaurus `hasOwnProperty.call` pragma,
//! `[object Window]` tagging, identity sharing, shadowing, and security guards.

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
        "https://wpt.test/h21-win-objproto.html",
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
fn mdx_docusaurus_has_own_property_pragma_on_all_global_receivers() {
    let mut tab = new_tab();
    let res = eval_str(
        &mut tab,
        r#"
        function copyOwn(fn, src) {
            var out = {};
            for (var c in src) {
                if (fn.call(src, c)) out[c] = src[c];
            }
            return Object.keys(out).sort().join(",");
        }
        var proto = { inherited: "NO" };
        var t = Object.create(proto);
        t.alpha = 1;
        t.beta = 2;
        var a = copyOwn(hasOwnProperty, t);
        var b = copyOwn(window.hasOwnProperty, t);
        var c = copyOwn(globalThis.hasOwnProperty, t);
        var d = copyOwn(self.hasOwnProperty, t);
        var allKeys = [];
        for (var k in t) allKeys.push(k);
        var raw = allKeys.sort().join(",");
        var eqDirect = hasOwnProperty.call({ a: 1 }, "a") && !hasOwnProperty.call({ a: 1 }, "b");
        [a, b, c, d, raw, String(eqDirect)].join("|")
        "#,
    );
    let parts: Vec<&str> = res.split('|').collect();
    assert_eq!(parts.len(), 6, "unexpected output: {res}");
    assert_eq!(parts[0], "alpha,beta");
    assert_eq!(parts[1], "alpha,beta");
    assert_eq!(parts[2], "alpha,beta");
    assert_eq!(parts[3], "alpha,beta");
    assert_ne!(parts[0], parts[4], "hasOwnProperty must exclude inherited key");
    assert_eq!(parts[4], "alpha,beta,inherited");
    assert_eq!(parts[5], "true");
}

#[test]
fn full_object_prototype_method_family_and_identity() {
    let mut tab = new_tab();
    let cold_tag = eval_str(
        &mut tab,
        "[window.toString(), globalThis.toString(), Object.prototype.toString.call(window)].join('|')",
    );
    assert_eq!(
        cold_tag,
        "[object Window]|[object Window]|[object Window]"
    );

    let methods = [
        "hasOwnProperty",
        "toString",
        "valueOf",
        "isPrototypeOf",
        "propertyIsEnumerable",
        "__defineGetter__",
        "__defineSetter__",
        "__lookupGetter__",
        "__lookupSetter__",
    ];
    for m in methods {
        let src = format!(
            "[typeof {m}, typeof window.{m}, typeof globalThis.{m}, typeof self.{m}, \
             {m} === window.{m}, window.{m} === globalThis.{m}, self.{m} === window.{m}, \
             window.{m} === Object.prototype.{m}].join('|')"
        );
        let got = eval_str(&mut tab, &src);
        assert_eq!(
            got, "function|function|function|function|true|true|true|true",
            "method {m} mismatch: {got}"
        );
    }

    let loc_check = eval_str(
        &mut tab,
        "[typeof toLocaleString, typeof window.toLocaleString, typeof globalThis.toLocaleString, \
         typeof self.toLocaleString, toLocaleString === window.toLocaleString, \
         window.toLocaleString === globalThis.toLocaleString, \
         self.toLocaleString === window.toLocaleString, \
         window.toLocaleString === Object.prototype.toLocaleString, \
         window.toLocaleString(), \
         ({}).toLocaleString(), \
         ({ toString: function () { return 'custom'; } }).toLocaleString(), \
         toLocaleString.call(1234567), \
         (1234567).toLocaleString(), \
         Object.prototype.toLocaleString.call(1234567, 16), \
         toLocaleString === toString].join('|')",
    );
    assert_eq!(
        loc_check,
        "function|function|function|function|true|true|true|true|[object Window]|[object Object]|custom|1234567|1,234,567|1234567|false"
    );
    let loc_parts: Vec<&str> = loc_check.split('|').collect();
    assert_ne!(loc_parts[9], loc_parts[10], "custom toString must override default tag");
    assert_ne!(loc_parts[11], loc_parts[12], "Object.prototype.toLocaleString must not add locale commas");
    let loc_throws = eval_str(
        &mut tab,
        r#"
        function catchesTypeError(fn) {
            try { fn(); return "no-throw"; }
            catch (e) { return e instanceof TypeError ? "TypeError" : String(e); }
        }
        [
            catchesTypeError(function () { Object.prototype.toLocaleString.call(null); }),
            catchesTypeError(function () { Object.prototype.toLocaleString.call(undefined); }),
            catchesTypeError(function () { ({ toString: 42 }).toLocaleString(); }),
            catchesTypeError(function () { Object.create(null).toLocaleString(); })
        ].join("|")
        "#,
    );
    assert_eq!(loc_throws, "TypeError|TypeError|TypeError|TypeError");

    let semantics = eval_str(
        &mut tab,
        r#"
        var proto = { p: 1 };
        var child = Object.create(proto);
        child.own = 2;
        var boxed = { v: 10 };
        var acc = {};
        __defineGetter__.call(acc, "g", function () { return 42; });
        var hasGetter = typeof __lookupGetter__.call(acc, "g") === "function";
        var setHit = 0;
        __defineSetter__.call(acc, "s", function (x) { setHit = x; });
        acc.s = 99;
        var hasSetter = typeof __lookupSetter__.call(acc, "s") === "function";
        [
            toString.call(null),
            toString.call({ a: 1 }),
            String(valueOf.call(boxed) === boxed),
            String(isPrototypeOf.call(proto, child)),
            String(isPrototypeOf.call(child, proto)),
            String(propertyIsEnumerable.call(child, "own")),
            String(propertyIsEnumerable.call(child, "toString")),
            String(hasGetter),
            String(acc.g),
            String(hasSetter),
            String(setHit)
        ].join("|")
        "#,
    );
    assert_eq!(
        semantics,
        "[object Null]|[object Object]|true|true|false|true|false|true|42|true|99"
    );
}

#[test]
fn shadowing_missing_global_and_policy_guards() {
    let mut let_tab = new_tab();
    let let_shadow = eval_str(
        &mut let_tab,
        r#"
        var beforeType = typeof hasOwnProperty;
        let hasOwnProperty = 7;
        [beforeType, typeof hasOwnProperty, String(hasOwnProperty)].join("|")
        "#,
    );
    assert_eq!(let_shadow, "function|number|7");
    assert_ne!(let_shadow, "function|function|7");

    let mut var_tab = new_tab();
    let var_shadow = eval_str(
        &mut var_tab,
        r#"
        var hasOwnProperty = 42;
        [String(hasOwnProperty), String(window.hasOwnProperty), String(globalThis.hasOwnProperty)].join("|")
        "#,
    );
    assert_eq!(var_shadow, "42|42|42");

    let mut fn_tab = new_tab();
    let fn_shadow = eval_str(
        &mut fn_tab,
        r#"
        function hasOwnProperty() { return 99; }
        [String(hasOwnProperty()), String(window.hasOwnProperty())].join("|")
        "#,
    );
    assert_eq!(fn_shadow, "99|99");

    let mut win_tab = new_tab();
    let win_shadow = eval_str(
        &mut win_tab,
        r#"
        var orig = window.hasOwnProperty;
        window.hasOwnProperty = function () { return 7; };
        [String(orig !== window.hasOwnProperty), String(hasOwnProperty()), String(globalThis.hasOwnProperty())].join("|")
        "#,
    );
    assert_eq!(win_shadow, "true|7|7");

    let mut miss_tab = new_tab();
    let miss_typeof = eval_str(
        &mut miss_tab,
        "[typeof noSuchGlobalXYZ, String(window.noSuchGlobalXYZ === undefined)].join('|')",
    );
    assert_eq!(miss_typeof, "undefined|true");
    let miss_err = miss_tab.eval_zerojs("noSuchGlobalXYZ");
    assert!(
        miss_err.is_err(),
        "missing bare global must still throw ReferenceError, got {miss_err:?}"
    );
    let err_msg = format!("{miss_err:?}");
    assert!(
        err_msg.contains("ReferenceError") || err_msg.contains("not defined"),
        "expected ReferenceError, got {err_msg}"
    );
    assert_ne!(miss_typeof, "function|false");

    let mut guard_tab = new_tab();
    let tamper_err = guard_tab.eval_zerojs("window.__defineGetter__('pwn', function() { return 1; })");
    assert!(
        tamper_err.is_err(),
        "window.__defineGetter__ mutation must be blocked, got {tamper_err:?}"
    );
    let proto_tamper = guard_tab.eval_zerojs("Object.prototype.hasOwnProperty = 1;");
    assert!(
        proto_tamper.is_err(),
        "Object.prototype mutation must be blocked, got {proto_tamper:?}"
    );
}

#[test]
fn splitmix64_counterfactual_own_vs_inherited_keys() {
    let mut tab = new_tab();
    let mut rng = 0x51A7_F00D_2026_0021u64;
    for round in 0..32 {
        let own_key = format!("k_{:08x}", (splitmix64(&mut rng) & 0xFFFF_FFFF) as u32);
        let inh_key = format!("p_{:08x}", (splitmix64(&mut rng) & 0xFFFF_FFFF) as u32);
        let miss_key = format!("m_{:08x}", (splitmix64(&mut rng) & 0xFFFF_FFFF) as u32);
        let src = format!(
            "(function() {{ \
                var base = {{ {inh_key}: {round} }}; \
                var obj = Object.create(base); \
                obj.{own_key} = {round} + 1; \
                return [ \
                    String(hasOwnProperty.call(obj, '{own_key}')), \
                    String(hasOwnProperty.call(obj, '{inh_key}')), \
                    String(hasOwnProperty.call(obj, '{miss_key}')), \
                    String(propertyIsEnumerable.call(obj, '{own_key}')), \
                    String(propertyIsEnumerable.call(obj, '{inh_key}')), \
                    String(window.hasOwnProperty.call(obj, '{own_key}')), \
                    String(globalThis.hasOwnProperty.call(obj, '{inh_key}')) \
                ].join('|'); \
            }})()"
        );
        let got = eval_str(&mut tab, &src);
        assert_eq!(got, "true|false|false|true|false|true|false", "round {round}");
        assert_ne!(
            eval_str(&mut tab, &format!("String(hasOwnProperty.call({{ {own_key}: 1 }}, '{own_key}'))")),
            eval_str(&mut tab, &format!("String(hasOwnProperty.call({{ {own_key}: 1 }}, '{inh_key}'))")),
        );
    }
}

#[test]
fn reentry_open_upvalue_accessor_sync_laws() {
    let mut tab = new_tab();

    let setter_wb = eval_str(
        &mut tab,
        r#"
        (function () {
            var acc = {};
            var gotInline = 0;
            var gotNamed = 0;
            var dpGot = 0;
            acc.__defineSetter__("a", function (v) { gotInline = v; });
            function setNamed(v) { gotNamed = v; }
            acc.__defineSetter__("b", setNamed);
            Object.defineProperty(acc, "u", {
                set: function (v) { dpGot = v; },
                configurable: true
            });
            acc.a = 91;
            acc.b = 92;
            acc.u = 93;
            return [String(gotInline), String(gotNamed), String(dpGot)].join("|");
        })()
        "#,
    );
    assert_eq!(setter_wb, "91|92|93");
    assert_ne!(setter_wb, "0|0|0");

    let getter_fresh = eval_str(
        &mut tab,
        r#"
        (function () {
            var acc = {};
            var dpGot = 0;
            Object.defineProperty(acc, "g", {
                get: function () { return dpGot; },
                configurable: true
            });
            dpGot = 42;
            var read1 = acc.g;
            dpGot = 77;
            var read2 = acc.g;
            return [String(read1), String(read2)].join("|");
        })()
        "#,
    );
    assert_eq!(getter_fresh, "42|77");
    assert_ne!(getter_fresh, "0|0");

    let setter_throw = eval_str(
        &mut tab,
        r#"
        (function () {
            var acc = {};
            var dpGot = 0;
            var caught = false;
            Object.defineProperty(acc, "u", {
                set: function (v) { dpGot = v; throw new Error("boom"); },
                configurable: true
            });
            try {
                acc.u = 93;
            } catch (e) {
                caught = true;
            }
            return [String(caught), String(dpGot)].join("|");
        })()
        "#,
    );
    assert_eq!(setter_throw, "true|93");
    assert_ne!(setter_throw, "true|0");

    let mut rng = 0x9192_9394_4242_0021u64;
    for round in 0..8 {
        let v1 = ((splitmix64(&mut rng) % 800) + 100) as i64;
        let v2 = ((splitmix64(&mut rng) % 800) + 100) as i64;
        let src = format!(
            "(function () {{ \
                var o = {{}}; \
                var x = 0; \
                Object.defineProperty(o, 'p', {{ \
                    get: function () {{ return x; }}, \
                    set: function (v) {{ x = v; }}, \
                    configurable: true \
                }}); \
                o.p = {v1}; \
                var r1 = x; \
                x = {v2}; \
                var r2 = o.p; \
                return String(r1) + '|' + String(r2); \
            }})()"
        );
        let got = eval_str(&mut tab, &src);
        assert_eq!(got, format!("{v1}|{v2}"), "round {round}");
        assert_ne!(got, "0|0", "round {round}");
    }
}
