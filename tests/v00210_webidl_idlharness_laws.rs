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
    dag_inherits, dag_is_acyclic, dag_parent, lookup_constant, DOM_IFACE_ACCESSORS,
    WEBIDL_ALL_IFACE_ACCESSORS, WEBIDL_CONSTANTS, WEBIDL_DAG, WEBIDL_METHODS,
};
use blindbrowser::{JsPolicy, JsTrap, JsWord, RegVm};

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
    find_accessors_in(WEBIDL_ALL_IFACE_ACCESSORS, iface)
        .iter()
        .any(|&(p, w)| p == prop && w == writable)
}

#[test]
fn law1_webidl_dag_acyclic_and_complete_whatwg_chains() {
    assert!(dag_is_acyclic(), "generated WEBIDL_DAG must be acyclic");
    assert!(
        WEBIDL_DAG.len() >= 190,
        "expected >= 190 WebIDL interfaces, got {}",
        WEBIDL_DAG.len()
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
    assert!(dag_inherits("CSSMediaRule", "CSSConditionRule"));
    assert!(dag_inherits("CSSLayerBlockRule", "CSSGroupingRule"));
    assert!(dag_inherits("CSSGroupingRule", "CSSRule"));
    assert!(dag_inherits("CSSStyleSheet", "StyleSheet"));
    assert!(dag_inherits("StaticRange", "AbstractRange"));
    assert!(dag_inherits("Range", "AbstractRange"));
    assert!(dag_inherits("SubmitEvent", "Event"));
    assert!(dag_inherits("FormDataEvent", "Event"));
    assert!(dag_inherits("PageTransitionEvent", "Event"));
    assert!(dag_inherits("PointerEvent", "MouseEvent"));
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
    assert!(
        WEBIDL_ALL_IFACE_ACCESSORS.len() >= 160,
        "expected >= 160 total interfaces with generated accessors, got {}",
        WEBIDL_ALL_IFACE_ACCESSORS.len()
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
        "CSSMediaRule",
        "CSSLayerBlockRule",
        "DOMTokenList",
        "NamedNodeMap",
        "HTMLCollection",
        "NodeList",
        "ElementInternals",
        "SVGSVGElement",
    ];
    for iface in required_ifaces {
        assert!(
            !find_accessors_in(WEBIDL_ALL_IFACE_ACCESSORS, iface).is_empty(),
            "empty accessors for {iface}"
        );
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

    assert!(WEBIDL_METHODS.iter().any(|&(k, m)| k == "Document" && m.contains(&"createElement")));
    assert!(WEBIDL_METHODS.iter().any(|&(k, m)| k == "Element" && m.contains(&"setAttribute")));
    assert!(WEBIDL_METHODS.iter().any(|&(k, m)| k == "Headers" && m.contains(&"getSetCookie")));
    assert!(WEBIDL_METHODS.iter().any(|&(k, m)| k == "XMLHttpRequest" && m.contains(&"open")));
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
        lookup_reflect_spec("HTMLInputElement", "className"),
        Some(("class", ReflectKind::String))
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
    assert_eq!(lookup_reflect_spec("HTMLImageElement", "src"), Some(("src", ReflectKind::Url)));

    let mut rng = 0x5630_3032_3130_0001_u64;
    let s1 = splitmix64(&mut rng);
    let s2 = splitmix64(&mut rng);
    assert_ne!(s1, s2);

    let run_reflect_cycle = |seed: u64| -> (String, String, bool, i32, u32, String) {
        let mut doc = parse_html5(
            "<!doctype html><html><body>\
             <input id='i0'><label id='l0'></label><textarea id='t0'></textarea><img id='m0'>\
             </body></html>",
        );
        let inp = doc.query_selector("#i0").expect("input");
        let lbl = doc.query_selector("#l0").expect("label");
        let txt = doc.query_selector("#t0").expect("textarea");
        let img = doc.query_selector("#m0").expect("img");

        let cls = format!("cls_{seed:x}");
        let for_id = format!("inp_{seed:x}");
        let long_val = ((seed % 5000) as i32) - 2500;
        let ulong_val = ((seed >> 16) % 4000) as u32 + 1;
        let base = "https://example.org/docs/guide.html";
        let rel_src = format!("/assets/img_{seed:x}.png");

        assert!(reflect_set_doc(
            &mut doc, inp, "HTMLInputElement", "className", ReflectVal::Str(cls.clone())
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

        let got_cls = match reflect_get_doc(&doc, inp, "HTMLInputElement", "className", Some(base))
        {
            Some(ReflectVal::Str(s)) => s,
            other => panic!("unexpected className: {other:?}"),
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

        assert_eq!(got_cls, cls);
        assert_eq!(doc.get_attr(inp, "class"), Some(cls.as_str()));
        assert_eq!(got_for, for_id);
        assert_eq!(doc.get_attr(lbl, "for"), Some(for_id.as_str()));
        assert!(!got_dis);
        assert_eq!(got_max, long_val);
        assert_eq!(got_rows, ulong_val);
        assert_eq!(got_src, format!("https://example.org/assets/img_{seed:x}.png"));

        // GetPut idempotence check
        assert!(reflect_set_doc(
            &mut doc, inp, "HTMLInputElement", "maxLength", ReflectVal::Long(got_max)
        ));
        assert_eq!(
            reflect_get_doc(&doc, inp, "HTMLInputElement", "maxLength", Some(base)),
            Some(ReflectVal::Long(got_max))
        );

        (got_cls, got_for, got_dis, got_max, got_rows, got_src)
    };

    let out1 = run_reflect_cycle(s1);
    let out2 = run_reflect_cycle(s2);
    assert_ne!(out1, out2);

    // Integer fallback & WHATWG parsing semantics + disjoint attr commutation
    assert_eq!(parse_html_long("  -42px", -1), -42);
    assert_eq!(parse_html_long("abc", -1), -1);
    assert_eq!(parse_html_long("99999999999999", -1), -1);
    assert_eq!(parse_html_ulong("  17rem", 2), 17);
    assert_eq!(parse_html_ulong("-5", 20), 20);
    assert_eq!(parse_html_ulong("", 2), 2);

    let mut attrs_ab = Vec::new();
    let mut attrs_ba = Vec::new();
    let id_v = ReflectVal::Str(format!("id_{s1:x}"));
    let cls_v = ReflectVal::Str(format!("c_{s2:x}"));
    assert!(reflect_set_attrs(&mut attrs_ab, "HTMLInputElement", "id", id_v.clone()));
    assert!(reflect_set_attrs(&mut attrs_ab, "HTMLInputElement", "className", cls_v.clone()));
    assert!(reflect_set_attrs(&mut attrs_ba, "HTMLInputElement", "className", cls_v));
    assert!(reflect_set_attrs(&mut attrs_ba, "HTMLInputElement", "id", id_v));
    assert_eq!(
        reflect_get_attrs(&attrs_ab, "HTMLInputElement", "id", None),
        reflect_get_attrs(&attrs_ba, "HTMLInputElement", "id", None)
    );
    assert_eq!(
        reflect_get_attrs(&attrs_ab, "HTMLInputElement", "className", None),
        reflect_get_attrs(&attrs_ba, "HTMLInputElement", "className", None)
    );

    // RegVm word-level bridge roundtrip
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
