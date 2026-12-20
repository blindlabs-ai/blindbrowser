//! ECMA-262 Sec. 13.3.2 non-optional nullish property/index read TypeError laws
//! (`h14-nullish-read-he5`, Cone O5):
//! - Non-optional `null.x`, `undefined.x`, `null[k]`, `undefined[k]`, and
//!   destructuring from `null`/`undefined` throw a catchable `TypeError`.
//! - Optional chaining `null?.x`, `undefined?.x`, `null?.[k]`, `undefined?.[k]`
//!   short-circuits to `undefined` without throwing.
//! - Internal VM probes via `get_prop_by_name_val` remain safe (returning `Ok(UNDEFINED)`).
//! - Uncaught non-optional nullish read returns `Err(JsTrap::TypeError(_))`.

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
fn non_optional_nullish_dot_and_index_reads_throw_catchable_type_error() {
    let mut rng = 0x14A1_0005_0001_BEEFu64;
    let key_a = (splitmix64(&mut rng) & 0x0FFF) | 1;
    let key_b = ((splitmix64(&mut rng) & 0x0FFF) | 1) + 4097;
    assert_ne!(key_a, key_b);

    let run = |salt: u64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            const catchKind = (fn) => {{
                try {{
                    fn();
                    return "noerr";
                }} catch (e) {{
                    const msg = String(e.message || "");
                    return (e instanceof TypeError) + ":" + e.name + ":" + (msg.includes("reading") ? "r" : "n");
                }}
            }};
            const n = null;
            const u = undefined;
            const obj = {{ p_{salt}: {salt} }};
            const arr = [{salt}, {salt} + 1];
            [
                catchKind(() => null.p_{salt}),
                catchKind(() => undefined.p_{salt}),
                catchKind(() => n.p_{salt}),
                catchKind(() => u.p_{salt}),
                catchKind(() => null[0]),
                catchKind(() => undefined[0]),
                catchKind(() => n["k_{salt}"]),
                catchKind(() => u["k_{salt}"]),
                catchKind(() => {{ const {{ a }} = null; return a; }}),
                catchKind(() => {{ const {{ a }} = undefined; return a; }}),
                obj.p_{salt},
                arr[0],
                null?.p_{salt} === undefined,
                undefined?.p_{salt} === undefined,
                n?.[0] === undefined,
                u?.["k_{salt}"] === undefined,
                n?.a.b === undefined,
                u?.a[0] === undefined
            ].join("|")
            "#
        );
        let w = vm
            .eval_ts(&src)
            .unwrap_or_else(|e| panic!("unexpected trap for salt={salt}: {e:?}"));
        vm.format_word(w)
    };

    let out_a = run(key_a);
    let out_b = run(key_b);
    assert_ne!(out_a, out_b, "counterfactual salt sensitivity failed");

    let expected = |salt: u64| {
        format!(
            "{err}|{err}|{err}|{err}|{err}|{err}|{err}|{err}|{err}|{err}|{salt}|{salt}|true|true|true|true|true|true",
            err = "true:TypeError:r"
        )
    };
    assert_eq!(out_a, expected(key_a));
    assert_eq!(out_b, expected(key_b));
}

#[test]
fn uncaught_nullish_read_traps_type_error_with_key_name() {
    let mut rng = 0x14A1_0005_0002_CAFEu64;
    let id = (splitmix64(&mut rng) & 0xFFFF) | 17;
    let key = format!("prop_{id}");

    for (expr, nullish) in [
        (format!("null.{key}"), "null"),
        (format!("undefined.{key}"), "undefined"),
        (format!("null['{key}']"), "null"),
        (format!("undefined['{key}']"), "undefined"),
        ("null[0]".to_string(), "null"),
        ("undefined[0]".to_string(), "undefined"),
    ] {
        let mut vm = new_browser_vm();
        let err = vm
            .eval_ts(&expr)
            .expect_err(&format!("expected TypeError for {expr}"));
        match err {
            JsTrap::TypeError(msg) => {
                assert!(
                    msg.contains(nullish),
                    "expected '{nullish}' in message for {expr}, got: {msg}"
                );
                let needle = if expr.contains("[0]") { "0" } else { &key };
                assert!(
                    msg.contains(needle),
                    "expected '{needle}' in message for {expr}, got: {msg}"
                );
            }
            other => panic!("expected JsTrap::TypeError for {expr}, got: {other:?}"),
        }
    }
}

#[test]
fn optional_chaining_on_nullish_short_circuits_and_nested_member_throws() {
    let mut vm = new_browser_vm();
    let res = vm
        .eval_ts(
            r#"
            const catchName = (fn) => {
                try { fn(); return "noerr"; } catch (e) { return e.name; }
            };
            let sideEffect = 0;
            const bump = () => { sideEffect++; return "x"; };
            const r1 = null?.[bump()];
            const r2 = undefined?.[bump()];
            const r3 = (null?.a);
            const r4 = catchName(() => (null?.a).b);
            const r5 = catchName(() => (undefined?.[0]).c);
            const r6 = ({ a: { b: 42 } })?.a.b;
            [r1 === undefined, r2 === undefined, r3 === undefined, sideEffect, r4, r5, r6].join("|")
            "#,
        )
        .expect("optional chain eval");
    assert_eq!(vm.format_word(res), "true|true|true|0|TypeError|TypeError|42");
}

#[test]
fn computed_nullish_read_checks_coercible_before_to_property_key() {
    let mut vm = new_browser_vm();
    let res = vm
        .eval_ts(
            r#"
            let called = false;
            let errName = "noerr";
            try {
                null[{ toString() { called = true; return "a"; } }];
            } catch (e) {
                errName = (e instanceof TypeError) ? e.name : "other";
            }
            let calledUndef = false;
            let errUndef = "noerr";
            try {
                undefined[{ valueOf() { calledUndef = true; return 0; } }];
            } catch (e) {
                errUndef = (e instanceof TypeError) ? e.name : "other";
            }
            let incCount = 0;
            let incCaught = false;
            const inc = () => { incCount++; return "c"; };
            const u = undefined;
            try {
                (u?.b)[inc()];
            } catch (e) {
                incCaught = e instanceof TypeError;
            }
            [called, errName, calledUndef, errUndef, incCount, incCaught].join("|")
            "#,
        )
        .expect("eval order test");
    assert_eq!(vm.format_word(res), "false|TypeError|false|TypeError|1|true");
}
