use blindbrowser::{BrowserTab, FetchHook, JsPolicy, NetCapability};
use std::collections::HashMap;
use std::sync::Arc;

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = x;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn policy_for(host: &str) -> JsPolicy {
    let mut p = JsPolicy::browser_default();
    p.net = NetCapability {
        allowed_hosts: vec![host.to_string()],
        ..NetCapability::default()
    };
    p
}

#[test]
fn law1_canvas2d_lazy_cached_and_counterfactual_metrics() {
    let run_seed = |seed: u64| -> (String, String, f64, f64) {
        let r1 = splitmix64(seed);
        let r2 = splitmix64(r1);
        let short_len = ((r1 % 5) + 2) as usize;
        let long_len = short_len + ((r2 % 6) + 4) as usize;
        let px = 12 + ((r1 >> 16) % 16);
        let short_txt = "a".repeat(short_len);
        let long_txt = "b".repeat(long_len);
        let color = format!("#{:06x}", r2 & 0xFF_FFFF);
        let dx = ((r1 >> 24) % 40 + 5) as i32;
        let dy = ((r2 >> 24) % 40 + 5) as i32;
        let mut tab = BrowserTab::new(800, 600);
        let html = "<!doctype html><html><body><div id='d'></div><div id='out'></div>\
            <canvas id='c' width='120' height='80'></canvas></body></html>";
        tab.load_page("https://example.test/", html, "", JsPolicy::browser_default())
            .unwrap();
        let js = format!(
            "(() => {{\n\
               const d = document.getElementById('d');\n\
               const c = document.getElementById('c');\n\
               const badDiv = d.getContext('2d');\n\
               const badGl = c.getContext('webgl');\n\
               const c1 = c.getContext('2d');\n\
               const c2 = c.getContext('2d');\n\
               c1.fillStyle = '{color}';\n\
               c1.save();\n\
               c1.fillStyle = '#010203';\n\
               c1.translate({dx}, {dy});\n\
               const tx = c1.getTransform();\n\
               c1.restore();\n\
               c1.font = '{px}px sans-serif';\n\
               const wShort = c1.measureText('{short_txt}').width;\n\
               const wLong = c1.measureText('{long_txt}').width;\n\
               const g = c1.createLinearGradient(0, 0, 10, 10);\n\
               g.addColorStop(0.5, '{color}');\n\
               const img = c1.createImageData(4, 3);\n\
               document.getElementById('out').textContent = JSON.stringify({{\n\
                 ok: badDiv === null && badGl === null && c1 === c2 && c1.canvas === c,\n\
                 restoredFill: c1.fillStyle,\n\
                 e: tx.e, f: tx.f,\n\
                 wShort, wLong,\n\
                 imgOk: img.width === 4 && img.height === 3 && img.data.length === 48\n\
               }});\n\
            }})()"
        );
        let _ = tab.eval_zerojs(&js).unwrap();
        let out_id = tab.document().get_element_by_id("out").unwrap();
        let val = tab.document().text_content(out_id);
        assert!(val.contains("\"ok\":true"), "canvas checks failed: {val}");
        assert!(val.contains("\"imgOk\":true"), "ImageData checks failed: {val}");
        assert!(val.contains(&format!("\"restoredFill\":\"{color}\"")), "save/restore: {val}");
        assert!(val.contains(&format!("\"e\":{dx}")), "translate dx: {val}");
        let extract_num = |key: &str| -> f64 {
            let pat = format!("\"{key}\":");
            let rest = val.split(&pat).nth(1).unwrap();
            let end = rest.find([',', '}']).unwrap();
            rest[..end].parse::<f64>().unwrap()
        };
        (val.clone(), color, extract_num("wShort"), extract_num("wLong"))
    };

    let (v1, c1, s1, l1) = run_seed(0x1111_2222_3333_4444);
    let (v2, c2, s2, l2) = run_seed(0x9999_AAAA_BBBB_CCCC);
    assert_ne!(c1, c2);
    assert_ne!(v1, v2);
    assert!(l1 > s1, "longer text must measure wider: {s1} vs {l1}");
    assert!(l2 > s2, "longer text must measure wider: {s2} vs {l2}");
    assert!((s1 - s2).abs() > 1e-6 || (l1 - l2).abs() > 1e-6);
}

#[test]
fn law2_html5_classic_before_defer_and_dynamic_chunk_current_script() {
    let run_seed = |seed: u64| -> (String, String) {
        let tok = format!("tok_{:016x}", splitmix64(seed));
        let chunk_tok = format!("chunk_{:016x}", splitmix64(seed ^ 0x55AA));
        let mut ext = HashMap::new();
        ext.insert(
            "https://defer.test/defer.js".to_string(),
            "document.getElementById('out').textContent = window.__phaseA + '|' + \
             (window.__after || 'none');\n\
             const s = document.createElement('script');\n\
             s.src = 'https://defer.test/chunk.js';\n\
             document.head.appendChild(s);"
                .to_string(),
        );
        ext.insert(
            "https://defer.test/chunk.js".to_string(),
            format!(
                "window.__chunkSrc = document.currentScript ? document.currentScript.src : '';\n\
                 document.getElementById('chunk').textContent = '{chunk_tok}:' + window.__chunkSrc;"
            ),
        );
        let arc = Arc::new(ext);
        let mut tab = BrowserTab::new(1024, 768);
        tab.set_async_fetch_enabled(true);
        tab.set_script_loader(FetchHook::new(move |u| {
            arc.get(u).cloned().ok_or_else(|| format!("missing:{u}"))
        }));
        let html = format!(
            "<!doctype html><html><head>\
             <script defer src='https://defer.test/defer.js'></script>\
             </head><body><div id='out'></div><div id='chunk'></div>\
             <script>window.__phaseA = '{tok}';</script>\
             <script>window.__after = 'ok';</script>\
             </body></html>"
        );
        tab.load_page("https://defer.test/", &html, "", policy_for("defer.test"))
            .unwrap();
        for i in 0..4 {
            let t = tab.tick_event_loop((i + 1) * 25, 1024.0, 768.0, 200_000);
            if t.microtasks_run == 0 && t.tasks_ran == 0 {
                break;
            }
        }
        let out_id = tab.document().get_element_by_id("out").unwrap();
        let chunk_id = tab.document().get_element_by_id("chunk").unwrap();
        (
            tab.document().text_content(out_id),
            tab.document().text_content(chunk_id),
        )
    };

    let (o1, c1) = run_seed(101);
    let (o2, c2) = run_seed(202);
    assert_ne!(o1, o2);
    assert_ne!(c1, c2);
    assert!(o1.ends_with("|ok"), "classic scripts must run before defer: {o1}");
    assert!(
        c1.ends_with(":https://defer.test/chunk.js"),
        "dynamic chunk currentScript.src mismatch: {c1}"
    );
}

#[test]
fn law3_esm_referrer_dynamic_import_and_stylesheet_onload_settle() {
    let run_seed = |seed: u64| -> String {
        let val = format!("v_{:016x}", splitmix64(seed));
        let mut ext = HashMap::new();
        ext.insert(
            "https://esm.test/app/entry.js".to_string(),
            "const link = document.createElement('link');\n\
             link.rel = 'stylesheet';\n\
             link.href = '/assets/dyn.css';\n\
             const cssReady = new Promise((res) => { link.onload = () => res('css_ok'); });\n\
             document.head.appendChild(link);\n\
             import('../chunks/leaf.js').then(async (mod) => {\n\
               const cssStatus = await cssReady;\n\
               document.getElementById('res').textContent = mod.tag + ':' + cssStatus;\n\
             });"
                .to_string(),
        );
        ext.insert(
            "https://esm.test/chunks/leaf.js".to_string(),
            format!("export const tag = '{val}';"),
        );
        let arc = Arc::new(ext);
        let mut tab = BrowserTab::new(1024, 768);
        tab.set_async_fetch_enabled(true);
        tab.set_script_loader(FetchHook::new(move |u| {
            arc.get(u).cloned().ok_or_else(|| format!("missing:{u}"))
        }));
        let html = "<!doctype html><html><head></head><body><div id='res'></div>\
            <script type='module' src='/app/entry.js'></script></body></html>";
        tab.load_page("https://esm.test/index.html", html, "", policy_for("esm.test"))
            .unwrap();
        let res_id = tab.document().get_element_by_id("res").unwrap();
        tab.document().text_content(res_id)
    };

    let r1 = run_seed(0xABCD_1234);
    let r2 = run_seed(0xDEAD_BEEF);
    assert_ne!(r1, r2);
    assert!(r1.ends_with(":css_ok"), "expected settled dynamic import + css onload: {r1}");
    assert!(r2.ends_with(":css_ok"), "expected settled dynamic import + css onload: {r2}");
}

#[test]
fn law4_readable_stream_live_pipe_through_and_pending_read_queue() {
    let run_seed = |seed: u64| -> (String, String) {
        let msg = format!("payload_{:016x}", splitmix64(seed));
        let mut tab = BrowserTab::new(800, 600);
        let html = format!(
            "<!doctype html><html><body><div id='out'></div>\
             <script>\
               window.__rrc = {{}};\n\
               window.__rrc.stream = new ReadableStream({{\n\
                 start(c) {{ window.__rrc.ctrl = c; }}\n\
               }}).pipeThrough(new TextEncoderStream());\n\
               const reader = window.__rrc.stream.getReader();\n\
               window.__chunks = [];\n\
               (async () => {{\n\
                 for (;;) {{\n\
                   const {{ value, done }} = await reader.read();\n\
                   if (done) {{ window.__done = true; break; }}\n\
                   window.__chunks.push(new TextDecoder().decode(value));\n\
                 }}\n\
                 document.getElementById('out').textContent = \n\
                   window.__chunks.join('') + '|' + String(window.__done);\n\
               }})();\n\
             </script>\
             <script>window.__rrc.ctrl.enqueue('{msg}');</script>\
             <script>window.__rrc.ctrl.close();</script>\
             </body></html>"
        );
        tab.load_page("https://stream.test/", &html, "", policy_for("stream.test"))
            .unwrap();
        let out_id = tab.document().get_element_by_id("out").unwrap();
        let text = tab.document().text_content(out_id);
        let _ = tab
            .eval_zerojs(
                "(() => {\n\
                   let ctrl;\n\
                   const s = new ReadableStream({ start(c) { ctrl = c; } });\n\
                   const r = s.getReader();\n\
                   let errSeen = '';\n\
                   r.read().catch((e) => { errSeen = String(e); });\n\
                   ctrl.error('boom');\n\
                   Promise.resolve().then(() => {\n\
                     document.getElementById('out').textContent = errSeen;\n\
                   });\n\
                 })()",
            )
            .unwrap();
        let _ = tab.tick_event_loop(10, 800.0, 600.0, 100_000);
        let err_text = tab.document().text_content(out_id);
        (text, err_text)
    };

    let (t1, e1) = run_seed(777);
    let (t2, e2) = run_seed(888);
    assert_ne!(t1, t2);
    assert!(t1.ends_with("|true"), "stream must deliver chunk + close: {t1}");
    assert!(t2.ends_with("|true"), "stream must deliver chunk + close: {t2}");
    assert_eq!(e1, "boom");
    assert_eq!(e2, "boom");
}

#[test]
fn law5_document_node_children_and_comment_hydration() {
    let run_seed = |seed: u64| -> String {
        let r1 = splitmix64(seed);
        let r2 = splitmix64(r1);
        let c_tag = format!("c_{:08x}", r1 as u32);
        let div_id = format!("d_{:08x}", r2 as u32);
        let mut tab = BrowserTab::new(800, 600);
        let html = format!(
            "<!doctype html><html><head></head><body><!--{c_tag}--><div id='{div_id}'></div></body></html>"
        );
        tab.load_page("https://docroot.test/", &html, "", policy_for("docroot.test"))
            .unwrap();
        let js = format!(
            "(() => {{\n\
               const fc = document.firstChild;\n\
               const lc = document.lastChild;\n\
               const fec = document.firstElementChild;\n\
               const lec = document.lastElementChild;\n\
               let walk = fc;\n\
               while (walk && walk.nodeType !== 1) walk = walk.nextSibling;\n\
               const cn0 = document.childNodes.length;\n\
               const ch0 = document.children.length;\n\
               const cmt = document.createComment('{c_tag}');\n\
               document.appendChild(cmt);\n\
               const cn1 = document.childNodes.length;\n\
               const ch1 = document.children.length;\n\
               const div = document.getElementById('{div_id}');\n\
               const bodyCmt = document.body.firstChild;\n\
               const cmtOk = bodyCmt && bodyCmt.nodeType === 8 && bodyCmt.data === '{c_tag}';\n\
               document.body.removeChild(bodyCmt);\n\
               const rmErr = [null, 123, {{}}].map((bad) => {{\n\
                 try {{ div.removeChild(bad); return 'no_throw'; }}\n\
                 catch (e) {{ return e.name; }}\n\
               }});\n\
               return JSON.stringify({{\n\
                 fecEq: fec === document.documentElement,\n\
                 lecEq: lec === document.documentElement,\n\
                 walkEq: walk === document.documentElement,\n\
                 fcType: fc && fc.nodeType,\n\
                 lcType: lc && lc.nodeType,\n\
                 cn0, ch0, cn1, ch1,\n\
                 cmtOk,\n\
                 rmErr,\n\
                 tag: '{c_tag}_{div_id}'\n\
               }});\n\
             }})()"
        );
        format!("{:?}", tab.eval_zerojs(&js).unwrap())
    };

    let s1 = run_seed(0x1357_2468_AAAA_BBBB);
    let s2 = run_seed(0x9876_5432_CCCC_DDDD);
    assert_ne!(s1, s2);
    for s in [&s1, &s2] {
        assert!(s.contains("\\\"fecEq\\\":true"), "firstElementChild mismatch: {s}");
        assert!(s.contains("\\\"lecEq\\\":true"), "lastElementChild mismatch: {s}");
        assert!(s.contains("\\\"walkEq\\\":true"), "firstChild walk mismatch: {s}");
        assert!(s.contains("\\\"cn1\\\":2") || s.contains("\\\"cn1\\\":3"), "live childNodes append: {s}");
        assert!(s.contains("\\\"ch1\\\":1"), "children must stay element-only: {s}");
        assert!(s.contains("\\\"cmtOk\\\":true"), "comment node mismatch: {s}");
        assert!(
            s.contains("\\\"rmErr\\\":[\\\"TypeError\\\",\\\"TypeError\\\",\\\"TypeError\\\"]"),
            "removeChild invalid arg must throw TypeError: {s}"
        );
    }
}

#[test]
fn law6_esm_dynamic_import_waits_for_static_dep_graph() {
    use blindbrowser::FetchHook;
    use std::collections::HashMap;
    use std::sync::Arc;

    let run_seed = |seed: u64| -> String {
        let r1 = splitmix64(seed);
        let tag = format!("n2_{:08x}", r1 as u32);
        let mut map = HashMap::new();
        map.insert(
            "https://esm.test/chunks/entry.js".to_string(),
            "import { depVal } from './dep.js'; export const component = 'ok_' + depVal;"
                .to_string(),
        );
        map.insert(
            "https://esm.test/chunks/dep.js".to_string(),
            format!(
                "import * as selfEntry from './entry.js'; \
                 export const depVal = '{tag}_' + typeof selfEntry;"
            ),
        );
        map.insert(
            "https://esm.test/mod_cs.js".to_string(),
            "window.__modCsNull = (document.currentScript === null);".to_string(),
        );
        let arc = Arc::new(map);
        let mut tab = BrowserTab::new(800, 600);
        tab.set_async_fetch_enabled(true);
        tab.set_script_loader(FetchHook::new(move |u| {
            arc.get(u).cloned().ok_or_else(|| format!("missing:{u}"))
        }));
        let html = "<!doctype html><html><head>\
            <script type=\"module\" src=\"/mod_cs.js\"></script>\
            <script>\
              window.__dynOut = 'pending';\
              import('/chunks/entry.js').then(m => {\
                window.__dynOut = Object.keys(m).join(',') + ':' + m.component;\
              });\
            </script></head><body></body></html>";
        tab.load_page("https://esm.test/", html, "", policy_for("esm.test"))
            .unwrap();
        for i in 0..4 {
            let _ = tab.tick_event_loop((i + 1) * 16, 800.0, 600.0, 100_000);
        }
        format!("{:?}", tab.eval_zerojs("window.__dynOut + '|' + window.__modCsNull").unwrap())
    };

    let s1 = run_seed(0xCAFE_1234_5678_9ABC);
    let s2 = run_seed(0xDEAD_BEEF_0011_2233);
    assert_ne!(s1, s2);
    assert!(s1.contains("component:ok_n2_") && s1.contains("|true"), "s1={s1}");
    assert!(s2.contains("component:ok_n2_") && s2.contains("|true"), "s2={s2}");
}

#[test]
fn law7_async_script_and_inline_flight_chunks_drain_before_dcl() {
    let run_case = |seed: u64, with_inline_chunks: bool| -> (String, Vec<String>, String) {
        let r1 = splitmix64(seed);
        let r2 = splitmix64(r1);
        let c1 = format!("c1_{:08x}", r1 as u32);
        let c2 = format!("c2_{:08x}", r2 as u32);
        assert_ne!(c1, c2);

        let boot_js = r#"
            window.__bootReadyState = document.readyState;
            window.__seenChunksBeforeDcl = (self.__chunks || []).length;
            let ctrl = null;
            let closed = false;
            const buffered = [];
            function pushChunk(item) {
                if (ctrl) {
                    ctrl.enqueue(item);
                } else {
                    buffered.push(item);
                }
            }
            const q = self.__chunks = self.__chunks || [];
            q.forEach(pushChunk);
            q.push = pushChunk;
            const stream = new ReadableStream({
                start(c) {
                    for (const item of buffered) {
                        c.enqueue(item);
                    }
                    ctrl = c;
                }
            });
            const closeStream = () => {
                window.__dclReadyState = document.readyState;
                window.__dclChunksSeen = window.__readChunks.length;
                if (ctrl && !closed) {
                    closed = true;
                    ctrl.close();
                }
            };
            if (document.readyState === "loading") {
                document.addEventListener("DOMContentLoaded", closeStream, false);
            } else {
                setTimeout(closeStream, 0);
            }
            window.__readChunks = [];
            const reader = stream.getReader();
            (async () => {
                for (;;) {
                    const res = await reader.read();
                    if (res.done) {
                        window.__streamDone = true;
                        break;
                    }
                    window.__readChunks.push(res.value);
                }
                document.getElementById("out").textContent =
                    window.__readChunks.join(",") + "|" + String(window.__streamDone)
                    + "|" + window.__bootReadyState + "|" + window.__dclReadyState
                    + "|" + window.__seenChunksBeforeDcl + "|" + window.__dclChunksSeen;
            })();
        "#;

        let mut ext = HashMap::new();
        ext.insert("https://flight.test/boot.js".to_string(), boot_js.to_string());
        let arc = Arc::new(ext);
        let mut tab = BrowserTab::new(1024, 768);
        tab.set_cooperative_event_loop(true);
        tab.set_async_fetch_enabled(true);
        tab.set_script_loader(FetchHook::new(move |u| {
            arc.get(u).cloned().ok_or_else(|| format!("missing:{u}"))
        }));
        let body_scripts = if with_inline_chunks {
            format!(
                "<script>(self.__chunks=self.__chunks||[]).push('{c1}');</script>\
                 <script>(self.__chunks=self.__chunks||[]).push('{c2}');</script>"
            )
        } else {
            String::new()
        };
        let html = format!(
            "<!doctype html><html><head>\
             <script async src=\"https://flight.test/boot.js\"></script>\
             </head><body><div id=\"out\">empty</div>{body_scripts}</body></html>"
        );
        tab.load_page("https://flight.test/", &html, "", policy_for("flight.test"))
            .unwrap();
        assert!(tab.load_page_faults().is_empty(), "faults: {:?}", tab.load_page_faults());
        for i in 0..4 {
            let t = tab.tick_event_loop((i + 1) * 16, 1024.0, 768.0, 200_000);
            if t.microtasks_run == 0 && t.tasks_ran == 0 {
                break;
            }
        }
        assert!(tab.hydration_faults().is_empty(), "hyd: {:?}", tab.hydration_faults());
        let out_id = tab.document().get_element_by_id("out").unwrap();
        let out_text = tab.document().text_content(out_id);
        let expected = format!("{c1},{c2}");
        (out_text, vec![c1, c2], expected)
    };

    let (o1, chunks1, exp1) = run_case(0x4141_5151_6161_7171, true);
    let (o2, chunks2, exp2) = run_case(0x9292_A3A3_B4B4_C5C5, true);
    let (empty_out, _, _) = run_case(0x4141_5151_6161_7171, false);

    assert_ne!(chunks1, chunks2);
    assert_ne!(o1, o2);
    assert_ne!(o1, empty_out);
    assert_eq!(o1, format!("{exp1}|true|loading|interactive|2|2"));
    assert_eq!(o2, format!("{exp2}|true|loading|interactive|2|2"));
    assert_eq!(empty_out, "|true|loading|interactive|0|0");
}

#[test]
fn law8_async_module_and_classic_async_preserve_module_and_classic_order() {
    let run_seed = |seed: u64| -> (String, String) {
        let r1 = splitmix64(seed);
        let r2 = splitmix64(r1);
        let tok_a = format!("a_{:08x}", r1 as u32);
        let tok_m = format!("m_{:08x}", r2 as u32);

        let mut ext = HashMap::new();
        ext.insert(
            "https://modasync.test/classic_async.js".to_string(),
            "window.__trace.push('classic_async:' + window.__inlineSeen);".to_string(),
        );
        ext.insert(
            "https://modasync.test/dep.js".to_string(),
            format!("export const tag = '{tok_m}';"),
        );
        ext.insert(
            "https://modasync.test/entry.js".to_string(),
            "import { tag } from './dep.js'; export const finalTag = tag + '|' + window.__trace.join(',');"
                .to_string(),
        );
        let arc = Arc::new(ext);
        let mut tab = BrowserTab::new(1024, 768);
        tab.set_cooperative_event_loop(true);
        tab.set_async_fetch_enabled(true);
        tab.set_script_loader(FetchHook::new(move |u| {
            arc.get(u).cloned().ok_or_else(|| format!("missing:{u}"))
        }));
        let html = format!(
            "<!doctype html><html><head>\
             <script>window.__trace = [];</script>\
             <script async src='https://modasync.test/classic_async.js'></script>\
             <script type='module' async=\"\">import {{ tag }} from 'https://modasync.test/dep.js';\
             window.__modAsyncTag = tag + ':' + (document.currentScript === null);\
             import('https://modasync.test/entry.js').then(m => {{\
               document.getElementById('out').textContent = m.finalTag + '|' + window.__modAsyncTag;\
             }});</script>\
             </head><body><div id='out'>pending</div>\
             <script>window.__inlineSeen = '{tok_a}'; window.__trace.push('inline:{tok_a}');</script>\
             </body></html>"
        );
        tab.load_page("https://modasync.test/", &html, "", policy_for("modasync.test"))
            .unwrap();
        assert!(tab.load_page_faults().is_empty(), "faults: {:?}", tab.load_page_faults());
        for i in 0..4 {
            let t = tab.tick_event_loop((i + 1) * 16, 1024.0, 768.0, 200_000);
            if t.microtasks_run == 0 && t.tasks_ran == 0 {
                break;
            }
        }
        assert!(tab.hydration_faults().is_empty(), "hyd: {:?}", tab.hydration_faults());
        let out_id = tab.document().get_element_by_id("out").unwrap();
        (tab.document().text_content(out_id), format!("{tok_m}|inline:{tok_a},classic_async:{tok_a}|{tok_m}:true"))
    };

    let (got1, exp1) = run_seed(0x1234_5678_9ABC_DEF0);
    let (got2, exp2) = run_seed(0x0FED_CBA9_8765_4321);
    assert_ne!(got1, got2);
    assert_eq!(got1, exp1);
    assert_eq!(got2, exp2);
}
