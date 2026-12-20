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
//!  10. Primordial-Only Prototype Pollution Guard (`isPrimordial` + non-autoimmune + knockouts)
//!  11. Re-Entrant Guest+Host Bisimulation, Host-Trace Replay, Uncatchable Trap & Knockouts
//!  12. Declarative WebIDL DAG Acyclicity, [Reflect] Lens Laws & Primordial Isolation
//!  13. WHATWG Entity Prefix-Trie Longest-Match, WebIDL Non-Node Brand Safety & Arity/Coercion

#![forbid(unsafe_code)]

use std::sync::Arc;

use blindbrowser::html5_entities::{decode_html_entities, decode_html_entities_in_attr};
use blindbrowser::js_policy::{check_egress_url, url_has_path_smuggling};
use blindbrowser::webapi::webapi_url::canonicalize_http_url;
use blindbrowser::webapi::webidl_coerce::{
    dom_string_to_usv, f64_to_webidl_long, f64_to_webidl_ulong,
};
use blindbrowser::webapi::webidl_table::{dag_inherits, dag_is_acyclic};
use blindbrowser::{
    BrowserTab, ColorRgba, FetchHook, JsPolicy, JsTrap, JsVal, NetCapability, PaintCmd, RectU32,
};

pub const BLINDBROWSER_SEAM_CONFLUENCE_SHA256: &str =
    "5df9724d5d5708567add1cbdefe20dc402aca7a9972f56be72caa962fa68a10a";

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
        theorem_count >= 131,
        "expected >= 131 Lean theorems in BlindBrowserSeamConfluence.lean, got {theorem_count}"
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
        "writeProp_primordial_traps",
        "writeProp_ok_preserves_primordials",
        "stepWrite_preserves_primordials",
        "applyWriteSeq_preserves_primordials",
        "writeProp_non_primordial_succeeds",
        "writeProp_non_primordial_commutes_primordial_read",
        "writeProp_user_dunder_proto_and_ctor_succeed",
        "unguarded_write_breaks_primordial_immutability",
        "key_blacklist_falsely_blocks_user_proto_and_ctor",
        "key_blacklist_leaks_primordial_non_forbidden_key",
        "stepLive_trapped_absorbing",
        "runLive_trapped_absorbing",
        "host_trap_absorbing_no_fallthrough",
        "throwCatchable_unwinds_to_handler",
        "host_ret_branch_steering",
        "reentrant_host_replay_bisim_aux",
        "reentrant_host_replay_bisim",
        "host_ret_branch_steering_witness",
        "reentrant_callback_executes_listener_and_returns",
        "domWriteFn_commutes_disjoint",
        "domWriteFn_read_disjoint",
        "commuting_host_read_write_confluence",
        "dropped_host_ret_breaks_replay_bisim",
        "trap_fallthrough_breaks_dom_preservation",
        "oob_cap_dispatch_breaks_safety",
        "webidl_dag_walk_terminates_ge",
        "webidl_dag_walk_terminates",
        "webidl_reflect_string_put_get",
        "webidl_reflect_string_put_put",
        "webidl_reflect_bool_put_get",
        "webidl_reflect_bool_remove_false",
        "webidl_reflect_long_put_get",
        "webidl_reflect_long_put_put",
        "webidl_reflect_disjoint_attr_commutes",
        "webidl_reflect_disjoint_elem_commutes",
        "webidl_reflect_disjoint_attr_read_invariant",
        "webidl_reflect_disjoint_elem_read_invariant",
        "webidl_install_preserves_primordials",
        "webidl_constant_immutable_lookup",
        "walkAncestors_cycle_invariant",
        "cyclic_webidl_parent_breaks_rank",
        "broken_bool_reflect_leaves_attr_on_false",
        "installing_webidl_on_primordial_breaks_isolation",
        "longestMatchAux_mono",
        "longestMatchAux_prefix_ge",
        "longestMatchAux_sound",
        "entity_trie_longest_match_deterministic",
        "entity_trie_non_entity_identity",
        "entity_trie_prefers_longer_prefix",
        "nonNodeParentOf_rank_decreases",
        "webidl_brand_check_reflexive",
        "webidl_brand_check_subtype_accepts",
        "webidl_brand_check_unrelated_traps",
        "webidl_non_node_dispatch_commutes_disjoint",
        "webidl_arity_guard_rejects_underflow",
        "webidl_arity_guard_accepts_sufficient",
        "webidl_coercion_wrapper_preserves_primordials",
        "first_match_trie_breaks_longest_match",
        "exact_only_brand_breaks_subtype_dispatch",
        "unchecked_brand_allows_cross_interface_confusion",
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

#[derive(Clone, Debug, PartialEq, Eq)]
struct CapHeapModel {
    primordial_limit: u32,
    props: std::collections::BTreeMap<(u32, String), u64>,
}

impl CapHeapModel {
    fn new(primordial_limit: u32) -> Self {
        Self {
            primordial_limit,
            props: std::collections::BTreeMap::new(),
        }
    }

    fn is_primordial(&self, obj_id: u32) -> bool {
        obj_id < self.primordial_limit
    }

    fn write_prop(&mut self, obj_id: u32, key: &str, val: u64) -> Result<(), JsTrap> {
        if self.is_primordial(obj_id) {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        self.props.insert((obj_id, key.to_string()), val);
        Ok(())
    }

    fn unguarded_write_prop(&mut self, obj_id: u32, key: &str, val: u64) -> Result<(), JsTrap> {
        self.props.insert((obj_id, key.to_string()), val);
        Ok(())
    }

    fn key_blacklist_write_prop(
        &mut self,
        obj_id: u32,
        key: &str,
        val: u64,
    ) -> Result<(), JsTrap> {
        if matches!(key, "__proto__" | "prototype" | "constructor") {
            return Err(JsTrap::PrototypePollutionBlocked);
        }
        self.props.insert((obj_id, key.to_string()), val);
        Ok(())
    }
}

#[test]
fn seam10_primordial_only_guard_and_non_autoimmune_knockout() {
    let mut rng = 0x5EA1_0029_CAFE_BABEu64;
    let prim_keys = ["__proto__", "constructor", "prototype", "toString", "then"];

    // 1. Inductive primordial immutability + non-autoimmune user object tolerance.
    for round in 0..16 {
        let mut heap = CapHeapModel::new(8);
        let init_tag = splitmix64(&mut rng);
        let prim_snap_before = heap.props.clone();

        for step in 0..32 {
            let r = splitmix64(&mut rng);
            let obj_id = ((r >> 32) as u32) % 16;
            let key = prim_keys[(r as usize) % prim_keys.len()];
            let val = init_tag ^ (step as u64).wrapping_mul(0x9E37_79B9);
            let res = heap.write_prop(obj_id, key, val);
            if obj_id < 8 {
                assert_eq!(res, Err(JsTrap::PrototypePollutionBlocked));
            } else {
                assert_eq!(res, Ok(()));
                assert_eq!(heap.props.get(&(obj_id, key.to_string())), Some(&val));
            }
        }

        // Primordial objects never acquire any mutated slots across arbitrary sequences.
        for (&(oid, _), _) in &heap.props {
            assert!(!heap.is_primordial(oid), "primordial {oid} mutated in round {round}");
        }
        assert!(prim_snap_before.is_empty());

        // Counterfactual sensitivity on non-primordial user objects (including __proto__).
        let v1 = splitmix64(&mut rng);
        let v2 = v1 ^ 0xA5A5_5A5A_1122_3344;
        assert_ne!(v1, v2);
        let mut h1 = CapHeapModel::new(8);
        let mut h2 = CapHeapModel::new(8);
        assert_eq!(h1.write_prop(10, "__proto__", v1), Ok(()));
        assert_eq!(h2.write_prop(10, "__proto__", v2), Ok(()));
        assert_ne!(
            h1.props.get(&(10, "__proto__".to_string())),
            h2.props.get(&(10, "__proto__".to_string()))
        );
        assert_eq!(h1.write_prop(11, "constructor", v1), Ok(()));

        // Paired Negative Knockout A: unguarded write breaks primordial immutability.
        let mut ko_unguarded = CapHeapModel::new(8);
        assert_eq!(ko_unguarded.unguarded_write_prop(0, "__proto__", v1), Ok(()));
        assert_eq!(ko_unguarded.props.get(&(0, "__proto__".to_string())), Some(&v1));

        // Paired Negative Knockout B: key-blacklist blocks user __proto__/constructor
        // AND leaks non-forbidden primordial mutations (e.g., toString).
        let mut ko_blacklist = CapHeapModel::new(8);
        assert_eq!(
            ko_blacklist.key_blacklist_write_prop(10, "__proto__", v1),
            Err(JsTrap::PrototypePollutionBlocked)
        );
        assert_eq!(
            ko_blacklist.key_blacklist_write_prop(10, "constructor", v1),
            Err(JsTrap::PrototypePollutionBlocked)
        );
        assert_eq!(ko_blacklist.key_blacklist_write_prop(0, "toString", v1), Ok(()));
        assert_eq!(ko_blacklist.props.get(&(0, "toString".to_string())), Some(&v1));
    }

    // 2. Live BrowserTab primordial immutability vs non-primordial user class prototype.
    let mut tab = BrowserTab::new(640, 480);
    tab.load_page(
        "https://guard.test/",
        "<!doctype html><html><body></body></html>",
        "",
        JsPolicy::default(),
    )
    .expect("load guard page");

    for atk in [
        "Object.prototype.polluted = 1;",
        "Array.prototype.polluted = 2;",
        "String.prototype.toHex = function(){ return 'x'; };",
        "Function.prototype.polluted = 3;",
    ] {
        let res = tab.eval_zerojs(atk);
        assert_eq!(
            res,
            Err(JsTrap::PrototypePollutionBlocked),
            "primordial attack must trap: {atk}"
        );
    }

    let x1 = (splitmix64(&mut rng) & 0xFFFF) | 1;
    let x2 = x1 ^ 0x1357;
    assert_ne!(x1, x2);
    let mut user_js = |n: u64| -> JsVal {
        tab.eval_zerojs(&format!(
            "class Box {{ getTag() {{ return {n}; }} }} \
             Box.prototype.customTag = {n} + 7; \
             new Box().customTag;"
        ))
        .expect("non-primordial class prototype write must succeed")
    };
    let u1 = user_js(x1);
    let u2 = user_js(x2);
    assert_eq!(u1, JsVal::Num((x1 + 7) as f64));
    assert_eq!(u2, JsVal::Num((x2 + 7) as f64));
    assert_ne!(u1, u2);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HostFrame {
    CallRet(usize),
    CatchHandler(usize),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct HostReplyModel {
    ret_val: u64,
    mut_node: u32,
    mut_val: u64,
    fire_listener: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HostInstr {
    SetReg { dst: usize, val: u64 },
    DomRead { node: u32, dst: usize },
    DomWrite { node: u32, src: usize },
    HostCall { cap_id: usize, dst: usize, listener_pc: usize },
    BranchIf { reg: usize, target: usize },
    PushCatch { handler_pc: usize },
    ThrowCatchable,
    ReturnFrame,
    HostTrap,
    Halt,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HostMachineModel {
    pc: usize,
    regs: [u64; 8],
    dom: std::collections::BTreeMap<u32, u64>,
    frames: Vec<HostFrame>,
    trapped: bool,
}

impl HostMachineModel {
    fn new() -> Self {
        Self {
            pc: 0,
            regs: [0; 8],
            dom: std::collections::BTreeMap::new(),
            frames: Vec::new(),
            trapped: false,
        }
    }

    fn dom_get(&self, node: u32) -> u64 {
        self.dom.get(&node).copied().unwrap_or(0)
    }

    fn apply_host_reply(&mut self, dst: usize, listener_pc: usize, r: HostReplyModel) {
        self.regs[dst] = r.ret_val;
        self.dom.insert(r.mut_node, r.mut_val);
        if r.fire_listener {
            self.frames.push(HostFrame::CallRet(self.pc + 1));
            self.pc = listener_pc;
        } else {
            self.pc += 1;
        }
    }

    fn apply_host_reply_drop_ret(&mut self, listener_pc: usize, r: HostReplyModel) {
        self.dom.insert(r.mut_node, r.mut_val);
        if r.fire_listener {
            self.frames.push(HostFrame::CallRet(self.pc + 1));
            self.pc = listener_pc;
        } else {
            self.pc += 1;
        }
    }

    fn unwind_catch(&mut self) -> bool {
        while let Some(frame) = self.frames.pop() {
            if let HostFrame::CatchHandler(hpc) = frame {
                self.pc = hpc;
                return true;
            }
        }
        false
    }

    fn step_guest_non_host(&mut self, ins: HostInstr) {
        match ins {
            HostInstr::SetReg { dst, val } => {
                self.regs[dst] = val;
                self.pc += 1;
            }
            HostInstr::DomRead { node, dst } => {
                self.regs[dst] = self.dom_get(node);
                self.pc += 1;
            }
            HostInstr::DomWrite { node, src } => {
                self.dom.insert(node, self.regs[src]);
                self.pc += 1;
            }
            HostInstr::BranchIf { reg, target } => {
                if self.regs[reg] == 0 {
                    self.pc += 1;
                } else {
                    self.pc = target;
                }
            }
            HostInstr::PushCatch { handler_pc } => {
                self.frames.push(HostFrame::CatchHandler(handler_pc));
                self.pc += 1;
            }
            HostInstr::ThrowCatchable => {
                if !self.unwind_catch() {
                    self.trapped = true;
                }
            }
            HostInstr::ReturnFrame => {
                if let Some(HostFrame::CallRet(ret_pc)) = self.frames.last().copied() {
                    self.frames.pop();
                    self.pc = ret_pc;
                }
            }
            HostInstr::HostTrap | HostInstr::HostCall { .. } => {
                self.trapped = true;
            }
            HostInstr::Halt => {}
        }
    }

    fn step_live<F>(
        &mut self,
        prog: &[HostInstr],
        cap_lim: usize,
        max_frames: usize,
        idx: usize,
        oracle: &F,
    ) -> Option<HostReplyModel>
    where
        F: Fn(usize, usize, &std::collections::BTreeMap<u32, u64>) -> HostReplyModel,
    {
        if self.trapped {
            return None;
        }
        let ins = prog.get(self.pc).copied().unwrap_or(HostInstr::Halt);
        match ins {
            HostInstr::HostCall { cap_id, dst, listener_pc } => {
                if cap_id < cap_lim && self.frames.len() < max_frames {
                    let reply = oracle(idx, cap_id, &self.dom);
                    self.apply_host_reply(dst, listener_pc, reply);
                    Some(reply)
                } else {
                    self.trapped = true;
                    None
                }
            }
            other => {
                self.step_guest_non_host(other);
                None
            }
        }
    }
}

fn run_live_and_record<F>(
    prog: &[HostInstr],
    cap_lim: usize,
    max_frames: usize,
    steps: usize,
    oracle: F,
) -> (HostMachineModel, Vec<HostReplyModel>)
where
    F: Fn(usize, usize, &std::collections::BTreeMap<u32, u64>) -> HostReplyModel,
{
    let mut st = HostMachineModel::new();
    let mut trace = Vec::new();
    for idx in 0..steps {
        if let Some(ev) = st.step_live(prog, cap_lim, max_frames, idx, &oracle) {
            trace.push(ev);
        }
    }
    (st, trace)
}

fn run_replay_trace(
    prog: &[HostInstr],
    cap_lim: usize,
    max_frames: usize,
    steps: usize,
    trace: &[HostReplyModel],
    drop_host_ret: bool,
) -> HostMachineModel {
    let mut st = HostMachineModel::new();
    let mut cursor = 0usize;
    for _ in 0..steps {
        if st.trapped {
            continue;
        }
        let ins = prog.get(st.pc).copied().unwrap_or(HostInstr::Halt);
        match ins {
            HostInstr::HostCall { cap_id, dst, listener_pc } => {
                if cap_id < cap_lim && st.frames.len() < max_frames {
                    if let Some(&reply) = trace.get(cursor) {
                        cursor += 1;
                        if drop_host_ret {
                            st.apply_host_reply_drop_ret(listener_pc, reply);
                        } else {
                            st.apply_host_reply(dst, listener_pc, reply);
                        }
                    } else {
                        st.trapped = true;
                    }
                } else {
                    st.trapped = true;
                }
            }
            other => st.step_guest_non_host(other),
        }
    }
    assert_eq!(cursor, trace.len(), "replay must consume exact minimal host trace");
    st
}

#[test]
fn seam11_reentrant_host_ret_branch_steering_and_replay_bisim() {
    let mut rng = 0x5EA1_1100_ABCD_EF01u64;

    // 1. 1-to-1 HostMachineModel conformance: re-entrant JS -> Host -> JS Listener -> Host ->
    //    returnFrame -> hostRet-steered branchIf + minimal trace replay bisimulation + knockouts.
    let prog = [
        HostInstr::HostCall { cap_id: 0, dst: 1, listener_pc: 3 }, // 0: outer host call
        HostInstr::BranchIf { reg: 1, target: 8 },                 // 1: branch on hostRet
        HostInstr::Halt,                                           // 2: ret == 0 target
        HostInstr::HostCall { cap_id: 1, dst: 2, listener_pc: 0 }, // 3: nested host call
        HostInstr::DomRead { node: 10, dst: 3 },                   // 4: read disjoint node
        HostInstr::DomWrite { node: 5, src: 2 },                   // 5: write listener node
        HostInstr::DomWrite { node: 6, src: 3 },                   // 6: echo disjoint read
        HostInstr::ReturnFrame,                                    // 7: unwind to pc=1
        HostInstr::SetReg { dst: 4, val: 9001 },                   // 8: taken branch
        HostInstr::DomWrite { node: 8, src: 4 },                   // 9: post-branch DOM write
        HostInstr::Halt,                                           // 10
    ];

    for _ in 0..16 {
        let s1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
        let s2 = s1 ^ 0x2468_ACE1;
        assert_ne!(s1, s2);
        let init_tag = splitmix64(&mut rng) | 1;

        let make_oracle = |outer_ret: u64, inner_ret: u64| {
            move |idx: usize, cap_id: usize, _dom: &std::collections::BTreeMap<u32, u64>| {
                match (idx, cap_id) {
                    (0, 0) => HostReplyModel {
                        ret_val: outer_ret,
                        mut_node: 1,
                        mut_val: init_tag,
                        fire_listener: true,
                    },
                    (_, 1) => HostReplyModel {
                        ret_val: inner_ret,
                        mut_node: 2,
                        mut_val: inner_ret ^ 0x55,
                        fire_listener: false,
                    },
                    _ => HostReplyModel {
                        ret_val: 0,
                        mut_node: 0,
                        mut_val: 0,
                        fire_listener: false,
                    },
                }
            }
        };

        let (live_zero, trace_zero) = run_live_and_record(&prog, 4, 4, 11, make_oracle(0, s1));
        let (live_taken, trace_taken) = run_live_and_record(&prog, 4, 4, 11, make_oracle(s1, s2));

        // hostRet steers branchIf to distinct pc targets and DOM states.
        assert_eq!(live_zero.pc, 2);
        assert_eq!(live_taken.pc, 10);
        assert_ne!(live_zero.pc, live_taken.pc);
        assert_eq!(live_zero.dom_get(8), 0);
        assert_eq!(live_taken.dom_get(8), 9001);
        assert_eq!(live_taken.dom_get(5), s2);
        assert!(live_taken.frames.is_empty() && !live_taken.trapped);

        // Minimal trace records ONLY the 2 HostCall replies (no guest PCs or internal writes).
        assert_eq!(trace_zero.len(), 2);
        assert_eq!(trace_taken.len(), 2);
        let replay_zero = run_replay_trace(&prog, 4, 4, 11, &trace_zero, false);
        let replay_taken = run_replay_trace(&prog, 4, 4, 11, &trace_taken, false);
        assert_eq!(replay_zero, live_zero);
        assert_eq!(replay_taken, live_taken);

        // Negative Knockout A: dropping hostRet during replay breaks bisimulation.
        let bad_replay = run_replay_trace(&prog, 4, 4, 11, &trace_taken, true);
        assert_eq!(bad_replay.pc, 2);
        assert_eq!(bad_replay.dom_get(8), 0);
        assert_ne!(bad_replay, live_taken);

        // Negative Knockout C: out-of-bounds capability dispatch breaks capability safety.
        let oob_prog = [HostInstr::HostCall { cap_id: 99, dst: 0, listener_pc: 0 }];
        let mut safe_st = HostMachineModel::new();
        let oob_oracle = |_: usize, _: usize, _: &std::collections::BTreeMap<u32, u64>| {
            HostReplyModel { ret_val: 1, mut_node: 4, mut_val: s1, fire_listener: false }
        };
        let ev = safe_st.step_live(&oob_prog, 4, 4, 0, &oob_oracle);
        assert!(ev.is_none() && safe_st.trapped && safe_st.dom_get(4) == 0);
        let mut unchecked_st = HostMachineModel::new();
        unchecked_st.apply_host_reply(0, 0, oob_oracle(0, 99, &unchecked_st.dom));
        assert!(!unchecked_st.trapped && unchecked_st.dom_get(4) == s1);
        assert_ne!(safe_st.dom_get(4), unchecked_st.dom_get(4));
    }

    // 2. Live BrowserTab re-entrant JS -> DOM Host -> JS Listener -> DOM Host -> branch steering.
    let run_live_reentrant = |mode: &str, tag: u64| -> (String, String) {
        let script = format!(
            r##"
            const probe = document.getElementById("host-probe");
            const branchOut = document.getElementById("branch-out");
            const listenerOut = document.getElementById("listener-out");
            const nestedOut = document.getElementById("nested-out");
            probe.setAttribute("data-mode", "{mode}");
            probe.setAttribute("data-tag", "{tag}");
            let traceLog = [];
            nestedOut.addEventListener("inner-host", () => {{
                const hostTag = document.querySelector("#host-probe").getAttribute("data-tag");
                traceLog.push("inner:" + hostTag);
                listenerOut.setAttribute("data-echo", hostTag);
                nestedOut.textContent = "NESTED:" + hostTag;
            }});
            probe.addEventListener("outer-host", () => {{
                const hostMode = document.querySelector("#host-probe").getAttribute("data-mode");
                traceLog.push("outer:" + hostMode);
                if (hostMode === "alpha") {{
                    branchOut.setAttribute("data-branch", "taken_alpha");
                    branchOut.textContent = "A:{tag}";
                }} else {{
                    branchOut.setAttribute("data-branch", "taken_beta");
                    branchOut.textContent = "B:{tag}";
                }}
                nestedOut.dispatchEvent(new Event("inner-host"));
            }});
            probe.dispatchEvent(new Event("outer-host"));
            [
                traceLog.join(","),
                branchOut.getAttribute("data-branch"),
                branchOut.textContent,
                listenerOut.getAttribute("data-echo"),
                nestedOut.textContent
            ].join("|")
            "##
        );
        let run_once = || -> String {
            let mut tab = BrowserTab::new(800, 600);
            tab.load_page(
                "https://reentrant.test/",
                r#"<!doctype html><html><body>
                   <div id="host-probe"></div>
                   <div id="branch-out"></div>
                   <div id="listener-out"></div>
                   <div id="nested-out"></div>
                   </body></html>"#,
                "",
                JsPolicy::default(),
            )
            .expect("load reentrant page");
            eval_string(&mut tab, &script)
        };
        let live_out = run_once();
        let replay_out = run_once();
        (live_out, replay_out)
    };

    let s1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    let s2 = s1 ^ 0x3C3C_5A5A;
    assert_ne!(s1, s2);
    let (live1, replay1) = run_live_reentrant("alpha", s1);
    let (live2, replay2) = run_live_reentrant("beta", s2);
    assert_eq!(live1, replay1, "fresh-tab replay must match live re-entrant execution");
    assert_eq!(live2, replay2, "fresh-tab replay must match live re-entrant execution");
    assert_eq!(
        live1,
        format!("outer:alpha,inner:{s1}|taken_alpha|A:{s1}|{s1}|NESTED:{s1}")
    );
    assert_eq!(
        live2,
        format!("outer:beta,inner:{s2}|taken_beta|B:{s2}|{s2}|NESTED:{s2}")
    );
    assert_ne!(live1, live2);
}

#[test]
fn seam11_uncatchable_primordial_trap_non_fallthrough_knockout() {
    let mut rng = 0x5EA1_11FF_CAFE_1234u64;

    // 1. 1-to-1 HostMachineModel: absorbing HostTrap vs catchable ThrowCatchable + Knockout B.
    for _ in 0..16 {
        let seed_val = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
        let trap_prog = [
            HostInstr::PushCatch { handler_pc: 3 },
            HostInstr::HostTrap,
            HostInstr::Halt,
            HostInstr::SetReg { dst: 1, val: seed_val },
            HostInstr::DomWrite { node: 9, src: 1 },
            HostInstr::Halt,
        ];
        let mut good = HostMachineModel::new();
        let no_op_oracle = |_: usize, _: usize, _: &std::collections::BTreeMap<u32, u64>| {
            HostReplyModel { ret_val: 0, mut_node: 0, mut_val: 0, fire_listener: false }
        };
        for idx in 0..8 {
            good.step_live(&trap_prog, 4, 4, idx, &no_op_oracle);
        }
        assert!(good.trapped);
        assert_eq!(good.dom_get(9), 0);
        assert_eq!(good.frames, vec![HostFrame::CatchHandler(3)]);

        // Negative Knockout B: allowing HostTrap fallthrough into CatchHandler mutates DOM.
        let mut bad = HostMachineModel::new();
        for idx in 0..8 {
            if !bad.trapped {
                let ins = trap_prog.get(bad.pc).copied().unwrap_or(HostInstr::Halt);
                if matches!(ins, HostInstr::HostTrap) {
                    if !bad.unwind_catch() {
                        bad.trapped = true;
                    }
                } else {
                    bad.step_live(&trap_prog, 4, 4, idx, &no_op_oracle);
                }
            }
        }
        assert!(!bad.trapped);
        assert_eq!(bad.dom_get(9), seed_val);
        assert_ne!(bad.dom_get(9), good.dom_get(9));

        // Contrast: normal JS ThrowCatchable DOES unwind into CatchHandler.
        let catch_prog = [
            HostInstr::PushCatch { handler_pc: 3 },
            HostInstr::ThrowCatchable,
            HostInstr::Halt,
            HostInstr::SetReg { dst: 1, val: seed_val },
            HostInstr::DomWrite { node: 9, src: 1 },
            HostInstr::Halt,
        ];
        let (caught, _) = run_live_and_record(&catch_prog, 4, 4, 8, no_op_oracle);
        assert!(!caught.trapped);
        assert_eq!(caught.dom_get(9), seed_val);
    }

    // 2. Live BrowserTab uncatchable primordial trap non-fallthrough law (Negative Knockout).
    let mut tab = BrowserTab::new(640, 480);
    tab.load_page(
        "https://trap.test/",
        "<!doctype html><html><body></body></html>",
        "",
        JsPolicy::default(),
    )
    .expect("load trap page");

    let exact_trap_js = r#"
        try {
            Object.defineProperty(Array.prototype, "pwn", { value: 1 });
            document.body.setAttribute("data-leak", "1");
        } catch (e) {
            document.body.setAttribute("data-caught", "1");
        } finally {
            document.body.setAttribute("data-fin", "1");
        }
    "#;
    let trap_res = tab.eval_zerojs(exact_trap_js);
    assert_eq!(trap_res, Err(JsTrap::PrototypePollutionBlocked));

    for attr in ["data-leak", "data-caught", "data-fin"] {
        let got = tab
            .eval_zerojs(&format!(r#"document.body.getAttribute("{attr}")"#))
            .expect("inspect body attribute after uncatchable trap");
        assert_eq!(
            got,
            JsVal::Null,
            "uncatchable trap must prevent post-trap/catch/finally DOM write on {attr}"
        );
    }

    // SplitMix64 counterfactual: catchable Error DOES run catch+finally, unlike primordial trap.
    let c1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    let c2 = c1 ^ 0x7711_3399;
    assert_ne!(c1, c2);
    for (idx, tag) in [c1, c2].into_iter().enumerate() {
        let res = tab.eval_zerojs(&format!(
            r#"try {{
                Object.defineProperty(Object.prototype, "pwn_{tag:08x}", {{ value: {tag} }});
                document.body.setAttribute("data-leak", "{tag}");
            }} catch (e) {{
                document.body.setAttribute("data-caught", "{tag}");
            }} finally {{
                document.body.setAttribute("data-fin", "{tag}");
            }}"#
        ));
        assert_eq!(res, Err(JsTrap::PrototypePollutionBlocked));
        assert_eq!(
            tab.eval_zerojs(r#"document.body.getAttribute("data-caught")"#).unwrap(),
            JsVal::Null,
            "catch block must remain unreachable on primordial trap round {idx}"
        );
    }

    let mut run_catchable = |tag: u64| -> String {
        eval_string(
            &mut tab,
            &format!(
                r#"try {{
                    throw new Error("err_{tag:08x}");
                }} catch (e) {{
                    document.body.setAttribute("data-user-caught", "{tag}");
                }} finally {{
                    document.body.setAttribute("data-user-fin", "{tag}");
                }}
                [
                    document.body.getAttribute("data-user-caught"),
                    document.body.getAttribute("data-user-fin")
                ].join("|")"#
            ),
        )
    };
    let u1 = run_catchable(c1);
    let u2 = run_catchable(c2);
    assert_eq!(u1, format!("{c1}|{c1}"));
    assert_eq!(u2, format!("{c2}|{c2}"));
    assert_ne!(u1, u2);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReflectKindModel {
    String,
    Bool,
    Long,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct AttrStoreModel {
    slots: std::collections::BTreeMap<(u32, u32), Option<u64>>,
}

impl AttrStoreModel {
    fn new() -> Self {
        Self { slots: std::collections::BTreeMap::new() }
    }

    fn raw_get(&self, elem: u32, attr: u32) -> Option<u64> {
        self.slots.get(&(elem, attr)).copied().flatten()
    }

    fn set_raw(&mut self, elem: u32, attr: u32, val: Option<u64>) {
        match val {
            Some(v) => {
                self.slots.insert((elem, attr), Some(v));
            }
            None => {
                self.slots.remove(&(elem, attr));
            }
        }
    }

    fn encode_reflect(kind: ReflectKindModel, val: u64) -> Option<u64> {
        match kind {
            ReflectKindModel::String | ReflectKindModel::Long => Some(val),
            ReflectKindModel::Bool => {
                if val == 0 {
                    None
                } else {
                    Some(0)
                }
            }
        }
    }

    fn reflect_set(&mut self, kind: ReflectKindModel, elem: u32, attr: u32, val: u64) {
        self.set_raw(elem, attr, Self::encode_reflect(kind, val));
    }

    fn reflect_get_string(&self, elem: u32, attr: u32, dflt: u64) -> u64 {
        self.raw_get(elem, attr).unwrap_or(dflt)
    }

    fn reflect_get_bool(&self, elem: u32, attr: u32) -> bool {
        self.raw_get(elem, attr).is_some()
    }

    fn reflect_get_long(&self, elem: u32, attr: u32, dflt: u64) -> u64 {
        self.raw_get(elem, attr).unwrap_or(dflt)
    }

    fn broken_set_bool(&mut self, elem: u32, attr: u32, _b: bool) {
        self.set_raw(elem, attr, Some(0));
    }
}

fn walk_ancestors_model(
    parent_of: &[Option<usize>],
    steps: usize,
    mut cur: usize,
) -> Option<usize> {
    if steps == 0 {
        return parent_of[cur];
    }
    for _ in 0..=steps {
        match parent_of[cur] {
            None => return None,
            Some(p) => cur = p,
        }
    }
    Some(cur)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WebIdlDescModel {
    target_proto: u32,
    prop_name: String,
    desc_val: u64,
    is_const: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WebIdlEnvModel {
    parent_of: Vec<Option<usize>>,
    iface_consts: std::collections::BTreeMap<(usize, String), u64>,
    attrs: AttrStoreModel,
}

impl WebIdlEnvModel {
    fn lookup_const(&self, fuel: usize, mut iface: usize, key: &str) -> Option<u64> {
        for step in 0..=fuel {
            if let Some(&v) = self.iface_consts.get(&(iface, key.to_string())) {
                return Some(v);
            }
            if step == fuel {
                break;
            }
            iface = self.parent_of.get(iface).copied().flatten()?;
        }
        None
    }
}

#[test]
fn seam12_webidl_dag_and_reflect_lens_commutativity() {
    let mut rng = 0x5EA1_1200_CAFE_D00Du64;

    // 1. Ranked WebIDL inheritance DAG termination + cyclic rank knockout.
    // 0: EventTarget, 1: Node, 2: Element, 3: HTMLElement, 4: HTMLMediaElement,
    // 5: HTMLVideoElement, 6: Event, 7: UIEvent, 8: MouseEvent, 9: PointerEvent
    let parent_of: [Option<usize>; 10] = [
        None,
        Some(0),
        Some(1),
        Some(2),
        Some(3),
        Some(4),
        None,
        Some(6),
        Some(7),
        Some(8),
    ];
    let rank: [usize; 10] = [0, 1, 2, 3, 4, 5, 0, 1, 2, 3];
    for (i, p_opt) in parent_of.iter().enumerate() {
        if let Some(p) = *p_opt {
            assert!(rank[p] < rank[i], "ranked WebIDL DAG must strictly descend");
        }
        assert_eq!(
            walk_ancestors_model(&parent_of, rank[i], i),
            None,
            "ancestor walk for iface {i} must terminate within rank[i] steps"
        );
    }

    // Negative Knockout A: cyclic parent graph breaks rank descent and never terminates.
    let cyclic_parents: [Option<usize>; 2] = [Some(1), Some(0)];
    let mut rank_ok = true;
    for (i, p_opt) in cyclic_parents.iter().enumerate() {
        if let Some(p) = *p_opt {
            if rank[p] >= rank[i] {
                rank_ok = false;
            }
        }
    }
    assert!(!rank_ok, "cyclic WebIDL inheritance must violate strict rank descent");
    for k in 0..16 {
        assert!(
            walk_ancestors_model(&cyclic_parents, k, 0).is_some(),
            "cyclic WebIDL parent chain fails to terminate at step {k}"
        );
    }

    // 2. [Reflect] lens PutGet, PutPut, boolean removal, disjoint commutation, and knockout.
    for _ in 0..16 {
        let s1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
        let s2 = s1 ^ 0x55AA_33CC;
        assert_ne!(s1, s2);

        let mut store = AttrStoreModel::new();
        // String PutGet & PutPut
        store.reflect_set(ReflectKindModel::String, 1, 10, s1);
        assert_eq!(store.reflect_get_string(1, 10, 0), s1);
        store.reflect_set(ReflectKindModel::String, 1, 10, s2);
        assert_eq!(store.reflect_get_string(1, 10, 0), s2);
        let mut store_direct = AttrStoreModel::new();
        store_direct.reflect_set(ReflectKindModel::String, 1, 10, s2);
        assert_eq!(store, store_direct);

        // Boolean PutGet & idempotent false removal
        store.reflect_set(ReflectKindModel::Bool, 1, 20, 1);
        assert!(store.reflect_get_bool(1, 20));
        assert_eq!(store.raw_get(1, 20), Some(0));
        store.reflect_set(ReflectKindModel::Bool, 1, 20, 0);
        assert!(!store.reflect_get_bool(1, 20));
        assert_eq!(store.raw_get(1, 20), None);
        let after_first_false = store.clone();
        store.reflect_set(ReflectKindModel::Bool, 1, 20, 0);
        assert_eq!(store, after_first_false);

        // Long PutGet & PutPut
        store.reflect_set(ReflectKindModel::Long, 1, 30, s1);
        assert_eq!(store.reflect_get_long(1, 30, 9), s1);
        store.reflect_set(ReflectKindModel::Long, 1, 30, s2);
        assert_eq!(store.reflect_get_long(1, 30, 9), s2);

        // Disjoint attribute commutation on same element (a1 != a2)
        let mut ab = AttrStoreModel::new();
        ab.reflect_set(ReflectKindModel::String, 2, 101, s1);
        ab.reflect_set(ReflectKindModel::Bool, 2, 102, s2 & 1);
        let mut ba = AttrStoreModel::new();
        ba.reflect_set(ReflectKindModel::Bool, 2, 102, s2 & 1);
        ba.reflect_set(ReflectKindModel::String, 2, 101, s1);
        assert_eq!(ab, ba);
        assert_eq!(ab.reflect_get_string(2, 101, 0), s1);

        // Disjoint element commutation (e1 != e2)
        let mut e12 = AttrStoreModel::new();
        e12.reflect_set(ReflectKindModel::String, 7, 101, s1);
        e12.reflect_set(ReflectKindModel::Long, 8, 101, s2);
        let mut e21 = AttrStoreModel::new();
        e21.reflect_set(ReflectKindModel::Long, 8, 101, s2);
        e21.reflect_set(ReflectKindModel::String, 7, 101, s1);
        assert_eq!(e12, e21);

        // Negative Knockout B: broken boolean reflect leaves attribute on false.
        let mut bad_bool = AttrStoreModel::new();
        bad_bool.broken_set_bool(1, 20, false);
        assert_eq!(bad_bool.raw_get(1, 20), Some(0));
        assert!(bad_bool.reflect_get_bool(1, 20));
        assert_ne!(bad_bool.reflect_get_bool(1, 20), false);
    }

    // 3. Live BrowserTab [Reflect] lens laws, disjoint commutation & inheritance chain.
    let run_live_reflect = |tag_a: u64, tag_b: u64, swap_order: bool| -> String {
        let mut tab = BrowserTab::new(800, 600);
        tab.load_page(
            "https://reflect.test/",
            r#"<!doctype html><html><body><div id="e1"></div><span id="e2"></span></body></html>"#,
            "",
            JsPolicy::default(),
        )
        .expect("load reflect page");
        let writes = if !swap_order {
            format!(
                r#"
                e1.title = "ttl-{tag_a:08x}";
                e1.className = "cls-{tag_b:08x}";
                e1.hidden = true;
                const hiddenMid = e1.hasAttribute("hidden");
                e1.hidden = false;
                e2.id = "sp-{tag_b:08x}";
                e2.tabIndex = {idx};
                "#,
                idx = (tag_a % 97) + 1
            )
        } else {
            format!(
                r#"
                e2.tabIndex = {idx};
                e1.className = "cls-{tag_b:08x}";
                e1.hidden = true;
                const hiddenMid = e1.hasAttribute("hidden");
                e1.title = "ttl-{tag_a:08x}";
                e2.id = "sp-{tag_b:08x}";
                e1.hidden = false;
                "#,
                idx = (tag_a % 97) + 1
            )
        };
        let script = format!(
            r#"
            const e1 = document.getElementById("e1");
            const e2 = document.getElementById("e2");
            {writes}
            const dagOk = (e1 instanceof HTMLElement)
                && (e1 instanceof Element)
                && (e1 instanceof Node)
                && (e1 instanceof EventTarget)
                && !(e1 instanceof Event);
            [
                String(dagOk),
                e1.getAttribute("title"),
                e1.title,
                e1.getAttribute("class"),
                e1.className,
                String(hiddenMid),
                String(e1.hidden),
                String(e1.hasAttribute("hidden")),
                e2.getAttribute("id"),
                String(e2.tabIndex),
                e2.getAttribute("tabindex")
            ].join("|")
            "#
        );
        eval_string(&mut tab, &script)
    };

    let s1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    let s2 = s1 ^ 0x3A3A_C5C5;
    assert_ne!(s1, s2);
    let ab1 = run_live_reflect(s1, s2, false);
    let ba1 = run_live_reflect(s1, s2, true);
    let ab2 = run_live_reflect(s2, s1, false);
    assert_eq!(ab1, ba1, "disjoint [Reflect] writes must commute in live BrowserTab");
    assert_ne!(ab1, ab2, "SplitMix64 counterfactual inputs must separate live DOM reflection");
    assert!(ab1.starts_with(&format!(
        "true|ttl-{s1:08x}|ttl-{s1:08x}|cls-{s2:08x}|cls-{s2:08x}|true|false|false|sp-{s2:08x}|"
    )));
}

#[test]
fn seam12_webidl_install_primordial_isolation_knockout() {
    let mut rng = 0x5EA1_12FF_BEEF_4321u64;

    // 1. 1-to-1 WebIDL installer isolation + constant immutability + Knockout C.
    for _ in 0..16 {
        let v1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
        let v2 = v1 ^ 0x1E1E_7A7A;
        assert_ne!(v1, v2);

        let mut heap = CapHeapModel::new(8);
        let descs = [
            WebIdlDescModel {
                target_proto: 0,
                prop_name: "id".to_string(),
                desc_val: v1,
                is_const: false,
            },
            WebIdlDescModel {
                target_proto: 10,
                prop_name: "title".to_string(),
                desc_val: v1,
                is_const: false,
            },
            WebIdlDescModel {
                target_proto: 11,
                prop_name: "ELEMENT_NODE".to_string(),
                desc_val: 1,
                is_const: true,
            },
        ];

        for d in &descs {
            let res = heap.write_prop(d.target_proto, &d.prop_name, d.desc_val);
            if heap.is_primordial(d.target_proto) {
                assert_eq!(res, Err(JsTrap::PrototypePollutionBlocked));
            } else {
                assert_eq!(res, Ok(()));
            }
        }
        for (&(oid, _), _) in &heap.props {
            assert!(!heap.is_primordial(oid), "primordial {oid} must remain untouched");
        }
        assert_eq!(heap.props.get(&(10, "title".to_string())), Some(&v1));

        // Counterfactual non-primordial WebIDL prototype install sensitivity.
        let mut heap2 = CapHeapModel::new(8);
        assert_eq!(heap2.write_prop(10, "title", v2), Ok(()));
        assert_ne!(
            heap.props.get(&(10, "title".to_string())),
            heap2.props.get(&(10, "title".to_string()))
        );

        // Negative Knockout C: unguarded WebIDL install onto PrimordialCore breaks isolation.
        let mut bad_heap = CapHeapModel::new(8);
        assert_eq!(bad_heap.unguarded_write_prop(0, "id", v1), Ok(()));
        assert_eq!(bad_heap.props.get(&(0, "id".to_string())), Some(&v1));

        // WebIDL constant lookup remains invariant across arbitrary DOM [Reflect] mutations.
        let mut env = WebIdlEnvModel {
            parent_of: vec![None, Some(0), Some(1), Some(2)],
            iface_consts: std::collections::BTreeMap::from([
                ((1, "ELEMENT_NODE".to_string()), 1),
                ((1, "TEXT_NODE".to_string()), 3),
            ]),
            attrs: AttrStoreModel::new(),
        };
        let c_before = env.lookup_const(3, 3, "ELEMENT_NODE");
        env.attrs.reflect_set(ReflectKindModel::String, 1, 10, v1);
        env.attrs.reflect_set(ReflectKindModel::Bool, 1, 20, 1);
        env.attrs.reflect_set(ReflectKindModel::Long, 2, 30, v2);
        let c_after = env.lookup_const(3, 3, "ELEMENT_NODE");
        assert_eq!(c_before, Some(1));
        assert_eq!(c_after, c_before);
    }

    // 2. Live BrowserTab PrimordialCore isolation & WebIDL constant immutability.
    let mut tab = BrowserTab::new(640, 480);
    tab.load_page(
        "https://webidl-iso.test/",
        r#"<!doctype html><html><body><div id="box"></div></body></html>"#,
        "",
        JsPolicy::default(),
    )
    .expect("load webidl isolation page");

    for atk in [
        "Object.defineProperty(Object.prototype, 'id', { value: 99 });",
        "Array.prototype.hidden = true;",
        "String.prototype.title = 'pwn';",
        "Function.prototype.tabIndex = 7;",
    ] {
        assert_eq!(
            tab.eval_zerojs(atk),
            Err(JsTrap::PrototypePollutionBlocked),
            "WebIDL write on PrimordialCore must trap: {atk}"
        );
    }

    let c1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    let c2 = c1 ^ 0x2929_4747;
    assert_ne!(c1, c2);
    let probe_const_and_user = |tag: u64| -> String {
        let mut ptab = BrowserTab::new(640, 480);
        ptab.load_page(
            "https://webidl-iso.test/",
            r#"<!doctype html><html><body><div id="box"></div></body></html>"#,
            "",
            JsPolicy::default(),
        )
        .expect("load webidl probe page");
        eval_string(
            &mut ptab,
            &format!(
                r#"
                const box = document.getElementById("box");
                box.id = "box-{tag:08x}";
                box.hidden = true;
                box.hidden = false;
                class CustomWidget {{ getBase() {{ return 1; }} }}
                CustomWidget.prototype.widgetTag = "{tag:08x}";
                [
                    String(Node.ELEMENT_NODE),
                    String(Node.TEXT_NODE),
                    box.id,
                    String(box.hidden),
                    new CustomWidget().widgetTag
                ].join("|")
                "#
            ),
        )
    };
    let o1 = probe_const_and_user(c1);
    let o2 = probe_const_and_user(c2);
    assert_eq!(o1, format!("1|3|box-{c1:08x}|false|{c1:08x}"));
    assert_eq!(o2, format!("1|3|box-{c2:08x}|false|{c2:08x}"));
    assert_ne!(o1, o2);
}

#[derive(Clone, Debug)]
struct EntityTrieNodeModel {
    val: Option<u32>,
    edges: Vec<(u8, EntityTrieNodeModel)>,
}

impl EntityTrieNodeModel {
    fn lookup_edge(&self, b: u8) -> Option<&EntityTrieNodeModel> {
        self.edges.iter().find(|&&(k, _)| k == b).map(|(_, child)| child)
    }

    fn walk_prefix(&self, bytes: &[u8]) -> Option<u32> {
        let mut cur = self;
        for &b in bytes {
            cur = cur.lookup_edge(b)?;
        }
        cur.val
    }

    fn longest_match(&self, bytes: &[u8]) -> Option<(usize, u32)> {
        let mut cur = self;
        let mut best = cur.val.map(|v| (0usize, v));
        for (idx, &b) in bytes.iter().enumerate() {
            let Some(child) = cur.lookup_edge(b) else {
                break;
            };
            cur = child;
            let depth = idx + 1;
            if let Some(v) = cur.val {
                best = Some((depth, v));
            }
        }
        best
    }

    fn first_match(&self, bytes: &[u8]) -> Option<(usize, u32)> {
        let mut cur = self;
        if let Some(v) = cur.val {
            return Some((0, v));
        }
        for (idx, &b) in bytes.iter().enumerate() {
            let Some(child) = cur.lookup_edge(b) else {
                return None;
            };
            cur = child;
            if let Some(v) = cur.val {
                return Some((idx + 1, v));
            }
        }
        None
    }

    fn decode_entities(&self, bytes: &[u8]) -> Vec<u32> {
        let mut out = Vec::with_capacity(bytes.len());
        let mut i = 0usize;
        while i < bytes.len() {
            let b = bytes[i];
            if b == b'&' {
                if let Some((len, cp)) = self.longest_match(&bytes[i + 1..]) {
                    if len > 0 {
                        out.push(cp);
                        i += 1 + len;
                        continue;
                    }
                }
            }
            out.push(u32::from(b));
            i += 1;
        }
        out
    }
}

fn sample_entity_trie_model() -> EntityTrieNodeModel {
    let semi_notin = EntityTrieNodeModel { val: Some(8713), edges: Vec::new() };
    let n_notin = EntityTrieNodeModel { val: None, edges: vec![(b';', semi_notin)] };
    let i_notin = EntityTrieNodeModel { val: None, edges: vec![(b'n', n_notin)] };
    let semi_not = EntityTrieNodeModel { val: Some(172), edges: Vec::new() };
    let t_not = EntityTrieNodeModel {
        val: Some(172),
        edges: vec![(b';', semi_not), (b'i', i_notin)],
    };
    let o_not = EntityTrieNodeModel { val: None, edges: vec![(b't', t_not)] };
    let n_root = EntityTrieNodeModel { val: None, edges: vec![(b'o', o_not)] };
    let amp_leaf = EntityTrieNodeModel { val: Some(38), edges: Vec::new() };
    let p_amp = EntityTrieNodeModel { val: None, edges: vec![(b';', amp_leaf)] };
    let m_amp = EntityTrieNodeModel { val: None, edges: vec![(b'p', p_amp)] };
    let a_root = EntityTrieNodeModel { val: None, edges: vec![(b'm', m_amp)] };
    let lt_leaf = EntityTrieNodeModel { val: Some(60), edges: Vec::new() };
    let t_lt = EntityTrieNodeModel { val: None, edges: vec![(b';', lt_leaf)] };
    let l_root = EntityTrieNodeModel { val: None, edges: vec![(b't', t_lt)] };
    EntityTrieNodeModel {
        val: None,
        edges: vec![(b'n', n_root), (b'a', a_root), (b'l', l_root)],
    }
}

fn non_node_parent_of(iface: usize) -> Option<usize> {
    match iface {
        2 | 3 => Some(1),
        4 => Some(0),
        5 => Some(4),
        _ => None,
    }
}

fn brand_ok_model(fuel: usize, recv: usize, expected: usize) -> bool {
    let mut cur = Some(recv);
    for step in 0..=fuel {
        let Some(iface) = cur else {
            return false;
        };
        if iface == expected {
            return true;
        }
        if step == fuel {
            break;
        }
        cur = non_node_parent_of(iface);
    }
    false
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct NonNodeStateModel {
    brands: std::collections::BTreeMap<u32, usize>,
    fields: std::collections::BTreeMap<(u32, u32), u64>,
}

impl NonNodeStateModel {
    fn new() -> Self {
        Self {
            brands: std::collections::BTreeMap::new(),
            fields: std::collections::BTreeMap::new(),
        }
    }

    fn dispatch_get(
        &self,
        fuel: usize,
        expected: usize,
        field: u32,
        recv: u32,
    ) -> Result<u64, JsTrap> {
        let Some(&b) = self.brands.get(&recv) else {
            return Err(JsTrap::TypeError("Illegal invocation".to_string()));
        };
        if brand_ok_model(fuel, b, expected) {
            Ok(self.fields.get(&(recv, field)).copied().unwrap_or(0))
        } else {
            Err(JsTrap::TypeError("Illegal invocation".to_string()))
        }
    }

    fn dispatch_set(
        &mut self,
        fuel: usize,
        expected: usize,
        field: u32,
        recv: u32,
        val: u64,
    ) -> Result<(), JsTrap> {
        let Some(&b) = self.brands.get(&recv) else {
            return Err(JsTrap::TypeError("Illegal invocation".to_string()));
        };
        if brand_ok_model(fuel, b, expected) {
            self.fields.insert((recv, field), val);
            Ok(())
        } else {
            Err(JsTrap::TypeError("Illegal invocation".to_string()))
        }
    }

    fn exact_only_dispatch_get(
        &self,
        expected: usize,
        field: u32,
        recv: u32,
    ) -> Result<u64, JsTrap> {
        let Some(&b) = self.brands.get(&recv) else {
            return Err(JsTrap::TypeError("Illegal invocation".to_string()));
        };
        if b == expected {
            Ok(self.fields.get(&(recv, field)).copied().unwrap_or(0))
        } else {
            Err(JsTrap::TypeError("Illegal invocation".to_string()))
        }
    }

    fn unchecked_dispatch_set(&mut self, field: u32, recv: u32, val: u64) {
        self.fields.insert((recv, field), val);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CoerceKindModel {
    DomString,
    UsvString,
    Boolean,
    Long,
    ULong,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum JsArgValModel {
    Int(u64),
    Str(u64),
    LoneSurrogate,
    Bool(bool),
    Undef,
    Null,
    BigInt(u64),
    Symbol(u64),
}

fn coerce_one_model(kind: CoerceKindModel, arg: JsArgValModel) -> Result<u64, JsTrap> {
    match kind {
        CoerceKindModel::DomString => match arg {
            JsArgValModel::Str(n) | JsArgValModel::Int(n) | JsArgValModel::BigInt(n) => Ok(n),
            JsArgValModel::LoneSurrogate => Ok(0xD800),
            JsArgValModel::Bool(b) => Ok(u64::from(b)),
            JsArgValModel::Undef | JsArgValModel::Null => Ok(0),
            JsArgValModel::Symbol(_) => {
                Err(JsTrap::TypeError("Cannot convert Symbol to DOMString".to_string()))
            }
        },
        CoerceKindModel::UsvString => match arg {
            JsArgValModel::LoneSurrogate => Ok(0xFFFD),
            JsArgValModel::Str(n) | JsArgValModel::Int(n) | JsArgValModel::BigInt(n) => Ok(n),
            JsArgValModel::Bool(b) => Ok(u64::from(b)),
            JsArgValModel::Undef | JsArgValModel::Null => Ok(0),
            JsArgValModel::Symbol(_) => {
                Err(JsTrap::TypeError("Cannot convert Symbol to USVString".to_string()))
            }
        },
        CoerceKindModel::Boolean => match arg {
            JsArgValModel::Bool(b) => Ok(u64::from(b)),
            JsArgValModel::Int(n) | JsArgValModel::Str(n) | JsArgValModel::BigInt(n) => {
                Ok(u64::from(n != 0))
            }
            JsArgValModel::LoneSurrogate | JsArgValModel::Symbol(_) => Ok(1),
            JsArgValModel::Undef | JsArgValModel::Null => Ok(0),
        },
        CoerceKindModel::Long | CoerceKindModel::ULong => match arg {
            JsArgValModel::Int(n) | JsArgValModel::Str(n) => Ok(n % 4_294_967_296),
            JsArgValModel::Bool(b) => Ok(u64::from(b)),
            JsArgValModel::LoneSurrogate | JsArgValModel::Undef | JsArgValModel::Null => Ok(0),
            JsArgValModel::BigInt(_) | JsArgValModel::Symbol(_) => {
                Err(JsTrap::TypeError("Cannot convert BigInt/Symbol to number".to_string()))
            }
        },
    }
}

fn check_arity_and_coerce_model(
    min_arity: usize,
    kinds: &[CoerceKindModel],
    args: &[JsArgValModel],
    heap: &mut CapHeapModel,
    target_obj: u32,
    prop_key: &str,
) -> Result<Vec<u64>, JsTrap> {
    if args.len() < min_arity {
        return Err(JsTrap::TypeError(format!(
            "Failed to execute: {} arguments required, but only {} present.",
            min_arity,
            args.len()
        )));
    }
    let mut vals = Vec::with_capacity(kinds.len());
    for (idx, &k) in kinds.iter().enumerate() {
        let arg = args.get(idx).copied().unwrap_or(JsArgValModel::Undef);
        vals.push(coerce_one_model(k, arg)?);
    }
    let written = vals.first().copied().unwrap_or(0);
    heap.write_prop(target_obj, prop_key, written)?;
    Ok(vals)
}

#[test]
fn seam13_entity_trie_and_brand_check_conformance() {
    let mut rng = 0x5EA1_1300_CAFE_7788u64;
    let trie = sample_entity_trie_model();

    // 1. Entity prefix-trie longest-match determinism, non-entity identity & Knockout (1).
    for _ in 0..16 {
        let s1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
        let s2 = s1 ^ 0x4E4E_2727;
        assert_ne!(s1, s2);

        let plain1 = format!("plain-{s1:08x}-data&unknown;");
        let plain2 = format!("plain-{s2:08x}-data&unknown;");
        let dec1 = trie.decode_entities(plain1.as_bytes());
        let dec2 = trie.decode_entities(plain2.as_bytes());
        let exp1: Vec<u32> = plain1.bytes().map(u32::from).collect();
        let exp2: Vec<u32> = plain2.bytes().map(u32::from).collect();
        assert_eq!(dec1, exp1, "non-entity stream must pass through unchanged");
        assert_eq!(dec2, exp2, "non-entity stream must pass through unchanged");
        assert_ne!(dec1, dec2, "SplitMix64 counterfactuals must separate non-entity output");

        // Longest-match preference & Knockout (1): &not vs &notin;
        assert_eq!(trie.longest_match(b"not"), Some((3, 172)));
        assert_eq!(trie.longest_match(b"not;"), Some((4, 172)));
        assert_eq!(trie.longest_match(b"notin;"), Some((6, 8713)));
        assert_eq!(trie.walk_prefix(b"notin;"), Some(8713));
        assert_eq!(trie.first_match(b"notin;"), Some((3, 172)));
        assert_ne!(trie.first_match(b"notin;"), trie.longest_match(b"notin;"));

        let mixed1 = format!("&notin;{s1:08x}&notit&amp;&lt;");
        let mixed2 = format!("&notin;{s2:08x}&notit&amp;&lt;");
        let out1 = trie.decode_entities(mixed1.as_bytes());
        let out2 = trie.decode_entities(mixed2.as_bytes());
        assert_eq!(out1[0], 8713);
        assert_eq!(out1[9], 172);
        assert_ne!(out1, out2);

        // Live entity decoder counterfactual check.
        let live1 = decode_html_entities(&format!("A-{s1:08x}-&amp;&lt;&notin;&not;"));
        let live2 = decode_html_entities(&format!("A-{s2:08x}-&amp;&lt;&notin;&not;"));
        assert_eq!(live1, format!("A-{s1:08x}-&<\u{2209}\u{00AC}"));
        assert_eq!(live2, format!("A-{s2:08x}-&<\u{2209}\u{00AC}"));
        assert_ne!(live1, live2);
        assert_eq!(decode_html_entities_in_attr("x&amp=1&not=1"), "x&amp=1&not=1");
    }

    // 2. WebIDL receiver brand check, disjoint non-Node dispatch & Knockouts (2) and (3).
    assert!(dag_is_acyclic(), "live WEBIDL_DAG must remain acyclic");
    assert!(dag_inherits("CustomEvent", "Event"));
    assert!(dag_inherits("Event", "Event"));
    assert!(!dag_inherits("Headers", "Event"));

    for _ in 0..16 {
        let v1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
        let v2 = v1 ^ 0x7171_9393;
        assert_ne!(v1, v2);

        for iface in 0usize..=7 {
            assert!(brand_ok_model(16, iface, iface), "brand_ok must be reflexive");
        }
        assert!(brand_ok_model(16, 2, 1), "CustomEvent <: Event");
        assert!(brand_ok_model(16, 5, 0), "XMLHttpRequest <: EventTarget");
        assert!(!brand_ok_model(16, 6, 1), "Headers </: Event");
        assert!(!brand_ok_model(16, 5, 6), "XMLHttpRequest </: Headers");
        assert!(!brand_ok_model(16, 1, 5), "Event </: XMLHttpRequest");

        let mut st = NonNodeStateModel::new();
        st.brands.insert(10, 2); // CustomEvent
        st.brands.insert(20, 6); // Headers
        st.brands.insert(30, 5); // XMLHttpRequest
        st.fields.insert((10, 0), v1);

        // Subtype dispatch succeeds, unrelated brand traps with IllegalInvocation.
        assert_eq!(st.dispatch_get(16, 1, 0, 10), Ok(v1));
        assert_eq!(
            st.dispatch_get(16, 1, 0, 20),
            Err(JsTrap::TypeError("Illegal invocation".to_string()))
        );
        assert_eq!(
            st.dispatch_set(16, 5, 3, 20, v2),
            Err(JsTrap::TypeError("Illegal invocation".to_string()))
        );

        // Negative Knockout (2): exact-only brand check falsely rejects CustomEvent <: Event.
        assert_eq!(
            st.exact_only_dispatch_get(1, 0, 10),
            Err(JsTrap::TypeError("Illegal invocation".to_string()))
        );
        assert_ne!(st.exact_only_dispatch_get(1, 0, 10), st.dispatch_get(16, 1, 0, 10));

        // Negative Knockout (3): unchecked brand dispatch mutates Headers under XHR setter.
        let mut bad_st = st.clone();
        bad_st.unchecked_dispatch_set(3, 20, v2);
        assert_eq!(bad_st.fields.get(&(20, 3)), Some(&v2));
        assert_ne!(bad_st, st);

        // Disjoint non-Node dispatch commutes cleanly (o1=10 CustomEvent, o2=30 XHR).
        let mut ab = st.clone();
        assert_eq!(ab.dispatch_set(16, 1, 1, 10, v1), Ok(()));
        assert_eq!(ab.dispatch_set(16, 0, 2, 30, v2), Ok(()));
        let mut ba = st.clone();
        assert_eq!(ba.dispatch_set(16, 0, 2, 30, v2), Ok(()));
        assert_eq!(ba.dispatch_set(16, 1, 1, 10, v1), Ok(()));
        assert_eq!(ab, ba);
        assert_eq!(ab.dispatch_get(16, 1, 1, 10), Ok(v1));
        assert_eq!(ab.dispatch_get(16, 5, 2, 30), Ok(v2));
    }

    // 3. Live BrowserTab non-Node WebIDL dispatch & counterfactual separation.
    let s1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    let s2 = s1 ^ 0x2B2B_C4C4;
    assert_ne!(s1, s2);
    let run_non_node_tab = |tag: u64| -> String {
        let mut tab = BrowserTab::new(640, 480);
        tab.load_page(
            "https://non-node.test/",
            "<!doctype html><html><body></body></html>",
            "",
            JsPolicy::default(),
        )
        .expect("load non-node page");
        eval_string(
            &mut tab,
            &format!(
                r#"
                const ev = new Event("ping-{tag:08x}", {{ bubbles: true, cancelable: true }});
                ev.preventDefault();
                const cev = new CustomEvent("custom-{tag:08x}", {{ detail: "{tag:08x}" }});
                const hdr = new Headers();
                hdr.set("X-Tag", "{tag:08x}");
                const usp = new URLSearchParams("k={tag:08x}");
                const xhr = new XMLHttpRequest();
                [
                    ev.type,
                    String(ev.defaultPrevented),
                    cev.detail,
                    String(cev instanceof CustomEvent),
                    String(cev instanceof Event),
                    hdr.get("x-tag"),
                    usp.get("k"),
                    String(xhr instanceof XMLHttpRequest),
                    String(xhr instanceof Event)
                ].join("|")
                "#
            ),
        )
    };
    let live1 = run_non_node_tab(s1);
    let live2 = run_non_node_tab(s2);
    assert_eq!(
        live1,
        format!("ping-{s1:08x}|true|{s1:08x}|true|true|{s1:08x}|{s1:08x}|true|false")
    );
    assert_eq!(
        live2,
        format!("ping-{s2:08x}|true|{s2:08x}|true|true|{s2:08x}|{s2:08x}|true|false")
    );
    assert_ne!(live1, live2);
}

#[test]
fn seam13_arity_guard_and_primordial_isolation_knockout() {
    let mut rng = 0x5EA1_13FF_DEAD_9900u64;

    // 1. Arity guard underflow trap, coercion & 8 PrimordialCore prototype preservation.
    for _ in 0..16 {
        let a1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
        let a2 = a1 ^ 0x6D6D_1212;
        assert_ne!(a1, a2);

        let mut heap = CapHeapModel::new(8);
        let kinds = [CoerceKindModel::DomString, CoerceKindModel::ULong];

        // Arity underflow (< min_arity = 2) traps with TypeError and leaves heap unchanged.
        let before_underflow = heap.clone();
        let underflow = check_arity_and_coerce_model(
            2,
            &kinds,
            &[JsArgValModel::Str(a1)],
            &mut heap,
            12,
            "data",
        );
        assert!(matches!(underflow, Err(JsTrap::TypeError(_))));
        assert_eq!(heap, before_underflow);

        // BigInt / Symbol numeric coercion traps with TypeError and leaves heap unchanged.
        let sym_trap = check_arity_and_coerce_model(
            2,
            &kinds,
            &[JsArgValModel::Str(a1), JsArgValModel::Symbol(7)],
            &mut heap,
            12,
            "data",
        );
        assert!(matches!(sym_trap, Err(JsTrap::TypeError(_))));
        assert_eq!(heap, before_underflow);

        // Sufficient arity on non-primordial succeeds and preserves all 8 PrimordialCore slots.
        let ok1 = check_arity_and_coerce_model(
            2,
            &kinds,
            &[JsArgValModel::Str(a1), JsArgValModel::Int(a2)],
            &mut heap,
            12,
            "data",
        )
        .expect("sufficient arity");
        assert_eq!(ok1, vec![a1, a2 % 4_294_967_296]);
        assert_eq!(heap.props.get(&(12, "data".to_string())), Some(&a1));

        let mut heap2 = CapHeapModel::new(8);
        let ok2 = check_arity_and_coerce_model(
            2,
            &kinds,
            &[JsArgValModel::Str(a2), JsArgValModel::Int(a1)],
            &mut heap2,
            12,
            "data",
        )
        .expect("counterfactual arity");
        assert_ne!(ok1, ok2);

        // Targeting any of the 8 PrimordialCore prototypes (0..8) blocks pollution cleanly.
        for prim_id in 0u32..8 {
            let blocked = check_arity_and_coerce_model(
                1,
                &[CoerceKindModel::UsvString],
                &[JsArgValModel::LoneSurrogate],
                &mut heap,
                prim_id,
                "polluted",
            );
            assert_eq!(blocked, Err(JsTrap::PrototypePollutionBlocked));
            assert!(!heap.props.contains_key(&(prim_id, "polluted".to_string())));
        }

        // Exercise all CoerceKindModel & JsArgValModel variants cleanly.
        let mut heap_all = CapHeapModel::new(8);
        let all_kinds = [
            CoerceKindModel::DomString,
            CoerceKindModel::UsvString,
            CoerceKindModel::Boolean,
            CoerceKindModel::Long,
            CoerceKindModel::ULong,
        ];
        let all_vals = check_arity_and_coerce_model(
            5,
            &all_kinds,
            &[
                JsArgValModel::Str(a1),
                JsArgValModel::LoneSurrogate,
                JsArgValModel::Bool(true),
                JsArgValModel::Null,
                JsArgValModel::Int(a2),
            ],
            &mut heap_all,
            14,
            "all",
        )
        .expect("all coercion kinds");
        assert_eq!(all_vals, vec![a1, 0xFFFD, 1, 0, a2 % 4_294_967_296]);
        let bigint_trap = check_arity_and_coerce_model(
            1,
            &[CoerceKindModel::Long],
            &[JsArgValModel::BigInt(a1)],
            &mut heap_all,
            14,
            "bad_num",
        );
        assert!(matches!(bigint_trap, Err(JsTrap::TypeError(_))));

        // Direct webidl_coerce helper checks with SplitMix64 counterfactuals.
        let usv = dom_string_to_usv("ok\u{FFFD}end");
        assert_eq!(usv, "ok\u{FFFD}end");
        let l1 = f64_to_webidl_long(f64::from(a1 as u32) + 0.75);
        let l2 = f64_to_webidl_long(f64::from(a2 as u32) + 0.75);
        assert_ne!(l1, l2);
        let u1 = f64_to_webidl_ulong(-1.0);
        assert_eq!(u1, u32::MAX);
    }

    // 2. Live BrowserTab verification across all 8 PrimordialCore prototypes + WebIDL isolation.
    let mut tab = BrowserTab::new(640, 480);
    tab.load_page(
        "https://primordial8.test/",
        "<!doctype html><html><body><div id=\"n\"></div></body></html>",
        "",
        JsPolicy::default(),
    )
    .expect("load primordial8 page");

    for attack in [
        "Object.prototype.webidlPoison = 1;",
        "Array.prototype.webidlPoison = 1;",
        "Function.prototype.webidlPoison = 1;",
        "String.prototype.webidlPoison = 1;",
        "Number.prototype.webidlPoison = 1;",
        "Boolean.prototype.webidlPoison = 1;",
        "RegExp.prototype.webidlPoison = 1;",
        "Promise.prototype.webidlPoison = 1;",
    ] {
        assert_eq!(
            tab.eval_zerojs(attack),
            Err(JsTrap::PrototypePollutionBlocked),
            "PrimordialCore mutation must trap: {attack}"
        );
    }

    let c1 = (splitmix64(&mut rng) & 0xFFFF_FFFF) | 1;
    let c2 = c1 ^ 0x3F3F_8181;
    assert_ne!(c1, c2);
    let check_live_arity = |tag: u64| -> String {
        let mut ptab = BrowserTab::new(640, 480);
        ptab.load_page(
            "https://primordial8.test/",
            "<!doctype html><html><body><div id=\"n\"></div></body></html>",
            "",
            JsPolicy::default(),
        )
        .expect("load arity probe page");
        eval_string(
            &mut ptab,
            &format!(
                r#"
                const n = document.getElementById("n");
                n.setAttribute("data-v", "{tag:08x}");
                const ok = n.getAttribute("data-v");
                let errCount = 0;
                try {{ new URL("not_a_valid_url"); }} catch (_e) {{ errCount = errCount + 1; }}
                try {{ new XMLHttpRequest().open("BAD", "/"); }}
                catch (_e) {{ errCount = errCount + 1; }}
                [ok, String(errCount), typeof Object.prototype.webidlPoison].join("|")
                "#
            ),
        )
    };
    let r1 = check_live_arity(c1);
    let r2 = check_live_arity(c2);
    assert_eq!(r1, format!("{c1:08x}|2|undefined"));
    assert_eq!(r2, format!("{c2:08x}|2|undefined"));
    assert_ne!(r1, r2);
}
