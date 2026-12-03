//! SplitMix64 counterfactual laws for Phase 2 WebIDL wiring, reflection, constants, and XPath.

#![forbid(unsafe_code)]

use blindbrowser::{parse_html_sanitized, BrowserTab, JsPolicy, JsTrap, JsVal, RegVm};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn new_vm() -> RegVm {
    let mut vm = RegVm::new(JsPolicy {
        max_fuel: 500_000,
        max_heap_objects: 64_000,
        ..JsPolicy::default()
    });
    vm.page_url = "https://app.example.test/sub/page.html".to_string();
    vm.install_web_apis();
    vm
}

#[test]
fn law1_reflect_live_js_put_get_and_get_put_counterfactual() {
    let mut rng = 0x5630_3032_3130_0001u64;
    let s1 = (splitmix64(&mut rng) & 0xFFFF) + 17;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) + 70_017;
    assert_ne!(s1, s2);

    let run_case = |seed: u64| -> String {
        let html = concat!(
            "<!doctype html><html><body>",
            "<form>",
            "<label id=\"lbl\">L</label>",
            "<input id=\"inp\" maxlength=\"notnum\">",
            "<button id=\"btn\" type=\"submit\">Go</button>",
            "</form>",
            "<a id=\"lnk\">A</a>",
            "<img id=\"pic\">",
            "<script id=\"scr\"></script>",
            "</body></html>",
        );
        let mut doc = parse_html_sanitized(html);
        doc.allow_airlocked_script_src = true;
        let mut vm = new_vm();
        let max_len = 12 + (seed % 40) as i32;
        let img_w = 120 + (seed % 200) as u32;
        let js = format!(
            r#"
const inp = document.getElementById("inp");
const defMax = inp.maxLength;
inp.placeholder = "p_{seed}";
inp.disabled = true;
inp.maxLength = {max_len};
inp.formAction = "/submit/{seed}";
const inpOk = defMax === -1
  && inp.placeholder === "p_{seed}"
  && inp.getAttribute("placeholder") === "p_{seed}"
  && inp.disabled === true
  && inp.hasAttribute("disabled") === true
  && inp.maxLength === {max_len}
  && inp.formAction === "https://app.example.test/submit/{seed}";
inp.disabled = false;
const inpBoolOff = !inp.disabled && !inp.hasAttribute("disabled");

const lnk = document.getElementById("lnk");
lnk.target = "_blank";
lnk.rel = "noopener_{seed}";
lnk.href = "/item/{seed}";
const lnkOk = lnk.target === "_blank"
  && lnk.rel === "noopener_{seed}"
  && lnk.href === "https://app.example.test/item/{seed}"
  && lnk.getAttribute("href") === "/item/{seed}";

const pic = document.getElementById("pic");
pic.alt = "alt_{seed}";
pic.isMap = true;
pic.width = {img_w};
pic.src = "img/{seed}.png";
const picOk = pic.alt === "alt_{seed}"
  && pic.isMap === true
  && pic.width === {img_w}
  && pic.src === "https://app.example.test/sub/img/{seed}.png";

const btn = document.getElementById("btn");
btn.disabled = true;
btn.name = "btn_{seed}";
btn.formAction = "/act/{seed}";
const btnOk = btn.disabled === true
  && btn.name === "btn_{seed}"
  && btn.formAction === "https://app.example.test/act/{seed}";

const lbl = document.getElementById("lbl");
lbl.htmlFor = "for_{seed}";
const lblOk = lbl.htmlFor === "for_{seed}" && lbl.getAttribute("for") === "for_{seed}";

const scr = document.createElement("script");
scr.id = "scr";
document.body.appendChild(scr);
scr.defer = true;
scr.async = true;
scr.type = "module";
scr.src = "mod/{seed}.js";
const scrOk = scr.defer === true
  && scr.async === true
  && scr.type === "module"
  && scr.src === "https://app.example.test/sub/mod/{seed}.js";

[
  inpOk, inpBoolOff, lnkOk, picOk, btnOk, lblOk, scrOk,
  inp.placeholder, lnk.href, pic.src, btn.name, lbl.htmlFor, scr.src
].join("|");
"#
        );
        let res = vm.eval_ts_with_doc(&js, Some(&mut doc)).expect("law1 reflect");
        let s = vm.format_word(res);
        assert!(s.starts_with("true|true|true|true|true|true|true|"), "reflect check failed: {s}");
        s
    };

    let out1 = run_case(s1);
    let out2 = run_case(s2);
    assert_ne!(out1, out2);
}

#[test]
fn law2_webidl_constants_live_on_constructors_and_prototypes() {
    let mut rng = 0x5630_3032_3130_0002u64;
    let s1 = (splitmix64(&mut rng) & 0xFFFF) + 31;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) + 80_031;
    assert_ne!(s1, s2);

    let run_case = |seed: u64| -> String {
        let mut doc = parse_html_sanitized("<!doctype html><html><body><div></div></body></html>");
        let mut vm = new_vm();
        let js = format!(
            r#"
const div = document.querySelector("div");
const ev = new Event("x");
const xhr = new XMLHttpRequest();
const xr = document.evaluate(".", document, null, XPathResult.ANY_TYPE, null);
const nodeOk = Node.ELEMENT_NODE === 1
  && Node.TEXT_NODE === 3
  && Node.DOCUMENT_NODE === 9
  && div.ELEMENT_NODE === 1
  && div.DOCUMENT_NODE === 9;
const evOk = Event.NONE === 0
  && Event.CAPTURING_PHASE === 1
  && Event.AT_TARGET === 2
  && Event.BUBBLING_PHASE === 3
  && ev.BUBBLING_PHASE === 3;
const xhrOk = XMLHttpRequest.UNSENT === 0
  && XMLHttpRequest.OPENED === 1
  && XMLHttpRequest.HEADERS_RECEIVED === 2
  && XMLHttpRequest.LOADING === 3
  && XMLHttpRequest.DONE === 4
  && xhr.DONE === 4;
const xpOk = XPathResult.ANY_TYPE === 0
  && XPathResult.NUMBER_TYPE === 1
  && XPathResult.STRING_TYPE === 2
  && XPathResult.BOOLEAN_TYPE === 3
  && XPathResult.ORDERED_NODE_ITERATOR_TYPE === 5
  && XPathResult.ORDERED_NODE_SNAPSHOT_TYPE === 7
  && XPathResult.FIRST_ORDERED_NODE_TYPE === 9
  && xr.ORDERED_NODE_SNAPSHOT_TYPE === 7;
const cssOk = CSSRule.STYLE_RULE === 1
  && CSSRule.MEDIA_RULE === 4
  && CSSRule.KEYFRAMES_RULE === 7
  && CSSRule.NAMESPACE_RULE === 10
  && NodeFilter.SHOW_ALL === -1;
const vals = [
  Node.ELEMENT_NODE, Event.BUBBLING_PHASE, XMLHttpRequest.DONE,
  XPathResult.FIRST_ORDERED_NODE_TYPE, CSSRule.STYLE_RULE, {seed}
];
[nodeOk, evOk, xhrOk, xpOk, cssOk].join("|") + "::" + vals.join(",");
"#
        );
        let res = vm.eval_ts_with_doc(&js, Some(&mut doc)).expect("law2 constants");
        let s = vm.format_word(res);
        assert!(s.starts_with("true|true|true|true|true::"), "constants check failed: {s}");
        s
    };

    let out1 = run_case(s1);
    let out2 = run_case(s2);
    assert_ne!(out1, out2);
}

#[test]
fn law3_xpath_evaluator_and_document_evaluate_hx_on_counterfactual() {
    let mut rng = 0x5630_3032_3130_0003u64;
    let s1 = (splitmix64(&mut rng) & 0xFFFF) + 43;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) + 90_043;
    assert_ne!(s1, s2);

    let run_case = |seed: u64, with_hx_attrs: bool| -> String {
        let html = if with_hx_attrs {
            format!(
                concat!(
                    "<!doctype html><html><body><div id=\"root\">",
                    "<button id=\"b1_{0}\" hx-on:click=\"hit1({0})\">B1</button>",
                    "<span id=\"plain_{0}\" class=\"plain\">Plain</span>",
                    "<a id=\"a2_{0}\" data-hx-on:htmx:after-request=\"hit2({0})\">A2</a>",
                    "</div></body></html>"
                ),
                seed
            )
        } else {
            format!(
                concat!(
                    "<!doctype html><html><body><div id=\"root\">",
                    "<button id=\"b1_{0}\" class=\"plain\">B1</button>",
                    "<span id=\"plain_{0}\" data-role=\"none\">Plain</span>",
                    "</div></body></html>"
                ),
                seed
            )
        };
        let mut doc = parse_html_sanitized(&html);
        let mut vm = new_vm();
        let js = r#"
const root = document.getElementById("root");
const exprText = './/*[@*[starts-with(name(), "hx-on:") or starts-with(name(), "data-hx-on:")]]';
const ev = new XPathEvaluator();
const compiled = ev.createExpression(exprText);
const iterRes = compiled.evaluate(root);
const iterIds = [];
let cur = iterRes.iterateNext();
while (cur !== null) {
  iterIds.push(cur.id);
  cur = iterRes.iterateNext();
}
const snapRes = document.evaluate(
  exprText,
  root,
  null,
  XPathResult.ORDERED_NODE_SNAPSHOT_TYPE,
  null
);
const snapIds = [];
for (let i = 0; i < snapRes.snapshotLength; i++) {
  snapIds.push(snapRes.snapshotItem(i).id);
}
const cntRes = ev.evaluate("count(.//button | .//a)", root, null, XPathResult.NUMBER_TYPE, null);
const strRes = document.evaluate("string(.//span)", root, null, XPathResult.STRING_TYPE, null);
const boolRes = document.evaluate("boolean(.//a)", root, null, XPathResult.BOOLEAN_TYPE, null);
[
  iterIds.join(","),
  snapIds.join(","),
  String(cntRes.numberValue),
  strRes.stringValue,
  String(boolRes.booleanValue)
].join("|");
"#;
        let res = vm.eval_ts_with_doc(js, Some(&mut doc)).expect("law3 xpath");
        vm.format_word(res)
    };

    let hit1 = run_case(s1, true);
    let hit2 = run_case(s2, true);
    let miss1 = run_case(s1, false);
    let miss2 = run_case(s2, false);
    assert_eq!(hit1, format!("b1_{s1},a2_{s1}|b1_{s1},a2_{s1}|2|Plain|true"));
    assert_eq!(hit2, format!("b1_{s2},a2_{s2}|b1_{s2},a2_{s2}|2|Plain|true"));
    assert_eq!(miss1, "|".to_string() + "|1|Plain|false");
    assert_eq!(miss2, "|".to_string() + "|1|Plain|false");
    assert_ne!(hit1, hit2);
    assert_ne!(hit1, miss1);
    assert_ne!(hit2, miss2);
}

#[test]
fn law4_primordial_8_prototypes_immutable_after_webidl_wire() {
    let mut rng = 0x5630_3032_3130_0004u64;
    let s1 = (splitmix64(&mut rng) & 0xFFFF) + 59;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) + 60_059;
    assert_ne!(s1, s2);

    let run_case = |seed: u64| -> (String, usize) {
        let mut doc = parse_html_sanitized("<!doctype html><html><body></body></html>");
        let mut vm = new_vm();
        let ctors = [
            ("Object", "({})"),
            ("Array", "([])"),
            ("Function", "(function(){})"),
            ("Promise", "(Promise.resolve(1))"),
            ("RegExp", "(/a/)"),
            ("String", "(\"\")"),
            ("Number", "(1)"),
            ("Boolean", "(true)"),
        ];
        let mut blocked = 0usize;
        let mut traces = Vec::new();
        for (ctor, sample) in ctors {
            let attacks = [
                format!("{ctor}.prototype.wire_{seed} = {seed};"),
                format!("{sample}.__proto__.wire_{seed} = {seed};"),
                format!("Object.assign({ctor}.prototype, {{ wire_{seed}: {seed} }});"),
                format!(
                    "Object.defineProperty({ctor}.prototype, \"wire_{seed}\", {{ value: {seed} }});"
                ),
                format!("Reflect.set({ctor}.prototype, \"wire_{seed}\", {seed});"),
            ];
            for atk in attacks {
                let err = vm.eval_ts_with_doc(&atk, Some(&mut doc));
                assert!(
                    matches!(err, Err(JsTrap::PrototypePollutionBlocked)),
                    "expected PrototypePollutionBlocked for `{atk}`, got {err:?}"
                );
                blocked += 1;
            }
            let probe = vm
                .eval_ts_with_doc(
                    &format!("`${{typeof {sample}.wire_{seed}}}:{seed}`"),
                    Some(&mut doc),
                )
                .expect("probe typeof");
            traces.push(vm.format_word(probe));
        }
        (traces.join("|"), blocked)
    };

    let (t1, b1) = run_case(s1);
    let (t2, b2) = run_case(s2);
    assert_eq!(b1, 40);
    assert_eq!(b2, 40);
    assert_eq!(t1, vec![format!("undefined:{s1}"); 8].join("|"));
    assert_eq!(t2, vec![format!("undefined:{s2}"); 8].join("|"));
    assert_ne!(t1, t2);
}

#[test]
fn law5_img_readonly_accessors_and_host_load_state_counterfactual() {
    let mut rng = 0x5630_3032_3130_0005u64;
    let s1 = (splitmix64(&mut rng) & 0xFFFF) + 73;
    let s2 = (splitmix64(&mut rng) & 0xFFFF) + 90_073;
    assert_ne!(s1, s2);

    let run_case = |seed: u64| -> (u32, u32, String) {
        let w1 = 20 + (seed % 120) as u32;
        let h1 = 16 + ((seed >> 7) % 100) as u32;
        let w2 = 160 + (seed % 320) as u32;
        let h2 = 140 + ((seed >> 9) % 240) as u32;
        assert_ne!(w2, 999);
        assert_ne!(h2, 999);

        let html = format!(
            concat!(
                "<!doctype html><html><body>",
                "<img id=\"im1\" src=\"first_{0}.png\">",
                "<img id=\"im2\" src=\"second_{0}.png\">",
                "<img id=\"im_empty\">",
                "</body></html>"
            ),
            seed
        );
        let mut tab = BrowserTab::new(800, 600);
        tab.load_page(
            "https://app.example.test/sub/page.html",
            &html,
            "",
            JsPolicy::default(),
        )
        .expect("load_page");

        let pre_js = format!(
            concat!(
                "const im1 = document.getElementById(\"im1\");",
                "const im2 = document.getElementById(\"im2\");",
                "const emp = document.getElementById(\"im_empty\");",
                "[",
                "  im1.naturalWidth === 0 && im1.naturalHeight === 0 && im1.complete === false,",
                "  im1.currentSrc === \"https://app.example.test/sub/first_{0}.png\",",
                "  im2.naturalWidth === 0 && im2.naturalHeight === 0 && im2.complete === false,",
                "  emp.naturalWidth === 0 && emp.naturalHeight === 0 && emp.complete === false,",
                "  emp.currentSrc === \"\"",
                "].join(\"|\")"
            ),
            seed
        );
        assert_eq!(
            tab.eval_zerojs(&pre_js).expect("pre defaults"),
            JsVal::Str("true|true|true|true|true".to_string())
        );

        let nid1 = tab.document().get_element_by_id("im1").expect("im1");
        let nid2 = tab.document().get_element_by_id("im2").expect("im2");
        tab.set_img_load_state(nid1, w1, h1, true);
        let ev1 = concat!(
            "im1.dispatchEvent(new Event(\"load\"));",
            "`${im1.complete}:${im1.naturalWidth}x${im1.naturalHeight}`"
        );
        assert_eq!(
            tab.eval_zerojs(ev1).expect("im1 load"),
            JsVal::Str(format!("true:{w1}x{h1}"))
        );

        // After ensure_dom_proto_accessors ran on new Event("load"), host updates im2 while
        // user JS writes to read-only naturalWidth/naturalHeight/complete stay blocked.
        tab.set_img_load_state(nid2, w2, h2, true);
        let post_js = concat!(
            "im2.naturalWidth = 999;",
            "im2.naturalHeight = 999;",
            "im2.complete = false;",
            "emp.naturalWidth = 999;",
            "emp.complete = true;",
            "im2.dispatchEvent(new Event(\"load\"));",
            "[",
            "  `${im2.complete}:${im2.naturalWidth}x${im2.naturalHeight}:${im2.currentSrc}`,",
            "  `${emp.complete}:${emp.naturalWidth}x${emp.naturalHeight}:${emp.currentSrc}`",
            "].join(\"|\")"
        );
        let JsVal::Str(trace) = tab.eval_zerojs(post_js).expect("post load") else {
            panic!("expected post load string");
        };
        (w2, h2, trace)
    };

    let (w1, h1, t1) = run_case(s1);
    let (w2, h2, t2) = run_case(s2);
    assert_eq!(
        t1,
        format!("true:{w1}x{h1}:https://app.example.test/sub/second_{s1}.png|false:0x0:")
    );
    assert_eq!(
        t2,
        format!("true:{w2}x{h2}:https://app.example.test/sub/second_{s2}.png|false:0x0:")
    );
    assert_ne!(t1, t2);
}
