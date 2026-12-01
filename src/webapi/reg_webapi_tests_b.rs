use super::webidl_table;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::{JsPolicy, JsVal, NetCapability};

    #[test]
    fn wave6b_number_constants_and_weak_collections() {
        let mut doc = crate::html_dom::parse_html_sanitized("<html><body></body></html>");
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        let src = r#"
const k1 = { id: 1 };
const k2 = [2, 3];
const sym = Symbol("weak");
const wm = new WeakMap([[k1, 42]]);
wm.set(k2, "ok").set(sym, 99);
const wmHas1 = wm.has(k1) && wm.get(k1) === 42;
const wmHas2 = wm.get(k2) === "ok" && wm.get(sym) === 99;
const wmPrim = wm.get(123) === undefined && wm.has("x") === false && wm.delete(null) === false;
const wmDel = wm.delete(k1) === true && wm.has(k1) === false;

const wr = new WeakRef(k1);
const wrSym = new WeakRef(sym);
const wrOk = wr.deref() === k1 && wrSym.deref() === sym;

const ws = new WeakSet([k1]);
ws.add(sym);
const wsOk = ws.has(k1) && ws.has(sym) && !ws.has(123) && !ws.delete("x") && ws.delete(k1) && !ws.has(k1);

const isSafe = Number.isSafeInteger;
[
    Number.MIN_SAFE_INTEGER.toString() === "-9007199254740991",
    Number.MAX_SAFE_INTEGER.toString() === "9007199254740991",
    Number.MAX_VALUE > 0 && Number.MIN_VALUE > 0 && Number.EPSILON > 0,
    Number.isNaN(Number.NaN) && Number.POSITIVE_INFINITY === Infinity && Number.NEGATIVE_INFINITY === -Infinity,
    Number.isSafeInteger(9007199254740991) && !Number.isSafeInteger(9007199254740992),
    isSafe(-9007199254740991) && !isSafe(-9007199254740992) && !isSafe(1.5) && !isSafe("1"),
    typeof Math.toString() === "string" && typeof JSON.toString() === "string",
    typeof WeakMap === "function" && typeof WeakRef === "function" && typeof WeakSet === "function",
    wm instanceof WeakMap && wr instanceof WeakRef && ws instanceof WeakSet,
    wmHas1 && wmHas2 && wmPrim && wmDel,
    wrOk && wsOk,
].join(",")
"#;
        let out = vm.eval_ts_with_doc(src, Some(&mut doc)).expect("wave6b number & weak collections");
        let expected = vec!["true"; 11].join(",");
        assert_eq!(vm.word_to_jsval(out), JsVal::Str(expected));

        for bad in [
            r#"(new WeakMap()).set(123, 1);"#,
            r#"(new WeakMap()).set("str", 1);"#,
            r#"(new WeakMap()).set(Symbol.for("reg"), 1);"#,
            r#"new WeakMap([[123, 1]]);"#,
            r#"new WeakRef(42);"#,
            r#"new WeakRef(Symbol.for("reg"));"#,
            r#"(new WeakSet()).add(null);"#,
            r#"(new WeakSet()).add(Symbol.for("reg"));"#,
        ] {
            let res = vm.eval_ts_with_doc(bad, Some(&mut doc));
            assert!(matches!(res, Err(JsTrap::TypeError(_))), "must throw TypeError: {bad}");
        }
    }

    #[test]
    fn webidl_hierarchy_custom_elements_and_pareto_intrinsics() {
        let mut doc = crate::html_dom::parse_html_sanitized(
            r#"<html><body><div id="box"><input name="q">hello<span>end</span></div></body></html>"#,
        );
        let mut vm = RegVm::new(JsPolicy::default());
        vm.page_url = "https://news.example.com/world/index.html".to_string();
        vm.install_web_apis();
        assert_eq!(vm.heap_len(), 0, "install_web_apis must keep startup heap empty");

        let src = r#"
class AstroIsland extends HTMLElement {
  constructor() { super(); }
}
customElements.define("astro-island", AstroIsland);
const ceHit = customElements.get("astro-island") === AstroIsland;
const island = new AstroIsland();
island.setAttribute("uid", "a1");
const t1 = island.toggleAttribute("open");
const t2 = island.hasAttribute("open");
const t3 = island.toggleAttribute("open");
let evSeen = "";
island.addEventListener("ping", function(e) { evSeen = e.type; });
island.dispatchEvent(new CustomEvent("ping"));
const ceOk = ceHit
  && (island instanceof AstroIsland)
  && (island instanceof HTMLElement)
  && (island instanceof Element)
  && (island instanceof Node)
  && (island instanceof EventTarget)
  && Object.getPrototypeOf(AstroIsland) === HTMLElement
  && island.getAttribute("uid") === "a1"
  && t1 === true && t2 === true && t3 === false
  && evSeen === "ping";

const box = document.getElementById("box");
const firstN = box.firstChild;
const txtN = firstN.nextSibling;
const endN = txtN.nextSibling;
const boxTog1 = box.toggleAttribute("data-open");
const boxTog2 = box.hasAttribute("data-open");
const boxTog3 = box.toggleAttribute("data-open", false);
const domOk = Object.getPrototypeOf(box) === HTMLElement.prototype
  && (document instanceof HTMLDocument)
  && (document instanceof Document)
  && (document instanceof Node)
  && (window instanceof Window)
  && (window instanceof EventTarget)
  && firstN.ownerDocument === document
  && firstN.isConnected === true
  && txtN.data === "hello" && txtN.nodeValue === "hello"
  && box.nodeValue === null && box.data === undefined
  && endN.previousSibling === txtN
  && box.lastChild === endN
  && boxTog1 && boxTog2 && !boxTog3
  && document.getElementsByName("q").length === 1
  && document.compatMode === "CSS1Compat"
  && document.characterSet === "UTF-8";

const u = new URL(".", location);
const urlOk = u.href === "https://news.example.com/world/" && location.toString() === "https://news.example.com/world/index.html";

const bytes = new Uint8Array(16);
crypto.getRandomValues(bytes);
const i32 = new Int32Array(4);
crypto.getRandomValues(i32);
let nz = false;
for (let i = 0; i < 16; i++) { if (bytes[i] !== 0) nz = true; }
const uuid = crypto.randomUUID();
const cryptoOk = nz && i32.length === 4 && uuid.length === 36;

const d = new Date(1700000000000);
const tzOk = d.getTimezoneOffset() === 0 && d.getUTCFullYear() === 2023;
d.setTime(0);
const dateOk = tzOk && d.getTime() === 0 && d.getFullYear() === 1970;

const h = new Headers([["X-One", "1"], ["X-One", "2"]]);
h.set("X-Two", "two");
const hdrOk = h.get("x-one") === "1, 2" && h.has("X-TWO") && h.keys().length === 2;

let intervalHit = 0;
setInterval(function() { intervalHit += 1; }, 1);
const encOk = atob(btoa("ZeroJS!")) === "ZeroJS!"
  && decodeURI(encodeURI("https://a.b/q?k=a b")) === "https://a.b/q?k=a b"
  && decodeURI("https://a.b/q?r=%2F") === "https://a.b/q?r=%2F"
  && typeof console.log.bind === "function"
  && typeof window.screen.width === "number"
  && typeof window.history.length === "number"
  && (new ReadableStream({}).pipeThrough(new TextEncoderStream()) instanceof ReadableStream)
  && (new TextDecoderStream().writable.locked === false)
  && (document.implementation.createHTMLDocument("t") instanceof HTMLDocument);

[ceOk, domOk, urlOk, cryptoOk, dateOk, hdrOk, encOk].join("|")
"#;
        let out = vm.eval_ts_with_doc(src, Some(&mut doc)).expect("webidl hierarchy & pareto");
        let expected = ["true"; 7].join("|");
        assert_eq!(vm.word_to_jsval(out), JsVal::Str(expected));
    }

    #[test]
    fn webidl_signal2_counterfactual_locks() {
        let mut doc = crate::html_dom::parse_html_sanitized("<html><body><div>x</div></body></html>");
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();

        for bad_ctor in [
            "new HTMLElement();",
            "new Element();",
            "new Node();",
            "new HTMLScriptElement();",
            "class BadScript extends HTMLScriptElement {} new BadScript();",
        ] {
            let res = vm.eval_ts_with_doc(bad_ctor, Some(&mut doc));
            assert!(matches!(res, Err(JsTrap::TypeError(_))), "illegal ctor must fail closed: {bad_ctor}");
        }

        for bad_tag in [
            r#"document.createElement("script");"#,
            r#"document.createElement("object");"#,
            r#"document.createElement("embed");"#,
        ] {
            let res = vm.eval_ts_with_doc(bad_tag, Some(&mut doc));
            assert!(res.is_err(), "blocked tag must stay blocked: {bad_tag}");
        }
        let inert_iframe = vm.eval_ts_with_doc(
            r#"
            const f = document.createElement("iframe");
            f.src = "https://evil.test/frame.html";
            f.srcdoc = "<script>globalThis.__iframe_pwn = 1;</script>";
            [f.tagName, f.contentWindow === null, f.contentDocument === null, f.getAttribute("src"), globalThis.__iframe_pwn === undefined].join("|")
            "#,
            Some(&mut doc),
        );
        assert_eq!(
            inert_iframe.as_ref().map(|&w| vm.format_word(w)),
            Ok("IFRAME|true|true|https://evil.test/frame.html|true".to_string())
        );

        for proto_attack in [
            "HTMLElement.prototype.__proto__ = {};",
            "Element.prototype.__proto__ = {};",
            "Node.prototype.__proto__ = {};",
            "EventTarget.prototype.__proto__ = {};",
            "HTMLElement.prototype.polluted = 1;",
            "Element.prototype.polluted = 1;",
            "Node.prototype.polluted = 1;",
            "Headers.prototype.polluted = 1;",
        ] {
            let res = vm.eval_ts_with_doc(proto_attack, Some(&mut doc));
            assert!(res.is_err(), "sealed WebIDL prototype mutation must fail closed: {proto_attack}");
        }

        let dyn_interval = vm.eval_ts_with_doc(r#"setInterval("1+1", 10);"#, Some(&mut doc));
        assert!(matches!(dyn_interval, Err(JsTrap::DynamicCodeForbidden)));
    }

    #[test]
    fn wave2_comment_characterdata_hasattr_descriptors_counterfactual() {
        let mut doc = crate::parse_html5(
            r#"<html><head><script>var inlineFirst = 1;</script><script src="/static/plausible.js" data-domain="python.org"></script></head><body><div id="rc"><!--$?--><template id="B:0"></template><!--/$--></div></body></html>"#,
        );
        let mut vm = RegVm::new(JsPolicy::default());
        vm.set_page_url("https://www.python.org/downloads/");
        vm.install_web_apis();
        assert_eq!(vm.heap_len(), 0, "startup heap must stay 0 after install_web_apis");

        let src = r##"
const rc = document.getElementById("rc");
const tw = document.createTreeWalker(rc, NodeFilter.SHOW_COMMENT, null, false);
const c1 = tw.nextNode();
const c2 = tw.nextNode();
const cEnd = tw.nextNode();
const tpl = c1.nextSibling;
const c2Prev = c2.previousSibling;

const commentOk = c1 !== null && c2 !== null && cEnd === null
  && c1.nodeType === 8 && c1.nodeName === "#comment"
  && c1.data === "$?" && c1.nodeValue === "$?" && c1.textContent === "$?"
  && c1.length === 2
  && tpl !== null && tpl.id === "B:0" && c2Prev === tpl
  && Node.COMMENT_NODE === 8 && Node.TEXT_NODE === 3;

c1.appendData("!");
const afterAppend = c1.data;
c1.insertData(1, "X");
const afterInsert = c1.data;
const sub = c1.substringData(1, 2);
c1.replaceData(1, 2, "Y");
const afterReplace = c1.data;
c1.deleteData(1, 1);
const afterDelete = c1.data;
c1.data = "$?";

const cClone = c1.cloneNode(false);
const tNode = document.createTextNode("hi");
tNode.appendData("!");
const tClone = tNode.cloneNode(false);

const cCtor = new Comment("abc");
cCtor.appendData("d");
const cCtorClone = cCtor.cloneNode(false);
const tCtor = new Text("xyz");
tCtor.deleteData(1, 1);
const ctorLinksOk = cCtor.parentNode === null && cCtor.previousSibling === null
  && cCtor.nextSibling === null && cCtor.firstChild === null && cCtor.lastChild === null
  && cCtor.isConnected === false && Array.isArray(cCtor.childNodes)
  && tCtor.parentNode === null && tCtor.isConnected === false
  && cCtor.data === "abcd" && cCtorClone.data === "abcd" && cCtorClone.nodeType === 8
  && tCtor.data === "xz";

const inert = document.implementation.createHTMLDocument("");
const inertComment = inert.createComment("inert-c");
const baseEl = inert.createElement("base");
baseEl.href = "https://pytorch.org/";
inert.head.appendChild(baseEl);

const cs = document.currentScript;
const hasDomain = cs.hasAttribute("DATA-DOMAIN");
const hasMissing = cs.hasAttribute("data-missing");
const descSrc = { a: 1, b: "two" };
Object.freeze(descSrc);
const descs = Object.getOwnPropertyDescriptors(descSrc);
const arrDescs = Object.getOwnPropertyDescriptors([10]);
const strDescs = Object.getOwnPropertyDescriptors("ok");

const miscOk = afterAppend === "$?!" && afterInsert === "$X?!" && sub === "X?"
  && afterReplace === "$Y!" && afterDelete === "$!" && c1.data === "$?"
  && cClone.nodeType === 8 && cClone.nodeName === "#comment" && cClone.data === "$?"
  && tNode.data === "hi!" && tClone.nodeType === 3 && tClone.data === "hi!"
  && inertComment.nodeType === 8 && inertComment.data === "inert-c"
  && baseEl.tagName === "BASE" && baseEl.href === "https://pytorch.org/"
  && cs.src === "https://www.python.org/static/plausible.js"
  && hasDomain === true && hasMissing === false && hasDomain !== hasMissing
  && descs.a.value === 1 && descs.a.writable === false && descs.b.enumerable === true
  && arrDescs[0].value === 10 && arrDescs.length.value === 1
  && strDescs[0].value === "o" && strDescs.length.value === 2;

[commentOk, ctorLinksOk, miscOk].join("|")
"##;
        let out = vm.eval_ts_with_doc(src, Some(&mut doc)).expect("wave2 webidl features");
        assert_eq!(vm.word_to_jsval(out), JsVal::Str("true|true|true".to_string()));

        // Counterfactual: null.hasAttribute throws TypeError; Object.getOwnPropertyDescriptors(null) throws TypeError
        let null_has_attr = vm.eval_ts_with_doc(r#"null.hasAttribute("id");"#, Some(&mut doc));
        assert!(matches!(null_has_attr, Err(JsTrap::TypeError(_))));
        let null_descs = vm.eval_ts_with_doc(r#"Object.getOwnPropertyDescriptors(null);"#, Some(&mut doc));
        assert!(matches!(null_descs, Err(JsTrap::TypeError(_))));

        // Counterfactual: live document.createElement("base") stays blocked unlike inert HTMLDocument
        let live_base = vm.eval_ts_with_doc(r#"document.createElement("base");"#, Some(&mut doc));
        assert_ne!(live_base.is_ok(), true);

        // Counterfactual: TreeWalker(SHOW_TEXT) skips comment nodes while SHOW_COMMENT finds them
        let tw_text = vm
            .eval_ts_with_doc(
                r#"document.createTreeWalker(document.getElementById("rc"), NodeFilter.SHOW_TEXT, null, false).nextNode() === null"#,
                Some(&mut doc),
            )
            .expect("tw text");
        assert_eq!(vm.word_to_jsval(tw_text), JsVal::Bool(true));

        // Signal-2 prototype pollution traps & sealed_proto = true invariant
        for proto_attack in [
            "Comment.prototype.__proto__ = {};",
            "Comment.prototype.polluted = 1;",
            "CharacterData.prototype.__proto__ = {};",
            "CharacterData.prototype.polluted = 1;",
            "Node.prototype.__proto__ = {};",
            "Node.prototype.polluted = 1;",
            "Element.prototype.__proto__ = {};",
            "Element.prototype.polluted = 1;",
        ] {
            let res = vm.eval_ts_with_doc(proto_attack, Some(&mut doc));
            assert!(res.is_err(), "sealed prototype must fail closed: {proto_attack}");
        }
        for ctor_name in ["Comment", "CharacterData", "Node", "Element"] {
            let sym = vm.syms.intern(ctor_name);
            let cw = *vm.globals.get(&sym).expect("ctor global");
            let poid = vm
                .resolve_proto_prop_mut(cw)
                .expect("proto")
                .and_then(|w| w.as_obj_id())
                .expect("proto oid");
            assert!(vm.objects[poid as usize].sealed_proto, "{ctor_name}.prototype must stay sealed_proto");
        }
    }

    #[test]
    fn wave2_tail_accessor_document_websocket_counterfactual() {
        let mut vm = RegVm::new(JsPolicy {
            net: NetCapability { allowed_hosts: vec!["example.com".to_string()] },
            ..JsPolicy::default()
        });
        assert_eq!(vm.heap_len(), 0, "RegVm startup must allocate zero heap objects");
        let mut doc = crate::parse_html5("<!doctype html><html><body><div>hi</div></body></html>");
        let src = r##"
const exp = {};
let backing = 10;
Object.defineProperty(exp, "t", { enumerable: true, get: () => () => 42 });
Object.defineProperty(exp, "v", {
  enumerable: true,
  get: () => backing + 1,
  set: (n) => { backing = n * 2; }
});
const callDirect = exp.t();
const callIndirect = (0, exp.t)();
const beforeSet = exp.v;
exp.v = 7;
const afterSet = exp.v;
const descT = Object.getOwnPropertyDescriptor(exp, "t");
const descsExp = Object.getOwnPropertyDescriptors(exp);
const assigned = Object.assign({}, exp);
const created = Object.create(null, { x: { get: () => 99 } });

const protoObj = {};
Object.defineProperty(protoObj, "inherited", { get: function() { return this.seed + 5; } });
const childObj = Object.create(protoObj);
childObj.seed = 37;

const docOk = document.nodeType === 9 && document.nodeName === "#document"
  && document.nodeValue === null && document.textContent === null
  && document.DOCUMENT_NODE === 9
  && document.implementation.createHTMLDocument("i").nodeName === "#document";

const ws = new WebSocket("wss://example.com/stream");
let wsClosed = false;
ws.onclose = () => { wsClosed = true; };
const wsBefore = ws.readyState;
ws.send("ping");
ws.close();

[
  callDirect === 42 && callIndirect === 42,
  beforeSet === 11 && afterSet === 15,
  typeof descT.get === "function" && descT.value === undefined && typeof descsExp.v.set === "function",
  assigned.v === 15 && created.x === 99 && childObj.inherited === 42,
  docOk,
  ws instanceof WebSocket && ws instanceof EventTarget && WebSocket.OPEN === 1,
  ws.url === "wss://example.com/stream" && wsBefore === 0 && ws.readyState === 3 && wsClosed
].join("|")
"##;
        let out = vm.eval_ts_with_doc(src, Some(&mut doc)).expect("wave2 tail builtins");
        assert_eq!(vm.word_to_jsval(out), JsVal::Str("true|true|true|true|true|true|true".to_string()));

        // Counterfactual: element nodeType != document nodeType; redefining accessor as data replaces getter
        let div_nt = vm.eval_ts_with_doc("document.createElement('div').nodeType", Some(&mut doc)).expect("div nodeType");
        assert_ne!(vm.word_to_jsval(div_nt), JsVal::Num(9.0));
        let redef_a = vm.eval_ts("const r = {}; Object.defineProperty(r, 'k', { get: () => 1 }); r.k").expect("redefine before");
        let redef_b = vm.eval_ts("Object.defineProperty(r, 'k', { value: 2 }); r.k").expect("redefine after");
        assert_eq!(vm.word_to_jsval(redef_a), JsVal::Num(1.0));
        assert_eq!(vm.word_to_jsval(redef_b), JsVal::Num(2.0));
        assert_ne!(vm.word_to_jsval(redef_a), vm.word_to_jsval(redef_b));

        // Signal-2 traps: accessor pollution on sealed prototypes / window.eval, plus WebSocket egress blocks
        for atk in [
            "Object.defineProperty(Object.prototype, 'pwn', { get: () => 1 });",
            "Object.defineProperty(window, 'eval', { get: () => 1 });",
            "WebSocket.prototype.polluted = 1;",
        ] {
            assert!(vm.eval_ts(atk).is_err(), "Signal-2 must block: {atk}");
        }
        let ws_sym = vm.syms.intern("WebSocket");
        let ws_cw = *vm.globals.get(&ws_sym).expect("WebSocket global");
        let ws_poid = vm.resolve_proto_prop_mut(ws_cw).expect("proto").and_then(|w| w.as_obj_id()).expect("proto oid");
        assert!(vm.objects[ws_poid as usize].sealed_proto, "WebSocket.prototype must stay sealed_proto");

        for bad_ws in [
            "new WebSocket('wss://evil.test/ws');",
            "new WebSocket('wss://example.com/tok_secret');",
            "new WebSocket('wss://example.com/../leak');",
            "new WebSocket('javascript:alert(1)');",
        ] {
            assert!(matches!(vm.eval_ts(bad_ws), Err(JsTrap::EgressBlocked(_))), "must block: {bad_ws}");
        }
        let mut vm_def = RegVm::new(JsPolicy::default());
        assert!(matches!(vm_def.eval_ts("new WebSocket('wss://example.com');"), Err(JsTrap::EgressBlocked(_))));
    }

    #[test]
    fn wave2b_meta_content_and_webidl_tail_counterfactual() {
        let mut vm = RegVm::new(JsPolicy::default());
        assert_eq!(vm.heap_len(), 0, "RegVm startup must allocate zero heap objects");
        let html = r##"<!doctype html><html lang="en" data-named-page-type="Home page">
          <head>
            <meta id="site_theme" name="site_theme" data-site-theme="device"/>
            <meta name="gtm-dataLayer" content="{&quot;event&quot;:&quot;Homepage&quot;,&quot;page_type&quot;:&quot;Homepage&quot;}"/>
            <meta name="empty-meta"/>
            <meta http-equiv="refresh" content="5"/>
            <link id="preload_js" rel="preload" as="script" crossorigin="anonymous" media="screen"/>
            <style class="theme-flash-mitigation"></style>
          </head>
          <body>
            <template id="B:0"></template>
            <script nomodule nonce="n-1" src="/legacy.js"></script>
          </body>
        </html>"##;
        let mut doc = crate::parse_html5(html);
        let src = r##"
const metaContent = document.head.querySelector('meta[name="gtm-dataLayer"]')?.content;
const parsed = JSON.parse(metaContent);
parsed.event = "AP Configuration";
const emptyMetaContent = document.querySelector('meta[name="empty-meta"]')?.content;
const refreshMeta = document.querySelector('meta[http-equiv="refresh"]');
const refreshEquiv = refreshMeta?.httpEquiv;
const refreshContent = refreshMeta?.content;
const tplContent = document.getElementById("B:0").content;
const lnk = document.getElementById("preload_js");
const sc = document.querySelector("script[nomodule]");
const mql = window.matchMedia("(prefers-color-scheme: dark)");
const siteTheme = document.querySelector("#site_theme").dataset.siteTheme;
const styleTag = document.querySelector(".theme-flash-mitigation");
[
  parsed.event === "AP Configuration" && parsed.page_type === "Homepage",
  emptyMetaContent === "" && refreshEquiv === "refresh" && refreshContent === "5",
  typeof tplContent !== "string" && tplContent !== undefined && tplContent.nodeType === 11,
  lnk.as === "script" && lnk.crossOrigin === "anonymous" && lnk.media === "screen",
  sc.noModule === true && sc.nonce === "n-1" && sc.crossOrigin === null,
  document.documentElement.lang === "en" && mql.matches === false && siteTheme === "device",
  styleTag === null
].join("|")
"##;
        let out = vm.eval_ts_with_doc(src, Some(&mut doc)).expect("wave2b reflected IDL");
        assert_eq!(vm.word_to_jsval(out), JsVal::Str("true|true|true|true|true|true|true".to_string()));

        // Counterfactual: <meta>.content is a string ("5") while <template>.content is a DocumentFragment (nodeType 11)
        let meta_ty = vm
            .eval_ts_with_doc("typeof document.head.querySelector('meta[http-equiv=\"refresh\"]').content", Some(&mut doc))
            .expect("meta content type");
        let tpl_ty = vm
            .eval_ts_with_doc("typeof document.getElementById('B:0').content", Some(&mut doc))
            .expect("template content type");
        assert_ne!(vm.word_to_jsval(meta_ty), vm.word_to_jsval(tpl_ty));
        assert_eq!(vm.word_to_jsval(meta_ty), JsVal::Str("string".to_string()));

        // Counterfactual: Signal-2 <style> and prototype pollution remain locked
        assert!(matches!(
            vm.eval_ts_with_doc("document.createElement('style');", Some(&mut doc)),
            Err(JsTrap::TypeError(_))
        ));
        for atk in [
            "Element.prototype.polluted = 1;",
            "Element.prototype.__proto__ = {};",
            "HTMLElement.prototype.polluted = 1;",
            "WebSocket.prototype.__proto__ = {};",
        ] {
            assert!(
                matches!(vm.eval_ts_with_doc(atk, Some(&mut doc)), Err(JsTrap::PrototypePollutionBlocked)),
                "Signal-2 must block: {atk}"
            );
        }
        for ctor_name in ["Element", "HTMLElement", "WebSocket", "MediaQueryList"] {
            let sym = vm.syms.intern(ctor_name);
            let cw = *vm.globals.get(&sym).expect("ctor global");
            let poid = vm
                .resolve_proto_prop_mut(cw)
                .expect("proto")
                .and_then(|w| w.as_obj_id())
                .expect("proto oid");
            assert!(vm.objects[poid as usize].sealed_proto, "{ctor_name}.prototype must stay sealed_proto");
        }
    }

    #[test]
    fn webidl_dag_acyclic_and_inheritance_laws() {
        assert!(webidl_table::dag_is_acyclic(), "WEBIDL_DAG must be strictly acyclic");
        assert!(webidl_table::dag_inherits("HTMLVideoElement", "HTMLMediaElement"));
        assert!(webidl_table::dag_inherits("HTMLVideoElement", "HTMLElement"));
        assert!(webidl_table::dag_inherits("HTMLVideoElement", "Element"));
        assert!(webidl_table::dag_inherits("HTMLVideoElement", "Node"));
        assert!(webidl_table::dag_inherits("HTMLVideoElement", "EventTarget"));
        assert!(webidl_table::dag_inherits("PointerEvent", "MouseEvent"));
        assert!(webidl_table::dag_inherits("PointerEvent", "UIEvent"));
        assert!(webidl_table::dag_inherits("PointerEvent", "Event"));
        assert!(webidl_table::dag_inherits("File", "Blob"));
        // Counterfactual: Event does not inherit from Node, and feature-probe traps are absent
        assert!(!webidl_table::dag_inherits("Event", "Node"));
        for trap in ["ActiveXObject", "Polymer", "ManagedMediaSource", "WebAssembly", "Worker"] {
            assert!(
                !webidl_table::WEBIDL_DAG.iter().any(|&(k, _)| k == trap),
                "feature-probe trap {trap} must stay out of WEBIDL_DAG"
            );
        }
    }
