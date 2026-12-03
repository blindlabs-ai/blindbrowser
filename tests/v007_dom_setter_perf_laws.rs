//! Counterfactual performance, dirty-generation, and semantic laws for hot DOM
//! `textContent` and `CSSStyleDeclaration` (`style.color` / `style.backgroundColor`)
//! setter paths and Inline-Cache (IC) security guards.

#![forbid(unsafe_code)]

use blindbrowser::html5_tree::parse_html5;
use blindbrowser::reg_vm::RegVm;
use blindbrowser::{JsPolicy, JsTrap, JsVal};
use std::time::Instant;

fn setup_grid_vm() -> (RegVm, blindbrowser::html_dom::Document) {
    let mut html = String::from("<!doctype html><html><body><pre id=\"hero-ascii\">");
    for _ in 0..2160 {
        html.push_str("<span>.</span>");
    }
    html.push_str("</pre></body></html>");
    let mut doc = parse_html5(&html);
    let mut vm = RegVm::new(JsPolicy {
        max_fuel: 20_000_000,
        max_heap_objects: 65_536,
        ..JsPolicy::default()
    });
    vm.install_web_apis();
    vm.eval_ts_with_doc(
        r##"
        const pre = document.getElementById("hero-ascii");
        const spans = pre.children;
        const chars = [".", ":", "-", "=", "+", "*", "#", "@"];
        const colors = ["#888888", "#aaaaaa", "#cccccc", "#ffffff", "#ff5500", "#00ccff"];
        function drawFrame(frame) {
            const n = spans.length;
            for (let i = 0; i < n; i++) {
                const sp = spans[i];
                const ch = chars[(i + frame) & 7];
                const hex = colors[(i + frame) % 6];
                sp.textContent = ch;
                sp.style.color = hex;
            }
            return n;
        }
        drawFrame(0);
        "##,
        Some(&mut doc),
    )
    .expect("setup grid");
    (vm, doc)
}

#[test]
fn hot_dom_2160_setter_frame_time_and_heap_bounded() {
    let (mut vm, mut doc) = setup_grid_vm();
    let heap_after_init = vm.heap_len();
    let strings_after_init = vm.strings.len();
    let mut frame_ms = Vec::with_capacity(60);
    for f in 1..=60 {
        let src = format!("drawFrame({f})");
        let t0 = Instant::now();
        let res = vm.eval_ts_with_doc(&src, Some(&mut doc)).expect("drawFrame");
        let dt = t0.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(vm.word_to_jsval(res), JsVal::Num(2160.0));
        frame_ms.push(dt);
    }
    let heap_after_60 = vm.heap_len();
    let strings_after_60 = vm.strings.len();
    let strings_delta = strings_after_60.saturating_sub(strings_after_init);
    frame_ms.sort_by(|a, b| a.total_cmp(b));
    let p50 = frame_ms[frame_ms.len() / 2];
    let p99 = frame_ms[(frame_ms.len() * 99) / 100];
    eprintln!(
        "v007_2160_js: p50={p50:.2}ms p99={p99:.2}ms heap_init={heap_after_init} heap_60={heap_after_60} strings_init={strings_after_init} strings_60={strings_after_60} delta={strings_delta}"
    );
    assert!(p50 < 5.0, "expected p50 < 5.0 ms, got {p50:.2} ms");
    assert!(p99 < 5.0, "expected p99 < 5.0 ms, got {p99:.2} ms");
    assert_eq!(heap_after_60, heap_after_init, "heap grew across 60 frames");
    assert!(
        strings_delta <= 16,
        "string pool leaked across 60 frames: init={strings_after_init} after_60={strings_after_60} delta={strings_delta}"
    );

    let sample = vm
        .eval_ts_with_doc(
            r##"spans[0].textContent + "|" + spans[0].style.color + "|" + spans[1].textContent + "|" + spans[1].style.color"##,
            Some(&mut doc),
        )
        .expect("sample frame 60");
    assert_eq!(
        vm.word_to_jsval(sample),
        JsVal::Str("+|#888888|*|#aaaaaa".to_string())
    );
    let pre_eid = doc.get_element_by_id("hero-ascii").expect("hero-ascii id");
    let first_span = doc.node(pre_eid).expect("pre node").children[0];
    let second_span = doc.node(pre_eid).expect("pre node").children[1];
    assert_eq!(doc.text_content(first_span), "+");
    assert!(
        doc.get_attr(first_span, "style")
            .is_some_and(|s| s.contains("color: #888888")),
        "expected frame 60 inline color on first span, got {:?}",
        doc.get_attr(first_span, "style")
    );
    assert!(
        doc.get_attr(second_span, "style")
            .is_some_and(|s| s.contains("color: #aaaaaa")),
        "expected frame 60 inline color on second span, got {:?}",
        doc.get_attr(second_span, "style")
    );
}

#[test]
fn counterfactual_noop_vs_mutation_dirty_gen_law() {
    let (mut vm, mut doc) = setup_grid_vm();
    doc.paint_only_eligible = true;

    let dirty_before = doc.dirty_gen;
    let paint_before = doc.paint_dirty_gen;
    let layout_before = doc.layout_dirty_gen;

    // Counterfactual 1: identical re-write across all 2,160 spans must be a true no-op.
    vm.eval_ts_with_doc("drawFrame(0)", Some(&mut doc))
        .expect("noop drawFrame(0)");
    assert_eq!(doc.dirty_gen, dirty_before, "no-op writes must not bump dirty_gen");
    assert_eq!(
        doc.paint_dirty_gen, paint_before,
        "no-op writes must not bump paint_dirty_gen"
    );
    assert_eq!(
        doc.layout_dirty_gen, layout_before,
        "no-op writes must not bump layout_dirty_gen"
    );

    // Counterfactual 2: equal-length text & color mutation bumps dirty_gen/paint_dirty_gen
    // while preserving layout_dirty_gen.
    vm.eval_ts_with_doc("drawFrame(1)", Some(&mut doc))
        .expect("mutate drawFrame(1)");
    assert_ne!(doc.dirty_gen, dirty_before, "mutation must bump dirty_gen");
    assert_ne!(
        doc.paint_dirty_gen, paint_before,
        "mutation must bump paint_dirty_gen"
    );
    assert_eq!(
        doc.layout_dirty_gen, layout_before,
        "equal-length text + color updates must preserve layout_dirty_gen"
    );

    // Counterfactual 3: length-changing textContent update must bump layout_dirty_gen.
    let dirty_after_paint = doc.dirty_gen;
    vm.eval_ts_with_doc(r#"spans[0].textContent = "longer-cell";"#, Some(&mut doc))
        .expect("length-changing write");
    assert_ne!(doc.dirty_gen, dirty_after_paint);
    assert_ne!(
        doc.layout_dirty_gen, layout_before,
        "length-changing textContent must bump layout_dirty_gen"
    );
}

#[test]
fn css_style_declaration_and_mutation_observer_semantic_parity() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);

    let html = r#"<!doctype html><html><body><span id="box" style="color: #111111;">A</span></body></html>"#;
    let mut doc = parse_html5(html);
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();

    let res = vm
        .eval_ts_with_doc(
            r##"
            const box = document.getElementById("box");
            const initColor = box.style.color;
            const initCs = getComputedStyle(box).color;

            const logs = [];
            const mo = new MutationObserver((recs) => {
                for (const r of recs) {
                    logs.push(r.type + ":" + (r.attributeName || ""));
                }
            });
            mo.observe(box, {
                attributes: true,
                attributeOldValue: true,
                characterData: true,
                childList: true,
                subtree: true
            });

            // Mutate color, backgroundColor, and textContent
            box.textContent = "B";
            box.style.color = "#ff5500";
            box.style.backgroundColor = "#112233";
            const afterDirect = box.style.color + "|" + box.style.backgroundColor + "|"
                + box.style.getPropertyValue("background-color") + "|"
                + getComputedStyle(box).backgroundColor;
            const mutBatch1 = mo.takeRecords().map((r) => r.type + ":" + (r.attributeName || "")).join(",");

            // No-op repeat must emit zero MutationRecords
            box.textContent = "B";
            box.style.color = "#ff5500";
            box.style.backgroundColor = "#112233";
            const noopBatch = mo.takeRecords().length;

            // setProperty / removeProperty parity
            box.style.setProperty("color", "#00aa88");
            const afterSetProp = box.style.color;
            const removedColor = box.style.removeProperty("color");
            const afterRemProp = box.style.color + "|" + box.style.getPropertyValue("color");

            // cssText overwrite parity (replaces prior declarations synchronously)
            box.style.cssText = "color: #abcdef; background-color: #123456;";
            const afterCssText1 = box.style.color + "|" + box.style.backgroundColor + "|"
                + getComputedStyle(box).color + "|" + box.style.cssText;
            box.style.cssText = "color: #654321;";
            const afterCssText2 = box.style.color + "|" + (box.style.backgroundColor || "") + "|"
                + box.style.getPropertyValue("background-color");

            [
                initColor,
                initCs,
                afterDirect,
                mutBatch1,
                noopBatch,
                afterSetProp,
                removedColor,
                afterRemProp,
                afterCssText1,
                afterCssText2,
                box.textContent
            ].join(" || ")
            "##,
            Some(&mut doc),
        )
        .expect("semantic parity");

    let actual = vm.format_word(res);
    let expected = [
        "#111111",
        "#111111",
        "#ff5500|#112233|#112233|#112233",
        "characterData:,childList:,attributes:style,attributes:style",
        "0",
        "#00aa88",
        "#00aa88",
        "|",
        "#abcdef|#123456|#abcdef|color: #abcdef; background-color: #123456;",
        "#654321||",
        "B",
    ]
    .join(" || ");
    assert_eq!(actual, expected);

    let box_eid = doc.get_element_by_id("box").expect("box id");
    assert_eq!(doc.text_content(box_eid), "B");
    assert_eq!(doc.get_attr(box_eid, "style"), Some("color: #654321;"));
}

#[test]
fn ic_fast_path_preserves_proto_security_guards() {
    let html = r#"<!doctype html><html><body><span id="sp">.</span></body></html>"#;
    let mut doc = parse_html5(html);
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();

    // Warm IC sites on elem, CSSStyleDeclaration, and plain objects
    vm.eval_ts_with_doc(
        r##"
        const sp = document.getElementById("sp");
        const plain = { a: 1 };
        for (let i = 0; i < 8; i++) {
            sp.textContent = "x";
            sp.style.color = "#111111";
            plain.a = i;
            const _read = sp.textContent + sp.style.cssText + plain.a;
        }
        "##,
        Some(&mut doc),
    )
    .expect("warm IC");

    let proto_read = vm
        .eval_ts_with_doc(
            "sp.__proto__ === HTMLSpanElement.prototype \
             && Object.getPrototypeOf(HTMLSpanElement.prototype) === HTMLElement.prototype \
             && (sp instanceof HTMLElement)",
            Some(&mut doc),
        )
        .expect("elem __proto__ read");
    assert_eq!(vm.word_to_jsval(proto_read), JsVal::Bool(true));

    let plain_ctor_ok = vm
        .eval_ts_with_doc("plain.constructor === Object", Some(&mut doc))
        .expect("plain constructor read");
    assert_eq!(vm.word_to_jsval(plain_ctor_ok), JsVal::Bool(true));

    for blocked in [
        "sp.__proto__ = {};",
        "sp.constructor = 1;",
        "sp.prototype = {};",
        "sp.style.__proto__;",
        "sp.style.__proto__ = {};",
        "CSSStyleDeclaration.prototype.pwn = 1;",
        "HTMLElement.prototype.constructor = 1;",
        "Object.prototype.pwn = 1;",
        "Element.prototype.pwn = 1;",
        "plain.constructor.prototype.pwn = 1;",
        "plain.__proto__.pwn = 1;",
    ] {
        let res = vm.eval_ts_with_doc(blocked, Some(&mut doc));
        assert!(
            matches!(res, Err(JsTrap::PrototypePollutionBlocked)),
            "expected PrototypePollutionBlocked for `{blocked}`, got {res:?}"
        );
    }
    let fn_ctor_res = vm.eval_ts_with_doc("plain.constructor.constructor('return 1');", Some(&mut doc));
    assert!(
        matches!(fn_ctor_res, Err(JsTrap::DynamicCodeForbidden)),
        "expected DynamicCodeForbidden for plain.constructor.constructor, got {fn_ctor_res:?}"
    );

    // Verify Proxy & Object.defineProperty accessor traps still fire after IC warmup
    let trapped = vm
        .eval_ts_with_doc(
            r##"
            const acc = {};
            let hidden = 10;
            Object.defineProperty(acc, "val", {
                get() { return hidden; },
                set(v) { hidden = v * 2; }
            });
            acc.val = 21;
            const accOut = acc.val;

            const px = new Proxy({ k: 3 }, {
                get(t, p) { return t[p] + 10; },
                set(t, p, v) { t[p] = v + 1; return true; }
            });
            px.k = 5;
            accOut + ":" + px.k
            "##,
            Some(&mut doc),
        )
        .expect("accessor & proxy traps");
    assert_eq!(vm.word_to_jsval(trapped), JsVal::Str("42:16".to_string()));
}
