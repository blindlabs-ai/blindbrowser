//! Coupled offline integration tests across 8 web framework runtimes:
//! 1. React + TanStack Query + ErrorBoundary (JSON hydration, timers, await, non-destructive).
//! 2. Svelte 5 (<template>.innerHTML whitespace, Node descriptors, cloneNode, XML, Intl).
//! 3. Vue 3 (Proxy reactivity, DocumentFragment patch, ChildNode methods, microtask flush).
//! 4. Lit (customElements, open ShadowRoot, importNode, adoptedStyleSheets, querySelector).
//! 5. Solid (cloneNode comment anchors, CharacterData element siblings, reactive text).
//! 6. Angular / WebComponents (Babel Reflect.construct, ce stack, NotSupportedError, internals).
//! 7. Polymer / ShadyDOM (Object.create(Node.prototype) own-slot, deep JSON, yield* traversal).
//! 8. Docs Engines (omitted </head>, legal ../_static JS, meta[name=rustdoc-vars], URLUtils).

#![forbid(unsafe_code)]

use blindbrowser::agent_dom::CanonicalHttpUrl;
use blindbrowser::{
    BrowserTab, ColorRgba, FetchHook, JsPolicy, JsTrap, JsVal, PaintCmd, RegVm,
};
use std::sync::{Arc, Mutex};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn eval_str(tab: &mut BrowserTab, js: &str) -> String {
    match tab.eval_zerojs(js).expect("eval_zerojs") {
        JsVal::Str(s) => s,
        other => format!("{other:?}"),
    }
}

fn has_paint_text(cmds: &[PaintCmd], needle: &str) -> bool {
    cmds.iter().any(|c| match c {
        PaintCmd::TextRun { text, .. } => text.contains(needle),
        _ => false,
    })
}

#[test]
fn funnel1_react_tanstack_query_error_boundary_coupled_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x5630_3032_3801_0001u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    let x2 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    assert_ne!(x1, x2);

    let run_react = |seed: u64, coop: bool, force_err: bool| -> (String, bool) {
        let mut tab = BrowserTab::new(1024, 768);
        tab.set_cooperative_event_loop(coop);
        let payload = if force_err {
            format!("{{\"seed\":{seed},\"fail\":true,\"label\":\"Bad_{seed:08x}\"}}")
        } else {
            format!("{{\"seed\":{seed},\"fail\":false,\"label\":\"React_{seed:08x}\"}}")
        };
        let html = format!(
            r#"<!doctype html><html><body>
            <div id="root">
              <section id="ssr-card">
                <h2 id="ssr-title">SSR_Header_{seed:08x}</h2>
                <span id="status-badge">pending</span>
              </section>
            </div>
            <script type="application/json" id="embeddedData">{payload}</script>
            <script>
              class QueryCache {{
                constructor() {{ this.map = new Map(); this.subs = new Set(); }}
                subscribe(fn) {{ this.subs.add(fn); return () => this.subs.delete(fn); }}
                build(key) {{
                  const h = JSON.stringify(key);
                  let q = this.map.get(h);
                  if (!q) {{
                    q = {{
                      hash: h, data: null, status: "pending", observers: [],
                      gcId: setTimeout(() => {{
                        if (!q.observers.length) this.map.delete(h);
                      }}, 300000)
                    }};
                    this.map.set(h, q);
                    this.subs.forEach((fn) => fn(q));
                  }}
                  return q;
                }}
              }}
              const cache = new QueryCache();
              let asyncSubTicks = 0;
              cache.subscribe(async () => {{
                asyncSubTicks += 1;
                await Promise.resolve(1);
              }});
              const raw = document.getElementById("embeddedData").textContent;
              const parsed = JSON.parse(raw);
              const q = cache.build(["item", parsed.seed]);
              q.data = parsed;
              q.status = "success";
              let boundaryOut = "";
              try {{
                if (parsed.fail) throw new Error("BoundaryCrash_" + parsed.seed);
                const badge = document.getElementById("status-badge");
                badge.textContent = q.data.label;
                boundaryOut = "ok:" + q.data.label;
              }} catch (err) {{
                document.getElementById("status-badge").textContent = "fallback:" + err.message;
                boundaryOut = "caught:" + err.message;
              }}
              const retained = cache.map.get(JSON.stringify(["item", parsed.seed]));
              const ssrTitle = document.getElementById("ssr-title");
              const lowerRoute = ("/App/" + parsed.label).toLocaleLowerCase();
              window.__r1 = [
                !!ssrTitle,
                ssrTitle ? ssrTitle.textContent : "gone",
                !!retained,
                cache.map.size,
                asyncSubTicks,
                boundaryOut,
                lowerRoute,
                "ISTANBUL".toLocaleLowerCase("tr")
              ].join("|");
            </script></body></html>"#
        );
        tab.load_page("https://react.blindlabs.test/app", &html, "", JsPolicy::default())
            .expect("load react funnel");
        let _ = tab.tick_event_loop(2, 1024.0, 768.0, 4_000);
        let out = eval_str(&mut tab, "window.__r1");
        let expected_needle = if force_err {
            format!("fallback:BoundaryCrash_{seed}")
        } else {
            format!("React_{seed:08x}")
        };
        let painted = has_paint_text(&tab.layout().paint_cmds, &expected_needle)
            && has_paint_text(&tab.layout().paint_cmds, &format!("SSR_Header_{seed:08x}"));
        (out, painted)
    };

    let (ok1, p1) = run_react(x1, true, false);
    let (ok2, p2) = run_react(x2, true, false);
    let (ok1_nc, _) = run_react(x1, false, false);
    let (err1, pe1) = run_react(x1, true, true);
    assert!(p1 && p2 && pe1, "hydrated and SSR text must both paint");
    assert_eq!(ok1, ok1_nc);
    assert_ne!(ok1, ok2);
    assert_ne!(ok1, err1);
    assert!(ok1.contains(&format!("true|SSR_Header_{x1:08x}|true|1|1|ok:React_{x1:08x}")));
    assert!(err1.contains(&format!("caught:BoundaryCrash_{x1}")));
}

#[test]
fn funnel2_svelte5_template_descriptors_xml_intl_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x5630_3032_3802_0002u64;
    let x1 = (splitmix64(&mut rng) % 400) + 10;
    let x2 = (splitmix64(&mut rng) % 400) + 500;
    assert_ne!(x1, x2);

    let run_svelte = |seed: u64| -> (String, bool) {
        let mut tab = BrowserTab::new(1024, 768);
        let html = format!(
            r#"<!doctype html><html><body>
            <div id="mount"></div>
            <script>
              const firstChildGet = Object.getOwnPropertyDescriptor(
                Node.prototype, "firstChild"
              ).get;
              const nextSiblingGet = Object.getOwnPropertyDescriptor(
                Node.prototype, "nextSibling"
              ).get;
              const tpl = document.createElement("template");
              tpl.innerHTML = "<div> <span>S_{seed}</span> <b>B_{seed}</b> </div>";
              const frag = tpl.content.cloneNode(true);
              const div = firstChildGet.call(frag);
              const ws0 = firstChildGet.call(div);
              const span = nextSiblingGet.call(ws0);
              const ws1 = nextSiblingGet.call(span);
              const bold = nextSiblingGet.call(ws1);
              document.getElementById("mount").appendChild(frag);
              const xmlDoc = new DOMParser().parseFromString(
                "<items><entry id='e{seed}'>Xml_{seed}</entry></items>",
                "text/xml"
              );
              const entry = xmlDoc.querySelector("entry");
              const ts = 1700000000000 + ({seed} * 86400000);
              const fmt = new Intl.DateTimeFormat("en-US", {{
                year: "numeric", month: "short", day: "2-digit", timeZone: "UTC"
              }}).format(new Date(ts));
              window.__svRes = [
                ws0.nodeType,
                ws0.data === " ",
                span.textContent,
                ws1.nodeType,
                bold.textContent,
                entry.getAttribute("id"),
                entry.textContent,
                fmt
              ].join("|");
            </script></body></html>"#
        );
        tab.load_page("https://svelte.blindlabs.test/", &html, "", JsPolicy::default())
            .expect("load svelte funnel");
        let _ = tab.tick_event_loop(1, 1024.0, 768.0, 4_000);
        let out = eval_str(&mut tab, "window.__svRes");
        let painted = has_paint_text(&tab.layout().paint_cmds, &format!("S_{seed}"));
        (out, painted)
    };

    let (r1, p1) = run_svelte(x1);
    let (r2, p2) = run_svelte(x2);
    assert!(p1 && p2, "cloned Svelte template must paint");
    assert_ne!(r1, r2);
    assert!(r1.starts_with(&format!("3|true|S_{x1}|3|B_{x1}|e{x1}|Xml_{x1}|")));
    assert!(r2.starts_with(&format!("3|true|S_{x2}|3|B_{x2}|e{x2}|Xml_{x2}|")));
}

#[test]
fn funnel3_vue3_proxy_fragment_childnode_microtask_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x5630_3032_3803_0003u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 100;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 70_000;
    assert_ne!(x1, x2);

    let run_vue = |seed: u64| -> (String, bool) {
        let mut tab = BrowserTab::new(1024, 768);
        let html = format!(
            r#"<!doctype html><html><body>
            <div id="app"><span id="slot">old</span><i id="stale">drop</i></div>
            <script>
              let activeEffect = null;
              let queued = false;
              const pending = new Set();
              const targetMap = new WeakMap();
              function track(target, key) {{
                if (!activeEffect) return;
                let depsMap = targetMap.get(target);
                if (!depsMap) {{ depsMap = new Map(); targetMap.set(target, depsMap); }}
                let dep = depsMap.get(key);
                if (!dep) {{ dep = new Set(); depsMap.set(key, dep); }}
                dep.add(activeEffect);
              }}
              function trigger(target, key) {{
                const depsMap = targetMap.get(target);
                if (!depsMap) return;
                const dep = depsMap.get(key);
                if (!dep) return;
                dep.forEach((ef) => pending.add(ef));
                if (!queued) {{
                  queued = true;
                  Promise.resolve().then(() => {{
                    queued = false;
                    const jobs = [...pending];
                    pending.clear();
                    jobs.forEach((fn) => fn());
                  }});
                }}
              }}
              const state = new Proxy({{ label: "init", count: 0 }}, {{
                get(t, k) {{ track(t, k); return t[k]; }},
                set(t, k, v) {{ t[k] = v; trigger(t, k); return true; }}
              }});
              let renders = 0;
              function renderEffect() {{
                renders += 1;
                const app = document.getElementById("app");
                const frag = document.createDocumentFragment();
                const head = document.createElement("strong");
                head.textContent = state.label + ":" + state.count;
                frag.appendChild(head);
                const slot = document.getElementById("slot");
                if (slot) {{
                  slot.before("[");
                  slot.after("]");
                  slot.replaceWith(frag);
                }}
                const stale = document.getElementById("stale");
                if (stale) stale.remove();
                const box = app.querySelector("strong");
                if (box) box.textContent = state.label + ":" + state.count;
              }}
              activeEffect = renderEffect;
              renderEffect();
              activeEffect = null;
              state.label = "Vue_{seed}";
              state.count = {seed};
              window.__vuePre = document.getElementById("app").textContent + "|r=" + renders;
            </script></body></html>"#
        );
        tab.load_page("https://vue.blindlabs.test/", &html, "", JsPolicy::default())
            .expect("load vue funnel");
        let pre = eval_str(&mut tab, "window.__vuePre");
        let _ = tab.tick_event_loop(2, 1024.0, 768.0, 4_000);
        let post = eval_str(
            &mut tab,
            "document.getElementById('app').textContent + '|r=' + renders",
        );
        let painted = has_paint_text(&tab.layout().paint_cmds, &format!("Vue_{seed}:{seed}"));
        (format!("{pre}->{post}"), painted)
    };

    let (v1, p1) = run_vue(x1);
    let (v2, p2) = run_vue(x2);
    assert!(p1 && p2, "Vue post-microtask patch must paint");
    assert_eq!(v1, format!("[init:0]|r=1->[Vue_{x1}:{x1}]|r=2"));
    assert_eq!(v2, format!("[init:0]|r=1->[Vue_{x2}:{x2}]|r=2"));
    assert_ne!(v1, v2);
}

#[test]
fn funnel4_lit_shadow_importnode_adopted_stylesheets_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x5630_3032_3804_0004u64;
    let x1 = (splitmix64(&mut rng) & 0xFF).max(10);
    let x2 = (splitmix64(&mut rng) & 0xFF).max(10) ^ 0x42;
    assert_ne!(x1, x2);

    let run_lit = |seed: u64| -> (String, Option<ColorRgba>, Option<ColorRgba>) {
        let mut tab = BrowserTab::new(1024, 768);
        let html = format!(
            r#"<!doctype html><html><body>
            <style>.msg {{ color: rgb(1, 1, 1); }}</style>
            <p id="light-msg" class="msg">Light_{seed}</p>
            <template id="lit-tpl"><p class="msg">Tpl</p></template>
            <lit-badge id="lb" label="Lit_{seed}"></lit-badge>
            <script>
              class LitBadge extends HTMLElement {{
                connectedCallback() {{
                  const sr = this.attachShadow({{ mode: "open" }});
                  const tpl = document.getElementById("lit-tpl");
                  sr.appendChild(document.importNode(tpl.content, true));
                  const sheet = new CSSStyleSheet();
                  sheet.replaceSync(".msg {{ color: rgb({seed}, 12, 34); padding: 6px; }}");
                  sr.adoptedStyleSheets = [sheet];
                  const msg = sr.querySelector(".msg");
                  msg.textContent = this.getAttribute("label");
                }}
              }}
              customElements.define("lit-badge", LitBadge);
              const lb = document.getElementById("lb");
              const srMsg = lb.shadowRoot.querySelector(".msg");
              window.__litRes = [
                lb.shadowRoot.adoptedStyleSheets.length,
                srMsg ? srMsg.textContent : "none",
                document.getElementById("light-msg").textContent,
                document.querySelector(".msg").id
              ].join("|");
            </script></body></html>"#
        );
        tab.load_page("https://lit.blindlabs.test/", &html, "", JsPolicy::default())
            .expect("load lit funnel");
        let _ = tab.tick_event_loop(1, 1024.0, 768.0, 4_000);
        let res = eval_str(&mut tab, "window.__litRes");
        let find_color = |needle: &str| -> Option<ColorRgba> {
            tab.layout().paint_cmds.iter().find_map(|c| match c {
                PaintCmd::TextRun { text, color, .. } if text.contains(needle) => Some(*color),
                _ => None,
            })
        };
        let shadow_c = find_color(&format!("Lit_{seed}"));
        let light_c = find_color(&format!("Light_{seed}"));
        (res, shadow_c, light_c)
    };

    let (l1, sc1, lc1) = run_lit(x1);
    let (l2, sc2, lc2) = run_lit(x2);
    assert_eq!(l1, format!("1|Lit_{x1}|Light_{x1}|light-msg"));
    assert_eq!(l2, format!("1|Lit_{x2}|Light_{x2}|light-msg"));
    assert_eq!(sc1, Some(ColorRgba { r: x1 as u8, g: 12, b: 34, a: 255 }));
    assert_eq!(sc2, Some(ColorRgba { r: x2 as u8, g: 12, b: 34, a: 255 }));
    assert_eq!(lc1, Some(ColorRgba { r: 1, g: 1, b: 1, a: 255 }));
    assert_eq!(lc2, Some(ColorRgba { r: 1, g: 1, b: 1, a: 255 }));
    assert_ne!(sc1, sc2);
    assert_ne!(sc1, lc1);
    assert_ne!(l1, l2);
}

#[test]
fn funnel5_solid_comment_anchors_characterdata_siblings_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x5630_3032_3805_0005u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 31;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 80_031;
    assert_ne!(x1, x2);

    let run_solid = |seed: u64| -> (String, bool) {
        let mut tab = BrowserTab::new(1024, 768);
        let html = format!(
            r#"<!doctype html><html><body>
            <template id="solid-tpl"><div class="row"><!--#--><span id="s1">Lead</span><!--/-->
            <b id="s2">Tail</b></div></template>
            <div id="host"></div>
            <script>
              const tpl = document.getElementById("solid-tpl");
              const cloned = tpl.content.cloneNode(true);
              const row = cloned.firstChild;
              const openMark = row.firstChild;
              const s1 = openMark.nextElementSibling;
              const closeMark = s1.nextSibling;
              const prevEl = closeMark.previousElementSibling;
              const nextEl = closeMark.nextElementSibling;
              const txtNode = document.createTextNode("Init");
              row.insertBefore(txtNode, closeMark);
              function createSignal(init) {{
                let val = init;
                const subs = new Set();
                return [
                  () => val,
                  (next) => {{ val = next; subs.forEach((fn) => fn(val)); }},
                  (fn) => subs.add(fn)
                ];
              }}
              const [getSig, setSig, onSig] = createSignal("Solid0_{seed}");
              onSig((v) => {{ txtNode.data = v; }});
              setSig("Solid_{seed}");
              document.getElementById("host").appendChild(cloned);
              window.__solidRes = [
                openMark.nodeType,
                closeMark.nodeType,
                prevEl ? prevEl.id : "none",
                nextEl ? nextEl.id : "none",
                txtNode.previousElementSibling ? txtNode.previousElementSibling.id : "none",
                txtNode.nextElementSibling ? txtNode.nextElementSibling.id : "none",
                txtNode.data
              ].join("|");
            </script></body></html>"#
        );
        tab.load_page("https://solid.blindlabs.test/", &html, "", JsPolicy::default())
            .expect("load solid funnel");
        let _ = tab.tick_event_loop(1, 1024.0, 768.0, 4_000);
        let out = eval_str(&mut tab, "window.__solidRes");
        let painted = has_paint_text(&tab.layout().paint_cmds, &format!("Solid_{seed}"));
        (out, painted)
    };

    let (s1, p1) = run_solid(x1);
    let (s2, p2) = run_solid(x2);
    assert!(p1 && p2, "Solid reactive text update must paint");
    assert_eq!(s1, format!("8|8|s1|s2|s1|s2|Solid_{x1}"));
    assert_eq!(s2, format!("8|8|s1|s2|s1|s2|Solid_{x2}"));
    assert_ne!(s1, s2);
}

#[test]
fn funnel6_angular_webcomponents_wrapnativesuper_internals_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x5630_3032_3806_0006u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 41;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 90_041;
    assert_ne!(x1, x2);

    let run_ng = |seed: u64| -> String {
        let mut tab = BrowserTab::new(1024, 768);
        let html = format!(
            r#"<!doctype html><html><body>
            <ng-card id="c1" data-seed="{seed}"><ng-badge id="c2"></ng-badge></ng-card>
            <script>
              (() => {{
                const orig = HTMLElement;
                window.HTMLElement = function() {{
                  return Reflect.construct(orig, [], this.constructor);
                }};
                HTMLElement.prototype = orig.prototype;
                HTMLElement.prototype.constructor = HTMLElement;
                Object.setPrototypeOf(HTMLElement, orig);
              }})();
              const order = [];
              class NgCard extends HTMLElement {{
                constructor() {{
                  super();
                  this.internals = this.attachInternals();
                  order.push("card-ctor");
                }}
                connectedCallback() {{
                  order.push("card-conn:" + this.getAttribute("data-seed"));
                }}
              }}
              class NgBadge extends HTMLElement {{
                constructor() {{
                  super();
                  this.internals = this.attachInternals();
                  order.push("badge-ctor");
                }}
                connectedCallback() {{
                  order.push("badge-conn:{seed}");
                }}
              }}
              customElements.define("ng-card", NgCard);
              customElements.define("ng-badge", NgBadge);
              let dupErr = "none";
              try {{
                customElements.define("ng-card", class DupCard extends HTMLElement {{}});
              }} catch (e) {{
                dupErr = (e instanceof DOMException) + ":" + e.name;
              }}
              const c1 = document.getElementById("c1");
              const c2 = document.getElementById("c2");
              c1.internals.setFormValue("val-{seed}");
              window.__ngRes = [
                c1 instanceof NgCard,
                c2 instanceof NgBadge,
                dupErr,
                order.join(",")
              ].join("|");
            </script></body></html>"#
        );
        tab.load_page("https://angular.blindlabs.test/", &html, "", JsPolicy::default())
            .expect("load angular funnel");
        let _ = tab.tick_event_loop(1, 1024.0, 768.0, 4_000);
        eval_str(&mut tab, "window.__ngRes")
    };

    let a1 = run_ng(x1);
    let a2 = run_ng(x2);
    let exp_ng = |s: u64| {
        format!(
            "true|true|true:NotSupportedError|\
             card-ctor,card-conn:{s},badge-ctor,badge-conn:{s}"
        )
    };
    assert_eq!(a1, exp_ng(x1));
    assert_eq!(a2, exp_ng(x2));
    assert_ne!(a1, a2);
}

#[test]
fn funnel7_polymer_shadydom_own_slot_deep_json_generator_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x5630_3032_3807_0007u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 53;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 110_053;
    assert_ne!(x1, x2);

    let run_polymer = |seed: u64| -> String {
        let mut tab = BrowserTab::new(1024, 768);
        let html = format!(
            r#"<!doctype html><html><body><script>
              const fakeChild = Object.create(Node.prototype);
              Object.defineProperty(fakeChild, "nodeType", {{
                value: {seed}, writable: true, configurable: true
              }});
              Object.defineProperty(fakeChild, "label", {{
                value: "leaf_{seed}", enumerable: true
              }});
              const shadyHost = Object.create(Node.prototype);
              Object.defineProperty(shadyHost, "firstChild", {{
                value: fakeChild, configurable: true
              }});
              let deepJson = "{seed}";
              for (let i = 0; i < 40; i += 1) {{
                deepJson = '{{"n":' + deepJson + '}}';
              }}
              const parsed = JSON.parse(deepJson);
              let cur = parsed;
              let depth = 0;
              while (cur && typeof cur === "object") {{
                cur = cur.n;
                depth += 1;
              }}
              let tooDeepErr = "ok";
              let insane = "1";
              for (let i = 0; i < 300; i += 1) insane = "[" + insane + "]";
              try {{ JSON.parse(insane); }} catch (e) {{ tooDeepErr = e.name; }}
              function* walkSubtree(node) {{
                yield node.label;
                if (node.kids) {{
                  for (const k of node.kids) yield* walkSubtree(k);
                }}
              }}
              const tree = {{
                label: "root_{seed}",
                kids: [
                  {{ label: "a_{seed}", kids: [{{ label: "b_{seed}" }}] }},
                  {{ label: "c_{seed}" }}
                ]
              }};
              window.__polyRes = [
                Object.getPrototypeOf(shadyHost) === Node.prototype,
                shadyHost.firstChild === fakeChild,
                fakeChild.nodeType,
                depth,
                cur,
                tooDeepErr !== "ok",
                [...walkSubtree(tree)].join(",")
              ].join("|");
            </script></body></html>"#
        );
        tab.load_page("https://polymer.blindlabs.test/", &html, "", JsPolicy::default())
            .expect("load polymer funnel");
        eval_str(&mut tab, "window.__polyRes")
    };

    let p1 = run_polymer(x1);
    let p2 = run_polymer(x2);
    assert_eq!(
        p1,
        format!("true|true|{x1}|40|{x1}|true|root_{x1},a_{x1},b_{x1},c_{x1}")
    );
    assert_eq!(
        p2,
        format!("true|true|{x2}|40|{x2}|true|root_{x2},a_{x2},b_{x2},c_{x2}")
    );
    assert_ne!(p1, p2);
}

#[test]
fn funnel8_docs_engines_bikeshed_sphinx_rustdoc_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x5630_3032_3808_0008u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 61;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 120_061;
    assert_ne!(x1, x2);

    let run_docs = |seed: u64| -> (String, Vec<String>, usize) {
        let fetched = Arc::new(Mutex::new(Vec::<String>::new()));
        let fetched_c = Arc::clone(&fetched);
        let base_url = "https://docs.rs/serde/latest/serde/index.html";
        let resolved_app = CanonicalHttpUrl::resolve(base_url, "../_static/app.js")
            .expect("legal relative ../_static/app.js");
        assert_eq!(resolved_app.as_str(), "https://docs.rs/serde/latest/_static/app.js");
        assert!(matches!(
            CanonicalHttpUrl::resolve(base_url, "../../../../etc/passwd"),
            Err(JsTrap::EgressBlocked(_))
        ));

        let mut tab = BrowserTab::new(1024, 768);
        tab.set_script_loader(FetchHook::new(move |url| {
            fetched_c.lock().expect("lock").push(url.to_string());
            if url == "https://docs.rs/serde/latest/_static/app.js" {
                Ok(format!("window.__sphinxLoaded = {seed};"))
            } else {
                Err(format!("unexpected:{url}"))
            }
        }));

        let html = format!(
            r##"<!doctype html><html><head>
            <meta charset="utf-8">
            <meta name="rustdoc-vars" data-root-path="../../" data-themes="light,dark"
                  data-current-crate="crate_{seed}">
            <script src="../_static/app.js"></script>
            <script src="../../../../etc/passwd"></script>
            <div class="body">
              <h1>Docs_{seed}</h1>
              <a id="api-link" href="struct.Deserializer.html?mode=v{seed}#method.next">next</a>
            </div>
            <script>
              const rv = document.querySelector("head > meta[name='rustdoc-vars']");
              const lnk = document.getElementById("api-link");
              const before = lnk.href;
              lnk.pathname = "/serde/latest/serde/trait.Serialize.html";
              lnk.search = "?seed={seed}";
              lnk.hash = "#tymethod.serialize_{seed}";
              window.__docsRes = [
                document.head.querySelector(".body") === null,
                rv !== null,
                rv ? rv.getAttribute("data-current-crate") : "missing",
                rv ? rv.getAttribute("data-themes") : "missing",
                window.__sphinxLoaded,
                before,
                lnk.href,
                String(lnk)
              ].join("|");
            </script></body></html>"##
        );
        tab.load_page(base_url, &html, "", JsPolicy::default())
            .expect("load docs engines funnel");
        let out = eval_str(&mut tab, "window.__docsRes");
        let urls = fetched.lock().expect("lock").clone();
        let faults = tab.load_page_faults().len();
        assert!(has_paint_text(&tab.layout().paint_cmds, &format!("Docs_{seed}")));
        (out, urls, faults)
    };

    let (d1, u1, f1) = run_docs(x1);
    let (d2, u2, f2) = run_docs(x2);
    assert_eq!(u1, vec!["https://docs.rs/serde/latest/_static/app.js".to_string()]);
    assert_eq!(u2, u1);
    assert_eq!(f1, 1);
    assert_eq!(f2, 1);
    let exp_docs = |s: u64| {
        format!(
            "true|true|crate_{s}|light,dark|{s}|\
             https://docs.rs/serde/latest/serde/struct.Deserializer.html?mode=v{s}#method.next|\
             https://docs.rs/serde/latest/serde/trait.Serialize.html?seed={s}\
             #tymethod.serialize_{s}|\
             https://docs.rs/serde/latest/serde/trait.Serialize.html?seed={s}\
             #tymethod.serialize_{s}"
        )
    };
    assert_eq!(d1, exp_docs(x1));
    assert_eq!(d2, exp_docs(x2));
    assert_ne!(d1, d2);
}

#[test]
fn funnel9_vue3_null_proto_descriptor_primordial_guard_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x5630_3032_3909_0009u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 71;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 130_071;
    assert_ne!(x1, x2);

    let run_vue_guard = |seed: u64| -> (String, bool, JsTrap, JsTrap) {
        let mut tab = BrowserTab::new(1024, 768);
        let html = format!(
            r#"<!doctype html><html><body>
            <div id="vue-guard-out">init</div>
            <script>
              const nullMap = Object.create(null);
              nullMap.constructor = "ctor_" + {seed};
              Object.defineProperty(nullMap, "__proto__", {{
                value: "nullp_{seed}",
                writable: true,
                configurable: true,
                enumerable: true
              }});
              const baseProto = {{ role: "base_{seed}" }};
              function Comp(v) {{ this.val = v; }}
              Object.defineProperty(baseProto, "constructor", {{
                value: Comp,
                writable: true,
                configurable: true
              }});
              const inst = {{ __proto__: baseProto, tag: "Vue_{seed}" }};
              let log = "";
              const rx = new Proxy({{ count: {seed}, label: "init" }}, {{
                get(t, k, r) {{ return Reflect.get(t, k, r); }},
                set(t, k, v, r) {{
                  const ok = Reflect.set(t, k, v, r);
                  log = k + "=" + v;
                  return ok;
                }}
              }});
              Object.assign(rx, {{ label: "VueGuard_{seed}" }});
              document.getElementById("vue-guard-out").textContent =
                rx.label + ":" + rx.count;
              window.__fg9 = [
                nullMap.constructor,
                nullMap["__proto__"],
                inst.role,
                inst.constructor === Comp,
                inst.tag,
                rx.label,
                log,
                typeof ({{}}).polluted_{seed}
              ].join("|");
            </script></body></html>"#
        );
        tab.load_page("https://vuejs.blindlabs.test/guard", &html, "", JsPolicy::default())
            .expect("load vue primordial guard funnel");
        let _ = tab.tick_event_loop(1, 1024.0, 768.0, 4_000);
        let out = eval_str(&mut tab, "window.__fg9");
        let painted = has_paint_text(
            &tab.layout().paint_cmds,
            &format!("VueGuard_{seed}:{seed}"),
        );
        let prim_trap = tab
            .eval_zerojs(&format!("({{}}).__proto__.polluted_{seed} = 1;"))
            .expect_err("primordial Object.prototype mutation must trap");
        let def_trap = tab
            .eval_zerojs(&format!(
                "Object.defineProperty(Object.prototype, 'polluted_{seed}', {{ value: {seed} }});"
            ))
            .expect_err("primordial defineProperty must trap");
        (out, painted, prim_trap, def_trap)
    };

    let (v1, p1, t1, d1) = run_vue_guard(x1);
    let (v2, p2, t2, d2) = run_vue_guard(x2);
    assert!(p1 && p2, "Vue guard text must paint");
    assert!(matches!(t1, JsTrap::PrototypePollutionBlocked));
    assert!(matches!(t2, JsTrap::PrototypePollutionBlocked));
    assert!(matches!(d1, JsTrap::PrototypePollutionBlocked));
    assert!(matches!(d2, JsTrap::PrototypePollutionBlocked));
    assert_eq!(
        v1,
        format!(
            "ctor_{x1}|nullp_{x1}|base_{x1}|true|Vue_{x1}|VueGuard_{x1}|label=VueGuard_{x1}|\
             undefined"
        )
    );
    assert_eq!(
        v2,
        format!(
            "ctor_{x2}|nullp_{x2}|base_{x2}|true|Vue_{x2}|VueGuard_{x2}|label=VueGuard_{x2}|\
             undefined"
        )
    );
    assert_ne!(v1, v2);
}

#[test]
fn funnel10_angular_esbuild_nested_template_regex_div_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x5630_3032_3910_0010u64;
    let x1 = ((splitmix64(&mut rng) & 0xFFFF) + 81) * 2;
    let x2 = ((splitmix64(&mut rng) & 0xFFFF) + 140_081) * 2;
    assert_ne!(x1, x2);

    let run_ng_lex = |seed: u64| -> (String, bool) {
        let mut tab = BrowserTab::new(1024, 768);
        let html = format!(
            r#"<!doctype html><html><body>
            <div id="ng-lex-out">pending</div>
            <script>
              const tag = (s, ...v) => s[0] + v.join(":") + s[1];
              const c = (n) => `${{n/2}}:${{/^[a-z]+\/\d+$/.test(`ng/${{n}}`)}}:${{
                `deep:${{((v)=>{{if(1)/ok/.test("ok");return/a\/b/.test("a/b")?(v+4)/2:0}})(n)}}:${{
                  /\`ok\`/.test("`ok`")}}:${{{{k:n/2}}.k}}`
              }}`;
              const r = /^A-\d+$/;
              const m = `Ng_{seed}=${{c({seed})}}:${{r.test(`A-{seed}`)}}`;
              const g = tag`T(${{m}})`;
              document.getElementById("ng-lex-out").textContent = g;
              window.__fg10 = g;
            </script></body></html>"#
        );
        tab.load_page("https://angular.blindlabs.test/lex", &html, "", JsPolicy::default())
            .expect("load angular nested template lexer funnel");
        let _ = tab.tick_event_loop(1, 1024.0, 768.0, 4_000);
        let out = eval_str(&mut tab, "window.__fg10");
        let painted = has_paint_text(
            &tab.layout().paint_cmds,
            &format!("Ng_{seed}={}", seed / 2),
        );
        (out, painted)
    };

    let (n1, p1) = run_ng_lex(x1);
    let (n2, p2) = run_ng_lex(x2);
    assert!(p1 && p2, "Angular lexer template text must paint");
    let exp_ng_lex = |s: u64| {
        format!(
            "T(Ng_{s}={}:true:deep:{}:true:{}:true)",
            s / 2,
            (s + 4) / 2,
            s / 2
        )
    };
    assert_eq!(n1, exp_ng_lex(x1));
    assert_eq!(n2, exp_ng_lex(x2));
    assert_ne!(n1, n2);
}

#[test]
fn funnel11_sphinx_jquery_noconflict_array_bounds_fragment_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x5630_3032_3911_0011u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 91;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 150_091;
    assert_ne!(x1, x2);

    let run_sphinx = |seed: u64| -> (String, bool) {
        let mut tab = BrowserTab::new(1024, 768);
        let html = format!(
            r##"<!doctype html><html><body>
            <div id="sphinx-out"></div>
            <script>
              window.$ = {{ prior: "prev_{seed}" }};
              window.jQuery = {{ prior: "jq_{seed}" }};
              window._ = {{ prior: "us_{seed}" }};
              (function(global) {{
                const _$ = global.$;
                const _jQuery = global.jQuery;
                const _prevUs = global._;
                function restArgs(func) {{
                  const startIdx = func.length - 1;
                  return function() {{
                    const len = Math.max(arguments.length - startIdx, 0);
                    const rest = Array(len);
                    for (let i = 0; i < len; i += 1) rest[i] = arguments[i + startIdx];
                    const args = Array(startIdx + 1);
                    for (let i = 0; i < startIdx; i += 1) args[i] = arguments[i];
                    args[startIdx] = rest;
                    return func.apply(this, args);
                  }};
                }}
                function usRoot(v) {{ return v; }}
                usRoot.noConflict = function() {{
                  global._ = _prevUs;
                  return usRoot;
                }};
                usRoot.wrapRest = restArgs(function(head, rest) {{
                  return head + ":" + rest.join(",");
                }});
                global._ = usRoot;
                function jQ(sel) {{ return new jQ.fn.init(sel); }}
                jQ.fn = jQ.prototype = {{ constructor: jQ }};
                jQ.fn.init = function(sel) {{ this.sel = sel; }};
                jQ.fn.init.prototype = jQ.fn;
                jQ.noConflict = function(deep) {{
                  if (global.$ === jQ) global.$ = _$;
                  if (deep && global.jQuery === jQ) global.jQuery = _jQuery;
                  return jQ;
                }};
                global.$ = global.jQuery = jQ;
              }})(window);
              const myUs = _.noConflict();
              const myJq = jQuery.noConflict(true);
              const emptyArr = new Array(0);
              const sizedLen = ({seed} % 5) + 2;
              const sizedArr = Array(sizedLen);
              const multiArr = Array(1, {seed});
              sizedArr[0] = "Sphinx_{seed}";
              sizedArr.length = 2;
              let negErr = false;
              let fracErr = false;
              try {{ new Array(-1); }} catch (e) {{ negErr = Boolean(e); }}
              try {{ new Array(1.5); }} catch (e) {{ fracErr = Boolean(e); }}
              const restRes = myUs.wrapRest("K", "a", "{seed}");
              const frag = document.createDocumentFragment();
              const h3 = document.createElement("h3");
              h3.textContent = sizedArr[0];
              const p = document.createElement("p");
              p.textContent = "prior:" + window.$.prior + ":" + myJq("#sphinx-out").sel;
              frag.appendChild(h3);
              frag.appendChild(p);
              const preLen = frag.childNodes.length;
              const host = document.getElementById("sphinx-out");
              host.appendChild(frag);
              window.__fg11 = [
                window.$.prior,
                window.jQuery.prior,
                window._.prior,
                restRes,
                myJq("#s").sel,
                emptyArr.length,
                sizedArr.length,
                multiArr.length,
                multiArr[1],
                negErr,
                fracErr,
                preLen,
                frag.childNodes.length,
                host.textContent
              ].join("|");
            </script></body></html>"##
        );
        let url = "https://docs.kernel.org/filesystems/proc.html";
        tab.load_page(url, &html, "", JsPolicy::default())
            .expect("load sphinx jquery funnel");
        let _ = tab.tick_event_loop(1, 1024.0, 768.0, 4_000);
        let out = eval_str(&mut tab, "window.__fg11");
        let painted = has_paint_text(&tab.layout().paint_cmds, &format!("Sphinx_{seed}"));
        (out, painted)
    };

    let (s1, p1) = run_sphinx(x1);
    let (s2, p2) = run_sphinx(x2);
    assert!(p1 && p2, "Sphinx DocumentFragment text must paint");
    let exp_sphinx = |s: u64| {
        format!(
            "prev_{s}|jq_{s}|us_{s}|K:a,{s}|#s|0|2|2|{s}|true|true|2|0|\
             Sphinx_{s}prior:prev_{s}:#sphinx-out"
        )
    };
    assert_eq!(s1, exp_sphinx(x1));
    assert_eq!(s2, exp_sphinx(x2));
    assert_ne!(s1, s2);
}

#[test]
fn funnel12_ember_discourse_heritage_defineproperty_intl_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x5630_3032_3912_0012u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 101;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 160_101;
    assert_ne!(x1, x2);

    let run_ember = |seed: u64| -> (String, bool, JsTrap, JsTrap) {
        let mut tab = BrowserTab::new(1024, 768);
        let html = format!(
            r#"<!doctype html><html><body>
            <div id="ember-out">loading</div>
            <script>
              function _inherits(sub, sup) {{
                sub.prototype = Object.create(sup.prototype, {{
                  constructor: {{ value: sub, writable: true, configurable: true }}
                }});
                Object.setPrototypeOf(sub, sup);
              }}
              function _defineProps(target, props) {{
                for (let i = 0; i < props.length; i += 1) {{
                  const d = props[i];
                  d.enumerable = d.enumerable || false;
                  d.configurable = true;
                  Object.defineProperty(target, d.key, d);
                }}
              }}
              function BaseComp(id) {{ this.id = id; }}
              BaseComp.prototype.kind = function() {{ return "EmberBase"; }};
              function TopicCard(id, score) {{
                BaseComp.call(this, id);
                this.score = score;
              }}
              _inherits(TopicCard, BaseComp);
              _defineProps(TopicCard.prototype, [
                {{ key: "constructor", value: TopicCard, writable: true }},
                {{ key: "renderLabel", value: function() {{
                  const nf = new Intl.NumberFormat("en-US");
                  return this.kind() + ":" + this.id + ":" + nf.format(this.score);
                }} }}
              ]);
              const card = new TopicCard("Disc_{seed}", {seed});
              const rendered = card.renderLabel();
              document.getElementById("ember-out").textContent = rendered;
              window.__fg12 = [
                card instanceof TopicCard,
                card instanceof BaseComp,
                card.constructor === TopicCard,
                TopicCard.prototype.constructor === TopicCard,
                self.constructor === Window,
                rendered,
                typeof ([]).evil_{seed}
              ].join("|");
            </script></body></html>"#
        );
        tab.load_page("https://discourse.blindlabs.test/t/1", &html, "", JsPolicy::default())
            .expect("load ember discourse funnel");
        let _ = tab.tick_event_loop(1, 1024.0, 768.0, 4_000);
        let out = eval_str(&mut tab, "window.__fg12");
        let painted = has_paint_text(&tab.layout().paint_cmds, &format!("Disc_{seed}"));
        let arr_trap = tab
            .eval_zerojs(&format!("Array.prototype.evil_{seed} = 1;"))
            .expect_err("primordial Array.prototype mutation must trap");
        let def_trap = tab
            .eval_zerojs(&format!(
                "Object.defineProperty(Array.prototype, 'evil_{seed}', {{ value: 1 }});"
            ))
            .expect_err("primordial Array.prototype defineProperty must trap");
        (out, painted, arr_trap, def_trap)
    };

    let (e1, p1, t1, d1) = run_ember(x1);
    let (e2, p2, t2, d2) = run_ember(x2);
    assert!(p1 && p2, "Ember/Discourse rendered label must paint");
    assert!(matches!(t1, JsTrap::PrototypePollutionBlocked));
    assert!(matches!(t2, JsTrap::PrototypePollutionBlocked));
    assert!(matches!(d1, JsTrap::PrototypePollutionBlocked));
    assert!(matches!(d2, JsTrap::PrototypePollutionBlocked));
    assert!(e1.starts_with(&format!("true|true|true|true|true|EmberBase:Disc_{x1}:")));
    assert!(e2.starts_with(&format!("true|true|true|true|true|EmberBase:Disc_{x2}:")));
    assert!(e1.ends_with("|undefined"));
    assert!(e2.ends_with("|undefined"));
    assert_ne!(e1, e2);
}
