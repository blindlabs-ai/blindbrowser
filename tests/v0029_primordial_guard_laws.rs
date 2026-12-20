use blindbrowser::{parse_html_sanitized, JsPolicy, JsTrap, JsWord, RegVm};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn new_vm() -> RegVm {
    let mut vm = RegVm::new(JsPolicy {
        max_fuel: 500_000,
        max_heap_objects: 64_000,
        ..JsPolicy::default()
    });
    vm.install_web_apis();
    vm
}

#[test]
fn primordial_8_prototypes_strictly_immutable_counterfactual() {
    let mut rng = 0x5630_3032_3901_0001u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 17;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 80_017;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> (String, usize) {
        let mut vm = new_vm();
        let mut doc = parse_html_sanitized("<!doctype html><html><body></body></html>");
        let ctors = [
            ("Object", "({})"),
            ("Array", "([])"),
            ("Function", "(function(){})"),
            ("Promise", "(Promise.resolve(1))"),
            ("RegExp", "(/a/)"),
            ("String", "(\"\")"),
            ("Number", "(1)"),
            ("Boolean", "(true)"),
        ];
        let mut blocked = 0usize;
        let mut traces = Vec::new();
        for (ctor, sample) in ctors {
            let attacks = [
                format!("{ctor}.prototype.pwn_{seed} = {seed};"),
                format!("{sample}.__proto__.pwn_{seed} = {seed};"),
                format!("{sample}.constructor.prototype.pwn_{seed} = {seed};"),
                format!("Object.assign({ctor}.prototype, {{ pwn_{seed}: {seed} }});"),
                format!(
                    "Object.defineProperty({ctor}.prototype, \"pwn_{seed}\", {{ value: {seed} }});"
                ),
                format!("Reflect.set({ctor}.prototype, \"pwn_{seed}\", {seed});"),
            ];
            for atk in attacks {
                let err = vm.eval_ts_with_doc(&atk, Some(&mut doc));
                assert!(
                    matches!(err, Err(JsTrap::PrototypePollutionBlocked)),
                    "expected PrototypePollutionBlocked for `{atk}`, got {err:?}"
                );
                blocked += 1;
            }
            let probe = vm
                .eval_ts_with_doc(
                    &format!("`${{typeof {sample}.pwn_{seed}}}:{seed}`"),
                    Some(&mut doc),
                )
                .expect("probe typeof");
            traces.push(vm.format_word(probe));
        }
        let tinypass_atk = format!(
            "Object.defineProperty(String.prototype, \"toHex\", {{ value: () => \"{seed}\" }});"
        );
        let tp_err = vm.eval_ts_with_doc(&tinypass_atk, Some(&mut doc));
        assert!(matches!(tp_err, Err(JsTrap::PrototypePollutionBlocked)));
        blocked += 1;
        (traces.join("|"), blocked)
    };

    let (t1, b1) = run_case(x1);
    let (t2, b2) = run_case(x2);
    assert_eq!(b1, 49);
    assert_eq!(b2, 49);
    assert_eq!(t1, vec![format!("undefined:{x1}"); 8].join("|"));
    assert_eq!(t2, vec![format!("undefined:{x2}"); 8].join("|"));
    assert_ne!(t1, t2);
}

#[test]
fn null_proto_map_and_window_constructor_option_a_counterfactual() {
    let mut rng = 0x5630_3032_3902_0002u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 29;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 90_029;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let mut doc = parse_html_sanitized("<!doctype html><html><body></body></html>");
        let src = format!(
            r#"
            const m1 = Object.create(null);
            m1["__proto__"] = "v_{seed}";
            const m2 = Object.create(null);
            Object.defineProperty(m2, "__proto__", {{
                value: "d_{seed}",
                writable: true,
                configurable: true,
                enumerable: true
            }});
            const m3 = Object.create(null);
            const rOk = Reflect.set(m3, "__proto__", "r_{seed}");
            const protoLit = {{ __proto__: {{ tag: "lit_{seed}" }}, id: {seed} }};
            const winSelf = self.constructor === Window;
            const winEq = window.constructor === Window;
            const winTop = top.constructor === Window;
            [
                m1["__proto__"],
                m1.__proto__,
                Object.getPrototypeOf(m1) === null,
                Object.hasOwn(m1, "__proto__"),
                Object.getOwnPropertyDescriptor(m1, "__proto__").value,
                m2["__proto__"],
                Object.getPrototypeOf(m2) === null,
                rOk,
                m3["__proto__"],
                protoLit.tag,
                winSelf,
                winEq,
                winTop
            ].join("|");
            "#
        );
        let res = vm.eval_ts_with_doc(&src, Some(&mut doc)).expect("option A checks");
        let json_proto = vm
            .eval_ts_with_doc(
                r#"
                const jp = JSON.parse('{"__proto__":{"polluted":1}}');
                [
                    Object.hasOwn(jp, "__proto__"),
                    jp["__proto__"].polluted,
                    Object.getPrototypeOf(jp) === Object.prototype,
                    ({}).polluted === undefined
                ].join("|");
                "#,
                Some(&mut doc),
            )
            .expect("JSON.parse own __proto__ per ECMA-262 25.5.1.1");
        assert_eq!(vm.format_word(json_proto), "true|1|true|true");
        for blocked_expr in [
            "const o = {}; o.__proto__ = 1;",
            "const o2 = {}; o2.__proto__ = [];",
            "'constructor' in window;",
            "window.constructor = 1;",
            "Object.defineProperty(window, 'constructor', { value: 1 });",
            "Reflect.set(window, 'constructor', 1);",
        ] {
            let err = vm.eval_ts_with_doc(blocked_expr, Some(&mut doc));
            assert!(
                matches!(err, Err(JsTrap::PrototypePollutionBlocked)),
                "expected PrototypePollutionBlocked for `{blocked_expr}`, got {err:?}"
            );
        }
        vm.format_word(res)
    };

    let s1 = run_case(x1);
    let s2 = run_case(x2);
    let exp = |s: u64| {
        format!("v_{s}|v_{s}|true|true|v_{s}|d_{s}|true|true|r_{s}|lit_{s}|true|true|true")
    };
    assert_eq!(s1, exp(x1));
    assert_eq!(s2, exp(x2));
    assert_ne!(s1, s2);
}

#[test]
fn function_arity_length_and_array_bounds_counterfactual() {
    let mut rng = 0x5630_3032_3903_0003u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 37;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 100_037;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            r#"
            function fn3(a, b, c) {{ return a + b + c; }}
            const arrow2 = (x, y) => x * y;
            class Ctor2 {{ constructor(p, q) {{ this.p = p; this.q = q; }} }}
            class Ctor0 {{}}
            const b1 = fn3.bind(null, 1);
            const b4 = fn3.bind(null, 1, 2, 3, 4);
            let mut bigArrErr = false;
            let mut negArrErr = false;
            try {{ new Array(4294967296); }} catch (e) {{
                bigArrErr = String(e).includes("Invalid array length");
            }}
            try {{ new Array(-1); }} catch (e) {{
                negArrErr = String(e).includes("Invalid array length");
            }}
            const desc = Object.getOwnPropertyDescriptor(fn3, "length");
            function restArgs(fn) {{
                const start = fn.length - 1;
                return function() {{
                    const len = Math.max(arguments.length - start, 0);
                    const rest = Array(len);
                    for (let i = 0; i < len; i += 1) rest[i] = arguments[i + start];
                    const args = Array(start + 1);
                    for (let i = 0; i < start; i += 1) args[i] = arguments[i];
                    args[start] = rest;
                    return fn.apply(this, args);
                }};
            }}
            const wrapped = restArgs(function(head, rest) {{
                return head + ":" + rest.join(",");
            }});
            [
                fn3.length,
                arrow2.length,
                Ctor2.length,
                Ctor0.length,
                b1.length,
                b4.length,
                Array.length,
                Date.length,
                RegExp.length,
                Object.hasOwn(fn3, "length"),
                "length" in fn3,
                "length" in Ctor2,
                desc.value,
                desc.writable,
                desc.configurable,
                bigArrErr,
                negArrErr,
                wrapped("K_{seed}", "a", "{seed}")
            ].join("|");
            "#
        );
        let out = vm.eval_ts(&src).expect("Function.length & Array bounds");
        assert!(matches!(
            vm.eval_ts("new Array(4294967296);"),
            Err(JsTrap::TypeError(ref m)) if m == "Invalid array length"
        ));
        vm.format_word(out)
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    let exp = |s: u64| {
        format!("3|2|2|0|2|0|1|7|2|true|true|true|3|false|true|true|true|K_{s}:a,{s}")
    };
    assert_eq!(r1, exp(x1));
    assert_eq!(r2, exp(x2));
    assert_ne!(r1, r2);
}

#[test]
fn json_rfc8259_unicode_and_date_parsing_counterfactual() {
    let mut rng = 0x5630_3032_3904_0004u64;
    let x1 = (splitmix64(&mut rng) & 0x0FFF) + 11;
    let x2 = (splitmix64(&mut rng) & 0x0FFF) + 5011;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let utf8_word = format!("caf\u{00E9}-\u{65E5}\u{672C}-{seed}");
        let ts_ms = 1_700_000_000_000u64 + seed * 86_400_000;
        let src = format!(
            r#"
            const j1 = JSON.parse('{{"html":"\\u003ccode\\u003e{seed}\\u003c\\/code\\u003e"}}');
            const j2 = JSON.parse('{{"emoji":"\\uD83D\\uDE80","clef":"\\uD834\\uDD1E"}}');
            const j3 = JSON.parse('{{"ctrl":"a\\bb\\fc\\nd","u8":"{utf8_word}"}}');
            const dOrig = new Date({ts_ms});
            const dCopy = new Date(dOrig);
            const dNull = new Date(null);
            const dSlash1 = new Date("2024/03/15");
            const dSlash2 = new Date("03/15/2024");
            const dRfc = new Date("Wed, 15 Jan 2025 12:34:56 GMT");
            const dMon = new Date("Jan 15, 2025 08:09:10 UTC");
            const dSp = new Date("2025-01-15 08:09:10 UTC");
            const fmt = new Intl.DateTimeFormat("en-US").format(dCopy);
            [
                j1.html,
                j2.emoji.codePointAt(0),
                j2.clef.codePointAt(0),
                j3.ctrl.length,
                j3.u8 === "{utf8_word}",
                dCopy.getTime() === dOrig.getTime(),
                dNull.getTime(),
                dSlash1.toISOString(),
                dSlash2.toISOString(),
                dRfc.toISOString(),
                dMon.toISOString(),
                dSp.toISOString(),
                fmt.length > 0
            ].join("|");
            "#
        );
        let res = vm.eval_ts(&src).expect("JSON & Date RFC fixes");
        let jp_ok = vm
            .eval_ts(
                r#"
                const jp = JSON.parse('{"__proto__":{"polluted":1}}');
                Object.hasOwn(jp, "__proto__")
                    && jp["__proto__"].polluted === 1
                    && Object.getPrototypeOf(jp) === Object.prototype
                    && ({}).polluted === undefined;
                "#,
            )
            .expect("JSON.parse own __proto__");
        assert_eq!(jp_ok, JsWord::TRUE);
        assert_ne!(res, JsWord::UNDEFINED);
        vm.format_word(res)
    };

    let d1 = run_case(x1);
    let d2 = run_case(x2);
    let exp = |s: u64| {
        format!(
            "<code>{s}</code>|128640|119070|7|true|true|0|\
             2024-03-15T00:00:00.000Z|2024-03-15T00:00:00.000Z|\
             2025-01-15T12:34:56.000Z|2025-01-15T08:09:10.000Z|\
             2025-01-15T08:09:10.000Z|true"
        )
    };
    assert_eq!(d1, exp(x1));
    assert_eq!(d2, exp(x2));
    assert_ne!(d1, d2);
}
