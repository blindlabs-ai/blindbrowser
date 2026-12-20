//! ECMA-262 Proxy trap Symbol-key preservation laws across all 6
//! key-receiving traps (`get`, `set`, `has`, `deleteProperty`,
//! `getOwnPropertyDescriptor`, `defineProperty`) via direct syntax,
//! `Object.*`, and `Reflect.*` (`H19` Lane 2, Immer/Redux cure).

use blindbrowser::reg_vm::RegVm;
use blindbrowser::zero_js_ast::JsPolicy;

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
fn immer_proxy_revocable_symbol_for_repro_law() {
    let mut rng = 0x19_0002_5EED_0001u64;
    let a = ((splitmix64(&mut rng) & 0x0FFF) | 10) as i64;
    let b = ((splitmix64(&mut rng) & 0x0FFF) | 10) as i64 + 37;
    assert_ne!(a, b);

    let run = |val: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            "use strict";
            const s = Symbol.for("immer-state");
            const st = {{ type_: 1, base_: [{val}, {val} + 1], revoked_: false }};
            const {{ proxy, revoke }} = Proxy.revocable([st], {{
                get(t, k) {{ return k === s ? t[0] : t[0].base_[k]; }},
            }});
            const got = proxy[s];
            const first = proxy[0];
            const out = JSON.stringify([got.type_, got === st, typeof got, first]);
            st.revoke_ = revoke;
            if (got.type_ === 0 || got.type_ === 1) {{ got.revoke_(); }} else {{ got.revoked_ = true; }}
            let post_revoked_threw = false;
            try {{ void proxy[s]; }} catch (e) {{
                const msg = String(e);
                post_revoked_threw = (e instanceof TypeError) && msg.includes("TypeError") && msg.includes("revoked");
            }}
            const isTypeErr = (fn) => {{
                try {{ fn(); return false; }} catch (e) {{ return e instanceof TypeError; }}
            }};
            const all_type_err = [
                isTypeErr(() => {{ void proxy[s]; }}),
                isTypeErr(() => Object.defineProperty(proxy, s, {{ value: 1 }})),
                isTypeErr(() => Object.keys(proxy)),
                isTypeErr(() => Object.getPrototypeOf(proxy)),
                isTypeErr(() => Reflect.ownKeys(proxy)),
                isTypeErr(() => Reflect.getPrototypeOf(proxy)),
                isTypeErr(() => new Proxy({{}}, {{ get: 123 }})[s]),
            ].every(Boolean);
            JSON.stringify([out, post_revoked_threw && all_type_err]);
            "#
        );
        let w = vm.eval_ts(&src).expect("eval immer proxy repro");
        vm.format_word(w)
    };

    let r1 = run(a);
    let r2 = run(b);
    let expected = |val: i64| format!(r#"["[1,true,\"object\",{val}]",true]"#);
    assert_eq!(r1, expected(a));
    assert_eq!(r2, expected(b));
    assert_ne!(r1, r2);
}

#[test]
fn all_six_proxy_traps_preserve_three_symbol_kinds_direct_and_reflect() {
    let mut vm = new_browser_vm();
    let src = r#"
        "use strict";
        function runCase(sym, label) {
            const seen = {};
            const target = {};
            const p = new Proxy(target, {
                get(t, k, r) { seen.get = [typeof k, k === sym]; return 11; },
                set(t, k, v, r) { seen.set = [typeof k, k === sym]; return true; },
                has(t, k) { seen.has = [typeof k, k === sym]; return true; },
                deleteProperty(t, k) { seen.del = [typeof k, k === sym]; return true; },
                getOwnPropertyDescriptor(t, k) {
                    seen.gopd = [typeof k, k === sym];
                    return { value: 1, writable: true, enumerable: true, configurable: true };
                },
                defineProperty(t, k, d) { seen.dp = [typeof k, k === sym]; return true; },
            });

            // Direct syntax + Object.*
            void p[sym];
            p[sym] = 1;
            void (sym in p);
            delete p[sym];
            Object.getOwnPropertyDescriptor(p, sym);
            Object.defineProperty(p, sym, { value: 2 });
            const direct = [seen.get, seen.set, seen.has, seen.del, seen.gopd, seen.dp];

            // Reflect.*
            const seenR = {};
            const pr = new Proxy(target, {
                get(t, k, r) { seenR.get = [typeof k, k === sym]; return 22; },
                set(t, k, v, r) { seenR.set = [typeof k, k === sym]; return true; },
                has(t, k) { seenR.has = [typeof k, k === sym]; return true; },
                deleteProperty(t, k) { seenR.del = [typeof k, k === sym]; return true; },
                getOwnPropertyDescriptor(t, k) {
                    seenR.gopd = [typeof k, k === sym];
                    return { value: 1, writable: true, enumerable: true, configurable: true };
                },
                defineProperty(t, k, d) { seenR.dp = [typeof k, k === sym]; return true; },
            });
            Reflect.get(pr, sym);
            Reflect.set(pr, sym, 3);
            Reflect.has(pr, sym);
            Reflect.deleteProperty(pr, sym);
            Reflect.getOwnPropertyDescriptor(pr, sym);
            Reflect.defineProperty(pr, sym, { value: 4 });
            const refl = [seenR.get, seenR.set, seenR.has, seenR.del, seenR.gopd, seenR.dp];

            // Plain-string counterfactual: label MUST be typeof "string" and k !== sym
            const seenS = {};
            const ps = new Proxy(target, {
                get(t, k, r) { seenS.get = [typeof k, k === sym]; return 33; },
                set(t, k, v, r) { seenS.set = [typeof k, k === sym]; return true; },
                has(t, k) { seenS.has = [typeof k, k === sym]; return true; },
                deleteProperty(t, k) { seenS.del = [typeof k, k === sym]; return true; },
                getOwnPropertyDescriptor(t, k) {
                    seenS.gopd = [typeof k, k === sym];
                    return { value: 1, writable: true, enumerable: true, configurable: true };
                },
                defineProperty(t, k, d) { seenS.dp = [typeof k, k === sym]; return true; },
            });
            void ps[label];
            ps[label] = 5;
            void (label in ps);
            delete ps[label];
            Object.getOwnPropertyDescriptor(ps, label);
            Object.defineProperty(ps, label, { value: 6 });
            const strCf = [seenS.get, seenS.set, seenS.has, seenS.del, seenS.gopd, seenS.dp];

            return { direct, refl, strCf };
        }

        const out = {
            symFor: runCase(Symbol.for("immer-state"), "immer-state"),
            localSym: runCase(Symbol("loc"), "loc"),
            iterSym: runCase(Symbol.iterator, "Symbol.iterator"),
            tagSym: runCase(Symbol.toStringTag, "Symbol.toStringTag"),
        };
        JSON.stringify(out);
    "#;
    let w = vm.eval_ts(src).expect("eval full 6x3x2 matrix");
    let got = vm.format_word(w);
    let sym_six = r#"[["symbol",true],["symbol",true],["symbol",true],["symbol",true],["symbol",true],["symbol",true]]"#;
    let str_six = r#"[["string",false],["string",false],["string",false],["string",false],["string",false],["string",false]]"#;
    let one_case = format!(r#"{{"direct":{sym_six},"refl":{sym_six},"strCf":{str_six}}}"#);
    let expected = format!(
        r#"{{"symFor":{one_case},"localSym":{one_case},"iterSym":{one_case},"tagSym":{one_case}}}"#
    );
    assert_eq!(got, expected);
    assert_ne!(sym_six, str_six);
}

#[test]
fn splitmix64_random_symbol_descriptions_vs_string_counterfactual() {
    let mut rng = 0x19_0002_CAFE_BABEu64;
    let mut prev_sym_res = String::new();
    let mut prev_str_res = String::new();

    for _ in 0..12 {
        let token = splitmix64(&mut rng);
        let desc = format!("k_{token:016x}");
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            "use strict";
            const sFor = Symbol.for("{desc}");
            const sLoc = Symbol("{desc}");
            const log = [];
            function probe(sym, key) {{
                const h = {{
                    get(t, k) {{ log.push("g:" + typeof k + ":" + (k === sym)); return 1; }},
                    set(t, k) {{ log.push("s:" + typeof k + ":" + (k === sym)); return true; }},
                    has(t, k) {{ log.push("h:" + typeof k + ":" + (k === sym)); return true; }},
                    deleteProperty(t, k) {{ log.push("d:" + typeof k + ":" + (k === sym)); return true; }},
                    getOwnPropertyDescriptor(t, k) {{
                        log.push("o:" + typeof k + ":" + (k === sym));
                        return {{ value: 1, writable: true, enumerable: true, configurable: true }};
                    }},
                    defineProperty(t, k) {{ log.push("p:" + typeof k + ":" + (k === sym)); return true; }},
                }};
                const p = new Proxy({{}}, h);
                void p[key];
                p[key] = 9;
                void (key in p);
                delete p[key];
                Reflect.getOwnPropertyDescriptor(p, key);
                Reflect.defineProperty(p, key, {{ value: 9 }});
            }}
            probe(sFor, sFor);
            const a = log.splice(0, log.length).join(",");
            probe(sFor, "{desc}");
            const b = log.splice(0, log.length).join(",");
            probe(sLoc, sLoc);
            const c = log.splice(0, log.length).join(",");
            probe(sLoc, "{desc}");
            const d = log.splice(0, log.length).join(",");
            // Verify sFor !== sLoc even with identical description
            const cross = (function() {{
                const box = {{ eq: true }};
                const p = new Proxy({{}}, {{ get(t, k) {{ box.eq = (k === sFor); return 0; }} }});
                void p[sLoc];
                return [box.eq, sFor === sLoc];
            }})();
            JSON.stringify([a, b, c, d, cross, "{desc}"]);
            "#
        );
        let w = vm.eval_ts(&src).expect("eval random symbol counterfactual");
        let got = vm.format_word(w);
        let sym_ok = "g:symbol:true,s:symbol:true,h:symbol:true,d:symbol:true,o:symbol:true,p:symbol:true";
        let str_ok = "g:string:false,s:string:false,h:string:false,d:string:false,o:string:false,p:string:false";
        let exp = format!(r#"["{sym_ok}","{str_ok}","{sym_ok}","{str_ok}",[false,false],"{desc}"]"#);
        assert_eq!(got, exp);
        assert_ne!(sym_ok, str_ok);
        if !prev_sym_res.is_empty() {
            assert_ne!(got, prev_sym_res);
            assert_ne!(desc, prev_str_res);
        }
        prev_sym_res = got;
        prev_str_res = desc;
    }
}

#[test]
fn nested_forwarding_proxy_preserves_symbol_keys_and_policy_a() {
    let mut vm = new_browser_vm();
    let src = r#"
        "use strict";
        const s = Symbol.for("nested-immer");
        const seen = [];
        const inner = new Proxy({}, {
            get(t, k) { seen.push(["get", typeof k, k === s]); return 77; },
            set(t, k) { seen.push(["set", typeof k, k === s]); return true; },
            has(t, k) { seen.push(["has", typeof k, k === s]); return true; },
            deleteProperty(t, k) { seen.push(["del", typeof k, k === s]); return true; },
            getOwnPropertyDescriptor(t, k) {
                seen.push(["gopd", typeof k, k === s]);
                return { value: 77, writable: true, enumerable: true, configurable: true };
            },
            defineProperty(t, k) { seen.push(["dp", typeof k, k === s]); return true; },
        });
        const outer = new Proxy(inner, {});
        void outer[s];
        outer[s] = 1;
        void (s in outer);
        delete outer[s];
        Object.getOwnPropertyDescriptor(outer, s);
        Reflect.defineProperty(outer, s, { value: 2 });
        const ownKeys = Object.getOwnPropertySymbols(new Proxy({}, {}));
        // Object.defineProperties with symbol key
        let dpSeen = null;
        const p2 = new Proxy({}, {
            defineProperty(t, k) { dpSeen = [typeof k, k === s]; return true; },
        });
        const props = {};
        props[s] = { value: 42 };
        Object.defineProperties(p2, props);
        // Object.hasOwn routes through getOwnPropertyDescriptor
        let hoSeen = null;
        const p3 = new Proxy({}, {
            getOwnPropertyDescriptor(t, k) {
                hoSeen = [typeof k, k === s];
                return { value: 1, configurable: true };
            },
        });
        const ho = Object.hasOwn(p3, s);
        JSON.stringify([seen, dpSeen, hoSeen, ho, ownKeys.length]);
    "#;
    let w = vm.eval_ts(src).expect("eval nested forwarding proxy");
    let got = vm.format_word(w);
    let expected = r#"[[["get","symbol",true],["set","symbol",true],["has","symbol",true],["del","symbol",true],["gopd","symbol",true],["dp","symbol",true]],["symbol",true],["symbol",true],true,0]"#;
    assert_eq!(got, expected);

    let mut vm_sec = new_browser_vm();
    let blocked = vm_sec.eval_ts(
        r#"
        const p = new Proxy(window, {});
        p.eval("1+1");
        "#,
    );
    assert!(blocked.is_err(), "Policy A must block forwarding proxy call to window.eval, got {blocked:?}");
    let mut vm_sec2 = new_browser_vm();
    let blocked2 = vm_sec2.eval_ts(
        r#"
        const p = new Proxy(window, {});
        Object.defineProperty(p, "eval", { value: 1 });
        "#,
    );
    assert!(blocked2.is_err(), "Policy A must block defineProperty('eval') on forwarding window proxy, got {blocked2:?}");
}
