//! Counterfactual laws for WHATWG HTML5 Sec 13.4 inert `<script>` fragment parsing
//! (`innerHTML` / `insertAdjacentHTML` / `createContextualFragment`):
//! preserves inert `<script>` DOM nodes (curing `<ScrollRestoration>` `removeChild(null)`)
//! while strictly preventing inline/external JS execution and layout/textContent leaks.

#![forbid(unsafe_code)]

use blindbrowser::{BrowserTab, JsPolicy, JsVal, NetCapability};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn verify_innerhtml_inert_script_no_xss(seed: u64) -> (bool, bool, bool) {
    let mut st = seed ^ 0xA5A5_5A5A_1234_5678;
    let tok = splitmix64(&mut st);

    let mut policy = JsPolicy::browser_default();
    policy.net = NetCapability {
        allowed_hosts: vec!["cdn.example.test".to_string()],
    };
    let mut tab = BrowserTab::new(800, 600);
    let page = format!(
        "<!doctype html><html><body>\
         <div id=\"host\">ok</div>\
         <script>window.__p0 = 0x{tok:x};</script>\
         <script>window.__p1 = 0x{:x};</script>\
         </body></html>",
        tok.wrapping_add(1)
    );
    tab.load_page("https://cdn.example.test/app", &page, "", policy)
        .expect("load_page");

    let js = format!(
        r#"
        (() => {{
            const k = "__xss_{tok:016x}";
            const d = document.createElement("div");
            const payload = "window['" + k + "']=1;";
            d.innerHTML = '<script src="https://cdn.example.test/x_{tok:016x}.js" onclick="window[\'' + k + '\']=2">' + payload + '</script>';
            const first = d.firstChild;
            const tagOk = Boolean(first && first.tagName === "SCRIPT" && first.textContent === payload);
            const noInlineAttr = Boolean(first && !first.hasAttribute("onclick"));
            const parentTextEmpty = d.textContent === "";
            const removed = d.removeChild(first);
            const removeOk = Boolean(removed === first && d.childNodes.length === 0);
            document.body.appendChild(removed);
            removed.src = "https://cdn.example.test/later_{tok:016x}.js";
            return [
                tagOk && noInlineAttr && parentTextEmpty,
                removeOk,
                typeof window[k] === "undefined",
                first ? first.textContent : ""
            ].join("|");
        }})()
        "#
    );
    let pre = tab.eval_zerojs(&js).expect("eval innerHTML inert script");
    let _ = tab.tick_event_loop(20, 800.0, 600.0, 50_000);
    let post_undef = tab
        .eval_zerojs(&format!("typeof window['__xss_{tok:016x}'] === 'undefined'"))
        .expect("post tick undef");
    let chunks_empty = tab.take_pending_script_chunks().is_empty();
    let p0_ok = tab.eval_zerojs(&format!("window.__p0 === 0x{tok:x}")).expect("p0");
    let p1_ok = tab
        .eval_zerojs(&format!("window.__p1 === 0x{:x}", tok.wrapping_add(1)))
        .expect("p1");

    let JsVal::Str(summary) = pre else {
        return (false, false, false);
    };
    let mut parts = summary.split('|');
    let tag_ok = parts.next() == Some("true");
    let remove_ok = parts.next() == Some("true");
    let pre_undef = parts.next() == Some("true");
    let xss_undef = pre_undef
        && post_undef == JsVal::Bool(true)
        && chunks_empty
        && p0_ok == JsVal::Bool(true)
        && p1_ok == JsVal::Bool(true);
    (tag_ok, remove_ok, xss_undef)
}

#[test]
fn counterfactual_innerhtml_inert_script_no_xss() {
    let mut st = 0xDEAD_BEEF_CAFE_0008u64;
    let s1 = splitmix64(&mut st);
    let s2 = splitmix64(&mut st);
    assert_ne!(s1, s2);

    for seed in [s1, s2, splitmix64(&mut st), splitmix64(&mut st)] {
        assert_eq!(
            verify_innerhtml_inert_script_no_xss(seed),
            (true, true, true),
            "inert script contract failed for seed {seed:#x}"
        );
    }

    let mut tab1 = BrowserTab::new(800, 600);
    let mut tab2 = BrowserTab::new(800, 600);
    tab1.load_page("https://app.test/", "<body><div id='a'></div></body>", "", JsPolicy::browser_default())
        .expect("load tab1");
    tab2.load_page("https://app.test/", "<body><div id='a'></div></body>", "", JsPolicy::browser_default())
        .expect("load tab2");
    let t1 = tab1
        .eval_zerojs(&format!(
            "const a=document.getElementById('a'); a.innerHTML='<script>var v={s1};</script>'; a.firstChild.textContent"
        ))
        .expect("t1");
    let t2 = tab2
        .eval_zerojs(&format!(
            "const a=document.getElementById('a'); a.innerHTML='<script>var v={s2};</script>'; a.firstChild.textContent"
        ))
        .expect("t2");
    assert_ne!(t1, t2);
}

#[test]
fn scroll_restoration_and_html_fragment_sinks_preserve_inert_script() {
    let mut policy = JsPolicy::browser_default();
    policy.net = NetCapability {
        allowed_hosts: vec!["cdn.example.test".to_string()],
    };
    let mut tab = BrowserTab::new(800, 600);
    tab.load_page(
        "https://cdn.example.test/routes",
        "<!doctype html><html><body><div id=\"mount\"></div></body></html>",
        "",
        policy,
    )
    .expect("load routes");

    let out = tab
        .eval_zerojs(
            r##"
            (() => {
                // 1. React Router <ScrollRestoration> pattern
                const d = document.createElement("div");
                d.innerHTML = "<script></script>";
                const s = d.removeChild(d.firstChild);
                const srOk = Boolean(s && s.tagName === "SCRIPT" && d.childNodes.length === 0);

                // 2. insertAdjacentHTML + <template>.innerHTML + Range.createContextualFragment
                const box = document.getElementById("mount");
                box.insertAdjacentHTML("beforeend", "<script>window.__adjXss=1;</script><span id='r'>ok</span>");
                const adjScript = box.firstChild;
                const adjOk = Boolean(adjScript && adjScript.tagName === "SCRIPT" && box.lastChild.id === "r");

                const tpl = document.createElement("template");
                tpl.innerHTML = "<script>window.__tplXss=1;</script><em id='o'>em</em>";
                const tplOk = Boolean(
                    tpl.content
                    && tpl.content.firstChild
                    && tpl.content.firstChild.tagName === "SCRIPT"
                    && tpl.content.querySelector("#o")
                );

                const rng = document.createRange();
                const frag = rng.createContextualFragment("<script src='https://cdn.example.test/rng.js'>window.__rngXss=1;</script>");
                const fragTagOk = Boolean(frag.firstChild && frag.firstChild.tagName === "SCRIPT");
                document.body.appendChild(frag);

                // 3. Sanitizer still strips <iframe>, onclick, and javascript: href
                const mix = document.createElement("div");
                mix.innerHTML = '<iframe></iframe><script>window.__mixXss=1;</script><a id="lnk" href="javascript:alert(1)" onclick="bad()">x</a>';
                const mixSanOk = Boolean(
                    mix.querySelector("iframe") === null
                    && mix.querySelector("script") !== null
                    && !mix.querySelector("#lnk").hasAttribute("onclick")
                    && !mix.querySelector("#lnk").hasAttribute("href")
                );

                return [srOk, adjOk, tplOk, fragTagOk, mixSanOk].join("|");
            })()
            "##,
        )
        .expect("eval sinks");
    assert_eq!(out, JsVal::Str("true|true|true|true|true".to_string()));

    let _ = tab.tick_event_loop(20, 800.0, 600.0, 50_000);
    assert!(tab.take_pending_script_chunks().is_empty());
    let clean = tab
        .eval_zerojs(
            "typeof window.__adjXss === 'undefined' && typeof window.__tplXss === 'undefined' && typeof window.__rngXss === 'undefined' && typeof window.__mixXss === 'undefined'",
        )
        .expect("no xss");
    assert_eq!(clean, JsVal::Bool(true));
}
