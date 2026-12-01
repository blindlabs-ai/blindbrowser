//! Counterfactual V3 tests for ZeroRun DOM bridge (`createElement`, `textContent`,
//! `setAttribute`, `appendChild`, `document.body`), `FuelExhausted` trap, and `PaintCmd::DrawImage`.

use blindbrowser::{BrowserTab, Document, JsPolicy, JsTrap, PaintCmd, RegVm};

#[test]
fn inline_script_dom_mutations_change_layout_scene_counterfactually() {
    let html = r#"<!doctype html>
<html>
<head><style>.ok { color: #10B981; font-size: 14px; } .poster { border-radius: 12px; }</style></head>
<body>
  <div id="out">before</div>
  <img class="poster" src="https://i.ytimg.com/vi/5C_HPTJg5ek/hqdefault.jpg" alt="Rust">
  <script>
    const el = document.getElementById("out");
    const prev = el.textContent;
    el.textContent = "after:" + prev;
    const badge = document.createElement("span");
    badge.setAttribute("class", "ok");
    badge.setAttribute("id", "js-badge");
    badge.textContent = "JS_DOM_READY";
    el.appendChild(badge);
    const img = document.querySelector("img");
    console.log("tag=" + img.tagName + " attr=" + badge.getAttribute("class"));
    const footer = document.createElement("p");
    footer.className = "ok";
    footer.textContent = "BODY_APPENDED";
    document.body.appendChild(footer);
  </script>
</body>
</html>"#;

    let mut tab_enabled = BrowserTab::new(800, 600);
    let rep_on = tab_enabled
        .load_page("https://example.test/", html, "", JsPolicy::default())
        .expect("load_page with JS enabled");
    assert_eq!(rep_on.scripts_executed, 1);
    assert!(rep_on.fuel_used > 0);
    assert!(rep_on.console_logs.iter().any(|l| l == "tag=IMG attr=ok"));

    let texts_on: Vec<String> = tab_enabled
        .layout()
        .paint_cmds
        .iter()
        .filter_map(|c| match c {
            PaintCmd::TextRun { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert!(texts_on.iter().any(|t| t.contains("after:before")), "missing mutated text: {texts_on:?}");
    assert!(texts_on.iter().any(|t| t.contains("JS_DOM_READY")), "missing appended badge: {texts_on:?}");
    assert!(texts_on.iter().any(|t| t.contains("BODY_APPENDED")), "missing body child: {texts_on:?}");

    // Verify DrawImage emitted with CSS 2.1 Sections 10.3.2/10.6.2 intrinsic default 300x150 and rounded radius
    let img_cmd = tab_enabled.layout().paint_cmds.iter().find_map(|c| match c {
        PaintCmd::DrawImage { rect, src, alt, radius, .. } => Some((rect, src, alt, *radius)),
        _ => None,
    });
    let (rect, src, alt, radius) = img_cmd.expect("expected PaintCmd::DrawImage for <img>");
    assert_eq!(src, "https://i.ytimg.com/vi/5C_HPTJg5ek/hqdefault.jpg");
    assert_eq!(alt, "Rust");
    assert_eq!(radius, 12);
    assert_eq!(rect.w, 300);
    assert_eq!(rect.h, 150);

    // Counterfactual baseline: zero fuel traps script before mutating DOM
    let no_js_policy = JsPolicy { max_fuel: 0, ..Default::default() };
    let mut tab_disabled = BrowserTab::new(800, 600);
    let rep_off = tab_disabled
        .load_page("https://example.test/", html, "", no_js_policy)
        .expect("load_page with zero fuel");
    assert_eq!(rep_off.scripts_executed, 0);
    assert!(rep_off.blocked_traps.contains(&JsTrap::FuelExhausted));
    let texts_off: Vec<String> = tab_disabled
        .layout()
        .paint_cmds
        .iter()
        .filter_map(|c| match c {
            PaintCmd::TextRun { text, .. } => Some(text.clone()),
            _ => None,
        })
        .collect();
    assert_ne!(texts_on, texts_off);
    assert!(texts_off.iter().any(|t| t == "before"));
    assert!(!texts_off.iter().any(|t| t.contains("JS_DOM_READY")));
}

#[test]
fn hostile_infinite_loop_traps_fuel_and_dom_guards_reject_cycles_and_script_tags() {
    let mut tab = BrowserTab::new(800, 600);
    let _ = tab.load_page(
        "https://example.test/",
        "<body><div id=\"root\">safe</div></body>",
        "",
        JsPolicy { max_fuel: 500, ..JsPolicy::default() },
    );

    let inf = tab.eval_zerojs("while (true) {}");
    assert_eq!(inf, Err(JsTrap::FuelExhausted));

    // Fresh tab for Danger-Model security guards
    let mut tab2 = BrowserTab::new(800, 600);
    let _ = tab2.load_page("https://example.test/", "<body><div id=\"a\"></div></body>", "", JsPolicy::default());
    let obj_tag = tab2.eval_zerojs("document.createElement(\"object\")");
    assert!(matches!(obj_tag, Err(JsTrap::TypeError(_))), "object tag must be blocked: {obj_tag:?}");
    let iframe_tag = tab2.eval_zerojs("document.createElement(\"iframe\")");
    assert!(matches!(iframe_tag, Ok(blindbrowser::JsVal::Element(_))), "inert iframe element must be allowed: {iframe_tag:?}");
    let inline_script = tab2.eval_zerojs(
        "const s = document.createElement(\"script\"); s.textContent = \"document.getElementById('a').textContent = 'PWNED'\"; document.body.appendChild(s); document.getElementById('a').textContent",
    );
    assert_eq!(inline_script, Ok(blindbrowser::JsVal::Str(String::new())));
    let _ = tab2.tick_event_loop(16, 800.0, 600.0, 8_000);
    let after_tick = tab2.eval_zerojs("document.getElementById('a').textContent");
    assert!(
        !matches!(after_tick, Ok(blindbrowser::JsVal::Str(ref s)) if s.contains("PWNED")),
        "JS-created inline script must never execute: {after_tick:?}"
    );
    assert!(
        !tab2.layout().paint_cmds.iter().any(|c| matches!(c, PaintCmd::TextRun { text, .. } if text.contains("PWNED"))),
        "JS-created inline script must not paint PWNED"
    );
    let mut bare_vm = RegVm::new(JsPolicy::default());
    let mut bare_doc = Document::empty();
    let bare_script = bare_vm.eval_ts_with_doc("document.createElement(\"script\")", Some(&mut bare_doc));
    assert!(matches!(bare_script, Err(JsTrap::TypeError(_))), "bare RegVm script tag must be blocked: {bare_script:?}");
    let cycle = tab2.eval_zerojs("const a = document.getElementById(\"a\"); a.appendChild(a);");
    assert!(matches!(cycle, Err(JsTrap::TypeError(_))), "self-cycle must be blocked: {cycle:?}");
    let xss_attr = tab2.eval_zerojs("const a = document.getElementById(\"a\"); a.setAttribute(\"onclick\", \"alert(1)\")");
    assert_eq!(xss_attr, Ok(blindbrowser::JsVal::Bool(false)));
    let js_url = tab2.eval_zerojs("const a = document.getElementById(\"a\"); a.setAttribute(\"href\", \"javascript:alert(1)\")");
    assert_eq!(js_url, Ok(blindbrowser::JsVal::Bool(false)));
}
