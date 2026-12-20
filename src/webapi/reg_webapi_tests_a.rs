use crate::html_dom::Document;
use crate::reg_vm::RegVm;
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::{JsPolicy, JsVal, NetCapability};

    #[test]
    fn url_and_url_search_params_round_trip_counterfactual() {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        let out = vm
            .eval_ts(r#"
const u = new URL("/watch?v=abc123&list=PL+1#t=42", "https://www.youtube.com/feed/subscriptions");
const before = u.searchParams.get("v") + "|" + u.searchParams.get("list") + "|" + u.searchParams.has("foo");
u.searchParams.set("v", "xyz 99");
u.searchParams.set("foo", "bar");
const after = u.origin + "|" + u.pathname + "|" + u.search + "|" + u.hash + "|" + u.searchParams.toString();

const p = new URLSearchParams("a=1&b=hello+world&a=2");
const pBefore = p.get("a") + "|" + p.get("b") + "|" + p.has("b");
p.set("a", "9");
const pAfter = p.toString();
before + "::" + after + "::" + pBefore + "::" + pAfter
"#)
            .expect("URL + URLSearchParams");
        let got = vm.word_to_jsval(out);
        assert_eq!(
            got,
            JsVal::Str(
                "abc123|PL 1|false::https://www.youtube.com|/watch|?v=xyz+99&list=PL+1&foo=bar|#t=42|v=xyz+99&list=PL+1&foo=bar::1|hello world|true::a=9&b=hello+world"
                    .to_string()
            )
        );

        let mut vm_cf = RegVm::new(JsPolicy::default());
        vm_cf.install_web_apis();
        let cf = vm_cf
            .eval_ts(r#"new URL("/watch?v=abc123", "https://www.youtube.com/").searchParams.toString()"#)
            .expect("counterfactual url");
        assert_ne!(got, vm_cf.word_to_jsval(cf));

        let bad = vm.eval_ts(r#"new URL("not_a_valid_url")"#);
        assert!(matches!(bad, Err(JsTrap::TypeError(_))));
    }

    #[test]
    fn text_encoder_and_decoder_utf8_round_trip_counterfactual() {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        let src = r#"
const enc = new TextEncoder();
const dec = new TextDecoder("utf-8");
const sample = "BlindOS caf\u00E9 \u{1F680}";
const bytes = enc.encode(sample);
const back = dec.decode(bytes);
const exactUtf8 = bytes[11] === 0xC3 && bytes[12] === 0xA9 && bytes[14] === 0xF0 && bytes[17] === 0x80;
(back === sample && exactUtf8) + "|" + bytes.length + "|" + enc.encoding + "|" + dec.encoding
"#;
        let out = vm.eval_ts(src).expect("TextEncoder/TextDecoder round-trip");
        // "BlindOS " (8) + "caf\u{00E9}" (5 bytes) + " " (1) + "\u{1F680}" (4 bytes) = 18 bytes
        assert_eq!(
            vm.word_to_jsval(out),
            JsVal::Str("true|18|utf-8|utf-8".to_string())
        );

        let ascii_only = vm
            .eval_ts(r#"new TextEncoder().encode("BlindOS").length"#)
            .expect("ascii len");
        assert_ne!(vm.word_to_jsval(out), vm.word_to_jsval(ascii_only));

        // Counterfactual: fatal TextDecoder rejects invalid UTF-8 bytes
        let fatal_err = vm.eval_ts(r#"
const d = new TextDecoder("utf-8", { fatal: true });
d.decode(new Uint8Array([0xFF, 0xFE]));
"#);
        assert!(matches!(fatal_err, Err(JsTrap::TypeError(_))));
    }

    #[test]
    fn abort_controller_and_xhr_and_fetch_signal_counterfactual() {
        let mut vm = RegVm::new(JsPolicy {
            net: NetCapability { allowed_hosts: vec!["api.blindlabs.test".to_string()] },
            ..JsPolicy::default()
        });
        vm.install_web_apis();
        vm.set_page_url("https://api.blindlabs.test/app");
        vm.register_fetch_fixture("https://api.blindlabs.test/v1/status", "{\"ok\":true,\"v\":7}");

        let out = vm
            .eval_ts(r#"
const ctrl = new AbortController();
let abortedEvents = 0;
ctrl.signal.addEventListener("abort", () => { abortedEvents = abortedEvents + 1; });
const beforeAbort = ctrl.signal.aborted;
ctrl.abort("user_cancel");
const afterAbort = ctrl.signal.aborted;

let fetchRejected = "";
fetch("/v1/status", { signal: ctrl.signal }).catch((r) => { fetchRejected = "" + r; });

let xhrLoaded = "";
const xhr = new XMLHttpRequest();
xhr.onload = () => { xhrLoaded = xhr.status + ":" + xhr.responseText; };
xhr.open("GET", "/v1/status");
xhr.send();
"#)
            .expect("abort + xhr eval");
        let _ = out;
        let summary = vm
            .eval_ts(r#"beforeAbort + "|" + afterAbort + "|" + abortedEvents + "|" + fetchRejected + "|" + xhrLoaded"#)
            .expect("read summary");
        assert_eq!(
            vm.word_to_jsval(summary),
            JsVal::Str("false|true|1|user_cancel|200:{\"ok\":true,\"v\":7}".to_string())
        );

        // Counterfactual: unaborted fetch succeeds with status 200
        let mut vm_ok = RegVm::new(JsPolicy {
            net: NetCapability { allowed_hosts: vec!["api.blindlabs.test".to_string()] },
            ..JsPolicy::default()
        });
        vm_ok.install_web_apis();
        vm_ok.set_page_url("https://api.blindlabs.test/app");
        vm_ok.register_fetch_fixture("https://api.blindlabs.test/v1/status", "{\"ok\":true,\"v\":7}");
        vm_ok
            .eval_ts(r#"
let body = "";
const c2 = new AbortController();
fetch("/v1/status", { signal: c2.signal }).then((r) => r.text()).then((t) => { body = t; });
"#)
            .expect("unaborted fetch");
        let body = vm_ok.eval_ts("body").expect("read body");
        assert_eq!(vm_ok.word_to_jsval(body), JsVal::Str("{\"ok\":true,\"v\":7}".to_string()));
        assert_ne!(vm.word_to_jsval(summary), vm_ok.word_to_jsval(body));

        // Security invariant: XHR blocks tok_ and disallowed hosts
        let bad_tok = vm.eval_ts(r#"const x = new XMLHttpRequest(); x.open("GET", "https://api.blindlabs.test/tok_leak"); x.send();"#);
        assert!(matches!(bad_tok, Err(JsTrap::EgressBlocked(_))));
        let bad_host = vm.eval_ts(r#"const x = new XMLHttpRequest(); x.open("GET", "https://evil.test/data"); x.send();"#);
        assert!(matches!(bad_host, Err(JsTrap::EgressBlocked(_))));
        let bad_trav = vm.eval_ts(r#"const x = new XMLHttpRequest(); x.open("GET", "/a/../b?ok=1"); x.send();"#);
        assert!(matches!(bad_trav, Err(JsTrap::EgressBlocked(_))));
        let bad_enc = vm.eval_ts(r#"const x = new XMLHttpRequest(); x.open("GET", "/a/%2e%2e/b"); x.send();"#);
        assert!(matches!(bad_enc, Err(JsTrap::EgressBlocked(_))));
        vm_ok.register_fetch_fixture("https://api.blindlabs.test/async/hpba?yv=3&vet=2ahUKEwi...Ak..i", "HPBA_OK");
        let ok_q = vm_ok.eval_ts(r#"const x = new XMLHttpRequest(); x.open("GET", "/async/hpba?yv=3&vet=2ahUKEwi...Ak..i"); x.send(); x.responseText"#);
        assert_eq!(ok_q.map(|w| vm_ok.word_to_jsval(w)), Ok(JsVal::Str("HPBA_OK".to_string())));
    }

    #[test]
    fn promise_race_finally_date_performance_and_raf_counterfactual() {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        vm.eval_ts(r#"
let finFulfill = "";
let finReject = "";
let raceWin = "";
let rafCalled = 0;
let rafCancelled = 0;

Promise.resolve("ok42")
  .finally(() => { finFulfill = finFulfill + "F>"; })
  .then((v) => { finFulfill = finFulfill + v; });

Promise.reject("err99")
  .finally(() => { finReject = finReject + "F>"; })
  .catch((e) => { finReject = finReject + e; });

const slow = new Promise((res) => setTimeout(() => res("slow"), 50));
const fast = new Promise((res) => setTimeout(() => res("fast"), 5));
Promise.race([slow, fast]).then((w) => { raceWin = w; });

const id1 = requestAnimationFrame((ts) => { if (ts >= 0) { rafCalled = 1; } });
const id2 = requestAnimationFrame(() => { rafCancelled = 1; });
cancelAnimationFrame(id2);
"#)
            .expect("async apis");
        let res = vm
            .eval_ts(r#"finFulfill + "|" + finReject + "|" + raceWin + "|" + rafCalled + "|" + rafCancelled + "|" + (Date.now() > 1700000000000) + "|" + (performance.now() >= 0)"#)
            .expect("read async results");
        assert_eq!(
            vm.word_to_jsval(res),
            JsVal::Str("F>ok42|F>err99|fast|1|0|true|true".to_string())
        );

        // Counterfactual: throwing inside finally overrides fulfilled value with rejection
        let mut vm_cf = RegVm::new(JsPolicy::default());
        vm_cf.install_web_apis();
        vm_cf
            .eval_ts(r#"
let caught = "";
Promise.resolve("ok")
  .finally(() => { throw "cleanup_boom"; })
  .then(() => { caught = "wrong"; })
  .catch((e) => { caught = "caught:" + e; });
"#)
            .expect("finally throw");
        let c = vm_cf.eval_ts("caught").expect("read caught");
        assert_eq!(vm_cf.word_to_jsval(c), JsVal::Str("caught:cleanup_boom".to_string()));
        assert_ne!(vm.word_to_jsval(res), vm_cf.word_to_jsval(c));

        // Monotonicity check on performance.now()
        let mono = vm
            .eval_ts(r#"const t1 = performance.now(); const t2 = performance.now(); t2 >= t1"#)
            .expect("perf mono");
        assert_eq!(vm.word_to_jsval(mono), JsVal::Bool(true));
    }

    #[test]
    fn wave4_webapi_streams_dom_observers_and_security_counterfactual() {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        let mut doc = Document::empty();
        let src = r#"
const ev = new Event("click", { bubbles: true });
const cev = new CustomEvent("ping", { detail: 42 });
let streamOut = "";
const rs = new ReadableStream({
    start(ctrl) {
        ctrl.enqueue("chunk1");
        ctrl.close();
    }
});
const reader = rs.getReader();
reader.read().then((r) => { streamOut = r.value + ":" + r.done; });

let fontStatus = "";
document.fonts.load("16px sans-serif").then((arr) => {
    fontStatus = (document.fonts instanceof FontFaceSet) + ":" + arr.length;
});

const box = document.createElement("div");
box.setAttribute("id", "box");
box.dataset.role = "card";
box.style.color = "red";
box.scrollLeft = 42;
const cs = getComputedStyle(box);
const ro = new ResizeObserver(() => {});
ro.observe(box);
ro.disconnect();
const csInert = document.currentScript;
const csType = csInert ? (csInert.nodeName + ":" + csInert.src) : "null";
const mql = matchMedia("(min-width:1px)");

ev.type + "|" + ev.bubbles + "|" + cev.type + "|" + cev.detail
    + "|" + (box.dataset instanceof DOMStringMap) + "|" + box.dataset.role
    + "|" + box.style.getPropertyValue("color") + "|" + cs.getPropertyValue("color")
    + "|" + box.scrollLeft + "|" + csType + "|" + mql.media + ":" + mql.matches
"#;
        let out = vm.eval_ts_with_doc(src, Some(&mut doc)).expect("wave4 dom/webapi");
        let async_out = vm
            .eval_ts_with_doc(r#"streamOut + "|" + fontStatus"#, Some(&mut doc))
            .expect("read stream/font");
        assert_eq!(
            vm.word_to_jsval(out),
            JsVal::Str(
                "click|true|ping|42|true|card|red|red|42|SCRIPT:|(min-width:1px):false".to_string()
            )
        );
        assert_eq!(
            vm.word_to_jsval(async_out),
            JsVal::Str("chunk1:false|true:0".to_string())
        );

        // Counterfactual: script and style tags stay 100% blocked (zerorun_dom_v3_laws:105)
        let blocked_script = vm.eval_ts_with_doc(r#"document.createElement("script")"#, Some(&mut doc));
        let blocked_style = vm.eval_ts_with_doc(r#"document.createElement("style")"#, Some(&mut doc));
        assert!(blocked_script.is_err());
        assert!(blocked_style.is_err());
    }

    #[test]
    fn wave4_es2020_typed_arrays_numbers_math_object_counterfactual() {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        let src = r#"
const ab = new ArrayBuffer(8);
const f32 = new Float32Array(ab);
f32[0] = 1.5;
f32[1] = 2.25;
const arr = new Array(3);
const obj = new Object();
obj.k = 9;
const proto = { base: 7 };
const child = Object.create(proto);
child.own = 11;
const fixed = (3.14159).toFixed(2);
const spl = [1, 2, 3, 4];
const removed = spl.splice(1, 2, 99);
[
    ab.byteLength === 8,
    f32.length === 2,
    f32[0] === 1.5,
    f32[1] === 2.25,
    arr.length === 3,
    obj.k === 9,
    fixed === "3.14",
    Math.cbrt(27) === 3,
    Math.imul(2, -4) === -8,
    "7".padStart(3, "0") === "007",
    spl.join(",") === "1,99,4",
    removed.join(",") === "2,3",
    child.base === 7,
    Object.hasOwn(child, "own") === true,
    Object.hasOwn(child, "base") === false,
    Object.is(NaN, NaN) === true,
    Object.is(+0, -0) === false,
].join(",")
"#;
        let out = vm.eval_ts(src).expect("wave4 es2020");
        assert_eq!(
            vm.word_to_jsval(out),
            JsVal::Str(
                "true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,true,true"
                    .to_string()
            )
        );

        // Counterfactual: intrinsic __proto__ write must remain blocked by Signal-2
        let proto_trap = vm.eval_ts(r#"Object.prototype["__proto__"] = { pwn: 1 };"#);
        assert!(matches!(proto_trap, Err(JsTrap::PrototypePollutionBlocked)));
    }

    #[test]
    fn wave5_promise_expando_ns_treewalker_nodefilter_dom_impl() {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.install_web_apis();
        let mut doc = crate::html_dom::parse_html_sanitized(
            r#"<html><body><div id="root"><span id="a">hi</span><p id="b">ok</p></div></body></html>"#,
        );
        let src = r#"
let resFn = null;
const p = new Promise(function(r) { resFn = r; });
p.__r = 42;
let thenOk = typeof p.then === "function";
resFn(7);

const svgEl = document.createElementNS("http://www.w3.org/2000/svg", "svg:path");
const xhtmlEl = document.createElementNS("http://www.w3.org/1999/xhtml", "div");

const root = document.getElementById("root");
const tw = document.createTreeWalker(root, NodeFilter.SHOW_ELEMENT, null, false);
const n1 = tw.nextNode().id;
const n2 = tw.nextNode().id;
const n3 = tw.nextNode();
const prev1 = tw.previousNode().id;
const parOk = tw.parentNode() === root;
const fc = tw.firstChild().id;
const ns = tw.nextSibling().id;
const ps = tw.previousSibling().id;
const lc = (tw.parentNode(), tw.lastChild().id);

const twDoc = document.createTreeWalker(document, NodeFilter.SHOW_ALL, null, false);
const hasDocFirst = twDoc.nextNode() !== null;

const inert = document.implementation.createHTMLDocument("inert");
const inertDiv = inert.createElementNS("http://www.w3.org/1999/xhtml", "section");
inert.body.appendChild(inertDiv);

[
    p.__r === 42,
    thenOk,
    svgEl.tagName === "path",
    xhtmlEl.tagName === "DIV",
    NodeFilter.SHOW_ALL === 4294967295,
    NodeFilter.SHOW_ELEMENT === 1,
    NodeFilter.SHOW_TEXT === 4,
    NodeFilter.SHOW_COMMENT === 128,
    NodeFilter.FILTER_ACCEPT === 1,
    NodeFilter.FILTER_REJECT === 2,
    NodeFilter.FILTER_SKIP === 3,
    n1 === "a",
    n2 === "b",
    n3 === null,
    prev1 === "a",
    parOk,
    fc === "a",
    ns === "b",
    ps === "a",
    lc === "b",
    hasDocFirst,
    inert.title === "inert",
    inert.body !== null,
    inertDiv.tagName === "SECTION",
].join(",")
"#;
        let out = vm.eval_ts_with_doc(src, Some(&mut doc)).expect("wave5 features");
        let expected = vec!["true"; 24].join(",");
        assert_eq!(vm.word_to_jsval(out), JsVal::Str(expected));

        // Counterfactual Signal-2 traps:
        let prom_proto = vm.eval_ts_with_doc(
            r#"Promise.resolve(1)["__proto__"] = { pwn: 1 };"#,
            Some(&mut doc),
        );
        assert!(matches!(prom_proto, Err(JsTrap::PrototypePollutionBlocked)));

        for bad in [
            r#"document.createElementNS("http://www.w3.org/1999/xhtml", "script")"#,
            r#"document.createElementNS("http://www.w3.org/2000/svg", "svg:script")"#,
            r#"document.createElementNS("http://www.w3.org/1999/xhtml", "style")"#,
            r#"document.createElementNS("http://www.w3.org/2000/svg", "svg:style")"#,
            r#"document.implementation.createHTMLDocument("x").createElementNS("http://www.w3.org/2000/svg", "svg:script")"#,
        ] {
            let res = vm.eval_ts_with_doc(bad, Some(&mut doc));
            assert!(res.is_err(), "Signal-2 must block: {bad}");
        }
    }

    #[test]
    fn wave6_sparse_obj_proto_locale_domtokenlist_stream_xhr() {
        let policy = JsPolicy {
            net: NetCapability {
                allowed_hosts: vec!["api.blindlabs.test".to_string()],
            },
            ..JsPolicy::default()
        };
        let mut vm = RegVm::new(policy);
        vm.install_web_apis();
        vm.register_fetch_fixture("https://api.blindlabs.test/xhr_ev", "xhr-ok");
        let mut doc = crate::html_dom::parse_html_sanitized(
            r#"<html><body><div id="box" class="a b"></div></body></html>"#,
        );
        let src = r#"
const sp = [];
sp[10] = 42;
const sparseOk = sp.length === 11 && sp[0] === undefined && sp[9] === undefined && sp[10] === 42;

const ev = new Event("e");
const u = new URL("https://blindlabs.ai/docs?k=1");
const usp = new URLSearchParams("x=1&y=2");
const dt = new Date(1700000000000);
const u8 = new Uint8Array([1, 2, 3]);
const mp = new Map([["a", 1]]);
const st = new Set([1]);
const el = document.getElementById("box");
const cl = el.classList;
const ce = new CustomEvent("ce", { detail: 7 });
const ac = new AbortController();
const te = new TextEncoder();
const td = new TextDecoder();
const obs = new MutationObserver(() => {});
const mql = matchMedia("(min-width: 1px)");
const tw = document.createTreeWalker(el, 1, null, false);
const hdoc = document.implementation.createHTMLDocument("t");
const ab = new ArrayBuffer(4);
const f32 = new Float32Array([1, 2]);
const rs0 = new ReadableStream({});
const rdr = rs0.getReader();

const protoOk = [
    !ev.hasOwnProperty("currentTarget") && ev.currentTarget === null,
    !ev.hasOwnProperty("type") && ev.type === "e" && ev.hasOwnProperty("isTrusted"),
    !ce.hasOwnProperty("detail") && ce.detail === 7,
    !ev.hasOwnProperty("\x01kind"),
    !ev.propertyIsEnumerable("\x01kind"),
    u.toString() === "https://blindlabs.ai/docs?k=1",
    !u.hasOwnProperty("nonexistent"),
    usp.toString() === "x=1&y=2",
    !usp.hasOwnProperty("nonexistent"),
    cl.toString() === "a b",
    !cl.hasOwnProperty("length") && cl.length === 2,
    dt.valueOf() === 1700000000000,
    !dt.hasOwnProperty("nonexistent"),
    u8.hasOwnProperty("0"),
    !mp.hasOwnProperty("x"),
    !st.hasOwnProperty("x"),
    !(42).hasOwnProperty("x"),
    !true.hasOwnProperty("x"),
    !el.hasOwnProperty("nonexistent"),
    typeof el.toString() === "string",
    !document.hasOwnProperty("nonexistent"),
    typeof window.toString() === "string",
    !ac.hasOwnProperty("x"),
    !ac.signal.hasOwnProperty("x"),
    !te.hasOwnProperty("x"),
    !td.hasOwnProperty("x"),
    !obs.hasOwnProperty("x"),
    !mql.hasOwnProperty("x"),
    !el.style.hasOwnProperty("x"),
    !document.fonts.hasOwnProperty("x"),
    !document.implementation.hasOwnProperty("x"),
    !hdoc.hasOwnProperty("x"),
    !tw.hasOwnProperty("x"),
    !ab.hasOwnProperty("x"),
    f32.toString() === "1,2",
    !f32.hasOwnProperty("x"),
    !rs0.hasOwnProperty("x"),
    !rdr.hasOwnProperty("x"),
    !performance.hasOwnProperty("x"),
    !localStorage.hasOwnProperty("x"),
].every(Boolean);

const clLen0 = cl.length;
const clVal0 = cl.value;
const clIt0 = cl.item(0);
const clIt1 = cl.item(1);
const clItNeg = cl.item(-1);
const repOk = cl.replace("a", "c");
const repMiss = cl.replace("missing", "z");
const clLen1 = cl.length;
const clVal1 = cl.value;
cl.add("d");
const clLen2 = cl.length;
const clVal2 = cl.value;
cl.remove("b");
cl.toggle("d", false);
const clLen3 = cl.length;
const clVal3 = cl.value;

let ds0 = null;
let ds1 = null;
const rs = new ReadableStream({
    start(controller) {
        ds0 = controller.desiredSize;
        controller.enqueue("chunk");
        controller.close();
        ds1 = controller.desiredSize;
    }
});
let dsErr = "unset";
const rsErr = new ReadableStream({
    start(controller) {
        controller.error("boom");
        dsErr = controller.desiredSize;
    }
});

let xhrLoads = 0;
let xhrRmv = 0;
const xhr = new XMLHttpRequest();
const rmvFn = () => { xhrRmv = xhrRmv + 1; };
xhr.addEventListener("load", () => { xhrLoads = xhrLoads + 1; });
xhr.addEventListener("load", rmvFn);
xhr.removeEventListener("load", rmvFn);
xhr.open("GET", "https://api.blindlabs.test/xhr_ev");
xhr.send();

[
    sparseOk,
    protoOk,
    (1234567.89).toLocaleString() === "1,234,567.89",
    (-1000).toLocaleString() === "-1,000",
    (42).toLocaleString() === "42",
    "alpha".localeCompare("beta") < 0,
    "alpha".localeCompare("alpha") === 0,
    "zeta".localeCompare("beta") > 0,
    clLen0 === 2 && clVal0 === "a b" && clIt0 === "a" && clIt1 === "b" && clItNeg === null,
    repOk === true && repMiss === false,
    clLen1 === 2 && clVal1 === "c b",
    clLen2 === 3 && clVal2 === "c b d",
    clLen3 === 1 && clVal3 === "c",
    ds0 === 1 && ds1 === 0 && dsErr === null && typeof rs === "object" && typeof rsErr === "object",
    xhrLoads === 1 && xhrRmv === 0 && xhr.responseText === "xhr-ok",
].join(",")
"#;
        let out = vm.eval_ts_with_doc(src, Some(&mut doc)).expect("wave6 features");
        let expected = vec!["true"; 15].join(",");
        assert_eq!(vm.word_to_jsval(out), JsVal::Str(expected));

        // Counterfactual negative traps:
        assert!(matches!(
            vm.eval_ts_with_doc(r#"const a = []; a[1e9] = 1;"#, Some(&mut doc)),
            Err(JsTrap::HeapLimitExceeded)
        ));
        assert!(matches!(
            vm.eval_ts_with_doc(r#"Object.prototype.hasOwnProperty.call(null, "a");"#, Some(&mut doc)),
            Err(JsTrap::TypeError(_))
        ));
        for q in [
            r#"(new Event("e")).hasOwnProperty("__proto__");"#,
            r#"document.hasOwnProperty("__proto__");"#,
            r#"document.getElementById("box").hasOwnProperty("__proto__");"#,
            r#"(new Map()).hasOwnProperty("__proto__");"#,
            r#"localStorage.hasOwnProperty("__proto__");"#,
            r#"(new WeakMap()).hasOwnProperty("__proto__");"#,
            r#"(new WeakRef({})).hasOwnProperty("__proto__");"#,
            r#"(new WeakSet()).hasOwnProperty("__proto__");"#,
        ] {
            let res = vm.eval_ts_with_doc(q, Some(&mut doc));
            assert_eq!(
                res,
                Ok(crate::nanbox::JsWord::FALSE),
                "hasOwnProperty('__proto__') must be false: {q}"
            );
        }
        assert!(matches!(
            vm.eval_ts_with_doc(r#"Object.prototype.pwn = 1;"#, Some(&mut doc)),
            Err(JsTrap::PrototypePollutionBlocked)
        ));
    }

