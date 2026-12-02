//! Counterfactual SplitMix64 laws for Silent-Swallow Blank-Page detection
//! and async DOM hydration verification across BlindBrowser v0.0.2.6.

#![forbid(unsafe_code)]

use blindbrowser::css_layout::PaintCmd;
use blindbrowser::{BrowserTab, JsPolicy, JsVal};

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    fn range_u32(&mut self, lo: u32, hi: u32) -> u32 {
        let span = hi.saturating_sub(lo).saturating_add(1);
        lo.saturating_add((self.next_u64() % u64::from(span)) as u32)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RenderAudit {
    scripted: bool,
    load_faults: usize,
    paint_cmds: usize,
    text_runs: usize,
    chrome_nonbg_milli: u32,
    silent_blank_hazard: bool,
}

fn count_text_runs(cmds: &[PaintCmd]) -> usize {
    cmds.iter()
        .filter(|cmd| matches!(cmd, PaintCmd::TextRun { .. }))
        .count()
}

fn audit_tab_silent_blank(
    tab: &BrowserTab,
    scripted: bool,
    chrome_nonbg_milli: u32,
) -> RenderAudit {
    let load_faults = tab.load_page_faults().len();
    let paint_cmds = tab.layout().paint_cmds.len();
    let text_runs = count_text_runs(&tab.layout().paint_cmds);
    let silent_blank_hazard = is_silent_blank_hazard(
        scripted,
        load_faults,
        paint_cmds,
        text_runs,
        chrome_nonbg_milli,
    );
    RenderAudit {
        scripted,
        load_faults,
        paint_cmds,
        text_runs,
        chrome_nonbg_milli,
        silent_blank_hazard,
    }
}

fn is_silent_blank_hazard(
    scripted: bool,
    load_faults: usize,
    paint_cmds: usize,
    text_runs: usize,
    chrome_nonbg_milli: u32,
) -> bool {
    scripted
        && load_faults == 0
        && paint_cmds <= 4
        && text_runs == 0
        && chrome_nonbg_milli > 20
}

fn run_scripted_page(url: &str, html: &str) -> BrowserTab {
    let mut tab = BrowserTab::new(1280, 720);
    tab.set_async_fetch_enabled(true);
    tab.set_cooperative_event_loop(true);
    tab.load_page(url, html, "", JsPolicy::browser_default())
        .expect("load scripted page");
    for tick in 1..=4u64 {
        let _ = tab.tick_event_loop(tick * 16, 1280.0, 720.0, 200_000);
        let _ = tab.settle_universal_frame(4);
    }
    tab
}

#[test]
fn splitmix64_async_swallow_blank_hazard_vs_dom_hydration() {
    let mut rng = SplitMix64(0x5630_3032_365F_5342);

    for round in 0..6 {
        let x1 = (rng.next_u64() & 0xFFFF_FFFF) | 1;
        let x2 = x1 ^ 0x4A2B_1103;
        assert_ne!(x1, x2);
        let nonbg_milli = rng.range_u32(45, 620);

        let build_swallow_html = |tag: u64| -> String {
            format!(
                concat!(
                    "<!doctype html><html><body style=\"margin:0;\">",
                    "<div id=\"app\"></div>",
                    "<script>",
                    "window.__swallowed = \"none\";",
                    "async function hydrate() {{",
                    "  try {{",
                    "    const payload = await Promise.resolve({{ tag: \"err_{tag}\" }});",
                    "    const missing = payload.nested;",
                    "    return missing.mount();",
                    "  }} catch (e) {{",
                    "    window.__swallowed = payload_tag_{tag};",
                    "  }}",
                    "}}",
                    "var payload_tag_{tag} = \"caught_{tag}\";",
                    "hydrate();",
                    "</script></body></html>"
                ),
                tag = tag
            )
        };

        let html_swallow_1 = build_swallow_html(x1);
        let html_swallow_2 = build_swallow_html(x2);
        let mut tab_sw_1 = run_scripted_page("https://spa.example.test/sub/a", &html_swallow_1);
        let mut tab_sw_2 = run_scripted_page("https://spa.example.test/sub/b", &html_swallow_2);

        let sw_msg_1 = tab_sw_1
            .eval_zerojs("window.__swallowed")
            .expect("swallow marker 1");
        let sw_msg_2 = tab_sw_2
            .eval_zerojs("window.__swallowed")
            .expect("swallow marker 2");
        assert_eq!(sw_msg_1, JsVal::Str(format!("caught_{x1}")));
        assert_eq!(sw_msg_2, JsVal::Str(format!("caught_{x2}")));
        assert_ne!(sw_msg_1, sw_msg_2);

        let audit_sw_1 = audit_tab_silent_blank(&tab_sw_1, true, nonbg_milli);
        assert_eq!(
            audit_sw_1.load_faults, 0,
            "round {round}: swallowed async catch must keep load_faults == 0"
        );
        assert!(
            audit_sw_1.paint_cmds <= 4,
            "round {round}: empty DOM paint_cmds={} expected <= 4",
            audit_sw_1.paint_cmds
        );
        assert_eq!(audit_sw_1.text_runs, 0, "round {round}: expected 0 text_runs");
        assert!(
            audit_sw_1.silent_blank_hazard,
            "round {round}: expected silent_blank_hazard == true"
        );

        let build_hydrated_html = |tag: u64, box_w: u32| -> String {
            format!(
                concat!(
                    "<!doctype html><html><body style=\"margin:0;\">",
                    "<div id=\"app\"></div>",
                    "<script>",
                    "async function hydrate() {{",
                    "  const model = await Promise.resolve({{",
                    "    title: \"Hydrated Subpage {tag}\",",
                    "    body: \"Rendered item payload {tag}\",",
                    "    meta: \"Status ok {tag}\"",
                    "  }});",
                    "  const root = document.getElementById(\"app\");",
                    "  const card = document.createElement(\"section\");",
                    "  card.setAttribute(\"style\", ",
                    "\"width:{box_w}px;padding:12px;background:#eef2f6;\");",
                    "  const h = document.createElement(\"h1\");",
                    "  h.textContent = model.title;",
                    "  const p1 = document.createElement(\"p\");",
                    "  p1.textContent = model.body;",
                    "  const p2 = document.createElement(\"p\");",
                    "  p2.textContent = model.meta;",
                    "  card.appendChild(h);",
                    "  card.appendChild(p1);",
                    "  card.appendChild(p2);",
                    "  root.appendChild(card);",
                    "}}",
                    "hydrate();",
                    "</script></body></html>"
                ),
                tag = tag,
                box_w = box_w
            )
        };

        let box_w1 = rng.range_u32(280, 520);
        let box_w2 = rng.range_u32(540, 820);
        let tab_ok_1 = run_scripted_page(
            "https://spa.example.test/sub/ok1",
            &build_hydrated_html(x1, box_w1),
        );
        let tab_ok_2 = run_scripted_page(
            "https://spa.example.test/sub/ok2",
            &build_hydrated_html(x2, box_w2),
        );

        let audit_ok_1 = audit_tab_silent_blank(&tab_ok_1, true, nonbg_milli);
        let audit_ok_2 = audit_tab_silent_blank(&tab_ok_2, true, nonbg_milli);

        assert_eq!(audit_ok_1.load_faults, 0);
        assert!(
            audit_ok_1.paint_cmds > 4,
            "round {round}: hydrated paint_cmds={} expected > 4",
            audit_ok_1.paint_cmds
        );
        assert!(
            audit_ok_1.text_runs > 0,
            "round {round}: hydrated text_runs={} expected > 0",
            audit_ok_1.text_runs
        );
        assert!(!audit_ok_1.silent_blank_hazard);
        assert!(!audit_ok_2.silent_blank_hazard);

        assert_ne!(audit_sw_1.silent_blank_hazard, audit_ok_1.silent_blank_hazard);
        assert_ne!(audit_sw_1, audit_ok_1);
        assert_ne!(tab_ok_1.layout().paint_cmds, tab_ok_2.layout().paint_cmds);
    }
}

#[test]
fn splitmix64_async_fetch_catch_swallow_vs_rendered_json() {
    let mut rng = SplitMix64(0x5630_3032_365F_4654);

    for _ in 0..4 {
        let x1 = (rng.next_u64() & 0xFFFF_FFFF) | 1;
        let x2 = x1 ^ 0x1357_2468;
        assert_ne!(x1, x2);
        let nonbg_milli = rng.range_u32(50, 500);

        let run_fetch_case = |swallow: bool, seed_val: u64| -> (BrowserTab, RenderAudit) {
            let mut tab = BrowserTab::new(1280, 720);
            tab.set_async_fetch_enabled(true);
            tab.set_cooperative_event_loop(true);
            let api_url = format!("https://api.example.test/items/{seed_val}.json");
            let html = if swallow {
                format!(
                    concat!(
                        "<!doctype html><html><body style=\"margin:0;\">",
                        "<main id=\"root\"></main>",
                        "<script>",
                        "window.__fetch_err = \"\";",
                        "async function boot() {{",
                        "  try {{",
                        "    const res = await fetch(\"{api_url}\");",
                        "    const data = await res.json();",
                        "    data.missingMethod();",
                        "  }} catch (err) {{",
                        "    window.__fetch_err = \"swallowed_{seed_val}\";",
                        "  }}",
                        "}}",
                        "boot();",
                        "</script></body></html>"
                    ),
                    api_url = api_url,
                    seed_val = seed_val
                )
            } else {
                format!(
                    concat!(
                        "<!doctype html><html><body style=\"margin:0;\">",
                        "<main id=\"root\"></main>",
                        "<script>",
                        "async function boot() {{",
                        "  const res = await fetch(\"{api_url}\");",
                        "  const data = await res.json();",
                        "  const root = document.getElementById(\"root\");",
                        "  const box = document.createElement(\"div\");",
                        "  box.setAttribute(\"style\", ",
                        "\"width:360px;padding:10px;background:#dfe7ef;\");",
                        "  const h2 = document.createElement(\"h2\");",
                        "  h2.textContent = data.heading;",
                        "  const p = document.createElement(\"p\");",
                        "  p.textContent = data.summary;",
                        "  const p2 = document.createElement(\"p\");",
                        "  p2.textContent = data.status;",
                        "  box.appendChild(h2);",
                        "  box.appendChild(p);",
                        "  box.appendChild(p2);",
                        "  root.appendChild(box);",
                        "}}",
                        "boot();",
                        "</script></body></html>"
                    ),
                    api_url = api_url
                )
            };

            tab.load_page(
                "https://api.example.test/page",
                &html,
                "",
                JsPolicy::browser_default(),
            )
            .expect("load fetch page");

            let pending = tab.take_pending_fetches();
            assert_eq!(pending.len(), 1);
            let body = format!(
                "{{\"heading\":\"Crate {seed_val}\",\"summary\":\"Version {seed_val}\",\
                 \"status\":\"Ready {seed_val}\"}}"
            );
            for req in pending {
                tab.resolve_fetch(req.id, 200, vec![], body.as_bytes().to_vec());
            }
            for tick in 1..=4u64 {
                let _ = tab.tick_event_loop(tick * 16, 1280.0, 720.0, 200_000);
                let _ = tab.settle_universal_frame(4);
            }
            let audit = audit_tab_silent_blank(&tab, true, nonbg_milli);
            (tab, audit)
        };

        let (mut sw_tab, sw_audit) = run_fetch_case(true, x1);
        let (ok_tab_1, ok_audit_1) = run_fetch_case(false, x1);
        let (ok_tab_2, ok_audit_2) = run_fetch_case(false, x2);

        let err_marker = sw_tab.eval_zerojs("window.__fetch_err").expect("fetch err");
        assert_eq!(err_marker, JsVal::Str(format!("swallowed_{x1}")));
        assert_eq!(sw_audit.load_faults, 0);
        assert!(sw_audit.paint_cmds <= 4);
        assert_eq!(sw_audit.text_runs, 0);
        assert!(sw_audit.silent_blank_hazard);

        assert_eq!(ok_audit_1.load_faults, 0);
        assert!(ok_audit_1.paint_cmds > 4);
        assert!(ok_audit_1.text_runs > 0);
        assert!(!ok_audit_1.silent_blank_hazard);
        assert!(!ok_audit_2.silent_blank_hazard);

        assert_ne!(sw_audit.silent_blank_hazard, ok_audit_1.silent_blank_hazard);
        assert_ne!(ok_tab_1.layout().paint_cmds, ok_tab_2.layout().paint_cmds);
    }
}

#[test]
fn splitmix64_silent_blank_predicate_boundary_counterfactuals() {
    let mut rng = SplitMix64(0x5630_3032_365F_424E);

    for _ in 0..32 {
        let nonbg_visible = rng.range_u32(21, 900);
        let nonbg_blank = rng.range_u32(0, 20);
        let paint_small = rng.range_u32(0, 4) as usize;
        let paint_rich = rng.range_u32(5, 250) as usize;
        let text_some = rng.range_u32(1, 80) as usize;
        let fault_some = rng.range_u32(1, 5) as usize;

        let positive = is_silent_blank_hazard(true, 0, paint_small, 0, nonbg_visible);
        assert!(positive);

        assert_ne!(
            positive,
            is_silent_blank_hazard(false, 0, paint_small, 0, nonbg_visible)
        );
        assert_ne!(
            positive,
            is_silent_blank_hazard(true, fault_some, paint_small, 0, nonbg_visible)
        );
        assert_ne!(
            positive,
            is_silent_blank_hazard(true, 0, paint_rich, 0, nonbg_visible)
        );
        assert_ne!(
            positive,
            is_silent_blank_hazard(true, 0, paint_small, text_some, nonbg_visible)
        );
        assert_ne!(
            positive,
            is_silent_blank_hazard(true, 0, paint_small, 0, nonbg_blank)
        );
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct HydrationCollapseAudit {
    load_faults: usize,
    paint_0: usize,
    text_0: usize,
    paint_f: usize,
    text_f: usize,
    hydration_collapse: bool,
}

fn is_hydration_collapse(load_faults: usize, text_0: usize, text_f: usize) -> bool {
    load_faults == 0 && text_0 >= 50 && text_f.saturating_mul(4) < text_0
}

fn run_ssr_then_hydrate_audit(url: &str, html: &str) -> (BrowserTab, HydrationCollapseAudit) {
    let mut tab = BrowserTab::new(1280, 720);
    tab.set_async_fetch_enabled(true);
    tab.set_cooperative_event_loop(true);
    tab.load_page(url, html, "", JsPolicy::browser_default())
        .expect("load ssr page");
    let _ = tab.settle_universal_frame(4);
    let paint_0 = tab.layout().paint_cmds.len();
    let text_0 = count_text_runs(&tab.layout().paint_cmds);

    for tick in 1..=4u64 {
        let _ = tab.tick_event_loop(tick * 16, 1280.0, 720.0, 200_000);
        let _ = tab.settle_universal_frame(4);
    }
    let load_faults = tab.load_page_faults().len();
    let paint_f = tab.layout().paint_cmds.len();
    let text_f = count_text_runs(&tab.layout().paint_cmds);
    let hydration_collapse = is_hydration_collapse(load_faults, text_0, text_f);
    let audit = HydrationCollapseAudit {
        load_faults,
        paint_0,
        text_0,
        paint_f,
        text_f,
        hydration_collapse,
    };
    (tab, audit)
}

fn build_ssr_hydration_html(tag: u64, item_count: u32, collapse: bool) -> String {
    let mut items = String::new();
    for idx in 0..item_count {
        items.push_str(&format!(
            "<p class=\"ssr-row\">Row {idx} payload {tag}</p>"
        ));
    }
    let script = if collapse {
        format!(
            concat!(
                "setTimeout(function() {{",
                "  try {{",
                "    var state = {{ tag: \"item_{tag}\" }};",
                "    state.missing.mount();",
                "  }} catch (err) {{",
                "    var root = document.getElementById(\"app\");",
                "    root.innerHTML = \"<p>Unable to load page {tag}.</p>\";",
                "    window.__hyd_marker = \"boundary_{tag}\";",
                "  }}",
                "}}, 0);"
            ),
            tag = tag
        )
    } else {
        format!(
            concat!(
                "setTimeout(function() {{",
                "  var root = document.getElementById(\"app\");",
                "  var extra = document.createElement(\"p\");",
                "  extra.textContent = \"Hydrated live {tag}\";",
                "  root.appendChild(extra);",
                "  window.__hyd_marker = \"hydrated_{tag}\";",
                "}}, 0);"
            ),
            tag = tag
        )
    };
    format!(
        concat!(
            "<!doctype html><html><body style=\"margin:0;\">",
            "<main id=\"app\">{items}</main>",
            "<script>{script}</script></body></html>"
        ),
        items = items,
        script = script
    )
}

#[test]
fn splitmix64_hydration_collapse_error_boundary_vs_healthy_dom() {
    let mut rng = SplitMix64(0x5630_3032_375F_4843);

    for round in 0..4 {
        let x1 = (rng.next_u64() & 0xFFFF_FFFF) | 1;
        let x2 = x1 ^ 0x2468_ACE1;
        assert_ne!(x1, x2);
        let item_count_1 = rng.range_u32(56, 72);
        let item_count_2 = rng.range_u32(74, 92);

        let html_col_1 = build_ssr_hydration_html(x1, item_count_1, true);
        let html_col_2 = build_ssr_hydration_html(x2, item_count_2, true);
        let html_ok_1 = build_ssr_hydration_html(x1, item_count_1, false);
        let html_ok_2 = build_ssr_hydration_html(x2, item_count_2, false);

        let (mut tab_col_1, audit_col_1) =
            run_ssr_then_hydrate_audit("https://ssr.example.test/repo/1", &html_col_1);
        let (mut tab_col_2, audit_col_2) =
            run_ssr_then_hydrate_audit("https://ssr.example.test/repo/2", &html_col_2);
        let (mut tab_ok_1, audit_ok_1) =
            run_ssr_then_hydrate_audit("https://ssr.example.test/repo/ok1", &html_ok_1);
        let (tab_ok_2, audit_ok_2) =
            run_ssr_then_hydrate_audit("https://ssr.example.test/repo/ok2", &html_ok_2);

        let marker_col_1 = tab_col_1
            .eval_zerojs("window.__hyd_marker")
            .expect("collapse marker 1");
        let marker_col_2 = tab_col_2
            .eval_zerojs("window.__hyd_marker")
            .expect("collapse marker 2");
        let marker_ok_1 = tab_ok_1
            .eval_zerojs("window.__hyd_marker")
            .expect("healthy marker 1");
        assert_eq!(marker_col_1, JsVal::Str(format!("boundary_{x1}")));
        assert_eq!(marker_col_2, JsVal::Str(format!("boundary_{x2}")));
        assert_eq!(marker_ok_1, JsVal::Str(format!("hydrated_{x1}")));
        assert_ne!(marker_col_1, marker_col_2);

        assert_eq!(audit_col_1.load_faults, 0);
        assert_eq!(audit_col_2.load_faults, 0);
        assert!(
            audit_col_1.text_0 >= 50,
            "round {round}: expected text_0 >= 50, got {}",
            audit_col_1.text_0
        );
        assert!(
            audit_col_1.text_f * 4 < audit_col_1.text_0,
            "round {round}: expected text_f*4 < text_0 ({} vs {})",
            audit_col_1.text_f,
            audit_col_1.text_0
        );
        assert!(audit_col_1.hydration_collapse);
        assert!(audit_col_2.hydration_collapse);

        assert_eq!(audit_ok_1.load_faults, 0);
        assert!(audit_ok_1.text_0 >= 50);
        assert!(audit_ok_1.text_f >= audit_ok_1.text_0);
        assert!(audit_ok_1.paint_f >= audit_ok_1.paint_0);
        assert!(!audit_ok_1.hydration_collapse);
        assert!(!audit_ok_2.hydration_collapse);

        assert_ne!(audit_col_1.hydration_collapse, audit_ok_1.hydration_collapse);
        assert_ne!(audit_col_1, audit_ok_1);
        assert_ne!(tab_ok_1.layout().paint_cmds, tab_ok_2.layout().paint_cmds);
    }
}

#[test]
fn splitmix64_hydration_collapse_predicate_boundary_counterfactuals() {
    let mut rng = SplitMix64(0x5630_3032_375F_4842);

    for _ in 0..32 {
        let text_0_rich = rng.range_u32(50, 400) as usize;
        let text_0_small = rng.range_u32(0, 49) as usize;
        let collapse_cap = (text_0_rich - 1) / 4;
        let text_f_collapsed = rng.range_u32(0, collapse_cap as u32) as usize;
        let text_f_preserved =
            text_0_rich.div_ceil(4) + rng.range_u32(0, 120) as usize;
        let fault_some = rng.range_u32(1, 5) as usize;

        let positive = is_hydration_collapse(0, text_0_rich, text_f_collapsed);
        assert!(positive);

        assert_ne!(positive, is_hydration_collapse(fault_some, text_0_rich, text_f_collapsed));
        assert_ne!(positive, is_hydration_collapse(0, text_0_small, 0));
        assert_ne!(positive, is_hydration_collapse(0, text_0_rich, text_f_preserved));
    }
}
