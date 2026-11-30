//! Counterfactual invariants for dynamic `<style>` insertion, ShadowRoot CSS scoping,
//! airlocked dynamic `<script src>` chunk execution, and Danger-Model Signal-2 locks.

use blindbrowser::agent_dom::EventLoopTick;
use blindbrowser::{
    parse_html5, BrowserTab, ColorRgba, Document, JsPolicy, JsTrap, JsVal, NetCapability,
    PaintCmd, RegVm,
};

fn has_text_color(tab: &BrowserTab, needle: &str, want: ColorRgba) -> bool {
    tab.layout().paint_cmds.iter().any(|cmd| {
        matches!(
            cmd,
            PaintCmd::TextRun { text, color, .. } if text.contains(needle) && *color == want
        )
    })
}

fn has_fill_color(tab: &BrowserTab, want: ColorRgba) -> bool {
    tab.layout()
        .paint_cmds
        .iter()
        .any(|cmd| matches!(cmd, PaintCmd::FillRect { color, .. } if *color == want))
}

#[test]
fn law_event_loop_tick_layout_and_document_empty_signal2_lock() {
    assert_eq!(std::mem::size_of::<EventLoopTick>(), 128);
    assert_eq!(std::mem::align_of::<EventLoopTick>(), 64);

    let empty = Document::empty();
    assert!(!empty.allow_dynamic_style);
    assert!(!empty.allow_airlocked_script_src);

    let parsed = parse_html5("<html><body><div id='a'>hi</div></body></html>");
    assert!(!parsed.allow_dynamic_style);
    assert!(!parsed.allow_airlocked_script_src);

    // Bare RegVm + Document::empty() keeps Signal-2 K5-Security lock intact.
    let mut vm = RegVm::new(JsPolicy::default());
    let mut doc = Document::empty();
    let err_script = vm.eval_ts_with_doc("document.createElement('script')", Some(&mut doc));
    assert!(matches!(err_script, Err(JsTrap::TypeError(_))));
    let err_style = vm.eval_ts_with_doc("document.createElement('style')", Some(&mut doc));
    assert!(matches!(err_style, Err(JsTrap::TypeError(_))));

    // BrowserTab enables both Danger-Model policy flags in new() and load_page().
    let mut tab = BrowserTab::new(800, 600);
    assert!(tab.document().allow_dynamic_style);
    assert!(tab.document().allow_airlocked_script_src);
    let _ = tab
        .load_page("https://example.test/", "<div>ok</div>", "", JsPolicy::default())
        .expect("load_page");
    assert!(tab.document().allow_dynamic_style);
    assert!(tab.document().allow_airlocked_script_src);
}

#[test]
fn law_dynamic_style_light_shadow_and_detached_isolation() {
    let mut tab = BrowserTab::new(800, 600);
    let html = r#"
        <html><body>
            <div id="light-box">LightText</div>
            <x-card id="host"></x-card>
        </body></html>
    "#;
    tab.load_page("https://spa.example.test/", html, "", JsPolicy::default())
        .expect("load_page");

    let red = ColorRgba { r: 255, g: 0, b: 0, a: 255 };
    let blue_bg = ColorRgba { r: 17, g: 34, b: 51, a: 255 };
    let green = ColorRgba { r: 0, g: 200, b: 0, a: 255 };
    let detached_bogus = ColorRgba { r: 18, g: 52, b: 86, a: 255 };

    assert!(!has_text_color(&tab, "LightText", red));
    assert!(!has_fill_color(&tab, blue_bg));
    let before_cmds = tab.layout().paint_cmds.clone();

    // Detached <style> MUST have zero effect on PaintCmds.
    tab.eval_zerojs(
        r#"
        const detached = document.createElement('style');
        detached.textContent = '#light-box, div { color: #123456; background-color: #123456; }';
        "#,
    )
    .expect("detached style");
    assert_eq!(tab.layout().paint_cmds, before_cmds);
    assert!(!has_text_color(&tab, "LightText", detached_bogus));

    // Light DOM <style> (textContent set BEFORE appendChild) mutates PaintCmd colors.
    tab.eval_zerojs(
        r#"
        const st1 = document.createElement('style');
        st1.textContent = '#light-box { color: #ff0000; background-color: #112233; }';
        document.head.appendChild(st1);
        "#,
    )
    .expect("light style before append");
    assert_ne!(tab.layout().paint_cmds, before_cmds);
    assert!(has_text_color(&tab, "LightText", red));
    assert!(has_fill_color(&tab, blue_bg));

    // Light DOM <style> (appendChild BEFORE textContent) also mutates PaintCmd colors.
    let purple = ColorRgba { r: 128, g: 0, b: 128, a: 255 };
    tab.eval_zerojs(
        r#"
        const st2 = document.createElement('style');
        document.head.appendChild(st2);
        st2.textContent = '#light-box { color: #800080; }';
        "#,
    )
    .expect("light style after append");
    assert!(has_text_color(&tab, "LightText", purple));

    // ShadowRoot <style> mutates shadow content without leaking to light DOM.
    tab.eval_zerojs(
        r#"
        const host = document.getElementById('host');
        const sr = host.attachShadow({ mode: 'open' });
        const shSpan = document.createElement('span');
        shSpan.textContent = 'ShadowText';
        sr.appendChild(shSpan);
        const shStyle = document.createElement('style');
        shStyle.textContent = 'span { color: #00c800; }';
        sr.appendChild(shStyle);
        "#,
    )
    .expect("shadow style");
    assert!(has_text_color(&tab, "ShadowText", green));
    assert!(!has_text_color(&tab, "LightText", green));
}

#[test]
fn law_dynamic_script_chunks_bidirectional_events_security_and_inline_inert() {
    let mut net = NetCapability::default();
    net.allowed_hosts = vec!["cdn.example.test".to_string()];
    let mut policy = JsPolicy::default();
    policy.net = net;

    let mut tab = BrowserTab::new(800, 600);
    let html = r#"
        <html><body>
            <div id="status">booting</div>
            <script>
                window.__inlineHit = false;
                window.__onloadHits = 0;
                window.__aelLoadHits = 0;
                window.__onerrorHits = 0;
                window.__aelErrorHits = 0;

                // Inline textContent / innerHTML on JS-created <script> MUST stay 100% inert.
                const inlineAttempt = document.createElement('script');
                inlineAttempt.textContent = 'window.__inlineHit = true; document.getElementById("status").textContent = "pwned";';
                inlineAttempt.innerHTML = 'window.__inlineHit = true;';
                document.body.appendChild(inlineAttempt);

                // Order 1: src BEFORE appendChild (relative URL resolved against page URL).
                const s1 = document.createElement('script');
                s1.src = '/chunks/chunk1.js';
                s1.onload = function(ev) { window.__onloadHits += (ev && ev.type === 'load') ? 1 : 0; };
                s1.addEventListener('load', function(ev) { window.__aelLoadHits += (ev && ev.type === 'load') ? 1 : 0; });
                document.head.appendChild(s1);

                // Order 2: appendChild BEFORE src.
                const s2 = document.createElement('script');
                document.body.appendChild(s2);
                s2.onload = function() { window.__onloadHits += 1; };
                s2.addEventListener('load', function() { window.__aelLoadHits += 1; });
                s2.src = 'https://cdn.example.test/chunks/chunk2.js';

                // Order 3: DocumentFragment insertion.
                const frag = document.createDocumentFragment();
                const s3 = document.createElement('script');
                s3.src = 'https://cdn.example.test/chunks/fail.js';
                s3.onerror = function(ev) { window.__onerrorHits += (ev && ev.type === 'error') ? 1 : 0; };
                s3.addEventListener('error', function() { window.__aelErrorHits += 1; });
                frag.appendChild(s3);
                document.body.appendChild(frag);

                // Order 4: Blocked secret / path-smuggling URL must fail closed and fire error.
                const s4 = document.createElement('script');
                s4.src = 'https://cdn.example.test/tok_leak/evil.js';
                s4.onerror = function() { window.__onerrorHits += 1; };
                s4.addEventListener('error', function() { window.__aelErrorHits += 1; });
                document.head.appendChild(s4);
            </script>
        </body></html>
    "#;
    tab.load_page("https://cdn.example.test/app", html, "", policy)
        .expect("load_page");

    assert_eq!(tab.eval_zerojs("window.__inlineHit").expect("inlineHit"), JsVal::Bool(false));
    assert!(tab.document().nodes.iter().any(|n| format!("{:?}", n.kind).contains("booting")));

    let chunks = tab.take_pending_script_chunks();
    assert_eq!(chunks.len(), 4);
    assert_eq!(chunks[0].url, "https://cdn.example.test/chunks/chunk1.js");
    assert_eq!(chunks[1].url, "https://cdn.example.test/chunks/chunk2.js");
    assert_eq!(chunks[2].url, "https://cdn.example.test/chunks/fail.js");
    assert_eq!(chunks[3].url, "https://cdn.example.test/tok_leak/evil.js");
    // Draining again returns empty (idempotent).
    assert!(tab.take_pending_script_chunks().is_empty());

    let before_chunk_cmds = tab.layout().paint_cmds.clone();
    tab.resolve_script_chunk(
        chunks[0].id,
        true,
        r#"document.getElementById('status').textContent = 'hydrated-1';"#,
    );
    assert_ne!(tab.layout().paint_cmds, before_chunk_cmds);

    tab.resolve_script_chunk(
        chunks[1].id,
        true,
        r#"Promise.resolve().then(() => { document.getElementById('status').textContent = 'hydrated-2'; });"#,
    );
    tab.resolve_script_chunk(chunks[2].id, false, "");
    tab.resolve_script_chunk(chunks[3].id, true, r#"window.__inlineHit = true;"#);

    assert_eq!(tab.eval_zerojs("window.__inlineHit").expect("still false"), JsVal::Bool(false));
    assert_eq!(tab.eval_zerojs("window.__onloadHits").expect("onload"), JsVal::Num(2.0));
    assert_eq!(tab.eval_zerojs("window.__aelLoadHits").expect("aelLoad"), JsVal::Num(2.0));
    assert_eq!(tab.eval_zerojs("window.__onerrorHits").expect("onerror"), JsVal::Num(2.0));
    assert_eq!(tab.eval_zerojs("window.__aelErrorHits").expect("aelError"), JsVal::Num(2.0));
    assert_eq!(
        tab.eval_zerojs("document.getElementById('status').textContent")
            .expect("status text"),
        JsVal::Str("hydrated-2".to_string())
    );
    assert!(!tab.blocked_traps().is_empty());
}

#[test]
fn law_dynamic_script_chunk_cap_64() {
    let mut tab = BrowserTab::new(800, 600);
    tab.load_page("https://cdn.example.test/", "<html><body></body></html>", "", JsPolicy::default())
        .expect("load_page");
    tab.eval_zerojs(
        r#"
        for (let i = 0; i < 80; i++) {
            const s = document.createElement('script');
            s.src = 'https://cdn.example.test/c' + i + '.js';
            document.head.appendChild(s);
        }
        "#,
    )
    .expect("loop create scripts");
    let chunks = tab.take_pending_script_chunks();
    assert_eq!(chunks.len(), 64);
}
