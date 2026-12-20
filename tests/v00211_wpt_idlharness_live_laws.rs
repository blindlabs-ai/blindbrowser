//! Live conformance laws executing real upstream WPT `testharness.js`,
//! `WebIDLParser.js`, and `idlharness.js` against verbatim `specs/webidl_upstream/dom.idl`
//! inside `BrowserTab::eval_zerojs`.

use blindbrowser::agent_dom::BrowserTab;
use blindbrowser::{JsPolicy, JsVal};
use std::path::PathBuf;

fn wpt_idl_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("BLINDBROWSER_WPT_IDL_DIR") {
        return PathBuf::from(dir);
    }
    PathBuf::from("/tmp/spec_oracles/wpt_idl")
}

fn load_wpt_scripts() -> (String, String, String, String) {
    let dir = wpt_idl_dir();
    let th = std::fs::read_to_string(dir.join("testharness.js"))
        .expect("read testharness.js from BLINDBROWSER_WPT_IDL_DIR");
    let wp = std::fs::read_to_string(dir.join("WebIDLParser.js"))
        .expect("read WebIDLParser.js from BLINDBROWSER_WPT_IDL_DIR");
    let ih = std::fs::read_to_string(dir.join("idlharness.js"))
        .expect("read idlharness.js from BLINDBROWSER_WPT_IDL_DIR");
    let dom = std::fs::read_to_string("specs/webidl_upstream/dom.idl")
        .expect("read verbatim specs/webidl_upstream/dom.idl");
    (th, wp, ih, dom)
}

#[test]
fn wpt_idlharness_dom_live_execution_law() {
    let (th, wp, ih, dom_idl) = load_wpt_scripts();
    let mut tab = BrowserTab::new(1280, 720);
    tab.set_cooperative_event_loop(true);
    let mut pol = JsPolicy::browser_default();
    pol.max_fuel = 100_000_000;
    pol.max_heap_objects = 131_072;
    pol.max_script_bytes = 2 * 1024 * 1024;
    let html = "<!doctype html><html><body><div id='a' class='x'>hi</div></body></html>";
    tab.load_page("https://wpt.test/dom.html", html, "", pol.clone())
        .expect("load base html");
    tab.vm_mut().policy = pol;

    tab.eval_zerojs(&th).expect("load testharness.js");
    let after_th = tab.eval_zerojs(
        "(() => { let r = false; test(() => { r = true; }, 'pre'); return r; })()",
    );
    assert_eq!(after_th, Ok(JsVal::Bool(true)), "testharness test() must run");
    tab.eval_zerojs(&wp).expect("load WebIDLParser.js");
    tab.eval_zerojs(&ih).expect("load idlharness.js");

    let escaped_idl = serde_json_escape(&dom_idl);
    let runner = format!(
        r#"
        (() => {{
          let passed = 0;
          let failed = 0;
          let total = 0;
          let compInfo = null;
          let preComp = 0;
          add_result_callback((t) => {{
            total += 1;
            if (t.status === 0) {{
              passed += 1;
            }} else {{
              failed += 1;
            }}
          }});
          add_completion_callback((allTests, status) => {{
            preComp += 1;
            compInfo = {{ len: allTests.length, status: status.status, msg: status.message }};
          }});
          const rawIdl = {escaped_idl};
          const parsed = WebIDL2.parse(rawIdl);
          const idlArray = new IdlArray();
          idlArray.add_idls(rawIdl);
          const __liveObjects = Object.assign(Object.create(null), {{
            "document": document,
            "window": window,
            "new EventTarget()": new EventTarget(),
            'new Event("e")': new Event("e"),
            'new CustomEvent("c")': new CustomEvent("c"),
            "new AbortController()": new AbortController(),
            "new AbortController().signal": new AbortController().signal,
            'document.getElementById("a")': document.getElementById("a"),
            'document.createElement("div")': document.createElement("div"),
            'document.createTextNode("t")': document.createTextNode("t"),
            'document.createComment("c")': document.createComment("c"),
            "document.createDocumentFragment()": document.createDocumentFragment(),
            "document.implementation": document.implementation,
            "document.createRange()": document.createRange(),
            "NodeFilter": NodeFilter,
            'document.querySelectorAll("div")': document.querySelectorAll("div"),
            'document.getElementsByTagName("div")': document.getElementsByTagName("div"),
            'document.getElementById("a").classList': document.getElementById("a").classList,
            'document.getElementById("a").attributes': document.getElementById("a").attributes,
            "document.createTreeWalker(document.body)": document.createTreeWalker(document.body),
          }});
          // W^X CSP forbids eval() in RegVm; resolve exact add_objects expressions
          // without altering idlharness.js assertion or prototype checks.
          const idlIfaceProto = Object.getPrototypeOf(idlArray.members["Document"]);
          idlIfaceProto.test_object = function(desc) {{
            var obj, exception = null;
            try {{
              obj = Object.hasOwn(__liveObjects, desc) ? __liveObjects[desc] : eval(desc);
            }} catch (e) {{
              exception = e;
            }}
            var expected_typeof = (this.name == "HTMLAllCollection") ? "undefined" : "object";
            if (this.is_callback()) {{
              assert_equals(exception, null, "Unexpected exception when evaluating object");
              assert_equals(typeof obj, expected_typeof, "wrong typeof object");
            }} else {{
              this.test_primary_interface_of(desc, obj, exception, expected_typeof);
              var current_interface = this;
              while (current_interface) {{
                if (!(current_interface.name in this.array.members)) {{
                  throw new IdlHarnessError(
                    "Interface " + current_interface.name +
                    " not found (inherited by " + this.name + ")"
                  );
                }}
                if (current_interface.prevent_multiple_testing
                    && current_interface.already_tested) {{
                  return;
                }}
                current_interface.test_interface_of(desc, obj, exception, expected_typeof);
                current_interface = this.array.members[current_interface.base];
              }}
            }}
          }};
          idlArray.add_objects({{
            Document: ["document"],
            Window: ["window"],
            EventTarget: ["new EventTarget()"],
            Event: ['new Event("e")'],
            CustomEvent: ['new CustomEvent("c")'],
            AbortController: ["new AbortController()"],
            AbortSignal: ["new AbortController().signal"],
            Element: ['document.getElementById("a")', 'document.createElement("div")'],
            Text: ['document.createTextNode("t")'],
            Comment: ['document.createComment("c")'],
            DocumentFragment: ["document.createDocumentFragment()"],
            DOMImplementation: ["document.implementation"],
            Range: ["document.createRange()"],
            NodeFilter: ["NodeFilter"],
            NodeList: ['document.querySelectorAll("div")'],
            HTMLCollection: ['document.getElementsByTagName("div")'],
            DOMTokenList: ['document.getElementById("a").classList'],
            NamedNodeMap: ['document.getElementById("a").attributes'],
            TreeWalker: ['document.createTreeWalker(document.body)']
          }});
          let smokeRan = false;
          test(() => {{ smokeRan = true; }}, "smoke");
          idlArray.test();
          globalThis.__wptSummary = () => {{
            if (typeof done === "function") done();
            return JSON.stringify({{
              parsed: parsed.length,
              smokeRan,
              memberCount: Object.keys(idlArray.members).length,
              passed,
              failed,
              total
            }});
          }};
          return true;
        }})()
        "#
    );
    tab.eval_zerojs(&runner).expect("run idlharness.js");
    let out = tab
        .eval_zerojs("globalThis.__wptSummary()")
        .expect("read post-microtask idlharness summary");
    let JsVal::Str(json) = out else {
        panic!("expected string summary, got {out:?}");
    };
    let parsed = extract_json_u64(&json, "parsed").unwrap_or(0);
    let passed = extract_json_u64(&json, "passed").unwrap_or(0);
    let total = extract_json_u64(&json, "total").unwrap_or(0);
    eprintln!("WPT_IDLHARNESS_PASS={passed}/{total} RAW={json}");
    assert_eq!(parsed, 75, "expected 75 parsed defs: {json}");
    assert!(json.contains("\"smokeRan\":true"), "smoke test must run: {json}");
    assert!(passed >= 650 && total >= 1500, "expected climbed WPT passes: {json}");
}

fn splitmix64_next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

#[test]
fn wpt_idlharness_splitmix64_counterfactual_law() {
    let (th, wp, ih, dom_idl) = load_wpt_scripts();
    let escaped_idl = serde_json_escape(&dom_idl);
    let mut rng = 0x51A7_2026_0211_0004u64;
    let pairs = [
        ("Comment", "document.createComment(\"c\")", "document.createTextNode(\"t\")"),
        ("Text", "document.createTextNode(\"t\")", "document.createComment(\"c\")"),
        ("DocumentFragment", "document.createDocumentFragment()", "document.createComment(\"c\")"),
    ];
    for i in 0..pairs.len() {
        let pick = (splitmix64_next(&mut rng) as usize + i) % pairs.len();
        let (iface, good_expr, bad_expr) = pairs[pick];
        let mut s1 = (0u64, 0u64);
        let mut s2 = (0u64, 0u64);
        for (expr, out_slot) in [(good_expr, &mut s1), (bad_expr, &mut s2)] {
            let mut tab = BrowserTab::new(640, 480);
            tab.set_cooperative_event_loop(true);
            let mut pol = JsPolicy::browser_default();
            pol.max_fuel = 50_000_000;
            pol.max_heap_objects = 131_072;
            pol.max_script_bytes = 2 * 1024 * 1024;
            let html = "<!doctype html><html><body><div>hi</div></body></html>";
            tab.load_page("https://wpt.test/cf.html", html, "", pol.clone())
                .expect("load html");
            tab.vm_mut().policy = pol;
            tab.eval_zerojs(&th).expect("load testharness");
            tab.eval_zerojs(&wp).expect("load webidl2");
            tab.eval_zerojs(&ih).expect("load idlharness");
            let js = format!(
                r#"(() => {{
                    let p = 0, f = 0;
                    add_result_callback((t) => {{ if (t.status === 0) p += 1; else f += 1; }});
                    const arr = new IdlArray();
                    arr.add_idls({escaped_idl});
                    const target = {expr};
                    arr.members[{iface:?}].test_primary_interface_of(
                        "probe", target, null, "object"
                    );
                    if (typeof done === "function") done();
                    return JSON.stringify({{ p, f }});
                }})()"#
            );
            let res = tab.eval_zerojs(&js).expect("run cf");
            let JsVal::Str(json) = res else {
                panic!("expected json, got {res:?}");
            };
            *out_slot = (
                extract_json_u64(&json, "p").unwrap_or(0),
                extract_json_u64(&json, "f").unwrap_or(0),
            );
        }
        assert!(
            s1.0 > s2.0 && s2.1 > 0,
            "SplitMix64 counterfactual {iface}: S1={s1:?} S2={s2:?}"
        );
    }
}

#[test]
fn element_prototype_live_instance_parity_law() {
    let mut tab = BrowserTab::new(640, 480);
    tab.set_cooperative_event_loop(true);
    let pol = JsPolicy::browser_default();
    let html = "<!doctype html><html><body><div id='wrap'><span class='hit'>x</span></div></body></html>";
    tab.load_page("https://wpt.test/el.html", html, "", pol.clone())
        .expect("load html");
    tab.vm_mut().policy = pol;

    let js = r#"
    (() => {
      const el = document.createElement("div");
      el.id = "probe";
      el.className = "alpha beta";
      const protoNames = Object.getOwnPropertyNames(Element.prototype);
      const missing = [];
      for (let i = 0; i < protoNames.length; i++) {
        const k = protoNames[i];
        if (k === "constructor") continue;
        if (el[k] === undefined) {
          missing.push(k);
        }
      }
      const coreMethods = [
        "matches", "webkitMatchesSelector", "closest",
        "querySelector", "querySelectorAll",
        "getElementsByTagName", "getElementsByClassName",
        "getAttribute", "setAttribute", "hasAttribute", "removeAttribute",
        "toggleAttribute", "getAttributeNames", "hasAttributes",
        "setAttributeNS", "getAttributeNS", "hasAttributeNS", "removeAttributeNS",
        "append", "prepend", "replaceChildren",
        "before", "after", "replaceWith", "remove",
        "insertAdjacentHTML", "insertAdjacentElement", "insertAdjacentText",
        "getBoundingClientRect", "getClientRects", "attachShadow",
        "animate", "getAnimations"
      ];
      for (let i = 0; i < coreMethods.length; i++) {
        const m = coreMethods[i];
        if (typeof el[m] !== "function") {
          missing.push("fn:" + m);
        }
      }
      const matchOk = el.matches("div#probe.alpha") === true
        && el.webkitMatchesSelector("div.beta") === true
        && el.matches("span.nope") === false;
      class CustomEl extends Element {}
      const det = new CustomEl();
      det.id = "det";
      det.className = "item";
      const detMatchOk = det.matches("div#det.item") === true
        && det.webkitMatchesSelector(".item") === true
        && det.matches("p.other") === false;
      return JSON.stringify({ protoCount: protoNames.length, missing, matchOk, detMatchOk });
    })()
    "#;
    let res = tab.eval_zerojs(js).expect("element parity audit");
    let JsVal::Str(json) = res else {
        panic!("expected json string, got {res:?}");
    };
    assert!(json.contains("\"missing\":[]"), "Element.prototype missing on instance: {json}");
    assert!(json.contains("\"matchOk\":true"), "live matches/webkitMatchesSelector: {json}");
    assert!(json.contains("\"detMatchOk\":true"), "detached matches/webkitMatchesSelector: {json}");
}

fn extract_json_u64(json: &str, key: &str) -> Option<u64> {
    let needle = format!("\"{key}\":");
    let rest = json.split(&needle).nth(1)?;
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().ok()
}

fn serde_json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 16);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}
