//! WPT-style `idlharness` & SplitMix64 counterfactual laws for the 0D -> 1D WebIDL compiler.

#![forbid(unsafe_code)]

use blindbrowser::html5_tree::parse_html5;
use blindbrowser::webapi::webidl_coerce::{
    f64_to_webidl_long, f64_to_webidl_ulong, sanitize_usv_utf16, to_dom_string, to_usv_string,
    to_webidl_boolean, to_webidl_long, to_webidl_ulong,
};
use blindbrowser::webapi::webidl_reflect::{
    lookup_reflect_spec, parse_html_long, parse_html_ulong, reflect_get_attrs, reflect_get_doc,
    reflect_get_word, reflect_set_attrs, reflect_set_doc, reflect_set_word, ReflectKind,
    ReflectVal,
};
use blindbrowser::webapi::webidl_table::{
    dag_inherits, dag_is_acyclic, dag_parent, iface_accessors_count, iface_has_any_accessor,
    iface_has_member, lookup_constant, lookup_constant_u32, webidl_call_arity_and_coerce,
    webidl_call_reflect_get, webidl_call_reflect_set, webidl_call_validate_args,
    webidl_check_brand, webidl_ctor_sig, webidl_op_sig, WebIdlArgKind, WebIdlCoercedVal,
    DOM_IFACE_ACCESSORS, WEBIDL_ALL_IFACE_ACCESSORS, WEBIDL_CONSTANTS, WEBIDL_DAG,
    WEBIDL_METHODS, WEBIDL_OP_SIGS, WEBIDL_REFLECT_ROWS,
};
use blindbrowser::{JsPolicy, JsTrap, JsWord, RegVm};
use std::fs;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn find_accessors_in(
    table: &'static [(&'static str, &'static [(&'static str, bool)])],
    iface: &str,
) -> &'static [(&'static str, bool)] {
    table
        .iter()
        .find(|&&(k, _)| k == iface)
        .map(|&(_, v)| v)
        .unwrap_or_else(|| panic!("missing accessor entry for {iface}"))
}

fn has_accessor(iface: &str, prop: &str, writable: bool) -> bool {
    iface_has_member(iface, prop, Some(writable))
}

#[test]
fn law1_webidl_dag_acyclic_and_complete_whatwg_chains() {
    assert!(dag_is_acyclic(), "generated WEBIDL_DAG must be acyclic");
    assert!(
        WEBIDL_DAG.len() >= 300,
        "expected >= 300 upstream WebIDL interfaces, got {}",
        WEBIDL_DAG.len()
    );
    assert!(
        WEBIDL_REFLECT_ROWS.len() >= 290,
        "expected >= 290 upstream [Reflect] entries, got {}",
        WEBIDL_REFLECT_ROWS.len()
    );

    let html_elements = [
        "HTMLInputElement",
        "HTMLAnchorElement",
        "HTMLImageElement",
        "HTMLFormElement",
        "HTMLScriptElement",
        "HTMLLinkElement",
        "HTMLButtonElement",
        "HTMLSelectElement",
        "HTMLTextAreaElement",
        "HTMLDataElement",
        "HTMLDataListElement",
        "HTMLFieldSetElement",
        "HTMLLegendElement",
        "HTMLOptGroupElement",
        "HTMLOutputElement",
        "HTMLQuoteElement",
        "HTMLTableCaptionElement",
        "HTMLTableColElement",
        "HTMLTableSectionElement",
        "HTMLTimeElement",
        "HTMLDListElement",
        "HTMLHRElement",
        "HTMLBRElement",
        "HTMLModElement",
        "HTMLMenuElement",
        "HTMLPictureElement",
        "HTMLBaseElement",
        "HTMLTitleElement",
        "HTMLObjectElement",
        "HTMLEmbedElement",
    ];
    for iface in html_elements {
        assert_eq!(dag_parent(iface), Some("HTMLElement"), "{iface} parent");
        assert!(dag_inherits(iface, "Element"), "{iface} -> Element");
        assert!(dag_inherits(iface, "Node"), "{iface} -> Node");
        assert!(dag_inherits(iface, "EventTarget"), "{iface} -> EventTarget");
    }

    assert!(dag_inherits("HTMLVideoElement", "HTMLMediaElement"));
    assert!(dag_inherits("HTMLAudioElement", "HTMLMediaElement"));
    assert!(dag_inherits("HTMLMediaElement", "HTMLElement"));
    assert!(dag_inherits("SVGSVGElement", "SVGGraphicsElement"));
    assert!(dag_inherits("SVGSVGElement", "SVGElement"));
    assert!(dag_inherits("SVGPathElement", "SVGGeometryElement"));
    assert!(dag_inherits("SVGRectElement", "SVGGeometryElement"));
    assert!(dag_inherits("SVGCircleElement", "SVGGeometryElement"));
    assert!(dag_inherits("SVGLineElement", "SVGGeometryElement"));
    assert!(dag_inherits("SVGTextElement", "SVGTextPositioningElement"));
    assert!(dag_inherits("SVGTextElement", "Element"));
    assert!(dag_inherits("SVGGElement", "SVGGraphicsElement"));
    assert!(dag_inherits("CSSStyleRule", "CSSGroupingRule"));
    assert!(dag_inherits("CSSPageRule", "CSSGroupingRule"));
    assert!(dag_inherits("CSSGroupingRule", "CSSRule"));
    assert!(dag_inherits("CSSStyleSheet", "StyleSheet"));
    assert!(dag_inherits("StaticRange", "AbstractRange"));
    assert!(dag_inherits("Range", "AbstractRange"));
    assert!(dag_inherits("SubmitEvent", "Event"));
    assert!(dag_inherits("FormDataEvent", "Event"));
    assert!(dag_inherits("PageTransitionEvent", "Event"));
    assert!(dag_inherits("PointerEvent", "MouseEvent"));
    assert!(dag_inherits("WheelEvent", "MouseEvent"));
    assert!(dag_inherits("DragEvent", "MouseEvent"));
    assert!(dag_inherits("MouseEvent", "UIEvent"));
    assert!(dag_inherits("UIEvent", "Event"));
    assert!(dag_inherits("XMLHttpRequest", "XMLHttpRequestEventTarget"));
    assert!(dag_inherits("XMLHttpRequestEventTarget", "EventTarget"));
    assert!(dag_inherits("Window", "EventTarget"));
    assert!(dag_inherits("AbortSignal", "EventTarget"));
    assert!(dag_inherits("Performance", "EventTarget"));
    assert!(dag_inherits("File", "Blob"));

    assert!(!dag_inherits("Event", "Node"));
    assert!(!dag_inherits("Window", "Node"));
    assert!(!dag_inherits("URL", "EventTarget"));
    for trap in ["ActiveXObject", "Polymer", "ManagedMediaSource", "WebAssembly", "Worker"] {
        assert!(
            !WEBIDL_DAG.iter().any(|&(k, _)| k == trap),
            "feature-probe trap {trap} must not be in WEBIDL_DAG"
        );
    }
}

#[test]
fn law2_dom_iface_accessors_and_methods_coverage() {
    assert!(
        DOM_IFACE_ACCESSORS.len() >= 40,
        "expected >= 40 DOM-compatible interfaces with generated accessors, got {}",
        DOM_IFACE_ACCESSORS.len()
    );
    let all_iface_cnt = iface_accessors_count();
    assert!(!WEBIDL_ALL_IFACE_ACCESSORS.is_empty());
    assert!(
        all_iface_cnt >= 160,
        "expected >= 160 total interfaces with generated accessors, got {all_iface_cnt}"
    );

    let dom_compat_ifaces = [
        "Node",
        "Element",
        "HTMLElement",
        "HTMLInputElement",
        "HTMLAnchorElement",
        "HTMLImageElement",
        "Document",
        "ShadowRoot",
        "CharacterData",
        "URL",
        "SVGSVGElement",
    ];
    for iface in dom_compat_ifaces {
        assert!(!find_accessors_in(DOM_IFACE_ACCESSORS, iface).is_empty());
    }

    let required_ifaces = [
        "Node",
        "Element",
        "HTMLElement",
        "HTMLInputElement",
        "HTMLAnchorElement",
        "HTMLImageElement",
        "HTMLFormElement",
        "HTMLScriptElement",
        "HTMLLinkElement",
        "HTMLButtonElement",
        "HTMLSelectElement",
        "HTMLTextAreaElement",
        "HTMLMediaElement",
        "HTMLVideoElement",
        "HTMLLabelElement",
        "HTMLTableCellElement",
        "Window",
        "Navigator",
        "Location",
        "History",
        "Screen",
        "Storage",
        "Event",
        "CustomEvent",
        "UIEvent",
        "MouseEvent",
        "PointerEvent",
        "KeyboardEvent",
        "Document",
        "ShadowRoot",
        "URL",
        "URLSearchParams",
        "Request",
        "Response",
        "AbortController",
        "AbortSignal",
        "XMLHttpRequest",
        "Performance",
        "CSSStyleSheet",
        "CSSStyleRule",
        "CSSGroupingRule",
        "CSSRule",
        "DOMTokenList",
        "NamedNodeMap",
        "HTMLCollection",
        "NodeList",
        "ElementInternals",
        "SVGSVGElement",
    ];
    for iface in required_ifaces {
        assert!(iface_has_any_accessor(iface), "empty accessors for {iface}");
    }

    assert!(has_accessor("HTMLInputElement", "disabled", true));
    assert!(has_accessor("HTMLInputElement", "value", true));
    assert!(has_accessor("HTMLInputElement", "validity", false));
    assert!(has_accessor("HTMLAnchorElement", "href", true));
    assert!(has_accessor("HTMLAnchorElement", "origin", false));
    assert!(has_accessor("HTMLImageElement", "src", true));
    assert!(has_accessor("HTMLImageElement", "naturalWidth", false));
    assert!(has_accessor("HTMLFormElement", "action", true));
    assert!(has_accessor("HTMLScriptElement", "defer", true));
    assert!(has_accessor("HTMLLinkElement", "rel", true));
    assert!(has_accessor("HTMLButtonElement", "type", true));
    assert!(has_accessor("HTMLSelectElement", "selectedIndex", true));
    assert!(has_accessor("HTMLTextAreaElement", "rows", true));
    assert!(has_accessor("Window", "document", false));
    assert!(has_accessor("Window", "name", true));
    assert!(has_accessor("Navigator", "userAgent", false));
    assert!(has_accessor("Location", "href", true));
    assert!(has_accessor("Location", "origin", false));
    assert!(has_accessor("Event", "type", false));
    assert!(has_accessor("Event", "cancelBubble", true));

    assert!(!WEBIDL_METHODS.is_empty());
    assert!(iface_has_member("Document", "createElement", None));
    assert!(iface_has_member("Element", "setAttribute", None));
    assert!(iface_has_member("Headers", "getSetCookie", None));
    assert!(iface_has_member("XMLHttpRequest", "open", None));
}

#[test]
fn law3_webidl_constants_exact_whatwg_values() {
    assert!(!WEBIDL_CONSTANTS.is_empty());
    let expected = [
        ("Node", "ELEMENT_NODE", 1_i64),
        ("Node", "ATTRIBUTE_NODE", 2),
        ("Node", "TEXT_NODE", 3),
        ("Node", "COMMENT_NODE", 8),
        ("Node", "DOCUMENT_NODE", 9),
        ("Node", "DOCUMENT_FRAGMENT_NODE", 11),
        ("Node", "DOCUMENT_POSITION_DISCONNECTED", 1),
        ("Node", "DOCUMENT_POSITION_PRECEDING", 2),
        ("Node", "DOCUMENT_POSITION_FOLLOWING", 4),
        ("Node", "DOCUMENT_POSITION_CONTAINS", 8),
        ("Node", "DOCUMENT_POSITION_CONTAINED_BY", 16),
        ("Node", "DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC", 32),
        ("Event", "NONE", 0),
        ("Event", "CAPTURING_PHASE", 1),
        ("Event", "AT_TARGET", 2),
        ("Event", "BUBBLING_PHASE", 3),
        ("XMLHttpRequest", "UNSENT", 0),
        ("XMLHttpRequest", "OPENED", 1),
        ("XMLHttpRequest", "HEADERS_RECEIVED", 2),
        ("XMLHttpRequest", "LOADING", 3),
        ("XMLHttpRequest", "DONE", 4),
        ("NodeFilter", "FILTER_ACCEPT", 1),
        ("NodeFilter", "FILTER_REJECT", 2),
        ("NodeFilter", "FILTER_SKIP", 3),
        ("NodeFilter", "SHOW_ALL", 0xFFFF_FFFF),
        ("NodeFilter", "SHOW_ELEMENT", 1),
        ("Range", "START_TO_START", 0),
        ("Range", "END_TO_START", 3),
        ("CSSRule", "STYLE_RULE", 1),
        ("CSSRule", "MEDIA_RULE", 4),
        ("HTMLMediaElement", "HAVE_ENOUGH_DATA", 4),
    ];
    for (iface, cname, val) in expected {
        assert_eq!(lookup_constant(iface, cname), Some(val), "{iface}.{cname}");
    }
    assert_eq!(lookup_constant("HTMLInputElement", "ELEMENT_NODE"), Some(1));
    assert_eq!(lookup_constant("Event", "ELEMENT_NODE"), None);
}

#[test]
fn law4_webidl_reflect_lens_laws_and_disjoint_commutation_counterfactual() {
    assert_eq!(
        lookup_reflect_spec("HTMLLabelElement", "htmlFor"),
        Some(("for", ReflectKind::String))
    );
    assert_eq!(
        lookup_reflect_spec("HTMLInputElement", "placeholder"),
        Some(("placeholder", ReflectKind::String))
    );
    assert_eq!(
        lookup_reflect_spec("HTMLMetaElement", "httpEquiv"),
        Some(("http-equiv", ReflectKind::String))
    );
    assert_eq!(
        lookup_reflect_spec("HTMLInputElement", "disabled"),
        Some(("disabled", ReflectKind::Boolean))
    );
    assert_eq!(
        lookup_reflect_spec("HTMLInputElement", "maxLength"),
        Some(("maxlength", ReflectKind::Long(-1)))
    );
    assert_eq!(
        lookup_reflect_spec("HTMLTextAreaElement", "rows"),
        Some(("rows", ReflectKind::ULong(2)))
    );
    assert_eq!(
        lookup_reflect_spec("HTMLImageElement", "src"),
        Some(("src", ReflectKind::Url))
    );
    assert_eq!(
        lookup_reflect_spec("HTMLInputElement", "formAction"),
        Some(("formaction", ReflectKind::Url))
    );
    assert_eq!(lookup_reflect_spec("Element", "id"), Some(("id", ReflectKind::String)));
    assert_eq!(
        lookup_reflect_spec("HTMLDivElement", "className"),
        Some(("class", ReflectKind::String))
    );
    assert_eq!(
        lookup_reflect_spec("SVGSVGElement", "className"),
        Some(("class", ReflectKind::String))
    );
    assert_eq!(lookup_reflect_spec("HTMLSpanElement", "slot"), Some(("slot", ReflectKind::String)));
    assert_eq!(
        lookup_reflect_spec("HTMLElement", "hidden"),
        Some(("hidden", ReflectKind::Boolean))
    );
    assert_eq!(
        lookup_reflect_spec("HTMLDivElement", "hidden"),
        Some(("hidden", ReflectKind::Boolean))
    );
    assert_eq!(lookup_reflect_spec("SVGSVGElement", "hidden"), None);

    let mut rng = 0x5630_3032_3130_0001_u64;
    let s1 = splitmix64(&mut rng);
    let s2 = splitmix64(&mut rng);
    assert_ne!(s1, s2);

    let run_reflect_cycle = |seed: u64| -> (String, String, bool, i32, u32, String) {
        let mut doc = parse_html5(
            "<!doctype html><html><body>\
             <form><input id='i0'><label id='l0'></label>\
             <textarea id='t0'></textarea><img id='m0'></form>\
             </body></html>",
        );
        let inp = doc.query_selector("#i0").expect("input");
        let lbl = doc.query_selector("#l0").expect("label");
        let txt = doc.query_selector("#t0").expect("textarea");
        let img = doc.query_selector("#m0").expect("img");

        let ph = format!("ph_{seed:x}");
        let for_id = format!("inp_{seed:x}");
        let long_val = ((seed % 5000) as i32) - 2500;
        let ulong_val = ((seed >> 16) % 4000) as u32 + 1;
        let base = "https://example.org/docs/guide.html";
        let rel_src = format!("/assets/img_{seed:x}.png");

        assert!(reflect_set_doc(
            &mut doc, inp, "HTMLInputElement", "placeholder", ReflectVal::Str(ph.clone())
        ));
        assert!(reflect_set_doc(
            &mut doc, lbl, "HTMLLabelElement", "htmlFor", ReflectVal::Str(for_id.clone())
        ));
        assert!(reflect_set_doc(
            &mut doc, inp, "HTMLInputElement", "disabled", ReflectVal::Bool(true)
        ));
        assert!(doc.has_attr(inp, "disabled"));
        assert!(reflect_set_doc(
            &mut doc, inp, "HTMLInputElement", "disabled", ReflectVal::Bool(false)
        ));
        assert!(!doc.has_attr(inp, "disabled"), "false must remove boolean attr");

        assert!(reflect_set_doc(
            &mut doc, inp, "HTMLInputElement", "maxLength", ReflectVal::Long(long_val)
        ));
        assert!(reflect_set_doc(
            &mut doc, txt, "HTMLTextAreaElement", "rows", ReflectVal::ULong(ulong_val)
        ));
        assert!(reflect_set_doc(
            &mut doc, img, "HTMLImageElement", "src", ReflectVal::Str(rel_src)
        ));

        let got_ph = match reflect_get_doc(&doc, inp, "HTMLInputElement", "placeholder", Some(base))
        {
            Some(ReflectVal::Str(s)) => s,
            other => panic!("unexpected placeholder: {other:?}"),
        };
        let got_for = match reflect_get_doc(&doc, lbl, "HTMLLabelElement", "htmlFor", Some(base)) {
            Some(ReflectVal::Str(s)) => s,
            other => panic!("unexpected htmlFor: {other:?}"),
        };
        let got_dis = match reflect_get_doc(&doc, inp, "HTMLInputElement", "disabled", Some(base)) {
            Some(ReflectVal::Bool(b)) => b,
            other => panic!("unexpected disabled: {other:?}"),
        };
        let got_max = match reflect_get_doc(&doc, inp, "HTMLInputElement", "maxLength", Some(base))
        {
            Some(ReflectVal::Long(n)) => n,
            other => panic!("unexpected maxLength: {other:?}"),
        };
        let got_rows = match reflect_get_doc(&doc, txt, "HTMLTextAreaElement", "rows", Some(base)) {
            Some(ReflectVal::ULong(n)) => n,
            other => panic!("unexpected rows: {other:?}"),
        };
        let got_src = match reflect_get_doc(&doc, img, "HTMLImageElement", "src", Some(base)) {
            Some(ReflectVal::Str(s)) => s,
            other => panic!("unexpected src: {other:?}"),
        };

        assert_eq!(got_ph, ph);
        assert_eq!(doc.get_attr(inp, "placeholder"), Some(ph.as_str()));
        assert_eq!(got_for, for_id);
        assert_eq!(doc.get_attr(lbl, "for"), Some(for_id.as_str()));
        assert!(!got_dis);
        assert_eq!(got_max, long_val);
        assert_eq!(got_rows, ulong_val);
        assert_eq!(got_src, format!("https://example.org/assets/img_{seed:x}.png"));

        assert!(reflect_set_doc(
            &mut doc, inp, "HTMLInputElement", "maxLength", ReflectVal::Long(got_max)
        ));
        assert_eq!(
            reflect_get_doc(&doc, inp, "HTMLInputElement", "maxLength", Some(base)),
            Some(ReflectVal::Long(got_max))
        );

        (got_ph, got_for, got_dis, got_max, got_rows, got_src)
    };

    let out1 = run_reflect_cycle(s1);
    let out2 = run_reflect_cycle(s2);
    assert_ne!(out1, out2);

    assert_eq!(parse_html_long("  -42px", -1), -42);
    assert_eq!(parse_html_long("abc", -1), -1);
    assert_eq!(parse_html_long("99999999999999", -1), -1);
    assert_eq!(parse_html_ulong("  17rem", 2), 17);
    assert_eq!(parse_html_ulong("-5", 20), 20);
    assert_eq!(parse_html_ulong("", 2), 2);

    let mut attrs_ab = Vec::new();
    let mut attrs_ba = Vec::new();
    let ph_v = ReflectVal::Str(format!("ph_{s1:x}"));
    let name_v = ReflectVal::Str(format!("nm_{s2:x}"));
    assert!(reflect_set_attrs(&mut attrs_ab, "HTMLInputElement", "placeholder", ph_v.clone()));
    assert!(reflect_set_attrs(&mut attrs_ab, "HTMLInputElement", "name", name_v.clone()));
    assert!(reflect_set_attrs(&mut attrs_ba, "HTMLInputElement", "name", name_v));
    assert!(reflect_set_attrs(&mut attrs_ba, "HTMLInputElement", "placeholder", ph_v));
    assert_eq!(
        reflect_get_attrs(&attrs_ab, "HTMLInputElement", "placeholder", None),
        reflect_get_attrs(&attrs_ba, "HTMLInputElement", "placeholder", None)
    );
    assert_eq!(
        reflect_get_attrs(&attrs_ab, "HTMLInputElement", "name", None),
        reflect_get_attrs(&attrs_ba, "HTMLInputElement", "name", None)
    );

    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    let mut doc = parse_html5("<!doctype html><html><body><input id='x'></body></html>");
    let eid = doc.query_selector("#x").expect("x") as u32;
    let w_val = vm.eval_ts(&format!("'v_{s1:x}'")).expect("w_val");
    assert!(
        reflect_set_word(&mut vm, eid, "HTMLInputElement", "placeholder", w_val, Some(&mut doc))
            .expect("set word")
    );
    let got_w =
        reflect_get_word(&mut vm, eid, "HTMLInputElement", "placeholder", Some(&doc))
            .expect("get word");
    assert_eq!(vm.format_word(got_w), format!("v_{s1:x}"));
}

#[test]
fn law5_webidl_coerce_counterfactual() {
    let mut rng = 0x5630_3032_3130_0002_u64;
    let a = (splitmix64(&mut rng) & 0xFFFF) as i32 + 17;
    let b = (splitmix64(&mut rng) & 0xFFFF) as i32 + 70_017;
    assert_ne!(a, b);

    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();

    let s1 = vm.eval_ts(&format!("'dom_{a}'")).expect("s1");
    let s2 = vm.eval_ts(&format!("'dom_{b}'")).expect("s2");
    assert_eq!(to_dom_string(&mut vm, s1, None).expect("dom str"), format!("dom_{a}"));
    assert_eq!(to_usv_string(&mut vm, s2, None).expect("usv str"), format!("dom_{b}"));
    assert_ne!(
        to_dom_string(&mut vm, s1, None).expect("s1"),
        to_dom_string(&mut vm, s2, None).expect("s2")
    );

    // Lone high/low surrogates become U+FFFD while valid pairs survive intact
    let units = [0x0041_u16, 0xD800, 0x0042, 0xDC00, 0xD83D, 0xDE00];
    assert_eq!(sanitize_usv_utf16(&units), "A\u{FFFD}B\u{FFFD}\u{1F600}");

    assert!(to_webidl_boolean(&vm, JsWord::TRUE));
    assert!(!to_webidl_boolean(&vm, JsWord::FALSE));
    assert!(!to_webidl_boolean(&vm, JsWord::NULL));
    assert!(!to_webidl_boolean(&vm, JsWord::UNDEFINED));
    assert!(to_webidl_boolean(&vm, s1));

    let neg = vm.eval_ts("'-1'").expect("neg");
    let num_a = JsWord::from_num(f64::from(a));
    let num_b = JsWord::from_num(f64::from(b));
    assert_eq!(to_webidl_long(&vm, num_a).expect("long a"), a);
    assert_eq!(to_webidl_long(&vm, num_b).expect("long b"), b);
    assert_ne!(a, b);
    assert_eq!(to_webidl_ulong(&vm, neg).expect("ulong -1"), u32::MAX);
    assert_eq!(f64_to_webidl_long(4_294_967_295.0), -1);
    assert_eq!(f64_to_webidl_ulong(-1.0), u32::MAX);
    assert_eq!(f64_to_webidl_long(f64::NAN), 0);
    assert_eq!(f64_to_webidl_ulong(f64::INFINITY), 0);

    let sym = vm.eval_ts("Symbol('x')").expect("sym");
    assert!(matches!(to_dom_string(&mut vm, sym, None), Err(JsTrap::TypeError(_))));
    assert!(matches!(to_webidl_long(&vm, sym), Err(JsTrap::TypeError(_))));
}

fn sha256_bytes(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];
    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());
    for blk in msg.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            let j = i * 4;
            w[i] = u32::from_be_bytes([blk[j], blk[j + 1], blk[j + 2], blk[j + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }
    let mut out = String::with_capacity(64);
    for word in h {
        use std::fmt::Write;
        let _ = write!(out, "{word:08x}");
    }
    out
}

#[test]
fn law6_generated_call_wrappers_arity_brand_and_upstream_lock_sha256() {
    assert!(!WEBIDL_OP_SIGS.is_empty());
    let ce_sig = webidl_op_sig("Document", "createElement").expect("createElement sig");
    assert_eq!(ce_sig.min_arity, 1);
    assert_eq!(ce_sig.arg_kinds()[0], WebIdlArgKind::DomString);
    let ev_ctor = webidl_ctor_sig("Event").expect("Event ctor sig");
    assert_eq!(ev_ctor.min_arity, 1);
    assert_eq!(lookup_constant_u32("NodeFilter", "SHOW_ALL"), Some(4_294_967_295));

    assert!(webidl_check_brand("CustomEvent", "Event").is_ok());
    assert!(webidl_check_brand("HTMLInputElement", "Element").is_ok());
    assert!(matches!(webidl_check_brand("Event", "Node"), Err(JsTrap::TypeError(_))));

    let mut rng = 0x5630_3032_3131_0006_u64;
    let s1 = splitmix64(&mut rng) & 0xFFFF;
    let s2 = splitmix64(&mut rng) & 0xFFFF;
    assert_ne!(s1, s2);

    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();

    // Under-arity calls trap with TypeError.
    assert!(matches!(
        webidl_call_validate_args("Element", "setAttribute", &[], &mut vm),
        Err(JsTrap::TypeError(_))
    ));
    let k1 = vm.eval_ts(&format!("'data-k-{s1}'")).expect("k1");
    assert!(matches!(
        webidl_call_validate_args("Element", "setAttribute", &[k1], &mut vm),
        Err(JsTrap::TypeError(_))
    ));

    // Coercion counterfactual S1 != S2 through generated wrapper.
    let k2 = vm.eval_ts(&format!("'data-k-{s2}'")).expect("k2");
    let v1 = vm.eval_ts(&format!("'val_{s1}'")).expect("v1");
    let v2 = vm.eval_ts(&format!("'val_{s2}'")).expect("v2");
    let c1 = webidl_call_validate_args("HTMLInputElement", "setAttribute", &[k1, v1], &mut vm)
        .expect("coerce 1");
    let c2 = webidl_call_validate_args("HTMLInputElement", "setAttribute", &[k2, v2], &mut vm)
        .expect("coerce 2");
    assert_ne!(c1, c2);
    assert_eq!(c1[0], WebIdlCoercedVal::Str(format!("data-k-{s1}")));
    assert_eq!(c2[0], WebIdlCoercedVal::Str(format!("data-k-{s2}")));
    assert_eq!(c1[1], WebIdlCoercedVal::Word(v1));
    assert_eq!(c2[1], WebIdlCoercedVal::Word(v2));
    let rep1 = webidl_call_validate_args("DOMTokenList", "replace", &[k1, v1], &mut vm)
        .expect("replace 1");
    assert_eq!(rep1[0], WebIdlCoercedVal::Str(format!("data-k-{s1}")));
    assert_eq!(rep1[1], WebIdlCoercedVal::Str(format!("val_{s1}")));

    // Numeric coercion counterfactual & under-arity TypeError via webidl_call_arity_and_coerce.
    let n1 = JsWord::from_num(f64::from((s1 % 200) as i32 + 5));
    let n2 = JsWord::from_num(f64::from((s2 % 200) as i32 + 250));
    assert!(matches!(
        webidl_call_arity_and_coerce("Text", "substringData", &[n1], &mut vm, None),
        Err(JsTrap::TypeError(_))
    ));
    let sub1 = webidl_call_arity_and_coerce("Text", "substringData", &[n1, n2], &mut vm, None)
        .expect("substringData 1");
    let sub2 = webidl_call_arity_and_coerce("Text", "substringData", &[n2, n1], &mut vm, None)
        .expect("substringData 2");
    assert_ne!(sub1, sub2);
    assert_eq!(sub1[0], WebIdlCoercedVal::ULong(((s1 % 200) as u32) + 5));
    assert_eq!(sub1[1], WebIdlCoercedVal::ULong(((s2 % 200) as u32) + 250));

    // Generated reflect get/set wrapper roundtrip on live Document.
    let mut doc = parse_html5("<!doctype html><html><body><input id='w'></body></html>");
    let eid = doc.query_selector("#w").expect("w") as u32;
    assert!(webidl_call_reflect_set(
        &mut vm,
        eid,
        "HTMLInputElement",
        "placeholder",
        v1,
        Some(&mut doc)
    )
    .expect("reflect set"));
    let got1 = webidl_call_reflect_get(&mut vm, eid, "HTMLInputElement", "placeholder", Some(&doc))
        .expect("reflect get")
        .expect("word");
    assert_eq!(vm.format_word(got1), format!("val_{s1}"));

    // Verify all locked upstream .idl files match specs/upstream_lock.json SHA-256 digests.
    let lock = fs::read_to_string("specs/upstream_lock.json").expect("read upstream_lock.json");
    let mut verified_idl = 0usize;
    let mut cur_path: Option<String> = None;
    for line in lock.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("\"local_path\": \"specs/webidl_upstream/") {
            cur_path = rest.strip_suffix("\",").map(|s| format!("specs/webidl_upstream/{s}"));
        } else if let Some(rest) = t.strip_prefix("\"sha256\": \"") {
            if let Some(path) = cur_path.take() {
                let expected = rest.trim_end_matches(|c| c == '"' || c == ',');
                let bytes = fs::read(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
                assert_eq!(sha256_bytes(&bytes), expected, "sha256 mismatch for {path}");
                verified_idl += 1;
            }
        }
    }
    assert!(verified_idl >= 20, "expected >= 20 locked .idl files, verified {verified_idl}");
}
