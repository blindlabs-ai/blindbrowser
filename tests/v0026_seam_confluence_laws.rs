//! Coupled-seam weak-commutativity, SHA-256 Lean lock, and SplitMix64 counterfactual
//! schedule-permutation laws for BlindBrowser v0.0.2.6:
//!   1. CanonicalUrl x ModuleGraph seam (`../` canonical quotient vs raw lookup deadlock)
//!   2. EventLoop x AsyncAwait x MicrotaskDrain seam (arrival-swap confluence & fixed-point drain)
//!   3. TreeScope x WebIdlMixin seam (`ParentNode` across Document / DocumentFragment / ShadowRoot)
//!   4. SilentSwallowHazard classification (`load_faults==0 && paint_cmds<=4 && text_runs==0`)

#![forbid(unsafe_code)]

use std::sync::Arc;

use blindbrowser::js_policy::{check_egress_url, url_has_path_smuggling};
use blindbrowser::webapi::webapi_url::canonicalize_http_url;
use blindbrowser::{
    BrowserTab, ColorRgba, FetchHook, JsPolicy, JsTrap, JsVal, NetCapability, PaintCmd, RectU32,
};

pub const BLINDBROWSER_SEAM_CONFLUENCE_SHA256: &str =
    "bac21606110aa778e556b38028826fe8c15bd8b8762131866e8e375facc2b580";

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428A2F98, 0x71374491, 0xB5C0FBCF, 0xE9B5DBA5, 0x3956C25B, 0x59F111F1, 0x923F82A4,
        0xAB1C5ED5, 0xD807AA98, 0x12835B01, 0x243185BE, 0x550C7DC3, 0x72BE5D74, 0x80DEB1FE,
        0x9BDC06A7, 0xC19BF174, 0xE49B69C1, 0xEFBE4786, 0x0FC19DC6, 0x240CA1CC, 0x2DE92C6F,
        0x4A7484AA, 0x5CB0A9DC, 0x76F988DA, 0x983E5152, 0xA831C66D, 0xB00327C8, 0xBF597FC7,
        0xC6E00BF3, 0xD5A79147, 0x06CA6351, 0x14292967, 0x27B70A85, 0x2E1B2138, 0x4D2C6DFC,
        0x53380D13, 0x650A7354, 0x766A0ABB, 0x81C2C92E, 0x92722C85, 0xA2BFE8A1, 0xA81A664B,
        0xC24B8B70, 0xC76C51A3, 0xD192E819, 0xD6990624, 0xF40E3585, 0x106AA070, 0x19A4C116,
        0x1E376C08, 0x2748774C, 0x34B0BCB5, 0x391C0CB3, 0x4ED8AA4A, 0x5B9CCA4F, 0x682E6FF3,
        0x748F82EE, 0x78A5636F, 0x84C87814, 0x8CC70208, 0x90BEFFFA, 0xA4506CEB, 0xBEF9A3F7,
        0xC67178F2,
    ];
    let mut h: [u32; 8] = [
        0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A, 0x510E527F, 0x9B05688C, 0x1F83D9AB,
        0x5BE0CD19,
    ];
    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut buf = data.to_vec();
    buf.push(0x80);
    while (buf.len() % 64) != 56 {
        buf.push(0);
    }
    buf.extend_from_slice(&bit_len.to_be_bytes());
    for chunk in buf.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            let b = i * 4;
            w[i] = u32::from_be_bytes([chunk[b], chunk[b + 1], chunk[b + 2], chunk[b + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh.wrapping_add(s1).wrapping_add(ch).wrapping_add(K[i]).wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);
            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }
    let mut out = String::with_capacity(64);
    for word in h {
        use std::fmt::Write;
        let _ = write!(&mut out, "{word:08x}");
    }
    out
}

fn strip_lean_comments(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    let mut block_depth = 0usize;
    while i < bytes.len() {
        if i + 1 < bytes.len() && bytes[i] == b'/' && bytes[i + 1] == b'-' {
            block_depth += 1;
            i += 2;
            continue;
        }
        if block_depth > 0 {
            if i + 1 < bytes.len() && bytes[i] == b'-' && bytes[i + 1] == b'/' {
                block_depth -= 1;
                i += 2;
            } else {
                if bytes[i] == b'\n' {
                    out.push('\n');
                }
                i += 1;
            }
            continue;
        }
        if i + 1 < bytes.len() && bytes[i] == b'-' && bytes[i + 1] == b'-' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

#[test]
fn blindbrowser_seam_confluence_lean_sha256_and_zero_tcb_audit() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let lean_path = manifest_dir.join("proofs/BlindBrowserSeamConfluence.lean");
    let raw = std::fs::read(&lean_path).expect("read proofs/BlindBrowserSeamConfluence.lean");
    let text = std::str::from_utf8(&raw).expect("Lean proof file must be valid UTF-8");
    assert!(text.is_ascii(), "Lean proof file must be pure 7-bit ASCII");
    for (idx, line) in text.lines().enumerate() {
        assert!(
            line.len() <= 100,
            "Lean line {} exceeds 100 cols ({})",
            idx + 1,
            line.len()
        );
    }
    assert_eq!(
        sha256_hex(&raw),
        BLINDBROWSER_SEAM_CONFLUENCE_SHA256,
        "BlindBrowserSeamConfluence.lean SHA-256 lock mismatch"
    );

    let code_only = strip_lean_comments(text);
    for tok in code_only.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
        assert!(
            !matches!(
                tok,
                "sorry" | "axiom" | "native_decide" | "ofReduceBool" | "ofReduceNat" | "admit"
            ),
            "forbidden token '{tok}' in BlindBrowserSeamConfluence.lean"
        );
        assert_ne!(tok, "import", "external import forbidden in Init-only Lean proof");
    }

    for theorem in [
        "resolve_canonicalize_commutes_quotient",
        "non_smuggling_parent_step_matches_canonical",
        "canonical_lookup_matches_delivered",
        "uncanonicalized_lookup_deadlocks_readiness",
        "applyTaskEvent_commutes",
        "direct_swap_confluent",
        "interleaved_drain_confluent_under_swap",
        "premature_stage_esm_clear_drops_dyn_import",
        "parentNode_mixin_total_across_treescope",
        "proto_wrap_commutes_with_shadow_lookup",
        "empty_doc_frag_traps_shadow_root_patch",
        "silent_swallow_hazard_classified",
        "hydrated_page_clears_hazard",
        "paint_swap_preserves_health",
        "fault_only_gate_misses_blank_crash",
    ] {
        assert!(code_only.contains(theorem), "missing Lean theorem {theorem}");
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SeamOp {
    DeliverModule,
    CanonicalizeUrl,
    AwaitResume,
    DomMutate,
    TickEventLoop,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SettledEpochQuotient {
    mount_text: String,
    shadow_text: String,
    entry_state: Option<&'static str>,
    dep_state: Option<&'static str>,
    dyn_state: Option<&'static str>,
    pending_count: usize,
    fault_count: usize,
    quiescent_cycles: u8,
}

fn eval_string(tab: &mut BrowserTab, expr: &str) -> String {
    match tab.eval_zerojs(expr).expect("eval_zerojs") {
        JsVal::Str(s) => s,
        other => panic!("expected string for `{expr}`, got {other:?}"),
    }
}

fn run_schedule_permutation(
    schedule: &[SeamOp; 5],
    tag_a: u64,
    tag_b: u64,
    tag_dom: u64,
    use_raw_dotdot_delivery: bool,
) -> SettledEpochQuotient {
    let mut tab = BrowserTab::new(1024, 768);
    tab.set_async_fetch_enabled(true);
    tab.set_cooperative_event_loop(true);
    let html = r#"<!doctype html><html><head>
        <script type="module" src="/app/entry.js"></script>
        </head><body>
        <div id="mount">pending</div>
        <div id="dom-slot"></div>
        <div id="shadow-host"></div>
        <script>
        window.__awaitResolved = "";
        window.__awaitReady = new Promise((resolve) => {
            window.__resolveAwait = resolve;
        });
        </script>
        </body></html>"#;
    tab.load_page("https://seam.test/index.html", html, "", JsPolicy::default())
        .expect("load_page");

    let entry_src = format!(
        r#"
        import {{ valA }} from "./nodes/../chunks/dep-{tag_a:08x}.js";
        async function boot() {{
            const awaited = await window.__awaitReady;
            const dynMod = await import("./chunks/dyn-{tag_b:08x}.js");
            document.getElementById("mount").textContent =
                valA + "|" + awaited + "|" + dynMod.valDyn;
        }}
        boot();
        "#
    );
    let dep_canon_url = format!("https://seam.test/app/chunks/dep-{tag_a:08x}.js");
    let dep_raw_url = format!("https://seam.test/app/nodes/../chunks/dep-{tag_a:08x}.js");
    let dep_src = format!(r#"export const valA = "A:{tag_a:08x}";"#);
    let dyn_url = format!("https://seam.test/app/chunks/dyn-{tag_b:08x}.js");
    let dyn_src = format!(r#"export const valDyn = "D:{tag_b:08x}";"#);

    let mut did_deliver_mod = false;
    let mut did_await = false;
    let mut did_dom = false;

    for &op in schedule {
        match op {
            SeamOp::CanonicalizeUrl => {
                let c1 = canonicalize_http_url(&dep_raw_url).expect("canon dep");
                let c2 = canonicalize_http_url(&c1).expect("idempotent canon");
                assert_eq!(c1, dep_canon_url);
                assert_eq!(c1, c2);
            }
            SeamOp::DeliverModule => {
                let dep_delivery_key = if use_raw_dotdot_delivery {
                    &dep_raw_url
                } else {
                    &dep_canon_url
                };
                if (tag_a & 1) == 0 {
                    tab.deliver_module_source(dep_delivery_key, &dep_src);
                    tab.deliver_module_source("https://seam.test/app/entry.js", &entry_src);
                } else {
                    tab.deliver_module_source("https://seam.test/app/entry.js", &entry_src);
                    tab.deliver_module_source(dep_delivery_key, &dep_src);
                }
                tab.deliver_module_source(&dyn_url, &dyn_src);
                did_deliver_mod = true;
            }
            SeamOp::AwaitResume => {
                tab.eval_zerojs(&format!(r#"window.__resolveAwait("W:{tag_b:08x}");"#))
                    .expect("resolve await");
                did_await = true;
            }
            SeamOp::DomMutate => {
                tab.eval_zerojs(&format!(
                    r##"
                    const host = document.getElementById("shadow-host");
                    const sr = host.attachShadow({{ mode: "open" }});
                    const frag = document.createDocumentFragment();
                    const pill = document.createElement("span");
                    pill.setAttribute("id", "sr-pill");
                    pill.textContent = "S:{tag_dom:08x}";
                    frag.append(pill);
                    sr.append(frag);
                    window.__shadowSeen = sr.querySelector("#sr-pill").textContent;
                    "##
                ))
                .expect("dom + shadow mutate");
                did_dom = true;
            }
            SeamOp::TickEventLoop => {
                let _ = tab.tick_event_loop(16, 1024.0, 768.0, 100_000);
                let _ = tab.settle_universal_frame(8);
            }
        }
        if did_deliver_mod && did_await {
            let _ = tab.settle_universal_frame(8);
        }
    }
    assert!(did_deliver_mod && did_await && did_dom);
    let _ = tab.tick_event_loop(32, 1024.0, 768.0, 100_000);
    let _ = tab.settle_universal_frame(8);

    SettledEpochQuotient {
        mount_text: eval_string(&mut tab, "document.getElementById('mount').textContent"),
        shadow_text: eval_string(&mut tab, "window.__shadowSeen"),
        entry_state: tab.module_record_state("https://seam.test/app/entry.js"),
        dep_state: tab.module_record_state(&dep_canon_url),
        dyn_state: tab.module_record_state(&dyn_url),
        pending_count: tab.pending_module_urls().len(),
        fault_count: tab.load_page_faults().len(),
        quiescent_cycles: tab.settle_universal_frame(8),
    }
}

#[test]
fn splitmix64_schedule_permutation_confluence_and_counterfactuals() {
    let mut rng = 0x5EA1_2026_0001_0001u64;
    let base_ops = [
        SeamOp::DeliverModule,
        SeamOp::CanonicalizeUrl,
        SeamOp::AwaitResume,
        SeamOp::DomMutate,
        SeamOp::TickEventLoop,
    ];

    for round in 0..16 {
        let tag_a = (splitmix64(&mut rng) & 0xFFFF_FFFF) ^ (round as u64 + 1);
        let tag_b = splitmix64(&mut rng) & 0xFFFF_FFFF;
        let tag_dom = splitmix64(&mut rng) & 0xFFFF_FFFF;
        let tag_a_cf = tag_a ^ 0x0F0F_0F0F;
        assert_ne!(tag_a, tag_a_cf);

        let ref_q = run_schedule_permutation(&base_ops, tag_a, tag_b, tag_dom, false);
        assert_eq!(ref_q.mount_text, format!("A:{tag_a:08x}|W:{tag_b:08x}|D:{tag_b:08x}"));
        assert_eq!(ref_q.shadow_text, format!("S:{tag_dom:08x}"));
        assert_eq!(ref_q.entry_state, Some("evaluated"));
        assert_eq!(ref_q.dep_state, Some("evaluated"));
        assert_eq!(ref_q.dyn_state, Some("evaluated"));
        assert_eq!(ref_q.pending_count, 0);
        assert_eq!(ref_q.fault_count, 0);
        assert_eq!(ref_q.quiescent_cycles, 0);

        let mut perm = base_ops;
        for i in (1..perm.len()).rev() {
            let j = (splitmix64(&mut rng) as usize) % (i + 1);
            perm.swap(i, j);
        }
        let perm_q = run_schedule_permutation(&perm, tag_a, tag_b, tag_dom, (round & 1) == 1);
        assert_eq!(
            perm_q, ref_q,
            "schedule permutation {perm:?} produced non-zero commutator defect"
        );

        let cf_q = run_schedule_permutation(&perm, tag_a_cf, tag_b, tag_dom, false);
        assert_ne!(
            cf_q.mount_text, ref_q.mount_text,
            "counterfactual SplitMix64 inputs must produce distinct outputs"
        );
    }

    // Counterfactual defect 1: disabling URL canonicalization on `../` produces non-zero mismatch.
    let raw_spec = "https://seam.test/app/nodes/../chunks/dep-0000cafe.js";
    let canon_key = canonicalize_http_url(raw_spec).expect("valid url");
    assert_ne!(
        raw_spec, canon_key,
        "uncanonicalized lookup fails exact match against canonical delivered key"
    );

    // Counterfactual defect 2: inspecting state after premature stop (before await resume & drain)
    // leaves mount unresolved, yielding non-zero defect against the settled quotient.
    let mut tab_early = BrowserTab::new(1024, 768);
    tab_early.set_cooperative_event_loop(true);
    tab_early
        .load_page(
            "https://seam.test/index.html",
            r#"<!doctype html><html><head><script type="module" src="/app/entry.js"></script>
               </head><body><div id="mount">pending</div><script>
               window.__ready = new Promise(r => { window.__go = r; });
               </script></body></html>"#,
            "",
            JsPolicy::default(),
        )
        .expect("load_page");
    tab_early.deliver_module_source(
        "https://seam.test/app/entry.js",
        r#"async function f(){ await window.__ready;
           const m = await import("./dyn.js");
           document.getElementById("mount").textContent = m.v; } f();"#,
    );
    tab_early.deliver_module_source("https://seam.test/app/dyn.js", r#"export const v = "ok";"#);
    let premature_text =
        eval_string(&mut tab_early, "document.getElementById('mount').textContent");
    tab_early.eval_zerojs("window.__go(1);").expect("resume");
    let _ = tab_early.settle_universal_frame(8);
    let settled_text = eval_string(&mut tab_early, "document.getElementById('mount').textContent");
    assert_ne!(
        premature_text, settled_text,
        "prematurely halting before await resume + fixed-point drain must differ from settled state"
    );
    assert_eq!(settled_text, "ok");
}

#[test]
fn seam1_canonical_url_module_graph_and_uncanonicalized_knockout() {
    let mut net = NetCapability::default();
    net.allowed_hosts.push("seam.test".to_string());
    let mut rng = 0x5EA1_2026_0002_0002u64;

    for _ in 0..64 {
        let a = splitmix64(&mut rng) & 0xFFFF_FFFF;
        let b = a ^ 0x1122_3344;
        let rel_a = format!("https://seam.test/pkg/sub/../chunks/m-{a:08x}.js");
        let rel_b = format!("https://seam.test/pkg/sub/../chunks/m-{b:08x}.js");
        assert!(!url_has_path_smuggling(&rel_a));
        let ca = check_egress_url(&rel_a, &net).expect("allowed");
        let cb = check_egress_url(&rel_b, &net).expect("allowed");
        assert_eq!(ca, format!("https://seam.test/pkg/chunks/m-{a:08x}.js"));
        assert_eq!(cb, format!("https://seam.test/pkg/chunks/m-{b:08x}.js"));
        assert_ne!(ca, cb);
        assert_ne!(rel_a, ca);
    }

    for smuggling in [
        "https://seam.test/../../etc/passwd",
        "https://seam.test/pkg/%2e%2e/secret.js",
        "https://seam.test/pkg\\../secret.js",
    ] {
        assert!(url_has_path_smuggling(smuggling));
        assert!(matches!(check_egress_url(smuggling, &net), Err(JsTrap::EgressBlocked(_))));
    }
}

#[test]
fn seam2_event_loop_async_await_microtask_drain_confluence() {
    let mut rng = 0x5EA1_2026_0003_0003u64;
    let run_swapped = |deliver_first: bool, tag: u64| -> String {
        let mut tab = BrowserTab::new(800, 600);
        tab.set_async_fetch_enabled(true);
        tab.set_cooperative_event_loop(true);
        let dyn_url = format!("https://async.test/m/chunk-{tag:08x}.js");
        let dyn_src = format!(r#"export const tag = "T:{tag:08x}";"#);
        let dyn_url_hook = dyn_url.clone();
        let dyn_src_hook = dyn_src.clone();
        if deliver_first {
            tab.set_script_loader(FetchHook(Arc::new(move |u| {
                if u == dyn_url_hook {
                    Ok(dyn_src_hook.clone())
                } else {
                    Err(format!("miss:{u}"))
                }
            })));
        }
        tab.load_page(
            "https://async.test/",
            &format!(
                r#"<!doctype html><html><body><div id="out">init</div><script>
                async function run() {{
                    await Promise.resolve();
                    const m = await import("/m/chunk-{tag:08x}.js");
                    document.getElementById("out").textContent = m.tag;
                }}
                run();
                </script></body></html>"#
            ),
            "",
            JsPolicy::default(),
        )
        .expect("load_page");
        if !deliver_first {
            let _ = tab.settle_universal_frame(4);
            tab.deliver_module_source(&dyn_url, &dyn_src);
        }
        let _ = tab.tick_event_loop(16, 800.0, 600.0, 100_000);
        let _ = tab.settle_universal_frame(8);
        assert_eq!(tab.settle_universal_frame(8), 0);
        assert!(tab.load_page_faults().is_empty());
        eval_string(&mut tab, "document.getElementById('out').textContent")
    };

    let t1 = splitmix64(&mut rng) & 0xFFFF_FFFF;
    let t2 = t1 ^ 0x55AA_55AA;
    let a1 = run_swapped(true, t1);
    let b1 = run_swapped(false, t1);
    let a2 = run_swapped(true, t2);
    assert_eq!(a1, b1);
    assert_eq!(a1, format!("T:{t1:08x}"));
    assert_ne!(a1, a2);
}

#[test]
fn seam3_treescope_webidl_parent_node_mixin_and_proto_wrap() {
    let mut rng = 0x5EA1_2026_0004_0004u64;
    let tag1 = splitmix64(&mut rng) & 0xFFFF_FFFF;
    let tag2 = tag1 ^ 0x1357_2468;

    let run_treescope = |tag: u64| -> String {
        let mut tab = BrowserTab::new(800, 600);
        tab.load_page(
            "https://dom.test/",
            r#"<!doctype html><html><body><div id="host"></div></body></html>"#,
            "",
            JsPolicy::default(),
        )
        .expect("load_page");
        eval_string(
            &mut tab,
            &format!(
                r##"
                const docSel = document.querySelector("#host").id;
                const frag = document.createDocumentFragment();
                const a = document.createElement("span");
                a.setAttribute("id", "frag-a");
                a.textContent = "A:{tag:08x}";
                const b = document.createElement("b");
                b.setAttribute("id", "frag-b");
                b.textContent = "B:{tag:08x}";
                frag.append(b);
                frag.prepend(a);
                const fragSel = frag.querySelector("#frag-a").textContent;
                const fragAll = frag.querySelectorAll("span, b").length;
                const fragById = frag.getElementById("frag-b").textContent;

                const host = document.getElementById("host");
                const sr = host.attachShadow({{ mode: "open" }});
                sr.append(frag);
                const srSel = sr.querySelector("#frag-a").textContent;
                const srAll = sr.querySelectorAll("span, b").length;
                const srById = sr.getElementById("frag-b").textContent;
                const srRepl = document.createElement("em");
                srRepl.setAttribute("id", "sr-em");
                srRepl.textContent = "E:{tag:08x}";
                sr.replaceChildren(srRepl);
                const srAfter = sr.querySelector("#sr-em").textContent;
                const srOldGone = sr.querySelector("#frag-a") === null;
                const missingMeth = typeof sr.__nonexistentMixinMethod;
                [
                    docSel, fragSel, fragAll, fragById,
                    srSel, srAll, srById, srAfter, srOldGone, missingMeth
                ].join("|")
                "##
            ),
        )
    };

    let r1 = run_treescope(tag1);
    let r2 = run_treescope(tag2);
    assert_eq!(
        r1,
        format!(
            concat!(
                "host|A:{t:08x}|2|B:{t:08x}|",
                "A:{t:08x}|2|B:{t:08x}|E:{t:08x}|true|undefined"
            ),
            t = tag1
        )
    );
    assert_ne!(r1, r2);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PageHealth {
    Clean,
    Faulted,
    SilentSwallowHazard,
}

fn count_text_runs(cmds: &[PaintCmd]) -> usize {
    cmds.iter().filter(|c| matches!(c, PaintCmd::TextRun { .. })).count()
}

fn classify_page_health(
    load_faults: usize,
    paint_cmds: &[PaintCmd],
    scripts_executed: usize,
) -> PageHealth {
    if load_faults > 0 {
        PageHealth::Faulted
    } else if scripts_executed > 0 && paint_cmds.len() <= 4 && count_text_runs(paint_cmds) == 0 {
        PageHealth::SilentSwallowHazard
    } else {
        PageHealth::Clean
    }
}

fn fault_only_classify(load_faults: usize) -> PageHealth {
    if load_faults > 0 {
        PageHealth::Faulted
    } else {
        PageHealth::Clean
    }
}

#[test]
fn seam4_silent_swallow_blank_page_hazard_counterfactual() {
    let mut rng = 0x5EA1_2026_0005_0005u64;
    let msg_tag = splitmix64(&mut rng) & 0xFFFF_FFFF;

    // 1. Live silent-swallow blank page: async function throws and swallows error inside catch,
    // leaving 0 load_faults, <= 4 paint_cmds, and 0 TextRun commands.
    let mut blank_tab = BrowserTab::new(1024, 768);
    blank_tab.set_cooperative_event_loop(true);
    let blank_rep = blank_tab
        .load_page(
            "https://blank.test/",
            r#"<!doctype html><html><body><div id="app"></div><script>
            async function hydrate() {
                try {
                    await Promise.resolve();
                    throw new Error("swallowed_mount_error");
                } catch (_err) {
                    // Silent swallow leaves empty DOM
                }
            }
            hydrate();
            </script></body></html>"#,
            "",
            JsPolicy::default(),
        )
        .expect("load blank");
    let _ = blank_tab.settle_universal_frame(8);
    let blank_cmds = &blank_tab.layout().paint_cmds;
    assert_eq!(blank_tab.load_page_faults().len(), 0);
    assert!(blank_rep.scripts_executed > 0);
    assert!(blank_cmds.len() <= 4, "blank paint_cmds={}", blank_cmds.len());
    assert_eq!(count_text_runs(blank_cmds), 0);

    let blank_health = classify_page_health(
        blank_tab.load_page_faults().len(),
        blank_cmds,
        blank_rep.scripts_executed,
    );
    let fault_only = fault_only_classify(blank_tab.load_page_faults().len());
    assert_eq!(blank_health, PageHealth::SilentSwallowHazard);
    assert_eq!(fault_only, PageHealth::Clean);
    assert_ne!(blank_health, fault_only);

    // 2. Live hydrated counterfactual: async hydration renders real text + layout boxes.
    let mut good_tab = BrowserTab::new(1024, 768);
    good_tab.set_cooperative_event_loop(true);
    let good_rep = good_tab
        .load_page(
            "https://good.test/",
            &format!(
                r#"<!doctype html><html><body>
                <main id="app" style="padding:16px;background:#ffffff">
                  <div style="border:1px solid #ccc;padding:8px">Title {msg_tag:08x}</div>
                  <p id="sub" style="padding:8px"></p>
                  <footer style="padding:8px">Ready</footer>
                </main>
                <script>
                async function hydrate() {{
                    await Promise.resolve();
                    document.getElementById("sub").textContent = "Hydrated:{msg_tag:08x}";
                }}
                hydrate();
                </script></body></html>"#
            ),
            "",
            JsPolicy::default(),
        )
        .expect("load good");
    let _ = good_tab.settle_universal_frame(8);
    let good_cmds = &good_tab.layout().paint_cmds;
    assert_eq!(good_tab.load_page_faults().len(), 0);
    assert!(good_cmds.len() > 4, "good paint_cmds={}", good_cmds.len());
    assert!(count_text_runs(good_cmds) > 0);
    let good_health = classify_page_health(
        good_tab.load_page_faults().len(),
        good_cmds,
        good_rep.scripts_executed,
    );
    assert_eq!(good_health, PageHealth::Clean);
    assert_ne!(good_health, blank_health);

    // 3. Paint-command permutation invariance across SplitMix64 shuffles.
    let mut cmds = vec![
        PaintCmd::FillRect {
            rect: RectU32 { x: 0, y: 0, w: 100, h: 40 },
            color: ColorRgba { r: 255, g: 255, b: 255, a: 255 },
            radius: 0,
        },
        PaintCmd::TextRun {
            x: 10,
            y: 20,
            text: format!("Run:{msg_tag:08x}"),
            color: ColorRgba { r: 0, g: 0, b: 0, a: 255 },
            font_size: 16,
            bold: false,
        },
        PaintCmd::StrokeRect {
            rect: RectU32 { x: 0, y: 0, w: 100, h: 40 },
            color: ColorRgba { r: 10, g: 10, b: 10, a: 255 },
            radius: 2,
        },
    ];
    let base_health = classify_page_health(0, &cmds, 1);
    for _ in 0..8 {
        for i in (1..cmds.len()).rev() {
            let j = (splitmix64(&mut rng) as usize) % (i + 1);
            cmds.swap(i, j);
        }
        assert_eq!(classify_page_health(0, &cmds, 1), base_health);
    }
}
