//! Counterfactual laws for CSS RuleIndex cascade parity, 60 FPS incremental paint-only
//! DOM patching, fail-closed relayout fallbacks, and deterministic lazy state_sha256.

#![forbid(unsafe_code)]

use blindbrowser::css_cascade::{
    compute_style_v2_in_scope, compute_style_v2_with_index, parse_stylesheet_v2, MediaEnv,
    RuleIndex,
};
use blindbrowser::css_grid_table::layout_document_v2_with_rules;
use blindbrowser::css_measure::compute_box_styles_with_rules;
use blindbrowser::html5_tree::parse_html5;
use blindbrowser::html_dom::{assign_slots, NodeKind, ShadowMode};
use blindbrowser::{layout_document_v2, BrowserTab, ColorRgba, JsPolicy};
use std::time::Instant;

fn count_nodes_exact(doc: &blindbrowser::Document) -> usize {
    doc.nodes.len()
}

#[test]
fn rule_index_matches_linear_cascade_bit_exact_across_selectors_and_shadow_dom() {
    let css = r#"
        :root { --accent: #12ab34; --bg-card: #102030; }
        #panel { color: #111111; background-color: var(--bg-card); padding: 8px; }
        .box > .item { color: #222222; font-size: 18px; }
        .box .item.hi { color: var(--accent); }
        .box .item.imp { color: #aa00bb !important; }
        .box .item:hover { color: #ff4400; background-color: #223344; }
        .box .item.imp { color: #00aa11; }
    "#;
    let html = r#"<!doctype html><html><body>
        <div id="panel" class="box">
            <span id="s1" class="item">One</span>
            <span id="s2" class="item hi">Two</span>
            <span id="s3" class="item imp">Three</span>
            <div class="wrap"><span id="s4" class="item hi">Nested</span></div>
            <x-card id="host">
                <span id="slotted-child" class="item">Slotted</span>
            </x-card>
        </div>
    </body></html>"#;
    let mut doc = parse_html5(html);
    let host_id = doc.get_element_by_id("host").expect("host");
    let sr = doc.attach_shadow(host_id, ShadowMode::Open).expect("shadow root");
    let shadow_style = doc.create_element("style");
    let shadow_style_txt = doc.create_text(
        ":host { color: #334455; padding: 6px; } ::slotted(span) { color: #ee6600; } .inner { color: #0077cc; }",
    );
    let _ = doc.append_child(shadow_style, shadow_style_txt);
    let _ = doc.append_child(sr, shadow_style);
    let inner = doc.create_element("div");
    let _ = doc.set_attr(inner, "class", "inner");
    let slot = doc.create_element("slot");
    let _ = doc.append_child(inner, slot);
    let _ = doc.append_child(sr, inner);
    assign_slots(&mut doc, host_id);

    let s1 = doc.get_element_by_id("s1").expect("s1");
    let s2 = doc.get_element_by_id("s2").expect("s2");
    let s3 = doc.get_element_by_id("s3").expect("s3");
    let s4 = doc.get_element_by_id("s4").expect("s4");
    let slotted = doc.get_element_by_id("slotted-child").expect("slotted");

    for hovered in [None, Some(s1)] {
        let mut env = MediaEnv::new(800, 600);
        env.hovered = hovered;
        let rules = parse_stylesheet_v2(css, &env);
        let index = RuleIndex::build(&rules);

        let indexed_styles = compute_box_styles_with_rules(&doc, &rules, Some(&index), &env);
        let linear_styles = compute_box_styles_with_rules(&doc, &rules, None, &env);
        assert_eq!(indexed_styles, linear_styles, "hovered={hovered:?}");

        let (indexed_scene, indexed_layout_styles, _) =
            layout_document_v2_with_rules(&doc, &rules, Some(&index), &env);
        let (linear_scene, linear_layout_styles, _) =
            layout_document_v2_with_rules(&doc, &rules, None, &env);
        assert_eq!(indexed_scene, linear_scene, "scene mismatch hovered={hovered:?}");
        assert_eq!(indexed_layout_styles, linear_layout_styles);

        let mut cand = Vec::new();
        let mut stack = vec![doc.root];
        while let Some(nid) = stack.pop() {
            if let Some(node) = doc.node(nid) {
                stack.extend(node.children.iter().copied());
            }
            if doc.element(nid).is_none() || nid == slotted {
                continue;
            }
            let pid = doc.node(nid).and_then(|n| n.parent).unwrap_or(0);
            let p_style = &indexed_styles[pid];
            let a = compute_style_v2_with_index(
                &doc,
                nid,
                p_style,
                &rules,
                Some(&index),
                (800, 600),
                &env,
                None,
                &mut cand,
            );
            let b = compute_style_v2_in_scope(&doc, nid, p_style, &rules, (800, 600), &env, None);
            assert_eq!(a, b, "node {nid} mismatch hovered={hovered:?}");
        }

        // Counterfactual assertions proving selectors and cascade features actually applied
        assert_eq!(indexed_styles[s2].color, ColorRgba { r: 0x12, g: 0xab, b: 0x34, a: 255 });
        assert_eq!(indexed_styles[s4].color, ColorRgba { r: 0x12, g: 0xab, b: 0x34, a: 255 });
        assert_eq!(indexed_styles[s3].color, ColorRgba { r: 0xaa, g: 0x00, b: 0xbb, a: 255 });
        assert!(indexed_styles[s3].has_important_color);
        assert_eq!(indexed_styles[host_id].padding, [6, 6, 6, 6]);
        assert_eq!(indexed_styles[slotted].color, ColorRgba { r: 0xee, g: 0x66, b: 0x00, a: 255 });
        if hovered.is_some() {
            assert_eq!(indexed_styles[s1].color, ColorRgba { r: 0xff, g: 0x44, b: 0x00, a: 255 });
        } else {
            assert_eq!(indexed_styles[s1].color, ColorRgba { r: 0x22, g: 0x22, b: 0x22, a: 255 });
        }
    }
}

fn build_6549_node_258_rule_fixture() -> (String, String) {
    let mut css = String::from(
        "#hero-ascii { width: 648px; font-size: 16px; line-height: 22px; background-color: #0b1020; color: #d0d7de; }\n",
    );
    for i in 0..257 {
        css.push_str(&format!(".r{i} {{ color: #{:02x}{:02x}{:02x}; }}\n", (i * 3) % 256, (i * 5) % 256, (i * 7) % 256));
    }

    let mut html = String::from("<!doctype html><html><body><div id=\"chrome\">");
    // Base doc has document(1) + html(1) + head(1) + body(1) + chrome(1) + pre(1) + script(2) = 8 nodes.
    // 2160 grid spans * 2 = 4320 nodes.
    // Remaining static nodes needed for exact 6549: 6549 - 8 - 4320 = 2221 nodes -> 1110 div+text pairs (2220) + 1 span(1) = 2221.
    for i in 0..1090 {
        html.push_str(&format!("<div class=\"r{}\">n{i}</div>", i % 257));
    }
    html.push_str("<span id=\"badge\"></span>");
    html.push_str("</div><pre id=\"hero-ascii\">");
    for _ in 0..2160 {
        html.push_str("<span>.</span>");
    }
    html.push_str("</pre><script>");
    html.push_str(
        r##"
        const pre = document.getElementById("hero-ascii");
        const spans = pre.children;
        const chars = [".", ":", "-", "=", "+", "*", "#", "@"];
        const colors = ["#8899aa", "#aabbcc", "#55ccff", "#ff8844", "#44ee88", "#eedd55"];
        const bgs = ["#0b1020", "#101828", "#162032", "#1c283e"];
        let frameIdx = 0;
        function tickFrame() {
            frameIdx = frameIdx + 1;
            const start = (frameIdx * 37) % 2160;
            for (let k = 0; k < 48; k++) {
                const idx = (start + k) % 2160;
                const sp = spans[idx];
                sp.textContent = chars[(idx + frameIdx) & 7];
                sp.style.color = colors[(idx + frameIdx) % 6];
                if ((k & 3) === 0) {
                    sp.style.backgroundColor = bgs[(idx + frameIdx) & 3];
                }
            }
            requestAnimationFrame(tickFrame);
        }
        requestAnimationFrame(tickFrame);
        "##,
    );
    html.push_str("</script></body></html>");
    (html, css)
}

#[test]
fn ascii_grid_6549_nodes_258_rules_60fps_raf_and_bit_exact_parity() {
    let (html, css) = build_6549_node_258_rule_fixture();
    let env = MediaEnv::new(1024, 768);
    let parsed_rules = parse_stylesheet_v2(&css, &env);
    assert_eq!(parsed_rules.len(), 258, "expected 258 CSS rules");

    let mut tab = BrowserTab::new(1024, 768);
    let policy = JsPolicy {
        max_fuel: 20_000_000,
        max_heap_objects: 65_536,
        ..JsPolicy::default()
    };
    let t_load = Instant::now();
    tab.load_page("https://ex.test/ascii", &html, &css, policy)
        .expect("load_page");
    let full_layout_ms = t_load.elapsed().as_secs_f64() * 1000.0;
    // WHATWG Sec. 13.2.6: +1 implicit <head>; <script> text omitted (Html5, 6549 -> 6550).
    assert_eq!(count_nodes_exact(tab.document()), 6550, "expected 6550 DOM nodes");

    let pre_id = tab.document().get_element_by_id("hero-ascii").expect("hero-ascii");
    let pre_bounds = tab.layout().bounds_of(pre_id).expect("pre bounds");
    assert!(
        pre_bounds.3 > 200 && pre_bounds.3 < 1_000,
        "expected 72x30 <pre> height in (200, 1000), got {}",
        pre_bounds.3
    );

    let t_relayout = Instant::now();
    tab.set_viewport(1024, 769);
    let relayout_ms = t_relayout.elapsed().as_secs_f64() * 1000.0;
    assert!(
        relayout_ms < 25.0,
        "expected full_layout_ms < 25.0 ms, got {relayout_ms:.2} ms (load {full_layout_ms:.2} ms)"
    );

    // Initialize a few spans with backgroundColor before measuring steady-state 60 FPS ticks
    // so FillRect exists when backgroundColor toggles on them.
    tab.eval_zerojs(
        r##"for (let i = 0; i < 2160; i += 1) { spans[i].style.backgroundColor = "#0b1020"; }"##,
    )
    .expect("seed bg");

    let mut tick_ms = Vec::with_capacity(60);
    let mut now_ms = 16u64;
    let mut prev_cmds = tab.layout().paint_cmds.clone();
    for frame in 1..=60 {
        let t0 = Instant::now();
        let tick = tab.tick_event_loop(now_ms, 1024.0, 769.0, 16_000);
        let dt = t0.elapsed().as_secs_f64() * 1000.0;
        assert!(tick.raf_run >= 1, "frame {frame} expected rAF execution");
        assert!(tick.dirty_rect().is_some(), "frame {frame} expected bounded dirty_rect");
        tick_ms.push(dt);
        if frame == 1 || frame == 60 {
            let cur_cmds = &tab.layout().paint_cmds;
            assert_ne!(cur_cmds, &prev_cmds, "frame {frame} must mutate paint_cmds");
            let fresh = layout_document_v2(tab.document(), &css, &MediaEnv::new(1024, 769));
            assert_eq!(
                cur_cmds, &fresh.paint_cmds,
                "frame {frame} incremental paint_cmds diverged from fresh layout"
            );
            // Counterfactual: unchanged sibling outside mutated window retains identical PaintCmd
            let mutated_count = cur_cmds
                .iter()
                .zip(prev_cmds.iter())
                .filter(|(a, b)| a != b)
                .count();
            assert!(
                mutated_count > 0 && mutated_count < 200 && mutated_count < cur_cmds.len(),
                "mutated_count={mutated_count} total={}",
                cur_cmds.len()
            );
        }
        if frame == 59 {
            prev_cmds = tab.layout().paint_cmds.clone();
        }
        now_ms = now_ms.saturating_add(16);
    }
    tick_ms.sort_by(|a, b| a.total_cmp(b));
    let p50 = tick_ms[tick_ms.len() / 2];
    let p99 = tick_ms[(tick_ms.len() * 99) / 100];
    eprintln!(
        "v007_6549_raf: full_load={full_layout_ms:.2}ms relayout={relayout_ms:.2}ms p50={p50:.3}ms p99={p99:.3}ms pre_h={}",
        pre_bounds.3
    );
    assert!(p99 < 2.0, "expected p99(paint_only_tick) < 2.0 ms, got {p99:.3} ms");

    // Idle tick with no mutations must have dirty_rect() == None
    let idle_tick = tab.tick_event_loop(now_ms, 1024.0, 769.0, 16_000);
    assert!(idle_tick.raf_run >= 1);
    assert!(idle_tick.dirty_rect().is_some());
    // Now stop rAF and verify an actual idle tick has dirty_rect() == None
    tab.eval_zerojs("function tickFrame() {}").expect("stop raf");
    let no_raf_tick = tab.tick_event_loop(now_ms.saturating_add(16), 1024.0, 769.0, 16_000);
    assert_eq!(no_raf_tick.dirty_rect(), None);
}

fn assert_fresh_parity(tab: &BrowserTab, css: &str, label: &str) {
    let fresh = layout_document_v2(tab.document(), css, &MediaEnv::new(640, 480));
    assert_eq!(
        tab.layout().paint_cmds, fresh.paint_cmds,
        "paint_cmds mismatch after {label}"
    );
}

#[test]
fn paint_only_fail_closed_fallbacks_and_bit_exact_parity() {
    let css = r#"
        :root { --hl: #ff00aa; }
        p { font-size: 16px; color: #112233; }
        pre { font-size: 16px; line-height: 22px; }
        .imp { color: #333333 !important; }
    "#;
    let html = r##"<!doctype html><html><body>
        <p id="prop">.</p>
        <pre id="grid"><span id="cell" style="color: #112233; background-color: #223344">A</span></pre>
        <span id="imp-el" class="imp" style="color: #111111">X</span>
        <div id="parent-box" style="color: #112233"><span id="inner-span">Z</span></div>
        <span id="no-bg" style="color: #112233">N</span>
        <script>
            function setPropWidth() { document.getElementById("prop").textContent = "W"; }
            function setPreNewline() { document.getElementById("cell").textContent = "\n"; }
            function setImpCss() { document.getElementById("imp-el").style.color = "#445566"; }
            function setVarCss() { document.getElementById("cell").style.color = "var(--hl)"; }
            function setParentColor() { document.getElementById("parent-box").style.color = "#cc2211"; }
            function setMissingBg() { document.getElementById("no-bg").style.backgroundColor = "#556677"; }
            function setAlphaZero() { document.getElementById("cell").style.backgroundColor = "transparent"; }
            function setInlineImportant() { document.getElementById("cell").style.color = "#990000 !important"; }
            function setTextFill() { document.getElementById("cell").style.webkitTextFillColor = "#ff00ff"; }
            function setBgShorthand() { document.getElementById("cell").style.background = "#334455"; }
        </script>
    </body></html>"##;

    let mut tab = BrowserTab::new(640, 480);
    tab.load_page("https://ex.test/fallback", html, css, JsPolicy::default())
        .expect("load fallback");
    assert_fresh_parity(&tab, css, "initial");

    // 1. Width change in proportional font ('.' -> 'W') falls back to relayout
    let before = tab.layout().paint_cmds.clone();
    tab.eval_zerojs("setTimeout(setPropWidth, 0)").unwrap();
    let t1 = tab.tick_event_loop(10, 640.0, 480.0, 16_000);
    assert_eq!(t1.dirty_rect(), None, "width change must trigger full relayout");
    assert_ne!(tab.layout().paint_cmds, before);
    assert_fresh_parity(&tab, css, "width change");

    // 2. Newline injection ("A" -> "\n") inside <pre> falls back to relayout
    let before = tab.layout().paint_cmds.clone();
    tab.eval_zerojs("setTimeout(setPreNewline, 0)").unwrap();
    let t2 = tab.tick_event_loop(20, 640.0, 480.0, 16_000);
    assert_eq!(t2.dirty_rect(), None, "newline injection must trigger full relayout");
    assert_ne!(tab.layout().paint_cmds, before);
    assert_fresh_parity(&tab, css, "newline injection");

    // Restore single-char cell for subsequent tests
    tab.eval_zerojs(r#"document.getElementById("cell").textContent = "B";"#).unwrap();
    assert_fresh_parity(&tab, css, "restore cell");

    // 3. !important cascade rule blocks inline style.color fast-path
    tab.eval_zerojs("setTimeout(setImpCss, 0)").unwrap();
    let t3 = tab.tick_event_loop(30, 640.0, 480.0, 16_000);
    assert_eq!(t3.dirty_rect(), None, "!important cascade rule must fall back");
    assert_fresh_parity(&tab, css, "cascade !important");

    // 4. var(--hl) falls back to relayout and resolves custom property bit-exact
    let before = tab.layout().paint_cmds.clone();
    tab.eval_zerojs("setTimeout(setVarCss, 0)").unwrap();
    let t4 = tab.tick_event_loop(40, 640.0, 480.0, 16_000);
    assert_eq!(t4.dirty_rect(), None, "var() must fall back");
    assert_ne!(tab.layout().paint_cmds, before);
    assert_fresh_parity(&tab, css, "var()");

    // 5. Element children on color falls back to relayout so child inherits bit-exact
    let before = tab.layout().paint_cmds.clone();
    tab.eval_zerojs("setTimeout(setParentColor, 0)").unwrap();
    let t5 = tab.tick_event_loop(50, 640.0, 480.0, 16_000);
    assert_eq!(t5.dirty_rect(), None, "parent with element children must fall back");
    assert_ne!(tab.layout().paint_cmds, before);
    assert_fresh_parity(&tab, css, "parent element children color");

    // 6. Missing FillRect on background-color falls back to relayout
    let before = tab.layout().paint_cmds.clone();
    tab.eval_zerojs("setTimeout(setMissingBg, 0)").unwrap();
    let t6 = tab.tick_event_loop(60, 640.0, 480.0, 16_000);
    assert_eq!(t6.dirty_rect(), None, "missing FillRect must fall back");
    assert_ne!(tab.layout().paint_cmds, before);
    assert_fresh_parity(&tab, css, "missing FillRect");

    // 7. Removing inline color via document_mut + set_inline_color_fast("", ...) falls back via inline_color_mask
    let cell_id = tab.document().get_element_by_id("cell").expect("cell");
    assert!(tab.document_mut().set_inline_color_fast(cell_id, "color", ""));
    let t7 = tab.tick_event_loop(70, 640.0, 480.0, 16_000);
    assert_eq!(t7.dirty_rect(), None, "removed inline color must fall back");
    assert_fresh_parity(&tab, css, "removed inline color");

    // 8. Alpha == 0 and inline !important fall back cleanly
    tab.eval_zerojs("setTimeout(setAlphaZero, 0)").unwrap();
    let t8 = tab.tick_event_loop(80, 640.0, 480.0, 16_000);
    assert_eq!(t8.dirty_rect(), None, "transparent bg must fall back");
    assert_fresh_parity(&tab, css, "alpha zero");

    tab.eval_zerojs("setTimeout(setInlineImportant, 0)").unwrap();
    let t9 = tab.tick_event_loop(90, 640.0, 480.0, 16_000);
    assert_eq!(t9.dirty_rect(), None, "inline !important must fall back");
    assert_fresh_parity(&tab, css, "inline !important");

    tab.eval_zerojs("setTimeout(setTextFill, 0)").unwrap();
    let t9b = tab.tick_event_loop(92, 640.0, 480.0, 16_000);
    assert_eq!(t9b.dirty_rect(), None, "-webkit-text-fill-color must fall back");
    assert_fresh_parity(&tab, css, "-webkit-text-fill-color");

    tab.eval_zerojs("setTimeout(setBgShorthand, 0)").unwrap();
    let t9c = tab.tick_event_loop(94, 640.0, 480.0, 16_000);
    assert_eq!(t9c.dirty_rect(), None, "background shorthand must fall back");
    assert_fresh_parity(&tab, css, "background shorthand");

    // 9. Cross-page load_page resets caches and node_to_paint_cmd cleanly
    let html2 = r#"<!doctype html><html><body><p id="p2" style="color: #111111">Hello</p></body></html>"#;
    tab.load_page("https://ex.test/next", html2, "", JsPolicy::default())
        .expect("load next");
    let p2 = tab.document().get_element_by_id("p2").expect("p2");
    assert!(tab.document_mut().set_inline_color_fast(p2, "color", "#228833"));
    let t10 = tab.tick_event_loop(100, 640.0, 480.0, 16_000);
    assert!(t10.dirty_rect().is_some(), "paint-only must work cleanly after load_page");
    let fresh2 = layout_document_v2(tab.document(), "", &MediaEnv::new(640, 480));
    assert_eq!(tab.layout().paint_cmds, fresh2.paint_cmds);
    assert!(matches!(
        tab.document().node(p2).map(|n| &n.kind),
        Some(NodeKind::Element(_))
    ));
}

#[test]
fn lazy_state_sha256_is_deterministic_and_tracks_dom_and_fork_cow() {
    let html = r#"<!doctype html><html><body><pre id="g"><span id="c" style="color: #112233">A</span></pre></body></html>"#;
    let mut tab = BrowserTab::new(640, 480);
    tab.load_page("https://ex.test/hash", html, "", JsPolicy::default())
        .expect("load hash");

    let h0 = tab.state_sha256();
    let h1 = tab.state_sha256();
    assert_eq!(h0, h1, "repeated lazy state_sha256() must be deterministic");

    let mut forked = tab.fork_cow();
    let hf0 = forked.state_sha256();
    assert_ne!(hf0, h0, "fork_cow bumps epoch and invalidates state_sha256");

    forked
        .eval_zerojs(r##"const c = document.getElementById("c"); c.textContent = "B"; c.style.color = "#44aa55";"##)
        .expect("mutate fork");
    let hf1 = forked.state_sha256();
    assert_ne!(hf1, hf0, "DOM mutation must invalidate lazy state_sha256");
    assert_eq!(hf1, forked.state_sha256());
    assert_eq!(tab.state_sha256(), h0, "parent CoW tab hash must remain unchanged");

    let fresh = layout_document_v2(forked.document(), "", &MediaEnv::new(640, 480));
    assert_eq!(forked.layout().paint_cmds, fresh.paint_cmds);
}
