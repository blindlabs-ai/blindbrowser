//! Counterfactual tests for RegVm mark-sweep garbage collection invariants.

use blindbrowser::reg_vm::RegVm;
use blindbrowser::{parse_html5, JsPolicy, JsTrap, JsVal};

fn eval_seq_with_gc(policy: JsPolicy, s1: &str, s2: &str, run_gc: bool) -> String {
    let mut doc = parse_html5(r#"<!doctype html><html><body><div id="host"></div></body></html>"#);
    let mut vm = RegVm::new(policy);
    let _ = vm.eval_ts_with_doc(s1, Some(&mut doc)).expect("s1 should succeed");
    if run_gc {
        let _reclaimed = vm.collect_garbage();
    }
    let out = vm.eval_ts_with_doc(s2, Some(&mut doc)).expect("s2 should succeed");
    match vm.word_to_jsval(out) {
        JsVal::Str(s) => s,
        other => format!("{other:?}"),
    }
}

#[test]
fn gc_zero_startup_heap_footprint() {
    let vm = RegVm::new(JsPolicy::default());
    assert_eq!(vm.heap_len(), 0);
}

#[test]
fn gc_bounded_heap_scale_invariance_and_retained_trap_counterfactual() {
    let max_heap = 256usize;
    let policy = JsPolicy { max_heap_objects: max_heap, max_fuel: 2_000_000, ..JsPolicy::default() };

    // 1) Sequential scripts allocating > 2 * max_heap_objects of short-lived garbage.
    let mut seq_vm = RegVm::new(policy.clone());
    let mut seq_last = 0i64;
    for i in 0..700 {
        let src = format!(
            "(() => {{ const o = {{ a: {i}, b: [{i}, {j}] }}; const f = () => o.a + o.b[1]; return f(); }})();",
            i = i,
            j = i + 1
        );
        let w = seq_vm.eval_ts(&src).expect("sequential garbage must be reclaimed");
        seq_last = w.as_f64().unwrap_or(0.0) as i64;
    }
    assert_eq!(seq_last, 699 + 700);
    assert!(seq_vm.heap_len() < max_heap, "sequential heap_len={} >= {}", seq_vm.heap_len(), max_heap);

    // 2) Single IIFE loop allocating > 2 * max_heap_objects of short-lived garbage in one frame.
    let mut loop_vm = RegVm::new(policy.clone());
    let loop_res = loop_vm
        .eval_ts(
            r#"
            (function() {
                let acc = 0;
                for (let i = 0; i < 650; i++) {
                    const tmp = { k: i, arr: [i, i + 1], fn: () => i + 2 };
                    acc = tmp.fn();
                }
                return acc;
            })();
        "#,
        )
        .expect("single-IIFE garbage loop must be collected mid-frame");
    assert_eq!(loop_res.as_f64(), Some(651.0));
    assert!(loop_vm.heap_len() < max_heap, "loop heap_len={} >= {}", loop_vm.heap_len(), max_heap);

    // 3) Counterfactual: retaining all allocated objects still deterministically traps HeapLimitExceeded.
    let mut retained_vm = RegVm::new(policy);
    let trap = retained_vm
        .eval_ts("const keep = []; while (true) { keep.push({ n: keep.length }); }")
        .expect_err("retained global array must trap HeapLimitExceeded");
    assert_ne!(Ok(0.0), Err::<f64, _>(&trap));
    assert_eq!(trap, JsTrap::HeapLimitExceeded);
}

#[test]
fn gc_weak_commutativity_across_closures_collections_promises_and_custom_elements() {
    let s1 = r#"
        function makeCounter(seed) {
            let n = seed;
            return { inc(d) { n += d; return n; } };
        }
        const ctr = makeCounter(10);
        const strongMap = new Map([["a", 1], ["b", 2]]);
        const strongSet = new Set([10, 20, 30]);
        const liveKey = { tag: "alive" };
        let dropKey = { tag: "ephemeral" };
        const wm = new WeakMap([[liveKey, 77], [dropKey, 88]]);
        const ws = new WeakSet([liveKey, dropKey]);
        const wrLive = new WeakRef(liveKey);
        const wrDrop = new WeakRef(dropKey);
        dropKey = null;

        const bytes = new Uint8Array([3, 5, 8, 13]);
        let promVal = 0;
        Promise.resolve(21).then((v) => { promVal = v * 2; });

        let ceState = "init";
        customElements.whenDefined("gc-card").then((Ctor) => {
            ceState = "defined:" + (typeof Ctor);
        });
        class GcCard extends HTMLElement {
            connectedCallback() { this.setAttribute("data-gc", "ok"); }
            label() { return "card:" + this.getAttribute("data-gc"); }
        }
        customElements.define("gc-card", GcCard);
        const card = document.createElement("gc-card");
        document.getElementById("host").appendChild(card);

        for (let i = 0; i < 40; i++) {
            const junk = { idx: i, buf: new Uint8Array(4) };
            strongMap.set("last", junk.idx);
        }
        strongMap.delete("last");
    "#;

    let s2 = r#"
        const c1 = ctr.inc(5);
        const c2 = ctr.inc(3);
        const mSum = strongMap.get("a") + strongMap.get("b") + strongMap.size;
        const sOk = strongSet.has(20) && !strongSet.has(99) && strongSet.size === 3;
        const wmOk = wm.get(liveKey) === 77 && ws.has(liveKey);
        const wrLiveTag = wrLive.deref() ? wrLive.deref().tag : "gone";
        const byteSum = bytes[0] + bytes[1] + bytes[2] + bytes[3];
        [c1, c2, mSum, sOk, wmOk, wrLiveTag, byteSum, promVal, ceState, card.label()].join("|");
    "#;

    let policy = JsPolicy { max_heap_objects: 65_536, max_fuel: 2_000_000, ..JsPolicy::default() };
    let baseline = eval_seq_with_gc(policy.clone(), s1, s2, false);
    let with_gc = eval_seq_with_gc(policy.clone(), s1, s2, true);
    assert_eq!(with_gc, baseline);
    assert_eq!(with_gc, "15|18|5|true|true|alive|29|42|defined:function|card:ok");

    // Counterfactual: explicit collect_garbage() clears dead WeakRef targets and reduces heap_len().
    let mut vm = RegVm::new(policy);
    vm.eval_ts(
        r#"
        let dead = { big: [1, 2, 3, 4], nested: { ok: true } };
        globalThis.liveKeep = { stay: 1 };
        globalThis.liveRef = new WeakRef(globalThis.liveKeep);
        globalThis.deadRef = new WeakRef(dead);
        globalThis.wm = new WeakMap([[dead, { payload: [9, 8, 7] }], [globalThis.liveKeep, 123]]);
        globalThis.ws = new WeakSet([dead, globalThis.liveKeep]);
        dead = null;
        for (let i = 0; i < 120; i++) { const g = { i, arr: [i, i + 1] }; }
    "#,
    )
    .expect("setup weak targets");
    let before_gc = vm.heap_len();
    let reclaimed = vm.collect_garbage();
    let after_gc = vm.heap_len();
    assert!(reclaimed > 0, "expected collect_garbage to reclaim dead objects");
    assert_ne!(before_gc, after_gc);
    assert!(after_gc < before_gc);

    let weak_check = vm
        .eval_ts("[typeof deadRef.deref(), typeof liveRef.deref(), wm.get(liveKeep), ws.has(liveKeep)].join('|')")
        .expect("weak deref check");
    assert_eq!(vm.word_to_jsval(weak_check), JsVal::Str("undefined|object|123|true".to_string()));
}
