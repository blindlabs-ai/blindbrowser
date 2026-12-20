#![forbid(unsafe_code)]

//! WHATWG DOM Sec 2.9 event-path separation (`Window` vs `Document` distinct
//! `EventTarget`s, `event.type != "load"` window path exclusion) and O(1)
//! event-listener deduplication / `once` synchronization laws.

use blindbrowser::{BrowserTab, FetchHook, JsPolicy, JsVal};
use std::time::Instant;

fn splitmix64(state: &mut u64) -> u64 {
    let mut z = {
        *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        *state
    };
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn eval_num(tab: &mut BrowserTab, expr: &str) -> f64 {
    match tab.eval_zerojs(expr).expect("eval_num") {
        JsVal::Num(n) => n,
        other => panic!("expected Num for `{expr}`, got {other:?}"),
    }
}

fn eval_bool(tab: &mut BrowserTab, expr: &str) -> bool {
    match tab.eval_zerojs(expr).expect("eval_bool") {
        JsVal::Bool(b) => b,
        other => panic!("expected Bool for `{expr}`, got {other:?}"),
    }
}

fn make_script_loader(count: usize) -> FetchHook {
    let _ = count;
    FetchHook::new(move |url: &str| {
        if url.starts_with("https://cdn.example.test/s_") && url.ends_with(".js") {
            let tag = url
                .trim_start_matches("https://cdn.example.test/s_")
                .trim_end_matches(".js");
            Ok(format!("window.__scriptsLoaded.push('{tag}');"))
        } else {
            Err(format!("unexpected_url:{url}"))
        }
    })
}

#[test]
fn law1_window_load_capture_ignores_script_loads_but_captures_non_load() {
    let mut tags = String::new();
    for i in 0..14 {
        tags.push_str(&format!(
            "<script src=\"https://cdn.example.test/s_{i}.js\"></script>\n"
        ));
    }
    let html = format!(
        r#"<!doctype html><html><body>
  <button id="btn">go</button>
  <script>
    window.__scriptsLoaded = [];
    window.__winLoadDuringLoading = 0;
    window.__winLoadComplete = 0;
    window.__bombCount = 0;
    window.__dclWinCap = 0;
    window.__dclWinBub = 0;
    window.__dclDoc = 0;
    window.__dclWinTargetIsDoc = false;
    window.__dclWinCurrIsWin = false;
    window.__dclDocCurrIsDoc = false;
    window.__dclPhaseOrder = [];
    window.__winClickCap = 0;
    window.__winClickTargetIsBtn = false;
    window.__winClickCurrIsWin = false;
    window.__winClickThisIsWin = false;
    window.__winClickPhase = -1;

    window.addEventListener("load", function(ev) {{
      if (document.readyState !== "complete") {{
        window.__winLoadDuringLoading += 1;
        if (window.__bombCount < 32) {{
          window.__bombCount += 1;
          const sc = document.createElement("script");
          sc.src = "https://cdn.example.test/s_bomb_" + window.__bombCount + ".js";
          document.head.appendChild(sc);
        }}
      }} else {{
        window.__winLoadComplete += 1;
        window.__winLoadCurrIsWin = (ev.currentTarget === window);
        window.__winLoadThisIsWin = (this === window);
      }}
    }}, true);

    window.addEventListener("DOMContentLoaded", function(ev) {{
      window.__dclWinCap += 1;
      window.__dclPhaseOrder.push("wcap:" + ev.eventPhase);
      window.__dclWinTargetIsDoc = (ev.target === document);
      window.__dclWinCurrIsWin = (ev.currentTarget === window);
    }}, true);
    document.addEventListener("DOMContentLoaded", function(ev) {{
      window.__dclDoc += 1;
      window.__dclPhaseOrder.push("doc:" + ev.eventPhase);
      window.__dclDocCurrIsDoc = (ev.currentTarget === document);
    }}, false);
    window.addEventListener("DOMContentLoaded", function(ev) {{
      window.__dclWinBub += 1;
      window.__dclPhaseOrder.push("wbub:" + ev.eventPhase);
    }}, false);

    window.addEventListener("click", function(ev) {{
      window.__winClickCap += 1;
      window.__winClickTargetIsBtn = (ev.target === document.getElementById("btn"));
      window.__winClickCurrIsWin = (ev.currentTarget === window);
      window.__winClickThisIsWin = (this === window);
      window.__winClickPhase = ev.eventPhase;
    }}, true);
  </script>
  {tags}
</body></html>"#
    );

    let start = Instant::now();
    let mut tab = BrowserTab::new(1024, 768);
    tab.set_cooperative_event_loop(true);
    tab.set_script_loader(make_script_loader(14));
    tab.load_page("https://app.example.test/", &html, "", JsPolicy::default())
        .expect("load_page");

    let during_loading = eval_num(&mut tab, "window.__winLoadDuringLoading");
    let bomb_count = eval_num(&mut tab, "window.__bombCount");
    let scripts_loaded = eval_num(&mut tab, "window.__scriptsLoaded.length");
    assert_eq!(scripts_loaded, 14.0, "all 14 script tags must execute");
    assert_eq!(
        during_loading, 0.0,
        "window capture load listener must NOT fire for script load events"
    );
    assert_eq!(bomb_count, 0.0, "beacon-style 2^N load bomb must be 0");
    assert!(
        start.elapsed().as_millis() < 2000,
        "14 script loads must finish promptly, took {:?}",
        start.elapsed()
    );

    // Transition through interactive -> DOMContentLoaded -> complete -> window load.
    let _ = tab.tick_event_loop(0, 1024.0, 768.0, 50_000);
    let _ = tab.tick_event_loop(16, 1024.0, 768.0, 50_000);

    assert_eq!(eval_num(&mut tab, "window.__winLoadDuringLoading"), 0.0);
    assert_eq!(eval_num(&mut tab, "window.__winLoadComplete"), 1.0);
    assert!(eval_bool(&mut tab, "window.__winLoadCurrIsWin"));
    assert!(eval_bool(&mut tab, "window.__winLoadThisIsWin"));
    assert_eq!(eval_num(&mut tab, "window.__dclWinCap"), 1.0);
    assert_eq!(eval_num(&mut tab, "window.__dclDoc"), 1.0);
    assert_eq!(eval_num(&mut tab, "window.__dclWinBub"), 1.0);
    assert!(eval_bool(&mut tab, "window.__dclWinTargetIsDoc"));
    assert!(eval_bool(&mut tab, "window.__dclWinCurrIsWin"));
    assert!(eval_bool(&mut tab, "window.__dclDocCurrIsDoc"));
    let dcl_order = tab.eval_zerojs("window.__dclPhaseOrder.join(',')").unwrap();
    assert_eq!(dcl_order, JsVal::Str("wcap:1,doc:2,wbub:3".to_string()));

    // Counterfactual: non-"load" event on child element MUST still reach window capture listener.
    let _ = tab
        .eval_zerojs(
            "document.getElementById('btn').dispatchEvent(new Event('click', { bubbles: true }));",
        )
        .expect("dispatch click");
    let click_cap = eval_num(&mut tab, "window.__winClickCap");
    assert_ne!(
        click_cap, during_loading,
        "non-load capture on window must differ from excluded script load"
    );
    assert_eq!(click_cap, 1.0);
    assert!(eval_bool(&mut tab, "window.__winClickTargetIsBtn"));
    assert!(eval_bool(&mut tab, "window.__winClickCurrIsWin"));
    assert!(eval_bool(&mut tab, "window.__winClickThisIsWin"));
    assert_eq!(eval_num(&mut tab, "window.__winClickPhase"), 1.0);
}

#[test]
fn law2_window_and_document_load_distinct_and_splitmix_counterfactual() {
    let html = r#"<!doctype html><html><body>
  <div id="box"></div>
  <script>
    window.__winLoad = 0;
    window.__winOnload = 0;
    window.__docLoad = 0;
    window.__winOther = 0;
    window.__docOther = 0;
    window.__winLoadSeenBeforeComplete = 0;

    window.addEventListener("load", function() {
      if (document.readyState !== "complete") {
        window.__winLoadSeenBeforeComplete += 1;
      }
      window.__winLoad += 1;
    }, true);
    window.onload = function() {
      window.__winOnload += 1;
    };
    document.addEventListener("load", function() {
      window.__docLoad += 1;
    }, true);
  </script>
  <script src="https://cdn.example.test/s_0.js"></script>
  <script src="https://cdn.example.test/s_1.js"></script>
</body></html>"#;

    let mut tab = BrowserTab::new(1024, 768);
    tab.set_cooperative_event_loop(true);
    tab.set_script_loader(make_script_loader(2));
    tab.load_page("https://app.example.test/sep", html, "", JsPolicy::default())
        .expect("load_page");

    assert_eq!(eval_num(&mut tab, "window.__winLoad"), 0.0);
    assert_eq!(eval_num(&mut tab, "window.__winOnload"), 0.0);
    assert_eq!(eval_num(&mut tab, "window.__docLoad"), 0.0);

    let _ = tab.tick_event_loop(0, 1024.0, 768.0, 50_000);
    let _ = tab.tick_event_loop(16, 1024.0, 768.0, 50_000);

    assert_eq!(eval_num(&mut tab, "window.__winLoadSeenBeforeComplete"), 0.0);
    assert_eq!(eval_num(&mut tab, "window.__winLoad"), 1.0);
    assert_eq!(eval_num(&mut tab, "window.__winOnload"), 1.0);
    assert_eq!(
        eval_num(&mut tab, "window.__docLoad"),
        0.0,
        "document load listener must NOT alias window load"
    );

    // Document "load" does not propagate to window.
    let _ = tab
        .eval_zerojs("document.dispatchEvent(new Event('load', { bubbles: true }));")
        .expect("doc load");
    assert_eq!(eval_num(&mut tab, "window.__docLoad"), 1.0);
    assert_eq!(eval_num(&mut tab, "window.__winLoad"), 1.0);

    // Window "load" does not propagate to document.
    let _ = tab
        .eval_zerojs("window.dispatchEvent(new Event('load'));")
        .expect("win load");
    assert_eq!(eval_num(&mut tab, "window.__docLoad"), 1.0);
    assert_eq!(eval_num(&mut tab, "window.__winLoad"), 2.0);

    // SplitMix64 counterfactual across 8 distinct non-"load" event names.
    let mut rng = 0x2026_1220_CAFE_BABEu64;
    for _ in 0..8 {
        let ev = format!("evt_{:x}", splitmix64(&mut rng) & 0xFFFF_FFFF);
        let script = format!(
            r#"
            (function() {{
              let w = 0, d = 0;
              window.addEventListener("{ev}", function() {{ w += 1; }}, true);
              document.addEventListener("{ev}", function() {{ d += 1; }}, false);
              document.dispatchEvent(new Event("{ev}", {{ bubbles: false }}));
              const wAfterDoc = w;
              window.dispatchEvent(new Event("{ev}", {{ bubbles: true }}));
              return wAfterDoc + ":" + d + ":" + w;
            }})()
            "#
        );
        let res = tab.eval_zerojs(&script).expect("splitmix event");
        assert_eq!(
            res,
            JsVal::Str("1:1:2".to_string()),
            "non-load `{ev}` must reach window from document but not vice versa"
        );
    }
}

#[test]
fn law3_o1_listener_dedup_scaling_and_once_reregister() {
    let html = r#"<!doctype html><html><body><div id="t"></div></body></html>"#;
    let mut tab = BrowserTab::new(1024, 768);
    let policy = JsPolicy {
        max_fuel: 20_000_000,
        ..JsPolicy::default()
    };
    tab.load_page("https://app.example.test/dedup", html, "", policy)
        .expect("load_page");

    // Duplicate registration, opposite capture flag, remove & re-register, and once sync.
    let check = tab
        .eval_zerojs(
            r#"
            (function() {
              const t = document.getElementById("t");
              let calls = 0;
              function h() { calls += 1; }
              t.addEventListener("ping", h, false);
              t.addEventListener("ping", h, false);
              t.dispatchEvent(new Event("ping"));
              const afterDup = calls;

              t.addEventListener("ping", h, true);
              t.dispatchEvent(new Event("ping"));
              const afterBoth = calls;

              t.removeEventListener("ping", h, false);
              t.dispatchEvent(new Event("ping"));
              const afterRemFalse = calls;

              t.addEventListener("ping", h, false);
              t.dispatchEvent(new Event("ping"));
              const afterReAdd = calls;

              let onceCalls = 0;
              function o() { onceCalls += 1; }
              t.addEventListener("pong", o, { once: true });
              t.dispatchEvent(new Event("pong"));
              t.dispatchEvent(new Event("pong"));
              const onceFirst = onceCalls;
              t.addEventListener("pong", o, { once: true });
              t.dispatchEvent(new Event("pong"));
              const onceReReg = onceCalls;

              return [afterDup, afterBoth, afterRemFalse, afterReAdd, onceFirst, onceReReg].join(",");
            })()
            "#,
        )
        .expect("dedup & once");
    assert_eq!(check, JsVal::Str("1,3,4,6,1,2".to_string()));

    // O(1) dedup scaling: 5,000 distinct listeners must complete in < 50 ms.
    let t0 = Instant::now();
    let count = tab
        .eval_zerojs(
            r#"
            (function() {
              function noop() {}
              for (let i = 0; i < 5000; i += 1) {
                window.addEventListener("ev_" + i, noop, false);
              }
              // Re-registering duplicates should stay O(1) no-ops.
              for (let i = 0; i < 5000; i += 10) {
                window.addEventListener("ev_" + i, noop, false);
              }
              return 5000;
            })()
            "#,
        )
        .expect("5000 listeners");
    let elapsed = t0.elapsed();
    assert_eq!(count, JsVal::Num(5000.0));
    assert!(
        elapsed.as_millis() < 50,
        "registering 5,000 distinct listeners must take < 50 ms, took {elapsed:?}"
    );
    assert_eq!(
        tab.vm_mut().listeners.len(),
        5002,
        "expected 5000 ev_* + 2 ping listeners (once pong evicted), no duplicates"
    );
}

#[test]
fn law4_composed_path_window_inclusion_rule() {
    let html = r#"<!doctype html><html><body><div id="p"><button id="c">ok</button></div></body></html>"#;
    let mut tab = BrowserTab::new(1024, 768);
    tab.load_page("https://app.example.test/path", html, "", JsPolicy::default())
        .expect("load_page");

    let res = tab
        .eval_zerojs(
            r#"
            (function() {
              const c = document.getElementById("c");
              let clickHasWin = false;
              let clickLastIsWin = false;
              let loadHasWin = false;
              let winLoadLen = -1;
              let winLoadOnlyWin = false;

              c.addEventListener("click", function(ev) {
                const p = ev.composedPath();
                clickHasWin = p.indexOf(window) >= 0;
                clickLastIsWin = p[p.length - 1] === window;
              });
              c.addEventListener("load", function(ev) {
                const p = ev.composedPath();
                loadHasWin = p.indexOf(window) >= 0;
              });
              window.addEventListener("load", function(ev) {
                const p = ev.composedPath();
                winLoadLen = p.length;
                winLoadOnlyWin = p[0] === window;
              });

              c.dispatchEvent(new Event("click", { bubbles: true }));
              c.dispatchEvent(new Event("load", { bubbles: false }));
              window.dispatchEvent(new Event("load", { bubbles: false }));
              return [clickHasWin, clickLastIsWin, loadHasWin, winLoadLen, winLoadOnlyWin].join(",");
            })()
            "#,
        )
        .expect("composedPath");
    assert_eq!(res, JsVal::Str("true,true,false,1,true".to_string()));
}
