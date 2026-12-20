//! Counterfactual GC rooting laws across all higher-order JS callbacks.
//!
//! Verifies that `RegVm::with_pinned_scope` + `pin_slice` + `pin_gc_word` +
//! `pin_slot`/`set_pinned_slot` keep `recv`, `cb`, `this_arg`, `species_res`,
//! `items`, `acc`, and returned `out` elements rooted across `vm.call_word(...)`
//! when mark-sweep GC runs mid-loop, AND unconditionally restore `pinned_words`
//! on thrown exceptions (zero root leak).

#![forbid(unsafe_code)]

use blindbrowser::{BrowserTab, JsPolicy, JsVal};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn new_tab(max_heap: usize, max_fuel: u64) -> BrowserTab {
    let mut tab = BrowserTab::new(800, 600);
    let policy = JsPolicy {
        max_heap_objects: max_heap,
        max_fuel,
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
fn mikroorm_map_gc_repro_and_counterfactual() {
    let mut seed = 0x1900_A11A_0001_BEEFu64;
    let tag_a = format!("react.element.{}", splitmix64(&mut seed) % 9999);
    let tag_b = format!("react.portal.{}", splitmix64(&mut seed) % 9999);
    assert_ne!(tag_a, tag_b);

    let run = |tag: &str, churn: usize| -> String {
        let mut tab = new_tab(25_000, 20_000_000);
        let js = format!(
            r#"
            (function() {{
                var a = Symbol.for("{tag}");
                var arr = [0, 1, 2, 3].map(function(t) {{
                    if (t < 3) {{
                        return {{ $$typeof: a, k: t, label: "item-" + t }};
                    }}
                    for (var g = 0; g < {churn}; g++) {{
                        ({{ className: "tok", children: "c", style: {{}}, line: g, token: g }});
                    }}
                    return {{ $$typeof: a, k: 3, label: "item-3" }};
                }});
                var bad = -1;
                var sum = 0;
                for (var i = 0; i < arr.length; i++) {{
                    if (arr[i].$$typeof !== a || arr[i].k !== i || arr[i].label !== "item-" + i) {{
                        bad = i;
                        break;
                    }}
                    sum += arr[i].k;
                }}
                return bad + "|" + sum + "|" + String(arr[0].$$typeof === a) + "|" + arr[2].label;
            }})()
            "#
        );
        eval_str(&mut tab, &js)
    };

    let out_a = run(&tag_a, 35_000);
    let out_b = run(&tag_b, 35_000);
    assert_eq!(out_a, "-1|6|true|item-2");
    assert_eq!(out_b, "-1|6|true|item-2");

    // Counterfactual: mutating the tag symbol must produce distinct check outcomes.
    let mut tab = new_tab(25_000, 20_000_000);
    let cf = eval_str(
        &mut tab,
        &format!(
            r#"
            (function() {{
                var a = Symbol.for("{tag_a}");
                var b = Symbol.for("{tag_b}");
                var arr = [0, 1, 2, 3].map(function(t) {{
                    if (t === 3) {{
                        for (var g = 0; g < 35000; g++) ({{ className: "tok", token: g }});
                    }}
                    return {{ $$typeof: t === 1 ? b : a, k: t }};
                }});
                return arr.findIndex(function(e) {{ return e.$$typeof !== a; }}) + "|" + arr.length;
            }})()
            "#
        ),
    );
    assert_eq!(cf, "1|4");
    assert_ne!(cf, "-1|4");
}

#[test]
fn array_hofs_survive_midloop_gc_churn() {
    let mut seed = 0x1900_A22B_0002_CAFEu64;
    let salt = (splitmix64(&mut seed) % 1000) as i32;
    let mut tab = new_tab(12_000, 20_000_000);
    let js = format!(
        r#"
        (function() {{
            var sym = Symbol.for("hof.sym.{salt}");
            function churn(n) {{
                for (var g = 0; g < n; g++) {{
                    ({{ className: "g", token: g, pad: [g, g + 1] }});
                }}
            }}
            var src = [];
            for (var i = 0; i < 6; i++) src.push({{ $$typeof: sym, v: i + {salt} }});

            var filt = src.filter(function(x, i) {{
                if (i === 4) churn(6000);
                return i % 2 === 0;
            }});
            var filtOk = filt.length === 3 && filt.every(function(x, j) {{
                return x.$$typeof === sym && x.v === j * 2 + {salt};
            }});

            var red = src.reduce(function(acc, x, i) {{
                if (i === 3) churn(6000);
                return {{ $$typeof: sym, sum: acc.sum + x.v, cnt: acc.cnt + 1 }};
            }}, {{ $$typeof: sym, sum: 0, cnt: 0 }});
            var redOk = red.$$typeof === sym && red.cnt === 6 && red.sum === (15 + 6 * {salt});

            var rr = src.reduceRight(function(acc, x, i) {{
                if (i === 1) churn(6000);
                return {{ $$typeof: sym, tag: acc.tag + i, sum: acc.sum + x.v }};
            }}, {{ $$typeof: sym, tag: "", sum: 0 }});
            var rrOk = rr.$$typeof === sym && rr.tag === "543210" && rr.sum === (15 + 6 * {salt});

            var fm = [0, 1, 2, 3].flatMap(function(i) {{
                if (i === 3) churn(6000);
                return [{{ $$typeof: sym, k: i * 2 }}, {{ $$typeof: sym, k: i * 2 + 1 }}];
            }});
            var fmOk = fm.length === 8 && fm.every(function(x, i) {{
                return x.$$typeof === sym && x.k === i;
            }});

            var unsorted = [
                {{ $$typeof: sym, k: 4 }},
                {{ $$typeof: sym, k: 1 }},
                {{ $$typeof: sym, k: 3 }},
                {{ $$typeof: sym, k: 2 }}
            ];
            var sorted = unsorted.slice().sort(function(a, b) {{
                churn(1500);
                return a.k - b.k;
            }});
            var sortOk = sorted.every(function(x, i) {{
                return x.$$typeof === sym && x.k === i + 1;
            }});

            var feSeen = [];
            src.forEach(function(x, i) {{
                if (i === 2) churn(5000);
                if (x.$$typeof === sym) feSeen.push(x.v);
            }});
            var feOk = feSeen.length === 6;

            var fHit = src.find(function(x, i) {{
                if (i === 2) churn(5000);
                return x.v === 4 + {salt};
            }});
            var fiHit = src.findIndex(function(x, i) {{
                if (i === 2) churn(5000);
                return x.v === 4 + {salt};
            }});
            var flHit = src.findLast(function(x, i) {{
                if (i === 3) churn(5000);
                return x.v === 1 + {salt};
            }});
            var fliHit = src.findLastIndex(function(x, i) {{
                if (i === 3) churn(5000);
                return x.v === 1 + {salt};
            }});
            var someOk = src.some(function(x, i) {{
                if (i === 2) churn(4000);
                return x.v === 5 + {salt};
            }});
            var everyOk = src.every(function(x, i) {{
                if (i === 2) churn(4000);
                return x.$$typeof === sym;
            }});
            var findOk = fHit && fHit.$$typeof === sym && fiHit === 4 &&
                         flHit && flHit.$$typeof === sym && fliHit === 1;

            return [filtOk, redOk, rrOk, fmOk, sortOk, feOk, findOk, someOk, everyOk].join(",");
        }})()
        "#
    );
    assert_eq!(
        eval_str(&mut tab, &js),
        "true,true,true,true,true,true,true,true,true"
    );
}

#[test]
fn array_from_iterator_groupby_typedarray_map_set_gc_laws() {
    let mut seed = 0x1900_A33C_0003_D00Du64;
    let salt = (splitmix64(&mut seed) % 500) as i32;
    let mut tab = new_tab(12_000, 25_000_000);
    let js = format!(
        r#"
        (function() {{
            var sym = Symbol.for("hof2.sym.{salt}");
            function churn(n) {{
                for (var g = 0; g < n; g++) ({{ t: g, u: "x", v: {{}} }});
            }}

            // Array.from (array source + mapFn)
            var af1 = Array.from([0, 1, 2, 3], function(x, i) {{
                if (i === 3) churn(6000);
                return {{ $$typeof: sym, k: x + i }};
            }});
            var af1Ok = af1.length === 4 && af1.every(function(e, i) {{
                return e.$$typeof === sym && e.k === i * 2;
            }});

            // Array.from (iterable source + mapFn)
            var genObj = {{
                n: 0,
                next: function() {{
                    if (this.n >= 4) return {{ done: true }};
                    var cur = this.n++;
                    return {{ value: {{ $$typeof: sym, k: cur }}, done: false }};
                }},
                [Symbol.iterator]: function() {{ return this; }}
            }};
            var af2 = Array.from(genObj, function(item, i) {{
                if (i === 3) churn(6000);
                return {{ $$typeof: item.$$typeof, k: item.k * 10 }};
            }});
            var af2Ok = af2.length === 4 && af2.every(function(e, i) {{
                return e.$$typeof === sym && e.k === i * 10;
            }});

            // Iterator.prototype.(map,filter,flatMap,reduce,toArray,forEach,some,every,find)
            var itMap = Iterator.from([0, 1, 2, 3]).map(function(x, i) {{
                if (i === 2) churn(5000);
                return {{ $$typeof: sym, k: x + {salt} }};
            }}).toArray();
            var itMapOk = itMap.length === 4 && itMap.every(function(e, i) {{
                return e.$$typeof === sym && e.k === i + {salt};
            }});

            var itFilt = Iterator.from([0, 1, 2, 3, 4]).filter(function(x, i) {{
                if (i === 3) churn(5000);
                return x % 2 === 0;
            }}).map(function(x) {{
                return {{ $$typeof: sym, k: x }};
            }}).toArray();
            var itFiltOk = itFilt.length === 3 && itFilt.every(function(e, i) {{
                return e.$$typeof === sym && e.k === i * 2;
            }});

            var itFm = Iterator.from([0, 1, 2]).flatMap(function(x, i) {{
                if (i === 2) churn(5000);
                return [{{ $$typeof: sym, k: x * 2 }}, {{ $$typeof: sym, k: x * 2 + 1 }}];
            }}).toArray();
            var itFmOk = itFm.length === 6 && itFm.every(function(e, i) {{
                return e.$$typeof === sym && e.k === i;
            }});

            var itRed = Iterator.from([1, 2, 3, 4]).reduce(function(acc, x, i) {{
                if (i === 2) churn(5000);
                return {{ $$typeof: sym, sum: acc.sum + x }};
            }}, {{ $$typeof: sym, sum: 0 }});
            var itRedOk = itRed.$$typeof === sym && itRed.sum === 10;

            var itFind = Iterator.from([1, 2, 3]).find(function(x, i) {{
                if (i === 1) churn(5000);
                return x === 3;
            }});
            var itSome = Iterator.from([1, 2, 3]).some(function(x, i) {{
                if (i === 1) churn(4000);
                return x === 2;
            }});
            var itEvery = Iterator.from([2, 4, 6]).every(function(x, i) {{
                if (i === 1) churn(4000);
                return x % 2 === 0;
            }});

            // Object.groupBy + Map.groupBy
            var gItems = [
                {{ $$typeof: sym, g: "a", v: 1 }},
                {{ $$typeof: sym, g: "b", v: 2 }},
                {{ $$typeof: sym, g: "a", v: 3 }}
            ];
            var og = Object.groupBy(gItems, function(x, i) {{
                if (i === 2) churn(5000);
                return x.g;
            }});
            var mg = Map.groupBy(gItems, function(x, i) {{
                if (i === 2) churn(5000);
                return x.g;
            }});
            var ogOk = og.a.length === 2 && og.a[0].$$typeof === sym && og.b[0].v === 2;
            var mgOk = mg.get("a").length === 2 && mg.get("a")[1].$$typeof === sym && mg.get("b")[0].v === 2;

            // TypedArray map/filter/reduce/sort/from
            var ta = new Int32Array([4, 1, 3, 2]);
            var taMapped = ta.map(function(v, i) {{
                if (i === 2) churn(5000);
                return v * 3;
            }});
            var taFilt = ta.filter(function(v, i) {{
                if (i === 2) churn(5000);
                return v >= 3;
            }});
            var taRed = ta.reduce(function(acc, v, i) {{
                if (i === 2) churn(5000);
                return {{ $$typeof: sym, sum: acc.sum + v }};
            }}, {{ $$typeof: sym, sum: 0 }});
            var taSorted = new Int32Array([4, 1, 3, 2]).sort(function(a, b) {{
                churn(1500);
                return a - b;
            }});
            var taFrom = Int32Array.from([1, 2, 3, 4], function(v, i) {{
                if (i === 2) churn(5000);
                return v + 10;
            }});
            var taOk = taMapped[0] === 12 && taMapped[3] === 6 &&
                       taFilt.length === 2 && taFilt[0] === 4 && taFilt[1] === 3 &&
                       taRed.$$typeof === sym && taRed.sum === 10 &&
                       taSorted[0] === 1 && taSorted[3] === 4 &&
                       taFrom[0] === 11 && taFrom[3] === 14;

            // Map.forEach + Set.forEach
            var m = new Map();
            m.set("k0", {{ $$typeof: sym, v: 10 }});
            m.set("k1", {{ $$typeof: sym, v: 20 }});
            var mCtx = {{ $$typeof: sym, total: 0 }};
            m.forEach(function(v, k) {{
                m.delete(k);
                churn(5000);
                if (v.$$typeof === sym && this.$$typeof === sym) this.total += v.v;
            }}, mCtx);

            var s = new Set([{{ $$typeof: sym, v: 5 }}, {{ $$typeof: sym, v: 7 }}]);
            var sTotal = 0;
            s.forEach(function(v) {{
                s.delete(v);
                churn(5000);
                if (v.$$typeof === sym) sTotal += v.v;
            }});
            var msOk = mCtx.total === 30 && sTotal === 12;

            return [
                af1Ok, af2Ok, itMapOk, itFiltOk, itFmOk, itRedOk,
                itFind === 3, itSome, itEvery, ogOk, mgOk, taOk, msOk
            ].join(",");
        }})()
        "#
    );
    let expected = vec!["true"; 13].join(",");
    assert_eq!(eval_str(&mut tab, &js), expected);
}

#[test]
fn throwing_hof_callbacks_truncate_pins_zero_leak() {
    // Tight heap limit: if any thrown HOF leaked pinned_words across 25 rounds
    // of 80 allocated objects each (2,000+ pinned objects + nested props > 4,000),
    // the VM would hit HeapLimitExceeded!
    let mut tab = new_tab(3_500, 10_000_000);
    let js = r#"
        (function() {
            var caught = 0;
            var payload = [];
            for (var p = 0; p < 60; p++) payload.push(p);

            for (var r = 0; r < 25; r++) {
                try {
                    payload.map(function(i) {
                        if (i === 55) throw new Error("boom-map");
                        return { x: i, y: i + r, tag: "t" + i };
                    });
                } catch (e) { caught++; }

                try {
                    payload.reduce(function(acc, i) {
                        if (i === 55) throw new Error("boom-reduce");
                        return { prev: acc.val, val: i, s: "r" + i };
                    }, { val: 0 });
                } catch (e) { caught++; }

                try {
                    payload.flatMap(function(i) {
                        if (i === 55) throw new Error("boom-flatmap");
                        return [{ a: i }, { b: i }];
                    });
                } catch (e) { caught++; }

                try {
                    payload.slice(0, 10).sort(function(a, b) {
                        throw new Error("boom-sort");
                    });
                } catch (e) { caught++; }

                try {
                    Array.from(payload, function(i) {
                        if (i === 55) throw new Error("boom-from");
                        return { k: i };
                    });
                } catch (e) { caught++; }

                try {
                    Iterator.from(payload).map(function(i) {
                        if (i === 55) throw new Error("boom-itmap");
                        return { k: i };
                    }).toArray();
                } catch (e) { caught++; }

                try {
                    new Int32Array([1, 2, 3, 4]).map(function(i) {
                        if (i === 3) throw new Error("boom-tamap");
                        return i;
                    });
                } catch (e) { caught++; }

                try {
                    var mm = new Map();
                    mm.set("a", { v: 1 });
                    mm.forEach(function() { throw new Error("boom-mfe"); });
                } catch (e) { caught++; }
            }
            return String(caught);
        })()
    "#;
    assert_eq!(eval_str(&mut tab, js), "200");
}

#[test]
fn nested_promise_and_hof_gc_lifo_safety() {
    let mut tab = new_tab(6_000, 10_000_000);
    let js = r#"
        (function() {
            globalThis.__res = null;
            var sym = Symbol.for("prom.hof.sym");
            Promise.resolve({ $$typeof: sym, seed: 7 }).then(function(box) {
                var mapped = [1, 2, 3, 4].map(function(t) {
                    if (t === 4) {
                        for (var g = 0; g < 4000; g++) ({ pad: g, s: "p" + g });
                    }
                    return { $$typeof: box.$$typeof, v: box.seed + t };
                });
                var reduced = mapped.reduce(function(acc, cur, i) {
                    if (i === 2) {
                        for (var g = 0; g < 4000; g++) ({ pad: g });
                    }
                    return { $$typeof: cur.$$typeof, sum: acc.sum + cur.v };
                }, { $$typeof: box.$$typeof, sum: 0 });
                globalThis.__res = (reduced.$$typeof === sym && mapped[0].$$typeof === sym)
                    ? "OK:" + reduced.sum
                    : "BAD";
                return reduced;
            });
        })()
    "#;
    tab.eval_zerojs(js).expect("eval nested promise hof");
    let _ = tab.settle_universal_frame(4);
    assert_eq!(eval_str(&mut tab, "String(globalThis.__res)"), "OK:38");
}
