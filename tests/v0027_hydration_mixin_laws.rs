//! Counterfactual SplitMix64 laws for BlindBrowser v0.0.2.7 hydration & WebIDL mixins:
//! 1. Omitted `</head>` implicit close before body/flow elements (`html5_tree::parse_html5`).
//! 2. `QueryCache` synchronous retention across `async`/`await` listeners + `toLocaleLowerCase`.
//! 3. `NonDocumentTypeChildNode` (`previousElementSibling`, `nextElementSibling`).
//! 4. `ParentNode` (`prepend`, `append`, `replaceChildren`) & `ChildNode` (`before`/`after`).
//! 5. `DocumentOrShadowRoot` + `URLUtils` (`HTMLAnchorElement`, `HTMLAreaElement`).

#![forbid(unsafe_code)]

use blindbrowser::{
    layout_document_v2, parse_html5, BrowserTab, JsPolicy, JsVal, MediaEnv, PaintCmd, RegVm,
};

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

fn has_text_run(cmds: &[PaintCmd], needle: &str) -> bool {
    cmds.iter().any(|c| match c {
        PaintCmd::TextRun { text, .. } => text.contains(needle),
        _ => false,
    })
}

#[test]
fn law1_omitted_head_end_tag_implicit_close_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x5630_3032_3701_0001u64;
    let x1 = splitmix64(&mut rng) & 0xFFFF_FFFF;
    let x2 = splitmix64(&mut rng) & 0xFFFF_FFFF;
    assert_ne!(x1, x2);

    let render_case = |seed: u64| -> (usize, usize, bool, bool) {
        let title_tok = format!("SpecTitle_{seed:08x}");
        let heading_tok = format!("GridHeading_{seed:08x}");
        let omitted = format!(
            "<!doctype html><html><head><meta charset=\"utf-8\">\
             <title>{title_tok}</title>\
             <style>body{{margin:0;}}h1{{font-size:20px;}}</style>\
             <div class=\"head\"><h1>{heading_tok}</h1>\
             <nav><p>Section {seed}</p></nav></div></html>"
        );
        let explicit = format!(
            "<!doctype html><html><head><meta charset=\"utf-8\">\
             <title>{title_tok}</title>\
             <style>body{{margin:0;}}h1{{font-size:20px;}}</style>\
             </head><body><div class=\"head\"><h1>{heading_tok}</h1>\
             <nav><p>Section {seed}</p></nav></div></body></html>"
        );
        let doc_omit = parse_html5(&omitted);
        let doc_expl = parse_html5(&explicit);
        let env = MediaEnv::new(1280, 720);
        let scene_omit = layout_document_v2(&doc_omit, "", &env);
        let scene_expl = layout_document_v2(&doc_expl, "", &env);
        let omit_runs = scene_omit
            .paint_cmds
            .iter()
            .filter(|c| matches!(c, PaintCmd::TextRun { .. }))
            .count();
        let expl_runs = scene_expl
            .paint_cmds
            .iter()
            .filter(|c| matches!(c, PaintCmd::TextRun { .. }))
            .count();
        let has_h1_omit = has_text_run(&scene_omit.paint_cmds, &heading_tok);
        let has_h1_expl = has_text_run(&scene_expl.paint_cmds, &heading_tok);
        assert!(has_h1_omit, "omitted </head> must paint body heading");
        assert_eq!(has_h1_omit, has_h1_expl);
        assert!(scene_omit.paint_cmds.len() > 2 && omit_runs >= 2);
        assert_eq!(omit_runs, expl_runs);
        (
            scene_omit.paint_cmds.len(),
            omit_runs,
            has_h1_omit,
            has_text_run(&scene_omit.paint_cmds, &format!("GridHeading_{x1:08x}")),
        )
    };

    let r1 = render_case(x1);
    let r2 = render_case(x2);
    assert!(r1.0 >= 3 && r2.0 >= 3);
    assert_ne!(r1.3, r2.3, "title/body counterfactual must diverge by seed");

    let mut tab1 = BrowserTab::new(1024, 768);
    tab1.load_page(
        "https://drafts.csswg.org/css-grid/",
        &format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>T1</title>\
             <div id=\"wrap\"><h1>Grid_{x1:08x}</h1></div>"
        ),
        "",
        JsPolicy::default(),
    )
    .expect("load omitted head 1");
    let mut tab2 = BrowserTab::new(1024, 768);
    tab2.load_page(
        "https://drafts.csswg.org/css-grid/",
        &format!(
            "<!doctype html><html><head><meta charset=\"utf-8\"><title>T2</title>\
             <div id=\"wrap\"><h1>Grid_{x2:08x}</h1></div>"
        ),
        "",
        JsPolicy::default(),
    )
    .expect("load omitted head 2");

    let out1 = eval_str(
        &mut tab1,
        "(document.head.querySelector('#wrap') === null) + '|' + \
         document.body.querySelector('h1').textContent",
    );
    let out2 = eval_str(
        &mut tab2,
        "(document.head.querySelector('#wrap') === null) + '|' + \
         document.body.querySelector('h1').textContent",
    );
    assert_eq!(out1, format!("true|Grid_{x1:08x}"));
    assert_eq!(out2, format!("true|Grid_{x2:08x}"));
    assert_ne!(out1, out2);
}

#[test]
fn law2_query_cache_async_listener_retention_and_locale_case_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x5630_3032_3702_0002u64;
    let x1 = splitmix64(&mut rng) & 0xFFFF_FFFF;
    let x2 = splitmix64(&mut rng) & 0xFFFF_FFFF;
    assert_ne!(x1, x2);

    let run_cache = |seed: u64, coop: bool| -> String {
        let mut tab = BrowserTab::new(1024, 768);
        tab.set_cooperative_event_loop(coop);
        let html = format!(
            r#"<!doctype html><html><body><div id="out">init</div><script>
            class Subscribable {{
              constructor() {{ this.listeners = new Set(); }}
              subscribe(fn) {{
                this.listeners.add(fn);
                return () => this.listeners.delete(fn);
              }}
            }}
            class Query {{
              #gcId;
              constructor(cache, key, hash) {{
                this.cache = cache;
                this.queryKey = key;
                this.queryHash = hash;
                this.observers = [];
                this.state = {{ status: "pending", fetchStatus: "idle", data: undefined }};
                this.gcTime = 300000;
                this.scheduleGc();
              }}
              scheduleGc() {{
                if (this.#gcId !== undefined) clearTimeout(this.#gcId);
                this.#gcId = setTimeout(() => {{ this.optionalRemove(); }}, this.gcTime);
              }}
              optionalRemove() {{
                if (!this.observers.length && this.state.fetchStatus === "idle") {{
                  this.cache.remove(this);
                }}
              }}
              setData(v) {{
                this.state = {{ status: "success", fetchStatus: "idle", data: v }};
                return v;
              }}
              destroy() {{
                if (this.#gcId !== undefined) clearTimeout(this.#gcId);
              }}
            }}
            class QueryCache extends Subscribable {{
              #b;
              constructor() {{ super(); this.#b = new Map(); }}
              build(key) {{
                const h = JSON.stringify(key);
                let q = this.get(h);
                if (!q) {{
                  q = new Query(this, key, h);
                  this.add(q);
                }}
                return q;
              }}
              add(q) {{
                if (!this.#b.has(q.queryHash)) {{
                  this.#b.set(q.queryHash, q);
                  this.notify({{ type: "added", query: q }});
                }}
              }}
              remove(q) {{
                if (this.#b.get(q.queryHash) === q) {{
                  q.destroy();
                  this.#b.delete(q.queryHash);
                }}
              }}
              get(h) {{ return this.#b.get(h); }}
              getAll() {{ return [...this.#b.values()]; }}
              notify(ev) {{ this.listeners.forEach((fn) => fn(ev)); }}
            }}
            const cache = new QueryCache();
            let asyncRan = 0;
            cache.subscribe(async () => {{
              asyncRan += 1;
              await new Promise((r) => Promise.resolve(1).then(r));
            }});
            const key = ["repo", "{seed:08x}"];
            const h = JSON.stringify(key);
            const q = cache.build(key);
            q.setData({{ id: {seed}, label: "Repo_{seed:08x}" }});
            const retained = cache.get(h);
            const routePath = "/BlindLabs/Repo_{seed:08x}".toLocaleLowerCase();
            const upperTr = "istanbul".toLocaleUpperCase("tr");
            const lowerTr = "ISTANBUL".toLocaleLowerCase("tr");
            window.__qcRes = [
              !!retained,
              cache.getAll().length,
              retained ? retained.state.data.label : "evicted",
              asyncRan,
              routePath,
              upperTr,
              lowerTr
            ].join("|");
            </script></body></html>"#
        );
        tab.load_page(
            "https://github.com/blindlabs-ai/blindbrowser",
            &html,
            "",
            JsPolicy::default(),
        )
            .expect("load query cache test");
        eval_str(&mut tab, "window.__qcRes")
    };

    let c1_coop = run_cache(x1, true);
    let c2_coop = run_cache(x2, true);
    let c1_nocoop = run_cache(x1, false);
    assert_eq!(
        c1_coop,
        format!("true|1|Repo_{x1:08x}|1|/blindlabs/repo_{x1:08x}|\u{0130}STANBUL|\u{0131}stanbul")
    );
    assert_eq!(
        c2_coop,
        format!("true|1|Repo_{x2:08x}|1|/blindlabs/repo_{x2:08x}|\u{0130}STANBUL|\u{0131}stanbul")
    );
    assert_eq!(
        c1_nocoop, c1_coop,
        "await inside async listener must not synchronously evict 300000ms cache timers"
    );
    assert_ne!(c1_coop, c2_coop);
}

#[test]
fn law3_nondocumenttype_childnode_element_siblings_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x5630_3032_3703_0003u64;
    let x1 = splitmix64(&mut rng) & 0xFFFF;
    let x2 = splitmix64(&mut rng) & 0xFFFF;
    assert_ne!(x1, x2);

    let run_siblings = |seed: u64| -> String {
        let mut tab = BrowserTab::new(800, 600);
        let html = format!(
            "<!doctype html><html><body>\
             <div id=\"box\">lead<!--c1--><span id=\"a_{seed}\">A</span>\
             mid<!--c2--><b id=\"b_{seed}\">B</b>tail</div>\
             </body></html>"
        );
        tab.load_page("https://mixin.test/", &html, "", JsPolicy::default())
            .expect("load siblings");
        eval_str(
            &mut tab,
            &format!(
                r#"
                const box = document.getElementById("box");
                const leadText = box.firstChild;
                const a = document.getElementById("a_{seed}");
                const midText = a.nextSibling;
                const b = document.getElementById("b_{seed}");
                const tailText = box.lastChild;
                const parsed = new DOMParser().parseFromString(
                  "<div>t1<em id='p1'>1</em>t2<strong id='p2'>2</strong></div>",
                  "text/html"
                );
                const p1 = parsed.getElementById("p1");
                const p2 = parsed.getElementById("p2");
                [
                  leadText.nextElementSibling ? leadText.nextElementSibling.id : "none",
                  leadText.previousElementSibling === null,
                  a.previousElementSibling === null,
                  a.nextElementSibling ? a.nextElementSibling.id : "none",
                  midText.previousElementSibling ? midText.previousElementSibling.id : "none",
                  midText.nextElementSibling ? midText.nextElementSibling.id : "none",
                  b.previousElementSibling ? b.previousElementSibling.id : "none",
                  b.nextElementSibling === null,
                  tailText.previousElementSibling ? tailText.previousElementSibling.id : "none",
                  p1.nextElementSibling ? p1.nextElementSibling.id : "none",
                  p2.previousElementSibling ? p2.previousElementSibling.id : "none"
                ].join("|")
                "#
            ),
        )
    };

    let s1 = run_siblings(x1);
    let s2 = run_siblings(x2);
    assert_eq!(
        s1,
        format!("a_{x1}|true|true|b_{x1}|a_{x1}|b_{x1}|a_{x1}|true|b_{x1}|p2|p1")
    );
    assert_eq!(
        s2,
        format!("a_{x2}|true|true|b_{x2}|a_{x2}|b_{x2}|a_{x2}|true|b_{x2}|p2|p1")
    );
    assert_ne!(s1, s2);
}

#[test]
fn law4_parent_node_and_child_node_mutations_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x5630_3032_3704_0004u64;
    let x1 = splitmix64(&mut rng) & 0xFFFF;
    let x2 = splitmix64(&mut rng) & 0xFFFF;
    assert_ne!(x1, x2);

    let run_mutations = |seed: u64| -> String {
        let mut tab = BrowserTab::new(800, 600);
        tab.load_page(
            "https://mixin.test/",
            "<!doctype html><html><body><div id=\"host\">\
             <span id=\"mid\">M</span></div></body></html>",
            "",
            JsPolicy::default(),
        )
        .expect("load mutations");
        eval_str(
            &mut tab,
            &format!(
                r#"
                const host = document.getElementById("host");
                const mid = document.getElementById("mid");
                const pre = document.createElement("i");
                pre.textContent = "P{seed}";
                const app = document.createElement("b");
                app.textContent = "A{seed}";
                host.prepend(pre, ":");
                host.append(":", app);
                const bef = document.createElement("u");
                bef.textContent = "B";
                const aft = document.createElement("s");
                aft.textContent = "F";
                mid.before(bef);
                mid.after(aft);
                const liveSeq = host.textContent;
                const rep = document.createElement("em");
                rep.textContent = "R{seed}";
                mid.replaceWith(rep);
                aft.remove();
                const afterReplace = host.textContent;
                const frag = document.createDocumentFragment();
                const f1 = document.createElement("span");
                f1.textContent = "X{seed}";
                frag.append(f1, "Y");
                host.replaceChildren(frag, "Z");
                const finalLive = host.textContent + "/" + host.children.length;
                const det = document.createElement("section");
                const d1 = document.createElement("p");
                d1.textContent = "D{seed}";
                det.append("0", d1);
                d1.before("1");
                d1.after("2");
                const detPre = det.textContent;
                det.replaceChildren("end{seed}");
                [liveSeq, afterReplace, finalLive, detPre, det.textContent].join("|")
                "#
            ),
        )
    };

    let m1 = run_mutations(x1);
    let m2 = run_mutations(x2);
    assert_eq!(
        m1,
        format!("P{x1}:BMF:A{x1}|P{x1}:BR{x1}:A{x1}|X{x1}YZ/1|01D{x1}2|end{x1}")
    );
    assert_eq!(
        m2,
        format!("P{x2}:BMF:A{x2}|P{x2}:BR{x2}:A{x2}|X{x2}YZ/1|01D{x2}2|end{x2}")
    );
    assert_ne!(m1, m2);
}

#[test]
fn law5_document_or_shadow_root_and_url_utils_counterfactual() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut rng = 0x5630_3032_3705_0005u64;
    let x1 = splitmix64(&mut rng) & 0xFFFF;
    let x2 = splitmix64(&mut rng) & 0xFFFF;
    assert_ne!(x1, x2);

    let run_mixins = |seed: u64| -> String {
        let mut tab = BrowserTab::new(1024, 768);
        let html = format!(
            "<!doctype html><html><body>\
             <div id=\"card\"></div>\
             <a id=\"lnk\" href=\"https://blindlabs.ai:8443/docs/p{seed}?q=1#top\">Go</a>\
             <area id=\"ar\" href=\"https://blindlabs.ai/map/{seed}?z=2#sec\">\
             </body></html>"
        );
        tab.load_page("https://blindlabs.ai/base", &html, "", JsPolicy::default())
            .expect("load mixins");
        eval_str(
            &mut tab,
            &format!(
                r##"
                const card = document.getElementById("card");
                const sr = card.attachShadow({{ mode: "open" }});
                const inner = document.createElement("div");
                inner.id = "sh_{seed}";
                inner.textContent = "Shadow_{seed}";
                sr.append(inner);
                const sheet = new CSSStyleSheet();
                sheet.replaceSync("#sh_{seed} {{ color: rgb(1, 2, 3); }}");
                sr.adoptedStyleSheets = [sheet];
                const lnk = document.getElementById("lnk");
                const beforeHref = lnk.href;
                lnk.pathname = "/updated/{seed}";
                lnk.search = "?k=v";
                lnk.hash = "#h{seed}";
                const detA = document.createElement("a");
                detA.href = "https://example.org/a{seed}?x=1#y";
                detA.port = "9000";
                const ar = document.getElementById("ar");
                const detArea = document.createElement("area");
                detArea.href = "/rel/{seed}";
                const efp = document.elementFromPoint(10, 10);
                const efps = document.elementsFromPoint(10, 10);
                const srfps = sr.elementsFromPoint(10, 10);
                [
                  document.pointerLockElement === null,
                  sr.pointerLockElement === null,
                  sr.host === card,
                  sr.mode,
                  sr.adoptedStyleSheets.length,
                  typeof sr.getSelection === "function",
                  Array.isArray(sr.getAnimations()),
                  Array.isArray(efps) && efps.length >= 1 && (efp === null || efps.length >= 1),
                  Array.isArray(srfps),
                  beforeHref,
                  lnk.href,
                  lnk.getAttribute("href"),
                  String(lnk),
                  detA.origin,
                  detA.toString(),
                  ar.pathname,
                  detArea.href
                ].join("|")
                "##
            ),
        )
    };

    let r1 = run_mixins(x1);
    let r2 = run_mixins(x2);
    let expected = |s: u64| {
        format!(
            "true|true|true|open|1|true|true|true|true|\
             https://blindlabs.ai:8443/docs/p{s}?q=1#top|\
             https://blindlabs.ai:8443/updated/{s}?k=v#h{s}|\
             https://blindlabs.ai:8443/updated/{s}?k=v#h{s}|\
             https://blindlabs.ai:8443/updated/{s}?k=v#h{s}|\
             https://example.org:9000|\
             https://example.org:9000/a{s}?x=1#y|\
             /map/{s}|\
             https://blindlabs.ai/rel/{s}"
        )
    };
    assert_eq!(r1, expected(x1));
    assert_eq!(r2, expected(x2));
    assert_ne!(r1, r2);
}
