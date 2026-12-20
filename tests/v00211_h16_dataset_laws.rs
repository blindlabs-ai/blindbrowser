//! WHATWG HTML Sec 3.2.6.6 Live `DOMStringMap` (`el.dataset`) counterfactual laws.

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::MediaEnv;
use blindbrowser::css_layout::ColorRgba;
use blindbrowser::css_measure::compute_box_styles;
use blindbrowser::html5_tree::parse_html5;
use blindbrowser::reg_vm::RegVm;
use blindbrowser::{JsPolicy, JsVal};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn eval_str(vm: &mut RegVm, doc: &mut blindbrowser::html_dom::Document, src: &str) -> String {
    let w = vm.eval_ts_with_doc(src, Some(doc)).expect("eval_ts_with_doc");
    match vm.word_to_jsval(w) {
        JsVal::Str(s) => s,
        other => panic!("expected string from {src:?}, got {other:?}"),
    }
}

fn html_bg_color(doc: &blindbrowser::html_dom::Document, css: &str) -> ColorRgba {
    let env = MediaEnv::new(1280, 720);
    let styles = compute_box_styles(doc, css, &env);
    let html_id = (0..doc.nodes.len())
        .find(|&id| doc.element(id).is_some_and(|e| e.tag == "html"))
        .expect("html element");
    styles[html_id].background
}

#[test]
fn law_h16_dataset_theme_switches_dom_attr_and_css_cascade() {
    let css = r#"
        html[data-theme="dark"] { background-color: rgb(16, 24, 32); }
        html[data-theme="light"] { background-color: rgb(240, 244, 248); }
    "#;
    let html = r#"<!doctype html><html data-theme="dark"><body><p>Theme</p></body></html>"#;
    let mut doc = parse_html5(html);
    let dark_bg = html_bg_color(&doc, css);
    assert_eq!(dark_bg, ColorRgba { r: 16, g: 24, b: 32, a: 255 });

    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    let res = eval_str(
        &mut vm,
        &mut doc,
        r#"
        const root = document.documentElement;
        const ds = root.dataset;
        const before = root.getAttribute("data-theme") + ":" + ds.theme + ":" + (ds instanceof DOMStringMap);
        ds.theme = "light";
        const afterSet = root.getAttribute("data-theme") + ":" + ds.theme;
        const hasBeforeDel = "theme" in ds;
        const delOk = delete root.dataset.theme;
        const afterDel = root.getAttribute("data-theme") + ":" + ds.theme + ":" + ("theme" in ds) + ":" + delOk;
        root.dataset.theme = "light";
        before + "|" + afterSet + "|" + hasBeforeDel + "|" + afterDel + "|" + root.getAttribute("data-theme");
        "#,
    );
    assert_eq!(
        res,
        "dark:dark:true|light:light|true|null:undefined:false:true|light"
    );

    let light_bg = html_bg_color(&doc, css);
    assert_eq!(light_bg, ColorRgba { r: 240, g: 244, b: 248, a: 255 });
    assert_ne!(dark_bg, light_bg, "dataset.theme write must flip CSS background");

    // Counterfactual: delete dataset.theme clears attribute and unmatches [data-theme="light"].
    let del_res = eval_str(
        &mut vm,
        &mut doc,
        r#"delete document.documentElement.dataset.theme; String(document.documentElement.getAttribute("data-theme"));"#,
    );
    assert_eq!(del_res, "null");
    assert_ne!(html_bg_color(&doc, css), light_bg);
}

#[test]
fn law_h16_dataset_splitmix64_bidirectional_sync_and_enumeration() {
    let mut rng = 0x2026_1220_0016_0005u64;
    let mut doc = parse_html5(r#"<!doctype html><html><body><div id="box"></div></body></html>"#);
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();

    for _ in 0..8 {
        let tag_a = (splitmix64(&mut rng) % 900) + 100;
        let tag_b = (splitmix64(&mut rng) % 900) + 100;
        let camel_key = format!("fooBarK{tag_a}");
        let attr_name = format!("data-foo-bar-k{tag_a}");
        let val1 = format!("v1_{tag_a}_{}", splitmix64(&mut rng) % 10000);
        let val2 = format!("v2_{tag_b}_{}", splitmix64(&mut rng) % 10000);
        assert_ne!(val1, val2);

        let script = format!(
            r#"
            (() => {{
                const el = document.getElementById("box");
                const ds = el.dataset;
                ds["{camel_key}"] = "{val1}";
                const attr1 = el.getAttribute("{attr_name}");
                const read1 = ds["{camel_key}"];
                const in1 = "{camel_key}" in ds;
                const keys1 = Object.keys(ds).join(",");
                let forIn1 = [];
                for (const k in ds) {{ forIn1.push(k); }}
                const vals1 = Object.values(ds).join(",");
                const entries1 = Object.entries(ds).map((p) => p[0] + "=" + p[1]).join(",");
                const delOk = delete ds["{camel_key}"];
                const attrDel = el.getAttribute("{attr_name}");
                const readDel = ds["{camel_key}"];
                const inDel = "{camel_key}" in ds;
                const keysDel = Object.keys(ds).join(",");
                el.setAttribute("{attr_name}", "{val2}");
                const read2 = ds["{camel_key}"];
                const in2 = "{camel_key}" in ds;
                const keys2 = Object.keys(ds).join(",");
                delete ds["{camel_key}"];
                return [
                    attr1, read1, in1, keys1, forIn1.join(","), vals1, entries1,
                    delOk, String(attrDel), String(readDel), inDel, keysDel,
                    read2, in2, keys2, typeof ds.toString, "toString" in ds
                ].join("|");
            }})();
            "#
        );
        let got = eval_str(&mut vm, &mut doc, &script);
        let expected = format!(
            "{val1}|{val1}|true|{camel_key}|{camel_key}|{val1}|{camel_key}={val1}|true|null|undefined|false||{val2}|true|{camel_key}|function|true"
        );
        assert_eq!(got, expected, "roundtrip failed for {camel_key}");
        let box_id = doc.get_element_by_id("box").expect("box element");
        assert_eq!(doc.get_attr(box_id, &attr_name), None);
    }
}

#[test]
fn law_h16_dataset_empty_string_and_js_coercion() {
    let mut doc = parse_html5(r#"<!doctype html><html><body><div id="c"></div></body></html>"#);
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    let res = eval_str(
        &mut vm,
        &mut doc,
        r#"
        const el = document.getElementById("c");
        el.dataset.emptyFlag = "";
        el.dataset.countVal = 42;
        el.dataset.nullVal = null;
        el.dataset.undefVal = undefined;
        [
            el.getAttribute("data-empty-flag"),
            el.dataset.emptyFlag,
            "emptyFlag" in el.dataset,
            el.getAttribute("data-count-val"),
            el.getAttribute("data-null-val"),
            el.getAttribute("data-undef-val"),
            el.dataset.missingKey === undefined,
            "missingKey" in el.dataset
        ].join("|");
        "#,
    );
    assert_eq!(res, "||true|42|null|undefined|true|false");
}
