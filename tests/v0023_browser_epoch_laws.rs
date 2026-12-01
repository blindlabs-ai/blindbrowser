//! Counterfactual laws for v0.0.2.3 Lane C:
//! 1. Universal EffectEpoch settler (monotone contraction, quiescent 0-cycle, <40us noop click)
//! 2. ES module graph + importmap (bare/scoped/relative subdirs/cycles/trap alias restore/nomodule)
//! 3. Closed-loop IntersectionObserver (rootMargin/threshold -> lazy img/picture) + ResizeObserver + matchMedia
//! 4. Unified nonzero/evenodd SVG rasterizer (hollow compound path, S/s/T/t, 1e-5, packed arc flags, style, transform)

use blindbrowser::agent_dom::BrowserTab;
use blindbrowser::css_layout::{ColorRgba, PaintCmd};
use blindbrowser::reg_vm::RegVm;
use blindbrowser::svg_raster::rasterize_svg_rgba;
use blindbrowser::{JsPolicy, JsVal};
use std::time::Instant;

fn rgba_alpha_at(rgba: &[u8], width: u32, x: u32, y: u32) -> u8 {
    let idx = ((y as usize) * (width as usize) + (x as usize)) * 4 + 3;
    rgba[idx]
}

#[test]
fn universal_effect_epoch_settler_monotone_quiescent_and_noop_fast_path() {
    let html = r#"<!doctype html><html><body style="margin:0;">
      <div id="vis" style="width:120px;height:40px;">vis</div>
      <div id="box" style="width:100px;height:40px;">box</div>
      <button id="noop">Noop</button>
      <script>
        let ioCount = 0;
        const sizes = [];
        const io = new IntersectionObserver((entries) => {
          for (const e of entries) {
            if (e.isIntersecting) { ioCount = ioCount + 1; }
          }
        });
        io.observe(document.getElementById("vis"));

        const ro = new ResizeObserver((entries) => {
          for (const e of entries) {
            sizes.push(e.contentRect.width + "x" + e.contentRect.height);
          }
        });
        ro.observe(document.getElementById("box"));

        document.getElementById("noop").addEventListener("click", () => {});
      </script>
    </body></html>"#;

    let mut tab = BrowserTab::new(1024, 720);
    tab.set_cooperative_event_loop(true);
    tab.load_page("https://epoch.blindlabs.test/", html, "", JsPolicy::default())
        .expect("load_page");

    // Immediately after load_page(): stage_last_seen[3][LAYOUT=4] == 0 while effect_epoch[LAYOUT=4] >= 1.
    assert_eq!(tab.stage_last_seen()[3][4], 0);
    assert!(tab.effect_epoch()[4] >= 1);
    assert_eq!(tab.eval_zerojs("ioCount").expect("ioCount0"), JsVal::Num(0.0));

    let c1 = tab.settle_universal_frame(8);
    assert!(c1 >= 1, "initial settle must run observers");
    assert_eq!(tab.stage_last_seen()[3][4], tab.effect_epoch()[4]);
    assert!(tab.stage_run_counts()[3] >= 1);
    assert_eq!(tab.eval_zerojs("ioCount").expect("ioCount1"), JsVal::Num(1.0));
    let sizes1 = tab.eval_zerojs("sizes.join('|')").expect("sizes1");
    assert_eq!(sizes1, JsVal::Str("100x40".to_string()));

    // Quiescent counterfactual: second settle returns 0 cycles and does not advance stage_run_counts.
    let counts_before = tab.stage_run_counts();
    let c2 = tab.settle_universal_frame(8);
    assert_eq!(c2, 0, "quiescent frame must take 0 cycles");
    assert_ne!(c1, c2);
    assert_eq!(tab.stage_run_counts(), counts_before);

    // Mutate layout width and verify settler triggers ResizeObserver and converges back to 0.
    tab.eval_zerojs("document.getElementById('box').style.width = '240px';")
        .expect("mutate width");
    let c3 = tab.settle_universal_frame(8);
    assert!(c3 >= 1);
    let sizes2 = tab.eval_zerojs("sizes.join('|')").expect("sizes2");
    assert_eq!(sizes2, JsVal::Str("100x40|240x40".to_string()));
    assert_ne!(sizes1, sizes2);
    assert_eq!(tab.settle_universal_frame(8), 0);

    // Clean noop click must remain < 40 us with zero DOM/CSS/LAYOUT epoch drift.
    let noop_id = tab.document().get_element_by_id("noop").expect("noop");
    let _ = tab.click_node(noop_id).expect("warmup click");
    let epochs_before = tab.effect_epoch();
    let t0 = Instant::now();
    let _ = tab.click_node(noop_id).expect("timed noop click");
    let elapsed_us = t0.elapsed().as_micros();
    assert!(elapsed_us < 40, "noop click took {elapsed_us} us");
    assert_eq!(tab.effect_epoch()[1], epochs_before[1]);
    assert_eq!(tab.effect_epoch()[2], epochs_before[2]);
    assert_eq!(tab.effect_epoch()[4], epochs_before[4]);
}

#[test]
fn es_module_graph_importmap_cycles_alias_restore_and_nomodule_counterfactual() {
    let html = r#"<!doctype html><html><head>
      <script type="importmap">
        {
          "imports": {
            "shared": "/lib/shared.js"
          },
          "scopes": {
            "/v1/": { "pkg": "/v1/pkg.js" },
            "/v2/": { "pkg": "/v2/pkg.js" },
            "/trap/": { "pkg": "/v1/pkg.js" }
          }
        }
      </script>
      <script>window.__log = ["c1"];</script>
      <script nomodule>window.__log.push("nomod_classic_bad");</script>
      <script type="module" nomodule>window.__modNomod = "kept";</script>
      <script type="module" src="/a/entry.js"></script>
      <script type="module" src="/b/entry.js"></script>
      <script type="module" src="/v1/app.js"></script>
      <script type="module" src="/trap/bad.js"></script>
      <script type="module" src="/v2/app.js"></script>
      <script type="module" src="/cyc/a.js"></script>
      <script>window.__log.push("c2");</script>
    </head><body><div id="out"></div></body></html>"#;

    let mut tab = BrowserTab::new(800, 600);
    tab.load_page("https://esm.blindlabs.test/index.html", html, "", JsPolicy::default())
        .expect("load modules");

    // Classic <script nomodule> skipped while document order c1,c2 and <script type="module" nomodule> kept.
    assert_eq!(
        tab.eval_zerojs("window.__log.join(',')").expect("log"),
        JsVal::Str("c1,c2".to_string())
    );
    assert_eq!(
        tab.eval_zerojs("window.__modNomod").expect("modNomod"),
        JsVal::Str("kept".to_string())
    );

    // Counterfactual: classic script WITHOUT nomodule executes.
    let mut tab_classic = BrowserTab::new(800, 600);
    tab_classic
        .load_page(
            "https://esm.blindlabs.test/classic.html",
            r#"<script>window.__ran = 1;</script>"#,
            "",
            JsPolicy::default(),
        )
        .expect("load classic");
    assert_ne!(
        tab_classic.eval_zerojs("window.__ran").expect("ran"),
        tab.eval_zerojs("typeof window.__nomod_classic_bad").expect("skipped")
    );

    let pending0 = tab.pending_module_urls();
    assert_eq!(
        pending0,
        vec![
            "https://esm.blindlabs.test/a/entry.js",
            "https://esm.blindlabs.test/b/entry.js",
            "https://esm.blindlabs.test/v1/app.js",
            "https://esm.blindlabs.test/trap/bad.js",
            "https://esm.blindlabs.test/v2/app.js",
            "https://esm.blindlabs.test/cyc/a.js",
        ]
    );

    // Deliver /a/entry.js and /b/entry.js: both import "./util.js" and bare "shared".
    // Verify deduplication of "https://esm.blindlabs.test/lib/shared.js" in pending_module_urls().
    tab.deliver_module_source(
        "https://esm.blindlabs.test/a/entry.js",
        r#"import { u } from "./util.js"; import { s } from "shared"; window.__aRes = u + ":" + s;"#,
    );
    tab.deliver_module_source(
        "https://esm.blindlabs.test/b/entry.js",
        r#"import { u } from "./util.js"; import { s } from "shared"; window.__bRes = u + ":" + s;"#,
    );
    let pending1 = tab.pending_module_urls();
    assert_eq!(
        pending1.iter().filter(|u| u.as_str() == "https://esm.blindlabs.test/lib/shared.js").count(),
        1,
        "shared bare dependency must be deduplicated"
    );

    // Delivering a blocked dependency bumps NET without bumping ESM; duplicate delivery bumps neither.
    let ep_before_dup = tab.effect_epoch();
    tab.deliver_module_source("https://esm.blindlabs.test/a/util.js", "export const u = 'dirA';");
    let ep_after_first = tab.effect_epoch();
    assert!(ep_after_first[0] > ep_before_dup[0], "NET epoch must bump on first store");
    assert_eq!(ep_after_first[3], ep_before_dup[3], "ESM must wait until shared.js arrives");
    tab.deliver_module_source("https://esm.blindlabs.test/a/util.js", "export const u = 'dirA';");
    assert_eq!(
        tab.effect_epoch(),
        ep_after_first,
        "duplicate module delivery must not bump NET or ESM"
    );

    tab.deliver_module_source("https://esm.blindlabs.test/b/util.js", "export const u = 'dirB';");
    let ep_pre_shared = tab.effect_epoch();
    tab.deliver_module_source("https://esm.blindlabs.test/lib/shared.js", "export const s = 'S';");
    let ep_post_shared = tab.effect_epoch();
    assert!(ep_post_shared[3] > ep_pre_shared[3], "ESM epoch must bump once unblocked");

    let a_res = tab.eval_zerojs("window.__aRes").expect("aRes");
    let b_res = tab.eval_zerojs("window.__bRes").expect("bRes");
    assert_eq!(a_res, JsVal::Str("dirA:S".to_string()));
    assert_eq!(b_res, JsVal::Str("dirB:S".to_string()));
    assert_ne!(a_res, b_res, "relative ./util.js across /a/ and /b/ must not collide");

    // Scoped importmap + exception-safe alias restore on JsTrap:
    // /trap/bad.js maps "pkg" -> /v1/pkg.js and throws; /v2/app.js must still resolve "pkg" -> /v2/pkg.js.
    tab.deliver_module_source("https://esm.blindlabs.test/v1/pkg.js", "export const v = 'V1';");
    tab.deliver_module_source("https://esm.blindlabs.test/v2/pkg.js", "export const v = 'V2';");
    tab.deliver_module_source(
        "https://esm.blindlabs.test/v1/app.js",
        r#"import { v } from "pkg"; window.__v1 = v;"#,
    );
    tab.deliver_module_source(
        "https://esm.blindlabs.test/trap/bad.js",
        r#"import { v } from "pkg"; window.__trapSeen = v; throw new Error("trap_boom");"#,
    );
    tab.deliver_module_source(
        "https://esm.blindlabs.test/v2/app.js",
        r#"import { v } from "pkg"; window.__v2 = v;"#,
    );
    assert_eq!(tab.eval_zerojs("window.__v1").expect("v1"), JsVal::Str("V1".to_string()));
    assert_eq!(tab.eval_zerojs("window.__trapSeen").expect("trapSeen"), JsVal::Str("V1".to_string()));
    assert_eq!(tab.eval_zerojs("window.__v2").expect("v2"), JsVal::Str("V2".to_string()));
    assert_ne!(
        tab.eval_zerojs("window.__v1").expect("v1"),
        tab.eval_zerojs("window.__v2").expect("v2")
    );
    assert!(!tab.load_page_faults().is_empty(), "trap in bad.js must be recorded");

    // Cyclic imports (/cyc/a.js <-> /cyc/b.js) terminate cleanly via visiting cycle guard.
    tab.deliver_module_source(
        "https://esm.blindlabs.test/cyc/a.js",
        r#"import { bTag } from "./b.js"; export const aTag = "A"; window.__cycOut = aTag + ":" + bTag;"#,
    );
    tab.deliver_module_source(
        "https://esm.blindlabs.test/cyc/b.js",
        r#"import * as aNs from "./a.js"; export const bTag = "B(" + typeof aNs + ")";"#,
    );
    assert_eq!(
        tab.eval_zerojs("window.__cycOut").expect("cycOut"),
        JsVal::Str("A:B(object)".to_string())
    );
    assert!(tab.pending_module_urls().is_empty());
}

#[test]
fn closed_loop_observers_lazy_images_and_match_media_counterfactual() {
    // 1. Bare RegVm counterfactual: matchMedia must return false for min-width and dark mode.
    let mut bare_vm = RegVm::new(JsPolicy::default());
    bare_vm.install_web_apis();
    let bare_mw = bare_vm
        .eval_ts("matchMedia('(min-width: 1px)').matches")
        .map(|w| bare_vm.word_to_jsval(w))
        .expect("bare mw");
    let bare_dk = bare_vm
        .eval_ts("matchMedia('(prefers-color-scheme: dark)').matches")
        .map(|w| bare_vm.word_to_jsval(w))
        .expect("bare dk");
    assert_eq!(bare_mw, JsVal::Bool(false));
    assert_eq!(bare_dk, JsVal::Bool(false));

    // 2. Closed-loop IntersectionObserver (rootMargin + threshold) -> lazy <img> & <picture><source> fetch
    //    + matchMedia ("change" listener on set_prefers_dark and set_viewport + @media CSS re-eval).
    let css = r#"
      #banner { color: rgb(10, 20, 30); }
      @media (prefers-color-scheme: dark) {
        #banner { color: rgb(240, 245, 250); }
      }
    "#;
    let html = r#"<!doctype html><html><body style="margin:0;">
      <div id="banner" style="height:40px;">Header</div>
      <img id="hero" src="/hero.png" style="display:block;width:100px;height:40px;">
      <img id="lazy" data-src="/lazy.png" style="display:block;width:100px;height:40px;">
      <picture id="pic" style="display:block;width:100px;height:40px;">
        <source id="psrc" data-srcset="/lazy.webp 1x, /lazy2.webp 2x">
        <img id="pimg" src="/fallback.png" style="display:block;width:100px;height:40px;">
      </picture>
      <div id="near" style="margin-top:680px;width:100px;height:40px;">near</div>
      <img id="far" data-src="/far.png" style="display:block;margin-top:4000px;width:100px;height:40px;">
      <script>
        let nearZeroMargin = "unset";
        let nearWithMargin = "unset";
        let farSeen = "unset";
        let halfFired = false;

        const ioZero = new IntersectionObserver((entries) => {
          for (const e of entries) {
            if (e.target.id === "near") { nearZeroMargin = String(e.isIntersecting); }
          }
        });
        ioZero.observe(document.getElementById("near"));

        const ioMargin = new IntersectionObserver((entries) => {
          for (const e of entries) {
            if (e.target.id === "near") { nearWithMargin = String(e.isIntersecting); }
            if (e.target.id === "far") { farSeen = String(e.isIntersecting); }
            if (e.target.id === "lazy" && e.isIntersecting) {
              halfFired = e.intersectionRatio >= 0.5;
              const el = e.target;
              el.setAttribute("src", el.getAttribute("data-src"));
            }
            if (e.target.id === "pic" && e.isIntersecting) {
              const s = document.getElementById("psrc");
              s.setAttribute("srcset", s.getAttribute("data-srcset"));
            }
          }
        }, { rootMargin: "200px 0px", threshold: [0.0, 0.5, 1.0] });
        ioMargin.observe(document.getElementById("near"));
        ioMargin.observe(document.getElementById("far"));
        ioMargin.observe(document.getElementById("lazy"));
        ioMargin.observe(document.getElementById("pic"));

        const darkEvents = [];
        const mqlDark = matchMedia("(prefers-color-scheme: dark)");
        mqlDark.addEventListener("change", (ev) => {
          darkEvents.push("evt:" + ev.matches);
        });
        mqlDark.addListener((ev) => {
          darkEvents.push("legacy:" + ev.matches);
        });

        const vpEvents = [];
        const mqlWide = matchMedia("(min-width: 1200px)");
        mqlWide.addEventListener("change", (ev) => {
          vpEvents.push(String(ev.matches));
        });
      </script>
    </body></html>"#;

    let mut tab = BrowserTab::new(1024, 720);
    tab.set_cooperative_event_loop(true);
    tab.load_page("https://media.blindlabs.test/", html, css, JsPolicy::default())
        .expect("load media");

    // Initial static <img>/<picture> URLs must NOT trigger eager fetches during load_page().
    assert!(tab.take_pending_fetches().is_empty());
    assert_eq!(
        tab.eval_zerojs("mqlDark.matches + '|' + mqlWide.matches").expect("mql init"),
        JsVal::Str("false|false".to_string())
    );
    assert_eq!(
        tab.eval_zerojs("matchMedia('(min-width: 1px)').matches").expect("tab mw"),
        JsVal::Bool(true)
    );
    assert_ne!(
        bare_mw,
        tab.eval_zerojs("matchMedia('(min-width: 1px)').matches").expect("tab mw2")
    );

    let light_banner_color = tab.layout().paint_cmds.iter().find_map(|cmd| match cmd {
        PaintCmd::TextRun { text, color, .. } if text.contains("Header") => Some(*color),
        _ => None,
    });
    assert_eq!(light_banner_color, Some(ColorRgba { r: 10, g: 20, b: 30, a: 255 }));

    // Closed-loop settle: IntersectionObserver triggers lazy img + picture source fetches!
    let cycles = tab.settle_universal_frame(8);
    assert!(cycles >= 1);
    assert_eq!(tab.eval_zerojs("nearZeroMargin").expect("zeroM"), JsVal::Str("false".to_string()));
    assert_eq!(tab.eval_zerojs("nearWithMargin").expect("withM"), JsVal::Str("true".to_string()));
    assert_ne!(
        tab.eval_zerojs("nearZeroMargin").expect("zeroM2"),
        tab.eval_zerojs("nearWithMargin").expect("withM2")
    );
    assert_eq!(tab.eval_zerojs("farSeen").expect("farSeen"), JsVal::Str("false".to_string()));
    assert_eq!(tab.eval_zerojs("halfFired").expect("halfFired"), JsVal::Bool(true));

    let fetches: Vec<String> = tab.take_pending_fetches().into_iter().map(|r| r.url).collect();
    assert!(fetches.iter().any(|u| u == "https://media.blindlabs.test/lazy.png"), "fetches={fetches:?}");
    assert!(fetches.iter().any(|u| u == "https://media.blindlabs.test/lazy.webp"), "fetches={fetches:?}");
    assert!(!fetches.iter().any(|u| u.ends_with("/hero.png")), "initial hero.png must not re-fetch");
    assert!(!fetches.iter().any(|u| u.ends_with("/far.png")), "offscreen far.png must not fetch");

    // Dark-mode toggle invalidates cached CSS, re-renders dark @media rule, and fires MQL change listeners.
    tab.set_prefers_dark(true);
    assert!(tab.prefers_dark());
    let dark_banner_color = tab.layout().paint_cmds.iter().find_map(|cmd| match cmd {
        PaintCmd::TextRun { text, color, .. } if text.contains("Header") => Some(*color),
        _ => None,
    });
    assert_eq!(dark_banner_color, Some(ColorRgba { r: 240, g: 245, b: 250, a: 255 }));
    assert_ne!(light_banner_color, dark_banner_color);
    assert_eq!(
        tab.eval_zerojs("darkEvents.join('|')").expect("darkEvents"),
        JsVal::Str("evt:true|legacy:true".to_string())
    );
    assert_eq!(
        tab.eval_zerojs("mqlDark.matches").expect("mqlDark after"),
        JsVal::Bool(true)
    );

    // Viewport resize updates (min-width: 1200px) and fires change event.
    tab.set_viewport(1400, 900);
    assert_eq!(tab.eval_zerojs("vpEvents.join('|')").expect("vpEvents"), JsVal::Str("true".to_string()));
    assert_eq!(tab.eval_zerojs("mqlWide.matches").expect("mqlWide after"), JsVal::Bool(true));
}

#[test]
fn svg_nonzero_evenodd_hollow_cutout_arcs_transforms_and_display_none_counterfactual() {
    // 1. Hollow cutout compound path (same-direction subpaths) counterfactual:
    //    fill-rule="evenodd" leaves center (50, 50) alpha == 0 while outer ring (20, 20) alpha > 0;
    //    fill-rule="nonzero" fills center (50, 50) alpha > 0.
    let svg_evenodd = r##"<svg viewBox="0 0 100 100" width="100" height="100">
      <path fill="#112233" fill-rule="evenodd"
            d="M10 10 L90 10 L90 90 L10 90 Z M30 30 L70 30 L70 70 L30 70 Z"/>
    </svg>"##;
    let svg_nonzero_same = r##"<svg viewBox="0 0 100 100" width="100" height="100">
      <path fill="#112233" fill-rule="nonzero"
            d="M10 10 L90 10 L90 90 L10 90 Z M30 30 L70 30 L70 70 L30 70 Z"/>
    </svg>"##;
    let svg_nonzero_opposite = r##"<svg viewBox="0 0 100 100" width="100" height="100">
      <path fill="#112233" fill-rule="nonzero"
            d="M10 10 L90 10 L90 90 L10 90 Z M30 30 L30 70 L70 70 L70 30 Z"/>
    </svg>"##;

    let (w, h, px_eo) = rasterize_svg_rgba(svg_evenodd, 100, 100).expect("eo rgba");
    let (_, _, px_nz_same) = rasterize_svg_rgba(svg_nonzero_same, 100, 100).expect("nz same");
    let (_, _, px_nz_opp) = rasterize_svg_rgba(svg_nonzero_opposite, 100, 100).expect("nz opp");
    assert_eq!((w, h), (100, 100));

    let eo_center = rgba_alpha_at(&px_eo, 100, 50, 50);
    let eo_ring = rgba_alpha_at(&px_eo, 100, 20, 20);
    let nz_same_center = rgba_alpha_at(&px_nz_same, 100, 50, 50);
    let nz_opp_center = rgba_alpha_at(&px_nz_opp, 100, 50, 50);
    let nz_opp_ring = rgba_alpha_at(&px_nz_opp, 100, 20, 20);

    assert_eq!(eo_center, 0, "evenodd inner hole must be transparent");
    assert!(eo_ring > 0, "evenodd outer ring must be opaque");
    assert_ne!(eo_center, eo_ring);
    assert!(nz_same_center > 0, "nonzero same-winding inner must be filled");
    assert_ne!(eo_center, nz_same_center);
    assert_eq!(nz_opp_center, 0, "nonzero opposite-winding hole must be transparent");
    assert!(nz_opp_ring > 0, "nonzero opposite-winding ring must be opaque");
    assert_ne!(nz_opp_center, nz_opp_ring);

    // 2. Smooth Beziers (S/s/T/t), scientific notation (1e-5, 8e1), packed arc flags (01), inline style & opacity.
    let svg_curves = r##"<svg viewBox="0 0 100 100" width="100" height="100">
      <path style="fill:#ff0000; opacity:0.5"
            d="M1e1 20 C20 5 40 5 50 20 S80 35 8e1 20 A10 10 0 0190 30 Q60 60 40 70 T10 80 Z"/>
    </svg>"##;
    let (_, _, px_curves) = rasterize_svg_rgba(svg_curves, 100, 100).expect("curves");
    let max_curve_alpha = px_curves.iter().skip(3).step_by(4).copied().max().unwrap_or(0);
    assert!(max_curve_alpha > 0 && max_curve_alpha <= 140, "opacity 0.5 alpha={max_curve_alpha}");

    // 3. display="none" counterfactual: zero alpha everywhere.
    let svg_hidden = r##"<svg viewBox="0 0 100 100" width="100" height="100">
      <rect x="10" y="10" width="80" height="80" fill="#ff0000" display="none"/>
    </svg>"##;
    let (_, _, px_hidden) = rasterize_svg_rgba(svg_hidden, 100, 100).expect("hidden");
    assert!(px_hidden.iter().all(|&b| b == 0));
    assert_ne!(px_curves, px_hidden);

    // 4. 2D affine transform moves painted pixels to new coordinates.
    let svg_base = r##"<svg viewBox="0 0 100 100" width="100" height="100">
      <rect x="10" y="10" width="20" height="20" fill="#00ff00"/>
    </svg>"##;
    let svg_shifted = r##"<svg viewBox="0 0 100 100" width="100" height="100">
      <rect x="10" y="10" width="20" height="20" fill="#00ff00" transform="translate(40, 40)"/>
    </svg>"##;
    let (_, _, px_base) = rasterize_svg_rgba(svg_base, 100, 100).expect("base rect");
    let (_, _, px_shift) = rasterize_svg_rgba(svg_shifted, 100, 100).expect("shifted rect");
    assert!(rgba_alpha_at(&px_base, 100, 20, 20) > 0);
    assert_eq!(rgba_alpha_at(&px_base, 100, 60, 60), 0);
    assert_eq!(rgba_alpha_at(&px_shift, 100, 20, 20), 0);
    assert!(rgba_alpha_at(&px_shift, 100, 60, 60) > 0);
    assert_ne!(px_base, px_shift);
}

#[test]
fn preseed_module_source_and_delayed_dynamic_import_deliver_module_counterfactual() {
    let html = r#"<!doctype html><html><head>
      <link rel="modulepreload" href="/_app/immutable/entry/start.js">
    </head><body>
      <script>
        window.__preseeded = "pending";
        window.__delayed = "pending";
        import("/_app/immutable/entry/start.js").then(
          (m) => { window.__preseeded = "ok:" + m.bootTag; },
          () => { window.__preseeded = "rejected"; }
        );
        function loadLazy() {
          import("/_app/immutable/entry/lazy.js").then(
            (m) => { window.__delayed = "ok:" + m.lazyTag; },
            () => { window.__delayed = "rejected"; }
          );
        }
        loadLazy();
      </script>
    </body></html>"#;

    // 1. Pre-seeded modulepreload resolves on the very first inline import(...) during load_page().
    let mut tab = BrowserTab::new(1024, 720);
    tab.set_cooperative_event_loop(true);
    tab.preseed_module_source(
        "https://app.blindlabs.test/_app/immutable/entry/start.js",
        r#"import { sub } from "./chunk.js"; export const bootTag = "SvelteBoot+" + sub;"#,
    );
    tab.preseed_module_source(
        "https://app.blindlabs.test/_app/immutable/entry/chunk.js",
        r#"export const sub = "ChunkReady";"#,
    );
    tab.load_page("https://app.blindlabs.test/", html, "", JsPolicy::default())
        .expect("load preseed page");
    let _ = tab.tick_event_loop(1, 1024.0, 720.0, 50_000);
    assert_eq!(
        tab.eval_zerojs("window.__preseeded").expect("preseeded"),
        JsVal::Str("ok:SvelteBoot+ChunkReady".to_string())
    );

    // 2. Un-preseeded dynamic import rejects first, surfaces in pending_module_urls(),
    //    and resolves cleanly after deliver_module_source().
    assert_eq!(
        tab.eval_zerojs("window.__delayed").expect("delayed before"),
        JsVal::Str("rejected".to_string())
    );
    let pending = tab.pending_module_urls();
    assert!(
        pending.iter().any(|u| u == "https://app.blindlabs.test/_app/immutable/entry/lazy.js"),
        "pending_module_urls must surface dynamic import: {pending:?}"
    );
    tab.deliver_module_source(
        "https://app.blindlabs.test/_app/immutable/entry/lazy.js",
        r#"export const lazyTag = "LazyReady";"#,
    );
    let _ = tab.eval_zerojs("loadLazy()").expect("retry loadLazy");
    let _ = tab.tick_event_loop(2, 1024.0, 720.0, 50_000);
    let after = tab.eval_zerojs("window.__delayed").expect("delayed after");
    assert_eq!(after, JsVal::Str("ok:LazyReady".to_string()));
    assert_ne!(JsVal::Str("rejected".to_string()), after);
}
