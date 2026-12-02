//! Counterfactual Titzer G1 detached CallFrame stack laws for v0.0.2.7:
//! iterative Vec<JsCallFrame> recursion at depth = 2048 across try/catch/finally
//! unwinding, mid-recursion GC tracing, method/constructor/BoundFn calls,
//! nested function* generators, and async/await chains in both debug and release,
//! with exact CallDepthExceeded traps at depth = 5000.

#![forbid(unsafe_code)]

use blindbrowser::{JsPolicy, JsTrap, RegVm};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn eval_str(vm: &mut RegVm, src: &str) -> Result<String, JsTrap> {
    let w = vm.eval_ts(src)?;
    Ok(vm.format_word(w))
}

#[test]
fn law1_detached_callframe_2048_try_catch_finally_and_5000_trap() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0xD1B5_4A32_D192_ED03u64;
    let x1 = (splitmix64(&mut rng) % 900) + 100;
    let x2 = (splitmix64(&mut rng) % 900) + 1100;
    assert_ne!(x1, x2);

    let run_unwind = |seed: u64, depth: usize| -> Result<String, JsTrap> {
        let mut vm = RegVm::new(JsPolicy::browser_default());
        vm.install_web_apis();
        let src = format!(
            r#"
            let finCount = 0;
            let caughtCount = 0;
            function step(n, acc) {{
                try {{
                    if (n <= 0) {{
                        return acc + {seed};
                    }}
                    if ((n & 31) === 17) {{
                        throw n + {seed};
                    }}
                    return step(n - 1, (acc + n) % 1000003);
                }} catch (e) {{
                    caughtCount += 1;
                    return step(n - 1, (acc + (e % 97)) % 1000003);
                }} finally {{
                    finCount += 1;
                }}
            }}
            const out = step({depth}, {seed});
            out + "|" + finCount + "|" + caughtCount
            "#
        );
        let res = eval_str(&mut vm, &src)?;
        assert_eq!(vm.vsp(), 0, "value stack must unwind cleanly to 0");
        Ok(res)
    };

    let ok1 = run_unwind(x1, 2048).expect("depth 2048 try/catch/finally must succeed");
    let ok2 = run_unwind(x2, 2048).expect("depth 2048 second seed must succeed");
    assert_ne!(ok1, ok2, "counterfactual SplitMix64 seeds must diverge");
    assert!(ok1.ends_with("|2049|64"), "expected 2049 finally & 64 catches, got {ok1}");
    assert!(ok2.ends_with("|2049|64"), "expected 2049 finally & 64 catches, got {ok2}");

    let mut vm_trap = RegVm::new(JsPolicy::browser_default());
    vm_trap.install_web_apis();
    let trap_5000 = vm_trap.eval_ts(&format!(
        "function plainStep(n, acc) {{ \
             return n <= 0 ? acc : plainStep(n - 1, acc + 1); \
         }} \
         plainStep(5000, {x1});"
    ));
    assert_eq!(trap_5000, Err(JsTrap::CallDepthExceeded));
    assert_ne!(ok1.is_empty(), trap_5000.is_err());
}

#[test]
fn law2_detached_callframe_2048_gc_mid_recursion_soundness() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x94D0_49BB_1331_11EBu64;
    let x1 = (splitmix64(&mut rng) % 500) + 50;
    let x2 = (splitmix64(&mut rng) % 500) + 600;
    assert_ne!(x1, x2);

    let run_gc = |seed: u64| -> (String, u64) {
        let policy = JsPolicy {
            max_heap_objects: 8_192,
            max_call_depth: 4_096,
            max_fuel: 20_000_000,
            ..JsPolicy::default()
        };
        let mut vm = RegVm::new(policy);
        vm.set_probe_enabled(true);
        let src = format!(
            r#"
            function churn(n) {{
                for (let i = 0; i < 4; i++) {{
                    const dead = {{ tag: n, arr: [i, n + {seed}] }};
                    if (dead.arr[0] < 0) return -1;
                }}
                return 0;
            }}
            function descend(n, acc) {{
                const live = {{ v: (acc + n + {seed}) % 1000003 }};
                churn(n);
                if (n <= 0) {{
                    return live.v;
                }}
                const child = descend(n - 1, live.v);
                return (child + live.v) % 1000003;
            }}
            descend(2048, {seed})
            "#
        );
        let out = eval_str(&mut vm, &src).expect("depth 2048 with mid-recursion GC must succeed");
        let gc_runs = vm.probe_stats().gc_runs;
        let before = vm.heap_len();
        let reclaimed = vm.collect_garbage();
        assert!(reclaimed > 0 || before > 0);
        assert_eq!(vm.vsp(), 0);
        (out, gc_runs)
    };

    let (res1, gc1) = run_gc(x1);
    let (res2, gc2) = run_gc(x2);
    assert!(gc1 >= 1 && gc2 >= 1, "expected mid-recursion GC runs: gc1={gc1} gc2={gc2}");
    assert_ne!(res1, res2, "counterfactual GC recursion outputs must differ");
}

#[test]
fn law3_detached_callframe_2048_method_ctor_and_bound_ctor() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0xBF58_476D_1CE4_E5B9u64;
    let x1 = (splitmix64(&mut rng) % 700) + 10;
    let x2 = (splitmix64(&mut rng) % 700) + 800;
    assert_ne!(x1, x2);

    let run_oop = |seed: u64, depth: usize| -> Result<String, JsTrap> {
        let mut vm = RegVm::new(JsPolicy::browser_default());
        vm.install_web_apis();
        let src = format!(
            r#"
            class Stepper {{
                constructor(bias) {{
                    this.bias = bias;
                }}
                walk(n, acc) {{
                    if (n <= 0) {{
                        return acc + this.bias;
                    }}
                    return this.walk(n - 1, (acc + n + this.bias) % 1000003);
                }}
            }}
            function NodeRec(n, acc) {{
                this.val = (acc + {seed}) % 1000003;
                if (n > 0) {{
                    const next = new BoundNodeRec(n - 1, this.val);
                    this.val = (this.val + next.val) % 1000003;
                }}
            }}
            const BoundNodeRec = NodeRec.bind(null);
            const s = new Stepper({seed});
            const mOut = s.walk({depth}, 0);
            const cOut = (new BoundNodeRec({depth}, 1)).val;
            mOut + "|" + cOut
            "#
        );
        eval_str(&mut vm, &src)
    };

    let ok1 = run_oop(x1, 2048).expect("depth 2048 method + bound ctor must succeed");
    let ok2 = run_oop(x2, 2048).expect("depth 2048 second seed must succeed");
    assert_ne!(ok1, ok2, "counterfactual method/ctor seeds must diverge");

    let trap_5000 = run_oop(x1, 5000);
    assert_eq!(trap_5000, Err(JsTrap::CallDepthExceeded));
    assert_ne!(ok1.is_empty(), trap_5000.is_err());
}

#[test]
fn law4_detached_callframe_2048_generator_and_async_await() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x2545_F491_4F6C_DD1Du64;
    let x1 = (splitmix64(&mut rng) % 400) + 17;
    let x2 = (splitmix64(&mut rng) % 400) + 517;
    assert_ne!(x1, x2);

    let run_gen_async = |seed: u64, depth: usize| -> Result<String, JsTrap> {
        let mut vm = RegVm::new(JsPolicy::browser_default());
        vm.install_web_apis();
        let src = format!(
            r#"
            function* genStep(n, acc) {{
                if (n <= 0) {{
                    yield acc + {seed};
                    return acc + {seed};
                }}
                const inner = genStep(n - 1, (acc + n) % 1000003);
                const v = inner.next().value;
                yield v;
                return v;
            }}
            async function asyncStep(n, acc) {{
                if (n <= 0) {{
                    return await Promise.resolve(acc + {seed});
                }}
                if ((n & 255) === 0) {{
                    const tick = await Promise.resolve((acc + n) % 1000003);
                    return asyncStep(n - 1, tick);
                }}
                return asyncStep(n - 1, (acc + n) % 1000003);
            }}
            globalThis.__asyncOut = "pending";
            const gVal = genStep({depth}, {seed}).next().value;
            asyncStep({depth}, {seed}).then((v) => {{
                globalThis.__asyncOut = String(v);
            }});
            String(gVal)
            "#
        );
        let g_str = eval_str(&mut vm, &src)?;
        let a_str = eval_str(&mut vm, "globalThis.__asyncOut")?;
        assert_eq!(a_str, g_str, "generator and async recursion must match");
        Ok(format!("{g_str}|{a_str}"))
    };

    let ok1 = run_gen_async(x1, 2048).expect("depth 2048 generator + async must succeed");
    let ok2 = run_gen_async(x2, 2048).expect("depth 2048 second seed must succeed");
    assert_ne!(ok1, ok2, "counterfactual generator/async seeds must diverge");

    let trap_5000 = run_gen_async(x1, 5000);
    assert_eq!(trap_5000, Err(JsTrap::CallDepthExceeded));
    assert_ne!(ok1.is_empty(), trap_5000.is_err());
}

#[test]
fn law5_canonical_url_fetch_and_module_specifier_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x3C6E_F372_FE94_F82Bu64;
    let s1 = (splitmix64(&mut rng) % 80_000) + 10_000;
    let s2 = (splitmix64(&mut rng) % 80_000) + 100_000;
    assert_ne!(s1, s2);

    let mut vm = RegVm::new(JsPolicy::browser_default());
    vm.install_web_apis();
    vm.set_page_url("https://docs.python.org/3/library/json.html");
    let url1 = format!("https://docs.python.org/3/_static/data_{s1}.txt");
    let url2 = format!("https://docs.python.org/3/_static/data_{s2}.txt");
    vm.register_fetch_fixture(&url1, &format!("ok_{s1}"));
    vm.register_fetch_fixture(&url2, &format!("ok_{s2}"));

    let js = format!(
        r#"
        globalThis.__f1 = "none";
        globalThis.__f2 = "none";
        fetch("../_static/data_{s1}.txt").then(r => r.text()).then(t => {{ globalThis.__f1 = t; }});
        fetch("../_static/data_{s2}.txt").then(r => r.text()).then(t => {{ globalThis.__f2 = t; }});
        import("../_static/mod_{s1}.mjs").catch(() => {{}});
        "#
    );
    let _ = eval_str(&mut vm, &js).expect("legal ../_static fetch + import must succeed");
    let f1 = eval_str(&mut vm, "globalThis.__f1").expect("read __f1");
    let f2 = eval_str(&mut vm, "globalThis.__f2").expect("read __f2");
    assert_eq!(f1, format!("ok_{s1}"));
    assert_eq!(f2, format!("ok_{s2}"));
    assert_ne!(f1, f2);
    let mod_reqs = vm.drain_requested_modules();
    assert!(
        mod_reqs.iter().any(|u| u == &format!("https://docs.python.org/3/_static/mod_{s1}.mjs")),
        "expected canonicalized module request, got {mod_reqs:?}"
    );

    let fetch_escape = vm.eval_ts("fetch('../../../etc/passwd')");
    let mod_escape = vm.eval_ts("import('../../../etc/passwd.mjs')");
    assert!(matches!(fetch_escape, Err(JsTrap::EgressBlocked(_))));
    assert!(matches!(mod_escape, Err(JsTrap::EgressBlocked(_))));
}
