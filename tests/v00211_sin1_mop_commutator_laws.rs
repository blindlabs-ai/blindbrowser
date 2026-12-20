//! SSOT Meta-Object Protocol (MOP) commutator & brand-checked getter counterfactual laws
//! (`sin1-mop-ssot-he1`, Cone O1):
//! - `Object.hasOwn(o, k) === (Object.getOwnPropertyDescriptor(o, k) !== undefined)`
//! - `Object.hasOwn(o, k) => (k in o)`
//! - `(k in o) === Reflect.has(o, k)`
//! - `"prototype" in (() => {}) === false`
//! - `"eval" in window` traps `JsTrap::DynamicCodeForbidden` (Policy A)
//! - Brand-checked getter parity on `Map`, `Set`, `ArrayBuffer`, `DataView`, and `RegExp`
//!   (including canonical 8-flag `(d,g,i,m,s,u,v,y)` ordering on `RegExp.prototype.flags`).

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
fn mop_has_own_desc_in_reflect_commutator_counterfactual_laws() {
    let mut rng = 0x51A1_C0AA_1747_0001u64;
    let salt_a = ((splitmix64(&mut rng) & 0x0FFF) | 17) as i64;
    let salt_b = ((splitmix64(&mut rng) & 0x0FFF) | 17) as i64 + 41;
    assert_ne!(salt_a, salt_b);

    let run = |salt: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            const arrow = (x) => x + {salt};
            const regularFn = function(x) {{ return x + {salt}; }};
            const asyncFn = async function(x) {{ return x + {salt}; }};
            const missingKey = "missing_{salt}";
            const plainObj = {{ ["k_{salt}"]: {salt} }};
            const re = new RegExp("ab_{salt}", "gim");
            const ab = new ArrayBuffer(16);
            const dv = new DataView(ab, 4, 8);
            const map = new Map([["a", {salt}]]);
            const set = new Set([{salt}, {salt} + 1]);
            const targets = [
                ["Object.prototype", Object.prototype, ["toString", "hasOwnProperty", "constructor", missingKey]],
                ["Array.prototype", Array.prototype, ["map", "slice", "constructor", missingKey]],
                ["String.prototype", String.prototype, ["slice", "trim", "constructor", missingKey]],
                ["Map.prototype", Map.prototype, ["get", "set", "size", "constructor", missingKey]],
                ["Set.prototype", Set.prototype, ["add", "has", "size", "constructor", missingKey]],
                ["RegExp.prototype", RegExp.prototype, ["source", "flags", "global", "ignoreCase", "multiline", "dotAll", "sticky", "unicode", "test", "exec", "constructor", missingKey]],
                ["ArrayBuffer.prototype", ArrayBuffer.prototype, ["byteLength", "slice", "constructor", missingKey]],
                ["DataView.prototype", DataView.prototype, ["buffer", "byteLength", "byteOffset", "getUint8", "constructor", missingKey]],
                ["Int32Array.prototype", Int32Array.prototype, ["constructor", "slice", missingKey]],
                ["WeakMap.prototype", WeakMap.prototype, ["get", "set", Symbol.toStringTag, missingKey]],
                ["WeakSet.prototype", WeakSet.prototype, ["add", "has", Symbol.toStringTag, missingKey]],
                ["WeakRef.prototype", WeakRef.prototype, ["deref", Symbol.toStringTag, missingKey]],
                ["Symbol.prototype", Symbol.prototype, ["description", "toString", "constructor", missingKey]],
                ["Math", Math, ["abs", "PI", "toString", "constructor", missingKey]],
                ["JSON", JSON, ["parse", "stringify", "toString", "constructor", missingKey]],
                ["Reflect", Reflect, ["has", "get", "toString", "constructor", missingKey]],
                ["arrow", arrow, ["prototype", "name", "length", "call", missingKey]],
                ["regularFn", regularFn, ["prototype", "name", "length", "call", missingKey]],
                ["asyncFn", asyncFn, ["prototype", "name", "length", "call", missingKey]],
                ["plainObj", plainObj, ["k_{salt}", "toString", missingKey]],
                ["re", re, ["source", "flags", "global", "lastIndex", missingKey]],
                ["ab", ab, ["byteLength", missingKey]],
                ["dv", dv, ["buffer", "byteLength", "byteOffset", missingKey]],
                ["map", map, ["size", "get", missingKey]],
                ["set", set, ["size", "has", missingKey]],
            ];
            let failures = [];
            let checked = 0;
            for (let i = 0; i < targets.length; i++) {{
                const label = targets[i][0];
                const obj = targets[i][1];
                const keys = targets[i][2];
                for (let j = 0; j < keys.length; j++) {{
                    const k = keys[j];
                    const own = Object.hasOwn(obj, k);
                    const hasDesc = Object.getOwnPropertyDescriptor(obj, k) !== undefined;
                    const inRes = k in obj;
                    const rhRes = Reflect.has(obj, k);
                    checked++;
                    if (own !== hasDesc) {{
                        failures.push(label + ":" + String(k) + ":own=" + own + ":desc=" + hasDesc);
                    }}
                    if (own && !inRes) {{
                        failures.push(label + ":" + String(k) + ":own_not_in");
                    }}
                    if (inRes !== rhRes) {{
                        failures.push(label + ":" + String(k) + ":in=" + inRes + ":rh=" + rhRes);
                    }}
                }}
            }}
            const checks = [
                ("prototype" in arrow) === false,
                ("prototype" in regularFn) === true,
                ("prototype" in asyncFn) === false,
                ("toString" in Math) === true,
                ("toString" in JSON) === true,
                ("toString" in Reflect) === true,
                Object.hasOwn(RegExp.prototype, "flags") === true,
                Object.hasOwn(ArrayBuffer.prototype, "byteLength") === true,
                Object.hasOwn(DataView.prototype, "byteOffset") === true,
                Object.hasOwn(WeakMap.prototype, Symbol.toStringTag) === true,
                Object.hasOwn(WeakSet.prototype, Symbol.toStringTag) === true,
                Object.hasOwn(Int32Array.prototype, "slice") === false,
                Object.hasOwn(Int32Array.prototype, "constructor") === true,
            ];
            JSON.stringify({{ salt: {salt}, checked, failures, checks }});
            "#
        );
        let w = vm.eval_ts(&src).expect("eval mop commutator laws");
        vm.format_word(w)
    };

    let r1 = run(salt_a);
    let r2 = run(salt_b);
    assert_ne!(r1, r2, "counterfactual salts must produce distinct outputs");
    for (salt, raw) in [(salt_a, &r1), (salt_b, &r2)] {
        assert!(
            raw.contains("\"failures\":[]"),
            "MOP commutator violation for salt {salt}: {raw}"
        );
        assert!(
            raw.contains("\"checks\":[true,true,true,true,true,true,true,true,true,true,true,true,true]"),
            "MOP invariant check failed for salt {salt}: {raw}"
        );
    }
}

#[test]
fn eval_in_window_traps_dynamic_code_forbidden_and_window_host_props() {
    let mut vm = new_browser_vm();
    let err = vm.eval_ts(r#""eval" in window"#).unwrap_err();
    assert_eq!(err, JsTrap::DynamicCodeForbidden);

    let mut rng = 0x51A1_BEEF_9900_0002u64;
    let a = ((splitmix64(&mut rng) & 0x03FF) | 5) as i64;
    let b = ((splitmix64(&mut rng) & 0x03FF) | 5) as i64 + 19;
    let check_window = |salt: i64| -> String {
        let mut vm2 = new_browser_vm();
        let src = format!(
            r#"JSON.stringify([
                "document" in window,
                Reflect.has(window, "document"),
                Object.hasOwn(window, "document"),
                "location" in window,
                "window" in window,
                "missing_{salt}" in window,
                {salt}
            ])"#
        );
        let w = vm2.eval_ts(&src).expect("window host prop parity");
        vm2.format_word(w)
    };
    let w1 = check_window(a);
    let w2 = check_window(b);
    assert_eq!(w1, format!("[true,true,true,true,true,false,{a}]"));
    assert_eq!(w2, format!("[true,true,true,true,true,false,{b}]"));
}

#[test]
fn brand_checked_getters_and_regexp_canonical_flags_counterfactual_laws() {
    let mut rng = 0x51A1_F1A6_55AA_0003u64;
    let len_a = 8 + ((splitmix64(&mut rng) & 0x07) as i64) * 4;
    let len_b = 8 + ((splitmix64(&mut rng) & 0x07) as i64) * 4 + 16;
    assert_ne!(len_a, len_b);

    let run = |buf_len: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            function catchName(fn) {{
                try {{ fn(); return "NO_THROW"; }}
                catch (e) {{ return e && e.name ? String(e.name) : String(e); }}
            }}
            const reSource = Object.getOwnPropertyDescriptor(RegExp.prototype, "source").get;
            const reFlags = Object.getOwnPropertyDescriptor(RegExp.prototype, "flags").get;
            const reGlobal = Object.getOwnPropertyDescriptor(RegExp.prototype, "global").get;
            const abLen = Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, "byteLength").get;
            const dvBuf = Object.getOwnPropertyDescriptor(DataView.prototype, "buffer").get;
            const dvLen = Object.getOwnPropertyDescriptor(DataView.prototype, "byteLength").get;
            const dvOff = Object.getOwnPropertyDescriptor(DataView.prototype, "byteOffset").get;
            const mapSize = Object.getOwnPropertyDescriptor(Map.prototype, "size").get;
            const setSize = Object.getOwnPropertyDescriptor(Set.prototype, "size").get;

            const ab = new ArrayBuffer({buf_len});
            const dv = new DataView(ab, 4, {buf_len} - 4);
            const map = new Map([["x", 1], ["y", 2]]);
            const set = new Set([1, 2, 3]);
            const re = new RegExp("xyz", "ymig");

            const flagBagAll = {{
                sticky: true, unicodeSets: true, unicode: true, dotAll: true,
                multiline: true, ignoreCase: true, global: true, hasIndices: true
            }};
            const flagBagSub = {{ sticky: 1, hasIndices: 1, unicodeSets: 1, global: 1 }};

            JSON.stringify([
                reSource.call(RegExp.prototype),
                reFlags.call(RegExp.prototype),
                reFlags.call({{}}),
                reFlags.call(flagBagAll),
                reFlags.call(flagBagSub),
                catchName(() => reFlags.call(42)),
                catchName(() => reFlags.call(null)),
                catchName(() => reSource.call({{}})),
                reSource.call(re),
                catchName(() => reGlobal.call({{}})),
                reGlobal.call(re),
                abLen.call(ab),
                catchName(() => abLen.call({{}})),
                dvBuf.call(dv) === ab,
                dvLen.call(dv),
                dvOff.call(dv),
                catchName(() => dvLen.call({{}})),
                catchName(() => dvOff.call({{}})),
                catchName(() => dvBuf.call({{}})),
                mapSize.call(map),
                catchName(() => mapSize.call({{}})),
                setSize.call(set),
                catchName(() => setSize.call({{}})),
            ]);
            "#
        );
        let w = vm.eval_ts(&src).expect("brand checked getters law");
        vm.format_word(w)
    };

    let r1 = run(len_a);
    let r2 = run(len_b);
    assert_ne!(r1, r2);
    let expected = |buf_len: i64| {
        format!(
            r#"["(?:)","","","dgimsuvy","dgvy","TypeError","TypeError","TypeError","xyz","TypeError",true,{buf_len},"TypeError",true,{},4,"TypeError","TypeError","TypeError",2,"TypeError",3,"TypeError"]"#,
            buf_len - 4
        )
    };
    assert_eq!(r1, expected(len_a));
    assert_eq!(r2, expected(len_b));
}
