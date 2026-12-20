//! Counterfactual SplitMix64 laws for v0.0.2.6 Lane 2:
//! (1) Intrinsic-only W^X prototype guard vs mutable user prototype chains,
//! (2) Uniform (ns, local_name) Element.*AttributeNS & Element.prototype tear-offs,
//! (3) Transient GC burst skipping redundant sweeps & zero startup heap.

#![forbid(unsafe_code)]

use blindbrowser::compiler::reg_opt::build_try_sidetable;
use blindbrowser::reg_bytecode::RegOp;
use blindbrowser::reg_compiler::measure_compile;
use blindbrowser::{
    parse_html_sanitized, BrowserTab, JsPolicy, JsTrap, JsVal, RegVm,
};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn new_web_vm() -> RegVm {
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    vm
}

#[test]
fn splitmix64_proto_wx_intrinsic_vs_fresh_user_chain() {
    let mut rng = 0x2026_0226_0001_u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 11;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 70_000;
    assert_ne!(x1, x2);

    let mut vm = new_web_vm();
    let mut doc = parse_html_sanitized(
        "<!doctype html><html><body><span id='s'></span></body></html>",
    );

    let obj_proto = vm
        .eval_ts_with_doc("Object.prototype", Some(&mut doc))
        .expect("Object.prototype");
    let arr_proto = vm
        .eval_ts_with_doc("Array.prototype", Some(&mut doc))
        .expect("Array.prototype");
    let fresh_obj = vm
        .eval_ts_with_doc("({})", Some(&mut doc))
        .expect("fresh object");

    let obj_poid = obj_proto.as_obj_id().expect("Object.prototype oid");
    let arr_poid = arr_proto.as_obj_id().expect("Array.prototype oid");
    let fresh_oid = fresh_obj.as_obj_id().expect("fresh oid");
    assert!(vm.is_intrinsic_proto(obj_poid as usize));
    assert!(vm.is_intrinsic_proto(arr_poid as usize));
    assert!(!vm.is_intrinsic_proto(fresh_oid as usize));

    let eval_chain = |vm: &mut RegVm, d: &mut blindbrowser::Document, v: u64| -> String {
        let code = format!(
            r#"
            const base = {{ tag: "b_{v}", val: {v} }};
            const a = {{}};
            a.__proto__ = base;
            const b = {{}};
            Object.setPrototypeOf(b, base);
            const c = {{}};
            Object.setPrototypeOf(c, base);
            const cOwn = {{}};
            Object.defineProperty(cOwn, "__proto__", {{ value: base }});
            const k = "__proto__";
            const d = {{}};
            d.__proto__ = null;
            [
                a.val,
                a[k] === base,
                b.val,
                Object.getPrototypeOf(b) === base,
                c.tag,
                Object.getPrototypeOf(d) === null,
                d.toString === undefined,
                Object.getPrototypeOf(cOwn) === Object.prototype,
                cOwn["__proto__"] === base
            ].join("|")
            "#
        );
        let w = vm.eval_ts_with_doc(&code, Some(d)).expect("user proto chain");
        vm.format_word(w)
    };

    let r1 = eval_chain(&mut vm, &mut doc, x1);
    let r2 = eval_chain(&mut vm, &mut doc, x2);
    assert_eq!(r1, format!("{x1}|true|{x1}|true|b_{x1}|true|true|true|true"));
    assert_eq!(r2, format!("{x2}|true|{x2}|true|b_{x2}|true|true|true|true"));
    assert_ne!(r1, r2);

    for attack in [
        "Object.prototype.pwn = 1;",
        "Element.prototype.pwn = 1;",
        "const o = {}; o.__proto__.pwn = 1;",
        "Object.prototype.__proto__ = {};",
        "const o = {}; o.__proto__ = [];",
        "const o = {}; o.__proto__ = 1;",
        "const sp = document.getElementById('s'); sp.__proto__ = {};",
    ] {
        let res = vm.eval_ts_with_doc(attack, Some(&mut doc));
        assert_eq!(
            res,
            Err(JsTrap::PrototypePollutionBlocked),
            "must block attack: {attack}"
        );
    }
}

#[test]
fn splitmix64_elem_ns_attr_equivalence_and_proto_tearoff() {
    let mut rng = 0x2026_0226_0002_u64;
    let x1 = splitmix64(&mut rng) & 0xFFFF_FFFF;
    let x2 = (splitmix64(&mut rng) & 0xFFFF_FFFF) ^ 0x55AA_1234;
    assert_ne!(x1, x2);

    let mut vm = new_web_vm();
    let mut doc = parse_html_sanitized(
        "<!doctype html><html><body><svg><use id='u'></use></svg></body></html>",
    );

    let run_ns = |vm: &mut RegVm, d: &mut blindbrowser::Document, v: u64| -> String {
        let code = format!(
            r##"
            const el = document.getElementById("u");
            const xl = "http://www.w3.org/1999/xlink";
            const ns = "http://example.com/custom";
            el.setAttributeNS(xl, "xlink:href", "#icon_{v}");
            const viaAttr = el.getAttribute("xlink:href");
            const viaNs = el.getAttributeNS(xl, "href");
            const hasXl = el.hasAttributeNS(xl, "href");
            el.removeAttributeNS(xl, "href");
            const afterRm = el.hasAttributeNS(xl, "href");
            Element.prototype.setAttributeNS.call(el, ns, "c:val", "v_{v}");
            const tearVal = Element.prototype.getAttributeNS.call(el, ns, "val");
            el.removeAttributeNS(ns, "val");
            [viaAttr, viaNs, hasXl, afterRm, tearVal, el.hasAttributeNS(ns, "val")].join("|")
            "##
        );
        let w = vm.eval_ts_with_doc(&code, Some(d)).expect("elem attr NS");
        vm.format_word(w)
    };

    let o1 = run_ns(&mut vm, &mut doc, x1);
    let o2 = run_ns(&mut vm, &mut doc, x2);
    assert_eq!(o1, format!("#icon_{x1}|#icon_{x1}|true|false|v_{x1}|false"));
    assert_eq!(o2, format!("#icon_{x2}|#icon_{x2}|true|false|v_{x2}|false"));
    assert_ne!(o1, o2);
}

#[test]
fn gc_transient_burst_and_zero_startup_heap() {
    let bare = RegVm::new(JsPolicy::default());
    assert_eq!(bare.heap_len(), 0);

    let mut rng = 0x2026_0226_0003_u64;
    let s1 = (splitmix64(&mut rng) % 97) + 3;
    let s2 = (splitmix64(&mut rng) % 97) + 113;
    assert_ne!(s1, s2);

    let run_burst = |seed: u64| -> (String, usize) {
        let mut policy = JsPolicy::default();
        policy.max_heap_objects = 2048;
        let mut vm = RegVm::new(policy);
        let code = format!(
            r#"
            let acc = 0;
            for (let i = 0; i < 600; i++) {{
                const tmp = {{ a: i + {seed}, b: [i, i + 1] }};
                acc = (acc + tmp.a + tmp.b[1]) % 1000003;
            }}
            acc
            "#
        );
        let res = vm.eval_ts(&code).expect("transient burst");
        (vm.format_word(res), vm.heap_len())
    };

    let (r1, h1) = run_burst(s1);
    let (r2, h2) = run_burst(s2);
    assert_ne!(r1, r2);
    assert!(h1 < 2048, "live heap must remain bounded: {h1}");
    assert!(h2 < 2048, "live heap must remain bounded: {h2}");
}

#[test]
fn splitmix64_computed_proto_write_and_has_own_proto_laws() {
    let mut rng = 0x2026_0226_0004_u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 17;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 80_000;
    assert_ne!(x1, x2);

    let mut vm = new_web_vm();
    let mut doc = parse_html_sanitized(
        "<!doctype html><html><body><div id='box'></div></body></html>",
    );

    let eval_user_case = |vm: &mut RegVm, d: &mut blindbrowser::Document, v: u64| -> String {
        let setup = format!(
            r#"
            const p = {{ v: {v} }};
            const o = {{}};
            const k = "__proto__";
            o[k] = p;
            const d = {{}};
            Object.setPrototypeOf(d, p);
            const dOwn = {{}};
            Object.defineProperty(dOwn, "__proto__", {{ value: p }});
            const ev = new Event("e");
            [
                o.v,
                o.hasOwnProperty("__proto__"),
                Object.prototype.hasOwnProperty.call(o, "__proto__"),
                o.propertyIsEnumerable("__proto__"),
                ev.hasOwnProperty("__proto__"),
                document.hasOwnProperty("__proto__"),
                d.v,
                Object.getPrototypeOf(dOwn) === Object.prototype,
                Object.hasOwn(dOwn, "__proto__")
            ].join("|")
            "#
        );
        let w = vm.eval_ts_with_doc(&setup, Some(d)).expect("user computed proto & hasOwnProperty");
        vm.format_word(w)
    };

    let s1 = eval_user_case(&mut vm, &mut doc, x1);
    let s2 = eval_user_case(&mut vm, &mut doc, x2);
    assert_eq!(s1, format!("{x1}|false|false|false|false|false|{x1}|true|true"));
    assert_eq!(s2, format!("{x2}|false|false|false|false|false|{x2}|true|true"));
    assert_ne!(s1, s2);

    for blocked in [
        "const k = '__proto__'; Object.prototype[k] = {};",
        "const k = '__proto__'; Element.prototype[k] = {};",
        "Object.defineProperty(Object.prototype, '__proto__', { get: () => 1 });",
        "const o = {}; const k = '__proto__'; o[k] = 1;",
        "const o = {}; const k = '__proto__'; o[k] = [];",
    ] {
        let res = vm.eval_ts_with_doc(blocked, Some(&mut doc));
        assert_eq!(
            res,
            Err(JsTrap::PrototypePollutionBlocked),
            "must block intrinsic/unsafe proto write: {blocked}"
        );
    }
}

#[test]
fn splitmix64_symbol_prototype_description_and_wx_law() {
    let mut rng = 0x2026_0226_0005_u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) + 101;
    let x2 = (splitmix64(&mut rng) & 0xFFFF_FFFF) + 1_000_003;
    assert_ne!(x1, x2);

    let mut vm = new_web_vm();
    let run_sym = |vm: &mut RegVm, seed: u64| -> String {
        let code = format!(
            r#"
            const hasDesc = "description" in Symbol.prototype;
            const desc = Object.getOwnPropertyDescriptor(Symbol.prototype, "description");
            const sNamed = Symbol("sym_{seed}");
            const sEmpty = Symbol("");
            const sNone = Symbol();
            let nonSymErr = "none";
            try {{
                desc.get.call({{}});
            }} catch (e) {{
                nonSymErr = String(e).includes("TypeError") ? "TypeError" : String(e);
            }}
            [
                hasDesc,
                typeof desc.get === "function",
                sNamed.description,
                desc.get.call(sNamed),
                sEmpty.description === "",
                sNone.description === undefined,
                nonSymErr
            ].join("|")
            "#
        );
        let w = vm.eval_ts(&code).expect("Symbol.prototype.description");
        vm.format_word(w)
    };

    let o1 = run_sym(&mut vm, x1);
    let o2 = run_sym(&mut vm, x2);
    assert_eq!(o1, format!("true|true|sym_{x1}|sym_{x1}|true|true|TypeError"));
    assert_eq!(o2, format!("true|true|sym_{x2}|sym_{x2}|true|true|TypeError"));
    assert_ne!(o1, o2);

    assert!(matches!(
        vm.eval_ts("Object.getOwnPropertyDescriptor(Symbol.prototype, 'description').get.call({})"),
        Err(JsTrap::TypeError(_))
    ));

    for wx_attack in [
        "Symbol.prototype.description = 'pwn';",
        "Symbol.prototype.pwn = 1;",
        "Object.defineProperty(Symbol.prototype, 'description', { value: 'pwn' });",
    ] {
        assert_eq!(
            vm.eval_ts(wx_attack),
            Err(JsTrap::PrototypePollutionBlocked),
            "PrimordialCore W^X must reject: {wx_attack}"
        );
    }
}

#[test]
fn splitmix64_es2025_set_prototype_methods_and_wx_law() {
    let mut rng = 0x2026_0226_0006_u64;
    let a = (splitmix64(&mut rng) & 0xFFFF) + 10;
    let b = (splitmix64(&mut rng) & 0xFFFF) + 70_000;
    let c = (splitmix64(&mut rng) & 0xFFFF) + 140_000;
    let d = (splitmix64(&mut rng) & 0xFFFF) + 210_000;
    assert_ne!(a, b);
    assert_ne!(c, d);

    let mut vm = new_web_vm();
    let run_set = |vm: &mut RegVm, k1: u64, k2: u64| -> String {
        let code = format!(
            r#"
            const x = {k1};
            const y = {k2};
            const z = x + y + 1;
            const s1 = new Set([x, y]);
            const s2 = new Set([y, z]);
            const setLike = {{
                size: 2,
                has(v) {{ return v === y || v === z; }},
                keys() {{ return [y, z].values(); }}
            }};
            const u = Array.from(s1.union(s2)).join(",");
            const inter = Array.from(s1.intersection(setLike)).join(",");
            const diff = Array.from(s1.difference(setLike)).join(",");
            const symDiff = Array.from(s1.symmetricDifference(s2)).join(",");
            const subOk = new Set([x]).isSubsetOf(s1);
            const subNo = s1.isSubsetOf(s2);
            const supOk = s1.isSupersetOf(new Set([y]));
            const supNo = s1.isSupersetOf(s2);
            const disjOk = new Set([x]).isDisjointFrom(setLike);
            const disjNo = s1.isDisjointFrom(s2);
            const tear = Array.from(Set.prototype.union.call(s1, setLike)).join(",");
            const protoFlags = [
                "union" in Set.prototype,
                "intersection" in Set.prototype,
                "difference" in Set.prototype,
                "symmetricDifference" in Set.prototype,
                "isSubsetOf" in Set.prototype,
                "isSupersetOf" in Set.prototype,
                "isDisjointFrom" in Set.prototype
            ].every(Boolean);
            [
                protoFlags, u, inter, diff, symDiff,
                subOk, subNo, supOk, supNo, disjOk, disjNo, tear
            ].join("|")
            "#
        );
        let w = vm.eval_ts(&code).expect("ES2025 Set methods");
        vm.format_word(w)
    };

    let r1 = run_set(&mut vm, a, b);
    let r2 = run_set(&mut vm, c, d);
    let z1 = a + b + 1;
    let z2 = c + d + 1;
    assert_eq!(
        r1,
        format!("true|{a},{b},{z1}|{b}|{a}|{a},{z1}|true|false|true|false|true|false|{a},{b},{z1}")
    );
    assert_eq!(
        r2,
        format!("true|{c},{d},{z2}|{d}|{c}|{c},{z2}|true|false|true|false|true|false|{c},{d},{z2}")
    );
    assert_ne!(r1, r2);

    assert!(matches!(
        vm.eval_ts("Object.getOwnPropertyDescriptor(Symbol.prototype, 'description').get.call({})"),
        Err(JsTrap::TypeError(_))
    ));

    for wx_attack in [
        "Set.prototype.union = () => 1;",
        "Set.prototype.pwn = 1;",
    ] {
        assert_eq!(
            vm.eval_ts(wx_attack),
            Err(JsTrap::PrototypePollutionBlocked),
            "PrimordialCore W^X must protect Set.prototype: {wx_attack}"
        );
    }
}

#[test]
fn splitmix64_string_normalize_and_range_error_law() {
    let mut rng = 0x2026_0226_0007_u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 5;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 70_005;
    assert_ne!(x1, x2);

    let mut vm = new_web_vm();
    let run_norm = |vm: &mut RegVm, seed: u64| -> String {
        let code = format!(
            r#"
            const nfd = "e\u0301_{seed}";
            const nfc = "\u00e9_{seed}";
            const lig = "\uFB01_{seed}";
            const jamo = "\u1100\u1161_{seed}";
            const hangul = "\uAC00_{seed}";
            let rangeName = "none";
            try {{
                nfc.normalize("BAD_{seed}");
            }} catch (e) {{
                rangeName = e.name;
            }}
            [
                nfd.normalize() === nfc,
                nfd.normalize("NFC") === nfc,
                nfc.normalize("NFD") === nfd,
                lig.normalize("NFC") === lig,
                lig.normalize("NFD") === lig,
                lig.normalize("NFKC") === "fi_{seed}",
                lig.normalize("NFKD") === "fi_{seed}",
                jamo.normalize("NFC") === hangul,
                hangul.normalize("NFD") === jamo,
                rangeName,
                "{seed}_" + nfc.normalize("NFKC")
            ].join("|")
            "#
        );
        let w = vm.eval_ts(&code).expect("String.prototype.normalize");
        vm.format_word(w)
    };

    let o1 = run_norm(&mut vm, x1);
    let o2 = run_norm(&mut vm, x2);
    assert!(o1.starts_with("true|true|true|true|true|true|true|true|true|RangeError|"));
    assert!(o2.starts_with("true|true|true|true|true|true|true|true|true|RangeError|"));
    assert_ne!(o1, o2);
}

#[test]
fn splitmix64_add_event_listener_abort_signal_law() {
    let mut rng = 0x2026_0226_0008_u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 19;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 80_019;
    assert_ne!(x1, x2);

    let mut vm = new_web_vm();
    let mut doc = parse_html_sanitized(
        "<!doctype html><html><body><button id='btn'>Go</button></body></html>",
    );

    let run_abort = |vm: &mut RegVm, d: &mut blindbrowser::Document, seed: u64| -> String {
        let code = format!(
            r#"
            const btn = document.getElementById("btn");
            const ac = new AbortController();
            let getterHits = 0;
            let activeHits = 0;
            let preAbortedHits = 0;
            const opts = {{
                get signal() {{
                    getterHits++;
                    return ac.signal;
                }}
            }};
            const fnActive = () => {{ activeHits += {seed}; }};
            btn.addEventListener("ping_{seed}", fnActive, opts);
            btn.dispatchEvent(new Event("ping_{seed}"));
            const beforeAbort = activeHits;
            ac.abort();
            btn.dispatchEvent(new Event("ping_{seed}"));
            const afterAbort = activeHits;

            const preAc = new AbortController();
            preAc.abort();
            btn.addEventListener(
                "ping_{seed}",
                () => {{ preAbortedHits++; }},
                {{ signal: preAc.signal }}
            );
            btn.dispatchEvent(new Event("ping_{seed}"));
            [getterHits, beforeAbort, afterAbort, preAbortedHits].join("|")
            "#
        );
        let w = vm.eval_ts_with_doc(&code, Some(d)).expect("AbortSignal addEventListener");
        vm.format_word(w)
    };

    let o1 = run_abort(&mut vm, &mut doc, x1);
    let o2 = run_abort(&mut vm, &mut doc, x2);
    assert_eq!(o1, format!("1|{x1}|{x1}|0"));
    assert_eq!(o2, format!("1|{x2}|{x2}|0"));
    assert_ne!(o1, o2);
}

#[test]
fn splitmix64_pending_import_async_await_try_catch_and_gc_law() {
    let mut rng = 0x2026_0226_0009_u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 31;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 90_031;
    assert_ne!(x1, x2);

    let run_async = |seed: u64| -> String {
        let mut tab = BrowserTab::new(1024, 720);
        tab.set_cooperative_event_loop(true);
        tab.set_async_fetch_enabled(true);
        let html = "<!doctype html><html><body><div id='a'></div></body></html>";
        tab.load_page("https://app.blindlabs.test/", html, "", JsPolicy::default())
            .expect("load async test page");

        let script = format!(
            r#"
            window.__asyncOut = "pending";
            function delayVal(v) {{
                return new Promise((resolve) => setTimeout(() => resolve(v), 5));
            }}
            function delayErr(msg) {{
                return new Promise((_, reject) => setTimeout(() => reject(msg), 5));
            }}
            async function pipeline(s) {{
                const mod = await import("/lazy_mod.js");
                const hop1 = await delayVal(s + mod.base);
                const hop2 = await delayVal(hop1 * 2);
                let caught = "none";
                try {{
                    await delayErr("err_" + s);
                }} catch (e) {{
                    caught = String(e);
                }}
                return hop2 + "|" + caught;
            }}
            pipeline({seed}).then((res) => {{ window.__asyncOut = res; }});
            window.__asyncOut
            "#
        );
        let initial = tab.eval_zerojs(&script).expect("start async pipeline");
        assert_eq!(initial, JsVal::Str("pending".to_string()));

        // Force GC across the suspended async frame before resolving pending import().
        let _ = tab.tick_event_loop(1, 1024.0, 720.0, 50_000);
        let _ = tab.eval_zerojs(
            "for (let i = 0; i < 64; i++) { ({ dead: [i, i + 1] }); }",
        );
        tab.vm_mut().collect_garbage();

        let pending = tab.pending_module_urls();
        assert!(
            pending.iter().any(|u| u == "https://app.blindlabs.test/lazy_mod.js"),
            "pending import() must surface suspended module URL: {pending:?}"
        );
        tab.deliver_module_source(
            "https://app.blindlabs.test/lazy_mod.js",
            "export const base = 7;",
        );
        let _ = tab.tick_event_loop(2, 1024.0, 720.0, 50_000);
        tab.vm_mut().collect_garbage();
        let _ = tab.tick_event_loop(10, 1024.0, 720.0, 50_000);
        tab.vm_mut().collect_garbage();
        let _ = tab.tick_event_loop(20, 1024.0, 720.0, 50_000);
        tab.vm_mut().collect_garbage();
        let _ = tab.tick_event_loop(30, 1024.0, 720.0, 50_000);
        let _ = tab.tick_event_loop(40, 1024.0, 720.0, 50_000);
        assert!(
            tab.hydration_faults().is_empty(),
            "unexpected hydration faults: {:?}",
            tab.hydration_faults()
        );

        match tab.eval_zerojs("window.__asyncOut").expect("read asyncOut") {
            JsVal::Str(s) => s,
            other => panic!("expected async string result, got {other:?}"),
        }
    };

    let r1 = run_async(x1);
    let r2 = run_async(x2);
    assert_eq!(r1, format!("{}|err_{x1}", (x1 + 7) * 2));
    assert_eq!(r2, format!("{}|err_{x2}", (x2 + 7) * 2));
    assert_ne!(r1, r2);
}

#[test]
fn splitmix64_eval_opt_equals_eval_lazy_loop_vs_loop_free_law() {
    let mut rng = 0x2026_0226_000A_u64;
    let x1 = (splitmix64(&mut rng) & 0xFF) + 3;
    let x2 = (splitmix64(&mut rng) & 0xFF) + 303;
    assert_ne!(x1, x2);

    let mut straight_lines = String::new();
    for i in 0..90 {
        straight_lines.push_str(&format!("  acc = (acc + x + {i}) % 1000003;\n"));
    }

    let make_src = |seed: u64| -> String {
        format!(
            r#"
            function singleBlock(x) {{
                const a = 1234;
                const b = 4321;
                return (a + b) + x;
            }}
            function bigLoopFree(x) {{
                const a = 1234;
                const b = 4321;
                let acc = {seed} + (a + b);
            {straight_lines}
                return acc;
            }}
            function bigWithLoop(x) {{
                const a = 1234;
                const b = 4321;
                let acc = {seed} + (a + b);
                for (let i = 0; i < 1; i++) {{
                    acc = acc + i;
                }}
            {straight_lines}
                return acc;
            }}
            [singleBlock({seed}), bigLoopFree({seed}), bigWithLoop({seed})].join("|")
            "#
        )
    };

    let expected = |seed: u64| -> String {
        let sb = seed + 5555;
        let mut acc = seed + 5555;
        for i in 0..90u64 {
            acc = (acc + seed + i) % 1_000_003;
        }
        format!("{sb}|{acc}|{acc}")
    };

    let run_case = |seed: u64| -> String {
        let src = make_src(seed);
        let eager_stats = measure_compile(&src, false).expect("eager measure");
        let lazy_stats = measure_compile(&src, true).expect("lazy measure");
        assert!(lazy_stats.stubs >= 3);
        assert_eq!(eager_stats.stubs, 0);

        let mut vm = new_web_vm();
        let w = vm.eval_ts(&src).expect("eval_ts");
        let out = vm.format_word(w);

        let single_p = vm
            .protos
            .iter()
            .find(|p| p.code.param_count == 1 && p.code.ops.len() >= 6 && p.code.ops.len() < 40)
            .expect("singleBlock proto");
        assert!(
            single_p
                .code
                .ops
                .iter()
                .any(|i| i.op_u8() == RegOp::LoadInt as u8 && i.sbx() == 5555),
            "single-block reg_opt must fold 1234+4321"
        );

        let loop_free_p = vm
            .protos
            .iter()
            .find(|p| {
                p.code.param_count == 1
                    && p.code.ops.len() > 256
                    && !p.code.ops.iter().any(|i| i.op_u8() == RegOp::ForLoopRange as u8)
            })
            .expect("bigLoopFree proto");
        assert!(
            !loop_free_p
                .code
                .ops
                .iter()
                .any(|i| i.op_u8() == RegOp::LoadInt as u8 && i.sbx() == 5555),
            "loop-free >256-op function must skip reg_opt"
        );

        let loop_p = vm
            .protos
            .iter()
            .find(|p| {
                p.code.param_count == 1
                    && p.code.ops.len() > 256
                    && p.code.ops.iter().any(|i| i.op_u8() == RegOp::ForLoopRange as u8)
            })
            .expect("bigWithLoop proto");
        let _ = build_try_sidetable(&loop_p.code.ops);
        assert!(
            loop_p
                .code
                .ops
                .iter()
                .any(|i| i.op_u8() == RegOp::LoadInt as u8 && i.sbx() == 5555),
            "loop >256-op function must run reg_opt constant folding"
        );
        out
    };

    let o1 = run_case(x1);
    let o2 = run_case(x2);
    assert_eq!(o1, expected(x1));
    assert_eq!(o2, expected(x2));
    assert_ne!(o1, o2);
}

#[test]
fn splitmix64_github_repo_popover_and_ce_delegate_law() {
    let mut rng = 0x2026_0226_000B_u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 23;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 70_023;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_web_vm();
        let mut doc = parse_html_sanitized(
            "<!doctype html><html><body><div id='wrap' class='box'>\
             <turbo-frame id='tf'></turbo-frame></div></body></html>",
        );
        let code = format!(
            r#"
            function patchProto(e, t, i) {{
                let n = e[t];
                Object.defineProperty(e, t, {{
                    value(e) {{
                        return n.call(this, i(e));
                    }}
                }});
            }}
            function rewrite(s) {{
                return s ? s.replace(":popover-open", ".popover-open") : s;
            }}
            patchProto(Document.prototype, "querySelector", rewrite);
            patchProto(Document.prototype, "querySelectorAll", rewrite);
            patchProto(Element.prototype, "querySelector", rewrite);
            patchProto(Element.prototype, "querySelectorAll", rewrite);
            patchProto(Element.prototype, "matches", rewrite);
            patchProto(Element.prototype, "closest", rewrite);
            patchProto(DocumentFragment.prototype, "querySelectorAll", rewrite);

            const div = document.getElementById("wrap");
            const m1 = div.matches(".box");
            const m2 = Element.prototype.matches.call(div, ".box");
            const q1 = div.querySelectorAll("turbo-frame").length;

            (() => {{
                const e = HTMLElement;
                window.HTMLElement = ({{
                    HTMLElement: function() {{
                        return Reflect.construct(e, [], this.constructor);
                    }}
                }}).HTMLElement;
                HTMLElement.prototype = e.prototype;
                HTMLElement.prototype.constructor = HTMLElement;
                Object.setPrototypeOf(HTMLElement, e);
            }})();

            class Delegate {{
                constructor(el) {{
                    this.el = el;
                    this.seed = {seed};
                }}
                connect() {{
                    this.el.setAttribute("data-connected", String(this.seed));
                }}
            }}
            class FrameElement extends HTMLElement {{
                constructor() {{
                    super();
                    this.loaded = Promise.resolve();
                    this.delegate = new FrameElement.delegateConstructor(this);
                }}
                connectedCallback() {{
                    this.delegate.connect();
                }}
            }}
            FrameElement.delegateConstructor = Delegate;
            customElements.define("turbo-frame", FrameElement);
            const tf = document.getElementById("tf");
            [m1, m2, q1, tf.getAttribute("data-connected")].join("|")
            "#
        );
        let w = vm.eval_ts_with_doc(&code, Some(&mut doc)).expect("popover + ce delegate");
        vm.format_word(w)
    };

    let o1 = run_case(x1);
    let o2 = run_case(x2);
    assert_eq!(o1, format!("true|true|1|{x1}"));
    assert_eq!(o2, format!("true|true|1|{x2}"));
    assert_ne!(o1, o2);
}

#[test]
fn splitmix64_json_depth_48_vs_300_bounded_error_law() {
    let mut rng = 0x2026_0226_000C_u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 41;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 70_041;
    assert_ne!(x1, x2);

    let make_nested_json = |depth: usize, leaf: u64| -> String {
        let mut s = String::with_capacity(depth * 2 + 24);
        for _ in 0..depth {
            s.push('[');
        }
        s.push_str(&leaf.to_string());
        for _ in 0..depth {
            s.push(']');
        }
        s
    };

    let run_depth_48 = |seed: u64| -> String {
        let mut vm = new_web_vm();
        let payload = make_nested_json(48, seed);
        let code = format!(
            r#"
            const raw = '{payload}';
            const parsed = JSON.parse(raw);
            let cur = parsed;
            for (let i = 0; i < 48; i++) cur = cur[0];
            const back = JSON.stringify(parsed);
            [cur, back === raw].join("|")
            "#
        );
        let w = vm.eval_ts(&code).expect("depth 48 JSON");
        vm.format_word(w)
    };

    let o1 = run_depth_48(x1);
    let o2 = run_depth_48(x2);
    assert_eq!(o1, format!("{x1}|true"));
    assert_eq!(o2, format!("{x2}|true"));
    assert_ne!(o1, o2);

    let mut vm_deep = new_web_vm();
    let deep_json = make_nested_json(300, x1);
    let parse_err = vm_deep.eval_ts(&format!("JSON.parse('{deep_json}')"));
    assert!(
        matches!(parse_err, Err(JsTrap::ParseError(_))),
        "depth 300 JSON.parse must fail with bounded ParseError: {parse_err:?}"
    );
    let str_err = vm_deep.eval_ts(
        "let o = 1; for (let i = 0; i < 300; i++) o = { n: o }; JSON.stringify(o);",
    );
    assert!(
        matches!(str_err, Err(JsTrap::RuntimeError(_))),
        "depth 300 JSON.stringify must fail with bounded RuntimeError: {str_err:?}"
    );
}

#[test]
fn splitmix64_link_and_base_href_resolution_law() {
    let mut rng = 0x2026_0226_000D_u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 53;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 80_053;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_web_vm();
        vm.set_page_url("https://app.blindlabs.test/repo/tree/main");
        let html = format!(
            "<!doctype html><html><head>\
             <link id='lnk' rel='stylesheet' href='/assets/app_{seed}.css'>\
             </head><body></body></html>"
        );
        let mut doc = blindbrowser::html5_tree::parse_html5(&html);
        let code = format!(
            r#"
            const inert = document.implementation.createHTMLDocument("");
            const bs = inert.createElement("base");
            bs.setAttribute("href", "sub/dir_{seed}/index.html");
            inert.head.appendChild(bs);
            const lnk = document.getElementById("lnk");
            [
                bs.getAttribute("href"),
                bs.href,
                lnk.getAttribute("href"),
                lnk.href
            ].join("|")
            "#
        );
        let w = vm.eval_ts_with_doc(&code, Some(&mut doc)).expect("link/base href");
        vm.format_word(w)
    };

    let o1 = run_case(x1);
    let o2 = run_case(x2);
    assert_eq!(
        o1,
        format!(
            "sub/dir_{x1}/index.html|https://app.blindlabs.test/repo/tree/sub/dir_{x1}/index.html|\
             /assets/app_{x1}.css|https://app.blindlabs.test/assets/app_{x1}.css"
        )
    );
    assert_eq!(
        o2,
        format!(
            "sub/dir_{x2}/index.html|https://app.blindlabs.test/repo/tree/sub/dir_{x2}/index.html|\
             /assets/app_{x2}.css|https://app.blindlabs.test/assets/app_{x2}.css"
        )
    );
    assert_ne!(o1, o2);
}

#[test]
fn splitmix64_object_create_array_and_gc_fn_props_back_law() {
    let mut rng = 0x2026_0226_000E_u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 67;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 90_067;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_web_vm();
        let setup = format!(
            r#"
            const arr = [{seed}, {seed} + 1, {seed} + 2];
            const sub = Object.create(arr);
            sub.tag = "arr_{seed}";
            function carrier() {{ return {seed}; }}
            carrier.meta = {{ id: {seed} + 10 }};
            globalThis.__liveSub = sub;
            globalThis.__liveCarrier = carrier;
            for (let i = 0; i < 64; i++) {{
                const deadFn = function() {{ return i; }};
                deadFn.scratch = {{ k: i }};
            }}
            "ok"
            "#
        );
        let _ = vm.eval_ts(&setup).expect("setup Object.create(arr) + fn_props_back");
        let _reclaimed = vm.collect_garbage();
        let check = r#"
            const sub = globalThis.__liveSub;
            const c = globalThis.__liveCarrier;
            const sliced = sub.slice(0);
            [
                sub.tag,
                sub.length,
                sliced.length,
                sliced[0],
                sliced[2],
                c(),
                c.meta.id
            ].join("|")
        "#;
        let w = vm.eval_ts(check).expect("after GC check");
        vm.format_word(w)
    };

    let o1 = run_case(x1);
    let o2 = run_case(x2);
    assert_eq!(o1, format!("arr_{x1}|3|3|{x1}|{}|{x1}|{}", x1 + 2, x1 + 10));
    assert_eq!(o2, format!("arr_{x2}|3|3|{x2}|{}|{x2}|{}", x2 + 2, x2 + 10));
    assert_ne!(o1, o2);
}

#[test]
fn splitmix64_define_property_on_object_create_node_proto_law() {
    let mut rng = 0x2026_0226_000F_u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 79;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 100_079;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_web_vm();
        let code = format!(
            r#"
            const nodeLike = Object.create(Node.prototype);
            Object.defineProperty(nodeLike, "nodeType", {{
                value: {seed},
                writable: true,
                configurable: true
            }});
            Object.defineProperty(nodeLike, "customVal", {{
                value: "n_{seed}",
                enumerable: true
            }});
            [
                Object.getPrototypeOf(nodeLike) === Node.prototype,
                nodeLike.nodeType,
                nodeLike.customVal,
                Object.prototype.hasOwnProperty.call(nodeLike, "nodeType")
            ].join("|")
            "#
        );
        let w = vm.eval_ts(&code).expect("defineProperty on Object.create(Node.prototype)");
        vm.format_word(w)
    };

    let o1 = run_case(x1);
    let o2 = run_case(x2);
    assert_eq!(o1, format!("true|{x1}|n_{x1}|true"));
    assert_eq!(o2, format!("true|{x2}|n_{x2}|true"));
    assert_ne!(o1, o2);

    let mut vm_wx = new_web_vm();
    assert_eq!(
        vm_wx.eval_ts("Object.defineProperty(Node.prototype, '__proto__', { value: {} });"),
        Err(JsTrap::PrototypePollutionBlocked)
    );
}

#[test]
fn splitmix64_class_decl_outer_mutability_and_super_proto_law() {
    let mut rng = 0x2026_0226_0010_u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 89;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 110_089;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_web_vm();
        let code = format!(
            r#"
            class BaseCls {{
                constructor(v) {{ this.v = v; }}
                val() {{ return this.v; }}
            }}
            class SubCls extends BaseCls {{
                double() {{ return this.val() * 2; }}
            }}
            const protoMatch = Object.getPrototypeOf(SubCls) === BaseCls;
            const inst = new SubCls({seed});
            const doubled = inst.double();
            const orig = SubCls;
            SubCls = function(v) {{ return {{ custom: v + 3 }}; }};
            const replaced = new SubCls({seed});
            [protoMatch, doubled, orig !== SubCls, replaced.custom].join("|")
            "#
        );
        let w = vm.eval_ts(&code).expect("ClassDecl mutability & super proto");
        vm.format_word(w)
    };

    let o1 = run_case(x1);
    let o2 = run_case(x2);
    assert_eq!(o1, format!("true|{}|true|{}", x1 * 2, x1 + 3));
    assert_eq!(o2, format!("true|{}|true|{}", x2 * 2, x2 + 3));
    assert_ne!(o1, o2);
}

#[test]
fn splitmix64_gc_freelist_user_class_proto_and_ce_non_recursion_law() {
    let mut rng = 0x2026_0226_0011_u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 97;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 120_097;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut policy = JsPolicy::default();
        policy.max_heap_objects = 1024;
        let mut vm = RegVm::new(policy);
        vm.install_web_apis();
        let mut doc = parse_html_sanitized(
            "<!doctype html><html><body><x-widget id='xw'></x-widget></body></html>",
        );
        let code = format!(
            r#"
            for (let i = 0; i < 420; i++) {{
                const dead = {{ idx: i, arr: [i, i + 1] }};
            }}
            class UserBaseClass {{
                constructor(v) {{ this.v = v; }}
            }}
            const ub = new UserBaseClass({seed});
            const protoOk = Object.getPrototypeOf(ub) === UserBaseClass.prototype;

            (() => {{
                const orig = HTMLElement;
                window.HTMLElement = function() {{
                    return Reflect.construct(orig, [], this.constructor);
                }};
                HTMLElement.prototype = orig.prototype;
                HTMLElement.prototype.constructor = HTMLElement;
                Object.setPrototypeOf(HTMLElement, orig);
            }})();

            class WidgetElement extends HTMLElement {{
                constructor() {{
                    super();
                    this.seed = {seed};
                }}
                connectedCallback() {{
                    this.setAttribute("data-seed", String(this.seed));
                }}
            }}
            customElements.define("x-widget", WidgetElement);
            const xw = document.getElementById("xw");
            [protoOk, ub.v, xw.getAttribute("data-seed")].join("|")
            "#
        );
        let w = vm.eval_ts_with_doc(&code, Some(&mut doc)).expect("gc freelist + CE non-recursion");
        vm.format_word(w)
    };

    let o1 = run_case(x1);
    let o2 = run_case(x2);
    assert_eq!(o1, format!("true|{x1}|{x1}"));
    assert_eq!(o2, format!("true|{x2}|{x2}"));
    assert_ne!(o1, o2);
}

#[test]
fn splitmix64_es2015_generator_yield_star_throw_return_and_gc_law() {
    let mut rng = 0x2026_0226_0012_u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 103;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 130_103;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_web_vm();
        let setup = format!(
            r#"
            function nonGen(yield) {{ return yield + 1; }}
            function* treeWalk(n, base) {{
                if (n <= 0) {{
                    yield base;
                    return base * 2;
                }}
                yield n + base;
                const innerRet = yield* treeWalk(n - 1, base);
                yield innerRet + 1;
                return innerRet + 2;
            }}
            const walked = [];
            for (const v of treeWalk(2, {seed})) {{
                walked.push(v);
            }}

            function* interactive(init) {{
                const a = yield init + 10;
                let caught = "none";
                try {{
                    yield a + 20;
                }} catch (e) {{
                    caught = String(e);
                }}
                const b = yield caught;
                return b + init;
            }}
            globalThis.__liveGen = interactive({seed});
            const s1 = globalThis.__liveGen.next();
            const s2 = globalThis.__liveGen.next({seed} + 5);

            for (let i = 0; i < 64; i++) {{
                function* tempGen(k) {{ yield k; yield k + 1; }}
                const tg = tempGen(i);
                tg.next();
            }}
            [walked.join(","), s1.value, s1.done, s2.value, s2.done, nonGen({seed})].join("|")
            "#
        );
        let pre = vm.eval_ts(&setup).expect("generator pre-GC");
        let pre_str = vm.format_word(pre);
        let _reclaimed = vm.collect_garbage();

        let cont = format!(
            r#"
            const freshAfterGc = {{ marker: {seed} }};
            const s3 = globalThis.__liveGen.throw("boom_{seed}");
            const s4 = globalThis.__liveGen.next({seed} + 100);
            const s5 = globalThis.__liveGen.next();

            function* earlyRet(v) {{ yield v; yield v + 1; }}
            const gRet = earlyRet({seed});
            const r1 = gRet.next();
            const r2 = gRet.return({seed} + 77);
            const r3 = gRet.next();

            function* uncaughtGen(v) {{ yield v; }}
            const gUnc = uncaughtGen({seed});
            gUnc.next();
            let uncaughtMsg = "none";
            try {{
                gUnc.throw("uncaught_{seed}");
            }} catch (e) {{
                uncaughtMsg = String(e);
            }}
            const afterUnc = gUnc.next();

            let newErr = "none";
            try {{
                new earlyRet({seed});
            }} catch (e) {{
                newErr = String(e).includes("TypeError") ? "TypeError" : String(e);
            }}

            let ceDupTag = "none";
            let ceDupCtor = "none";
            class DupEl_{seed} extends HTMLElement {{}}
            class OtherEl_{seed} extends HTMLElement {{}}
            customElements.define("dup-el-{seed}", DupEl_{seed});
            try {{
                customElements.define("dup-el-{seed}", OtherEl_{seed});
            }} catch (e) {{
                ceDupTag = [e instanceof DOMException, e.name, e.code].join(":");
            }}
            try {{
                customElements.define("dup-ctor-{seed}", DupEl_{seed});
            }} catch (e) {{
                ceDupCtor = [e instanceof DOMException, e.name, e.code].join(":");
            }}

            let rawObj = String.raw({{ raw: ["a\\n", ":b"] }}, {seed});
            const rawTag = String.raw`x\n${{{seed}}}y`;
            const rawTear = String.raw;
            const rawTearRes = rawTear({{ raw: ["p", "q"] }}, {seed});

            [
                freshAfterGc.marker,
                s3.value, s3.done,
                s4.value, s4.done,
                s5.value === undefined, s5.done,
                r1.value, r2.value, r2.done, r3.value === undefined, r3.done,
                uncaughtMsg, afterUnc.done,
                newErr, ceDupTag, ceDupCtor,
                rawObj, rawTag, rawTearRes
            ].join("|")
            "#
        );
        let post = vm.eval_ts(&cont).expect("generator post-GC");
        format!("{pre_str}||{}", vm.format_word(post))
    };

    let o1 = run_case(x1);
    let o2 = run_case(x2);
    assert_eq!(
        o1,
        format!(
            "{},{},{},{},{}|{}|false|{}|false|{}||{x1}|boom_{x1}|false|{}|\
             true|true|true|{x1}|{}|true|true|true|uncaught_{x1}|true|TypeError|\
             true:NotSupportedError:9|true:NotSupportedError:9|\
             a\\n{x1}:b|x\\n{x1}y|p{x1}q",
            x1 + 2, x1 + 1, x1, x1 * 2 + 1, x1 * 2 + 3,
            x1 + 10, x1 + 25, x1 + 1,
            x1 * 2 + 100, x1 + 77
        )
    );
    assert_eq!(
        o2,
        format!(
            "{},{},{},{},{}|{}|false|{}|false|{}||{x2}|boom_{x2}|false|{}|\
             true|true|true|{x2}|{}|true|true|true|uncaught_{x2}|true|TypeError|\
             true:NotSupportedError:9|true:NotSupportedError:9|\
             a\\n{x2}:b|x\\n{x2}y|p{x2}q",
            x2 + 2, x2 + 1, x2, x2 * 2 + 1, x2 * 2 + 3,
            x2 + 10, x2 + 25, x2 + 1,
            x2 * 2 + 100, x2 + 77
        )
    );
    assert_ne!(o1, o2);
}
