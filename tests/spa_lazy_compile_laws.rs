//! Counterfactual laws for O(1) compiler indexing, deterministic lazy
//! function-body compilation, closure/MakeClass commutativity, static W^X
//! checks on deferred bodies, deep AST nesting (> 64), and wide calls (>= 200).

#![forbid(unsafe_code)]

use blindbrowser::reg_compiler::measure_compile;
use blindbrowser::{parse_html_sanitized, JsPolicy, JsTrap, JsWord, RegVm};
use std::time::Instant;

fn new_vm() -> RegVm {
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    vm
}

#[test]
fn lazy_skips_uncalled_bodies_and_accelerates_bundle_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);

    let mut src = String::from("let acc = 0;\n");
    for i in 0..800 {
        src.push_str(&format!(
            "function fn_{i}(a, b) {{ let x = a + {i}; return function inner_{i}(y) {{ return x + y + b; }}; }}\n"
        ));
    }
    src.push_str("acc = fn_7(10, 3)(5);\nacc;\n");

    let eager = measure_compile(&src, false).expect("eager compile");
    let lazy = measure_compile(&src, true).expect("lazy compile");

    assert_eq!(eager.stubs, 0);
    assert!(lazy.stubs >= 800, "expected >=800 deferred stubs, got {}", lazy.stubs);
    assert_ne!(lazy.stubs, eager.stubs);
    assert!(lazy.ops < eager.ops / 4, "expected lazy ops << eager ops ({} vs {})", lazy.ops, eager.ops);
    assert_ne!(lazy.ops, eager.ops);

    let mut vm = new_vm();
    let out = vm.eval_ts(&src).expect("lazy eval");
    assert_eq!(out.as_int(), Some(25));
}

#[test]
fn lazy_preserves_closures_released_scopes_nfe_classes_and_fn_length() {
    let mut vm1 = new_vm();
    let mut vm2 = new_vm();

    let script = r#"
        function blockCapture() {
            let f;
            {
                let y = 99;
                f = () => y;
            }
            let z1 = 1, z2 = 2, z3 = 3;
            return f() + z1 + z2 + z3;
        }
        const fact = function selfFn(n) {
            return n <= 1 ? 1 : n * selfFn(n - 1);
        };
        function mix(B, tag) {
            return class extends B {
                #secret = tag;
                static get is() { return tag; }
                readTag() {
                    const deep = () => () => this.#secret;
                    return deep()();
                }
            };
        }
        class Base {
            kind() { return "base"; }
        }
        function makeSub() {
            class Sub extends Base { k() { return 7; } }
            return new Sub().k();
        }
        const A = mix(Base, "alpha");
        const B = mix(Base, "beta");
        async function threeArgs(a, b, c) { return arguments.length + (c === undefined ? 10 : a + b + c); }
        const firstOrder = [new A().readTag(), new B().readTag(), A.is, B.is];
        [
            blockCapture(),
            fact(5),
            threeArgs(1, 2) instanceof Promise,
            firstOrder.join(","),
            new A().kind(),
            makeSub()
        ].join("|");
    "#;

    let r1 = vm1.eval_ts(script).expect("first eval");
    let r2 = vm2.eval_ts(&script.replace(
        "firstOrder = [new A().readTag(), new B().readTag(), A.is, B.is]",
        "firstOrder = [new B().readTag(), new A().readTag(), B.is, A.is]",
    )).expect("commuted eval");

    assert_eq!(vm1.format_word(r1), "105|120|true|alpha,beta,alpha,beta|base|7");
    assert_eq!(vm2.format_word(r2), "105|120|true|beta,alpha,beta,alpha|base|7");
}

#[test]
fn lazy_enforces_static_wx_dynamic_code_forbidden_on_uncalled_functions() {
    for (uncalled, call_only) in [
        ("function deadEval() { return eval('1 + 1'); } 42;", "deadEval();"),
        ("function deadWinImport() { return window.import('/evil.js'); } 42;", "deadWinImport();"),
        ("const deadArrow = () => { Function = 1; }; 42;", "deadArrow();"),
    ] {
        let mut vm = new_vm();
        let res_uncalled = vm.eval_ts(uncalled);
        assert_eq!(
            res_uncalled,
            Ok(JsWord::from_int(42)),
            "expected uncalled lazy body to parse/load cleanly for {uncalled}"
        );
        let res_called = vm.eval_ts(call_only);
        assert!(
            matches!(res_called, Err(JsTrap::DynamicCodeForbidden)),
            "expected DynamicCodeForbidden when calling {call_only}, got {res_called:?}"
        );
    }

    let mut dyn_vm = new_vm();
    assert_eq!(
        dyn_vm.eval_ts("function deadImport() { return import('/evil.js'); } 42;"),
        Ok(JsWord::from_int(42))
    );
    let dyn_called = dyn_vm.eval_ts(
        r#"
        globalThis.__dynErr = "unset";
        const p = deadImport();
        p.catch((e) => { globalThis.__dynErr = String(e); });
        p instanceof Promise
        "#,
    );
    assert_eq!(dyn_called, Ok(JsWord::from_bool(true)));
    let dyn_err = dyn_vm.eval_ts("globalThis.__dynErr").expect("dynErr");
    assert!(dyn_vm.format_word(dyn_err).contains("TypeError"));
    assert!(matches!(
        dyn_vm.eval_ts("import('javascript:alert(1)')"),
        Err(JsTrap::EgressBlocked(_))
    ));
}

#[test]
fn deep_nesting_above_64_and_wide_calls_above_200_succeed() {
    let mut vm = new_vm();

    let mut nested = String::from("1");
    for _ in 0..120 {
        nested = format!("({nested})");
    }
    let deep_res = vm.eval_ts(&nested).expect("depth 120 parens");
    assert_eq!(deep_res.as_int(), Some(1));

    let args_250 = (1..=250).map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    let wide_script = format!(
        r#"
        function sumAll() {{
            let s = 0;
            for (let i = 0; i < arguments.length; i++) s += arguments[i];
            return s;
        }}
        const box = {{
            addAll() {{
                let s = 0;
                for (let i = 0; i < arguments.length; i++) s += arguments[i];
                return s;
            }}
        }};
        class Bag {{
            constructor() {{ this.count = arguments.length; }}
        }}
        const k = "addAll";
        [sumAll({args_250}), box.addAll({args_250}), box?.[k]({args_250}), new Bag({args_250}).count].join("|");
        "#
    );
    let wide_res = vm.eval_ts(&wide_script).expect("250-arg calls");
    assert_eq!(vm.format_word(wide_res), "31375|31375|31375|250");
}

#[test]
fn live_youtube_lazy_vs_eager_compile_benchmark_when_opted_in() {
    if std::env::var_os("BLINDBROWSER_LIVE_YT").is_none() {
        return;
    }
    let src = std::fs::read_to_string("/tmp/yt_kevlar.js").expect("read /tmp/yt_kevlar.js");
    let eager = measure_compile(&src, false).expect("eager yt_kevlar");
    let lazy = measure_compile(&src, true).expect("lazy yt_kevlar");

    let mut vm = RegVm::new(JsPolicy {
        max_fuel: 20_000_000,
        max_heap_objects: 65_536,
        ..JsPolicy::default()
    });
    vm.install_web_apis();
    let mut doc = parse_html_sanitized("<!doctype html><html><head></head><body></body></html>");
    let t0 = Instant::now();
    let res = vm.eval_ts_with_doc(&src, Some(&mut doc));
    let total_ms = t0.elapsed().as_millis();
    println!(
        "YT_LAZY_BENCH bytes={} parse_ms={:.2} eager_compile_ms={:.2} lazy_compile_ms={:.2} eager_ops={} lazy_ops={} lazy_stubs={} total_boot_ms={} heap={} res={:?}",
        src.len(),
        lazy.parse_us as f64 / 1000.0,
        eager.compile_us as f64 / 1000.0,
        lazy.compile_us as f64 / 1000.0,
        eager.ops,
        lazy.ops,
        lazy.stubs,
        total_ms,
        vm.heap_len(),
        res.as_ref().map(|w| vm.format_word(*w)),
    );
    assert!(lazy.compile_us < eager.compile_us, "expected lazy faster than eager");
    assert!(lazy.compile_us < 500_000, "expected lazy compile < 500 ms, got {} us", lazy.compile_us);
}
