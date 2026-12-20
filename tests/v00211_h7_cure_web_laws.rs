use blindbrowser::{BrowserTab, FetchHook, JsPolicy, JsVal};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn b64_encode(bytes: &[u8]) -> String {
    const ALPHA: &[u8; 64] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    let mut i = 0;
    while i < bytes.len() {
        let b0 = bytes[i];
        let b1 = if i + 1 < bytes.len() { bytes[i + 1] } else { 0 };
        let b2 = if i + 2 < bytes.len() { bytes[i + 2] } else { 0 };
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(ALPHA[((n >> 18) & 63) as usize] as char);
        out.push(ALPHA[((n >> 12) & 63) as usize] as char);
        out.push(if i + 1 < bytes.len() { ALPHA[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if i + 2 < bytes.len() { ALPHA[(n & 63) as usize] as char } else { '=' });
        i += 3;
    }
    out
}

#[test]
fn law1_rfc2397_data_js_percent_decoded_base64_and_fragment_counterfactual() {
    let mut rng = 0x2026_1203_0001_u64;
    for idx in 0..8 {
        let val = (splitmix64(&mut rng) % 9000) + 1000;
        let js = format!("window.__d = {val};");
        let b64 = b64_encode(js.as_bytes()).replace('=', "%3D").replace('+', "%2B");
        let html = format!(
            "<!doctype html><html><head><script src=\"data:text/javascript;base64,{b64}#frag_{idx}\"></script></head><body>ok</body></html>"
        );
        let mut tab = BrowserTab::new(800, 600);
        tab.load_page("https://mock.test/", &html, "", JsPolicy::browser_default())
            .unwrap();
        assert!(tab.load_page_faults().is_empty(), "faults={:?}", tab.load_page_faults());
        assert_eq!(tab.eval_zerojs("window.__d").unwrap(), JsVal::Num(val as f64));
    }
    let bad_html = "<!doctype html><html><head><script src=\"data:text/javascript;base64,%%%\"></script></head><body>bad</body></html>";
    let mut bad_tab = BrowserTab::new(800, 600);
    bad_tab
        .load_page("https://mock.test/", bad_html, "", JsPolicy::browser_default())
        .unwrap();
    assert!(!bad_tab.load_page_faults().is_empty(), "malformed base64 must trap");
}

#[test]
fn law2_document_current_script_tracks_executing_element_counterfactual() {
    let mut rng = 0x2026_1203_0002_u64;
    let id1 = format!("proj_{}", splitmix64(&mut rng) & 0xffff_ffff);
    let id2 = format!("proj_{}", splitmix64(&mut rng) & 0xffff_ffff);
    assert_ne!(id1, id2);
    let html = format!(
        r#"<!doctype html><html><head>
        <script src="https://mock.test/first.js" data-project-id="{id1}"></script>
        <script src="https://mock.test/analytics.js" data-project-id="{id2}"></script>
        </head><body>ok</body></html>"#
    );
    let mut tab = BrowserTab::new(800, 600);
    tab.set_script_loader(FetchHook::new(|u| {
        if u.ends_with("first.js") {
            Ok("window.__cs1 = document.currentScript.getAttribute('data-project-id');".into())
        } else if u.ends_with("analytics.js") {
            Ok(concat!(
                "const cs = document.currentScript;",
                "const id = cs && cs.getAttribute('data-project-id');",
                "if (!id) throw new Error('Analytics: data-project-id is required');",
                "window.__cs2 = id; window.__ds2 = cs.dataset.projectId;"
            ).into())
        } else {
            Err("unexpected".into())
        }
    }));
    tab.load_page("https://mock.test/", &html, "", JsPolicy::browser_default())
        .unwrap();
    assert!(tab.load_page_faults().is_empty(), "faults={:?}", tab.load_page_faults());
    let out = tab
        .eval_zerojs("[window.__cs1, window.__cs2, window.__ds2].join('|')")
        .unwrap();
    assert_eq!(out, JsVal::Str(format!("{id1}|{id2}|{id2}")));
}

#[test]
fn law3_importmap_bare_alias_preserves_canonical_import_meta_url_counterfactual() {
    let mut rng = 0x2026_1203_0003_u64;
    let tok_a = splitmix64(&mut rng) & 0xffff_ffff;
    let tok_b = splitmix64(&mut rng) & 0xffff_ffff;
    assert_ne!(tok_a, tok_b);
    let mut outs = Vec::new();
    for tok in [tok_a, tok_b] {
        let html = r##"<!doctype html><html><head>
            <script type="importmap">
            {"imports":{"#entry":"https://mock.test/assets/entry.js"}}
            </script>
            <link rel="modulepreload" href="https://mock.test/assets/preloaded.js" />
            <script type="module" src="https://mock.test/assets/entry.js"></script>
            </head><body><div id="app">ssr</div></body></html>"##;
        let entry_js = format!(
            r##"
            export const token = {tok};
            export function makeRelUrl(p) {{ return new URL(p, import.meta.url).href; }}
            import('./layout.js').then(m => {{
                window.__layout_url = m.resolved;
                return import('./preloaded.js').then(p => {{
                    return import('#entry').then(e2 => {{
                        window.__pre_url = p.preUrl;
                        window.__dyn_tok = e2.token;
                        document.getElementById('app').textContent = 'hydrated:' + m.val;
                    }});
                }});
            }});
            "##
        );
        let layout_js = r##"
            import { token, makeRelUrl } from '#entry';
            export const val = token;
            export const resolved = makeRelUrl('./chunk.js');
        "##;
        let preloaded_js = r##"
            import { makeRelUrl } from '#entry';
            export const preUrl = makeRelUrl('./from_preload.js');
        "##;
        let mut tab = BrowserTab::new(800, 600);
        let hook = FetchHook::new(move |u| match u {
            "https://mock.test/assets/entry.js" => Ok(entry_js.clone()),
            "https://mock.test/assets/layout.js" => Ok(layout_js.to_string()),
            "https://mock.test/assets/preloaded.js" => Ok(preloaded_js.to_string()),
            _ => Err(format!("miss:{u}")),
        });
        tab.set_fetch_hook(hook.clone());
        tab.set_script_loader(hook);
        tab.set_async_fetch_enabled(true);
        tab.load_page("https://mock.test/docs", html, "", JsPolicy::browser_default())
            .unwrap();
        tab.tick_event_loop(16, 800.0, 600.0, 500_000);
        tab.tick_event_loop(32, 800.0, 600.0, 500_000);
        assert!(tab.load_page_faults().is_empty(), "faults={:?}", tab.load_page_faults());
        assert!(tab.hydration_faults().is_empty(), "hyd={:?}", tab.hydration_faults());
        let out = tab
            .eval_zerojs(
                "window.__layout_url + '|' + window.__pre_url + '|' \
                 + window.__dyn_tok + '|' + document.getElementById('app').textContent",
            )
            .unwrap();
        assert_eq!(
            out,
            JsVal::Str(format!(
                "https://mock.test/assets/chunk.js|\
                 https://mock.test/assets/from_preload.js|{tok}|hydrated:{tok}"
            ))
        );
        outs.push(out);
    }
    assert_ne!(outs[0], outs[1]);
}

#[test]
fn law4_two_phase_click_activation_monad_and_prevent_default_counterfactual() {
    let mut rng = 0x2026_1207_0004_u64;
    let tok_a = (splitmix64(&mut rng) % 9000) + 1000;
    let tok_b = (splitmix64(&mut rng) % 9000) + 1000;
    assert_ne!(tok_a, tok_b);
    let mut active_outs = Vec::new();
    let mut prevented_outs = Vec::new();

    for (tok, prevent) in [(tok_a, false), (tok_a, true), (tok_b, false), (tok_b, true)] {
        let html = format!(
            r#"<!doctype html><html><body>
            <form id="f1">
              <input id="txt" type="text" value="v{tok}" />
              <input id="cb" type="checkbox" />
              <button id="sub1" type="submit">Send</button>
              <button id="sub_def">DefaultSubmit</button>
              <input id="sub_inp" type="submit" value="Go" />
            </form>
            <script>
              window.__log = [];
              window.__prevent = {prevent};
              const f1 = document.getElementById("f1");
              f1.addEventListener("submit", (e) => {{
                e.preventDefault();
                window.__log.push("sub:" + (e.submitter ? e.submitter.id : "none"));
              }});
              for (const id of ["sub1", "sub_def", "sub_inp", "cb"]) {{
                document.getElementById(id).addEventListener("click", (e) => {{
                  window.__log.push("clk:" + id);
                  if (window.__prevent) e.preventDefault();
                }});
              }}
            </script></body></html>"#
        );
        let mut tab = BrowserTab::new(800, 600);
        tab.load_page("https://mock.test/form", &html, "", JsPolicy::browser_default())
            .unwrap();
        assert!(tab.load_page_faults().is_empty(), "faults={:?}", tab.load_page_faults());
        let sub1 = tab.document().get_element_by_id("sub1").unwrap();
        let cb = tab.document().get_element_by_id("cb").unwrap();
        let _ = tab.click_node(sub1).unwrap();
        let _ = tab.click_node(cb).unwrap();
        tab.eval_zerojs(
            "document.getElementById('sub_def').click(); document.getElementById('sub_inp').click();",
        )
        .unwrap();
        let out = tab
            .eval_zerojs(
                "window.__log.join('|') + '::cb=' + document.getElementById('cb').checked",
            )
            .unwrap();
        if prevent {
            assert_eq!(
                out,
                JsVal::Str("clk:sub1|clk:cb|clk:sub_def|clk:sub_inp::cb=false".to_string())
            );
            prevented_outs.push(out);
        } else {
            assert_eq!(
                out,
                JsVal::Str(
                    "clk:sub1|sub:sub1|clk:cb|clk:sub_def|\
                     sub:sub_def|clk:sub_inp|sub:sub_inp::cb=true"
                        .to_string()
                )
            );
            active_outs.push(out);
        }
    }
    assert_ne!(active_outs[0], prevented_outs[0]);
    assert_ne!(active_outs[1], prevented_outs[1]);
}

#[test]
fn law5_element_namespace_uri_html_svg_mathml_counterfactual() {
    let mut rng = 0x2026_1207_0005_u64;
    let t1 = format!("x{}", splitmix64(&mut rng) & 0xffff);
    let t2 = format!("y{}", splitmix64(&mut rng) & 0xffff);
    assert_ne!(t1, t2);
    let html = format!(
        "<!doctype html><html><body><{t1}></{t1}><svg><path/></svg>\
         <math><mrow></mrow></math></body></html>"
    );
    let mut tab = BrowserTab::new(800, 600);
    tab.load_page("https://mock.test/ns", &html, "", JsPolicy::browser_default())
        .unwrap();
    let res = tab
        .eval_zerojs(&format!(
            r#"(() => {{
                const h = document.createElement("{t1}");
                const s = document.querySelector("svg");
                const m = document.querySelector("math");
                const xd = document.implementation.createDocument(
                    "http://www.w3.org/2000/svg", "svg", null
                );
                const hOwn = Object.hasOwn(h, "namespaceURI");
                const sOwn = Object.hasOwn(s, "namespaceURI");
                const mOwn = Object.hasOwn(m, "namespaceURI");
                return JSON.stringify({{
                    hNs: h.namespaceURI,
                    sNs: s.namespaceURI,
                    mNs: m.namespaceURI,
                    xdNs: xd.documentElement.namespaceURI,
                    ownAny: hOwn || sOwn || mOwn
                }});
            }})()"#
        ))
        .unwrap();
    let JsVal::Str(s) = res else {
        panic!("expected string, got {res:?}");
    };
    assert!(s.contains("\"ownAny\":false"), "unexpected own property: {s}");
    assert!(s.contains("\"hNs\":\"http://www.w3.org/1999/xhtml\""), "missing HTML ns: {s}");
    assert!(s.contains("\"sNs\":\"http://www.w3.org/2000/svg\""), "missing SVG ns: {s}");
    assert!(s.contains("\"mNs\":\"http://www.w3.org/1998/Math/MathML\""), "missing MathML ns: {s}");
    assert!(s.contains("\"xdNs\":\"http://www.w3.org/2000/svg\""), "missing createDoc SVG ns: {s}");
}

#[test]
fn law6_event_internal_slots_and_is_trusted_unforgeable_counterfactual() {
    let mut rng = 0x2026_1207_0006_u64;
    let ev_a = format!("ev_{}", splitmix64(&mut rng) & 0xffff_ffff);
    let ev_b = format!("ev_{}", splitmix64(&mut rng) & 0xffff_ffff);
    let det_a = (splitmix64(&mut rng) % 9000) + 100;
    let det_b = (splitmix64(&mut rng) % 9000) + 100;
    assert_ne!(ev_a, ev_b);
    assert_ne!(det_a, det_b);
    let mut tab = BrowserTab::new(800, 600);
    tab.load_page(
        "https://mock.test/ev",
        "<!doctype html><html><body><div id='d'>x</div></body></html>",
        "",
        JsPolicy::browser_default(),
    )
    .unwrap();
    let out = tab
        .eval_zerojs(&format!(
            r#"(() => {{
                const e1 = new Event("{ev_a}", {{ bubbles: true, cancelable: true }});
                const e2 = new Event("{ev_b}");
                const c1 = new CustomEvent("{ev_a}", {{ detail: {det_a} }});
                const c2 = new CustomEvent("{ev_b}", {{ detail: {det_b} }});
                const d = Object.getOwnPropertyDescriptor(e1, "isTrusted");
                let popSeen = "miss";
                let evSeen = "miss";
                window.addEventListener("popstate", (pe) => {{
                    popSeen = pe.type + ":" + (pe.state ? pe.state.tag : "none");
                }});
                window.addEventListener("ping", (ev) => {{ evSeen = ev.type; }});
                const peObj = new PopStateEvent("popstate", {{ state: {{ tag: "{ev_a}" }} }});
                const dispPop = window.dispatchEvent(peObj);
                const dispPing = window.dispatchEvent(new Event("ping"));
                return JSON.stringify({{
                    hasType: Object.hasOwn(e1, "type"),
                    hasTarget: Object.hasOwn(e1, "target"),
                    hasDetail: Object.hasOwn(c1, "detail"),
                    t1: e1.type,
                    t2: e2.type,
                    d1: c1.detail,
                    d2: c2.detail,
                    descHasGet: typeof (d && d.get) === "function",
                    descHasVal: Object.hasOwn(d || {{}}, "value"),
                    descCfg: d && d.configurable,
                    descEnum: d && d.enumerable,
                    trusted: e1.isTrusted,
                    peType: peObj.type,
                    peState: peObj.state && peObj.state.tag,
                    dispPop,
                    dispPing,
                    popSeen,
                    evSeen
                }});
            }})()"#
        ))
        .unwrap();
    let JsVal::Str(json) = out else {
        panic!("expected string, got {out:?}");
    };
    assert!(json.contains("\"hasType\":false"), "{json}");
    assert!(json.contains("\"hasTarget\":false"), "{json}");
    assert!(json.contains("\"hasDetail\":false"), "{json}");
    assert!(json.contains(&format!("\"t1\":\"{ev_a}\"")), "{json}");
    assert!(json.contains(&format!("\"t2\":\"{ev_b}\"")), "{json}");
    assert!(json.contains(&format!("\"d1\":{det_a}")), "{json}");
    assert!(json.contains(&format!("\"d2\":{det_b}")), "{json}");
    assert!(json.contains("\"descHasGet\":true"), "{json}");
    assert!(json.contains("\"descHasVal\":false"), "{json}");
    assert!(json.contains("\"descCfg\":false"), "{json}");
    assert!(json.contains("\"descEnum\":true"), "{json}");
    assert!(json.contains("\"trusted\":false"), "{json}");
    assert!(json.contains(&format!("\"popSeen\":\"popstate:{ev_a}\"")), "{json}");
}

#[test]
fn law7_tree_walker_range_domtokenlist_proto_getters_counterfactual() {
    let mut rng = 0x2026_1207_0007_u64;
    let c_a = format!("ca_{}", splitmix64(&mut rng) & 0xffff);
    let c_b = format!("cb_{}", splitmix64(&mut rng) & 0xffff);
    assert_ne!(c_a, c_b);
    let mut tab = BrowserTab::new(800, 600);
    tab.load_page(
        "https://mock.test/slots",
        &format!(
            "<!doctype html><html><body><div id='a' class='{c_a}'>one</div>\
             <div id='b' class='{c_b}'>two three</div></body></html>"
        ),
        "",
        JsPolicy::browser_default(),
    )
    .unwrap();
    let out = tab
        .eval_zerojs(
            r#"(() => {
                const a = document.getElementById("a");
                const b = document.getElementById("b");
                const tw1 = document.createTreeWalker(a, 1, null);
                const tw2 = document.createTreeWalker(b, 4, null);
                const r1 = document.createRange();
                r1.setStart(a.firstChild, 0);
                r1.setEnd(a.firstChild, 1);
                const r2 = document.createRange();
                r2.setStart(b.firstChild, 0);
                r2.setEnd(b.firstChild, 3);
                const cl1 = a.classList;
                const cl2 = b.classList;
                cl2.add("extra");
                return JSON.stringify({
                    twOwn: Object.hasOwn(tw1, "root") || Object.hasOwn(tw1, "whatToShow"),
                    twDiff: tw1.root !== tw2.root && tw1.whatToShow !== tw2.whatToShow,
                    twShow: [tw1.whatToShow, tw2.whatToShow],
                    rOwn: Object.hasOwn(r1, "endOffset") || Object.hasOwn(r1, "collapsed"),
                    rDiff: r1.endOffset !== r2.endOffset && !r1.collapsed,
                    rEnds: [r1.endOffset, r2.endOffset],
                    clOwn: Object.hasOwn(cl1, "length") || Object.hasOwn(cl1, "value"),
                    clDiff: cl1.length !== cl2.length && cl1.value !== cl2.value,
                    clVals: [cl1.value, cl2.value]
                });
            })()"#,
        )
        .unwrap();
    let JsVal::Str(json) = out else {
        panic!("expected string, got {out:?}");
    };
    assert!(json.contains("\"twOwn\":false"), "{json}");
    assert!(json.contains("\"twDiff\":true"), "{json}");
    assert!(json.contains("\"twShow\":[1,4]"), "{json}");
    assert!(json.contains("\"rOwn\":false"), "{json}");
    assert!(json.contains("\"rDiff\":true"), "{json}");
    assert!(json.contains("\"rEnds\":[1,3]"), "{json}");
    assert!(json.contains("\"clOwn\":false"), "{json}");
    assert!(json.contains("\"clDiff\":true"), "{json}");
    assert!(json.contains(&format!("\"{c_a}\",\"{c_b} extra\"")), "{json}");
}

#[test]
fn law8_dom_implementation_doctype_document_and_split_text_unscopables_counterfactual() {
    let mut rng = 0x2026_1207_0008_u64;
    let dt_a = format!("q_{}", splitmix64(&mut rng) & 0xffff);
    let dt_b = format!("q_{}", splitmix64(&mut rng) & 0xffff);
    let pub_a = format!("-//A//{}//EN", splitmix64(&mut rng) & 0xffff);
    let sys_b = format!("https://ex.test/{}.dtd", splitmix64(&mut rng) & 0xffff);
    assert_ne!(dt_a, dt_b);
    let mut tab = BrowserTab::new(800, 600);
    tab.load_page(
        "https://mock.test/impl",
        "<!doctype html><html><body><p id='p'>abcdef</p></body></html>",
        "",
        JsPolicy::browser_default(),
    )
    .unwrap();
    let out = tab
        .eval_zerojs(&format!(
            r#"(() => {{
                const dt1 = document.implementation.createDocumentType("{dt_a}", "{pub_a}", "");
                const dt2 = document.implementation.createDocumentType("{dt_b}", "", "{sys_b}");
                const xd1 = document.implementation.createDocument(
                    "http://www.w3.org/2000/svg", "svg", dt1
                );
                const xd2 = document.implementation.createDocument(
                    "http://www.w3.org/1998/Math/MathML", "math", dt2
                );
                const p = document.getElementById("p");
                const tailLive = p.firstChild.splitText(2);
                const det = document.createTextNode("helloxyz");
                const tailDet = det.splitText(5);
                return JSON.stringify({{
                    dtOwn: Object.hasOwn(dt1, "name") || Object.hasOwn(dt1, "publicId"),
                    dtDiff: dt1.name !== dt2.name
                        && dt1.publicId !== dt2.publicId
                        && dt1.systemId !== dt2.systemId,
                    xdDiff: xd1.documentElement.namespaceURI !== xd2.documentElement.namespaceURI
                        && xd1.doctype === dt1
                        && xd2.doctype === dt2,
                    unscopEl: Element.prototype[Symbol.unscopables].remove === true,
                    unscopDoc: Document.prototype[Symbol.unscopables].append === true,
                    liveSplit: p.firstChild.data + "|" + tailLive.data + "|" + p.childNodes.length,
                    detSplit: det.data + "|" + tailDet.data
                }});
            }})()"#
        ))
        .unwrap();
    let JsVal::Str(json) = out else {
        panic!("expected string, got {out:?}");
    };
    assert!(json.contains("\"dtOwn\":false"), "{json}");
    assert!(json.contains("\"dtDiff\":true"), "{json}");
    assert!(json.contains("\"xdDiff\":true"), "{json}");
    assert!(json.contains("\"unscopEl\":true"), "{json}");
    assert!(json.contains("\"unscopDoc\":true"), "{json}");
    assert!(json.contains("\"liveSplit\":\"ab|cdef|2\""), "{json}");
    assert!(json.contains("\"detSplit\":\"hello|xyz\""), "{json}");
}

#[test]
fn law9_signed_get_bounding_client_rect_negative_margin_counterfactual() {
    let mut rng = 0x2026_1207_0009_u64;
    let dx_a = -((splitmix64(&mut rng) % 17 + 6) as i32);
    let dy_a = -((splitmix64(&mut rng) % 19 + 7) as i32);
    let mut dx_b = -((splitmix64(&mut rng) % 17 + 6) as i32);
    if dx_b == dx_a {
        dx_b -= 3;
    }
    let mut dy_b = -((splitmix64(&mut rng) % 19 + 7) as i32);
    if dy_b == dy_a {
        dy_b -= 5;
    }
    let measure = |mt: i32, ml: i32| -> (f64, f64, f64, f64) {
        let html = format!(
            "<!doctype html><html><body style=\"margin:0;padding:0\">\
             <div id=\"b\" style=\"margin:{mt}px 0 0 {ml}px;width:120px;height:40px\">x</div>\
             </body></html>"
        );
        let mut tab = BrowserTab::new(800, 600);
        tab.load_page("https://mock.test/rect", &html, "", JsPolicy::browser_default())
            .unwrap();
        let _ = tab.tick_event_loop(16, 800.0, 600.0, 500_000);
        let out = tab
            .eval_zerojs(
                "(() => { const r = document.getElementById('b').getBoundingClientRect(); \
                 return [r.left, r.top, r.right - r.left, r.bottom - r.top].join('|'); })()",
            )
            .unwrap();
        let JsVal::Str(s) = out else {
            panic!("expected string, got {out:?}");
        };
        let p: Vec<f64> = s.split('|').map(|v| v.parse::<f64>().unwrap()).collect();
        (p[0], p[1], p[2], p[3])
    };
    let (l0, t0, w0, h0) = measure(-13, -6);
    assert!(l0 < 0.0 && t0 < 0.0, "expected negative signed rect, got ({l0}, {t0})");
    assert!((w0 - 120.0).abs() < 0.01 && (h0 - 40.0).abs() < 0.01, "({w0}, {h0})");
    let (la, ta, _, _) = measure(dy_a, dx_a);
    let (lb, tb, _, _) = measure(dy_b, dx_b);
    assert!(la < 0.0 && ta < 0.0 && lb < 0.0 && tb < 0.0);
    assert_ne!(la, lb);
    assert_ne!(ta, tb);
}

#[test]
fn law10_request_signal_abort_signal_event_target_counterfactual() {
    let mut rng = 0x2026_1208_0010_u64;
    let reason1 = format!("cancel_{}", splitmix64(&mut rng) & 0xffff_ffff);
    let mut reason2 = format!("cancel_{}", splitmix64(&mut rng) & 0xffff_ffff);
    if reason2 == reason1 {
        reason2.push_str("_alt");
    }
    assert_ne!(reason1, reason2);

    let run_probe = |reason: &str| -> String {
        let mut tab = BrowserTab::new(800, 600);
        tab.load_page(
            "https://mock.test/req-signal",
            "<!doctype html><html><body>ok</body></html>",
            "",
            JsPolicy::browser_default(),
        )
        .unwrap();
        let js = format!(
            r#"(() => {{
                const url = "https://mock.test/api/{reason}";
                const r = new Request(url);
                let dispCount = 0;
                const onDisp = (e) => {{
                    if (e && e.type === "abort") dispCount += 1;
                }};
                r.signal.addEventListener("abort", onDisp);
                const disp1 = r.signal.dispatchEvent(new Event("abort"));
                r.signal.removeEventListener("abort", onDisp);
                const disp2 = r.signal.dispatchEvent(new Event("abort"));

                const rc = r.clone();
                const ac = new AbortController();
                const r2 = new Request(url, {{ signal: ac.signal }});
                const r2c = r2.clone();
                const rNull = new Request(r2, {{ signal: null }});

                let r2Fired = 0;
                let r2cFired = 0;
                let r2EventType = "";
                r2.signal.addEventListener("abort", (e) => {{
                    r2Fired += 1;
                    r2EventType = e && e.type ? e.type : "";
                }});
                r2c.signal.addEventListener("abort", () => {{ r2cFired += 1; }});

                const beforeAborted = r2.signal.aborted;
                ac.abort({reason:?});
                return JSON.stringify({{
                    hasSignal: r.signal !== undefined && r.signal !== null,
                    isAbortSignal: r.signal instanceof AbortSignal,
                    isEventTarget: r.signal instanceof EventTarget,
                    freshAborted: r.signal.aborted,
                    freshReasonUndef: r.signal.reason === undefined,
                    disp1,
                    disp2,
                    dispCount,
                    cloneOk: rc.signal instanceof AbortSignal && rc.signal.aborted === false,
                    beforeAborted,
                    afterAborted: r2.signal.aborted,
                    afterReason: r2.signal.reason,
                    r2Fired,
                    r2EventType,
                    r2cAborted: r2c.signal.aborted,
                    r2cReason: r2c.signal.reason,
                    r2cFired,
                    nullUnlinked: rNull.signal instanceof AbortSignal && rNull.signal.aborted === false
                }});
            }})()"#
        );
        let out = tab.eval_zerojs(&js).unwrap();
        let JsVal::Str(json) = out else {
            panic!("expected string, got {out:?}");
        };
        json
    };

    let j1 = run_probe(&reason1);
    let j2 = run_probe(&reason2);
    for (j, r) in [(&j1, &reason1), (&j2, &reason2)] {
        assert!(j.contains("\"hasSignal\":true"), "{j}");
        assert!(j.contains("\"isAbortSignal\":true"), "{j}");
        assert!(j.contains("\"isEventTarget\":true"), "{j}");
        assert!(j.contains("\"freshAborted\":false"), "{j}");
        assert!(j.contains("\"freshReasonUndef\":true"), "{j}");
        assert!(j.contains("\"disp1\":true"), "{j}");
        assert!(j.contains("\"disp2\":true"), "{j}");
        assert!(j.contains("\"dispCount\":1"), "{j}");
        assert!(j.contains("\"cloneOk\":true"), "{j}");
        assert!(j.contains("\"beforeAborted\":false"), "{j}");
        assert!(j.contains("\"afterAborted\":true"), "{j}");
        assert!(j.contains(&format!("\"afterReason\":\"{r}\"")), "{j}");
        assert!(j.contains("\"r2Fired\":1"), "{j}");
        assert!(j.contains("\"r2EventType\":\"abort\""), "{j}");
        assert!(j.contains("\"r2cAborted\":true"), "{j}");
        assert!(j.contains(&format!("\"r2cReason\":\"{r}\"")), "{j}");
        assert!(j.contains("\"r2cFired\":1"), "{j}");
        assert!(j.contains("\"nullUnlinked\":true"), "{j}");
    }
    assert_ne!(j1, j2);
}
