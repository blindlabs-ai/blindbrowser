//! Coupled-seam weak-commutativity, SHA-256 Lean lock, and SplitMix64 counterfactual
//! schedule-permutation laws for BlindBrowser v0.0.2.6 / v0.0.2.7:
//!   1. CanonicalUrl x ModuleGraph seam (`../` canonical quotient vs raw lookup deadlock)
//!   2. EventLoop x AsyncAwait x MicrotaskDrain seam (arrival-swap confluence & fixed-point drain)
//!   3. TreeScope x WebIdlMixin seam (`ParentNode` across Document / DocumentFragment / ShadowRoot)
//!   4. SilentSwallowHazard classification (`load_faults==0 && paint_cmds<=4 && text_runs==0`)
//!   5. Post-Canonical CanonicalHttpUrl specificity (`../_static/` vs SSRF/`%2e%2e` & knockout)
//!   6. Hydration Entropy Collapse (`text_0>=50 && 4*text_f<text_0` vs fault-only gate knockout)
//!   7. Bounded Detached CallFrame stack (`O(1)` native stack & bounded trap vs native overflow)
//!   8. Stratified 4-Phase Event Loop (`Turn -> Microtask -> Timer -> Render` + knockout)
//!   9. Single-Arena Functorial Equivalence (`DomArena` live/detached identity + knockout)

#![forbid(unsafe_code)]

use std::sync::Arc;

use blindbrowser::js_policy::{check_egress_url, url_has_path_smuggling};
use blindbrowser::webapi::webapi_url::canonicalize_http_url;
use blindbrowser::{
    BrowserTab, ColorRgba, FetchHook, JsPolicy, JsTrap, JsVal, NetCapability, PaintCmd, RectU32,
};

pub const BLINDBROWSER_SEAM_CONFLUENCE_SHA256: &str =
    "a2a86e0ee4faed41de324e58f4bf44eb1f31321b6cb5a4672cd833077309a807";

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

    let theorem_count = code_only
        .lines()
        .filter(|line| line.trim_start().starts_with("theorem "))
        .count();
    assert!(
        theorem_count >= 65,
        "expected >= 65 Lean theorems in BlindBrowserSeamConfluence.lean, got {theorem_count}"
    );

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
        "canonical_relative_parent_egress_succeeds",
        "canonical_egress_blocks_raw_smuggling",
        "canonical_egress_blocks_post_canonical_ssrf",
        "canonical_egress_enforces_depth_bound",
        "canonical_egress_preserves_valid_stack",
        "pre_canonical_dotdot_blocks_valid_doc_subpage",
        "hydration_collapse_classified",
        "hydration_preservation_clears_collapse",
        "hydration_collapse_monotone_in_erasure",
        "hydration_collapse_fault_priority",
        "fault_only_gate_misses_error_boundary_erasure",
        "detached_step_preserves_native_stack",
        "detached_run_preserves_o1_native_stack",
        "detached_bounded_depth_never_traps",
        "detached_overflow_traps_cleanly",
        "detached_call_return_roundtrip",
        "native_recursion_exceeds_max_native_frames",
        "nextPhase_four_cycle",
        "drainMicrotaskStep_preserves_timers",
        "drainMicrotaskStep_preserves_cache",
        "microtaskCheckpoint_preserves_timers",
        "microtaskCheckpoint_preserves_cache",
        "microtaskCheckpoint_preserves_nowMs",
        "microtaskCheckpoint_preserves_renderCount",
        "microtaskCheckpoint_bounded_completes",
        "microtaskCheckpoint_runaway_traps_cleanly",
        "processTimerList_preserves_future",
        "processTimerList_false_stays_false",
        "stratified_cycle_preserves_cache_across_await",
        "macrotaskTimer_evicts_cache_at_deadline",
        "premature_timer_drain_during_await_evicts_cache",
        "dispatchArena_functorial_equiv",
        "embedLive_isConnected",
        "embedDetached_not_connected",
        "isConnected_separates_live_from_detached",
        "embedLive_find_parent",
        "embedDetached_find_parent",
        "embedLive_find_child",
        "embedDetached_find_child",
        "dispatch_live_eq_detached_all_non_conn",
        "dispatch_live_eq_detached_url_utils",
        "dispatch_live_eq_detached_selector",
        "dual_repr_diverges_on_detached_url_utils",
        "dual_repr_diverges_on_detached_selector",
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

fn is_blocked_ssrf_host(host: &str) -> bool {
    let lc = host.to_ascii_lowercase();
    lc.is_empty()
        || lc == "127.0.0.1"
        || lc == "localhost"
        || lc == "169.254.169.254"
        || lc == "[::1]"
        || lc == "::1"
}

fn resolve_post_canonical_egress(
    base: &str,
    raw_rel: &str,
    allowed_host: &str,
) -> Result<String, &'static str> {
    let raw_lc = raw_rel.to_ascii_lowercase();
    if raw_rel.bytes().any(|b| b < 0x20 || b == 0x7f)
        || raw_rel.contains('\\')
        || raw_lc.contains("%2e")
        || raw_lc.contains("%5c")
        || raw_lc.contains("%00")
    {
        return Err("raw_smuggling");
    }
    let joined = if raw_rel.starts_with("http://") || raw_rel.starts_with("https://") {
        raw_rel.to_string()
    } else if let Some(slash) = base.rfind('/') {
        let dir = &base[..=slash];
        format!("{dir}{raw_rel}")
    } else {
        return Err("invalid_base");
    };
    let canon = canonicalize_http_url(&joined).ok_or("invalid_scheme_or_url")?;
    let rest = canon
        .strip_prefix("https://")
        .or_else(|| canon.strip_prefix("http://"))
        .ok_or("scheme_denied")?;
    let host_port = rest.split('/').next().unwrap_or("");
    let host = if host_port.starts_with('[') {
        host_port
            .find(']')
            .map(|end| &host_port[..=end])
            .unwrap_or(host_port)
    } else {
        host_port.split(':').next().unwrap_or("")
    };
    if is_blocked_ssrf_host(host) || !host.eq_ignore_ascii_case(allowed_host) {
        return Err("ssrf_or_host_denied");
    }
    let path = rest.find('/').map(|i| &rest[i..]).unwrap_or("/");
    let depth = path.split('/').filter(|s| !s.is_empty()).count();
    if depth > 64 {
        return Err("depth_exceeded");
    }
    Ok(canon)
}

fn pre_canonical_dotdot_knockout(
    base: &str,
    raw_rel: &str,
    allowed_host: &str,
) -> Result<String, &'static str> {
    if raw_rel.split(['/', '\\']).any(|s| s == "..") {
        return Err("pre_canonical_dotdot_blocked");
    }
    resolve_post_canonical_egress(base, raw_rel, allowed_host)
}

#[test]
fn seam5_post_canonical_http_url_specificity_and_precanonical_knockout() {
    let mut rng = 0x5EA5_2027_0001_0001u64;
    let base = "https://docs.python.org/3/library/json.html";
    let mut net = NetCapability::default();
    net.allowed_hosts.push("docs.python.org".to_string());

    for _ in 0..32 {
        let x1 = splitmix64(&mut rng) & 0xFFFF_FFFF;
        let x2 = x1 ^ 0x1A2B_3C4D;
        assert_ne!(x1, x2);

        let rel1 = format!("../_static/app-{x1:08x}.js");
        let rel2 = format!("../_static/app-{x2:08x}.js");

        // Pre-canonical knockout falsely blocks valid relative doc assets, matching
        // `url_has_path_smuggling(raw_rel)` before base resolution.
        assert!(url_has_path_smuggling(&rel1));
        let pre_res = pre_canonical_dotdot_knockout(base, &rel1, "docs.python.org");
        let post_res_1 = resolve_post_canonical_egress(base, &rel1, "docs.python.org");
        let post_res_2 = resolve_post_canonical_egress(base, &rel2, "docs.python.org");
        assert_eq!(pre_res, Err("pre_canonical_dotdot_blocked"));
        assert_eq!(
            post_res_1,
            Ok(format!("https://docs.python.org/3/_static/app-{x1:08x}.js"))
        );
        assert_eq!(
            post_res_2,
            Ok(format!("https://docs.python.org/3/_static/app-{x2:08x}.js"))
        );
        assert_ne!(pre_res, post_res_1);
        assert_ne!(post_res_1, post_res_2);

        // Live blindbrowser canonicalizer + egress gate agrees on resolved relative doc path.
        let resolved_live_1 =
            format!("https://docs.python.org/3/library/../_static/app-{x1:08x}.js");
        let resolved_live_2 =
            format!("https://docs.python.org/3/library/../_static/app-{x2:08x}.js");
        let live_1 = check_egress_url(&resolved_live_1, &net).expect("live post-canonical ok");
        let live_2 = check_egress_url(&resolved_live_2, &net).expect("live post-canonical ok 2");
        assert_eq!(live_1, format!("https://docs.python.org/3/_static/app-{x1:08x}.js"));
        assert_ne!(live_1, live_2);
    }

    // Genuine smuggling & post-canonical SSRF targets remain strictly blocked.
    for (host, bad_rel) in [
        ("docs.python.org", "../%2e%2e/etc/passwd"),
        ("docs.python.org", "..\\_static\\x.js"),
        ("docs.python.org", "../_static/x.js\0"),
        ("127.0.0.1", "http://127.0.0.1/a/../secret"),
        ("169.254.169.254", "http://169.254.169.254/latest/meta-data"),
        ("[::1]", "http://[::1]/a/../admin"),
    ] {
        let blocked = resolve_post_canonical_egress(base, bad_rel, host);
        assert!(blocked.is_err(), "expected {bad_rel} to fail closed");
        assert_ne!(
            blocked,
            resolve_post_canonical_egress(base, "../_static/x.js", "docs.python.org")
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HydrationHealth {
    Healthy,
    Faulted,
    HydrationCollapse,
}

fn classify_hydration(load_faults: usize, text_0: usize, text_f: usize) -> HydrationHealth {
    if load_faults > 0 {
        HydrationHealth::Faulted
    } else if text_0 >= 50 && 4 * text_f < text_0 {
        HydrationHealth::HydrationCollapse
    } else {
        HydrationHealth::Healthy
    }
}

fn fault_only_hydration(load_faults: usize) -> HydrationHealth {
    if load_faults > 0 {
        HydrationHealth::Faulted
    } else {
        HydrationHealth::Healthy
    }
}

#[test]
fn seam6_hydration_entropy_collapse_and_fault_only_knockout() {
    let mut rng = 0x5EA6_2027_0002_0002u64;

    // Witness from Lean negative knockout: ErrorBoundary erasure (888 -> 30, load_faults = 0).
    assert_eq!(fault_only_hydration(0), HydrationHealth::Healthy);
    assert_eq!(classify_hydration(0, 888, 30), HydrationHealth::HydrationCollapse);
    assert_ne!(fault_only_hydration(0), classify_hydration(0, 888, 30));

    for round in 0..6 {
        let x1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
        let x2 = x1 ^ 0x4E4E_2727;
        assert_ne!(x1, x2);

        let build_ssr_rows = |tag: u64| -> String {
            let mut rows = String::new();
            for idx in 0..56 {
                rows.push_str(&format!("<p>Item-{idx}-{tag:08x}</p>"));
            }
            rows
        };

        let run_hydration =
            |erase_in_boundary: bool, tag: u64| -> (usize, usize, usize, Vec<PaintCmd>) {
            let mut tab = BrowserTab::new(1280, 720);
            tab.set_async_fetch_enabled(true);
            tab.set_cooperative_event_loop(true);
            let ssr_rows = build_ssr_rows(tag);
            let script_body = if erase_in_boundary {
                "setTimeout(function() { try { throw new Error('hydration_boom'); } \
                 catch (_e) { document.getElementById('root').innerHTML = \
                 '<p>Unable to load page.</p>'; } }, 0);"
            } else {
                "setTimeout(function() { const p = document.createElement('p'); \
                 p.textContent = 'Hydrated-ok'; \
                 document.getElementById('root').appendChild(p); }, 0);"
            };
            let html = format!(
                "<!doctype html><html><body><div id=\"root\">{ssr_rows}</div>\
                 <script>{script_body}</script></body></html>"
            );
            tab.load_page("https://hydrate.test/repo", &html, "", JsPolicy::browser_default())
                .expect("load ssr");
            let text_0 = count_text_runs(&tab.layout().paint_cmds);
            for tick in 1..=4u64 {
                let _ = tab.tick_event_loop(tick * 16, 1280.0, 720.0, 200_000);
                let _ = tab.settle_universal_frame(4);
            }
            let text_f = count_text_runs(&tab.layout().paint_cmds);
            let faults = tab.load_page_faults().len();
            (faults, text_0, text_f, tab.layout().paint_cmds.clone())
        };

        let (faults_col, t0_col, tf_col, cmds_col) = run_hydration(true, x1);
        assert_eq!(faults_col, 0, "round {round}: ErrorBoundary keeps load_faults=0");
        assert!(t0_col >= 50, "round {round}: expected SSR text_0>=50, got {t0_col}");
        assert!(4 * tf_col < t0_col, "round {round}: expected collapse tf={tf_col}, t0={t0_col}");

        let collapse_health = classify_hydration(faults_col, t0_col, tf_col);
        let fault_only = fault_only_hydration(faults_col);
        assert_eq!(collapse_health, HydrationHealth::HydrationCollapse);
        assert_eq!(fault_only, HydrationHealth::Healthy);
        assert_ne!(collapse_health, fault_only);

        let (faults_ok1, t0_ok1, tf_ok1, cmds_ok1) = run_hydration(false, x1);
        let (faults_ok2, t0_ok2, tf_ok2, cmds_ok2) = run_hydration(false, x2);
        let ok_health_1 = classify_hydration(faults_ok1, t0_ok1, tf_ok1);
        let ok_health_2 = classify_hydration(faults_ok2, t0_ok2, tf_ok2);
        assert_eq!(ok_health_1, HydrationHealth::Healthy);
        assert_eq!(ok_health_2, HydrationHealth::Healthy);
        assert!(tf_ok1 > t0_ok1);
        assert_ne!(ok_health_1, collapse_health);
        assert_ne!(cmds_ok1, cmds_col);
        assert_ne!(cmds_ok1, cmds_ok2);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DetachedVmModel {
    heap_frames: Vec<usize>,
    native_stack_height: usize,
    max_depth: usize,
    trapped: bool,
}

impl DetachedVmModel {
    fn new(max_depth: usize) -> Self {
        Self { heap_frames: Vec::new(), native_stack_height: 1, max_depth, trapped: false }
    }

    fn push_call(&mut self, frame_id: usize) {
        if self.trapped {
            return;
        }
        if self.heap_frames.len() + 1 > self.max_depth {
            self.trapped = true;
        } else {
            self.heap_frames.push(frame_id);
        }
    }

    fn pop_return(&mut self) {
        if !self.trapped {
            let _ = self.heap_frames.pop();
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct NativeRecModel {
    native_stack_height: usize,
    max_native_frames: usize,
    overflowed: bool,
}

impl NativeRecModel {
    fn new(max_native_frames: usize) -> Self {
        Self { native_stack_height: 1, max_native_frames, overflowed: false }
    }

    fn push_call(&mut self) {
        self.native_stack_height += 1;
        if self.native_stack_height > self.max_native_frames {
            self.overflowed = true;
        }
    }
}

#[test]
fn seam7_bounded_detached_callframe_stack_and_native_knockout() {
    let mut rng = 0x5EA7_2027_0003_0003u64;

    // 1. Detached CallFrame stack model vs native recursion knockout across SplitMix64 depths.
    for _ in 0..16 {
        let d1 = 1025 + ((splitmix64(&mut rng) as usize) % 2048);
        let mut d2 = 1025 + ((splitmix64(&mut rng) as usize) % 2048);
        if d2 == d1 {
            d2 += 1;
        }
        assert_ne!(d1, d2);

        let mut vm1 = DetachedVmModel::new(4096);
        let mut vm2 = DetachedVmModel::new(4096);
        let mut native = NativeRecModel::new(512);
        for fid in 0..d1 {
            vm1.push_call(fid);
            native.push_call();
        }
        for fid in 0..d2 {
            vm2.push_call(fid);
        }
        assert!(!vm1.trapped);
        assert!(!vm2.trapped);
        assert_eq!(vm1.heap_frames.len(), d1);
        assert_eq!(vm2.heap_frames.len(), d2);
        assert_ne!(vm1.heap_frames.len(), vm2.heap_frames.len());
        assert_eq!(vm1.native_stack_height, 1);
        assert!(native.overflowed);
        assert_ne!(vm1.trapped, native.overflowed);

        for _ in 0..d1 {
            vm1.pop_return();
        }
        assert!(!vm1.trapped);
        assert!(vm1.heap_frames.is_empty());
        assert_eq!(vm1.native_stack_height, 1);

        let mut vm_over = DetachedVmModel::new(4096);
        for fid in 0..5000 {
            vm_over.push_call(fid);
        }
        assert!(vm_over.trapped);
        assert_eq!(vm_over.heap_frames.len(), 4096);
        assert_eq!(vm_over.native_stack_height, 1);
        assert_ne!(vm_over.trapped, vm1.trapped);
    }

    // 2. Live BrowserTab recursion counterfactual: bounded depth succeeds with distinct outputs,
    // while depth=5000 traps deterministically with CallDepthExceeded.
    let run_live_depth = |depth: usize, seed: u64, policy: JsPolicy| -> Result<String, JsTrap> {
        let mut tab = BrowserTab::new(640, 480);
        let html = format!(
            "<!doctype html><html><body><script>\
             function rec(n, acc) {{ return n <= 0 ? acc : rec(n - 1, acc + 1); }}\
             window.__out = String(rec({depth}, {seed}));\
             </script></body></html>"
        );
        tab.load_page("https://vm-depth.test/", &html, "", policy)
            .expect("load depth page");
        let faults = tab.load_page_faults();
        if let Some(first_fault) = faults.first() {
            if first_fault.error.contains("CallDepthExceeded") {
                return Err(JsTrap::CallDepthExceeded);
            }
        }
        Ok(eval_string(&mut tab, "window.__out"))
    };

    let s1 = splitmix64(&mut rng) & 0xFFFF;
    let s2 = s1 ^ 0x05A5;
    assert_ne!(s1, s2);
    let ok1 = run_live_depth(48, s1, JsPolicy::default()).expect("bounded depth 48 ok");
    let ok2 = run_live_depth(48, s2, JsPolicy::default()).expect("bounded depth 48 ok 2");
    assert_eq!(ok1, (48 + s1).to_string());
    assert_eq!(ok2, (48 + s2).to_string());
    assert_ne!(ok1, ok2);

    let overflow = run_live_depth(5000, s1, JsPolicy::browser_default());
    assert_eq!(overflow, Err(JsTrap::CallDepthExceeded));
    assert_ne!(overflow, Ok(ok1));
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum EventLoopPhase {
    Turn,
    MicrotaskCheckpoint,
    MacrotaskTimer,
    Render,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct TimerModel {
    timer_id: u64,
    due_ms: u64,
    evicts_cache: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct StratifiedLoopModel {
    phase: EventLoopPhase,
    now_ms: u64,
    hydrated_cache: Option<u64>,
    notify_count: usize,
    microtasks: usize,
    microtask_trapped: bool,
    timers: Vec<TimerModel>,
    render_count: usize,
}

impl StratifiedLoopModel {
    fn new(now_ms: u64) -> Self {
        Self {
            phase: EventLoopPhase::Turn,
            now_ms,
            hydrated_cache: None,
            notify_count: 0,
            microtasks: 0,
            microtask_trapped: false,
            timers: Vec::new(),
            render_count: 0,
        }
    }

    fn turn_hydrate_and_await(&mut self, cache_tag: u64, gc_delay_ms: u64, extra_micros: usize) {
        self.hydrated_cache = Some(cache_tag);
        self.timers.push(TimerModel {
            timer_id: cache_tag,
            due_ms: self.now_ms + gc_delay_ms,
            evicts_cache: true,
        });
        self.microtasks += 1 + extra_micros;
        self.phase = EventLoopPhase::MicrotaskCheckpoint;
    }

    fn run_microtask_checkpoint(&mut self, guard: usize) {
        let mut rem = guard;
        while self.microtasks > 0 {
            if rem == 0 {
                self.microtask_trapped = true;
                self.microtasks = 0;
                break;
            }
            rem -= 1;
            self.microtasks -= 1;
            self.notify_count += 1;
        }
        self.phase = EventLoopPhase::MacrotaskTimer;
    }

    fn step_macrotask_timer(&mut self) {
        let now = self.now_ms;
        let mut kept = Vec::new();
        for t in self.timers.drain(..) {
            if t.due_ms <= now {
                if t.evicts_cache {
                    self.hydrated_cache = None;
                }
            } else {
                kept.push(t);
            }
        }
        self.timers = kept;
        self.phase = EventLoopPhase::Render;
    }

    fn step_render(&mut self) {
        self.render_count += 1;
        self.phase = EventLoopPhase::Turn;
    }

    fn run_stratified_cycle(&mut self, guard: usize) {
        self.run_microtask_checkpoint(guard);
        self.step_macrotask_timer();
        self.step_render();
    }

    fn premature_await_drain(&mut self, guard: usize) {
        self.run_microtask_checkpoint(guard);
        for t in self.timers.drain(..) {
            if t.evicts_cache {
                self.hydrated_cache = None;
            }
        }
    }
}

#[test]
fn seam8_stratified_four_phase_event_loop_and_premature_knockout() {
    let mut rng = 0x5EA8_2028_0001_0001u64;

    // 1. Stratified 4-phase model counterfactuals across 16 SplitMix64 seeds.
    for _ in 0..16 {
        let x1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
        let x2 = x1 ^ 0x3C3C_5A5A;
        assert_ne!(x1, x2);

        let mut s1 = StratifiedLoopModel::new(0);
        s1.turn_hydrate_and_await(x1, 300_000, 3);
        s1.run_stratified_cycle(1024);

        let mut s2 = StratifiedLoopModel::new(0);
        s2.turn_hydrate_and_await(x2, 300_000, 3);
        s2.run_stratified_cycle(1024);

        assert_eq!(s1.hydrated_cache, Some(x1));
        assert_eq!(s2.hydrated_cache, Some(x2));
        assert_ne!(s1.hydrated_cache, s2.hydrated_cache);
        assert_eq!(s1.timers.len(), 1);
        assert_eq!(s1.notify_count, 4);
        assert_eq!(s1.microtasks, 0);
        assert!(!s1.microtask_trapped);
        assert_eq!(s1.render_count, 1);
        assert_eq!(s1.phase, EventLoopPhase::Turn);

        // Constructive knockout: premature timer drain during await evicts cache synchronously.
        let mut ko = StratifiedLoopModel::new(0);
        ko.turn_hydrate_and_await(x1, 300_000, 3);
        ko.premature_await_drain(1024);
        assert_eq!(ko.hydrated_cache, None);
        assert!(ko.timers.is_empty());
        assert_ne!(ko.hydrated_cache, s1.hydrated_cache);

        // Deadline advance (>= 300_000ms) evicts cache cleanly in MacrotaskTimer phase.
        s1.now_ms = 300_000;
        s1.step_macrotask_timer();
        assert_eq!(s1.hydrated_cache, None);
        assert!(s1.timers.is_empty());

        // Bounded microtask checkpoint traps cleanly on runaway queue (> guard).
        let mut runaway = StratifiedLoopModel::new(0);
        runaway.turn_hydrate_and_await(x1, 300_000, 2000);
        runaway.run_microtask_checkpoint(1024);
        assert_eq!(runaway.microtasks, 0);
        assert!(runaway.microtask_trapped);
        assert_eq!(runaway.hydrated_cache, Some(x1));
    }

    // 2. Live BrowserTab counterfactual: cooperative 4-phase loop preserves 300s cache across
    // notify -> await, whereas non-cooperative premature drain evicts it synchronously.
    let run_live_cache_probe = |cooperative: bool, tag: u64| -> (String, String) {
        let mut tab = BrowserTab::new(800, 600);
        tab.set_cooperative_event_loop(cooperative);
        let html = format!(
            r#"<!doctype html><html><body><script>
            window.__qCache = "CACHE:{tag:08x}";
            setTimeout(function() {{ window.__qCache = null; }}, 300000);
            async function notify() {{
                await Promise.resolve();
                window.__seenAfterAwait = window.__qCache === null ? "EVICTED" : window.__qCache;
            }}
            notify();
            </script></body></html>"#
        );
        tab.load_page("https://loop.test/", &html, "", JsPolicy::default())
            .expect("load loop page");
        if cooperative {
            let _ = tab.tick_event_loop(16, 800.0, 600.0, 100_000);
            let _ = tab.settle_universal_frame(4);
        }
        let seen = eval_string(&mut tab, "window.__seenAfterAwait");
        let after = eval_string(
            &mut tab,
            "window.__qCache === null ? 'EVICTED' : window.__qCache",
        );
        (seen, after)
    };

    let t1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    let t2 = t1 ^ 0x6A6A_1919;
    assert_ne!(t1, t2);
    let coop_1 = run_live_cache_probe(true, t1);
    let coop_2 = run_live_cache_probe(true, t2);
    let ko_live = run_live_cache_probe(false, t1);
    assert_eq!(coop_1, (format!("CACHE:{t1:08x}"), format!("CACHE:{t1:08x}")));
    assert_eq!(coop_2, (format!("CACHE:{t2:08x}"), format!("CACHE:{t2:08x}")));
    assert_ne!(coop_1, coop_2);
    assert_eq!(ko_live.1, "EVICTED");
    assert_ne!(ko_live, coop_1);
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ArenaNodeModel {
    doc_id: u64,
    node_id: u64,
    tag: String,
    id_attr: String,
    parent: Option<u64>,
    children: Vec<u64>,
    href_path: String,
}

#[derive(Clone, Debug)]
struct DomArenaModel {
    root_doc_id: u64,
    root_node_id: u64,
    nodes: Vec<ArenaNodeModel>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ArenaOp {
    TagName,
    GetAttributeId,
    ChildCount,
    QueryByTag(String),
    QueryById(String),
    UrlPathname,
    AppendChildTag(String),
    IsConnected,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum ArenaResult {
    Str(String),
    Nat(usize),
    Bool(bool),
    Matched(Option<(String, String)>),
    Missing,
}

impl DomArenaModel {
    fn find(&self, doc_id: u64, node_id: u64) -> Option<&ArenaNodeModel> {
        self.nodes
            .iter()
            .find(|n| n.doc_id == doc_id && n.node_id == node_id)
    }

    fn is_connected(&self, doc_id: u64, node_id: u64) -> bool {
        if doc_id != self.root_doc_id {
            return false;
        }
        let mut cur = node_id;
        for _ in 0..=self.nodes.len() {
            if cur == self.root_node_id {
                return true;
            }
            match self.find(doc_id, cur).and_then(|n| n.parent) {
                Some(p) => cur = p,
                None => return false,
            }
        }
        false
    }

    fn dispatch(&self, doc_id: u64, node_id: u64, op: &ArenaOp) -> ArenaResult {
        if matches!(op, ArenaOp::IsConnected) {
            return ArenaResult::Bool(self.is_connected(doc_id, node_id));
        }
        let Some(node) = self.find(doc_id, node_id) else {
            return ArenaResult::Missing;
        };
        match op {
            ArenaOp::TagName => ArenaResult::Str(node.tag.clone()),
            ArenaOp::GetAttributeId => ArenaResult::Str(node.id_attr.clone()),
            ArenaOp::ChildCount => ArenaResult::Nat(node.children.len()),
            ArenaOp::QueryByTag(qt) => ArenaResult::Matched(
                node.children
                    .iter()
                    .filter_map(|&cid| self.find(doc_id, cid))
                    .find(|c| c.tag == *qt)
                    .map(|c| (c.tag.clone(), c.id_attr.clone())),
            ),
            ArenaOp::QueryById(qi) => ArenaResult::Matched(
                node.children
                    .iter()
                    .filter_map(|&cid| self.find(doc_id, cid))
                    .find(|c| c.id_attr == *qi)
                    .map(|c| (c.tag.clone(), c.id_attr.clone())),
            ),
            ArenaOp::UrlPathname => ArenaResult::Str(node.href_path.clone()),
            ArenaOp::AppendChildTag(ct) => {
                if ct.is_empty() {
                    ArenaResult::Nat(node.children.len())
                } else {
                    ArenaResult::Nat(node.children.len() + 1)
                }
            }
            ArenaOp::IsConnected => unreachable!(),
        }
    }
}

fn build_arena_pair(
    det_doc_id: u64,
    tag_seed: u64,
) -> (DomArenaModel, (u64, u64), (u64, u64), String, String) {
    let parent_id = format!("nav-{tag_seed:08x}");
    let child_id = format!("badge-{tag_seed:08x}");
    let href_path = format!("/docs/{tag_seed:08x}");
    let arena = DomArenaModel {
        root_doc_id: 0,
        root_node_id: 0,
        nodes: vec![
            ArenaNodeModel {
                doc_id: 0,
                node_id: 0,
                tag: "#document".to_string(),
                id_attr: String::new(),
                parent: None,
                children: vec![1],
                href_path: String::new(),
            },
            ArenaNodeModel {
                doc_id: 0,
                node_id: 1,
                tag: "A".to_string(),
                id_attr: parent_id.clone(),
                parent: Some(0),
                children: vec![2],
                href_path: href_path.clone(),
            },
            ArenaNodeModel {
                doc_id: 0,
                node_id: 2,
                tag: "SPAN".to_string(),
                id_attr: child_id.clone(),
                parent: Some(1),
                children: Vec::new(),
                href_path: String::new(),
            },
            ArenaNodeModel {
                doc_id: det_doc_id,
                node_id: 10,
                tag: "A".to_string(),
                id_attr: parent_id,
                parent: None,
                children: vec![20],
                href_path,
            },
            ArenaNodeModel {
                doc_id: det_doc_id,
                node_id: 20,
                tag: "SPAN".to_string(),
                id_attr: child_id.clone(),
                parent: Some(10),
                children: Vec::new(),
                href_path: String::new(),
            },
        ],
    };
    (arena, (0, 1), (det_doc_id, 10), child_id, format!("SPAN"))
}

fn dual_repr_obj_id_knockout(
    arena: &DomArenaModel,
    doc_id: u64,
    node_id: u64,
    op: &ArenaOp,
) -> ArenaResult {
    match op {
        ArenaOp::UrlPathname | ArenaOp::QueryById(_) => ArenaResult::Missing,
        _ => arena.dispatch(doc_id, node_id, op),
    }
}

#[test]
fn seam9_single_arena_functorial_equivalence_and_dual_repr_knockout() {
    let mut rng = 0x5EA9_2028_0002_0002u64;

    // 1. Unified DomArena functorial equivalence across SplitMix64 seeds and detached DocIds.
    for round in 0..16 {
        let x1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
        let x2 = x1 ^ 0x7171_2929;
        assert_ne!(x1, x2);
        let det_doc_id = if (round & 1) == 0 { 0 } else { (round as u64) + 1 };

        let (arena1, live1, det1, child_id1, child_tag) = build_arena_pair(det_doc_id, x1);
        let (arena2, live2, det2, child_id2, _) = build_arena_pair(det_doc_id, x2);

        let ops = [
            ArenaOp::TagName,
            ArenaOp::GetAttributeId,
            ArenaOp::ChildCount,
            ArenaOp::QueryByTag(child_tag),
            ArenaOp::QueryById(child_id1.clone()),
            ArenaOp::UrlPathname,
            ArenaOp::AppendChildTag("EM".to_string()),
        ];

        for op in &ops {
            let l_res = arena1.dispatch(live1.0, live1.1, op);
            let d_res = arena1.dispatch(det1.0, det1.1, op);
            assert_eq!(l_res, d_res, "live vs detached diverged on {op:?}");
        }

        // Counterfactual sensitivity: distinct seeds produce distinct id/pathname results.
        assert_eq!(
            arena2.dispatch(live2.0, live2.1, &ArenaOp::UrlPathname),
            arena2.dispatch(det2.0, det2.1, &ArenaOp::UrlPathname)
        );
        assert_ne!(
            arena1.dispatch(det1.0, det1.1, &ArenaOp::UrlPathname),
            arena2.dispatch(det2.0, det2.1, &ArenaOp::UrlPathname)
        );
        assert_ne!(
            arena1.dispatch(det1.0, det1.1, &ArenaOp::GetAttributeId),
            arena2.dispatch(det2.0, det2.1, &ArenaOp::GetAttributeId)
        );
        assert_ne!(child_id1, child_id2);

        // isConnected is the sole connectivity separator between live and detached handles.
        assert_eq!(
            arena1.dispatch(live1.0, live1.1, &ArenaOp::IsConnected),
            ArenaResult::Bool(true)
        );
        assert_eq!(
            arena1.dispatch(det1.0, det1.1, &ArenaOp::IsConnected),
            ArenaResult::Bool(false)
        );
        assert_ne!(
            arena1.dispatch(live1.0, live1.1, &ArenaOp::IsConnected),
            arena1.dispatch(det1.0, det1.1, &ArenaOp::IsConnected)
        );

        // Constructive knockout: dual ObjId dispatch drops URLUtils and ID selector lookups.
        let ko_url = dual_repr_obj_id_knockout(&arena1, det1.0, det1.1, &ArenaOp::UrlPathname);
        let ok_url = arena1.dispatch(det1.0, det1.1, &ArenaOp::UrlPathname);
        assert_eq!(ko_url, ArenaResult::Missing);
        assert_ne!(ko_url, ok_url);

        let ko_sel = dual_repr_obj_id_knockout(
            &arena1,
            det1.0,
            det1.1,
            &ArenaOp::QueryById(child_id1),
        );
        let ok_sel = arena1.dispatch(
            det1.0,
            det1.1,
            &ArenaOp::QueryById(format!("badge-{x1:08x}")),
        );
        assert_eq!(ko_sel, ArenaResult::Missing);
        assert_ne!(ko_sel, ok_sel);
    }

    // 2. Live BrowserTab counterfactual verifying live vs detached anchor + selector identity.
    let run_live_vs_detached = |tag: u64| -> (String, String, String, String) {
        let mut tab = BrowserTab::new(800, 600);
        tab.load_page(
            "https://arena.test/",
            r#"<!doctype html><html><body><div id="mount"></div></body></html>"#,
            "",
            JsPolicy::default(),
        )
        .expect("load arena page");
        let out = eval_string(
            &mut tab,
            &format!(
                r##"
                const a = document.createElement("a");
                a.setAttribute("id", "link-{tag:08x}");
                a.href = "https://arena.test/docs/{tag:08x}";
                const sp = document.createElement("span");
                sp.setAttribute("id", "badge-{tag:08x}");
                sp.textContent = "T:{tag:08x}";
                a.appendChild(sp);
                const detSnap = [
                    a.tagName,
                    a.getAttribute("id"),
                    a.pathname,
                    a.querySelector("#badge-{tag:08x}").textContent
                ].join("|");
                const detConn = String(a.isConnected);
                document.getElementById("mount").appendChild(a);
                const liveSnap = [
                    a.tagName,
                    a.getAttribute("id"),
                    a.pathname,
                    a.querySelector("#badge-{tag:08x}").textContent
                ].join("|");
                const liveConn = String(a.isConnected);
                [detSnap, detConn, liveSnap, liveConn].join("::")
                "##
            ),
        );
        let parts: Vec<&str> = out.split("::").collect();
        assert_eq!(parts.len(), 4);
        (
            parts[0].to_string(),
            parts[1].to_string(),
            parts[2].to_string(),
            parts[3].to_string(),
        )
    };

    let s1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    let s2 = s1 ^ 0x4B4B_8D8D;
    assert_ne!(s1, s2);
    let (det1, det_conn1, live1, live_conn1) = run_live_vs_detached(s1);
    let (det2, det_conn2, live2, live_conn2) = run_live_vs_detached(s2);
    assert_eq!(det1, live1);
    assert_eq!(det2, live2);
    assert_eq!(det_conn1, "false");
    assert_eq!(live_conn1, "true");
    assert_eq!(det_conn2, "false");
    assert_eq!(live_conn2, "true");
    assert_ne!(det_conn1, live_conn1);
    assert_ne!(live1, live2);
}
