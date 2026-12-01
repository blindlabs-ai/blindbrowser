#![forbid(unsafe_code)]

//! Counterfactual hydration delta (`JS=OFF` vs `JS=ON`) and host-boundary
//! weak-commutativity laws (`appendChild(script)` vs `script.onload`,
//! `DOMContentLoaded`, `window.load`, microtasks, `MutationObserver`,
//! `ResizeObserver`, and `requestAnimationFrame`).

use blindbrowser::{
    layout_document_v2, parse_html5, BrowserTab, FetchHook, JsPolicy, JsTrap, JsVal, MediaEnv,
    PaintCmd, RegVm,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn paint_text_runs(tab: &BrowserTab) -> Vec<String> {
    tab.layout()
        .paint_cmds
        .iter()
        .filter_map(|cmd| match cmd {
            PaintCmd::TextRun { text, .. } => {
                let t = text.trim();
                (!t.is_empty()).then(|| t.to_string())
            }
            _ => None,
        })
        .collect()
}

fn count_draw_images(cmds: &[PaintCmd]) -> usize {
    cmds.iter()
        .filter(|cmd| matches!(cmd, PaintCmd::DrawImage { .. }))
        .count()
}

fn build_commutativity_html(attach_onload_first: bool) -> String {
    let attach_block = if attach_onload_first {
        r#"
        s.onload = function(ev) {
            window.__onloadHits += 1;
            window.__renderChunk("evt:" + (ev && ev.type ? ev.type : "none"));
        };
        document.head.appendChild(s);
        "#
    } else {
        r#"
        document.head.appendChild(s);
        s.onload = function(ev) {
            window.__onloadHits += 1;
            window.__renderChunk("evt:" + (ev && ev.type ? ev.type : "none"));
        };
        "#
    };
    format!(
        r#"<!doctype html>
<html>
<head>
<style>
  #box {{ width: 100px; height: 40px; }}
  .card {{ padding: 8px; color: #112233; }}
</style>
</head>
<body>
  <div id="status">boot</div>
  <div id="box">box</div>
  <div id="cards"></div>
  <div id="obs-log">none</div>
  <div id="resize-log">none</div>
  <div id="raf-log">pending</div>
  <div id="lifecycle-log">none</div>
  <script>
    window.__dclHits = 0;
    window.__winLoadHits = 0;
    window.__onloadHits = 0;
    window.__moSeen = 0;

    document.addEventListener("DOMContentLoaded", function() {{
        window.__dclHits += 1;
    }});
    window.addEventListener("load", function() {{
        window.__winLoadHits += 1;
        document.getElementById("lifecycle-log").textContent =
            "dcl=" + window.__dclHits + ",load=" + window.__winLoadHits;
    }});

    const obsTarget = document.getElementById("cards");
    const mo = new MutationObserver(function(recs) {{
        window.__moSeen += recs.length;
        document.getElementById("obs-log").textContent = "mo:" + window.__moSeen;
    }});
    mo.observe(obsTarget, {{ childList: true }});

    const ro = new ResizeObserver(function(entries) {{
        for (const e of entries) {{
            document.getElementById("resize-log").textContent =
                "ro:" + e.contentRect.width + "x" + e.contentRect.height;
        }}
    }});
    ro.observe(document.getElementById("box"));

    const s = document.createElement("script");
    s.src = "https://cdn.example.test/chunk_commute.js";
    {attach_block}
  </script>
</body>
</html>"#
    )
}

fn run_commutativity_case(attach_onload_first: bool) -> (Vec<String>, Vec<String>, Vec<PaintCmd>, [u8; 32], f64, f64, f64) {
    let chunk_js = r#"
        window.__renderChunk = function(tag) {
            const cards = document.getElementById("cards");
            const item = document.createElement("p");
            item.className = "card";
            item.textContent = "CARD:" + tag;
            cards.appendChild(item);
            document.getElementById("box").style.width = "220px";
            Promise.resolve().then(function() {
                document.getElementById("status").textContent = "micro:" + tag;
            });
            requestAnimationFrame(function() {
                document.getElementById("raf-log").textContent = "raf:painted";
            });
        };
    "#;

    let mut tab = BrowserTab::new(1024, 768);
    tab.set_cooperative_event_loop(true);
    tab.set_script_loader(FetchHook::new(move |url: &str| {
        if url == "https://cdn.example.test/chunk_commute.js" {
            Ok(chunk_js.to_string())
        } else {
            Err(format!("unexpected_url:{url}"))
        }
    }));

    let html = build_commutativity_html(attach_onload_first);
    tab.load_page("https://spa.example.test/app", &html, "", JsPolicy::default())
        .expect("load_page");

    let before_texts = paint_text_runs(&tab);
    let onload_before = tab.eval_zerojs("window.__onloadHits").expect("onload before");
    let dcl_before = tab.eval_zerojs("window.__dclHits").expect("dcl before");
    assert_eq!(onload_before, JsVal::Num(0.0), "onload must not fire before tick_event_loop");
    assert_eq!(dcl_before, JsVal::Num(0.0), "DOMContentLoaded must wait for tick_event_loop");
    assert!(
        !before_texts.iter().any(|t| t.contains("CARD:evt:load")),
        "dynamic chunk must not execute before tick_event_loop: {before_texts:?}"
    );

    let _t0 = tab.tick_event_loop(0, 1024.0, 768.0, 50_000);
    let _t1 = tab.tick_event_loop(16, 1024.0, 768.0, 50_000);

    let after_texts = paint_text_runs(&tab);
    assert_ne!(
        before_texts, after_texts,
        "skipping tick_event_loop must differ counterfactually from running tick_event_loop"
    );
    assert!(
        after_texts.iter().any(|t| t.contains("CARD:evt:load")),
        "missing CARD:evt:load: {after_texts:?}"
    );
    assert!(
        after_texts.iter().any(|t| t.contains("micro:evt:load")),
        "missing Promise microtask status update: {after_texts:?}"
    );
    assert!(
        after_texts.iter().any(|t| t.contains("mo:1")),
        "missing MutationObserver update: {after_texts:?}"
    );
    assert!(
        after_texts.iter().any(|t| t.contains("ro:220x40")),
        "missing ResizeObserver update: {after_texts:?}"
    );
    assert!(
        after_texts.iter().any(|t| t.contains("raf:painted")),
        "missing requestAnimationFrame update: {after_texts:?}"
    );
    assert!(
        after_texts.iter().any(|t| t.contains("dcl=1,load=1")),
        "missing DOMContentLoaded + window.load update: {after_texts:?}"
    );

    let onload_after = match tab.eval_zerojs("window.__onloadHits").expect("onload after") {
        JsVal::Num(n) => n,
        other => panic!("unexpected onloadHits: {other:?}"),
    };
    let dcl_after = match tab.eval_zerojs("window.__dclHits").expect("dcl after") {
        JsVal::Num(n) => n,
        other => panic!("unexpected dclHits: {other:?}"),
    };
    let win_load_after = match tab.eval_zerojs("window.__winLoadHits").expect("winLoad after") {
        JsVal::Num(n) => n,
        other => panic!("unexpected winLoadHits: {other:?}"),
    };
    assert!(tab.hydration_faults().is_empty(), "unexpected faults: {:?}", tab.hydration_faults());
    let snap = tab.agent_snapshot();
    (
        before_texts,
        after_texts,
        tab.layout().paint_cmds.clone(),
        snap.state_sha256,
        onload_after,
        dcl_after,
        win_load_after,
    )
}

#[test]
fn law_startup_zero_heap_and_host_commutativity_script_onload() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);

    let (before_after_append, texts_after_append, cmds_after_append, sha_after_append, onload_a, dcl_a, win_a) =
        run_commutativity_case(false);
    let (before_before_append, texts_before_append, cmds_before_append, sha_before_append, onload_b, dcl_b, win_b) =
        run_commutativity_case(true);

    assert_eq!(before_after_append, before_before_append);
    assert_eq!(texts_after_append, texts_before_append);
    assert_eq!(cmds_after_append, cmds_before_append);
    assert_eq!(sha_after_append, sha_before_append);
    assert_eq!((onload_a, dcl_a, win_a), (1.0, 1.0, 1.0));
    assert_eq!((onload_b, dcl_b, win_b), (1.0, 1.0, 1.0));
}

#[test]
fn law_counterfactual_js_off_vs_on_spa_hydration_delta() {
    let spa_html = r#"<!doctype html>
<html>
<head>
<style>
  .card { width: 300px; padding: 12px; color: #0f172a; background-color: #f8fafc; }
  .thumb { width: 320px; height: 180px; }
</style>
</head>
<body>
  <main id="root"></main>
  <script src="/bundle.js"></script>
</body>
</html>"#;

    let bundle_js = r#"
        const s = document.createElement("script");
        s.src = "/cards-chunk.js";
        document.head.appendChild(s);
        s.onload = function() {
            const root = document.getElementById("root");
            const card = document.createElement("article");
            card.className = "card";
            const h = document.createElement("h2");
            h.textContent = "Hydrated SPA Card";
            const img = document.createElement("img");
            img.className = "thumb";
            img.setAttribute("src", "https://cdn.example.test/poster.jpg");
            img.setAttribute("alt", "Poster");
            card.appendChild(h);
            card.appendChild(img);
            root.appendChild(card);
        };
    "#;
    let chunk_js = "window.__chunkReady = true;";

    // Control: JS=OFF (HTML+CSS layout/paint only, zero JS executed)
    let parsed_off = parse_html5(spa_html);
    let scene_off = layout_document_v2(&parsed_off, "", &MediaEnv::new(1280, 720));
    let text_runs_off = scene_off
        .paint_cmds
        .iter()
        .filter(|c| matches!(c, PaintCmd::TextRun { text, .. } if !text.trim().is_empty()))
        .count();
    let draw_images_off = count_draw_images(&scene_off.paint_cmds);
    let dom_nodes_off = parsed_off.nodes.len();
    let paint_cmds_off = scene_off.paint_cmds.len();
    assert_eq!(text_runs_off, 0, "JS=OFF client-rendered SPA must have 0 text runs");
    assert_eq!(draw_images_off, 0, "JS=OFF client-rendered SPA must have 0 DrawImage cmds");

    // Treatment: JS=ON + bounded tick_event_loop turns
    let mut tab = BrowserTab::new(1280, 720);
    tab.set_cooperative_event_loop(true);
    tab.set_script_loader(FetchHook::new(move |url: &str| match url {
        "https://spa.example.test/bundle.js" => Ok(bundle_js.to_string()),
        "https://spa.example.test/cards-chunk.js" => Ok(chunk_js.to_string()),
        other => Err(format!("unexpected:{other}")),
    }));
    let rep = tab
        .load_page("https://spa.example.test/", spa_html, "", JsPolicy::default())
        .expect("load spa");
    assert!(rep.blocked_traps.is_empty(), "unexpected traps: {:?}", rep.blocked_traps);
    let _ = tab.tick_event_loop(0, 1280.0, 720.0, 50_000);

    let dom_nodes_on = tab.document().nodes.len();
    let paint_cmds_on = tab.layout().paint_cmds.len();
    let texts_on = paint_text_runs(&tab);
    let text_runs_on = texts_on.len();
    let draw_images_on = count_draw_images(&tab.layout().paint_cmds);

    assert!(texts_on.iter().any(|t| t == "Hydrated SPA Card"), "missing card: {texts_on:?}");
    assert!(tab.blocked_traps().is_empty());
    assert!(tab.hydration_faults().is_empty());
    assert_ne!(dom_nodes_on, dom_nodes_off);
    assert_ne!(paint_cmds_on, paint_cmds_off);
    assert_ne!(text_runs_on, text_runs_off);
    assert_ne!(draw_images_on, draw_images_off);
}

#[test]
fn law_dynamic_script_egress_block_fires_onerror_and_never_calls_loader() {
    let loader_calls = Arc::new(AtomicUsize::new(0));
    let calls_ref = Arc::clone(&loader_calls);

    let mut tab = BrowserTab::new(800, 600);
    tab.set_cooperative_event_loop(true);
    tab.set_script_loader(FetchHook::new(move |u: &str| {
        calls_ref.fetch_add(1, Ordering::AcqRel);
        Ok(format!("window.__pwned = '{u}';"))
    }));

    let html = r#"<!doctype html><html><body><div id="res">clean</div><script>
        window.__errHits = 0;
        window.__loadHits = 0;
        const bad = document.createElement("script");
        bad.src = "https://spa.example.test/tok_leak/evil.js";
        document.head.appendChild(bad);
        bad.onerror = function() { window.__errHits += 1; };
        bad.onload = function() { window.__loadHits += 1; };
    </script></body></html>"#;

    tab.load_page("https://spa.example.test/", html, "", JsPolicy::default())
        .expect("load");
    let _ = tab.tick_event_loop(0, 800.0, 600.0, 50_000);

    assert_eq!(loader_calls.load(Ordering::Acquire), 0);
    assert_eq!(tab.eval_zerojs("window.__errHits").expect("errHits"), JsVal::Num(1.0));
    assert_eq!(tab.eval_zerojs("window.__loadHits").expect("loadHits"), JsVal::Num(0.0));
    assert!(tab
        .blocked_traps()
        .iter()
        .any(|t| matches!(t, JsTrap::EgressBlocked(_))));
}
