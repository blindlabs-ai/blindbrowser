//! SplitMix64 counterfactual laws for ECMA-262 contextual `undefined` identifier.

use blindbrowser::reg_compiler::measure_compile;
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
fn undefined_param_shadowing_and_var_decl_counterfactual_law() {
    let mut rng = 0x4130_0001_0000_0001u64;
    let x1 = ((splitmix64(&mut rng) & 0xFFFF) + 17) as i64;
    let x2 = ((splitmix64(&mut rng) & 0xFFFF) + 90_000) as i64;
    assert_ne!(x1, x2);

    let eval_case = |x: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            var undefined, key;
            const iifeType = (function(win, undefined) {{ return typeof undefined; }})(window);
            function shadow(undefined) {{ return undefined; }}
            function shadowWithSynth(undefined) {{
                var uninit;
                return [undefined, typeof uninit];
            }}
            function shadowClosure(undefined) {{
                return () => undefined;
            }}
            const arrowShadow = undefined => undefined + 1;
            const catchVal = (() => {{
                try {{ throw {x}; }} catch (undefined) {{ return undefined; }}
            }})();
            JSON.stringify([
                typeof key,
                iifeType,
                shadow({x}),
                shadowWithSynth({x}),
                shadowClosure({x})(),
                arrowShadow({x}),
                catchVal
            ]);
            "#
        );
        let res = vm.eval_ts(&src).expect("undefined shadowing eval");
        vm.format_word(res)
    };

    let r1 = eval_case(x1);
    let r2 = eval_case(x2);
    assert_eq!(
        r1,
        format!(r#"["undefined","undefined",{x1},[{x1},"undefined"],{x1},{},{x1}]"#, x1 + 1)
    );
    assert_eq!(
        r2,
        format!(r#"["undefined","undefined",{x2},[{x2},"undefined"],{x2},{},{x2}]"#, x2 + 1)
    );
    assert_ne!(r1, r2);
}

#[test]
fn undefined_destructuring_shorthand_and_expr_names_law() {
    let mut rng = 0x4130_0001_0000_0002u64;
    let v1 = ((splitmix64(&mut rng) & 0x7FFF) + 11) as i64;
    let v2 = ((splitmix64(&mut rng) & 0x7FFF) + 40_000) as i64;
    assert_ne!(v1, v2);

    let eval_case = |v: i64| -> String {
        let mut vm = new_browser_vm();
        let src = format!(
            r#"
            function destrAlias(o) {{
                const {{ a: undefined }} = o;
                return undefined;
            }}
            function destrShort(o) {{
                const {{ undefined }} = o;
                return undefined;
            }}
            function arrDestr(arr) {{
                var undefined;
                [undefined] = arr;
                return undefined;
            }}
            function objShort(undefined) {{
                return {{ undefined }};
            }}
            const namedFn = function undefined() {{ return {v} + 3; }};
            const namedAsync = async function undefined() {{ return {v}; }};
            class NamedCls {{ value() {{ return {v} + 5; }} }}
            const globalShort = {{ undefined }};
            const labeledRes = (() => {{
                let acc = 0;
                undefined: for (let i = 0; i < 3; i++) {{
                    if (i === 1) continue undefined;
                    acc += i + {v};
                }}
                return acc;
            }})();
            JSON.stringify([
                destrAlias({{ a: {v} }}),
                destrShort({{ undefined: {v} + 1 }}),
                arrDestr([{v} + 2]),
                objShort({v}).undefined,
                namedFn(),
                typeof namedAsync,
                new NamedCls().value(),
                globalShort.undefined === void 0,
                labeledRes
            ]);
            "#
        );
        let res = vm.eval_ts(&src).expect("undefined destructuring eval");
        vm.format_word(res)
    };

    let r1 = eval_case(v1);
    let r2 = eval_case(v2);
    assert_eq!(
        r1,
        format!(
            "[{v1},{},{},{v1},{},\"function\",{},true,{}]",
            v1 + 1,
            v1 + 2,
            v1 + 3,
            v1 + 5,
            v1 + (v1 + 2)
        )
    );
    assert_eq!(
        r2,
        format!(
            "[{v2},{},{},{v2},{},\"function\",{},true,{}]",
            v2 + 1,
            v2 + 2,
            v2 + 3,
            v2 + 5,
            v2 + (v2 + 2)
        )
    );
    assert_ne!(r1, r2);
}

#[test]
fn undefined_global_read_immutability_and_zepto_class_expr_law() {
    let mut vm = new_browser_vm();
    let src = r#"
        const before = undefined === void 0;
        const typeBefore = typeof undefined;
        undefined = 99;
        const afterAssign = undefined === void 0;
        const fnRead = (function() { return undefined === void 0; })();
        const namedClassExpr = (class undefined { tag() { return "ok"; } });
        const inst = new namedClassExpr();
        JSON.stringify([before, typeBefore, afterAssign, fnRead, inst.tag()]);
    "#;
    let res = vm.eval_ts(src).expect("global undefined immutability eval");
    assert_eq!(vm.format_word(res), r#"[true,"undefined",true,true,"ok"]"#);
}

#[test]
fn docsearch_bundle_parses_without_undefined_ident_error() {
    let path = "/tmp/h13_diag/docsearch.min.js";
    let Ok(src) = std::fs::read_to_string(path) else {
        return;
    };
    let stats = measure_compile(&src, false).expect("docsearch.min.js must parse and compile cleanly");
    assert!(stats.ops > 0);
}
