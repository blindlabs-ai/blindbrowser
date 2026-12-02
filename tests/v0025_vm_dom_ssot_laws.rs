//! v0.0.2.5 Lane 2 SSOT + Counterfactual Convergence Laws:
//! HostEnv, DecoderCaps, live DOM collections & click(), data: fetch(),
//! Polymer Resin Node.*_NODE / localName fidelity, live GC pre-alloc relief,
//! and zero hardcoded search domains.

use blindbrowser::browser_storage::normalize_omnibox_url;
use blindbrowser::host_env::{DecoderCaps, HostEnv};
use blindbrowser::{BrowserTab, JsPolicy, JsVal, RegVm};

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn pick<'a>(&mut self, items: &'a [&'a str]) -> &'a str {
        let idx = (self.next_u64() as usize) % items.len();
        items[idx]
    }

    fn gen_host_env(&mut self) -> HostEnv {
        let versions = ["0.2.5", "0.3.1", "0.4.9", "1.0.2"];
        let arches = ["x86_64", "aarch64", "riscv64"];
        let langs = ["en-US", "fr-FR", "ja-JP", "de-DE", "es-ES"];
        let dpr = 1.0 + ((self.next_u64() % 3) as f64) * 0.5;
        let sx = ((self.next_u64() % 400) + 1) as f64;
        let sy = ((self.next_u64() % 900) + 1) as f64;
        let hw = ((self.next_u64() % 16) + 2) as u32;
        HostEnv {
            version: self.pick(&versions).to_string(),
            arch: self.pick(&arches).to_string(),
            hardware_concurrency: hw,
            language: self.pick(&langs).to_string(),
            device_pixel_ratio: dpr,
            scroll_x: sx,
            scroll_y: sy,
            decoder_caps: DecoderCaps::default(),
        }
    }
}

fn eval_str(vm: &mut RegVm, src: &str) -> String {
    let w = vm.eval_ts(src).unwrap_or_else(|e| panic!("eval failed: {e:?}\nsrc={src}"));
    vm.format_word(w)
}

fn encode_base64(bytes: &[u8]) -> String {
    const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied().unwrap_or(0);
        let b2 = chunk.get(2).copied().unwrap_or(0);
        out.push(char::from(B64[usize::from(b0 >> 2)]));
        out.push(char::from(B64[usize::from(((b0 & 0x03) << 4) | (b1 >> 4))]));
        out.push(if chunk.len() > 1 {
            char::from(B64[usize::from(((b1 & 0x0f) << 2) | (b2 >> 6))])
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            char::from(B64[usize::from(b2 & 0x3f)])
        } else {
            '='
        });
    }
    out
}

#[test]
fn host_env_ssot_counterfactual_law() {
    let mut rng = SplitMix64(0x5525_CAFE_0001);
    let e1 = rng.gen_host_env();
    let mut e2 = rng.gen_host_env();
    if e1.arch == e2.arch && e1.version == e2.version {
        e2.arch = if e1.arch == "x86_64" { "aarch64".to_string() } else { "x86_64".to_string() };
        e2.version = if e1.version == "0.2.5" { "0.3.1".to_string() } else { "0.2.5".to_string() };
    }
    if e1 == e2 {
        e2.hardware_concurrency = e1.hardware_concurrency.saturating_add(1);
        e2.device_pixel_ratio = e1.device_pixel_ratio + 0.5;
        e2.scroll_x = e1.scroll_x + 37.0;
        e2.scroll_y = e1.scroll_y + 91.0;
        e2.language = if e1.language == "en-US" {
            "fr-FR".to_string()
        } else {
            "en-US".to_string()
        };
    }

    let ua1 = e1.user_agent();
    let ua2 = e2.user_agent();
    assert_ne!(ua1, ua2, "distinct arch/version must yield distinct User-Agent");
    assert!(ua1.starts_with("Mozilla/5.0 (X11; Linux "));
    assert!(ua1.contains(&e1.arch));
    assert!(ua1.contains("Firefox/134.0 BlindBrowser/"));
    assert!(ua1.contains(&e1.version));

    let probe_js = r#"
        [
            navigator.userAgent,
            navigator.platform,
            String(navigator.hardwareConcurrency),
            navigator.language,
            navigator.languages.join(","),
            String(navigator.vendor.length),
            String(window.devicePixelRatio),
            String(window.scrollX),
            String(window.scrollY),
            String(window.pageXOffset),
            String(window.pageYOffset)
        ].join("|")
    "#;

    let mut vm1 = RegVm::new(JsPolicy::default());
    vm1.set_host_env(e1.clone());
    let out1 = eval_str(&mut vm1, probe_js);

    let mut vm2 = RegVm::new(JsPolicy::default());
    vm2.set_host_env(e2.clone());
    let out2 = eval_str(&mut vm2, probe_js);

    assert_ne!(out1, out2, "distinct HostEnv must produce distinct JS projections");

    let expected1 = format!(
        "{}|{}|{}|{}|{}|0|{}|{}|{}|{}|{}",
        ua1,
        e1.platform(),
        e1.hardware_concurrency,
        e1.language,
        e1.languages().join(","),
        e1.device_pixel_ratio,
        e1.scroll_x,
        e1.scroll_y,
        e1.scroll_x,
        e1.scroll_y,
    );
    assert_eq!(out1, expected1);
    assert!(out2.starts_with(&format!("{ua2}|")));

    let mut tab = BrowserTab::new(1280, 720);
    tab.set_host_env(e1);
    tab.set_viewport_metrics(2.5, 111.0, 222.0);
    let tab_res = tab.eval_zerojs(
        "window.scrollBy(9, 18); \
         [window.devicePixelRatio, window.scrollX, window.scrollY].join(',')",
    );
    assert_eq!(tab_res, Ok(JsVal::Str("2.5,120,240".to_string())));

    let scroll_obj = tab.eval_zerojs(
        "window.scrollTo({ left: 15, top: 45 }); [window.scrollX, window.scrollY].join(',')",
    );
    assert_eq!(scroll_obj, Ok(JsVal::Str("15,45".to_string())));
}

#[test]
fn decoder_caps_can_play_type_counterfactual_law() {
    let mut rng = SplitMix64(0xDEC0_DE00_2501);
    let bits1 = rng.next_u64();
    let c1 = DecoderCaps {
        h264_mp4: true,
        aac_mp4: true,
        webm: (bits1 & 1) != 0,
        vp9: (bits1 & 2) != 0,
        av01: (bits1 & 4) != 0,
        opus: (bits1 & 8) != 0,
    };
    let c2 = DecoderCaps {
        h264_mp4: true,
        aac_mp4: true,
        webm: !c1.webm,
        vp9: !c1.vp9,
        av01: !c1.av01,
        opus: !c1.opus,
    };

    let probes = [
        r#"video/mp4; codecs="avc1.42E01E, mp4a.40.2""#,
        "video/mp4",
        r#"audio/mp4; codecs="mp4a.40.2""#,
        r#"video/webm; codecs="vp9""#,
        r#"video/mp4; codecs="av01.0.04M.08""#,
        r#"audio/webm; codecs="opus""#,
        "",
    ];
    let pick_extra = rng.pick(&[
        r#"video/webm; codecs="av01.0.04M.08""#,
        r#"video/webm; codecs="vp09.00.10.08""#,
    ]);

    let mut tab = BrowserTab::new(1280, 720);
    tab.load_page(
        "https://example.test/video",
        "<html><body><video id='v'></video></body></html>",
        "",
        JsPolicy::default(),
    )
    .expect("load_page");

    let js = format!(
        r#"
        const v = document.getElementById("v");
        [
            v.canPlayType('{p0}'),
            v.canPlayType('{p1}'),
            v.canPlayType('{p2}'),
            v.canPlayType('{p3}'),
            v.canPlayType('{p4}'),
            v.canPlayType('{p5}'),
            v.canPlayType('{p6}'),
            v.canPlayType('{pick_extra}')
        ].join("|")
        "#,
        p0 = probes[0],
        p1 = probes[1],
        p2 = probes[2],
        p3 = probes[3],
        p4 = probes[4],
        p5 = probes[5],
        p6 = probes[6],
    );

    let mut env1 = HostEnv::detect();
    env1.decoder_caps = c1.clone();
    tab.set_host_env(env1);
    let out1 = tab.eval_zerojs(&js).expect("c1 canPlayType");
    let exp1 = [
        c1.can_play_type(probes[0]),
        c1.can_play_type(probes[1]),
        c1.can_play_type(probes[2]),
        c1.can_play_type(probes[3]),
        c1.can_play_type(probes[4]),
        c1.can_play_type(probes[5]),
        c1.can_play_type(probes[6]),
        c1.can_play_type(pick_extra),
    ]
    .join("|");
    assert_eq!(out1, JsVal::Str(exp1.clone()));

    let mut env2 = HostEnv::detect();
    env2.decoder_caps = c2.clone();
    tab.set_host_env(env2);
    let out2 = tab.eval_zerojs(&js).expect("c2 canPlayType");
    let exp2 = [
        c2.can_play_type(probes[0]),
        c2.can_play_type(probes[1]),
        c2.can_play_type(probes[2]),
        c2.can_play_type(probes[3]),
        c2.can_play_type(probes[4]),
        c2.can_play_type(probes[5]),
        c2.can_play_type(probes[6]),
        c2.can_play_type(pick_extra),
    ]
    .join("|");
    assert_eq!(out2, JsVal::Str(exp2));
    assert_ne!(out1, out2, "inverted DecoderCaps must produce distinct canPlayType vectors");
}

#[test]
fn live_document_collections_click_and_data_fetch_law() {
    let mut rng = SplitMix64(0xD0C1_C011_2502);
    let extra_scripts = 1 + (rng.next_u64() % 4) as usize;
    let extra_links = 1 + (rng.next_u64() % 4) as usize;
    let click_n = 1 + (rng.next_u64() % 3) as usize;
    let tok1 = format!("alpha-{}", rng.next_u64() % 100_000);
    let tok2 = format!("beta-{}", (rng.next_u64() % 100_000) + 100_000);
    let b64_1 = encode_base64(tok1.as_bytes());
    let b64_2 = encode_base64(tok2.as_bytes());

    let mut tab = BrowserTab::new(1280, 720);
    tab.load_page(
        "https://example.test/dom",
        r#"<!DOCTYPE html><html><head>
        <style>body{color:black}</style>
        <link rel="stylesheet" href="/app.css">
        <script>var __boot=1;</script>
        </head><body>
        <a id="lk" href="https://example.test/next">next</a>
        <a name="top"></a>
        <embed src="/m.bin">
        <button id="btn">go</button>
        </body></html>"#,
        "",
        JsPolicy::default(),
    )
    .expect("load_page");
    let dom_snap_1 = tab
        .eval_zerojs(&format!(
            r#"
            const beforeSheets = document.styleSheets.length;
            const dynStyle = document.createElement("style");
            document.head.appendChild(dynStyle);
            let clicked = 0;
            let clickType = "";
            let clickBubbles = false;
            const btn = document.getElementById("btn");
            btn.addEventListener("click", (ev) => {{
                clicked += 1;
                clickType = ev.type;
                clickBubbles = Boolean(ev.bubbles);
            }});
            for (let i = 0; i < {click_n}; i++) {{ btn.click(); }}
            [
                document.scripts.length,
                beforeSheets,
                document.styleSheets.length,
                document.links.length,
                document.anchors.length,
                document.embeds.length,
                document.plugins.length,
                document.doctype ? document.doctype.nodeType : 0,
                document.doctype ? document.doctype.name : "",
                clicked,
                clickType,
                clickBubbles ? 1 : 0
            ].join("|")
        "#
        ))
        .expect("live dom collections & click");
    let exp_snap_1 = format!("1|2|3|1|1|0|0|10|html|{click_n}|click|1");
    assert_eq!(dom_snap_1, JsVal::Str(exp_snap_1));

    let dom_snap_2 = tab
        .eval_zerojs(&format!(
            r#"
            for (let i = 0; i < {extra_scripts}; i++) {{
                document.head.appendChild(document.createElement("script"));
            }}
            for (let i = 0; i < {extra_links}; i++) {{
                const a = document.createElement("a");
                a.setAttribute("href", "/dyn/" + i);
                document.body.appendChild(a);
            }}
            [document.scripts.length, document.links.length].join("|")
        "#
        ))
        .expect("dynamic dom mutation");
    let exp_snap_2 = format!("{}|{}", 1 + extra_scripts, 1 + extra_links);
    assert_eq!(dom_snap_2, JsVal::Str(exp_snap_2.clone()));
    assert_ne!(exp_snap_2, "1|1");

    tab.eval_zerojs(&format!(
        r#"
        let out1 = "pending";
        let out2 = "pending";
        fetch("data:text/plain;base64,{b64_1}").then((r) => r.text()).then((t) => {{ out1 = t; }});
        fetch("data:text/plain;base64,{b64_2}").then((r) => r.text()).then((t) => {{ out2 = t; }});
        "#
    ))
    .expect("data url fetch");
    let _ = tab.tick_event_loop(2, 1280.0, 720.0, 50_000);
    let data_1 = tab.eval_zerojs("out1").expect("read data url 1");
    let data_2 = tab.eval_zerojs("out2").expect("read data url 2");
    assert_eq!(data_1, JsVal::Str(tok1));
    assert_eq!(data_2, JsVal::Str(tok2));
    assert_ne!(data_1, data_2, "distinct data URLs must resolve to distinct text");

    let unmocked_res = tab.eval_zerojs(
        r#"
        let status = "pending";
        fetch("https://unmocked.example.test/api")
            .then(() => { status = "unexpected_ok"; })
            .catch((e) => { status = "rejected:" + String(e); });
        "#,
    );
    match unmocked_res {
        Ok(_) => {
            let _ = tab.tick_event_loop(2, 1280.0, 720.0, 50_000);
            let status = tab.eval_zerojs("status").expect("read unmocked fetch status");
            assert!(
                matches!(&status, JsVal::Str(s) if s.starts_with("rejected:")),
                "unmocked fetch without fixture/hook/async mode must reject, got {status:?}"
            );
        }
        Err(trap) => {
            assert!(
                format!("{trap:?}").contains("EgressBlocked"),
                "unmocked fetch must fail closed or reject, got {trap:?}"
            );
        }
    }
}

#[test]
fn polymer_resin_node_constants_and_local_name_law() {
    let mut tab = BrowserTab::new(1280, 720);
    tab.load_page(
        "https://example.test/resin",
        "<html><body><div id='host'>hello</div></body></html>",
        "",
        JsPolicy::default(),
    )
    .expect("load_page");
    let res = tab
        .eval_zerojs(
            r#"
            class CustomWidget extends HTMLElement {}
            const div = document.getElementById("host");
            const txt = document.createTextNode("alpha");
            const cmt = document.createComment("beta");
            const frag = document.createDocumentFragment();
            const dText = new Text("gamma");
            const dFrag = new DocumentFragment();

            const constsOk =
                Node.ELEMENT_NODE === 1 &&
                Node.ATTRIBUTE_NODE === 2 &&
                Node.TEXT_NODE === 3 &&
                Node.CDATA_SECTION_NODE === 4 &&
                Node.ENTITY_REFERENCE_NODE === 5 &&
                Node.ENTITY_NODE === 6 &&
                Node.PROCESSING_INSTRUCTION_NODE === 7 &&
                Node.COMMENT_NODE === 8 &&
                Node.DOCUMENT_NODE === 9 &&
                Node.DOCUMENT_TYPE_NODE === 10 &&
                Node.DOCUMENT_FRAGMENT_NODE === 11 &&
                Node.NOTATION_NODE === 12 &&
                Node.prototype.ELEMENT_NODE === 1 &&
                Element.ELEMENT_NODE === 1 &&
                Element.prototype.ELEMENT_NODE === 1 &&
                HTMLElement.ELEMENT_NODE === 1 &&
                Text.TEXT_NODE === 3 &&
                Comment.COMMENT_NODE === 8 &&
                Document.DOCUMENT_NODE === 9 &&
                DocumentFragment.DOCUMENT_FRAGMENT_NODE === 11 &&
                CustomWidget.ELEMENT_NODE === 1 &&
                div.ELEMENT_NODE === 1 &&
                txt.ELEMENT_NODE === 1 &&
                dText.ELEMENT_NODE === 1 &&
                dFrag.ELEMENT_NODE === 1;

            const cloned = div.cloneNode(true);
            const namesOk =
                div.localName === "div" &&
                cloned.localName === "div" &&
                txt.localName === undefined &&
                cmt.localName === undefined &&
                frag.localName === undefined &&
                txt.nodeType === 3 &&
                cmt.nodeType === 8 &&
                frag.nodeType === 11;

            // Polymer Resin pB_ + QiC exact pattern:
            function qicCheck(A) {
                return A.nodeType === A.ELEMENT_NODE;
            }
            function resinSanitize(I, U, O) {
                var P = I.nodeType;
                if (P !== Node.ELEMENT_NODE) {
                    if (P === Node.TEXT_NODE) {
                        return "text-branch";
                    }
                    return "non-text-branch";
                }
                var V = I.localName;
                switch (O) {
                    case "attribute": return "attr:" + V + ":" + U;
                    case "property": return "prop:" + V + ":" + U;
                    default: throw Error("got an unknown resin type");
                }
            }
            [
                constsOk ? 1 : 0,
                namesOk ? 1 : 0,
                qicCheck(div) ? 1 : 0,
                qicCheck(txt) ? 0 : 1,
                resinSanitize(txt, "textContent", "property"),
                resinSanitize(div, "href", "attribute")
            ].join("|")
        "#,
        )
        .expect("polymer resin constants and localName");
    assert_eq!(res, JsVal::Str("1|1|1|1|text-branch|attr:div:href".to_string()));
}

#[test]
fn gc_pre_alloc_relief_survives_300k_transients_law() {
    let mut rng = SplitMix64(0x6C30_0000_2503);
    let anchor_n1 = 900 + (rng.next_u64() % 20);
    let anchor_n2 = anchor_n1 + 5;
    let tight_iters: u64 = 10_000;
    let tight_sum_exp = |n: u64| -> String {
        let s = tight_iters * (tight_iters - 1) / 2;
        format!("{}:{}:{}", n, s, n - 1)
    };

    // 1) Tight heap (>7/8 live baseline) tests effective_threshold < max_heap + cooldown bypass.
    let run_tight = |anchor_n: u64| -> String {
        let tight_policy = JsPolicy {
            max_heap_objects: 1024,
            max_fuel: 2_000_000,
            ..JsPolicy::default()
        };
        let mut vm = RegVm::new(tight_policy);
        let res = vm
            .eval_ts(&format!(
                r#"
                const anchor = [];
                for (let i = 0; i < {anchor_n}; i++) {{ anchor.push({{ k: i }}); }}
                let sum = 0;
                for (let j = 0; j < {tight_iters}; j++) {{
                    const tmp = {{ x: j, arr: [j, j + 1] }};
                    sum += tmp.arr[0];
                }}
                anchor.length + ":" + sum + ":" + anchor[{last}].k
                "#,
                last = anchor_n - 1
            ))
            .expect("tight heap >7/8 live baseline must survive transient churn");
        assert!(vm.heap_len() < 1024);
        vm.format_word(res)
    };
    let t1 = run_tight(anchor_n1);
    let t2 = run_tight(anchor_n2);
    assert_eq!(t1, tight_sum_exp(anchor_n1));
    assert_eq!(t2, tight_sum_exp(anchor_n2));
    assert_ne!(t1, t2, "distinct PRNG anchor counts must yield distinct GC outputs");

    // 2) Production BROWSER_MAX_HEAP_OBJECTS = 524_288 surviving > 524_288 transient allocations.
    let keep_n1 = 48 + (rng.next_u64() % 24);
    let keep_n2 = keep_n1 + 7;
    let prod_iters: u64 = 280_000;
    let run_prod = |keep_n: u64, bias: u64| -> String {
        let mut prod_policy = JsPolicy::browser_default();
        assert_eq!(prod_policy.max_heap_objects, 524_288);
        prod_policy.max_fuel = 10_000_000;
        let mut vm = RegVm::new(prod_policy);
        let res = vm
            .eval_ts(&format!(
                r#"
                const keep = [];
                for (let i = 0; i < {keep_n}; i++) keep.push({{ id: i }});
                let acc = 0;
                for (let i = 0; i < {prod_iters}; i++) {{
                    const pair = {{ a: i, b: [i + {bias}] }};
                    acc += pair.b[0];
                }}
                keep.length + ":" + acc + ":" + keep[{last}].id
                "#,
                last = keep_n - 1
            ))
            .expect("560,000+ transient allocations must survive under BROWSER_MAX_HEAP_OBJECTS");
        assert!(vm.heap_len() < 524_288);
        vm.format_word(res)
    };
    let bias1 = (rng.next_u64() % 11) + 1;
    let bias2 = bias1 + 3;
    let p1 = run_prod(keep_n1, bias1);
    let p2 = run_prod(keep_n2, bias2);
    let prod_exp = |k: u64, b: u64| -> String {
        let acc = prod_iters * (prod_iters - 1) / 2 + prod_iters * b;
        format!("{}:{}:{}", k, acc, k - 1)
    };
    assert_eq!(p1, prod_exp(keep_n1, bias1));
    assert_eq!(p2, prod_exp(keep_n2, bias2));
    assert_ne!(p1, p2, "distinct PRNG keep counts and biases must produce distinct outputs");
}

#[test]
fn js_obj_keyword_prop_and_eqeq_parser_counterfactual_law() {
    let mut rng = SplitMix64(0xE762_0C75_2504);
    let kw = rng.pick(&["let", "const", "var"]);
    let v1 = (rng.next_u64() % 9000) + 100;
    let v2 = v1 + (rng.next_u64() % 500) + 1;
    assert_ne!(v1, v2);

    let mut vm = RegVm::new(JsPolicy::default());
    let script = format!(
        r#"
        const typed: {{ let: number, const: number }} = {{ let: {v1}, const: {v2} }};
        function probe(ub) {{
            var d, e;
            var obj = {{
                rej: "ilr",
                lst: (d = ub) == null ? void 0 : d.startTimeMs,
                {kw}: (e = ub) == null ? void 0 : e.endTimeMs,
                var: (e) == null
            }};
            return String(obj.{kw}) + ":" + String(obj.var);
        }}
        [
            probe(null),
            probe({{ startTimeMs: 1, endTimeMs: {v1} }}),
            probe({{ startTimeMs: 2, endTimeMs: {v2} }}),
            String(typed.let === {v1} && typed.const === {v2})
        ].join("|")
        "#
    );
    let out = eval_str(&mut vm, &script);
    let expected = format!("undefined:true|{v1}:false|{v2}:false|true");
    assert_eq!(out, expected);
    let parts: Vec<&str> = out.split('|').collect();
    assert_ne!(parts[0], parts[1]);
    assert_ne!(parts[1], parts[2]);
}

#[test]
fn omnibox_zero_hardcoded_domain_law() {
    let mut rng = SplitMix64(0xB11D_2025);
    for _ in 0..8 {
        let q = format!("rust query {}", rng.next_u64() % 1000);
        let url = normalize_omnibox_url(&q);
        assert!(
            !url.contains("blindos.local"),
            "normalize_omnibox_url must never contain hardcoded blindos.local: {url}"
        );
        if std::env::var_os("BLINDBROWSER_SEARCH_URL_TEMPLATE").is_none() {
            assert_eq!(url, "about:blank");
        }
    }
}

#[test]
fn array_this_arg_and_bounded_regex_quantifier_law() {
    let mut rng = SplitMix64(0xFA23_C0DE);
    let t1 = (rng.next_u64() % 100) as i32 + 10;
    let t2 = t1 + (rng.next_u64() % 50) as i32 + 1;

    let mut vm = RegVm::new(JsPolicy::default());
    let script = format!(
        r#"
        const ctx1 = {{ threshold: {t1} }};
        const ctx2 = {{ threshold: {t2} }};
        const data = [5, {t1}, {t1} + 1, {t2}, {t2} + 5];
        function above(x, i, arr) {{
            return x > this.threshold && arr[i] === x;
        }}
        const f1 = Array.prototype.filter.call(data, above, ctx1);
        const f2 = data.filter(above, ctx2);
        const m1 = data.map(function(x, i, arr) {{
            return x + this.threshold + (arr[i] === x ? 0 : 999);
        }}, ctx1);
        const idx1 = data.findIndex(above, ctx1);
        const last1 = data.findLast(above, ctx1);
        const has1 = data.some(above, ctx1);
        const all1 = data.every(function(x) {{ return x >= 5; }}, ctx1);

        // Bounded {{1,63}} quantifier inside (...)* must not suffer O(2^62) backtracking:
        const hostRe = new RegExp(
            "^https?://(([A-Za-z0-9-]{{1,63}}\\.)*(sub\\.domain\\.test|target\\.org)/)"
        );
        const hit = hostRe.test("https://alpha-1.beta-2.gamma-3.target.org/watch?v=1");
        const miss = hostRe.test("https://alpha-1.beta-2.other.org/watch?v=1");
        const lazyRe = new RegExp("^a{{1,5}}?");
        const lazyMatch = lazyRe.exec("aaaaa")[0];
        const errStack = new Error("boom").stack;

        [
            f1.join(","),
            f2.join(","),
            m1[0],
            idx1,
            last1,
            has1 ? 1 : 0,
            all1 ? 1 : 0,
            hit ? 1 : 0,
            miss ? 1 : 0,
            lazyMatch,
            errStack.indexOf("Error: boom") === 0 ? 1 : 0
        ].join("|")
    "#
    );
    let out = eval_str(&mut vm, &script);
    let exp_f1 = format!("{},{},{}", t1 + 1, t2, t2 + 5);
    let exp_f2 = format!("{}", t2 + 5);
    assert_ne!(exp_f1, exp_f2, "distinct thresholds must produce distinct filter sets");
    let full_expected = format!(
        "{exp_f1}|{exp_f2}|{}|2|{}|1|1|1|0|a|1",
        5 + t1,
        t2 + 5
    );
    assert_eq!(out, full_expected);
}

#[test]
fn gc_high_occupancy_exponential_backoff_no_livelock_law() {
    let mut rng = SplitMix64(0x6C77_0025_B0FF);
    let run_case = |max_heap: usize, bias: u64| -> (String, u64, u64, std::time::Duration) {
        let live_n = (max_heap * 97) / 100;
        let policy = JsPolicy {
            max_heap_objects: max_heap,
            max_fuel: 5_000_000,
            ..JsPolicy::default()
        };
        let mut vm = RegVm::new(policy);
        let setup_js = format!(
            r#"
            globalThis.anchor = [];
            for (let i = 0; i < {live_n}; i++) {{
                anchor.push({{ v: i + {bias} }});
            }}
            globalThis.stepTick = function(idx, k) {{
                return anchor[idx % anchor.length].v + k;
            }};
            anchor.length
            "#
        );
        let len_str = eval_str(&mut vm, &setup_js);
        assert_eq!(len_str, live_n.to_string());
        assert!(vm.heap_len() >= live_n && vm.heap_len() < max_heap);

        vm.set_probe_enabled(true);
        vm.reset_probe();
        let t0 = std::time::Instant::now();
        let work_js = format!(
            r#"
            let total = 0;
            for (let j = 0; j < 6000; j++) {{
                total += stepTick(j, {bias});
            }}
            total + ":" + anchor.length
            "#
        );
        let out = eval_str(&mut vm, &work_js);
        let elapsed = t0.elapsed();
        let stats = vm.probe_stats().clone();
        assert!(
            stats.slow_ops_executed >= 5_000,
            "expected >= 5000 slow ops at >96% occupancy, got {}",
            stats.slow_ops_executed
        );
        assert!(
            stats.gc_runs <= 16,
            "O(N^2) GC thrash detected: gc_runs={} > 16 (slow_ops={})",
            stats.gc_runs,
            stats.slow_ops_executed
        );
        assert!(
            elapsed < std::time::Duration::from_millis(50),
            "GC backoff took {:?} (>= 50ms) with gc_runs={}",
            elapsed,
            stats.gc_runs
        );
        (out, stats.gc_runs, stats.slow_ops_executed, elapsed)
    };

    let h1 = 4096usize + (((rng.next_u64() % 3) as usize) * 1024);
    let h2 = h1 + 2048;
    let b1 = (rng.next_u64() % 19) + 1;
    let b2 = b1 + 7;
    let (out1, gc1, ops1, dt1) = run_case(h1, b1);
    let (out2, gc2, ops2, dt2) = run_case(h2, b2);
    println!(
        "high_occ_backoff: h1={} gc1={} ops1={} dt1={:?}; h2={} gc2={} ops2={} dt2={:?}",
        h1, gc1, ops1, dt1, h2, gc2, ops2, dt2
    );
    assert_ne!(out1, out2, "distinct SplitMix64 heaps/biases must produce distinct outputs");
    assert!(gc1 <= 16 && gc2 <= 16);
    assert!(ops1 >= 5_000 && ops2 >= 5_000);
    assert!(dt1 < std::time::Duration::from_millis(50));
    assert!(dt2 < std::time::Duration::from_millis(50));

    // Counterfactual: >96% live roots + steady transient churn still triggers bounded relief
    // without HeapLimitExceeded.
    let mut churn_vm = RegVm::new(JsPolicy {
        max_heap_objects: 4096,
        max_fuel: 5_000_000,
        ..JsPolicy::default()
    });
    let churn_out = eval_str(
        &mut churn_vm,
        r#"
        const roots = [];
        for (let i = 0; i < 3945; i++) roots.push({ id: i });
        let acc = 0;
        for (let i = 0; i < 1200; i++) {
            const tmp = { x: i };
            acc += tmp.x;
        }
        roots.length + ":" + acc
        "#,
    );
    assert_eq!(churn_out, "3945:719400");
}
