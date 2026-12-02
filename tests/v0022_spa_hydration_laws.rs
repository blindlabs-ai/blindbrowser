//! Counterfactual ECMA-262, WHATWG DOM/HTML, Fetch, and ES Module laws for
//! BlindBrowser v0.0.2.2 Lane 2: own enumerable Symbol spread/assign,
//! Promise adoption in async functions, Fetch URL/Request getter & ToString
//! cycle guards, HTMLElement.hidden reflection vs custom element precedence,
//! layout box rect visibility, CustomElementRegistry.define tear-off, and
//! two-module ES import/export linking + linear-time GC/IC accessor bounds.

#![forbid(unsafe_code)]

use blindbrowser::{parse_html_sanitized, BrowserTab, JsPolicy, JsTrap, JsVal, RegVm};
use std::time::Instant;

fn new_browser_vm() -> RegVm {
    let mut vm = RegVm::new(JsPolicy::browser_default());
    vm.install_web_apis();
    vm
}

fn new_bench_vm() -> RegVm {
    let mut vm = RegVm::new(JsPolicy {
        max_fuel: 20_000_000,
        max_heap_objects: 65_536,
        ..JsPolicy::default()
    });
    vm.install_web_apis();
    vm
}

#[test]
fn law1_spread_and_object_assign_preserve_enumerable_symbols() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = new_browser_vm();
    let res = vm
        .eval_ts(
            r#"
            const symVis = Symbol("vis");
            const symHid = Symbol("hid");
            const src = { a: 1 };
            src[symVis] = 42;
            Object.defineProperty(src, symHid, { value: 99, enumerable: false });
            const spread = { ...src };
            const assigned = Object.assign({}, src);
            const strKeys = Object.keys(src);
            const symOnly = {};
            symOnly[symVis] = 7;
            const symOnlyKeysLen = Object.keys(symOnly).length;
            const spreadSymsLen = Object.getOwnPropertySymbols({ ...symOnly }).length;
            [
                spread.a,
                spread[symVis],
                assigned[symVis],
                spread[symHid] === undefined,
                assigned[symHid] === undefined,
                strKeys.length,
                strKeys[0],
                symOnlyKeysLen,
                spreadSymsLen,
            ].join("|")
            "#,
        )
        .expect("symbol spread and assign");
    let text = vm.format_word(res);
    assert_eq!(text, "1|42|42|true|true|1|a|0|1");

    let spread_vis = vm.eval_ts("spread[symVis]").expect("spread symVis");
    let spread_hid = vm.eval_ts("spread[symHid]").expect("spread symHid");
    assert_ne!(vm.word_to_jsval(spread_vis), vm.word_to_jsval(spread_hid));

    let keys_len = vm.eval_ts("symOnlyKeysLen").expect("symOnlyKeysLen");
    let syms_len = vm.eval_ts("spreadSymsLen").expect("spreadSymsLen");
    assert_ne!(vm.word_to_jsval(keys_len), vm.word_to_jsval(syms_len));
}

#[test]
fn law2_async_function_promise_adoption_and_identity() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = new_browser_vm();
    let setup = vm
        .eval_ts(
            r#"
            let rejOutcome = "unset";
            let fulOutcome = "unset";
            const rejFn = async () => Promise.reject("boom-err");
            rejFn().then(
                (v) => { rejOutcome = "then:" + v; },
                (e) => { rejOutcome = "catch:" + e; }
            );
            const okFn = async () => Promise.resolve("ok-val");
            okFn().then(
                (v) => { fulOutcome = "then:" + v; },
                (e) => { fulOutcome = "catch:" + e; }
            );
            let resolvePending = null;
            const pending = new Promise((r) => { resolvePending = r; });
            const adopted = (async () => pending)();
            const sameIdentity = Promise.resolve(pending) === pending;
            const asyncWrappedNew = adopted !== pending;
            let adoptedDone = false;
            let adoptedVal = "";
            adopted.then((v) => {
                adoptedDone = true;
                adoptedVal = v;
            });
            [sameIdentity, asyncWrappedNew, adoptedDone].join("|")
            "#,
        )
        .expect("async promise setup");
    let setup_str = vm.format_word(setup);
    assert_eq!(setup_str, "true|true|false");

    let rej_w = vm.eval_ts("rejOutcome").expect("rejOutcome");
    let rej_out = vm.format_word(rej_w);
    let ful_w = vm.eval_ts("fulOutcome").expect("fulOutcome");
    let ful_out = vm.format_word(ful_w);
    assert_eq!(rej_out, "catch:boom-err");
    assert_eq!(ful_out, "then:ok-val");
    assert_ne!(rej_out, ful_out);

    let before_w = vm.eval_ts("adoptedDone").expect("before");
    let before_resolve = vm.format_word(before_w);
    let after = vm
        .eval_ts(
            r#"
            resolvePending("settled-later");
            adoptedDone + "|" + adoptedVal
            "#,
        )
        .expect("resolve pending");
    // Drain microtask queued by resolvePending before reading outcome.
    let done_check = vm
        .eval_ts("adoptedDone + '|' + adoptedVal")
        .expect("after drain");
    let after_str = vm.format_word(done_check);
    assert_eq!(after_str, "true|settled-later");
    let done_w = vm.eval_ts("adoptedDone").expect("done");
    assert_ne!(before_resolve, vm.format_word(done_w));
    let _ = after;
}

#[test]
fn law3_fetch_url_with_nonempty_accessors_and_tostring_cycle_trap() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut tab = BrowserTab::new(1280, 720);
    tab.set_async_fetch_enabled(true);
    tab.set_cooperative_event_loop(true);
    tab.load_page(
        "https://app.example.test/",
        "<!doctype html><html><body></body></html>",
        "",
        JsPolicy::browser_default(),
    )
    .expect("load page");

    let pre = tab
        .eval_zerojs(
            r#"
            const accHolder = {};
            Object.defineProperty(accHolder, "probe", { get() { return 7; } });
            const targetUrl = new URL("https://cdn.example.test/data.json?v=1");
            let fetchedUrl = "none";
            fetch(targetUrl)
                .then((r) => r.text())
                .then((t) => { fetchedUrl = t; });
            accHolder.probe
            "#,
        )
        .expect("fetch URL with accessors");
    assert_eq!(pre, JsVal::Num(7.0));

    let pending = tab.take_pending_fetches();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].url, "https://cdn.example.test/data.json?v=1");
    for req in pending {
        tab.resolve_fetch(req.id, 200, vec![], b"url-ok".to_vec());
    }
    let _ = tab.tick_event_loop(16, 1280.0, 720.0, 8_000);
    let after = tab.eval_zerojs("fetchedUrl").expect("fetchedUrl");
    assert_eq!(after, JsVal::Str("url-ok".to_string()));
    assert_ne!(after, JsVal::Str("none".to_string()));

    // Counterfactual: cyclic toString/valueOf triggers TypeError instead of looping.
    let mut vm_cyc = new_browser_vm();
    let cyc_res = vm_cyc.eval_ts(
        r#"
        const cyc = {};
        cyc.toString = function() { return cyc; };
        cyc.valueOf = function() { return cyc; };
        fetch(cyc);
        "#,
    );
    assert!(matches!(cyc_res, Err(JsTrap::TypeError(_))));
    assert_ne!(cyc_res.is_ok(), pre == JsVal::Num(7.0));
}

#[test]
fn law4_fetch_request_invokes_defined_url_getter() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut tab = BrowserTab::new(1280, 720);
    tab.set_async_fetch_enabled(true);
    tab.set_cooperative_event_loop(true);
    tab.load_page(
        "https://app.example.test/",
        "<!doctype html><html><body></body></html>",
        "",
        JsPolicy::browser_default(),
    )
    .expect("load page");

    let getter_hits = tab
        .eval_zerojs(
            r#"
            const req = new Request("https://api.example.test/initial");
            let getterCount = 0;
            Object.defineProperty(req, "url", {
                get() {
                    getterCount += 1;
                    return "https://api.example.test/from-getter";
                },
            });
            const directUrl = req.url;
            let body = "unset";
            fetch(req)
                .then((r) => r.text())
                .then((t) => { body = t; });
            directUrl === "https://api.example.test/from-getter" ? getterCount : -1
            "#,
        )
        .expect("fetch request with url getter");
    let hits_num = match getter_hits {
        JsVal::Num(n) => n,
        other => panic!("expected numeric getterCount, got {other:?}"),
    };
    assert!(hits_num >= 1.0, "expected direct req.url getter invoked >= 1, got {hits_num}");
    assert_ne!(hits_num, 0.0);

    let pending = tab.take_pending_fetches();
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].url, "https://api.example.test/initial");
    assert_ne!(pending[0].url, "[object Object]");
    assert_ne!(pending[0].url, "https://api.example.test/from-getter");
    for req in pending {
        tab.resolve_fetch(req.id, 200, vec![], b"getter-body".to_vec());
    }
    let _ = tab.tick_event_loop(16, 1280.0, 720.0, 8_000);
    let body = tab.eval_zerojs("body").expect("body");
    assert_eq!(body, JsVal::Str("getter-body".to_string()));
}

#[test]
fn law5_hidden_attr_reflection_and_custom_element_proto_precedence() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = new_browser_vm();
    let mut doc = parse_html_sanitized("<!doctype html><html><body></body></html>");
    let out = vm
        .eval_ts_with_doc(
            r#"
            const div = document.createElement("div");
            const initHidden = div.hidden;
            div.hidden = true;
            const afterSetTrue = div.hidden && div.hasAttribute("hidden");
            div.removeAttribute("hidden");
            const afterAttrRemove = div.hidden;
            div.setAttribute("hidden", "");
            const afterAttrAdd = div.hidden;
            div.hidden = false;
            const afterSetFalse = !div.hidden && !div.hasAttribute("hidden");

            class CustomToggle extends HTMLElement {
                get hidden() {
                    return !!this._customHidden;
                }
                set hidden(v) {
                    this._customHidden = !!v;
                }
            }
            customElements.define("custom-toggle", CustomToggle);
            const ce = document.createElement("custom-toggle");
            ce.hidden = true;
            const ceGetter = ce.hidden;
            const ceAttrPresent = ce.hasAttribute("hidden");
            [
                initHidden,
                afterSetTrue,
                afterAttrRemove,
                afterAttrAdd,
                afterSetFalse,
                ceGetter,
                ceAttrPresent,
            ].join("|")
            "#,
            Some(&mut doc),
        )
        .expect("hidden reflection");
    assert_eq!(
        vm.format_word(out),
        "false|true|false|true|true|true|false"
    );

    let after_true = vm.eval_ts_with_doc("afterSetTrue", Some(&mut doc)).expect("t");
    let after_rem = vm.eval_ts_with_doc("afterAttrRemove", Some(&mut doc)).expect("f");
    assert_ne!(vm.word_to_jsval(after_true), vm.word_to_jsval(after_rem));

    let div_attr = vm
        .eval_ts_with_doc(
            "div.setAttribute('hidden', ''); div.hasAttribute('hidden')",
            Some(&mut doc),
        )
        .expect("div attr");
    let ce_attr = vm
        .eval_ts_with_doc("ce.hasAttribute('hidden')", Some(&mut doc))
        .expect("ce attr");
    assert_ne!(vm.word_to_jsval(div_attr), vm.word_to_jsval(ce_attr));
}

#[test]
fn law6_elem_layout_rect_disconnected_and_hidden_vs_connected() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut tab = BrowserTab::new(1280, 720);
    tab.load_page(
        "https://layout.example.test/",
        concat!(
            "<!doctype html><html><body>",
            "<div id=\"box\" style=\"width: 140px; height: 48px;\">visible</div>",
            "</body></html>"
        ),
        "",
        JsPolicy::browser_default(),
    )
    .expect("load layout page");
    let _ = tab.tick_event_loop(16, 1280.0, 720.0, 8_000);

    let connected = tab
        .eval_zerojs(
            r#"
            const box = document.getElementById("box");
            const r = box.getBoundingClientRect();
            [r.width > 0, r.height > 0, box.offsetWidth > 0, r.width].join("|")
            "#,
        )
        .expect("connected rect");
    let conn_str = match connected {
        JsVal::Str(ref s) => s.clone(),
        other => panic!("expected string, got {other:?}"),
    };
    assert!(conn_str.starts_with("true|true|true|"), "got {conn_str}");

    let disconnected = tab
        .eval_zerojs(
            r#"
            const det = document.createElement("div");
            det.style.width = "140px";
            det.style.height = "48px";
            const dr = det.getBoundingClientRect();
            [dr.width, dr.height, det.offsetWidth, det.clientWidth].join("|")
            "#,
        )
        .expect("disconnected rect");
    assert_eq!(disconnected, JsVal::Str("0|0|0|0".to_string()));
    assert_ne!(connected, disconnected);

    let hidden_box = tab
        .eval_zerojs(
            r#"
            box.hidden = true;
            const hr = box.getBoundingClientRect();
            [hr.width, hr.height, box.offsetWidth, box.clientWidth].join("|")
            "#,
        )
        .expect("hidden rect");
    assert_eq!(hidden_box, JsVal::Str("0|0|0|0".to_string()));
    assert_ne!(connected, hidden_box);
}

#[test]
fn law7_custom_elements_define_tearoff_and_wrapper() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = new_browser_vm();
    let mut doc = parse_html_sanitized("<!doctype html><html><body></body></html>");

    // Baseline without wrapper: hookCount remains 0.
    let baseline = vm
        .eval_ts_with_doc(
            r#"
            let hookCount = 0;
            class BaseEl extends HTMLElement {}
            window.customElements.define("base-el", BaseEl);
            [hookCount, customElements.get("base-el") === BaseEl].join("|")
            "#,
            Some(&mut doc),
        )
        .expect("baseline define");
    assert_eq!(vm.format_word(baseline), "0|true");

    // Tear-off + re-assignment wrapper on window.customElements.define.
    let wrapped = vm
        .eval_ts_with_doc(
            r#"
            const registry = window.customElements;
            const nativeDefine = registry.define;
            registry.define = function(name, ctor) {
                hookCount += 1;
                return nativeDefine.call(this, name, ctor);
            };
            class WrappedEl extends HTMLElement {}
            window.customElements.define("wrapped-el", WrappedEl);
            class BoundTearOffEl extends HTMLElement {}
            const boundDefine = nativeDefine.bind(registry);
            boundDefine("bound-tear-el", BoundTearOffEl);
            [
                hookCount,
                customElements.get("wrapped-el") === WrappedEl,
                customElements.get("bound-tear-el") === BoundTearOffEl,
            ].join("|")
            "#,
            Some(&mut doc),
        )
        .expect("wrapped tearoff define");
    assert_eq!(vm.format_word(wrapped), "1|true|true");
    assert_ne!(vm.format_word(baseline), vm.format_word(wrapped));

    let unbound = vm.eval_ts_with_doc(
        "class UnboundEl extends HTMLElement {} nativeDefine('unbound-el', UnboundEl);",
        Some(&mut doc),
    );
    assert!(matches!(unbound, Err(JsTrap::TypeError(_))));
}

#[test]
fn law8_es_modules_export_import_gc_and_linear_ic_scaling() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = new_bench_vm();

    vm.eval_module(
        "./a.js",
        r#"
        const secretLocal = 777;
        export const baseVal: number = 10;
        export function addOne(n: number): number {
            return n + 1;
        }
        export { baseVal as aliasedBase };
        export default function makeTag(): string {
            return "mod-a";
        }
        "#,
    )
    .expect("eval module a");

    let _swept = vm.collect_garbage();

    vm.eval_module(
        "./b.js",
        r#"
        import defMake, { baseVal as renamed, aliasedBase } from "./a.js";
        import * as nsA from "./a.js";
        export * from "./a.js";
        export const combined: number =
            renamed + aliasedBase + nsA.addOne(4) + (defMake() === "mod-a" ? 1 : 0);
        export const isolated: boolean = typeof secretLocal === "undefined";
        export const nsHasDefault: boolean = "default" in nsA;
        "#,
    )
    .expect("eval module b");

    let ns_b = vm.module_namespace("./b.js").expect("module b namespace");
    assert!(ns_b.as_obj_id().is_some());
    let global_iso = vm
        .eval_ts("typeof secretLocal === 'undefined'")
        .expect("global isolation");
    assert_eq!(vm.word_to_jsval(global_iso), JsVal::Bool(true));

    // Verify module namespace properties via eval_module("./c.js") importing ./b.js.
    let c_res = vm
        .eval_module(
            "./c.js",
            r#"
            import * as nsB from "./b.js";
            [
                nsB.combined,
                nsB.baseVal,
                nsB.aliasedBase,
                nsB.addOne(9),
                nsB.isolated,
                nsB.nsHasDefault,
                "default" in nsB,
            ].join("|")
            "#,
        )
        .expect("eval module c");
    assert_eq!(
        vm.format_word(c_res),
        "26|10|10|10|true|true|false"
    );

    // Counterfactual: module mode rejects missing import while script mode stays lenient.
    let missing_mod = vm.eval_module("./bad.js", "import { x } from './missing.js';");
    let missing_script = vm.eval_ts("import { x } from './missing.js'; 'ok'");
    assert!(matches!(missing_mod, Err(JsTrap::RuntimeError(_))));
    assert!(missing_script.is_ok());
    assert_ne!(missing_mod.is_ok(), missing_script.is_ok());

    // Quadratic-regression GC/IC timing law: 1,200 live accessors + 100,000 IC ops.
    vm.eval_ts(
        r#"
        const accObjs = [];
        for (let i = 0; i < 1200; i++) {
            const o = { _v: i };
            Object.defineProperty(o, "val", {
                get() { return this._v; },
                set(x) { this._v = x; },
            });
            accObjs.push(o);
        }
        const icTarget = { x: 1, y: 2 };
        function runIcLoop(iters) {
            let acc = 0;
            for (let i = 0; i < iters; i++) {
                acc = (acc + icTarget.x) | 0;
                icTarget.y = i;
            }
            return acc;
        }
        "#,
    )
    .expect("setup 1200 accessors");

    // Warm up IC sites before measuring linear scaling (50k ops vs 200k ops).
    let _ = vm.eval_ts("runIcLoop(1000)").expect("ic warmup");
    let (hits_before, _) = vm.ic_stats();

    let t_small = Instant::now();
    let r_small = vm.eval_ts("runIcLoop(25000)").expect("50k ops");
    let dt_small = t_small.elapsed().as_secs_f64().max(1e-6);

    let t_large = Instant::now();
    let r_large = vm.eval_ts("runIcLoop(100000)").expect("200k ops");
    let dt_large = t_large.elapsed().as_secs_f64().max(1e-6);
    let (hits_after, _) = vm.ic_stats();

    assert_eq!(vm.word_to_jsval(r_small), JsVal::Num(25000.0));
    assert_eq!(vm.word_to_jsval(r_large), JsVal::Num(100000.0));
    assert_ne!(vm.word_to_jsval(r_small), vm.word_to_jsval(r_large));
    assert!(
        hits_after.saturating_sub(hits_before) >= 240_000,
        "expected >= 240k IC hits, got {}",
        hits_after.saturating_sub(hits_before)
    );

    let ratio = dt_large / dt_small;
    assert!(
        ratio < 10.0,
        "expected linear IC scaling, got ratio={ratio:.2} ({dt_small:.4}s -> {dt_large:.4}s)"
    );
    assert!(
        dt_large < 0.5,
        "expected 200,000 IC ops < 0.5s, got {dt_large:.4}s"
    );

    let gc_start = Instant::now();
    let _ = vm.collect_garbage();
    let gc_dt = gc_start.elapsed().as_secs_f64();
    assert!(gc_dt < 0.25, "expected GC with 1,200 accessors < 0.25s, got {gc_dt:.4}s");
    let acc_check = vm.eval_ts("accObjs[1199].val").expect("accessor survived GC");
    assert_eq!(vm.word_to_jsval(acc_check), JsVal::Num(1199.0));
}
