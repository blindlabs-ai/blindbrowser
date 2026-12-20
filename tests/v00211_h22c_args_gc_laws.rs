//! ECMA-262 Realm singleton `%ThrowTypeError%`, zero-churn `arguments` allocation,
//! `self.strings` freelist reuse, GC `shape_weak_cache` weak-symbol fast path,
//! and smooth GC threshold pacing laws (`Wave H22c` Lane 1).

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

fn eval_str(vm: &mut RegVm, src: &str) -> String {
    let w = vm.eval_ts(src).expect("eval_ts");
    vm.format_word(w)
}

#[test]
fn strict_arguments_throw_type_error_singleton_and_descriptors_across_gc() {
    let mut rng = 0x22C0_0001_5EED_0001u64;
    let a = ((splitmix64(&mut rng) & 0x0FFF) | 3) as i64;
    let b = ((splitmix64(&mut rng) & 0x0FFF) | 11) as i64;
    assert_ne!(a, b);

    let mut vm = new_browser_vm();
    let src = format!(
        r#"
        "use strict";
        function grab() {{ return arguments; }}
        function grabStrictOther(x, y) {{ return arguments; }}

        const a1 = grab({a}, {b}, "ok");
        const a2 = grabStrictOther({b}, {a});
        const d1 = Object.getOwnPropertyDescriptor(a1, "callee");
        const d2 = Object.getOwnPropertyDescriptor(a2, "callee");
        globalThis.__h22c_a1 = a1;
        globalThis.__h22c_d1 = d1;
        const singletonSame = (d1.get === d2.get) && (d1.set === d2.set) && (d1.get === d1.set);
        const calleeNonEnumNonCfg = (d1.enumerable === false) && (d1.configurable === false);

        const lenDesc = Object.getOwnPropertyDescriptor(a1, "length");
        const iterDesc = Object.getOwnPropertyDescriptor(a1, Symbol.iterator);
        const lenNonEnum = lenDesc.enumerable === false;
        const iterNonEnum = iterDesc.enumerable === false;

        let threwGet = false;
        let threwSet = false;
        try {{ void a1.callee; }} catch (e) {{ threwGet = (e instanceof TypeError); }}
        try {{ a1.callee = 1; }} catch (e) {{ threwSet = (e instanceof TypeError); }}

        const tagOk = Object.prototype.toString.call(a1) === "[object Arguments]";
        const spread = [...a1];
        const spreadOk = (spread.length === 3) && (spread[0] === {a}) && (spread[1] === {b}) && (spread[2] === "ok");
        const keysOk = Object.keys(a1).join(",") === "0,1,2";
        const iterSame = a1[Symbol.iterator] === a2[Symbol.iterator];

        let bigSum = 0;
        function sumMany() {{
            let s = 0;
            for (let i = 0; i < arguments.length; i++) s += arguments[i];
            return s;
        }}
        for (let i = 0; i < 5200; i++) {{
            bigSum += sumMany(1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18);
        }}

        [singletonSame, calleeNonEnumNonCfg, lenNonEnum, iterNonEnum, threwGet, threwSet, tagOk, spreadOk, keysOk, iterSame, bigSum].join("|");
        "#
    );
    let out1 = eval_str(&mut vm, &src);
    assert_eq!(
        out1,
        format!("true|true|true|true|true|true|true|true|true|true|{}", 5200 * 171)
    );

    // Force multiple GC sweeps and confirm cached Realm singletons remain live and identical.
    let _ = vm.collect_garbage();
    let _ = vm.collect_garbage();
    let nat_before = vm.native_fns.len();
    let str_before = vm.strings.len();

    let post_gc = eval_str(
        &mut vm,
        r#"
        "use strict";
        function grab2() { return arguments; }
        const a3 = grab2(10, 20);
        const d3 = Object.getOwnPropertyDescriptor(a3, "callee");
        const sameAfterGc = (d3.get === globalThis.__h22c_d1.get) && (d3.set === globalThis.__h22c_d1.set);
        const tagAfterGc = Object.prototype.toString.call(a3) === "[object Arguments]";
        const spreadAfterGc = ([...a3].join(",") === "10,20");
        const iterAfterGc = (a3[Symbol.iterator] === globalThis.__h22c_a1[Symbol.iterator]);
        let threwAfterGc = false;
        try { void a3.callee; } catch (e) { threwAfterGc = (e instanceof TypeError); }
        [sameAfterGc, tagAfterGc, spreadAfterGc, iterAfterGc, threwAfterGc].join("|");
        "#,
    );
    assert_eq!(post_gc, "true|true|true|true|true");
    assert!(
        vm.native_fns.len() <= nat_before + 16,
        "strict arguments must reuse %ThrowTypeError% singleton, got {} -> {}",
        nat_before,
        vm.native_fns.len()
    );
    assert!(
        vm.strings.len() <= str_before + 64,
        "strict arguments must reuse cached 'Arguments' string, got {} -> {}",
        str_before,
        vm.strings.len()
    );
}

#[test]
fn sloppy_vs_strict_arguments_callee_counterfactual() {
    let mut rng = 0x22C0_0001_5EED_0002u64;
    let x = ((splitmix64(&mut rng) & 0x03FF) | 5) as i64;
    let y = ((splitmix64(&mut rng) & 0x03FF) | 19) as i64;
    assert_ne!(x, y);

    let mut vm = new_browser_vm();
    let res = eval_str(
        &mut vm,
        &format!(
            r#"
            function sloppyFn(a, b) {{
                return [arguments.callee === sloppyFn, arguments.length, arguments[0] + arguments[1]].join(",");
            }}
            function strictFn(a, b) {{
                "use strict";
                try {{
                    void arguments.callee;
                    return "no-throw";
                }} catch (e) {{
                    return (e instanceof TypeError ? "TypeError" : "other") + "," + arguments.length + "," + (a + b);
                }}
            }}
            const s1 = sloppyFn({x}, {y});
            const s2 = strictFn({x}, {y});
            s1 + "|" + s2;
            "#
        ),
    );
    let expected_sloppy = format!("true,2,{}", x + y);
    let expected_strict = format!("TypeError,2,{}", x + y);
    assert_ne!(expected_sloppy, expected_strict);
    assert_eq!(res, format!("{expected_sloppy}|{expected_strict}"));
}

#[test]
fn strings_freelist_reuses_slots_and_resets_utf16_meta_cache() {
    let mut rng = 0x22C0_0001_5EED_0003u64;
    let salt = (splitmix64(&mut rng) & 0xFFFF) as u32;
    let mut vm = new_browser_vm();

    // Prime str_meta_cache with a non-ASCII 3-byte / 2-UTF16-unit string, let it die,
    // collect, then allocate an ASCII 3-byte / 3-UTF16-unit string to verify cache invalidation.
    let meta_check = eval_str(
        &mut vm,
        r#"
        globalThis.__pin = "keep_tail";
        let l1 = 0;
        for (let i = 0; i < 100; i++) {
            let tmp = "\u00e9!" + (i % 10);
            l1 = tmp.length;
        }
        String(l1);
        "#,
    );
    assert_eq!(meta_check, "3");
    let _ = vm.collect_garbage();

    let after_reuse = eval_str(
        &mut vm,
        r#"
        let sum = 0;
        for (let i = 0; i < 200; i++) {
            let s = "abc" + (i % 10);
            sum += s.length;
        }
        String(sum);
        "#,
    );
    assert_eq!(after_reuse, "800");

    // Confirm strings arena stays bounded across 50,000 temporary strings + arguments objects
    // even behind a live tail string (`globalThis.__tail`).
    let _ = eval_str(&mut vm, &format!(r#"globalThis.__tail = "anchor_{salt}";"#));
    let _ = vm.collect_garbage();
    let baseline_len = vm.strings.len();

    let mut total_len = 0i64;
    let mut after_first_batch = 0usize;
    for batch in 0..10u32 {
        let out = eval_str(
            &mut vm,
            &format!(
                r#"
                "use strict";
                function makeArg(v) {{ return arguments[0].length; }}
                let acc = 0;
                for (let i = 0; i < 5000; i++) {{
                    let tmp = "t" + {batch} + "_" + i;
                    acc += makeArg(tmp);
                }}
                String(acc);
                "#
            ),
        );
        total_len += out.parse::<i64>().unwrap_or(0);
        let _ = vm.collect_garbage();
        if batch == 0 {
            after_first_batch = vm.strings.len();
        }
    }
    let post_stress_len = vm.strings.len();
    assert_ne!(total_len, 0);
    // One batch creates ~15,000 intermediate strings before the explicit GC; across 10
    // batches (~150,000 total strings) behind a live tail anchor, the freelist must
    // reuse slots so batches 1..9 add near-zero growth instead of ~135,000 dead slots.
    assert!(
        post_stress_len <= after_first_batch + 256,
        "strings freelist leaked behind live tail: baseline={baseline_len}, batch0={after_first_batch}, post={post_stress_len}"
    );
    assert_ne!(
        after_first_batch,
        baseline_len,
        "expected batch 0 to allocate temporary strings"
    );
    assert_eq!(eval_str(&mut vm, "globalThis.__tail"), format!("anchor_{salt}"));
}

#[test]
fn weak_collections_retain_live_and_prune_dead_with_shape_weak_cache() {
    let mut rng = 0x22C0_0001_5EED_0004u64;
    let live_v = ((splitmix64(&mut rng) & 0x0FFF) | 17) as i64;
    let dead_v = ((splitmix64(&mut rng) & 0x0FFF) | 31) as i64;
    assert_ne!(live_v, dead_v);

    let mut vm = new_browser_vm();
    // Phase 1: GC with zero Weak* symbols interned (weak_syms == [None, None, None]).
    let _ = eval_str(&mut vm, r#"globalThis.__plain = { a: 1, b: 2 };"#);
    let _ = vm.collect_garbage();

    // Phase 2: introduce WeakMap + WeakSet + WeakRef across GCs so
    // shape_weak_cache invalidation on weak_syms transition is exercised directly.
    let setup = eval_str(
        &mut vm,
        &format!(
            r#"
            const wm = new WeakMap();
            const ws = new WeakSet();
            const liveKey = {{ id: 1 }};
            const wrLive = new WeakRef(liveKey);
            let wrDead;
            wm.set(liveKey, {live_v});
            ws.add(liveKey);
            {{
                let deadKey = {{ id: 2 }};
                wm.set(deadKey, {dead_v});
                ws.add(deadKey);
                wrDead = new WeakRef(deadKey);
                deadKey = null;
            }}
            globalThis.__wm = wm;
            globalThis.__ws = ws;
            globalThis.__liveKey = liveKey;
            globalThis.__wrLive = wrLive;
            globalThis.__wrDead = wrDead;
            // Allocate many plain objects sharing a shape to exercise shape_weak_cache hits.
            let acc = 0;
            for (let i = 0; i < 1000; i++) {{
                const o = {{ x: i, y: i + 1 }};
                acc += o.x;
            }}
            String(acc);
            "#
        ),
    );
    assert_eq!(setup, (0..1000).sum::<i64>().to_string());

    let _ = vm.collect_garbage();
    let _ = vm.collect_garbage();

    let check = eval_str(
        &mut vm,
        r#"
        const liveVal = globalThis.__wm.get(globalThis.__liveKey);
        const liveInWs = globalThis.__ws.has(globalThis.__liveKey);
        const liveDerefOk = (globalThis.__wrLive.deref() === globalThis.__liveKey);
        const deadDerefUndef = (globalThis.__wrDead.deref() === undefined);
        [liveVal, liveInWs, liveDerefOk, deadDerefUndef].join("|");
        "#,
    );
    assert_eq!(check, format!("{live_v}|true|true|true"));
    assert_ne!(
        eval_str(&mut vm, "String(globalThis.__wrLive.deref() === undefined)"),
        eval_str(&mut vm, "String(globalThis.__wrDead.deref() === undefined)"),
    );
}
