//! Wave H18 Lane J1 laws: W3C Visual Viewport API (`VisualViewport : EventTarget`)
//! inheritance, identity stability, numeric geometry fields, and `Screen` separation.

use blindbrowser::agent_dom::BrowserTab;
use blindbrowser::{JsPolicy, JsVal};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn fresh_tab_sized(w: u32, h: u32) -> BrowserTab {
    let mut tab = BrowserTab::new(w, h);
    tab.set_cooperative_event_loop(true);
    let html = "<!doctype html><html><body><div id='root'>ok</div></body></html>";
    tab.load_page(
        "https://viewport.test/index.html",
        html,
        "",
        JsPolicy::browser_default(),
    )
    .expect("load base html");
    tab
}

fn fresh_tab() -> BrowserTab {
    fresh_tab_sized(1280, 720)
}

#[test]
fn visual_viewport_identity_geometry_and_event_target_inheritance() {
    let mut tab = fresh_tab();
    let res = tab.eval_zerojs(
        r#"
        (() => {
          const vv = window.visualViewport;
          return [
            vv === window.visualViewport,
            vv instanceof EventTarget,
            Object.getPrototypeOf(vv) === EventTarget.prototype,
            typeof vv.addEventListener,
            typeof vv.removeEventListener,
            typeof vv.dispatchEvent,
            vv.width,
            vv.height,
            vv.scale,
            vv.offsetLeft,
            vv.offsetTop,
            vv.pageLeft,
            vv.pageTop,
            window.screen instanceof EventTarget,
            window.screen === window.screen,
            window.screen.width,
            window.screen.height,
            window.screen.colorDepth
          ].join("|");
        })()
        "#,
    );
    assert_eq!(
        res,
        Ok(JsVal::Str(
            "true|true|true|function|function|function|1280|720|1|0|0|0|0|false|true|1280|720|24"
                .to_string()
        ))
    );
}

#[test]
fn visual_viewport_scroll_resize_dispatch_and_remove_counterfactual() {
    let mut tab = fresh_tab();
    let res = tab.eval_zerojs(
        r#"
        (() => {
          let scrollCalls = 0;
          let resizeCalls = 0;
          let targetMatched = false;
          let passiveType = "";
          const onScroll = (e) => {
            scrollCalls += 1;
            passiveType = e.type;
            targetMatched = e.target === window.visualViewport && e.currentTarget === window.visualViewport;
          };
          const onResize = () => {
            resizeCalls += 1;
          };
          window.visualViewport.addEventListener("scroll", onScroll, { passive: true });
          window.visualViewport.addEventListener("resize", onResize);
          const d1 = window.visualViewport.dispatchEvent(new Event("scroll"));
          const d2 = window.visualViewport.dispatchEvent(new Event("resize"));
          const beforeRemoveScroll = scrollCalls;
          const beforeRemoveResize = resizeCalls;

          window.visualViewport.removeEventListener("scroll", onScroll, { passive: true });
          window.visualViewport.removeEventListener("resize", onResize);
          const d3 = window.visualViewport.dispatchEvent(new Event("scroll"));
          const d4 = window.visualViewport.dispatchEvent(new Event("resize"));
          return [
            d1, d2, d3, d4,
            beforeRemoveScroll, scrollCalls,
            beforeRemoveResize, resizeCalls,
            targetMatched, passiveType
          ].join("|");
        })()
        "#,
    );
    assert_eq!(
        res,
        Ok(JsVal::Str(
            "true|true|true|true|1|1|1|1|true|scroll".to_string()
        ))
    );

    // Counterfactual: registering then removing before dispatch must yield 0 vs 1.
    let active = tab.eval_zerojs(
        r#"
        (() => {
          let n = 0;
          const fn = () => { n += 1; };
          window.visualViewport.addEventListener("scroll", fn);
          window.visualViewport.dispatchEvent(new Event("scroll"));
          window.visualViewport.removeEventListener("scroll", fn);
          return n;
        })()
        "#,
    );
    let removed = tab.eval_zerojs(
        r#"
        (() => {
          let n = 0;
          const fn = () => { n += 1; };
          window.visualViewport.addEventListener("scroll", fn);
          window.visualViewport.removeEventListener("scroll", fn);
          window.visualViewport.dispatchEvent(new Event("scroll"));
          return n;
        })()
        "#,
    );
    assert_eq!(active, Ok(JsVal::Num(1.0)));
    assert_eq!(removed, Ok(JsVal::Num(0.0)));
    assert_ne!(active, removed);
}

#[test]
fn visual_viewport_splitmix64_randomized_events_and_listeners() {
    let mut rng = 0x517C_C1B7_2722_0A95u64;
    let pool = ["scroll", "resize", "vv_alpha", "vv_beta", "vv_gamma"];
    for _ in 0..16 {
        let mut tab = fresh_tab();
        let ev_idx = (splitmix64(&mut rng) as usize) % pool.len();
        let other_idx = (ev_idx + 1 + ((splitmix64(&mut rng) as usize) % (pool.len() - 1))) % pool.len();
        let ev_name = pool[ev_idx];
        let other_name = pool[other_idx];
        let keep_count = 1 + ((splitmix64(&mut rng) as usize) % 4);
        let drop_count = 1 + ((splitmix64(&mut rng) as usize) % 3);
        let dispatches = 1 + ((splitmix64(&mut rng) as usize) % 3);

        let script = format!(
            r#"
            (() => {{
              const vv = window.visualViewport;
              let kept = 0;
              let dropped = 0;
              let unrelated = 0;
              const dropFns = [];
              for (let i = 0; i < {keep_count}; i++) {{
                vv.addEventListener("{ev_name}", () => {{ kept += 1; }}, {{ passive: true }});
              }}
              for (let i = 0; i < {drop_count}; i++) {{
                const cb = () => {{ dropped += 1; }};
                dropFns.push(cb);
                vv.addEventListener("{ev_name}", cb);
              }}
              vv.addEventListener("{other_name}", () => {{ unrelated += 1; }});
              for (const cb of dropFns) {{
                vv.removeEventListener("{ev_name}", cb);
              }}
              for (let i = 0; i < {dispatches}; i++) {{
                vv.dispatchEvent(new Event("{ev_name}"));
              }}
              return kept + "|" + dropped + "|" + unrelated;
            }})()
            "#
        );
        let expected_kept = keep_count * dispatches;
        let out = tab.eval_zerojs(&script);
        assert_eq!(out, Ok(JsVal::Str(format!("{expected_kept}|0|0"))));
        assert_ne!(expected_kept, 0);
    }
}

#[test]
fn visual_viewport_tearoff_methods_and_listener_isolation() {
    let mut tab = fresh_tab();
    let res = tab.eval_zerojs(
        r#"
        (() => {
          const vv = window.visualViewport;
          const et = new EventTarget();
          let vvHits = 0;
          let etHits = 0;
          const onVv = () => { vvHits += 1; };
          const onEt = () => { etHits += 1; };
          EventTarget.prototype.addEventListener.call(vv, "scroll", onVv);
          et.addEventListener("scroll", onEt);
          EventTarget.prototype.dispatchEvent.call(vv, new Event("scroll"));
          EventTarget.prototype.removeEventListener.call(vv, "scroll", onVv);
          EventTarget.prototype.dispatchEvent.call(vv, new Event("scroll"));
          return [vvHits, etHits].join("|");
        })()
        "#,
    );
    assert_eq!(res, Ok(JsVal::Str("1|0".to_string())));
}

#[test]
fn visual_viewport_tracks_live_size_and_resize_preserving_identity() {
    let probe = r#"
        (() => {
          const vv = window.visualViewport;
          return [
            vv.width,
            vv.height,
            vv.width === window.innerWidth,
            vv.height === window.innerHeight,
            window.screen.width,
            window.screen.height
          ].join("|");
        })()
    "#;
    let mut tab_default = fresh_tab_sized(1280, 720);
    let mut tab_mobile = fresh_tab_sized(866, 844);
    let out_default = tab_default.eval_zerojs(probe);
    let out_mobile = tab_mobile.eval_zerojs(probe);
    assert_eq!(out_default, Ok(JsVal::Str("1280|720|true|true|1280|720".to_string())));
    assert_eq!(out_mobile, Ok(JsVal::Str("866|844|true|true|1280|720".to_string())));
    assert_ne!(out_default, out_mobile);

    let setup = tab_mobile.eval_zerojs(
        r#"
        (() => {
          globalThis.__vvRef = window.visualViewport;
          globalThis.__vvHits = 0;
          window.visualViewport.addEventListener("resize", () => {
            globalThis.__vvHits += 1;
          });
          return globalThis.__vvRef.width + "|" + globalThis.__vvRef.height;
        })()
        "#,
    );
    assert_eq!(setup, Ok(JsVal::Str("866|844".to_string())));

    let mut rng = 0x243F_6A88_85A3_08D3u64;
    for i in 1..=8u32 {
        let mut w = 320 + ((splitmix64(&mut rng) as u32) % 2200);
        let mut h = 480 + ((splitmix64(&mut rng) as u32) % 1400);
        if w == 1280 {
            w = 1281;
        }
        if h == 720 {
            h = 721;
        }
        tab_mobile.set_viewport(w, h);
        let after = tab_mobile.eval_zerojs(
            r#"
            (() => {
              const vv = window.visualViewport;
              vv.dispatchEvent(new Event("resize"));
              return [
                vv === globalThis.__vvRef,
                vv.width,
                vv.height,
                vv.width === window.innerWidth,
                vv.height === window.innerHeight,
                globalThis.__vvHits
              ].join("|");
            })()
            "#,
        );
        assert_eq!(after, Ok(JsVal::Str(format!("true|{w}|{h}|true|true|{i}"))));
        assert_ne!(after, out_default);
    }
}
