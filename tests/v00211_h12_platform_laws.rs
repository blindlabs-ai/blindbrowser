//! Holdout_12 VM platform laws: ECMA-262 Sec 20.5.3.4 Error.prototype.toString() & Policy A guard.

#![forbid(unsafe_code)]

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
fn error_to_string_inherited_getters_and_receiver_counterfactual() {
    let mut rng = 0xE220_0012_CAFE_BABEu64;
    let s1 = splitmix64(&mut rng) & 0xFFFF;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) ^ 0x5A3C;
    assert_ne!(s1, s2);

    let run = |seed: u64| -> String {
        let mut vm = new_browser_vm();
        let code = format!(
            r#"
            var pName = Object.defineProperty({{}}, "name", {{
                get() {{ return this === eName; }}
            }});
            var eName = Object.create(pName);
            var rName = Error.prototype.toString.call(eName);

            var pMsg = Object.defineProperty({{}}, "message", {{
                get() {{ return this === eMsg ? "msg_" + {seed} : "WRONG_THIS"; }}
            }});
            var eMsg = Object.create(pMsg);
            var rMsg = Error.prototype.toString.call(eMsg);

            var pBoth = Object.defineProperty(
                Object.defineProperty({{}}, "name", {{
                    get() {{ return this === eBoth ? "Name" + {seed} : "BAD_NAME"; }}
                }}),
                "message",
                {{
                    get() {{ return this === eBoth ? "Msg" + ({seed} + 1) : "BAD_MSG"; }}
                }}
            );
            var eBoth = Object.create(pBoth);
            var rBoth = Error.prototype.toString.call(eBoth);

            var pSwap = Object.create(pBoth);
            var rWrong = Error.prototype.toString.call(pSwap);

            JSON.stringify([rName, rMsg, rBoth, rWrong]);
            "#
        );
        let res = vm.eval_ts(&code).expect("inherited getter eval");
        vm.format_word(res)
    };

    let o1 = run(s1);
    let o2 = run(s2);
    assert_ne!(o1, o2);
    assert_eq!(
        o1,
        format!(
            "[\"true\",\"Error: msg_{s1}\",\"Name{s1}: Msg{}\",\"BAD_NAME: BAD_MSG\"]",
            s1 + 1
        )
    );
    assert_eq!(
        o2,
        format!(
            "[\"true\",\"Error: msg_{s2}\",\"Name{s2}: Msg{}\",\"BAD_NAME: BAD_MSG\"]",
            s2 + 1
        )
    );
}

#[test]
fn error_to_string_spec_defaults_empty_branches_and_coercion_counterfactual() {
    let mut rng = 0xE220_0012_BEEF_1234u64;
    let s1 = splitmix64(&mut rng) & 0xFFFF;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) ^ 0x3C69;
    assert_ne!(s1, s2);

    let run = |seed: u64| -> String {
        let mut vm = new_browser_vm();
        let code = format!(
            r#"
            const d0 = Error.prototype.toString.call({{}});
            const d1 = Error.prototype.toString.call({{ name: undefined, message: undefined }});
            const d2 = Error.prototype.toString.call({{ name: undefined, message: "m{seed}" }});
            const d3 = Error.prototype.toString.call({{ name: "", message: "only{seed}" }});
            const d4 = Error.prototype.toString.call({{ name: "Only{seed}", message: "" }});
            const d5 = Error.prototype.toString.call({{ name: "", message: "" }});
            const d6 = Error.prototype.toString.call({{
                name: {{ toString() {{ return "Obj" + {seed}; }} }},
                message: {{ toString() {{ return "Val" + {seed}; }} }}
            }});
            const d7 = Error.prototype.toString.call({{ name: {seed}, message: false }});
            const e0 = new TypeError("bad_{seed}").toString();
            const e1 = new RangeError().toString();
            const c0 = Error.prototype.toString.call(Object.create(null));
            const c1 = Error.prototype.toString.call([]);
            JSON.stringify([d0, d1, d2, d3, d4, d5, d6, d7, e0, e1, c0, c1]);
            "#
        );
        let res = vm.eval_ts(&code).expect("spec branches eval");
        vm.format_word(res)
    };

    let o1 = run(s1);
    let o2 = run(s2);
    assert_ne!(o1, o2);
    assert_eq!(
        o1,
        format!(
            "[\"Error\",\"Error\",\"Error: m{s1}\",\"only{s1}\",\"Only{s1}\",\"\",\"Obj{s1}: Val{s1}\",\"{s1}: false\",\"TypeError: bad_{s1}\",\"RangeError\",\"Error\",\"Error\"]"
        )
    );
    assert_eq!(
        o2,
        format!(
            "[\"Error\",\"Error\",\"Error: m{s2}\",\"only{s2}\",\"Only{s2}\",\"\",\"Obj{s2}: Val{s2}\",\"{s2}: false\",\"TypeError: bad_{s2}\",\"RangeError\",\"Error\",\"Error\"]"
        )
    );
}

#[test]
fn error_to_string_getter_throw_propagation_and_non_object_typeerror() {
    let mut rng = 0xE220_0012_DEAD_5678u64;
    let s1 = splitmix64(&mut rng) & 0xFFFF;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) ^ 0x7171;
    assert_ne!(s1, s2);

    let prims = [
        "undefined",
        "null",
        "true",
        "false",
        "0",
        "42",
        "NaN",
        "\"err\"",
        "\"\"",
        "Symbol(\"s\")",
        "10n",
    ];
    for prim in prims {
        let mut vm = new_browser_vm();
        let top_err = vm.eval_ts(&format!("Error.prototype.toString.call({prim});"));
        assert!(
            matches!(top_err, Err(JsTrap::TypeError(_))),
            "expected TypeError for primitive {prim}, got {top_err:?}"
        );

        let mut vm2 = new_browser_vm();
        let caught = vm2
            .eval_ts(&format!(
                "let ok = false; try {{ Error.prototype.toString.call({prim}); }} catch (e) {{ ok = e instanceof TypeError; }} ok;"
            ))
            .expect("catchable TypeError eval");
        assert_eq!(
            vm2.format_word(caught),
            "true",
            "expected catchable TypeError for primitive {prim}"
        );
    }

    let run_throw = |seed: u64| -> String {
        let mut vm = new_browser_vm();
        let code = format!(
            r#"
            let msgCalled = false;
            const o1 = {{
                get name() {{ throw new RangeError("name_boom_{seed}"); }},
                get message() {{ msgCalled = true; return "unreachable"; }}
            }};
            let err1 = "";
            try {{ Error.prototype.toString.call(o1); }} catch (e) {{
                err1 = (e instanceof RangeError) + ":" + e.message + ":" + msgCalled;
            }}

            const o2 = {{
                name: "Ok",
                get message() {{ throw new SyntaxError("msg_boom_{seed}"); }}
            }};
            let err2 = "";
            try {{ Error.prototype.toString.call(o2); }} catch (e) {{
                err2 = (e instanceof SyntaxError) + ":" + e.message;
            }}

            const o3 = {{
                name: {{ toString() {{ throw new URIError("coerce_boom_{seed}"); }} }},
                get message() {{ return "ignored"; }}
            }};
            let err3 = "";
            try {{ Error.prototype.toString.call(o3); }} catch (e) {{
                err3 = (e instanceof URIError) + ":" + e.message;
            }}

            let symErr = false;
            try {{ Error.prototype.toString.call({{ name: Symbol("x_{seed}") }}); }} catch (e) {{
                symErr = e instanceof TypeError;
            }}

            JSON.stringify([err1, err2, err3, symErr]);
            "#
        );
        let res = vm.eval_ts(&code).expect("throw propagation eval");
        vm.format_word(res)
    };

    let t1 = run_throw(s1);
    let t2 = run_throw(s2);
    assert_ne!(t1, t2);
    assert_eq!(
        t1,
        format!(
            "[\"true:name_boom_{s1}:false\",\"true:msg_boom_{s1}\",\"true:coerce_boom_{s1}\",true]"
        )
    );
    assert_eq!(
        t2,
        format!(
            "[\"true:name_boom_{s2}:false\",\"true:msg_boom_{s2}\",\"true:coerce_boom_{s2}\",true]"
        )
    );
}

#[test]
fn error_to_string_corejs_probe_and_policy_a_counterfactual() {
    let mut rng = 0xE220_0012_A0A0_F0F0u64;
    let s1 = splitmix64(&mut rng) & 0xFFFF;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) ^ 0x1F1F;
    assert_ne!(s1, s2);

    // Core-JS feature probe passes without touching Error.prototype,
    // while Policy A mutation on Error.prototype.toString remains blocked.
    for seed in [s1, s2] {
        let mut vm = new_browser_vm();
        let probe = vm
            .eval_ts(&format!(
                r#"
                var a = {{}};
                var p = Object.defineProperty({{}}, "name", {{ get() {{ return this === a; }} }});
                Object.setPrototypeOf(a, p);
                var b = {{ name: "N{seed}", message: undefined }};
                [Error.prototype.toString.call(a) === "true", Error.prototype.toString.call(b) === "N{seed}"].join("|");
                "#
            ))
            .expect("core-js style probe must succeed");
        assert_eq!(vm.format_word(probe), "true|true");

        let mut vm_pol = new_browser_vm();
        let blocked_define = vm_pol.eval_ts(&format!(
            "Object.defineProperty(Error.prototype, 'toString', {{ value: function() {{ return 'pwn_{seed}'; }} }});"
        ));
        assert_eq!(blocked_define, Err(JsTrap::PrototypePollutionBlocked));

        let blocked_assign = vm_pol.eval_ts(&format!(
            "Error.prototype.toString = function() {{ return 'pwn_{seed}'; }};"
        ));
        assert_eq!(blocked_assign, Err(JsTrap::PrototypePollutionBlocked));
    }
}
