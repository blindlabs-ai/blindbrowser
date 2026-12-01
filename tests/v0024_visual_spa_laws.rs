//! Counterfactual visual and SPA laws for v0.0.2.4 Lane 3:
//! 1. SVG preserveAspectRatio (xMidYMid meet vs none vs slice viewport clipping)
//! 2. CSS Grid (grid-template, grid-template-areas camelCase, minmax(0, 59.25rem) min-content,
//!    multi-row spans, zero-height empty named rows, and side-by-side vs display: block)
//! 3. STAGE_ESM dirty persistence across microtask dynamic import('./sub.js'),
//!    nested /assets/app.js base-URL resolution, and module self-import + t.d/e.C.

#![forbid(unsafe_code)]

use blindbrowser::agent_dom::{effect_lane, BrowserTab};
use blindbrowser::css_cascade::MediaEnv;
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{ColorRgba, PaintCmd, RectU32};
use blindbrowser::html5_tree::parse_html5;
use blindbrowser::{FetchHook, JsPolicy, JsVal};
use std::sync::Arc;

fn fill_rects_of_color(cmds: &[PaintCmd], target: ColorRgba) -> Vec<RectU32> {
    cmds.iter()
        .filter_map(|c| match c {
            PaintCmd::FillRect { rect, color, .. } if *color == target => Some(*rect),
            _ => None,
        })
        .collect()
}

fn stroke_rects_of_color(cmds: &[PaintCmd], target: ColorRgba) -> Vec<RectU32> {
    cmds.iter()
        .filter_map(|c| match c {
            PaintCmd::StrokeRect { rect, color, .. } if *color == target => Some(*rect),
            _ => None,
        })
        .collect()
}

#[test]
fn svg_preserve_aspect_ratio_meet_none_and_slice_clipping_counterfactual() {
    let svg_meet = r##"<!doctype html><html><body style="margin:0;">
      <svg width="400" height="100" viewBox="0 0 100 100" preserveAspectRatio="xMidYMid meet">
        <rect x="0" y="0" width="100" height="100" fill="#1188ee"/>
      </svg>
    </body></html>"##;
    let svg_none = r##"<!doctype html><html><body style="margin:0;">
      <svg width="400" height="100" viewBox="0 0 100 100" preserveAspectRatio="none">
        <rect x="0" y="0" width="100" height="100" fill="#1188ee"/>
      </svg>
    </body></html>"##;

    let env = MediaEnv::new(800, 600);
    let scene_meet = layout_document_v2(&parse_html5(svg_meet), "", &env);
    let scene_none = layout_document_v2(&parse_html5(svg_none), "", &env);

    let blue = ColorRgba { r: 0x11, g: 0x88, b: 0xee, a: 255 };
    let meet_rects = fill_rects_of_color(&scene_meet.paint_cmds, blue);
    let none_rects = fill_rects_of_color(&scene_none.paint_cmds, blue);
    assert_eq!(meet_rects.len(), 1);
    assert_eq!(none_rects.len(), 1);
    assert_eq!(meet_rects[0], RectU32 { x: 150, y: 0, w: 100, h: 100 });
    assert_eq!(none_rects[0], RectU32 { x: 0, y: 0, w: 400, h: 100 });
    assert_ne!(meet_rects, none_rects);
    assert_ne!(scene_meet.paint_cmds, scene_none.paint_cmds);

    // Slice clipping inside 100x100 viewport with 200x100 viewBox:
    // uniform scale = max(100/200, 100/100) = 1.0, centered ox = -50 -> clipped strictly to [0..100].
    let svg_slice = r##"<!doctype html><html><body style="margin:0;">
      <svg width="100" height="100" viewBox="0 0 200 100" preserveAspectRatio="xMidYMid slice">
        <rect x="0" y="0" width="200" height="100" fill="#ee4422"/>
        <line x1="0" y1="50" x2="200" y2="50" stroke="#00cc44" stroke-width="4"/>
      </svg>
    </body></html>"##;
    let svg_meet_wide = r##"<!doctype html><html><body style="margin:0;">
      <svg width="100" height="100" viewBox="0 0 200 100" preserveAspectRatio="xMidYMid meet">
        <rect x="0" y="0" width="200" height="100" fill="#ee4422"/>
        <line x1="0" y1="50" x2="200" y2="50" stroke="#00cc44" stroke-width="4"/>
      </svg>
    </body></html>"##;

    let scene_slice = layout_document_v2(&parse_html5(svg_slice), "", &env);
    let scene_meet_w = layout_document_v2(&parse_html5(svg_meet_wide), "", &env);
    let red = ColorRgba { r: 0xee, g: 0x44, b: 0x22, a: 255 };
    let green = ColorRgba { r: 0x00, g: 0xcc, b: 0x44, a: 255 };
    let slice_rects = fill_rects_of_color(&scene_slice.paint_cmds, red);
    let meet_w_rects = fill_rects_of_color(&scene_meet_w.paint_cmds, red);
    assert_eq!(slice_rects, vec![RectU32 { x: 0, y: 0, w: 100, h: 100 }]);
    assert_eq!(meet_w_rects, vec![RectU32 { x: 0, y: 25, w: 100, h: 50 }]);
    assert_ne!(slice_rects, meet_w_rects);

    let line_rects: Vec<RectU32> = fill_rects_of_color(&scene_slice.paint_cmds, green)
        .into_iter()
        .chain(stroke_rects_of_color(&scene_slice.paint_cmds, green))
        .collect();
    assert!(!line_rects.is_empty());
    for r in line_rects {
        assert!(r.x.saturating_add(r.w) <= 100);
        assert!(r.y.saturating_add(r.h) <= 100);
    }
}

#[test]
fn css_grid_template_areas_camelcase_minmax_span_and_empty_row_counterfactual() {
    let html = r##"<!doctype html><html><head><style>
      body { margin: 0; }
      #shell {
        display: grid;
        width: 1200px;
        grid-template-areas:
          "titlebar-cx titlebar-cx ."
          "siteNotice siteNotice siteNotice"
          "columnStart pageContent columnEnd"
          "columnStart footerRow columnEnd";
        grid-template-columns: min-content minmax(0, 59.25rem) min-content;
      }
      #notice { grid-area: siteNotice; height: 24px; background: #112233; }
      #sidebar { grid-area: columnStart; width: 180px; height: 60px; background: #224466; }
      #main { grid-area: pageContent; height: 80px; background: #336699; }
      #aside { grid-area: columnEnd; width: 120px; height: 140px; background: #4488aa; }
      #footer { grid-area: footerRow; height: 30px; background: #55aa88; }
    </style></head><body>
      <div id="shell">
        <div id="notice">Notice</div>
        <div id="sidebar">Sidebar</div>
        <div id="main">Main</div>
        <div id="aside">Aside</div>
        <div id="footer">Footer</div>
      </div>
    </body></html>"##;

    let env = MediaEnv::new(1280, 800);
    let doc = parse_html5(html);
    let scene_grid = layout_document_v2(&doc, "", &env);
    let scene_block = layout_document_v2(&doc, "#shell { display: block !important; }", &env);

    let notice_id = doc.get_element_by_id("notice").expect("notice");
    let sidebar_id = doc.get_element_by_id("sidebar").expect("sidebar");
    let main_id = doc.get_element_by_id("main").expect("main");
    let aside_id = doc.get_element_by_id("aside").expect("aside");
    let footer_id = doc.get_element_by_id("footer").expect("footer");

    let g_notice = scene_grid.bounds_of(notice_id).expect("grid notice");
    let g_sidebar = scene_grid.bounds_of(sidebar_id).expect("grid sidebar");
    let g_main = scene_grid.bounds_of(main_id).expect("grid main");
    let g_aside = scene_grid.bounds_of(aside_id).expect("grid aside");
    let g_footer = scene_grid.bounds_of(footer_id).expect("grid footer");

    // Empty row "titlebar-cx titlebar-cx ." has height 0, so siteNotice sits at y = 0.
    assert_eq!(g_notice.1, 0);
    // Side-by-side main column sits strictly to the right of sidebar on the same row.
    assert!(g_main.0 > g_sidebar.0 && g_main.1 == g_sidebar.1);
    assert!(g_aside.0 > g_main.0 && g_aside.1 == g_main.1);
    // Multi-row span columnEnd spans rows 2..4 (height >= main + footer = 110).
    assert!(g_footer.1 >= g_main.1.saturating_add(g_main.3));
    assert!(g_aside.3 >= g_main.3.saturating_add(g_footer.3));
    // minmax(0, 59.25rem) caps pageContent at 59.25 * 16 = 948px or usable remainder 900px.
    assert!(g_main.2 <= 948 && g_main.2 >= 800);

    // Counterfactual: display: block stacks all children vertically at x = 0.
    let b_sidebar = scene_block.bounds_of(sidebar_id).expect("block sidebar");
    let b_main = scene_block.bounds_of(main_id).expect("block main");
    assert_eq!(b_main.0, b_sidebar.0);
    assert!(b_main.1 > b_sidebar.1);
    assert_ne!(g_main, b_main);
    assert_ne!(scene_grid.paint_cmds, scene_block.paint_cmds);

    // Also test shorthand `grid-template` parsing with areas + tracks + slash.
    let shorthand_html = r##"<!doctype html><html><head><style>
      body { margin: 0; }
      #sh {
        display: grid;
        width: 1000px;
        grid-template:
          "titlebar-cx ."
          "columnStart pageContent" 80px
          / min-content minmax(0, 59.25rem);
      }
      #s_side { grid-area: columnStart; width: 160px; height: 40px; background: #aa2222; }
      #s_main { grid-area: pageContent; height: 40px; background: #22aa22; }
    </style></head><body>
      <div id="sh"><div id="s_side">Side</div><div id="s_main">Main</div></div>
    </body></html>"##;
    let sh_doc = parse_html5(shorthand_html);
    let sh_grid = layout_document_v2(&sh_doc, "", &env);
    let sh_block = layout_document_v2(&sh_doc, "#sh { display: block !important; }", &env);
    let sh_side = sh_grid.bounds_of(sh_doc.get_element_by_id("s_side").expect("s_side")).expect("b1");
    let sh_main = sh_grid.bounds_of(sh_doc.get_element_by_id("s_main").expect("s_main")).expect("b2");
    let blk_main = sh_block.bounds_of(sh_doc.get_element_by_id("s_main").expect("s_main")).expect("b3");
    assert_eq!(sh_side.1, 0);
    assert!(sh_main.0 > sh_side.0 && sh_main.1 == sh_side.1);
    assert_ne!(sh_main, blk_main);
}

#[test]
fn stage_esm_microtask_dynamic_import_nested_base_and_self_import_counterfactual() {
    // 1) Microtask dynamic import('./sub.js') inside nested /assets/app.js must:
    //    - resolve to /assets/sub.js (never page-root /sub.js or /page/sub.js),
    //    - leave STAGE_ESM dirty after load_page(),
    //    - pump /assets/sub.js on settle_universal_frame() and converge to 0 cycles.
    let mut tab = BrowserTab::new(1024, 720);
    tab.set_script_loader(FetchHook(Arc::new(|url: &str| match url {
        "https://spa.test/assets/app.js" => Ok(r#"
            window.__trace = ["app"];
            Promise.resolve().then(() => import("./sub.js").then((m) => {
                window.__trace.push("sub:" + m.ok);
            }));
        "#
        .to_string()),
        "https://spa.test/assets/sub.js" => Ok(r#"
            export const ok = "assets_sub_ok";
            window.__subEvaluated = true;
        "#
        .to_string()),
        _ => Err(format!("404:{url}")),
    })));
    let html_dyn = r#"<!doctype html><html><head>
      <script type="module" src="/assets/app.js"></script>
    </head><body></body></html>"#;
    tab.load_page("https://spa.test/page/home", html_dyn, "", JsPolicy::default())
        .expect("load nested dynamic import");

    let pending_after_load = tab.pending_module_urls();
    assert_eq!(
        pending_after_load,
        vec!["https://spa.test/assets/sub.js".to_string()]
    );
    // STAGE_ESM (index 0, lane ESM) must remain dirty immediately after load_page().
    assert!(tab.stage_last_seen()[0][effect_lane::ESM] < tab.effect_epoch()[effect_lane::ESM]);

    let cycles = tab.settle_universal_frame(8);
    assert!(cycles >= 1, "settle_universal_frame must run STAGE_ESM");
    assert!(tab.pending_module_urls().is_empty());
    assert_eq!(tab.stage_last_seen()[0][effect_lane::ESM], tab.effect_epoch()[effect_lane::ESM]);
    assert_eq!(tab.settle_universal_frame(8), 0);

    // Retry dynamic import after settle now finds /assets/sub.js already registered in VM.
    let retry_ok = tab
        .eval_zerojs(
            r#"
            let out = "";
            Promise.resolve().then(() => import("https://spa.test/assets/sub.js").then((m) => { out = m.ok; }));
            "#,
        )
        .is_ok();
    assert!(retry_ok);
    let _ = tab.tick_event_loop(10, 1024.0, 720.0, 4_000);
    assert_eq!(
        tab.eval_zerojs("out").expect("out"),
        JsVal::Str("assets_sub_ok".to_string())
    );
    assert!(tab.load_page_faults().is_empty(), "faults: {:?}", tab.load_page_faults());

    // Counterfactual: static module without dynamic import has no pending ESM queue after load_page().
    let mut tab_static = BrowserTab::new(1024, 720);
    tab_static.set_script_loader(FetchHook(Arc::new(|url: &str| match url {
        "https://spa.test/assets/static.js" => Ok("window.__staticOk = 1;".to_string()),
        _ => Err(format!("404:{url}")),
    })));
    tab_static
        .load_page(
            "https://spa.test/page/home",
            r#"<!doctype html><html><head><script type="module" src="/assets/static.js"></script></head><body></body></html>"#,
            "",
            JsPolicy::default(),
        )
        .expect("load static");
    assert!(tab_static.pending_module_urls().is_empty());
    assert_ne!(pending_after_load, tab_static.pending_module_urls());
    assert_eq!(tab_static.stage_last_seen()[0][effect_lane::ESM], tab_static.effect_epoch()[effect_lane::ESM]);

    // 2) Self-import + Webpack/Rspack t.d + e.C registration counterfactual.
    let mut tab_self = BrowserTab::new(1024, 720);
    tab_self.set_script_loader(FetchHook(Arc::new(|url: &str| match url {
        "https://bundle.test/static/runtime.js" => Ok(r#"
            const modules = {};
            const cache = {};
            export function __webpack_require__(id) {
                if (cache[id]) return cache[id].exports;
                const m = cache[id] = { exports: {} };
                modules[id](m, m.exports, __webpack_require__);
                return m.exports;
            }
            __webpack_require__.o = (obj, prop) => Object.prototype.hasOwnProperty.call(obj, prop);
            __webpack_require__.d = (exports, getters) => {
                for (const k in getters) {
                    if (__webpack_require__.o(getters, k) && !__webpack_require__.o(exports, k)) {
                        Object.defineProperty(exports, k, { enumerable: true, get: getters[k] });
                    }
                }
            };
            __webpack_require__.C = (ns) => {
                const mods = ns.__webpack_modules__;
                for (const id in mods) {
                    if (__webpack_require__.o(mods, id)) modules[id] = mods[id];
                }
            };
        "#
        .to_string()),
        "https://bundle.test/static/chunk.js" => Ok(r#"
            export const __webpack_modules__ = {
                70955(mod, exports, req) {
                    const api = { initialize(tag) { return "init:" + tag; } };
                    req.d(exports, { A: () => api });
                }
            };
        "#
        .to_string()),
        "https://bundle.test/static/index.js" => Ok(r#"
            export const __webpack_modules__ = {
                33779(mod, exports, req) {
                    const g = req(70955);
                    window.__bundleInit = g.A.initialize("ok");
                }
            };
            import { __webpack_require__ as e } from "./runtime.js";
            import * as chunkNs from "./chunk.js";
            e.C(chunkNs);
            import * as selfNs from "./index.js";
            e.C(selfNs);
            window.__selfType = typeof selfNs;
            e(33779);
        "#
        .to_string()),
        _ => Err(format!("404:{url}")),
    })));
    tab_self
        .load_page(
            "https://bundle.test/",
            r#"<!doctype html><html><head><script type="module" src="/static/index.js"></script></head><body></body></html>"#,
            "",
            JsPolicy::default(),
        )
        .expect("load self-import bundle");
    assert!(tab_self.load_page_faults().is_empty(), "faults: {:?}", tab_self.load_page_faults());
    assert_eq!(
        tab_self.eval_zerojs("window.__selfType + '|' + window.__bundleInit").expect("bundleInit"),
        JsVal::Str("object|init:ok".to_string())
    );
}
