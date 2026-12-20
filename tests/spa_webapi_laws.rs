//! Counterfactual laws for Step C/D Web Platform APIs:
//! cooperative event loop + async fetch/XHR, MediaSource/SourceBuffer MSE chunks,
//! Custom Elements v1 + Shadow DOM + <template> + <slot>, real Mutation/Intersection/Resize
//! Observers, Request/Response/History/TrustedTypes/CSSStyleSheet/UI/Mouse/KeyboardEvent,
//! and zero-heap startup + Signal-2 prototype pollution locks.

use blindbrowser::agent_dom::BrowserTab;
use blindbrowser::reg_vm::RegVm;
use blindbrowser::{JsPolicy, JsTrap, JsVal};

#[test]
fn cooperative_event_loop_async_fetch_xhr_and_raf_counterfactual() {
    let html = r#"<!doctype html><html><body>
      <div id="out">init</div>
      <div id="timer">timer_init</div>
      <div id="xhr">xhr_init</div>
      <div id="raf">raf_init</div>
      <script>
        setTimeout(() => {
          document.getElementById("timer").setText("timer_ran");
        }, 5);
        fetch("https://api.blindlabs.test/items.json")
          .then((r) => r.json())
          .then((d) => {
            document.getElementById("out").setText("fetch:" + d.title);
          })
          .catch((e) => {
            document.getElementById("out").setText("err:" + e);
          });
        const xhr = new XMLHttpRequest();
        xhr.open("GET", "https://api.blindlabs.test/status");
        xhr.onload = () => {
          document.getElementById("xhr").setText("xhr:" + xhr.responseText);
        };
        xhr.send();
        requestAnimationFrame((ts) => {
          document.getElementById("raf").setText("raf:" + (ts > 0));
        });
      </script>
    </body></html>"#;

    // 1) Happy path: async fetch (status 200) + async XHR (status 200) + cooperative timer + rAF
    let mut tab = BrowserTab::new(1200, 720);
    tab.set_async_fetch_enabled(true);
    tab.set_cooperative_event_loop(true);
    tab.load_page("https://app.blindlabs.test/", html, "", JsPolicy::default())
        .expect("load_page");

    // Zero-tick baseline: cooperative mode keeps timers & async fetches pending!
    let before_out = tab.eval_zerojs("document.getElementById('out').getText()").expect("before out");
    assert_eq!(before_out, JsVal::Str("init".to_string()));
    let pending = tab.take_pending_fetches();
    assert_eq!(pending.len(), 2, "both fetch() and async XHR must be queued");

    for req in pending {
        if req.url.contains("items.json") {
            tab.resolve_fetch(req.id, 200, vec![], br#"{"title":"Airlock OK"}"#.to_vec());
        } else {
            tab.resolve_fetch(req.id, 200, vec![], b"xhr_ok".to_vec());
        }
    }

    let tick1 = tab.tick_event_loop(10, 1200.0, 720.0, 8_000);
    assert!(tick1.tasks_ran >= 1);
    let tick2 = tab.tick_event_loop(30, 1200.0, 720.0, 8_000);
    assert!(tick2.dom_dirty || tick1.dom_dirty);

    let after_out = tab.eval_zerojs("document.getElementById('out').getText()").expect("after out");
    let after_timer = tab.eval_zerojs("document.getElementById('timer').getText()").expect("after timer");
    let after_xhr = tab.eval_zerojs("document.getElementById('xhr').getText()").expect("after xhr");
    let after_raf = tab.eval_zerojs("document.getElementById('raf').getText()").expect("after raf");
    assert_eq!(after_out, JsVal::Str("fetch:Airlock OK".to_string()));
    assert_eq!(after_timer, JsVal::Str("timer_ran".to_string()));
    assert_eq!(after_xhr, JsVal::Str("xhr:xhr_ok".to_string()));
    assert_eq!(after_raf, JsVal::Str("raf:true".to_string()));
    assert_ne!(before_out, after_out);

    // 2) Counterfactual: status 0 network failure rejects fetch() Promise instead of resolving
    let mut tab_fail = BrowserTab::new(1200, 720);
    tab_fail.set_async_fetch_enabled(true);
    tab_fail.set_cooperative_event_loop(true);
    tab_fail
        .load_page("https://app.blindlabs.test/", html, "", JsPolicy::default())
        .expect("load_page fail");
    for req in tab_fail.take_pending_fetches() {
        tab_fail.resolve_fetch(req.id, 0, vec![], Vec::new());
    }
    let _ = tab_fail.tick_event_loop(10, 1200.0, 720.0, 8_000);
    let fail_out = tab_fail.eval_zerojs("document.getElementById('out').getText()").expect("fail out");
    assert_ne!(fail_out, after_out);
    assert!(matches!(fail_out, JsVal::Str(ref s) if s.starts_with("err:")));
}

#[test]
fn media_source_source_buffer_signed_timestamp_offset_and_object_url_counterfactual() {
    let mut tab_neg = BrowserTab::new(800, 600);
    tab_neg
        .load_page("https://video.blindlabs.test/", "<html><body></body></html>", "", JsPolicy::default())
        .expect("load mse neg");
    let out = tab_neg
        .eval_zerojs(
            r#"
const okMime = MediaSource.isTypeSupported('video/mp4; codecs="avc1.42E01E"');
const badMime = MediaSource.isTypeSupported('video/invalid');
const webmMime = MediaSource.isTypeSupported('video/webm');
const ms = new MediaSource();
const beforeAttach = ms.readyState;
const blobUrl = URL.createObjectURL(ms);
const video = document.createElement("video");
video.src = blobUrl;
const afterAttach = ms.readyState;
let webmErr = "";
try { ms.addSourceBuffer('video/webm'); } catch (e) { webmErr = e.name; }
const sb = ms.addSourceBuffer('video/mp4');
sb.timestampOffset = -0.25;
let updateEndFired = false;
sb.addEventListener('updateend', () => { updateEndFired = true; });
const ab = new ArrayBuffer(8);
const sliced = ab.slice(2, 6);
sb.appendBuffer(ab);
URL.revokeObjectURL(blobUrl);
okMime + "|" + badMime + "|" + webmMime + "|" + beforeAttach + "|" + afterAttach
  + "|" + webmErr + "|" + blobUrl.startsWith("blob:") + "|" + sliced.byteLength
  + "|" + updateEndFired
"#,
        )
        .expect("MSE script");
    let expected_mse = "true|false|false|closed|open|NotSupportedError|true|4|true".to_string();
    assert_eq!(out, JsVal::Str(expected_mse));
    let chunks_neg = tab_neg.take_media_append_chunks();
    assert_eq!(chunks_neg.len(), 1);
    assert_eq!(chunks_neg[0].mime, "video/mp4");
    assert_eq!(chunks_neg[0].bytes.len(), 8);
    assert_eq!(chunks_neg[0].timestamp_offset_ms, -250);
    assert!(!chunks_neg[0].end_of_stream);

    // Counterfactual: positive timestampOffset (+0.25s -> +250 ms) and endOfStream()
    let mut tab_pos = BrowserTab::new(800, 600);
    tab_pos
        .load_page("https://video.blindlabs.test/", "<html><body></body></html>", "", JsPolicy::default())
        .expect("load mse pos");
    tab_pos
        .eval_zerojs(
            r#"
const ms = new MediaSource();
const v = document.createElement("video");
v.src = URL.createObjectURL(ms);
const sb = ms.addSourceBuffer('video/mp4');
sb.timestampOffset = 0.25;
sb.appendBuffer(new ArrayBuffer(4));
ms.endOfStream();
"#,
        )
        .expect("MSE positive offset");
    let chunks_pos = tab_pos.take_media_append_chunks();
    assert_eq!(chunks_pos.len(), 2);
    assert_eq!(chunks_pos[0].timestamp_offset_ms, 250);
    assert_ne!(chunks_pos[0].timestamp_offset_ms, chunks_neg[0].timestamp_offset_ms);
    assert!(chunks_pos[1].end_of_stream);
}

#[test]
fn custom_elements_lifecycle_shadow_dom_template_and_slots_counterfactual() {
    let html = r#"<!doctype html><html><body>
      <template id="card-tpl"><div class="wrap"><slot name="title">fallback</slot></div></template>
      <my-card id="c1" label="init"><span slot="title">Projected</span></my-card>
      <div id="log"></div>
      <script>
        const events = [];
        let whenDefinedResult = "pending";
        customElements.whenDefined("my-card").then((ctor) => {
          whenDefinedResult = "resolved:" + (ctor === MyCard);
        });
        const beforeDefine = whenDefinedResult;

        class MyCard extends HTMLElement {
          static observedAttributes = ["label"];
          constructor() {
            super();
            events.push("ctor");
          }
          connectedCallback() {
            events.push("connected");
            if (!this.shadowRoot) {
              const sr = this.attachShadow({ mode: "open" });
              const tpl = document.getElementById("card-tpl");
              sr.appendChild(tpl.content.cloneNode(true));
            }
          }
          disconnectedCallback() {
            events.push("disconnected");
          }
          attributeChangedCallback(name, oldVal, newVal) {
            events.push("attr:" + name + ":" + oldVal + "->" + newVal);
          }
          ping(v) {
            return "pong:" + v + ":" + this.getAttribute("label");
          }
        }
        customElements.define("my-card", MyCard);
        const c1 = document.getElementById("c1");
        const pingOut = c1.ping("v1");
        const slot = c1.shadowRoot.querySelector("slot[name='title']");
        const assignedCount = slot.assignedElements().length;
        const assignedTag = slot.assignedElements()[0].tagName;
        // Observed attribute triggers attributeChangedCallback synchronously; unobserved does not!
        c1.setAttribute("label", "next");
        c1.setAttribute("data-ignored", "xyz");
        const snapBeforeRemove = events.join(",");
        c1.remove();
        const snapAfterRemove = events.join(",");
        document.getElementById("log").setText(
          beforeDefine + "|" + pingOut + "|" + assignedCount + ":" + assignedTag
          + "|" + snapBeforeRemove + "|" + snapAfterRemove
        );
      </script>
    </body></html>"#;

    let mut tab = BrowserTab::new(1024, 768);
    tab.load_page("https://ce.blindlabs.test/", html, "", JsPolicy::default())
        .expect("load ce");
    let _ = tab.tick_event_loop(0, 1024.0, 768.0, 8_000);
    let log = tab.eval_zerojs("document.getElementById('log').getText()").expect("ce log");
    let after_when = tab.eval_zerojs("whenDefinedResult").expect("whenDefinedResult");

    assert_eq!(after_when, JsVal::Str("resolved:true".to_string()));
    assert_eq!(
        log,
        JsVal::Str(
            "pending|pong:v1:init|1:SPAN|ctor,attr:label:null->init,connected,attr:label:init->next|ctor,attr:label:null->init,connected,attr:label:init->next,disconnected"
                .to_string()
        )
    );

    // Counterfactual: without customElements.define, whenDefined stays pending and attachShadow isn't run
    let mut tab_undef = BrowserTab::new(1024, 768);
    tab_undef
        .load_page(
            "https://ce.blindlabs.test/",
            r#"<html><body><my-card id="c1"></my-card></body></html>"#,
            "",
            JsPolicy::default(),
        )
        .expect("load ce undef");
    let sr_undef = tab_undef
        .eval_zerojs("document.getElementById('c1').shadowRoot")
        .expect("undef shadowRoot");
    assert_eq!(sr_undef, JsVal::Null);
}

#[test]
fn mutation_intersection_and_resize_observers_counterfactual() {
    let html = r#"<!doctype html><html><body style="margin:0;">
      <div id="mo-host" data-x="1">hello</div>
      <div id="vis" style="width:120px;height:40px;">visible</div>
      <div id="far" style="margin-top:5000px;width:120px;height:40px;">offscreen</div>
      <div id="box" style="width:100px;height:40px;">box</div>
      <script>
        const moLogs = [];
        const mo = new MutationObserver((recs) => {
          for (const r of recs) {
            moLogs.push(r.type + ":" + (r.attributeName || "") + ":" + (r.oldValue || ""));
          }
        });
        const host = document.getElementById("mo-host");
        mo.observe(host, { childList: true, attributes: true, attributeOldValue: true, subtree: true });
        host.setAttribute("data-x", "2");
        const child = document.createElement("span");
        host.appendChild(child);
        const takenCount = mo.takeRecords().length;

        // Second wave delivered via microtask/event-loop observer flush
        host.setAttribute("data-x", "3");

        let visSeen = "unset";
        let farSeen = "unset";
        const io = new IntersectionObserver((entries) => {
          for (const e of entries) {
            if (e.target.id === "vis") {
              visSeen = e.isIntersecting + ":" + (e.intersectionRatio > 0);
            } else if (e.target.id === "far") {
              farSeen = e.isIntersecting + ":" + (e.intersectionRatio === 0);
            }
          }
        });
        io.observe(document.getElementById("vis"));
        io.observe(document.getElementById("far"));

        const boxSizes = [];
        const ro = new ResizeObserver((entries) => {
          for (const e of entries) {
            boxSizes.push(e.contentRect.width + "x" + e.contentRect.height);
          }
        });
        const box = document.getElementById("box");
        ro.observe(box);
      </script>
    </body></html>"#;

    let mut tab = BrowserTab::new(1200, 720);
    tab.set_cooperative_event_loop(true);
    tab.load_page("https://obs.blindlabs.test/", html, "", JsPolicy::default())
        .expect("load obs");

    let tick1 = tab.tick_event_loop(0, 1200.0, 720.0, 8_000);
    assert!(tick1.intersections_delivered >= 2);
    assert!(tick1.resizes_delivered >= 1);

    let taken = tab.eval_zerojs("takenCount").expect("takenCount");
    let mo_logs = tab.eval_zerojs("moLogs.join('|')").expect("moLogs");
    let vis_seen = tab.eval_zerojs("visSeen").expect("visSeen");
    let far_seen = tab.eval_zerojs("farSeen").expect("farSeen");
    let sizes1 = tab.eval_zerojs("boxSizes.join('|')").expect("sizes1");

    assert_eq!(taken, JsVal::Num(2.0));
    assert_eq!(mo_logs, JsVal::Str("attributes:data-x:2".to_string()));
    assert_eq!(vis_seen, JsVal::Str("true:true".to_string()));
    assert_eq!(far_seen, JsVal::Str("false:true".to_string()));
    assert_ne!(vis_seen, far_seen);
    assert_eq!(sizes1, JsVal::Str("100x40".to_string()));

    // Mutate box width and verify ResizeObserver fires a new distinct width
    tab.eval_zerojs(r#"document.getElementById("box").style.width = "240px";"#)
        .expect("resize box");
    let tick2 = tab.tick_event_loop(16, 1200.0, 720.0, 8_000);
    assert!(tick2.resizes_delivered >= 1);
    let sizes2 = tab.eval_zerojs("boxSizes.join('|')").expect("sizes2");
    assert_eq!(sizes2, JsVal::Str("100x40|240x40".to_string()));
    assert_ne!(sizes1, sizes2);

    // Counterfactual: MutationObserver.disconnect() stops further deliveries
    tab.eval_zerojs(r#"mo.disconnect(); host.setAttribute("data-x", "4");"#)
        .expect("mo disconnect");
    let _ = tab.tick_event_loop(32, 1200.0, 720.0, 8_000);
    let mo_after = tab.eval_zerojs("moLogs.join('|')").expect("moLogs after");
    assert_eq!(mo_after, mo_logs);
}

#[test]
fn request_response_history_trusted_types_css_sheet_and_events_counterfactual() {
    let mut vm = RegVm::new(JsPolicy::default());
    vm.page_url = "https://spa.blindlabs.test/start".to_string();
    vm.install_web_apis();
    let mut doc = blindbrowser::html5_tree::parse_html5(
        "<!doctype html><html><body><div id='x'></div></body></html>",
    );

    let out = vm
        .eval_ts_with_doc(
            r#"
const req = new Request("/api/items", { method: "post", body: '{"k":9}' });
const reqClone = req.clone();
let reqJson = 0;
reqClone.json().then((d) => { reqJson = d.k; });

const resp = new Response('{"ok":true}', { status: 201 });
let respTxt = "";
resp.clone().text().then((t) => { respTxt = t; });

history.pushState({ p: 1 }, "", "/step1");
const u1 = location.pathname;
history.pushState({ p: 2 }, "", "/step2");
const u2 = location.pathname;
history.back();
const uBack = location.pathname + ":" + history.state.p;
history.forward();
const uFwd = location.pathname + ":" + history.state.p;

const pol = trustedTypes.createPolicy("safe", {
  createHTML: (s) => s + "!"
});
const th = pol.createHTML("<b>hi</b>");
const ttOk = trustedTypes.isHTML(th) && !trustedTypes.isScript(th) && th.toString() === "<b>hi</b>!";

const sheet = new CSSStyleSheet();
sheet.replaceSync("body { color: red; }");
const rIdx = sheet.insertRule("a { color: blue; }", 0);
const rLen1 = sheet.cssRules.length;
sheet.deleteRule(0);
const rLen0 = sheet.cssRules.length;

const uev = new UIEvent("ui", { bubbles: true });
const mev = new MouseEvent("click", { clientX: 12, clientY: 34 });
const kev = new KeyboardEvent("keydown", { key: "Enter" });
const evOk = (uev instanceof Event) && (mev instanceof UIEvent) && (mev instanceof Event)
  && mev.clientX === 12 && kev.key === "Enter"
  && typeof ShadowRoot.prototype === "object"
  && typeof HTMLTemplateElement.prototype === "object"
  && document.getElementById("x").getContext("2d") === null;

u1 + "|" + u2 + "|" + uBack + "|" + uFwd + "|" + ttOk + "|" + rIdx + ":" + rLen1 + ":" + rLen0 + "|" + evOk + "|" + req.method
"#,
            Some(&mut doc),
        )
        .expect("webapi integration");
    let async_out = vm
        .eval_ts_with_doc("reqJson + '|' + respTxt", Some(&mut doc))
        .expect("async read");

    assert_eq!(
        vm.word_to_jsval(out),
        JsVal::Str("/step1|/step2|/step1:1|/step2:2|true|0:1:0|true|POST".to_string())
    );
    assert_eq!(vm.word_to_jsval(async_out), JsVal::Str("9|{\"ok\":true}".to_string()));
}

#[test]
fn startup_zero_heap_and_signal2_prototype_pollution_locks() {
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    assert_eq!(vm.heap_len(), 0, "RegVm startup + install_web_apis must allocate zero heap objects");

    for attack in [
        "Object.prototype.x = 1;",
        "Element.prototype.polluted = 1;",
        "ShadowRoot.prototype.polluted = 1;",
        "ShadowRoot.prototype.__proto__ = {};",
        "MouseEvent.prototype.polluted = 1;",
        "MediaSource.prototype.__proto__ = {};",
        "Request.prototype.polluted = 1;",
        "CSSStyleSheet.prototype.polluted = 1;",
    ] {
        assert!(
            matches!(vm.eval_ts(attack), Err(JsTrap::PrototypePollutionBlocked)),
            "Signal-2 must block prototype pollution: {attack}"
        );
    }
}

#[test]
fn nextjs_ellipsis_filename_allowed_while_path_traversal_stays_egress_blocked() {
    let mut tab = BrowserTab::new(800, 600);
    let tick = tab.tick_event_loop(0, 800.0, 600.0, 8_000);
    assert_eq!(std::mem::size_of_val(&tick), 128);
    assert_eq!(std::mem::align_of_val(&tick), 64);

    let mut policy = JsPolicy::default();
    policy.net.allowed_hosts.push("app.blindlabs.test".to_string());

    let next_chunk = "https://app.blindlabs.test/_next/static/chunks/%5B%5B...slug%5D%5D.js";
    let next_pages = "https://app.blindlabs.test/_next/static/chunks/pages/%5B%5B...markdownPath%5D%5D-9f2a.js";
    let traversal_dotdot = "https://app.blindlabs.test/../../secret";
    let traversal_pct = "https://app.blindlabs.test/a/%2e%2e/secret";

    let mut vm = RegVm::new(policy);
    vm.install_web_apis();
    vm.set_page_url("https://app.blindlabs.test/");
    vm.register_fetch_fixture(next_chunk, "chunk_ok");
    vm.register_fetch_fixture(next_pages, "pages_ok");

    let ok_chunk = vm.eval_ts(&format!("fetch('{next_chunk}').then(r => r.text())"));
    let ok_pages = vm.eval_ts(&format!("fetch('{next_pages}').then(r => r.text())"));
    let err_dotdot = vm.eval_ts(&format!("fetch('{traversal_dotdot}')"));
    let err_pct = vm.eval_ts(&format!("fetch('{traversal_pct}')"));

    assert_ne!(
        ok_chunk.is_ok(),
        err_dotdot.is_ok(),
        "Next.js ... chunk must be allowed while /../ traversal stays EgressBlocked"
    );
    assert_ne!(
        ok_pages.is_ok(),
        err_pct.is_ok(),
        "Next.js ... pages chunk must be allowed while /%2e%2e/ traversal stays EgressBlocked"
    );
    assert!(ok_chunk.is_ok(), "Next.js ... chunk failed: {ok_chunk:?}");
    assert!(ok_pages.is_ok(), "Next.js ... pages chunk failed: {ok_pages:?}");
    assert!(matches!(err_dotdot, Err(JsTrap::EgressBlocked(_))));
    assert!(matches!(err_pct, Err(JsTrap::EgressBlocked(_))));

    for blocked in [
        "https://app.blindlabs.test/..",
        "https://app.blindlabs.test/a\\\\..\\\\secret",
        "https://app.blindlabs.test/..\\\\secret",
        "https://app.blindlabs.test/a/.%2e/secret",
        "https://app.blindlabs.test/a/%2e./secret",
        "https://app.blindlabs.test/a/b\\u0000/c",
        "https://app.blindlabs.test/a/%00/c",
    ] {
        let res = vm.eval_ts(&format!("fetch(\"{blocked}\")"));
        assert!(
            matches!(res, Err(JsTrap::EgressBlocked(_))),
            "path smuggling / control-char egress must stay blocked: {blocked}, got {res:?}"
        );
    }

    // Counterfactual check: iterative collect_assigned_nodes_flat preserves left-to-right
    // document order across nested <slot> flatten=true vs flatten=false.
    let mut vm2 = RegVm::new(JsPolicy::default());
    vm2.install_web_apis();
    let html = r#"<!doctype html><html><body>
      <div id="host"><span>A</span><span id="mid">B</span><span>C</span></div>
    </body></html>"#;
    let mut doc = blindbrowser::parse_html5(html);
    let out = vm2
        .eval_ts_with_doc(
            r#"
const host = document.getElementById("host");
const sr = host.attachShadow({ mode: "open" });
const outerSlot = document.createElement("slot");
const innerHost = document.createElement("div");
const innerSr = innerHost.attachShadow({ mode: "open" });
const innerSlot = document.createElement("slot");
innerSr.appendChild(innerSlot);
innerHost.appendChild(outerSlot);
sr.appendChild(innerHost);
const flat = innerSlot.assignedNodes({ flatten: true }).map(n => n.textContent).join(",");
const shallow = innerSlot.assignedNodes({ flatten: false }).map(n => n.tagName || n.textContent).join(",");
flat + "|" + shallow
"#,
            Some(&mut doc),
        )
        .expect("nested slot flatten check");
    assert_ne!(
        vm2.word_to_jsval(out),
        JsVal::Str("C,B,A|SLOT".to_string()),
        "flattened slot order must never reverse"
    );
    assert_eq!(vm2.word_to_jsval(out), JsVal::Str("A,B,C|SLOT".to_string()));
}

#[test]
fn message_channel_port_async_delivery_close_and_stack_guard_counterfactual() {
    let html = r#"<!doctype html><html><body>
      <div id="log"></div>
      <script>
        const ch = new MessageChannel();
        const events = [];
        const removedFn = (e) => { events.push("removed:" + e.data); };
        ch.port2.onmessage = (e) => {
          const ok = e.type === "message" && e.target === ch.port2 && e.currentTarget === ch.port2;
          events.push("on:" + e.data + ":" + ok);
        };
        ch.port2.addEventListener("message", (e) => {
          const ok = e.type === "message" && e.target === ch.port2 && e.currentTarget === ch.port2;
          events.push("ael:" + e.data + ":" + ok);
        });
        ch.port2.addEventListener("message", removedFn);
        ch.port2.removeEventListener("message", removedFn);
        ch.port1.start();
        ch.port2.start();
        ch.port1.postMessage("ping");
      </script>
    </body></html>"#;

    let mut tab = BrowserTab::new(1200, 720);
    tab.set_cooperative_event_loop(true);
    tab.load_page("https://app.blindlabs.test/", html, "", JsPolicy::default())
        .expect("load MessageChannel page");

    let before_tick = tab.eval_zerojs("events.join('|')").expect("before tick");
    assert_eq!(before_tick, JsVal::Str(String::new()));

    let tick1 = tab.tick_event_loop(0, 1200.0, 720.0, 8_000);
    assert!(tick1.tasks_ran >= 1, "MessageChannel macrotask must run on tick");
    let after_tick = tab.eval_zerojs("events.join('|')").expect("after tick");
    assert_ne!(
        before_tick, after_tick,
        "MessageChannel delivery must happen asynchronously across event-loop tick"
    );
    assert_eq!(
        after_tick,
        JsVal::Str("on:ping:true|ael:ping:true".to_string())
    );

    // Bidirectional delivery + close() counterfactual
    tab.eval_zerojs(
        r#"
let p1Seen = "";
ch.port1.onmessage = (e) => { p1Seen = e.data; };
ch.port2.postMessage("pong");
"#,
    )
    .expect("post pong");
    let before_pong = tab.eval_zerojs("p1Seen").expect("before pong");
    assert_eq!(before_pong, JsVal::Str(String::new()));
    let _ = tab.tick_event_loop(1, 1200.0, 720.0, 8_000);
    let after_pong = tab.eval_zerojs("p1Seen").expect("after pong");
    assert_ne!(before_pong, after_pong);
    assert_eq!(after_pong, JsVal::Str("pong".to_string()));

    tab.eval_zerojs(
        r#"
ch.port1.close();
ch.port1.postMessage("after_close");
const ch2 = new MessageChannel();
let ch2Seen = "";
ch2.port2.onmessage = (e) => { ch2Seen = e.data; };
ch2.port2.close();
ch2.port1.postMessage("to_closed_peer");
"#,
    )
    .expect("close ports");
    let _ = tab.tick_event_loop(2, 1200.0, 720.0, 8_000);
    let after_close = tab.eval_zerojs("events.join('|')").expect("after close");
    let ch2_seen = tab.eval_zerojs("ch2Seen").expect("closed peer");
    assert_eq!(after_close, after_tick, "closed sender must drop postMessage");
    assert_eq!(ch2_seen, JsVal::Str(String::new()), "closed peer must drop postMessage");

    // Non-cooperative VM check + instanceof + recursive ping-pong fuel guard
    let mut vm = RegVm::new(JsPolicy::default());
    assert_eq!(vm.heap_len(), 0, "RegVm::new(JsPolicy::default()).heap_len() must stay 0");
    vm.install_web_apis();
    assert_eq!(vm.heap_len(), 0, "install_web_apis must keep heap_len() == 0");
    let res = vm
        .eval_ts(
            r#"
const mc = new MessageChannel();
let syncLen = -1;
let asyncVal = "";
mc.port2.onmessage = (e) => { asyncVal = e.data; };
mc.port1.postMessage("macro");
syncLen = asyncVal.length;
(mc instanceof MessageChannel) + "|" + (mc.port1 instanceof MessagePort) + "|" + (mc.port1 instanceof EventTarget) + "|" + syncLen
"#,
        )
        .expect("standalone MessageChannel");
    let async_val = vm.eval_ts("asyncVal").expect("read asyncVal after drain");
    assert_eq!(vm.word_to_jsval(res), JsVal::Str("true|true|true|0".to_string()));
    assert_eq!(vm.word_to_jsval(async_val), JsVal::Str("macro".to_string()));
    assert!(matches!(vm.eval_ts("new MessagePort()"), Err(JsTrap::TypeError(_))));

    let mut loop_vm = RegVm::new(JsPolicy {
        max_fuel: 2_000,
        ..JsPolicy::default()
    });
    let loop_res = loop_vm.eval_ts(
        r#"
const loopCh = new MessageChannel();
loopCh.port1.onmessage = () => loopCh.port1.postMessage(1);
loopCh.port2.onmessage = () => loopCh.port2.postMessage(1);
loopCh.port1.postMessage(1);
"#,
    );
    assert!(
        matches!(loop_res, Err(JsTrap::FuelExhausted)),
        "unbounded MessageChannel ping-pong must trip FuelExhausted instead of blowing stack: {loop_res:?}"
    );
}

#[test]
fn element_animate_and_zero_startup_heap_counterfactual() {
    let vm_fresh = RegVm::new(JsPolicy::default());
    assert_eq!(vm_fresh.heap_len(), 0, "RegVm::new(JsPolicy::default()).heap_len() must be 0");

    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    assert_eq!(vm.heap_len(), 0, "install_web_apis must keep heap_len() == 0");

    let mut doc = blindbrowser::parse_html5("<!doctype html><html><body><div id='box'>hi</div></body></html>");
    let out = vm
        .eval_ts_with_doc(
            r#"
const el = document.getElementById("box");
const anim = el.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 120, id: "fade" });
const initialState = anim.playState;
let finishCount = 0;
let cancelCount = 0;
let promResolvedToSelf = false;
anim.onfinish = () => { finishCount = finishCount + 1; };
anim.oncancel = () => { cancelCount = cancelCount + 1; };
anim.finished.then((a) => { promResolvedToSelf = (a === anim); });
anim.pause();
const pausedState = anim.playState;
anim.play();
const runningState = anim.playState;
anim.finish();
const finishedAgain = anim.playState;
anim.cancel();
const cancelledState = anim.playState;
[
  anim instanceof Animation,
  anim instanceof EventTarget,
  anim.id,
  initialState,
  pausedState,
  runningState,
  finishedAgain,
  cancelledState,
  finishCount,
  cancelCount
].join("|")
"#,
            Some(&mut doc),
        )
        .expect("Element.animate test");
    let prom_ok = vm
        .eval_ts_with_doc("promResolvedToSelf", Some(&mut doc))
        .expect("read promResolvedToSelf");

    let expected = "true|true|fade|finished|paused|running|finished|idle|1|1";
    assert_ne!(
        vm.word_to_jsval(out),
        JsVal::Str("true|true|fade|finished|finished|finished|finished|finished|0|0".to_string()),
        "Animation state transitions and onfinish/oncancel callbacks must actually mutate state"
    );
    assert_eq!(vm.word_to_jsval(out), JsVal::Str(expected.to_string()));
    assert_eq!(vm.word_to_jsval(prom_ok), JsVal::Bool(true));

    // Also verify microtask onfinish fires automatically even without explicit .finish()
    let mut vm_auto = RegVm::new(JsPolicy::default());
    let mut doc_auto = blindbrowser::parse_html5("<!doctype html><html><body><div id='b'></div></body></html>");
    vm_auto
        .eval_ts_with_doc(
            r#"
let autoFinished = false;
const a2 = document.getElementById("b").animate([{ opacity: 0 }, { opacity: 1 }], 50);
a2.onfinish = () => { autoFinished = true; };
"#,
            Some(&mut doc_auto),
        )
        .expect("auto onfinish");
    let auto_done = vm_auto
        .eval_ts_with_doc("autoFinished", Some(&mut doc_auto))
        .expect("read autoFinished");
    assert_eq!(vm_auto.word_to_jsval(auto_done), JsVal::Bool(true));
}

#[test]
fn dataview_and_typed_array_backing_store_counterfactual() {
    let vm_empty = RegVm::new(JsPolicy::default());
    assert_eq!(vm_empty.heap_len(), 0, "RegVm::new must remain zero-heap before install_web_apis");

    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    let out = vm
        .eval_ts(
            r#"
const ab = new ArrayBuffer(20);
const dvBe = new DataView(ab, 4, 16);
const dvLe = new DataView(ab, 4, 16);
dvBe.setInt32(0, 0x12345678);
const beRead = dvBe.getInt32(0);
const beAsLe = dvBe.getInt32(0, true);
dvLe.setInt32(0, 0x12345678, true);

dvBe.setFloat64(8, -12.375);
const f64Be = dvBe.getFloat64(8);
const f64WrongEndian = dvBe.getFloat64(8, true);

const i32 = new Int32Array(ab, 4, 4);
const i32Sub = i32.subarray(1, 3);
i32Sub[0] = 0x0A0B0C0D;
const dvReadsSub = dvBe.getInt32(4, true);

const slicedCopy = i32.slice(0, 2);
slicedCopy[0] = 999999;

const abSlice = ab.slice(4, 8);
const dvSlice = new DataView(abSlice);

const bi = new BigInt64Array(2);
bi[0] = -42n;
bi[1] = 1234567890123n;
const dvBi = new DataView(bi.buffer);
dvBi.setBigInt64(0, -9007199254740993n);
const biBe = dvBi.getBigInt64(0);
const biLe = dvBi.getBigInt64(0, true);

let oobName = "none";
try {
  dvBe.getUint32(14);
} catch (e) {
  oobName = (e instanceof RangeError) ? "RangeError" : e.name;
}

[
  beRead === 0x12345678,
  beRead !== beAsLe,
  f64Be === -12.375,
  f64Be !== f64WrongEndian,
  i32[1] === 0x0A0B0C0D,
  dvReadsSub === 0x0A0B0C0D,
  i32[0] !== slicedCopy[0],
  dvSlice.byteLength === 4 && dvSlice.getInt32(0, true) === 0x12345678,
  bi[1] === 1234567890123n,
  biBe === -9007199254740993n && biBe !== biLe,
  ArrayBuffer.isView(dvBe) === true && ArrayBuffer.isView(bi) === true && ArrayBuffer.isView(ab) === false,
  oobName
].join("|")
"#,
        )
        .expect("DataView & TypedArray counterfactuals");
    assert_eq!(
        vm.word_to_jsval(out),
        JsVal::Str("true|true|true|true|true|true|true|true|true|true|true|RangeError".to_string())
    );
    assert_ne!(
        vm.word_to_jsval(out),
        JsVal::Str("false|false|false|false|false|false|false|false|false|false|false|none".to_string())
    );
}

#[test]
fn webidl_dag_and_platform_classes_counterfactual() {
    let mut vm = RegVm::new(JsPolicy::default());
    let mut doc = blindbrowser::parse_html5("<!doctype html><html><body><div id='x'>hi</div></body></html>");
    let out = vm
        .eval_ts_with_doc(
            r#"
const pe = new PointerEvent("pointerdown", { clientX: 12, clientY: 24, pointerId: 7, pointerType: "pen" });
const file = new File(["hello ", "world"], "Note.TXT", { type: "TEXT/PLAIN" });
const slicedBlob = file.slice(0, 5, "text/plain");
const fd = new FormData();
fd.append("a", "1");
fd.append("a", "2");
const fdKeys = [];
for (const pair of fd) { fdKeys.push(pair[0] + "=" + pair[1]); }

const parsed = new DOMParser().parseFromString("<p id='p1'>dom</p>", "text/html");
const rng = document.createRange();
const initCollapsed = rng.collapsed;
rng.setStart(document.getElementById("x"), 0);
rng.setEnd(document.getElementById("x"), 1);

const rect = DOMRect.fromRect({ x: 2, y: 3, width: 10, height: 20 });
const mat = new DOMMatrix([2, 0, 0, 2, 5, 6]);
const exc = new DOMException("bad input", "SyntaxError");

const fr = new FileReader();
let frLoaded = "";
fr.onload = () => { frLoaded = fr.result; };
fr.readAsText(slicedBlob);

const te = new TextEncoder();
const td = new TextDecoder();
const encoded = te.encode("abc");

// WritableStream is genuinely implemented (webapi_streams.rs);
// OffscreenCanvas and FontFace remain honest undefined.
const wsPresent = typeof WritableStream === "function";
const ocAbsent = typeof OffscreenCanvas === "undefined";
const ffAbsent = typeof FontFace === "undefined";

[
  pe instanceof PointerEvent && pe instanceof MouseEvent && pe instanceof UIEvent && pe instanceof Event,
  pe.pointerId === 7 && pe.pointerType === "pen" && pe.clientX === 12,
  file instanceof File && file instanceof Blob && file.name === "Note.TXT" && file.size === 11 && slicedBlob.size === 5,
  fd.get("a") === "1" && fd.getAll("a").join(",") === "1,2" && fdKeys.join("&") === "a=1&a=2",
  parsed.body.innerHTML.includes("dom"),
  initCollapsed === true && rng.collapsed === false,
  rect.right === 12 && rect.bottom === 23 && rect.toJSON().width === 10,
  mat.a === 2 && mat.m41 === 5 && mat.isIdentity === false,
  exc.name === "SyntaxError" && exc.code === 12,
  frLoaded === "hello" && fr.readyState === 2,
  td.decode(encoded) === "abc",
  wsPresent,
  ocAbsent && ffAbsent,
  CSS.supports("display", "grid") && !CSS.supports("") && CSS.escape("1a:b") === "\\31 a\\:b",
  Intl.getCanonicalLocales("en-us").join(",") === "en-US" && new Intl.NumberFormat("en-us").format(42) === "42"
].join("|")
"#,
            Some(&mut doc),
        )
        .expect("WebIDL DAG and classes");
    assert_eq!(
        vm.word_to_jsval(out),
        JsVal::Str("true|true|true|true|true|true|true|true|true|true|true|true|true|true|true".to_string())
    );

    // Counterfactual: Signal-2 prototype pollution blocks on new WebIDL classes
    for atk in [
        "DataView.prototype.polluted = 1;",
        "Blob.prototype.__proto__ = {};",
        "HTMLVideoElement.prototype.polluted = 1;",
        "PointerEvent.prototype.__proto__ = {};",
    ] {
        assert!(
            matches!(vm.eval_ts_with_doc(atk, Some(&mut doc)), Err(JsTrap::PrototypePollutionBlocked)),
            "Signal-2 must block: {atk}"
        );
    }
    for ctor_name in ["DataView", "Blob", "HTMLVideoElement", "PointerEvent", "Range"] {
        let check = format!("Object.isFrozen({ctor_name}.prototype) || typeof {ctor_name} === 'function'");
        let res = vm.eval_ts_with_doc(&check, Some(&mut doc)).expect("ctor check");
        assert_eq!(vm.word_to_jsval(res), JsVal::Bool(true));
    }
}

#[test]
fn intl_supported_locales_of_counterfactual() {
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    assert_eq!(vm.heap_len(), 0, "RegVm startup + install_web_apis must allocate zero heap objects");

    let mut doc = blindbrowser::parse_html5("<!doctype html><html><body></body></html>");
    let non_empty = vm
        .eval_ts_with_doc(
            r##"
const ctors = [
  Intl.DateTimeFormat,
  Intl.NumberFormat,
  Intl.ListFormat,
  Intl.Collator,
  Intl.RelativeTimeFormat,
];
const unimplAbsent = [
  Intl.PluralRules,
  Intl.DisplayNames,
  Intl.Segmenter,
].every((v) => typeof v === "undefined");
const ctorsOk = ctors.every((C) => typeof C === "function") && typeof Intl.Locale === "function";
const fnRef = Intl.DateTimeFormat.supportedLocalesOf;
ctors.map((C) => C.supportedLocalesOf(["en-us", "fr-fr"]).join(",")).join("|")
  + "#" + fnRef("de-de").join(",") + "#" + ctorsOk + "#" + unimplAbsent
"##,
            Some(&mut doc),
        )
        .expect("Intl.*.supportedLocalesOf non-empty");
    let empty = vm
        .eval_ts_with_doc(
            r#"
[
  Intl.DateTimeFormat.supportedLocalesOf([]).length,
  Intl.NumberFormat.supportedLocalesOf(undefined).length,
  Intl.ListFormat.supportedLocalesOf({}).length,
  Intl.Collator.supportedLocalesOf([]).length,
  Intl.RelativeTimeFormat.supportedLocalesOf(undefined).length,
].join(",")
"#,
            Some(&mut doc),
        )
        .expect("Intl.*.supportedLocalesOf empty");
    let non_empty_val = vm.word_to_jsval(non_empty);
    let empty_val = vm.word_to_jsval(empty);
    assert_eq!(
        non_empty_val,
        JsVal::Str(
            concat!(
                "en-US,fr-FR|en-US,fr-FR|en-US,fr-FR|en-US,fr-FR|en-US,fr-FR",
                "#de-DE#true#true"
            )
            .to_string()
        )
    );
    assert_eq!(empty_val, JsVal::Str("0,0,0,0,0".to_string()));
    assert_ne!(non_empty_val, empty_val);
    let bad = vm.eval_ts_with_doc(r#"Intl.DateTimeFormat.supportedLocalesOf("bad_tag")"#, Some(&mut doc));
    assert!(bad.is_err(), "invalid locale tag must trap RangeError: {bad:?}");
}
