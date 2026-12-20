//! Counterfactual GC `M_PROM` root completeness and ABA slot-aliasing laws.
//!
//! Verifies that every runtime structure holding a `PromId` keeps that slot
//! reachable from `RegVm::seed_gc_roots` until settled/dropped, while truly
//! unreachable settled promises remain reclaimable via `gc.free[M_PROM]`.

#![forbid(unsafe_code)]

use blindbrowser::{BrowserTab, JsPolicy, JsVal};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn new_tab(max_heap: usize) -> BrowserTab {
    let mut tab = BrowserTab::new(800, 600);
    let policy = JsPolicy {
        max_heap_objects: max_heap,
        max_fuel: 2_000_000,
        ..JsPolicy::browser_default()
    };
    tab.load_page(
        "https://example.invalid/",
        "<!doctype html><html><body><div id='out'></div></body></html>",
        "",
        policy,
    )
    .expect("load page");
    tab
}

fn eval_str(tab: &mut BrowserTab, js: &str) -> String {
    match tab.eval_zerojs(js).expect("eval_zerojs") {
        JsVal::Str(s) => s,
        other => panic!("expected JsVal::Str, got {other:?}"),
    }
}

#[test]
fn microtask_target_prom_survives_gc_no_aba_poisoning() {
    let mut seed = 0x51A7_C0DE_1616_0001u64;
    for iter in 0..8usize {
        let churn = 180 + (splitmix64(&mut seed) % 140) as usize;
        let sentinel_idx = splitmix64(&mut seed) % 1000;
        let mut tab = new_tab(4_000);
        let js = format!(
            r#"
            globalThis.__poisoned = [];
            globalThis.__fetched = [];
            function churnHeap(n) {{
                var sink = [];
                for (var i = 0; i < n; i++) {{
                    sink.push({{ a: i, b: [i, i + 1], s: "g" + i }});
                }}
                return sink.length;
            }}
            for (var r = 0; r < 6; r++) {{
                Promise.resolve(r).then(function(v) {{
                    churnHeap({churn} + v * 7);
                    var s = new Promise(function() {{}});
                    s.then(function(x) {{ globalThis.__poisoned.push("r" + v + ":" + String(x)); }});
                    globalThis["__s" + v] = s;
                    fetch("data:text/plain,ok-" + v + "-{sentinel_idx}").then(function(resp) {{
                        globalThis.__fetched.push(String(resp) + ":" + resp.status);
                    }});
                    return undefined;
                }});
            }}
            "#
        );
        tab.eval_zerojs(&js).expect("eval microtask test");
        let _ = tab.settle_universal_frame(4);
        let text = eval_str(
            &mut tab,
            r#""P=" + globalThis.__poisoned.length + ";F=" + globalThis.__fetched.length + ";OK=" +
               globalThis.__fetched.every(function(x) { return x === "[object Response]:200"; })"#,
        );
        assert!(
            tab.hydration_faults().is_empty(),
            "iter {iter} unexpected faults: {:?}",
            tab.hydration_faults()
        );
        assert_eq!(text, "P=0;F=6;OK=true", "iter {iter} ABA poisoning detected: {text}");
    }
}

#[test]
fn custom_elements_when_defined_survives_gc_and_no_int_aliasing() {
    let mut seed = 0xCE00_1616_0002_CAFEu64;
    let mut tab = new_tab(3_500);
    let tag_suffix = splitmix64(&mut seed) % 9999;
    let js = format!(
        r#"
        globalThis.__poisoned = [];
        globalThis.__resolved = [];
        function churn(n) {{
            var arr = [];
            for (var i = 0; i < n; i++) arr.push({{ k: i, v: [i, i * 2] }});
            return arr.length;
        }}
        customElements.whenDefined("x-gc-drop-{tag_suffix}");
        var kept = customElements.whenDefined("x-gc-keep-{tag_suffix}");
        kept.then(function(ctor) {{ globalThis.__resolved.push(ctor && ctor.name); }});
        churn(900);
        var sentinel = new Promise(function() {{}});
        sentinel.then(function(v) {{ globalThis.__poisoned.push("s:" + String(v)); }});
        globalThis.__sentinel = sentinel;
        class DropEl extends HTMLElement {{}}
        class KeepEl extends HTMLElement {{}}
        customElements.define("x-gc-drop-{tag_suffix}", DropEl);
        customElements.define("x-gc-keep-{tag_suffix}", KeepEl);
        "#
    );
    tab.eval_zerojs(&js).expect("eval custom elements");
    let _ = tab.vm_mut().collect_garbage();
    let _ = tab.settle_universal_frame(4);
    let res = eval_str(
        &mut tab,
        r#""P=" + globalThis.__poisoned.length + ";R=" + globalThis.__resolved.join(",")"#,
    );
    assert_eq!(res, "P=0;R=KeepEl");
    assert!(tab.hydration_faults().is_empty(), "{:?}", tab.hydration_faults());
}

#[test]
fn dynamic_import_pending_prom_survives_gc_no_aba_poisoning() {
    let mut seed = 0xE511_1616_0003_BEEFu64;
    let mod_id = splitmix64(&mut seed) % 100_000;
    let mod_url = format!("https://example.invalid/dyn-{mod_id}.mjs");
    let mut tab = new_tab(3_500);
    tab.set_async_fetch_enabled(true);
    let js = format!(
        r#"
        globalThis.__poisoned = [];
        globalThis.__got = "pending";
        import("{mod_url}");
        import("{mod_url}?kept=1").then(function(m) {{ globalThis.__got = String(m.val); }});
        "#
    );
    tab.eval_zerojs(&js).expect("eval dynamic import");
    let _ = tab.settle_universal_frame(2);
    tab.eval_zerojs(r#"for (var i = 0; i < 600; i++) { var o = { x: i, y: [i, i] }; }"#)
        .expect("churn");
    let _ = tab.vm_mut().collect_garbage();
    tab.eval_zerojs(
        r#"globalThis.__sent = new Promise(function(){}); globalThis.__sent.then(function(v){ globalThis.__poisoned.push(String(v)); });"#,
    )
    .expect("sentinel");
    tab.deliver_module_source(&mod_url, "export const val = 42;");
    tab.deliver_module_source(&format!("{mod_url}?kept=1"), "export const val = 77;");
    let _ = tab.settle_universal_frame(6);
    let summary = eval_str(
        &mut tab,
        r#""P=" + globalThis.__poisoned.length + ";G=" + globalThis.__got"#,
    );
    assert_eq!(summary, "P=0;G=77");
}

#[test]
fn streams_pipe_and_reader_pending_proms_survive_gc() {
    let mut tab = new_tab(3_500);
    let js = r#"
    globalThis.__poisoned = [];
    globalThis.__doneVals = [];
    function churn(n) {
        var a = [];
        for (var i = 0; i < n; i++) a.push({ i: i, b: [i, i + 1] });
        return a.length;
    }
    var ctrlRef;
    var rs = new ReadableStream({ start: function(c) { ctrlRef = c; } });
    var ws = new WritableStream({
        close: function() {
            churn(800);
            var s = new Promise(function(){});
            s.then(function(v) { globalThis.__poisoned.push("pipe:" + String(v)); });
            globalThis.__sPipe = s;
        }
    });
    rs.pipeTo(ws);
    ctrlRef.close();

    var rCtrl;
    var rs2 = new ReadableStream({ start: function(c) { rCtrl = c; } });
    var reader = rs2.getReader();
    reader.read();
    reader.read().then(function(r) { globalThis.__doneVals.push(String(r.done)); });
    churn(600);
    var s2 = new Promise(function(){});
    s2.then(function(v) { globalThis.__poisoned.push("read:" + String(v)); });
    globalThis.__sRead = s2;
    rCtrl.enqueue(new Uint8Array([1, 2, 3]));
    rCtrl.close();
    "#;
    tab.eval_zerojs(js).expect("eval streams");
    let _ = tab.settle_universal_frame(4);
    let text = eval_str(
        &mut tab,
        r#""P=" + globalThis.__poisoned.length + ";D=" + globalThis.__doneVals.join(",")"#,
    );
    assert!(tab.hydration_faults().is_empty(), "{:?}", tab.hydration_faults());
    assert_eq!(text, "P=0;D=true");
}

#[test]
fn async_fetch_and_combinators_survive_gc_no_aba_poisoning() {
    let mut seed = 0xFE7C_1616_0004_9999u64;
    let val = 100 + (splitmix64(&mut seed) % 899);
    let mut tab = new_tab(3_500);
    tab.set_async_fetch_enabled(true);
    let js = format!(
        r#"
        globalThis.__poisoned = [];
        globalThis.__live = "pending";
        globalThis.__comb = "pending";
        fetch("https://example.invalid/drop.json");
        fetch("https://example.invalid/live.json").then(function(r) {{
            globalThis.__live = String(r) + ":" + r.status;
        }});
        var wr = Promise.withResolvers();
        Promise.all([wr.promise, Promise.resolve({val})]).then(function(xs) {{
            globalThis.__comb = xs[0] + ":" + xs[1];
        }});
        globalThis.__res = wr.resolve;
        "#
    );
    tab.eval_zerojs(&js).expect("eval fetch+combinators");
    let fetches = tab.take_pending_fetches();
    assert_eq!(fetches.len(), 2, "expected 2 pending fetches");
    tab.eval_zerojs(r#"for (var i = 0; i < 600; i++) { var o = { x: i, y: [i] }; }"#)
        .expect("churn");
    let _ = tab.vm_mut().collect_garbage();
    tab.eval_zerojs(
        r#"globalThis.__sent = new Promise(function(){}); globalThis.__sent.then(function(v){ globalThis.__poisoned.push(String(v)); });"#,
    )
    .expect("sentinel");
    for req in fetches {
        tab.resolve_fetch(
            req.id,
            200,
            vec![("content-type".to_string(), "application/json".to_string())],
            b"{\"ok\":true}".to_vec(),
        );
    }
    tab.eval_zerojs(r#"globalThis.__res("ok");"#).expect("resolve wr");
    let _ = tab.settle_universal_frame(4);
    let summary = eval_str(
        &mut tab,
        r#""P=" + globalThis.__poisoned.length + ";L=" + globalThis.__live + ";C=" + globalThis.__comb"#,
    );
    assert_eq!(summary, format!("P=0;L=[object Response]:200;C=ok:{val}"));
}

#[test]
fn unreachable_settled_promises_are_still_reclaimed() {
    let mut tab = new_tab(8_000);
    let _ = tab.vm_mut().collect_garbage();
    let baseline = tab.vm_mut().promises.len();
    for round in 0..4 {
        let code = format!(
            "for (var i = 0; i < 200; i++) {{ Promise.resolve(i + {round}); new Promise(function(r){{ r(i); }}); }}"
        );
        tab.eval_zerojs(&code).expect("alloc promises");
        let _ = tab.settle_universal_frame(2);
        let _ = tab.vm_mut().collect_garbage();
    }
    let after = tab.vm_mut().promises.len();
    assert!(
        after <= baseline + 64,
        "M_PROM reclamation broken: baseline={baseline} after={after}"
    );
}

#[test]
fn subclass_then_finally_throw_and_thenable_getter_survive_gc() {
    let mut tab = new_tab(3_500);
    let js = r#"
    globalThis.__poisoned = [];
    globalThis.__finallyVal = "pending";
    globalThis.__thenableVal = "pending";
    function churn(n) {
        var a = [];
        for (var i = 0; i < n; i++) a.push({ k: i, v: [i, i + 1] });
        return a.length;
    }
    class MyPromise extends Promise {}
    MyPromise.resolve("base").then(function() {
        churn(700);
        var s = new Promise(function() {});
        s.then(function(v) { globalThis.__poisoned.push("sub:" + String(v)); });
        globalThis.__subS = s;
        throw new Error("boom");
    });
    Promise.resolve("fin-ok").finally(function() {
        churn(700);
        var s = new Promise(function() {});
        s.then(function(v) { globalThis.__poisoned.push("fin:" + String(v)); });
        globalThis.__finS = s;
    }).then(function(v) {
        globalThis.__finallyVal = String(v);
    });
    var resolver;
    var outer = new Promise(function(res) { resolver = res; });
    outer.then(function(v) { globalThis.__thenableVal = String(v); });
    resolver({
        get then() {
            churn(500);
            var s = new Promise(function() {});
            s.then(function(v) { globalThis.__poisoned.push("thenable:" + String(v)); });
            globalThis.__thS = s;
            resolver("early-sync");
            return 123;
        }
    });
    "#;
    tab.eval_zerojs(js).expect("eval subclass+finally+thenable");
    let _ = tab.settle_universal_frame(4);
    let _ = tab.vm_mut().collect_garbage();
    let res = eval_str(
        &mut tab,
        r#""P=" + globalThis.__poisoned.length + ";F=" + globalThis.__finallyVal + ";T=" + globalThis.__thenableVal"#,
    );
    assert_eq!(res, "P=0;F=fin-ok;T=early-sync");
    assert!(tab.hydration_faults().is_empty(), "{:?}", tab.hydration_faults());
}
