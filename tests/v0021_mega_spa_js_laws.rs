//! Comprehensive counterfactual laws for BlindBrowser v0.0.2.1 Lane 2:
//! stack-safe `BROWSER_MAX_CALL_DEPTH = 1024` + `RegVm::reg_pool`, safe
//! `Object.setPrototypeOf(ElemId, UserCtor.prototype)` vs prototype pollution
//! blocks, `HTMLAnchorElement` URL decomposition, `Audio`, `adoptedStyleSheets`
//! + `CSSStyleSheet` live resync, `fetch(Request, init)` + `AbortSignal`,
//! `String`/`Array` search & `SameValueZero` `NaN`, WebIDL hierarchy +
//! `__shady_native_*` dispatch, `CharacterData.data`, `captured_reg_floor`,
//! WHATWG DOM 2.9 3-phase events + `composedPath`, `compile_opt_steps` spread,
//! `DOMTokenList`/`NamedNodeMap` iteration, `Object.hasOwnProperty.call`,
//! `importNode` upgrade, and CSP3 `EvalError` vs W^X `DynamicCodeForbidden`.

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::MediaEnv;
use blindbrowser::css_layout::ColorRgba;
use blindbrowser::css_measure::compute_box_styles;
use blindbrowser::{
    parse_html_sanitized, BrowserTab, JsPolicy, JsTrap, JsVal, NetCapability, RegVm,
};

fn new_browser_vm() -> RegVm {
    let mut vm = RegVm::new(JsPolicy::browser_default());
    vm.install_web_apis();
    vm
}

#[test]
fn law_reg_pool_1024_call_depth_stack_safe_on_default_thread() {
    let bare = RegVm::new(JsPolicy::browser_default());
    assert_eq!(bare.heap_len(), 0);
    assert_eq!(JsPolicy::browser_default().max_call_depth, 1024);

    // Infinite recursion under browser_default() (depth 1024) must trap cleanly
    // on a default 2 MiB Rust test thread without overflowing the OS stack.
    let mut vm_inf = new_browser_vm();
    let inf_res = vm_inf.eval_ts("function f() { return f(); } f();");
    assert_eq!(inf_res, Err(JsTrap::CallDepthExceeded));

    // Counterfactual: depth 400 succeeds under browser_default() (1024)
    // while trapping with CallDepthExceeded under JsPolicy::default() (256).
    let deep_js = "function g(n) { return n <= 0 ? 1 : 1 + g(n - 1); } g(400);";
    let mut vm_prod = new_browser_vm();
    let prod_res = vm_prod.eval_ts(deep_js).map(|w| vm_prod.word_to_jsval(w));
    assert_eq!(prod_res, Ok(JsVal::Num(401.0)));

    let mut vm_small = RegVm::new(JsPolicy::default());
    vm_small.install_web_apis();
    let small_res = vm_small.eval_ts(deep_js);
    assert_eq!(small_res, Err(JsTrap::CallDepthExceeded));
    assert_ne!(prod_res.is_ok(), small_res.is_ok());

    // Exact boundary check: depth 1024 trips CallDepthExceeded cleanly.
    let mut vm_edge = new_browser_vm();
    let edge_res = vm_edge.eval_ts("function h(n) { return n <= 0 ? 0 : h(n - 1); } h(1024);");
    assert_eq!(edge_res, Err(JsTrap::CallDepthExceeded));
}

#[test]
fn law_element_set_prototype_of_user_ctor_vs_pollution_blocks() {
    let mut vm = new_browser_vm();
    let mut doc = parse_html_sanitized(
        "<!doctype html><html><body><span id=\"sp\">x</span></body></html>",
    );

    let ok_res = vm
        .eval_ts_with_doc(
            r#"
            function CustomElem() {}
            CustomElem.prototype.customLabel = function() {
                return "upgraded:" + this.tagName;
            };
            const el = document.createElement("div");
            const ret = Object.setPrototypeOf(el, CustomElem.prototype);
            [
                ret === el,
                el instanceof CustomElem,
                Object.getPrototypeOf(el) === CustomElem.prototype,
                el.customLabel(),
            ].join("|")
            "#,
            Some(&mut doc),
        )
        .expect("Object.setPrototypeOf(el, UserCtor.prototype) must succeed");
    let ok_str = vm.format_word(ok_res);
    assert_eq!(ok_str, "true|true|true|upgraded:DIV");
    assert_ne!(ok_str, "false|false|false|");

    // Counterfactual: non-UserCtor prototypes & constructor/__proto__ overwrites trap.
    for blocked in [
        "const el = document.createElement('div'); Object.setPrototypeOf(el, {});",
        "const el = document.createElement('div'); Object.setPrototypeOf(el, Object.prototype);",
        "const el = document.createElement('div'); Object.setPrototypeOf(el, Window);",
        concat!(
            "const el = document.createElement('div'); ",
            "Object.setPrototypeOf(el, HTMLElement.prototype);"
        ),
        "const sp = document.getElementById('sp'); sp.constructor = 1;",
        "const sp = document.getElementById('sp'); sp.__proto__ = {};",
    ] {
        let trap = vm.eval_ts_with_doc(blocked, Some(&mut doc));
        assert_eq!(
            trap,
            Err(JsTrap::PrototypePollutionBlocked),
            "expected PrototypePollutionBlocked for `{blocked}`, got {trap:?}"
        );
    }
}

#[test]
fn law_anchor_url_decomposition_and_audio_element() {
    let mut tab = BrowserTab::new(1024, 768);
    tab.load_page(
        "https://app.example.test/base/index.html",
        r#"<!doctype html><html><body>
            <a id="abs" href="https://user:pass@media.example.test:8443/watch/v1?list=PL1&t=42#frag"
               >abs</a>
            <a id="rel" href="/rel/path?x=1#h">rel</a>
            <a id="empty">empty</a>
        </body></html>"#,
        "",
        JsPolicy::browser_default(),
    )
    .expect("load anchor + audio page");

    let anchor_res = tab
        .eval_zerojs(
            r#"
            const abs = document.getElementById("abs");
            const rel = document.getElementById("rel");
            const empty = document.getElementById("empty");
            const absParts = [
                abs.protocol,
                abs.host,
                abs.hostname,
                abs.port,
                abs.origin,
                abs.pathname,
                abs.search,
                abs.hash,
            ].join("|");
            const relParts = [
                rel.protocol,
                rel.host,
                rel.hostname,
                rel.port,
                rel.origin,
                rel.pathname,
                rel.search,
                rel.hash,
            ].join("|");
            const emptyParts = [
                empty.protocol,
                empty.host,
                empty.pathname,
                empty.search,
                empty.hash,
            ].join("|");
            absParts + " :: " + relParts + " :: " + emptyParts
            "#,
        )
        .expect("anchor URL decomposition");
    assert_eq!(
        anchor_res,
        JsVal::Str(
            concat!(
                "https:|media.example.test:8443|media.example.test|8443|",
                "https://media.example.test:8443|/watch/v1|?list=PL1&t=42|#frag",
                " :: https:|app.example.test|app.example.test||",
                "https://app.example.test|/rel/path|?x=1|#h :: ||||"
            )
            .to_string()
        )
    );
    assert_ne!(
        tab.eval_zerojs("document.getElementById('abs').pathname").expect("abs pathname"),
        tab.eval_zerojs("document.getElementById('empty').pathname").expect("empty pathname"),
    );

    let audio_res = tab
        .eval_zerojs(
            r#"
            const a = new Audio("/media/clip.mp3");
            const b = new Audio();
            const pausedBefore = a.paused;
            const playProm = a.play();
            const pausedDuring = a.paused;
            a.pause();
            const pausedAfter = a.paused;
            a.load();
            [
                a instanceof HTMLAudioElement,
                a instanceof HTMLMediaElement,
                a instanceof HTMLElement,
                a.src,
                a.currentSrc,
                b.src,
                pausedBefore,
                pausedDuring,
                pausedAfter,
                playProm instanceof Promise,
                a.canPlayType("audio/mp4") !== "",
                a.canPlayType("text/plain") === "",
            ].join("|")
            "#,
        )
        .expect("Audio construction and playback state");
    assert_eq!(
        audio_res,
        JsVal::Str(
            concat!(
                "true|true|true|https://app.example.test/media/clip.mp3|",
                "https://app.example.test/media/clip.mp3||true|false|true|true|true|true"
            )
            .to_string()
        )
    );
    assert_ne!(
        tab.eval_zerojs(
            "const x = new Audio('/a.mp3'); const p0 = x.paused; x.play(); p0 === x.paused"
        )
        .expect("paused counterfactual"),
        JsVal::Bool(true)
    );
}

#[test]
fn law_adopted_stylesheets_document_shadow_and_css_methods_resync() {
    let mut tab = BrowserTab::new(1024, 768);
    tab.set_cooperative_event_loop(true);
    tab.load_page(
        "https://css.example.test/",
        r#"<!doctype html><html><body>
            <div id="light" class="item">Light</div>
            <div id="host"></div>
        </body></html>"#,
        ".item { color: #112233; }",
        JsPolicy::browser_default(),
    )
    .expect("load css page");

    let env = MediaEnv::new(1024, 768);
    let light_id = tab.document().get_element_by_id("light").expect("light");
    let base_css = ".item { color: #112233; }";
    let color_init = compute_box_styles(tab.document(), base_css, &env)[light_id].color;
    assert_eq!(color_init, ColorRgba { r: 0x11, g: 0x22, b: 0x33, a: 255 });

    let gen0 = tab.document().adopted_style_gen;
    let out1 = tab
        .eval_zerojs(
            r#"
            window.__sheet = new CSSStyleSheet();
            window.__sheet.replaceSync(".item { color: #ff1122; }");
            document.adoptedStyleSheets = [window.__sheet];
            document.adoptedStyleSheets.length
            "#,
        )
        .expect("document.adoptedStyleSheets replaceSync");
    assert_eq!(out1, JsVal::Num(1.0));
    let gen1 = tab.document().adopted_style_gen;
    assert_ne!(gen1, gen0);
    let color_after_doc =
        compute_box_styles(tab.document(), base_css, &env)[light_id].color;
    assert_eq!(color_after_doc, ColorRgba { r: 0xff, g: 0x11, b: 0x22, a: 255 });
    assert_ne!(color_after_doc, color_init);

    // insertRule & deleteRule bump adopted_style_gen and update cascade
    let ins_idx = tab
        .eval_zerojs("window.__sheet.insertRule('.item { color: #2244ff; }', 0)")
        .expect("insertRule");
    assert_eq!(ins_idx, JsVal::Num(0.0));
    let gen2 = tab.document().adopted_style_gen;
    assert_ne!(gen2, gen1);

    tab.eval_zerojs("window.__sheet.deleteRule(0);").expect("deleteRule");
    let gen3 = tab.document().adopted_style_gen;
    assert_ne!(gen3, gen2);

    // async replace() resolves and bumps adopted_style_gen
    tab.eval_zerojs(
        concat!(
            "window.__repDone = false;",
            "window.__sheet.replace('.item { color: #00aa55; }')",
            ".then(() => { window.__repDone = true; });",
        ),
    )
    .expect("sheet.replace");
    let _ = tab.tick_event_loop(1, 1024.0, 768.0, 8_000);
    assert_eq!(tab.eval_zerojs("window.__repDone").expect("repDone"), JsVal::Bool(true));
    let gen4 = tab.document().adopted_style_gen;
    assert_ne!(gen4, gen3);
    let color_after_replace =
        compute_box_styles(tab.document(), base_css, &env)[light_id].color;
    assert_eq!(color_after_replace, ColorRgba { r: 0x00, g: 0xaa, b: 0x55, a: 255 });
    assert_ne!(color_after_replace, color_after_doc);

    // shadowRoot.adoptedStyleSheets cascades inside shadow without leaking to light DOM
    let shadow_len = tab
        .eval_zerojs(
            r#"
            const host = document.getElementById("host");
            const sr = host.attachShadow({ mode: "open" });
            const inner = document.createElement("span");
            inner.id = "s-inner";
            inner.className = "item";
            sr.appendChild(inner);
            const ss = new CSSStyleSheet();
            ss.replaceSync(".item { color: #9900cc; }");
            sr.adoptedStyleSheets = [ss];
            sr.adoptedStyleSheets.length
            "#,
        )
        .expect("shadowRoot.adoptedStyleSheets");
    assert_eq!(shadow_len, JsVal::Num(1.0));
    let gen5 = tab.document().adopted_style_gen;
    assert_ne!(gen5, gen4);

    let host_id = tab.document().get_element_by_id("host").expect("host");
    let sr_id = tab.document().shadow_root_of(host_id).expect("sr_id");
    let inner_id = tab.document().node(sr_id).expect("sr node").children[0];
    let styles_final = compute_box_styles(tab.document(), "", &env);
    assert_eq!(styles_final[inner_id].color, ColorRgba { r: 0x99, g: 0x00, b: 0xcc, a: 255 });
    assert_eq!(styles_final[light_id].color, ColorRgba { r: 0x00, g: 0xaa, b: 0x55, a: 255 });
    assert_ne!(styles_final[inner_id].color, styles_final[light_id].color);
}

#[test]
fn law_fetch_request_init_merge_guards_and_abort_signal() {
    let mut tab = BrowserTab::new(1024, 768);
    tab.set_async_fetch_enabled(true);
    tab.set_cooperative_event_loop(true);
    tab.load_page(
        "https://api.example.test/",
        "<!doctype html><html><body></body></html>",
        "",
        JsPolicy::browser_default(),
    )
    .expect("load fetch test page");

    // 1. Request defaults + init override merging
    tab.eval_zerojs(
        r#"
        const req1 = new Request("https://api.example.test/v1/items", {
            method: "POST",
            headers: { "X-Req": "r1", "X-Override": "old" },
            body: "req-body"
        });
        fetch(req1);
        fetch(req1, {
            method: "PUT",
            headers: { "X-Override": "new", "X-Init": "i2" },
            body: "init-body"
        });
        "#,
    )
    .expect("fetch(Request) and fetch(Request, init)");

    let pending = tab.take_pending_fetches();
    assert_eq!(pending.len(), 2);
    assert_eq!(pending[0].url, "https://api.example.test/v1/items");
    assert_eq!(pending[0].method, "POST");
    assert_eq!(pending[0].body, b"req-body");
    assert!(pending[0]
        .headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("x-req") && v == "r1"));
    assert!(pending[0]
        .headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("x-override") && v == "old"));

    assert_eq!(pending[1].url, "https://api.example.test/v1/items");
    assert_eq!(pending[1].method, "PUT");
    assert_eq!(pending[1].body, b"init-body");
    assert_ne!(pending[0].method, pending[1].method);
    assert_ne!(pending[0].body, pending[1].body);
    assert!(pending[1]
        .headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("x-override") && v == "new"));
    assert!(pending[1]
        .headers
        .iter()
        .any(|(k, v)| k.eq_ignore_ascii_case("x-init") && v == "i2"));

    // 2. AbortSignal honored on both Request and init (zero pending fetches queued!)
    tab.eval_zerojs(
        r#"
        window.__abortReq = "";
        window.__abortInit = "";
        const c1 = new AbortController();
        c1.abort("req_aborted");
        fetch(new Request("https://api.example.test/a", { signal: c1.signal }))
            .catch((e) => { window.__abortReq = String(e); });

        const c2 = new AbortController();
        c2.abort("init_aborted");
        fetch(new Request("https://api.example.test/b"), { signal: c2.signal })
            .catch((e) => { window.__abortInit = String(e); });
        "#,
    )
    .expect("aborted fetch(Request)");
    assert!(tab.take_pending_fetches().is_empty());
    let _ = tab.tick_event_loop(1, 1024.0, 768.0, 8_000);
    assert_eq!(
        tab.eval_zerojs("window.__abortReq").expect("abortReq"),
        JsVal::Str("req_aborted".to_string())
    );
    assert_eq!(
        tab.eval_zerojs("window.__abortInit").expect("abortInit"),
        JsVal::Str("init_aborted".to_string())
    );

    // 3. Path smuggling, tok_ secret prefix, and allowed_hosts egress guard on Request.url
    assert!(matches!(
        tab.eval_zerojs("fetch(new Request('https://api.example.test/..%2fsecret'))"),
        Err(JsTrap::EgressBlocked(_))
    ));
    assert!(matches!(
        tab.eval_zerojs("fetch(new Request('https://api.example.test/?auth=tok_live_123'))"),
        Err(JsTrap::EgressBlocked(_))
    ));

    let mut strict_policy = JsPolicy::browser_default();
    strict_policy.net = NetCapability {
        allowed_hosts: vec!["allowed.example.test".to_string()],
    };
    let mut vm_net = RegVm::new(strict_policy);
    vm_net.install_web_apis();
    vm_net.set_page_url("https://allowed.example.test/");
    assert!(matches!(
        vm_net.eval_ts("fetch(new Request('https://evil.example.test/exfil'))"),
        Err(JsTrap::EgressBlocked(_))
    ));
}

#[test]
fn law_string_and_array_search_from_index_and_same_value_zero() {
    let mut vm = new_browser_vm();
    let res = vm
        .eval_ts(
            r#"
            const s = "banana";
            const sIdx0 = s.indexOf("na");
            const sIdx3 = s.indexOf("na", 3);
            const sIdxNeg = s.indexOf("ba", -5);
            const sLastAll = s.lastIndexOf("na");
            const sLast2 = s.lastIndexOf("na", 2);
            const sLastEmpty = s.lastIndexOf("", 3);
            const sInc0 = s.includes("ban", 0);
            const sInc1 = s.includes("ban", 1);
            const sSw0 = s.startsWith("nan", 2);
            const sSw1 = s.startsWith("nan", 3);
            const sEw4 = s.endsWith("ban", 3);
            const sEw2 = s.endsWith("ban", 2);

            const arr = [10, NaN, 20, 10];
            const aIdxNan = arr.indexOf(NaN);
            const aIncNan = arr.includes(NaN);
            const aIdx10 = arr.indexOf(10, 1);
            const aIncNegHit = arr.includes(20, -2);
            const aIncNegMiss = arr.includes(20, -1);

            [
                sIdx0, sIdx3, sIdxNeg,
                sLastAll, sLast2, sLastEmpty,
                sInc0, sInc1,
                sSw0, sSw1,
                sEw4, sEw2,
                aIdxNan, aIncNan, aIdx10, aIncNegHit, aIncNegMiss
            ].join("|")
            "#,
        )
        .expect("String & Array search semantics");
    let got = vm.format_word(res);
    assert_eq!(got, "2|4|0|4|2|3|true|false|true|false|true|false|-1|true|3|true|false");
    assert_ne!(
        vm.eval_ts("[NaN].includes(NaN)").map(|w| vm.word_to_jsval(w)),
        vm.eval_ts("[NaN].indexOf(NaN) >= 0").map(|w| vm.word_to_jsval(w)),
    );
}

#[test]
fn law_dom_hierarchy_shady_dispatch_events_iterators_and_csp3_catch() {
    let mut tab = BrowserTab::new(1024, 768);
    tab.load_page(
        "https://spa.example.test/",
        r#"<!doctype html><html><body>
            <div id="outer">
                <div id="mid">
                    <span id="leaf" class="alpha beta" data-x="1" data-y="2"></span>
                </div>
            </div>
            <div id="shost"></div>
        </body></html>"#,
        "",
        JsPolicy::browser_default(),
    )
    .expect("load mega-spa law page");

    let mega_res = tab
        .eval_zerojs(
            r#"
            // 1. DocumentFragment / ShadowRoot / Text / Comment + CharacterData.data
            const frag = document.createDocumentFragment();
            const shost = document.getElementById("shost");
            const sr = shost.attachShadow({ mode: "open" });
            const txt = document.createTextNode("hello");
            const cmt = document.createComment("note");
            const leaf = document.getElementById("leaf");
            const protoOk = (frag instanceof DocumentFragment)
                && (frag instanceof Node)
                && (frag instanceof EventTarget)
                && Object.getPrototypeOf(frag) === DocumentFragment.prototype
                && (sr instanceof ShadowRoot)
                && (sr instanceof DocumentFragment)
                && Object.getPrototypeOf(sr) === ShadowRoot.prototype
                && (txt instanceof Text)
                && (txt instanceof CharacterData)
                && Object.getPrototypeOf(txt) === Text.prototype
                && (cmt instanceof Comment)
                && (cmt instanceof CharacterData)
                && Object.getPrototypeOf(cmt) === Comment.prototype
                && txt.data === "hello"
                && cmt.data === "note"
                && leaf.data === undefined
                && leaf.nodeValue === null;

            // 2. WebIDL prototype override dispatch + __shady_native_*
            Element.prototype.__shady_native_setAttribute = Element.prototype.setAttribute;
            Element.prototype.setAttribute = function(k, v) {
                return this.__shady_native_setAttribute("data-shady-" + k, v);
            };
            leaf.setAttribute("role", "tab");
            const shadyOk = leaf.getAttribute("data-shady-role") === "tab"
                && leaf.getAttribute("role") === null;
            Element.prototype.setAttribute = Element.prototype.__shady_native_setAttribute;

            // 3. captured_reg_floor: `try { let b = this; closure(b) } catch(b)`
            const holder = {
                tag: "outer-this",
                run() {
                    let seen = "";
                    try {
                        let b = this;
                        const fn = (arg) => arg.tag + ":" + b.tag;
                        seen = fn(b);
                        throw new Error("boom");
                    } catch (b) {
                        seen += "|" + b.message;
                    }
                    return seen;
                }
            };
            const catchFloorOk = holder.run() === "outer-this:outer-this|boom";

            // 4. DOM 2.9 3-phase capture/target/bubble, composedPath, once, stopPropagation
            const outer = document.getElementById("outer");
            const mid = document.getElementById("mid");
            const trace = [];
            let pathLen = 0;
            outer.addEventListener("ping", (e) => {
                trace.push("o-cap:" + e.eventPhase);
                pathLen = e.composedPath().length;
            }, true);
            mid.addEventListener("ping", (e) => trace.push("m-cap:" + e.eventPhase), true);
            leaf.addEventListener("ping", (e) => trace.push("l-tgt:" + e.eventPhase));
            mid.addEventListener("ping", (e) => trace.push("m-bub:" + e.eventPhase));
            outer.addEventListener("ping", (e) => trace.push("o-bub:" + e.eventPhase));
            leaf.dispatchEvent(new Event("ping", { bubbles: true, composed: true }));

            const onceHits = [];
            leaf.addEventListener("onceev", () => onceHits.push("1"), { once: true });
            const objListener = {
                tag: "obj",
                handleEvent(e) { onceHits.push(this.tag + ":" + e.type); }
            };
            leaf.addEventListener("onceev", objListener);
            leaf.dispatchEvent(new Event("onceev"));
            leaf.dispatchEvent(new Event("onceev"));

            const stopLog = [];
            leaf.addEventListener("stoptest", (e) => { stopLog.push("l1"); e.stopPropagation(); });
            leaf.addEventListener("stoptest", () => stopLog.push("l2"));
            mid.addEventListener("stoptest", () => stopLog.push("mid-should-not-run"));
            leaf.dispatchEvent(new Event("stoptest", { bubbles: true }));

            const immLog = [];
            leaf.addEventListener("immtest", (e) => {
                immLog.push("i1");
                e.stopImmediatePropagation();
            });
            leaf.addEventListener("immtest", () => immLog.push("i2-should-not-run"));
            leaf.dispatchEvent(new Event("immtest", { bubbles: true }));

            // Shadow composed=false vs composed=true crossing
            const sChild = document.createElement("b");
            sr.appendChild(sChild);
            const crossLog = [];
            shost.addEventListener("shadowev", (e) => crossLog.push("host:" + e.composed));
            sChild.dispatchEvent(new Event("shadowev", { bubbles: true, composed: false }));
            sChild.dispatchEvent(new Event("shadowev", { bubbles: true, composed: true }));

            const eventOk = trace.join(",") === "o-cap:1,m-cap:1,l-tgt:2,m-bub:3,o-bub:3"
                && pathLen >= 6
                && onceHits.join(",") === "1,obj:onceev,obj:onceev"
                && stopLog.join(",") === "l1,l2"
                && immLog.join(",") === "i1"
                && crossLog.join(",") === "host:true";

            // 5. compile_opt_steps optional method spread
            const optTarget = { sum(...xs) { return xs.reduce((a, b) => a + b, 0); } };
            const optNone = null;
            const spreadArgs = [10, 20, 12];
            const optOk = optTarget?.sum?.(...spreadArgs) === 42
                && optTarget?.missing?.(...spreadArgs) === undefined
                && optNone?.sum?.(...spreadArgs) === undefined;

            // 6. DOMTokenList iteration + NamedNodeMap + Attr + hasOwnProperty + importNode
            const clsSpread = [...leaf.classList].join(",");
            const clsEntries = [...leaf.classList.entries()]
                .map((p) => p[0] + ":" + p[1])
                .join(",");
            const attrsArr = [...leaf.attributes];
            const attrItem = leaf.attributes.getNamedItem("data-x");
            const donor = document.createElement("div");
            donor.setAttribute("data-z", "9");
            const newAttr = donor.attributes.getNamedItem("data-z");
            leaf.attributes.setNamedItem(newAttr);
            const removedAttr = leaf.attributes.removeNamedItem("data-y");

            const ownObj = { a: 1 };
            const inhObj = Object.create(ownObj);
            inhObj.b = 2;
            const hasOwnOk = Object.hasOwnProperty.call(inhObj, "b") === true
                && Object.hasOwnProperty.call(inhObj, "a") === false
                && Object.hasOwnProperty.call(Object.create(null), "toString") === false;

            const tpl = document.createElement("div");
            tpl.id = "src-node";
            tpl.textContent = "cloned";
            const imported = document.importNode(tpl, true);
            const importOk = imported !== tpl
                && imported.id === "src-node"
                && imported.textContent === "cloned";

            // 7. CSP3 catchable EvalError inside try/catch
            let cspEvalCaught = false;
            try {
                eval("1 + 1");
            } catch (err) {
                cspEvalCaught = err instanceof EvalError;
            }

            [
                protoOk,
                shadyOk,
                catchFloorOk,
                eventOk,
                optOk,
                clsSpread === "alpha,beta",
                clsEntries === "0:alpha,1:beta",
                attrsArr.length >= 3,
                attrItem !== null && attrItem.value === "1",
                leaf.getAttribute("data-z") === "9",
                removedAttr !== null && removedAttr.value === "2",
                hasOwnOk,
                importOk,
                cspEvalCaught,
            ].join("|")
            "#,
        )
        .expect("mega-spa DOM/ECMA/CSP3 script");

    assert_eq!(
        mega_res,
        JsVal::Str(vec!["true"; 14].join("|"))
    );

    // Counterfactual W^X traps: try/finally (no catch) and uncaught eval/Function trap!
    for wx_uncaught in [
        "eval('1 + 1');",
        "try { eval('1 + 1'); } finally { window.__fin = 1; }",
        "Function('return 1')();",
    ] {
        let trap = tab.eval_zerojs(wx_uncaught);
        assert_eq!(
            trap,
            Err(JsTrap::DynamicCodeForbidden),
            "expected DynamicCodeForbidden for `{wx_uncaught}`, got {trap:?}"
        );
    }
}
