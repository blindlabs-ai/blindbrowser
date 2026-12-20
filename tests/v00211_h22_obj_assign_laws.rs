//! H22-OBJ-ASSIGN laws: Option<&mut Document> threaded through `call_object_static`
//! so `Object.assign` and sibling `Object.*` statics mutate and observe live DOM state.

#![forbid(unsafe_code)]

use blindbrowser::agent_dom::BrowserTab;
use blindbrowser::{JsPolicy, JsVal, PaintCmd};

const SPLITMIX_GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;
const SPLITMIX_MUL1: u64 = 0xBF58_476D_1CE4_E5B9;
const SPLITMIX_MUL2: u64 = 0x94D0_49BB_1331_11EB;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(SPLITMIX_GAMMA);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(SPLITMIX_MUL1);
    z = (z ^ (z >> 27)).wrapping_mul(SPLITMIX_MUL2);
    z ^ (z >> 31)
}

fn rand_ident(state: &mut u64, prefix: &str, len: usize) -> String {
    let mut out = String::from(prefix);
    for _ in 0..len {
        let idx = (splitmix64(state) % 26) as u8;
        out.push((b'a' + idx) as char);
    }
    out
}

fn new_tab(html: &str) -> BrowserTab {
    let mut tab = BrowserTab::new(1024, 768);
    let mut pol = JsPolicy::browser_default();
    pol.max_fuel = 10_000_000;
    pol.max_heap_objects = 32_768;
    tab.load_page("https://wpt.test/h22-obj-assign.html", html, "", pol.clone())
        .expect("load_page");
    tab.vm_mut().policy = pol;
    tab
}

fn eval_str(tab: &mut BrowserTab, src: &str) -> String {
    match tab.eval_zerojs(src) {
        Ok(JsVal::Str(s)) => s,
        other => panic!("expected string from `{src}`, got {other:?}"),
    }
}

fn has_text_marker(tab: &BrowserTab, marker: &str) -> bool {
    tab.layout().paint_cmds.iter().any(|c| match c {
        PaintCmd::TextRun { text, .. } => text.contains(marker),
        _ => false,
    })
}

#[test]
fn zed_toc_object_assign_persists_dom_attrs_and_paints_text() {
    let html = r##"<!doctype html><html><body>
      <main><h1 id="a"><a class="header" href="#a">Title</a></h1>
      <h2 id="b"><a class="header" href="#b">SubHeading</a></h2></main>
      <div class="toc-container"><nav class="pagetoc"></nav></div>
      <script>
        document.addEventListener("DOMContentLoaded", function() {
          var pt = document.querySelector(".pagetoc");
          var hs = document.getElementsByClassName("header");
          var t = Object.assign(document.createElement("p"), {
            className: "toc-title",
            textContent: "On This Page",
            id: "toc-head"
          });
          var l = Object.assign(document.createElement("a"), {
            textContent: hs[1].textContent,
            href: hs[1].getAttribute("href"),
            className: "pagetoc-" + hs[1].parentElement.tagName,
            title: "jump-sub"
          });
          pt.appendChild(t);
          pt.appendChild(l);
          window.__tocProbe = [
            t.textContent,
            t.className,
            t.getAttribute("id"),
            l.textContent,
            l.getAttribute("href"),
            l.className,
            l.getAttribute("title"),
            pt.innerHTML
          ].join("||");
        });
      </script>
    </body></html>"##;
    let mut tab = new_tab(html);
    let _ = tab.tick_event_loop(20, 1024.0, 768.0, 50_000);
    let probe = eval_str(&mut tab, "window.__tocProbe");
    let parts: Vec<&str> = probe.split("||").collect();
    assert_eq!(parts.len(), 8, "unexpected probe: {probe}");
    assert_eq!(parts[0], "On This Page");
    assert_eq!(parts[1], "toc-title");
    assert_eq!(parts[2], "toc-head");
    assert_eq!(parts[3], "SubHeading");
    assert_eq!(parts[4], "#b");
    assert_eq!(parts[5], "pagetoc-H2");
    assert_eq!(parts[6], "jump-sub");
    assert!(parts[7].contains("On This Page"), "innerHTML missing title: {}", parts[7]);
    assert!(parts[7].contains("href=\"#b\""), "innerHTML missing href: {}", parts[7]);
    assert!(parts[7].contains("class=\"toc-title\""), "innerHTML missing class: {}", parts[7]);
    assert!(has_text_marker(&tab, "On This Page"), "painted layout missing TOC title");
    assert!(has_text_marker(&tab, "SubHeading"), "painted layout missing TOC link");
}

#[test]
fn object_assign_style_and_dataset_persist_to_cssom_and_dom() {
    let html = r#"<!doctype html><html><body><div id="box">hi</div></body></html>"#;
    let mut tab = new_tab(html);
    let out = eval_str(
        &mut tab,
        r#"
        var el = document.getElementById("box");
        var cfEl = document.createElement("div");
        Object.assign(cfEl.style, {});
        Object.assign(el.style, { display: "flex", color: "rgb(255, 0, 0)" });
        Object.assign(el.dataset, { role: "navItem" });
        var cs = getComputedStyle(el);
        [
          cs.display,
          cs.color,
          el.style.cssText,
          cfEl.style.cssText,
          el.getAttribute("data-role") || "",
          el.getAttribute("style") || ""
        ].join("||")
        "#,
    );
    let p: Vec<&str> = out.split("||").collect();
    assert_eq!(p.len(), 6, "unexpected output: {out}");
    assert_eq!(p[0], "flex");
    assert!(p[1].contains("255") && p[1].contains("0"), "computed color: {}", p[1]);
    assert!(p[2].contains("display") && p[2].contains("flex"), "cssText: {}", p[2]);
    assert!(p[2].contains("color"), "cssText missing color: {}", p[2]);
    assert_ne!(p[2], p[3], "Object.assign(style, live) must differ from empty assign");
    assert_eq!(p[4], "navItem");
    assert_ne!(p[5], "", "style attribute must reflect Object.assign(el.style, ...)");
}

#[test]
fn object_assign_multi_source_non_enum_symbols_and_getters_with_doc() {
    let html = r#"<!doctype html><head><title>DOC_TITLE_42</title></head><body><a id="target"></a></body></html>"#;
    let mut tab = new_tab(html);
    let out = eval_str(
        &mut tab,
        r##"
        var sym = Symbol("meta");
        var el = document.getElementById("target");
        var s1 = { textContent: "FIRST", className: "c1", href: "#one" };
        Object.defineProperty(s1, "id", { value: "hidden-id", enumerable: false });
        var s2 = {
          className: "c2",
          get textContent() {
            document.title = "MUTATED_BY_GETTER";
            return "FROM_GETTER:" + document.title;
          }
        };
        s2[sym] = "sym-ok";
        var ret = Object.assign(el, null, undefined, s1, s2);
        var host = {};
        Object.defineProperty(host, "sink", {
          set: function(v) {
            document.getElementById("target").setAttribute("data-setter", v);
          },
          enumerable: true,
          configurable: true
        });
        Object.assign(host, { sink: "via-setter" });
        [
          String(ret === el),
          el.textContent,
          el.className,
          el.getAttribute("href"),
          el.getAttribute("id") || "NONE",
          el[sym] || "MISSING",
          el.getAttribute("data-setter") || "NONE",
          document.title
        ].join("||")
        "##,
    );
    let p: Vec<&str> = out.split("||").collect();
    assert_eq!(p.len(), 8, "unexpected output: {out}");
    assert_eq!(p[0], "true", "Object.assign must return target");
    assert_eq!(p[1], "FROM_GETTER:MUTATED_BY_GETTER", "getter must receive live doc");
    assert_eq!(p[2], "c2", "later source must win");
    assert_eq!(p[3], "#one", "earlier source prop must remain");
    assert_eq!(p[4], "target", "non-enumerable id must be skipped and keep original id");
    assert_ne!(p[4], "hidden-id", "non-enumerable prop must not overwrite DOM id");
    assert_eq!(p[5], "sym-ok", "enumerable symbol prop must be copied");
    assert_eq!(p[6], "via-setter", "target accessor setter must receive live doc");
    assert_eq!(p[7], "MUTATED_BY_GETTER", "getter doc mutation must persist");
}

#[test]
fn sibling_object_statics_thread_doc() {
    let html = r#"<!doctype html><head><title>INIT</title></head><body><p id="p"></p><div id="d" data-alpha="A1"></div></body></html>"#;
    let mut tab = new_tab(html);
    let out = eval_str(
        &mut tab,
        r#"
        var p = document.getElementById("p");
        Object.defineProperty(p, "textContent", { value: "DEF_PROP" });
        var afterDefProp = p.textContent;
        Object.defineProperties(p, {
          textContent: { value: "DEF_PROPS" },
          className: { value: "dp-cls" }
        });
        var d = document.getElementById("d");
        var dsEntries = Object.entries(d.dataset).map(function(kv) { return kv[0] + "=" + kv[1]; }).join(",");
        var srcGetter = {
          get k() { return document.title + ":" + p.className; }
        };
        var vals = Object.values(srcGetter).join(",");
        var iter = {
          [Symbol.iterator]: function() {
            var done = false;
            return {
              next: function() {
                if (done) return { done: true };
                done = true;
                return { done: false, value: ["got", p.textContent] };
              }
            };
          }
        };
        var fromEnt = Object.fromEntries(iter);
        var proxyLog = [];
        var px = new Proxy({ a: 1 }, {
          defineProperty: function(t, k, desc) {
            proxyLog.push("def:" + document.getElementById("p").className + ":" + k);
            return true;
          },
          getOwnPropertyDescriptor: function(t, k) {
            proxyLog.push("gopd:" + document.getElementById("p").className + ":" + k);
            return { value: 1, enumerable: true, configurable: true, writable: true };
          },
          getPrototypeOf: function() {
            proxyLog.push("gpo:" + document.getElementById("p").textContent);
            return Object.prototype;
          }
        });
        Object.defineProperty(px, "z", { value: 9 });
        Object.getOwnPropertyDescriptor(px, "a");
        Object.getPrototypeOf(px);
        var assignedFromPx = {};
        Object.assign(assignedFromPx, new Proxy({ a: 7 }, {
          ownKeys: function() {
            proxyLog.push("ok:" + document.getElementById("p").textContent);
            return ["a"];
          },
          getOwnPropertyDescriptor: function() {
            return { value: 7, enumerable: true, configurable: true, writable: true };
          },
          get: function() {
            return document.getElementById("p").textContent;
          }
        }));
        [
          afterDefProp,
          p.textContent,
          p.className,
          dsEntries,
          vals,
          fromEnt.got,
          assignedFromPx.a,
          proxyLog.join(",")
        ].join("||")
        "#,
    );
    let p: Vec<&str> = out.split("||").collect();
    assert_eq!(p.len(), 8, "unexpected output: {out}");
    assert_eq!(p[0], "DEF_PROP");
    assert_eq!(p[1], "DEF_PROPS");
    assert_eq!(p[2], "dp-cls");
    assert_eq!(p[3], "alpha=A1");
    assert_eq!(p[4], "INIT:dp-cls");
    assert_eq!(p[5], "DEF_PROPS");
    assert_eq!(p[6], "DEF_PROPS");
    assert!(p[7].contains("def:dp-cls:z"), "proxy defineProperty lost doc: {}", p[7]);
    assert!(p[7].contains("gopd:dp-cls:a"), "proxy gopd lost doc: {}", p[7]);
    assert!(p[7].contains("gpo:DEF_PROPS"), "proxy getPrototypeOf lost doc: {}", p[7]);
    assert!(p[7].contains("ok:DEF_PROPS"), "proxy ownKeys in assign lost doc: {}", p[7]);
}

#[test]
fn splitmix64_counterfactual_object_assign_vs_empty() {
    let html = r#"<!doctype html><html><body><div id="root"></div></body></html>"#;
    let mut tab = new_tab(html);
    let mut rng = 0x5EED_CAFE_2026_0022u64;
    for i in 0..16 {
        let text = rand_ident(&mut rng, "txt_", 8);
        let cls = rand_ident(&mut rng, "cls_", 6);
        let href = format!("#{}", rand_ident(&mut rng, "sec_", 6));
        let id = rand_ident(&mut rng, "id_", 6);
        let color = if (splitmix64(&mut rng) & 1) == 0 {
            "rgb(12, 34, 56)"
        } else {
            "rgb(90, 12, 34)"
        };
        let display = if (splitmix64(&mut rng) & 1) == 0 { "block" } else { "flex" };
        let script = format!(
            r#"
            (function() {{
              var root = document.getElementById("root");
              var live = Object.assign(document.createElement("a"), {{
                textContent: "{text}",
                className: "{cls}",
                href: "{href}",
                id: "{id}"
              }});
              Object.assign(live.style, {{ display: "{display}", color: "{color}" }});
              var empty = Object.assign(document.createElement("a"), {{}});
              Object.assign(empty.style, {{}});
              root.appendChild(live);
              root.appendChild(empty);
              var csLive = getComputedStyle(live);
              var csEmpty = getComputedStyle(empty);
              return [
                live.textContent,
                empty.textContent,
                live.className,
                empty.className,
                live.getAttribute("href") || "",
                empty.getAttribute("href") || "",
                live.getAttribute("id") || "",
                empty.getAttribute("id") || "",
                live.style.cssText,
                empty.style.cssText,
                csLive.display,
                csEmpty.display,
                csLive.color,
                csEmpty.color,
                root.innerHTML
              ].join("||");
            }})()
            "#
        );
        let out = eval_str(&mut tab, &script);
        let p: Vec<&str> = out.split("||").collect();
        assert_eq!(p.len(), 15, "case {i} unexpected output: {out}");
        assert_eq!(p[0], text, "case {i} text");
        assert_ne!(p[0], p[1], "case {i} text counterfactual");
        assert_eq!(p[2], cls, "case {i} class");
        assert_ne!(p[2], p[3], "case {i} class counterfactual");
        assert_eq!(p[4], href, "case {i} href");
        assert_ne!(p[4], p[5], "case {i} href counterfactual");
        assert_eq!(p[6], id, "case {i} id");
        assert_ne!(p[6], p[7], "case {i} id counterfactual");
        assert_ne!(p[8], p[9], "case {i} style.cssText counterfactual");
        assert_eq!(p[10], display, "case {i} computed display");
        assert_ne!(p[10], p[11], "case {i} computed display counterfactual");
        assert_ne!(p[12], p[13], "case {i} computed color counterfactual");
        assert!(p[14].contains(&text), "case {i} innerHTML missing text");
        assert!(p[14].contains(&href), "case {i} innerHTML missing href");
    }
}
