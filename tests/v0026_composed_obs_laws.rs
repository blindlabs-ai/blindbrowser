//! Counterfactual SplitMix64 laws for v0.0.2.6 Lane 3:
//! 1. Unified ComposedTree (ShadowRoot + <slot> assigned/fallback + display: contents)
//! 2. Closed Layout -> IntersectionObserver geometric delivery & entry fields
//! 3. HTML table presentational attributes (width, bgcolor, cellpadding, cellspacing)

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::MediaEnv;
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::css_layout::{ColorRgba, PaintCmd, RectU32};
use blindbrowser::css_measure::{collect_composed_children, compute_box_styles};
use blindbrowser::html5_tree::parse_html5;
use blindbrowser::html_dom::ShadowMode;
use blindbrowser::webapi::deliver_intersection_observers;
use blindbrowser::{BrowserTab, JsPolicy, NodeId};
use std::collections::HashMap;

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn range_u32(&mut self, lo: u32, hi: u32) -> u32 {
        let span = hi.saturating_sub(lo).saturating_add(1);
        lo.saturating_add((self.next_u64() % u64::from(span)) as u32)
    }
}

fn has_text_run(cmds: &[PaintCmd], needle: &str) -> bool {
    cmds.iter().any(|c| match c {
        PaintCmd::TextRun { text, .. } => text.contains(needle),
        _ => false,
    })
}

fn has_fill_color(cmds: &[PaintCmd], target: ColorRgba) -> Option<RectU32> {
    cmds.iter().find_map(|c| match c {
        PaintCmd::FillRect { rect, color, .. } if *color == target => Some(*rect),
        _ => None,
    })
}

#[test]
fn composed_tree_shadow_root_slot_and_contents_counterfactual_laws() {
    let mut rng = SplitMix64(0x5630_3032_365F_5348);
    let env = MediaEnv::new(1280, 720);

    for _ in 0..4 {
        let box_w = rng.range_u32(180, 420);
        let box_h = rng.range_u32(36, 90);
        let mut doc_shadow = parse_html5(
            r#"<!doctype html><html><body style="margin:0;">
              <x-card id="host">
                <span id="light" slot="title">AssignedTitle</span>
              </x-card>
            </body></html>"#,
        );
        let host = doc_shadow.get_element_by_id("host").expect("host");
        let sr = doc_shadow.attach_shadow(host, ShadowMode::Open).expect("open shadow");
        let wrap = doc_shadow.create_element("div");
        let _ = doc_shadow.set_attr(
            wrap,
            "style",
            &format!("width:{box_w}px;height:{box_h}px;background:#123456;"),
        );
        let slot = doc_shadow.create_element("slot");
        let _ = doc_shadow.set_attr(slot, "name", "title");
        let inner_txt = doc_shadow.create_text("ShadowHeader ");
        let _ = doc_shadow.append_child(wrap, inner_txt);
        let _ = doc_shadow.append_child(wrap, slot);
        let _ = doc_shadow.append_child(sr, wrap);

        let styles = compute_box_styles(&doc_shadow, "", &env);
        let host_kids = collect_composed_children(&doc_shadow, &styles, host);
        assert_eq!(host_kids, vec![wrap]);
        let wrap_kids = collect_composed_children(&doc_shadow, &styles, wrap);
        let light = doc_shadow.get_element_by_id("light").expect("light");
        assert_eq!(wrap_kids, vec![inner_txt, light]);

        let scene_shadow = layout_document_v2(&doc_shadow, "", &env);
        let doc_empty = parse_html5(
            "<!doctype html><html><body style=\"margin:0;\">\
             <x-card id=\"host\"></x-card></body></html>",
        );
        let scene_empty = layout_document_v2(&doc_empty, "", &env);

        assert!(has_text_run(&scene_shadow.paint_cmds, "ShadowHeader"));
        assert!(has_text_run(&scene_shadow.paint_cmds, "AssignedTitle"));
        let box_r = has_fill_color(
            &scene_shadow.paint_cmds,
            ColorRgba { r: 0x12, g: 0x34, b: 0x56, a: 255 },
        )
        .expect("shadow box fill");
        assert_eq!(box_r.w, box_w);
        assert_eq!(box_r.h, box_h);
        assert_ne!(scene_shadow.paint_cmds, scene_empty.paint_cmds);
    }

    // Slot fallback & display:contents flattening inside declarative shadow root.
    // Host has no whitespace Text children (WHATWG DOM Sec. 4.2.2.3 assigns Text to default slot).
    let doc_fb = parse_html5(
        concat!(
            "<!doctype html><html><body style=\"margin:0;\">",
            "<x-box id=\"decl\"><template shadowrootmode=\"open\">",
            "<div style=\"display:contents;\"><slot>FallbackText</slot></div>",
            "</template></x-box>",
            "</body></html>",
        ),
    );
    let scene_fb = layout_document_v2(&doc_fb, "", &env);
    assert!(has_text_run(&scene_fb.paint_cmds, "FallbackText"));

    // Counterfactual: whitespace Text children inside host ARE slottable and suppress fallback.
    let doc_ws = parse_html5(
        "<!doctype html><html><body style=\"margin:0;\"><x-box id=\"decl\">\n\
         <template shadowrootmode=\"open\">\
         <div style=\"display:contents;\"><slot>FallbackText</slot></div>\
         </template>\n</x-box></body></html>",
    );
    let scene_ws = layout_document_v2(&doc_ws, "", &env);
    assert!(!has_text_run(&scene_ws.paint_cmds, "FallbackText"));
}

#[test]
fn intersection_observer_geometric_delivery_counterfactual_laws() {
    let mut rng = SplitMix64(0x5630_3032_365F_494F);
    let mut tab = BrowserTab::new(1280, 720);
    let html = r#"<!doctype html><html><body>
      <img id="lazy" data-src="https://img.example/thumb.png" />
      <script>
        window.__events = [];
        var el = document.getElementById("lazy");
        var io = new IntersectionObserver(function(entries) {
          for (var i = 0; i < entries.length; i++) {
            var e = entries[i];
            window.__events.push(
              (e.isIntersecting ? "1" : "0") + ":" +
              e.intersectionRatio.toFixed(2) + ":" +
              e.boundingClientRect.x + ":" +
              e.boundingClientRect.y + ":" +
              e.boundingClientRect.width + ":" +
              e.boundingClientRect.height
            );
            if (e.isIntersecting) {
              e.target.src = e.target.getAttribute("data-src");
            }
          }
        });
        io.observe(el);
      </script>
    </body></html>"#;
    let _ = tab.load_page("https://example.test/", html, "", JsPolicy::default());
    let _ = tab.tick_event_loop(16, 1280.0, 720.0, 1_000_000);

    let lazy_id = tab.document().get_element_by_id("lazy").expect("lazy");
    for _ in 0..6 {
        let mut vm = blindbrowser::RegVm::new(JsPolicy::default());
        let mut doc = parse_html5(r#"<!doctype html><html><body><div id="t"></div></body></html>"#);
        let tid = doc.get_element_by_id("t").expect("t");
        let setup = r#"
          window.__io_log = [];
          var t = document.getElementById("t");
          var io = new IntersectionObserver(function(entries) {
            var e = entries[0];
            window.__io_log.push([
              e.isIntersecting,
              e.intersectionRatio,
              e.boundingClientRect.x,
              e.boundingClientRect.y,
              e.boundingClientRect.width,
              e.boundingClientRect.height
            ]);
          });
          io.observe(t);
        "#;
        let _ = vm.eval_ts_with_doc(setup, Some(&mut doc)).expect("io setup");

        let vw = 1280u32;
        let vh = 720u32;
        let in_x = rng.range_u32(10, 800);
        let in_y = rng.range_u32(10, 500);
        let rw = rng.range_u32(40, 200);
        let rh = rng.range_u32(40, 150);

        let mut in_bounds: HashMap<NodeId, RectU32> = HashMap::new();
        in_bounds.insert(tid, RectU32 { x: in_x, y: in_y, w: rw, h: rh });
        let n_in = deliver_intersection_observers(&mut vm, &mut doc, &in_bounds, (vw, vh));
        assert_eq!(n_in, 1);

        let out_y = rng.range_u32(vh.saturating_add(100), vh.saturating_add(1200));
        let mut out_bounds: HashMap<NodeId, RectU32> = HashMap::new();
        out_bounds.insert(tid, RectU32 { x: in_x, y: out_y, w: rw, h: rh });
        let n_out = deliver_intersection_observers(&mut vm, &mut doc, &out_bounds, (vw, vh));
        assert_eq!(n_out, 1);

        let res = vm
            .eval_ts_with_doc("JSON.stringify(window.__io_log)", Some(&mut doc))
            .expect("io log");
        let s = vm.format_word(res);
        let expected_in = format!("[true,1,{in_x},{in_y},{rw},{rh}]");
        let expected_out = format!("[false,0,{in_x},{out_y},{rw},{rh}]");
        assert!(s.contains(&expected_in), "missing in-viewport entry {expected_in} in {s}");
        assert!(s.contains(&expected_out), "missing off-viewport entry {expected_out} in {s}");
        assert_ne!(expected_in, expected_out);
    }

    assert_eq!(
        tab.document().get_attr(lazy_id, "src"),
        Some("https://img.example/thumb.png")
    );
}

#[test]
fn html_table_presentational_attrs_counterfactual_laws() {
    let mut rng = SplitMix64(0x5630_3032_365F_5442);
    let env = MediaEnv::new(1000, 700);

    for _ in 0..4 {
        let pct_a = rng.range_u32(55, 75);
        let pct_b = rng.range_u32(80, 95);
        let pad_a = rng.range_u32(0, 2);
        let pad_b = rng.range_u32(8, 16);

        let mk_html = |pct: u32, pad: u32, bg: &str| {
            format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <center>
                    <table id="tbl" width="{pct}%" bgcolor="{bg}"
                           cellpadding="{pad}" cellspacing="0">
                      <tr><td id="c1" width="20">1.</td><td id="c2">Item</td></tr>
                    </table>
                  </center>
                </body></html>"#
            )
        };
        let doc_a = parse_html5(&mk_html(pct_a, pad_a, "#f6f6ef"));
        let doc_b = parse_html5(&mk_html(pct_b, pad_b, "#e0e8ff"));

        let s_a = layout_document_v2(&doc_a, "", &env);
        let s_b = layout_document_v2(&doc_b, "", &env);

        let tbl_a = doc_a.get_element_by_id("tbl").expect("tbl_a");
        let tbl_b = doc_b.get_element_by_id("tbl").expect("tbl_b");
        let c1_a = doc_a.get_element_by_id("c1").expect("c1_a");
        let c1_b = doc_b.get_element_by_id("c1").expect("c1_b");

        let b_a = s_a.bounds_of(tbl_a).expect("tbl_a bounds");
        let b_b = s_b.bounds_of(tbl_b).expect("tbl_b bounds");
        let c1_ba = s_a.bounds_of(c1_a).expect("c1_a bounds");
        let c1_bb = s_b.bounds_of(c1_b).expect("c1_b bounds");

        let doc_wide = parse_html5(&mk_html(pct_b, pad_a, "#f6f6ef"));
        let s_wide = layout_document_v2(&doc_wide, "", &env);
        let c1_wide = doc_wide.get_element_by_id("c1").expect("c1_wide");
        let c1_bw = s_wide.bounds_of(c1_wide).expect("c1_wide bounds");

        assert_eq!(b_a.2, pct_a * 10);
        assert_eq!(b_b.2, pct_b * 10);
        assert!(b_a.0 > 0, "centered <table width=pct%> must have x > 0, got {}", b_a.0);
        assert_ne!(b_a.2, b_b.2);
        assert!(c1_bb.3 > c1_ba.3, "larger cellpadding must increase cell height");
        assert_eq!(
            c1_ba.2,
            20 + pad_a * 2,
            "td content-box width=20 + 2*cellpadding must match Blink/CSS"
        );
        assert_eq!(
            c1_bb.2,
            20 + pad_b * 2,
            "td content-box width=20 + 2*cellpadding must match Blink/CSS"
        );
        assert_eq!(
            c1_bw.2,
            c1_ba.2,
            "fixed td width=20 must not stretch when table widens"
        );

        let ua_styles = compute_box_styles(&doc_a, "", &env);
        assert_eq!(
            ua_styles[tbl_a].box_sizing,
            blindbrowser::css_cascade::BoxSizingV2::BorderBox
        );
        assert_eq!(
            ua_styles[c1_a].box_sizing,
            blindbrowser::css_cascade::BoxSizingV2::ContentBox
        );

        let bg_a = ColorRgba { r: 0xf6, g: 0xf6, b: 0xef, a: 255 };
        let bg_b = ColorRgba { r: 0xe0, g: 0xe8, b: 0xff, a: 255 };
        let rect_a = has_fill_color(&s_a.paint_cmds, bg_a).expect("table bgcolor a");
        let rect_b = has_fill_color(&s_b.paint_cmds, bg_b).expect("table bgcolor b");
        assert_eq!(rect_a.w, b_a.2);
        assert_eq!(rect_b.w, b_b.2);
        assert_ne!(s_a.paint_cmds, s_b.paint_cmds);
    }
}

#[test]
fn popover_hidden_slot_and_link_pseudo_counterfactual_laws() {
    let mut rng = SplitMix64(0x5630_3032_365F_504F);
    let env = MediaEnv::new(1024, 720);

    for _ in 0..4 {
        let tag_num = rng.range_u32(100, 999);
        let pop_txt = format!("ClosedPop_{tag_num}");
        let norm_txt = format!("NormalBox_{tag_num}");
        let drop_txt = format!("DropMenu_{tag_num}");
        let btn_txt = format!("MenuBtn_{tag_num}");
        let html = format!(
            r#"<!doctype html><html><body style="margin:0;">
              <div id="pop" popover>{pop_txt}</div>
              <div id="norm">{norm_txt}</div>
              <x-dd>
                <template shadowrootmode="open">
                  <style>:host(:not([loaded])) slot[name=dropdown]{{display:none}}</style>
                  <slot name="button"></slot>
                  <slot name="dropdown"></slot>
                </template>
                <button slot="button">{btn_txt}</button>
                <div slot="dropdown" style="position:absolute;top:0;left:0;">{drop_txt}</div>
              </x-dd>
            </body></html>"#
        );
        let doc = parse_html5(&html);
        let scene = layout_document_v2(&doc, "", &env);
        assert!(!has_text_run(&scene.paint_cmds, &pop_txt));
        assert!(has_text_run(&scene.paint_cmds, &norm_txt));
        assert!(has_text_run(&scene.paint_cmds, &btn_txt));
        assert!(!has_text_run(&scene.paint_cmds, &drop_txt));

        let html_open = html.replace("popover>", "popover popover-open>");
        let doc_open = parse_html5(&html_open);
        let scene_open = layout_document_v2(&doc_open, "", &env);
        assert!(has_text_run(&scene_open.paint_cmds, &pop_txt));
        assert_ne!(scene.paint_cmds, scene_open.paint_cmds);
    }

    let doc_link = parse_html5(
        r#"<!doctype html><html><body style="margin:0;">
          <table><tr><td>
            <a id="lnk" href="https://example.test/">TitleLink</a>
            <a id="plain">PlainAnchor</a>
          </td></tr></table>
        </body></html>"#,
    );
    let css_link = "td { color: #828282; } a:link { color: #000000; }";
    let styles_link = compute_box_styles(&doc_link, css_link, &env);
    let lnk_id = doc_link.get_element_by_id("lnk").expect("lnk");
    let plain_id = doc_link.get_element_by_id("plain").expect("plain");
    assert_eq!(styles_link[lnk_id].color, ColorRgba { r: 0, g: 0, b: 0, a: 255 });
    assert_ne!(styles_link[lnk_id].color, styles_link[plain_id].color);
}

#[test]
fn auto_table_min_max_content_and_colspan_counterfactual_laws() {
    let mut rng = SplitMix64(0x5630_3032_365F_4154);
    let env = MediaEnv::new(1000, 700);

    for _ in 0..6 {
        let rank = rng.range_u32(1, 99);
        let words = rng.range_u32(6, 14) as usize;
        let long_title = vec!["AlphaWord"; words].join(" ");
        let html = format!(
            r#"<!doctype html><html><body style="margin:0;">
              <table id="tbl" width="100%" cellspacing="0" cellpadding="0">
                <tr>
                  <td id="c_rank">{rank}.</td>
                  <td id="c_icon">*</td>
                  <td id="c_title">{long_title}</td>
                </tr>
                <tr>
                  <td colspan="2"></td>
                  <td id="c_sub">subtext_aligned_under_title</td>
                </tr>
              </table>
            </body></html>"#
        );
        let doc = parse_html5(&html);
        let scene = layout_document_v2(&doc, "", &env);
        let r_b = scene.bounds_of(doc.get_element_by_id("c_rank").expect("rank")).expect("rb");
        let i_b = scene.bounds_of(doc.get_element_by_id("c_icon").expect("icon")).expect("ib");
        let t_b = scene.bounds_of(doc.get_element_by_id("c_title").expect("title")).expect("tb");
        let s_b = scene.bounds_of(doc.get_element_by_id("c_sub").expect("sub")).expect("sb");

        assert!(r_b.2 < t_b.2, "narrow rank {} must stay < wide title {}", r_b.2, t_b.2);
        assert!(i_b.2 < t_b.2, "narrow icon {} must stay < wide title {}", i_b.2, t_b.2);
        assert!(r_b.2.saturating_mul(3) < t_b.2, "rank={} title={}", r_b.2, t_b.2);
        assert_eq!(s_b.0, t_b.0, "colspan=2 must align subtext x with title column");
    }
}

#[test]
fn intersection_observer_zero_to_nonzero_rect_hydration_law() {
    let mut rng = SplitMix64(0x5630_3032_365F_4952);
    for _ in 0..4 {
        let mut vm = blindbrowser::RegVm::new(JsPolicy::default());
        let mut doc = parse_html5(
            r#"<!doctype html><html><body>
              <img id="thumb" data-src="https://i.ytimg.com/vi/abc123/hqdefault.jpg" />
            </body></html>"#,
        );
        let tid = doc.get_element_by_id("thumb").expect("thumb");
        let setup = r#"
          var el = document.getElementById("thumb");
          var io = new IntersectionObserver(function(entries, obs) {
            entries.forEach(function(e) {
              if (e.intersectionRect.height > 0) {
                e.target.src = e.target.getAttribute("data-src");
                obs.unobserve(e.target);
              }
            });
          }, { rootMargin: "10%", threshold: 0.01 });
          io.observe(el);
        "#;
        let _ = vm.eval_ts_with_doc(setup, Some(&mut doc)).expect("setup");

        let mut zero_bounds: HashMap<NodeId, RectU32> = HashMap::new();
        zero_bounds.insert(tid, RectU32 { x: 20, y: 80, w: 0, h: 0 });
        let n0 = deliver_intersection_observers(&mut vm, &mut doc, &zero_bounds, (1280, 720));
        assert_eq!(n0, 1);
        assert_eq!(doc.get_attr(tid, "src"), None);

        let w = rng.range_u32(240, 360);
        let h = rng.range_u32(135, 202);
        let mut real_bounds: HashMap<NodeId, RectU32> = HashMap::new();
        real_bounds.insert(tid, RectU32 { x: 20, y: 80, w, h });
        let n1 = deliver_intersection_observers(&mut vm, &mut doc, &real_bounds, (1280, 720));
        assert_eq!(n1, 1);
        assert_eq!(
            doc.get_attr(tid, "src"),
            Some("https://i.ytimg.com/vi/abc123/hqdefault.jpg")
        );
    }
}

#[test]
fn bogus_comment_lit_template_treewalker_shadow_layout_counterfactual_laws() {
    let mut rng = SplitMix64(0x5630_3032_365F_4C49);
    let env = MediaEnv::new(1280, 720);

    for _ in 0..4 {
        let seed_a = rng.range_u32(1000, 9999);
        let seed_b = rng.range_u32(10000, 99999);
        let h_a = rng.range_u32(42, 84);
        let h_b = rng.range_u32(96, 160);
        let title_a = format!("LitAlpha_{seed_a}");
        let title_b = format!("LitBeta_{seed_b}");
        let run_case = |seed: u32, title: &str, h: u32, bg: &str| {
            let mut tab = BrowserTab::new(1280, 720);
            let html = format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <x-lit-card id="card"></x-lit-card>
                  <script>
                    class XLitCard extends HTMLElement {{
                      connectedCallback() {{
                        const sr = this.attachShadow({{ mode: "open" }});
                        const tpl = document.createElement("template");
                        tpl.innerHTML = '<div class="bar"><?lit${seed}$><span></span></div>';
                        const frag = document.importNode(tpl.content, true);
                        const cloned = tpl.content.cloneNode(true);
                        const tw = document.createTreeWalker(
                          frag, NodeFilter.SHOW_COMMENT, null, false
                        );
                        const cmt = tw.nextNode();
                        window.__litInfo = [
                          cmt ? cmt.nodeType : -1,
                          cmt ? cmt.data : "",
                          cloned.childNodes.length
                        ];
                        if (cmt && cmt.nextSibling) {{
                          cmt.nextSibling.textContent = "{title}";
                        }}
                        const sheet = new CSSStyleSheet();
                        sheet.replaceSync(
                          ":host {{ display: block; }} " +
                          ".bar {{ height: {h}px; background: {bg}; color: #ffffff; }}"
                        );
                        sr.adoptedStyleSheets = [sheet];
                        sr.appendChild(frag);
                      }}
                    }}
                    customElements.define("x-lit-card", XLitCard);
                  </script>
                </body></html>"#
            );
            let _ = tab.load_page("https://example.test/", &html, "", JsPolicy::browser_default());
            let _ = tab.tick_event_loop(16, 0.0, 0.0, 500_000);
            let info = tab.eval_zerojs("JSON.stringify(window.__litInfo)").expect("litInfo");
            assert_eq!(info, blindbrowser::JsVal::Str(format!("[8,\"?lit${seed}$\",1]")));
            let scene = layout_document_v2(tab.document(), "", &env);
            let body_id = tab.document().query_selector("body").expect("body");
            let body_b = scene.bounds_of(body_id).expect("body bounds");
            assert!(body_b.3 >= h, "body height {} must be >= {h}", body_b.3);
            assert!(has_text_run(&scene.paint_cmds, title), "missing {title}");
            scene
        };
        let scene_a = run_case(seed_a, &title_a, h_a, "#1e293b");
        let scene_b = run_case(seed_b, &title_b, h_b, "#0f766e");
        assert_ne!(scene_a.paint_cmds, scene_b.paint_cmds);
    }
}

#[test]
fn hydrated_lit_app_root_shadow_host_layout_counterfactual_laws() {
    let mut rng = SplitMix64(0x5630_3032_365F_4152);
    let env = MediaEnv::new(1280, 720);

    for _ in 0..3 {
        let nav_a = format!("NavA_{}", rng.range_u32(100, 999));
        let nav_b = format!("NavB_{}", rng.range_u32(1000, 9999));
        let item_cnt = rng.range_u32(4, 7);
        let run_app = |tag_prefix: &str, nav_h: u32, hdr_bg: &str| {
            let mut tab = BrowserTab::new(1280, 720);
            let mut nav_links = String::new();
            for i in 0..item_cnt {
                nav_links.push_str(&format!(
                    "<a class=\"pill\">{tag_prefix}_Item_{i}</a>"
                ));
            }
            let html = format!(
                r#"<!doctype html><html><body style="margin:0;">
                  <app-root></app-root>
                  <script>
                    class IaTopnav extends HTMLElement {{
                      connectedCallback() {{
                        const sr = this.attachShadow({{ mode: "open" }});
                        const tpl = document.createElement("template");
                        tpl.innerHTML =
                          '<div class="topnav"><?lit$101$>{nav_links}</div>' +
                          '<div class="sub"><?lit$102$>' +
                          '<div class="tag">Search</div><div class="tag">Explore</div>' +
                          '<div class="tag">Help</div><div class="tag">About</div>' +
                          '<div class="tag">Blog</div><div class="tag">Donate</div>' +
                          '<div class="tag">Projects</div></div>';
                        const sheet = new CSSStyleSheet();
                        sheet.replaceSync(
                          ":host {{ display: block; }} " +
                          ".topnav {{ height: {nav_h}px; background: {hdr_bg}; color: #fff; }} " +
                          ".pill {{ display: inline-block; padding: 4px; background: #334155; }} " +
                          ".sub {{ padding: 8px; color: #222; }} " +
                          ".tag {{ background: #e2e8f0; margin: 2px; }}"
                        );
                        sr.adoptedStyleSheets = [sheet];
                        sr.appendChild(document.importNode(tpl.content, true));
                      }}
                    }}
                    customElements.define("ia-topnav", IaTopnav);

                    class AppRoot extends HTMLElement {{
                      constructor() {{
                        super();
                        this._ready = new Promise(res => {{ this._resolve = res; }});
                      }}
                      connectedCallback() {{
                        const sr = this.attachShadow({{ mode: "open" }});
                        this._hydrate(sr);
                        this._resolve(true);
                      }}
                      async _hydrate(sr) {{
                        await this._ready;
                        const tpl = document.createElement("template");
                        tpl.innerHTML =
                          '<?lit$100$><header><ia-topnav></ia-topnav></header>' +
                          '<main><div class="hero"><p>{tag_prefix}_Hero</p>' +
                          '<p>{tag_prefix}_Archive</p></div></main>' +
                          '<footer><p>{tag_prefix}_Footer</p></footer>';
                        const sheet = new CSSStyleSheet();
                        sheet.replaceSync(
                          ":host {{ display: block; }} " +
                          "main {{ padding: 16px; background: #fbfbfd; }} " +
                          "footer {{ padding: 12px; background: #333; color: #aaa; }}"
                        );
                        sr.adoptedStyleSheets = [sheet];
                        sr.appendChild(tpl.content.cloneNode(true));
                      }}
                    }}
                    customElements.define("app-root", AppRoot);
                  </script>
                </body></html>"#
            );
            let _ = tab.load_page("https://example.test/", &html, "", JsPolicy::browser_default());
            for tick in 0..4 {
                let _ = tab.tick_event_loop(tick * 16, 0.0, 0.0, 500_000);
            }
            let scene = layout_document_v2(tab.document(), "", &env);
            let body_id = tab.document().query_selector("body").expect("body");
            let body_b = scene.bounds_of(body_id).expect("body bounds");
            let text_runs = scene
                .paint_cmds
                .iter()
                .filter(|c| matches!(c, PaintCmd::TextRun { .. }))
                .count();
            assert!(body_b.3 > nav_h, "body h={} must exceed {nav_h}", body_b.3);
            assert!(scene.paint_cmds.len() > 20, "paint_cmds={}", scene.paint_cmds.len());
            assert!(text_runs > 10, "text_runs={text_runs}");
            assert!(has_text_run(&scene.paint_cmds, &format!("{tag_prefix}_Hero")));
            assert!(has_text_run(&scene.paint_cmds, &format!("{tag_prefix}_Footer")));
            scene
        };
        let scene_a = run_app(&nav_a, 50, "#222222");
        let scene_b = run_app(&nav_b, 86, "#194880");
        assert_ne!(scene_a.paint_cmds, scene_b.paint_cmds);
    }
}
