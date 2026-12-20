//! WHATWG DOM `Element`/`Node`/`SVGElement` `[[HasProperty]]` (`in`/`Reflect.has`) commutation
//! and `DOMTokenList` (`classList`) multi-arg `add`/`remove` & two-arg `toggle(tok, force)`
//! counterfactual laws (`H13` Lane F).

use blindbrowser::html_dom::parse_html_sanitized;
use blindbrowser::reg_vm::RegVm;
use blindbrowser::zero_js_ast::{JsPolicy, JsTrap};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn eval_with_doc(src: &str) -> Result<String, JsTrap> {
    let mut vm = RegVm::new(JsPolicy::browser_default());
    vm.install_web_apis();
    let mut doc =
        parse_html_sanitized("<!doctype html><html><body><div id='root'></div></body></html>");
    vm.eval_ts_with_doc(src, Some(&mut doc))
        .map(|w| vm.format_word(w))
}

#[test]
fn dom_has_property_commutes_with_get_for_html_and_svg() {
    let mut rng = 0x13_000F_5EED_0001u64;
    let missing_a = format!("__missing_{:x}", splitmix64(&mut rng) & 0xFFFF_FFFF);
    let missing_b = format!("__missing_{:x}", splitmix64(&mut rng) & 0xFFFF_FFFF);
    assert_ne!(missing_a, missing_b);

    let props = [
        "classList",
        "className",
        "id",
        "tagName",
        "nodeName",
        "nodeType",
        "localName",
        "namespaceURI",
        "prefix",
        "children",
        "childNodes",
        "parentNode",
        "parentElement",
        "firstChild",
        "lastChild",
        "nextSibling",
        "previousSibling",
        "firstElementChild",
        "lastElementChild",
        "childElementCount",
        "nextElementSibling",
        "previousElementSibling",
        "innerHTML",
        "outerHTML",
        "textContent",
        "style",
        "dataset",
        "attributes",
        "ownerDocument",
        "isConnected",
        "baseURI",
        "slot",
        "shadowRoot",
        "scrollTop",
        "scrollLeft",
        "scrollWidth",
        "scrollHeight",
        "clientTop",
        "clientLeft",
        "clientWidth",
        "clientHeight",
    ];
    let html_only_props = ["offsetTop", "offsetLeft", "offsetWidth", "offsetHeight"];
    let props_js = props
        .iter()
        .map(|p| format!("\"{p}\""))
        .collect::<Vec<_>>()
        .join(",");
    let html_props_js = html_only_props
        .iter()
        .map(|p| format!("\"{p}\""))
        .collect::<Vec<_>>()
        .join(",");

    let run = |missing: &str| -> String {
        let src = format!(
            r#"
            const props = [{props_js}];
            const htmlOnly = [{html_props_js}];
            const elems = [
                ["u", document.createElement("_"), true],
                ["div", document.createElement("div"), true],
                ["span", document.createElement("span"), true],
                ["a", document.createElement("a"), true],
                ["svg_g", document.createElementNS("http://www.w3.org/2000/svg", "g"), false],
                ["svg_root", document.createElementNS("http://www.w3.org/2000/svg", "svg"), false],
                ["svg_path", document.createElementNS("http://www.w3.org/2000/svg", "path"), false],
                ["svg_unknown", document.createElementNS("http://www.w3.org/2000/svg", "customEl"), false],
                ["xml_node", document.createElementNS("urn:example:ns", "item"), false],
                ["root", document.getElementById("root"), true]
            ];
            const bad = [];
            for (const [label, el, isHtml] of elems) {{
                for (const p of props) {{
                    const inOk = p in el;
                    const rhOk = Reflect.has(el, p);
                    if (!inOk || !rhOk) {{
                        bad.push(label + "." + p + ":" + inOk + "/" + rhOk);
                    }}
                }}
                if (isHtml) {{
                    for (const p of htmlOnly) {{
                        if (!(p in el) || !Reflect.has(el, p)) {{
                            bad.push(label + "." + p + ":html");
                        }}
                    }}
                }}
                if ("{missing}" in el) bad.push(label + ".missing:in");
                if (Reflect.has(el, "{missing}")) bad.push(label + ".missing:rh");
            }}
            const textN = document.createTextNode("hi");
            if (!("data" in textN) || !("nodeType" in textN) || !("textContent" in textN)) {{
                bad.push("text:core");
            }}
            if ("{missing}" in textN) bad.push("text.missing");
            const cmtN = document.createComment("c");
            if (!("data" in cmtN) || !("nodeType" in cmtN)) {{
                bad.push("comment:core");
            }}
            if ("{missing}" in cmtN) bad.push("comment.missing");
            const frag = document.createDocumentFragment();
            if (!("children" in frag) || !("childNodes" in frag) || !("nodeType" in frag)) {{
                bad.push("frag:core");
            }}
            if ("{missing}" in frag) bad.push("frag.missing");
            JSON.stringify(bad)
            "#
        );
        eval_with_doc(&src).expect("DOM hasProperty probe must eval cleanly")
    };

    assert_eq!(run(&missing_a), "[]");
    assert_eq!(run(&missing_b), "[]");
}

#[test]
fn dom_has_property_svg_and_element_specific_members() {
    let src = r#"
        const bad = [];
        const g = document.createElementNS("http://www.w3.org/2000/svg", "g");
        const d = document.createElement("div");
        const l = document.createElement("link");
        const ifr = document.createElement("iframe");
        const a = document.createElement("a");
        const chk = [
            ["classList" in d, true, "d.classList"],
            ["classList" in g, true, "g.classList"],
            [Reflect.has(d, "classList"), true, "rh.d.classList"],
            [Reflect.has(g, "classList"), true, "rh.g.classList"],
            ["getAttribute" in d, true, "d.getAttribute"],
            ["getAttribute" in g, true, "g.getAttribute"],
            ["appendChild" in d, true, "d.appendChild"],
            ["appendChild" in g, true, "g.appendChild"],
            ["addEventListener" in d, true, "d.addEventListener"],
            ["addEventListener" in g, true, "g.addEventListener"],
            ["ownerSVGElement" in g, true, "g.ownerSVGElement"],
            ["viewportElement" in g, true, "g.viewportElement"],
            ["relList" in l, true, "l.relList"],
            ["sandbox" in ifr, true, "ifr.sandbox"],
            ["href" in a, true, "a.href"],
            ["value" in document.createElement("input"), true, "input.value"],
            ["__nonexistent__" in d, false, "d.missing"],
            ["__nonexistent__" in g, false, "g.missing"]
        ];
        for (const [got, exp, name] of chk) {
            if (got !== exp) bad.push(name + "=" + got);
        }
        JSON.stringify(bad)
    "#;
    assert_eq!(eval_with_doc(src).expect("element-specific probe"), "[]");
}

#[test]
fn dom_token_list_multi_arg_and_toggle_force_counterfactual_laws() {
    let mut rng = 0x13_000F_5EED_0002u64;
    let c1 = format!("c1_{:x}", splitmix64(&mut rng) & 0xFFFF);
    let c2 = format!("c2_{:x}", splitmix64(&mut rng) & 0xFFFF);
    let c3 = format!("c3_{:x}", splitmix64(&mut rng) & 0xFFFF);
    let c4 = format!("c4_{:x}", splitmix64(&mut rng) & 0xFFFF);
    assert_ne!(c1, c2);
    assert_ne!(c3, c4);

    let run = |tag: &str, ns: Option<&str>| -> String {
        let create = match ns {
            Some(uri) => format!(r#"document.createElementNS("{uri}", "{tag}")"#),
            None => format!(r#"document.createElement("{tag}")"#),
        };
        let src = format!(
            r#"
            const e = {create};
            e.classList.add("{c1}", "{c2}");
            const afterAdd = [e.classList.contains("{c1}"), e.classList.contains("{c2}"), e.classList.length];
            e.classList.add("{c1}", "{c4}");
            const afterDedup = [e.classList.contains("{c4}"), e.classList.length];
            const tFalseAbsent = e.classList.toggle("{c3}", false);
            const hasAfterFalseAbsent = e.classList.contains("{c3}");
            const tTrue = e.classList.toggle("{c3}", true);
            const hasAfterTrue = e.classList.contains("{c3}");
            const tTrueIdem = e.classList.toggle("{c3}", true);
            const tFalsePresent = e.classList.toggle("{c3}", false);
            const hasAfterFalsePresent = e.classList.contains("{c3}");
            const tNoForceOn = e.classList.toggle("{c3}");
            const tNoForceOff = e.classList.toggle("{c3}");
            e.classList.remove("{c1}", "{c2}");
            const afterRem = [e.classList.contains("{c1}"), e.classList.contains("{c2}"), e.classList.contains("{c4}"), e.classList.length];
            JSON.stringify([
                afterAdd, afterDedup,
                tFalseAbsent, hasAfterFalseAbsent,
                tTrue, hasAfterTrue, tTrueIdem,
                tFalsePresent, hasAfterFalsePresent,
                tNoForceOn, tNoForceOff,
                afterRem
            ])
            "#
        );
        eval_with_doc(&src).expect("DOMTokenList counterfactual must eval cleanly")
    };

    let exp = "[[true,true,2],[true,3],false,false,true,true,true,false,false,true,false,[false,false,true,1]]";
    assert_eq!(run("_", None), exp);
    assert_eq!(run("div", None), exp);
    assert_eq!(run("g", Some("http://www.w3.org/2000/svg")), exp);

    // Also test relList (non-class DOMTokenList) multi-arg add/remove/toggle.
    let rel_src = format!(
        r#"
        const l = document.createElement("link");
        l.relList.add("preload", "noopener");
        const r1 = [l.relList.contains("preload"), l.relList.contains("noopener"), l.relList.length];
        const tf = l.relList.toggle("prefetch", false);
        const tt = l.relList.toggle("prefetch", true);
        const tf2 = l.relList.toggle("prefetch", false);
        l.relList.remove("preload", "noopener");
        JSON.stringify([r1, tf, tt, tf2, l.relList.length])
        "#
    );
    assert_eq!(
        eval_with_doc(&rel_src).expect("relList probe"),
        "[[true,true,2],false,true,false,0]"
    );
}

#[test]
fn policy_a_prototype_pollution_and_eval_in_window_stay_locked() {
    let mut rng = 0x13_000F_5EED_0003u64;
    let tok = format!("p_{:x}", splitmix64(&mut rng) & 0xFFFF);

    let fn_meta = eval_with_doc(
        r#"Object.defineProperty(Function.prototype, Symbol.for("metadata"), { value: null });"#,
    );
    assert!(
        matches!(fn_meta, Err(JsTrap::PrototypePollutionBlocked)),
        "Function.prototype[Symbol.for('metadata')] mutation must stay blocked, got {fn_meta:?}"
    );

    let elem_def = eval_with_doc(&format!(
        r#"Object.defineProperty(Element.prototype, "classList", {{ value: "{tok}" }});"#
    ));
    assert!(
        matches!(elem_def, Err(JsTrap::PrototypePollutionBlocked)),
        "Element.prototype.classList non-callable value defineProperty must stay blocked, got {elem_def:?}"
    );

    let dtl_def = eval_with_doc(&format!(
        r#"DOMTokenList.prototype.toggle = "{tok}";"#
    ));
    assert!(
        matches!(dtl_def, Err(JsTrap::PrototypePollutionBlocked)),
        "DOMTokenList.prototype.toggle non-callable mutation must stay blocked, got {dtl_def:?}"
    );

    let eval_in = eval_with_doc(r#""eval" in window"#);
    assert!(
        matches!(eval_in, Err(JsTrap::DynamicCodeForbidden)),
        "\"eval\" in window must stay blocked, got {eval_in:?}"
    );

    let eval_rh = eval_with_doc(r#"Reflect.has(window, "eval")"#);
    assert!(
        matches!(eval_rh, Err(JsTrap::DynamicCodeForbidden)),
        "Reflect.has(window, \"eval\") must stay blocked, got {eval_rh:?}"
    );
}
