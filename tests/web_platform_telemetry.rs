#![forbid(unsafe_code)]

//! Track T6 (K5): Autopoietic Top-10 Global Web Telemetry Oracle.
//!
//! Offline mode (default `cargo test --release --offline --test web_platform_telemetry`):
//!   Runs deterministic representative fixtures across all 10 global web site classes
//!   plus `blindlabs.ai/{,developers/,vpn/}` with zero network calls, proving trap
//!   bucketing `(Kernel, MissingOp, HitCount)`, JSON/Markdown scoreboard emission,
//!   and monotonic wave contraction (`Errors(Wave_{k+1}) < Errors(Wave_k)`).
//!
//! Live corpus mode (`BLINDBROWSER_TELEMETRY=1`):
//!   Fetches live HTML and bounded external `<script src>` bundles across the real
//!   Top-10 Global Web corpus + `blindlabs.ai/{,developers/,vpn/}`, executes them
//!   through `BrowserTab` and isolated `RegVm`, prints the Markdown scoreboard, and
//!   writes JSON + Markdown artifacts to `BLINDBROWSER_TELEMETRY_OUT` (default prefix:
//!   `/tmp/blindbrowser_telemetry_scoreboard`).

use blindbrowser::{
    parse_html5, BrowserTab, FetchHook, JsPolicy, JsTrap, JsVal, RegVm, ScriptTag,
};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::process::Command;
use std::sync::Arc;

#[derive(Clone, Debug)]
struct SiteSpec {
    id: &'static str,
    url: &'static str,
    offline_html: &'static str,
    offline_css: &'static str,
    offline_scripts: &'static [(&'static str, &'static str)],
    offline_fetches: &'static [(&'static str, &'static str)],
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TrapBucket {
    kernel: &'static str,
    missing_op: String,
    hit_count: usize,
    sites: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SiteTelemetry {
    site_id: String,
    url: String,
    fetch_status: String,
    html_bytes: usize,
    inline_total: usize,
    inline_iso_ok: usize,
    external_total: usize,
    external_fetched: usize,
    external_iso_ok: usize,
    tab_seq_ok: usize,
    tab_seq_total: usize,
    traps_non_sec: usize,
    traps_security: usize,
    paint_cmds: usize,
    agent_nodes: usize,
    dom_nodes: usize,
    fuel_used: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Scoreboard {
    mode: String,
    sites: Vec<SiteTelemetry>,
    buckets: Vec<TrapBucket>,
    kernel_totals: BTreeMap<String, usize>,
    total_scripts_iso: usize,
    passed_scripts_iso: usize,
    total_scripts_seq: usize,
    passed_scripts_seq: usize,
    total_non_sec_traps: usize,
    total_sec_traps: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WaveDelta {
    non_sec_trap_delta: i64,
    iso_pass_delta: i64,
    seq_pass_delta: i64,
    contracted_strictly: bool,
}

fn telemetry_policy() -> JsPolicy {
    JsPolicy {
        max_fuel: 200_000,
        max_heap_objects: 65_536,
        max_call_depth: 64,
        ..JsPolicy::default()
    }
}

fn sanitize_ascii(input: &str, max_len: usize) -> String {
    let mut out = String::new();
    for ch in input.chars() {
        if out.len() >= max_len {
            break;
        }
        if ch.is_ascii() && !ch.is_ascii_control() {
            out.push(ch);
        } else if ch == '\n' || ch == '\r' || ch == '\t' {
            out.push(' ');
        } else {
            out.push('?');
        }
    }
    out.trim().to_string()
}

fn normalize_token_detail(msg: &str) -> String {
    let mut out = String::with_capacity(msg.len());
    let bytes = msg.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let rest = msg.get(i..).unwrap_or("");
        let mut matched_tag = None;
        for tag in ["Ident(", "Str(", "Num(", "Template("] {
            if rest.starts_with(tag) {
                matched_tag = Some(tag);
                break;
            }
        }
        if let Some(tag) = matched_tag {
            out.push_str(tag);
            out.push_str("_)");
            i = i.saturating_add(tag.len());
            let mut depth = 1usize;
            let mut in_quote = false;
            let mut escape = false;
            while i < bytes.len() && depth > 0 {
                let b = bytes.get(i).copied().unwrap_or(0);
                i = i.saturating_add(1);
                if in_quote {
                    if escape {
                        escape = false;
                    } else if b == b'\\' {
                        escape = true;
                    } else if b == b'"' {
                        in_quote = false;
                    }
                } else if b == b'"' {
                    in_quote = true;
                } else if b == b'(' {
                    depth = depth.saturating_add(1);
                } else if b == b')' {
                    depth = depth.saturating_sub(1);
                }
            }
        } else {
            let b = bytes.get(i).copied().unwrap_or(b'?');
            if b.is_ascii() && !b.is_ascii_control() {
                out.push(char::from(b));
            } else {
                out.push(' ');
            }
            i = i.saturating_add(1);
        }
    }
    sanitize_ascii(&out, 96)
}

fn classify_trap(trap: &JsTrap) -> (&'static str, String) {
    match trap {
        JsTrap::PrototypePollutionBlocked => ("K5-Security", "PrototypePollutionBlocked".to_string()),
        JsTrap::DynamicCodeForbidden => ("K5-Security", "DynamicCodeForbidden".to_string()),
        JsTrap::EgressBlocked(reason) => {
            let tag = reason.split(':').next().unwrap_or("blocked");
            ("K5-Security", format!("EgressBlocked:{}", sanitize_ascii(tag, 48)))
        }
        JsTrap::FuelExhausted => ("K1-Vm", "FuelExhausted".to_string()),
        JsTrap::HeapLimitExceeded => ("K1-Vm", "HeapLimitExceeded".to_string()),
        JsTrap::CallDepthExceeded => ("K1-Vm", "CallDepthExceeded".to_string()),
        JsTrap::ParseError(msg) => {
            let low = msg.to_ascii_lowercase();
            let norm = normalize_token_detail(msg);
            if low.contains("unexpected byte")
                || low.contains("bad escape")
                || low.contains("unterminated string")
                || low.contains("unterminated template")
                || low.contains("unclosed block comment")
                || low.contains("bad hex")
                || low.contains("bad num")
                || low.contains("regex")
            {
                ("K1-Lex", norm)
            } else {
                ("K1-Parse", norm)
            }
        }
        JsTrap::RuntimeError(msg) => {
            let low = msg.to_ascii_lowercase();
            let norm = sanitize_ascii(msg, 96);
            if low.contains("prop site overflow")
                || low.contains("call site overflow")
                || low.contains("register file overflow")
                || low.contains("jump overflow")
                || low.contains("const pool full")
                || low.contains("sym pool full")
                || low.contains("compiler stack")
                || low.contains("no func builder")
            {
                ("K1-Compile", norm)
            } else if low.contains("mediasource") || low.contains("sourcebuffer") {
                ("K4-Media", norm)
            } else {
                ("K1-Vm", format!("RuntimeError:{norm}"))
            }
        }
        JsTrap::TypeError(msg) => {
            let low = msg.to_ascii_lowercase();
            let norm = sanitize_ascii(msg, 96);
            if low.contains("unknown document.")
                || low.contains("unknown element.")
                || low.contains("unsupported element property")
                || low.contains("disallowed element tag")
                || low.contains("customelements")
                || low.contains("attachshadow")
                || low.contains("mutationobserver")
                || low.contains("resizeobserver")
                || low.contains("intersectionobserver")
                || low.contains("documentfragment")
            {
                ("K2-Dom", norm)
            } else if low.contains("getcomputedstyle") || low.contains("matchmedia") {
                ("K3-Css", norm)
            } else if low.contains("mediasource")
                || low.contains("sourcebuffer")
                || low.contains("htmlvideoelement")
                || low.contains("audio")
                || low.contains("canvas")
            {
                ("K4-Media", norm)
            } else if low.starts_with("unknown window.")
                || low.starts_with("unknown navigator.")
                || low.starts_with("unknown location.")
                || low.starts_with("unknown object.")
                || low.starts_with("unknown array.")
                || low.starts_with("unknown string.")
                || low.starts_with("unknown math.")
                || low.starts_with("unknown json.")
                || low.starts_with("unknown promise.")
                || low.starts_with("unknown crypto.")
                || low.starts_with("unknown map.")
                || low.starts_with("unknown set.")
                || low.starts_with("unknown zero.")
                || low.contains("localstorage")
                || low.contains("sessionstorage")
                || low.contains("xmlhttprequest")
                || low.contains("abortcontroller")
                || low.contains("textencoder")
                || low.contains("textdecoder")
            {
                ("K1-WebApi", norm)
            } else if low.starts_with("not callable:") {
                let kind = norm.split(':').nth(1).unwrap_or("val").trim();
                let short_kind = kind.split('[').next().unwrap_or(kind).trim();
                let tag = if short_kind.is_empty() { "val" } else { short_kind };
                ("K1-Vm", format!("not callable:{tag}"))
            } else {
                ("K1-Vm", norm)
            }
        }
    }
}

fn corpus_specs() -> Vec<SiteSpec> {
    vec![
        SiteSpec {
            id: "youtube",
            url: "https://www.youtube.com/",
            offline_html: r#"<!doctype html><html><body>
              <header id="masthead">YouTube</header>
              <main id="feed"><div id="grid">Loading</div></main>
              <script>
                var ytcfg = { data: { INNERTUBE_CLIENT_NAME: "WEB" }, set: function(k, v) { this.data[k] = v; } };
                ytcfg.set("HL", "en");
                var ytInitialData = { items: [{ id: "v1", title: "Rust Engine 101" }, { id: "v2", title: "Zero-Dep Web" }] };
              </script>
              <script>
                const grid = document.getElementById("grid");
                const srcData = window.ytInitialData || { items: [{ title: "Isolated" }] };
                grid.textContent = "YT:" + srcData.items.map((x) => x.title).join(" | ");
              </script>
            </body></html>"#,
            offline_css: "header{background:#0f0f0f;color:#ffffff;} main{display:flex;}",
            offline_scripts: &[],
            offline_fetches: &[],
        },
        SiteSpec {
            id: "facebook",
            url: "https://www.facebook.com/",
            offline_html: r#"<!doctype html><html><body>
              <div id="fb-root"></div>
              <section id="timeline">Pending</section>
              <script>
                const modules = new Map();
                modules.set("FeedStore", { posts: ["Launch Note", "Systems Update"] });
                const el = document.getElementById("timeline");
                el.textContent = "FB:" + modules.get("FeedStore").posts.join(",");
              </script>
            </body></html>"#,
            offline_css: "#timeline{color:#1c1e21;background:#f0f2f5;}",
            offline_scripts: &[],
            offline_fetches: &[],
        },
        SiteSpec {
            id: "instagram",
            url: "https://www.instagram.com/",
            offline_html: r#"<!doctype html><html><body>
              <main id="ig-feed">Connecting</main>
              <script src="/static/ig_boot.js"></script>
            </body></html>"#,
            offline_css: "#ig-feed{display:grid;}",
            offline_scripts: &[(
                "https://www.instagram.com/static/ig_boot.js",
                r#"fetch("/graphql/feed.json").then((r) => r.json()).then((d) => {
                  const m = document.getElementById("ig-feed");
                  m.textContent = "IG:" + d.edges.map((e) => e.caption).join("/");
                });"#,
            )],
            offline_fetches: &[(
                "https://www.instagram.com/graphql/feed.json",
                r#"{"edges":[{"caption":"Alps"},{"caption":"Studio"}]}"#,
            )],
        },
        SiteSpec {
            id: "x",
            url: "https://x.com/",
            offline_html: r#"<!doctype html><html><body>
              <div id="react-root">Init</div>
              <script>
                const state = JSON.parse('{"tweets":["Zero-dep JS","Fast Layout"]}');
                const root = document.getElementById("react-root");
                root.textContent = "X:" + state.tweets.join(" / ");
              </script>
            </body></html>"#,
            offline_css: "#react-root{background:#000000;color:#e7e9ea;}",
            offline_scripts: &[],
            offline_fetches: &[],
        },
        SiteSpec {
            id: "reddit",
            url: "https://www.reddit.com/",
            offline_html: r#"<!doctype html><html><body>
              <div id="shreddit-feed">Loading</div>
              <script>
                class PostCard {
                  constructor(sub, title) { this.sub = sub; this.title = title; }
                  label() { return this.sub + ":" + this.title; }
                }
                const c = new PostCard("r/rust", "Pure Rust Browser");
                document.getElementById("shreddit-feed").textContent = c.label();
              </script>
            </body></html>"#,
            offline_css: "#shreddit-feed{padding:8px;}",
            offline_scripts: &[],
            offline_fetches: &[],
        },
        SiteSpec {
            id: "github",
            url: "https://github.com/",
            offline_html: r#"<!doctype html><html><body>
              <main id="repo-list">Empty</main>
              <script>
                const repos = ["blindbrowser", "zero-check", "blindos"];
                const out = repos.filter((r) => r.length > 5).join(", ");
                document.getElementById("repo-list").textContent = "GH:" + out;
              </script>
            </body></html>"#,
            offline_css: "#repo-list{color:#c9d1d9;background:#0d1117;}",
            offline_scripts: &[],
            offline_fetches: &[],
        },
        SiteSpec {
            id: "wikipedia",
            url: "https://en.wikipedia.org/wiki/Rust_(programming_language)",
            offline_html: r#"<!doctype html><html><body>
              <h1 id="firstHeading">Rust (programming language)</h1>
              <div id="mw-content">Memory-safe systems language.</div>
              <script>
                var RLQ = [];
                RLQ.push(() => {
                  const h = document.getElementById("firstHeading");
                  h.textContent = "Wikipedia: Rust";
                });
                RLQ.forEach((fn) => fn());
              </script>
            </body></html>"#,
            offline_css: "#firstHeading{font-size:24px;}",
            offline_scripts: &[],
            offline_fetches: &[],
        },
        SiteSpec {
            id: "amazon",
            url: "https://www.amazon.com/",
            offline_html: r#"<!doctype html><html><body>
              <div id="nav-belt">Amazon</div>
              <div id="deals">Wait</div>
              <script>
                const prices = [19, 42, 85];
                const total = prices.reduce((acc, x) => acc + x, 0);
                document.getElementById("deals").textContent = "AMZ:sum=" + total;
              </script>
            </body></html>"#,
            offline_css: "#nav-belt{background:#131921;color:#ffffff;}",
            offline_scripts: &[],
            offline_fetches: &[],
        },
        SiteSpec {
            id: "google",
            url: "https://www.google.com/",
            offline_html: r#"<!doctype html><html><body>
              <form action="/search"><input id="q" type="text" value="blindbrowser"><button type="submit">Search</button></form>
              <div id="g-status">Ready</div>
              <script>
                var google = { kEI: "abc123" };
                document.getElementById("g-status").textContent = "GOOG:" + google.kEI;
              </script>
            </body></html>"#,
            offline_css: "form{display:flex;}",
            offline_scripts: &[],
            offline_fetches: &[],
        },
        SiteSpec {
            id: "blindlabs_home",
            url: "https://blindlabs.ai/",
            offline_html: r#"<!doctype html><html><body>
              <h1>Blind Labs</h1>
              <p id="tagline">Encrypted Compute</p>
              <script>
                document.getElementById("tagline").textContent = "Blind Labs: " + location.hostname;
              </script>
            </body></html>"#,
            offline_css: "body{background:#070b1a;color:#f8fafc;}",
            offline_scripts: &[],
            offline_fetches: &[],
        },
        SiteSpec {
            id: "blindlabs_dev",
            url: "https://blindlabs.ai/developers/",
            offline_html: r#"<!doctype html><html><body>
              <div id="studio-status">Booting</div>
              <script src="/developers/studio_boot.js"></script>
            </body></html>"#,
            offline_css: "#studio-status{color:#38bdf8;}",
            offline_scripts: &[(
                "https://blindlabs.ai/developers/studio_boot.js",
                r#"Promise.resolve("SQL+PGWire:5432").then((v) => {
                  document.getElementById("studio-status").textContent = "DEV:" + v;
                });"#,
            )],
            offline_fetches: &[],
        },
        SiteSpec {
            id: "blindlabs_vpn",
            url: "https://blindlabs.ai/vpn/",
            offline_html: r#"<!doctype html><html><body>
              <div id="vpn-meter">Idle</div>
              <script>
                const samples = [120, 145, 160];
                const avg = Math.floor(samples.reduce((a, b) => a + b, 0) / samples.length);
                document.getElementById("vpn-meter").textContent = "VPN:" + avg + "Mbps";
              </script>
            </body></html>"#,
            offline_css: "#vpn-meter{color:#22c55e;}",
            offline_scripts: &[],
            offline_fetches: &[],
        },
    ]
}

fn resolve_script_url(base_url: &str, src: &str) -> String {
    let s = src.trim();
    if s.starts_with("https://") || s.starts_with("http://") {
        return s.to_string();
    }
    if let Some(rest) = s.strip_prefix("//") {
        return format!("https://{rest}");
    }
    let after_scheme = base_url
        .split_once("://")
        .map(|(_, r)| r)
        .unwrap_or(base_url);
    let scheme = base_url
        .split_once("://")
        .map(|(sc, _)| sc)
        .unwrap_or("https");
    let no_q = after_scheme.split(['?', '#']).next().unwrap_or(after_scheme);
    let (host, path) = match no_q.find('/') {
        Some(idx) => (&no_q[..idx], &no_q[idx..]),
        None => (no_q, "/"),
    };
    if s.starts_with('/') {
        format!("{scheme}://{host}{s}")
    } else {
        let dir = match path.rfind('/') {
            Some(idx) => &path[..=idx],
            None => "/",
        };
        format!("{scheme}://{host}{dir}{s}")
    }
}

fn fetch_live_url(url: &str, max_bytes: usize) -> Result<(String, String), String> {
    let out = Command::new("curl")
        .args([
            "-sS",
            "-L",
            "--compressed",
            "--max-time",
            "12",
            "--connect-timeout",
            "6",
            "--max-filesize",
            &max_bytes.to_string(),
            "-A",
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36",
            "-H",
            "Accept: text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
            "-H",
            "Accept-Language: en-US,en;q=0.9",
            "-w",
            "\n__BLIND_STATUS__:%{http_code} %{url_effective}",
            url,
        ])
        .output()
        .map_err(|e| format!("curl_spawn:{e}"))?;
    if !out.status.success() {
        let stderr = sanitize_ascii(&String::from_utf8_lossy(&out.stderr), 80);
        return Err(format!("curl_exit:{stderr}"));
    }
    let raw = String::from_utf8_lossy(&out.stdout);
    let marker = "\n__BLIND_STATUS__:";
    let Some(pos) = raw.rfind(marker) else {
        return Err("missing_status_marker".to_string());
    };
    let body = raw.get(..pos).unwrap_or("").to_string();
    let meta = raw.get(pos.saturating_add(marker.len())..).unwrap_or("").trim();
    let mut parts = meta.splitn(2, ' ');
    let code_str = parts.next().unwrap_or("000");
    let eff_url = parts.next().unwrap_or(url).trim().to_string();
    let code = code_str.parse::<u16>().unwrap_or(0);
    if !(200..400).contains(&code) {
        return Err(format!("http_{code}"));
    }
    Ok((eff_url, body))
}

struct BucketAccumulator {
    counts: BTreeMap<(&'static str, String), (usize, BTreeSet<String>)>,
}

impl BucketAccumulator {
    fn new() -> Self {
        Self { counts: BTreeMap::new() }
    }

    fn record(&mut self, kernel: &'static str, op: String, site_id: &str) {
        let entry = self
            .counts
            .entry((kernel, op))
            .or_insert_with(|| (0, BTreeSet::new()));
        entry.0 = entry.0.saturating_add(1);
        entry.1.insert(site_id.to_string());
    }

    fn into_sorted_buckets(self) -> Vec<TrapBucket> {
        let mut out: Vec<TrapBucket> = self
            .counts
            .into_iter()
            .map(|((kernel, missing_op), (hit_count, sites))| TrapBucket {
                kernel,
                missing_op,
                hit_count,
                sites: sites.into_iter().collect(),
            })
            .collect();
        out.sort_by(|a, b| {
            b.hit_count
                .cmp(&a.hit_count)
                .then_with(|| a.kernel.cmp(b.kernel))
                .then_with(|| a.missing_op.cmp(&b.missing_op))
        });
        out
    }
}

fn evaluate_site_corpus(
    site_url: (&str, &str),
    html_css: (&str, &str),
    ext_map: BTreeMap<String, String>,
    fetch_map: BTreeMap<String, String>,
    fetch_status: String,
    acc: &mut BucketAccumulator,
) -> SiteTelemetry {
    let (site_id, url) = site_url;
    let (html, css) = html_css;
    let parsed = parse_html5(html);
    let mut inline_total = 0usize;
    let mut inline_iso_ok = 0usize;
    let mut external_total = 0usize;
    let mut external_fetched = 0usize;
    let mut external_iso_ok = 0usize;
    let mut traps_non_sec = 0usize;
    let mut traps_security = 0usize;

    let fetch_arc = Arc::new(fetch_map);
    let make_fetch_hook = || {
        let fetch_reader = Arc::clone(&fetch_arc);
        FetchHook::new(move |u: &str| {
            fetch_reader
                .get(u)
                .cloned()
                .ok_or_else(|| format!("unfetched:{u}"))
        })
    };

    let mut seen_ext: BTreeSet<String> = BTreeSet::new();
    for tag in &parsed.script_tags {
        match tag {
            ScriptTag::Inline(src) => {
                inline_total = inline_total.saturating_add(1);
                let mut d = parsed.clone();
                let mut vm = RegVm::new(telemetry_policy());
                vm.set_page_url(url);
                vm.set_fetch_hook(Some(make_fetch_hook()));
                match vm.eval_ts_with_doc(src, Some(&mut d)) {
                    Ok(_) => {
                        inline_iso_ok = inline_iso_ok.saturating_add(1);
                    }
                    Err(trap) => {
                        let (k, op) = classify_trap(&trap);
                        if k == "K5-Security" {
                            traps_security = traps_security.saturating_add(1);
                        } else {
                            traps_non_sec = traps_non_sec.saturating_add(1);
                        }
                        acc.record(k, op, site_id);
                    }
                }
            }
            ScriptTag::External(src_url) => {
                external_total = external_total.saturating_add(1);
                let resolved = resolve_script_url(url, src_url);
                if !seen_ext.insert(resolved.clone()) {
                    continue;
                }
                if let Some(js) = ext_map.get(&resolved) {
                    external_fetched = external_fetched.saturating_add(1);
                    let mut d = parsed.clone();
                    let mut vm = RegVm::new(telemetry_policy());
                    vm.set_page_url(url);
                    vm.set_fetch_hook(Some(make_fetch_hook()));
                    match vm.eval_ts_with_doc(js, Some(&mut d)) {
                        Ok(_) => {
                            external_iso_ok = external_iso_ok.saturating_add(1);
                        }
                        Err(trap) => {
                            let (k, op) = classify_trap(&trap);
                            if k == "K5-Security" {
                                traps_security = traps_security.saturating_add(1);
                            } else {
                                traps_non_sec = traps_non_sec.saturating_add(1);
                            }
                            acc.record(k, op, site_id);
                        }
                    }
                }
            }
        }
    }

    let ext_arc = Arc::new(ext_map);
    let mut tab = BrowserTab::new(1280, 720);
    let ext_reader = Arc::clone(&ext_arc);
    tab.set_script_loader(FetchHook::new(move |u: &str| {
        ext_reader
            .get(u)
            .cloned()
            .ok_or_else(|| format!("unfetched:{u}"))
    }));
    tab.set_fetch_hook(make_fetch_hook());

    let (tab_seq_ok, paint_cmds, agent_nodes, fuel_used) =
        match tab.load_page(url, html, css, telemetry_policy()) {
            Ok(report) => (
                report.scripts_executed,
                report.paint_cmd_count,
                report.agent_node_count,
                report.fuel_used,
            ),
            Err(_) => {
                traps_non_sec = traps_non_sec.saturating_add(1);
                acc.record("K1-Vm", "tab_load_page_error".to_string(), site_id);
                (0, 0, 0, 0)
            }
        };

    let tab_seq_total = inline_total.saturating_add(external_fetched);
    if parsed.nodes.len() > 2 && paint_cmds == 0 {
        traps_non_sec = traps_non_sec.saturating_add(1);
        acc.record("K3-Css", "empty_paint_cmds_on_nonempty_dom".to_string(), site_id);
    }

    SiteTelemetry {
        site_id: site_id.to_string(),
        url: url.to_string(),
        fetch_status,
        html_bytes: html.len(),
        inline_total,
        inline_iso_ok,
        external_total,
        external_fetched,
        external_iso_ok,
        tab_seq_ok,
        tab_seq_total,
        traps_non_sec,
        traps_security,
        paint_cmds,
        agent_nodes,
        dom_nodes: tab.document().nodes.len(),
        fuel_used,
    }
}

fn finalize_scoreboard(
    mode: &str,
    sites: Vec<SiteTelemetry>,
    acc: BucketAccumulator,
) -> Scoreboard {
    let buckets = acc.into_sorted_buckets();
    let mut kernel_totals: BTreeMap<String, usize> = BTreeMap::new();
    for b in &buckets {
        let entry = kernel_totals.entry(b.kernel.to_string()).or_insert(0);
        *entry = entry.saturating_add(b.hit_count);
    }
    let mut total_scripts_iso = 0usize;
    let mut passed_scripts_iso = 0usize;
    let mut total_scripts_seq = 0usize;
    let mut passed_scripts_seq = 0usize;
    let mut total_non_sec_traps = 0usize;
    let mut total_sec_traps = 0usize;
    for s in &sites {
        total_scripts_iso = total_scripts_iso
            .saturating_add(s.inline_total)
            .saturating_add(s.external_fetched);
        passed_scripts_iso = passed_scripts_iso
            .saturating_add(s.inline_iso_ok)
            .saturating_add(s.external_iso_ok);
        total_scripts_seq = total_scripts_seq.saturating_add(s.tab_seq_total);
        passed_scripts_seq = passed_scripts_seq.saturating_add(s.tab_seq_ok);
        total_non_sec_traps = total_non_sec_traps.saturating_add(s.traps_non_sec);
        total_sec_traps = total_sec_traps.saturating_add(s.traps_security);
    }
    Scoreboard {
        mode: mode.to_string(),
        sites,
        buckets,
        kernel_totals,
        total_scripts_iso,
        passed_scripts_iso,
        total_scripts_seq,
        passed_scripts_seq,
        total_non_sec_traps,
        total_sec_traps,
    }
}

fn run_offline_scoreboard(specs: &[SiteSpec]) -> Scoreboard {
    let mut acc = BucketAccumulator::new();
    let mut sites = Vec::with_capacity(specs.len());
    for spec in specs {
        let mut ext_map = BTreeMap::new();
        for &(k, v) in spec.offline_scripts {
            ext_map.insert(k.to_string(), v.to_string());
        }
        let mut fetch_map = BTreeMap::new();
        for &(k, v) in spec.offline_fetches {
            fetch_map.insert(k.to_string(), v.to_string());
        }
        let tel = evaluate_site_corpus(
            (spec.id, spec.url),
            (spec.offline_html, spec.offline_css),
            ext_map,
            fetch_map,
            "offline_fixture".to_string(),
            &mut acc,
        );
        sites.push(tel);
    }
    finalize_scoreboard("offline", sites, acc)
}

fn run_live_scoreboard(specs: &[SiteSpec]) -> Scoreboard {
    let mut acc = BucketAccumulator::new();
    let mut sites = Vec::with_capacity(specs.len());
    for spec in specs {
        match fetch_live_url(spec.url, 4 * 1024 * 1024) {
            Ok((eff_url, html)) => {
                let parsed = parse_html5(&html);
                let mut ext_map = BTreeMap::new();
                let mut fetched_ext = 0usize;
                for tag in &parsed.script_tags {
                    if fetched_ext >= 3 {
                        break;
                    }
                    if let ScriptTag::External(src) = tag {
                        let resolved = resolve_script_url(&eff_url, src);
                        if ext_map.contains_key(&resolved) {
                            continue;
                        }
                        if resolved.contains("..") || resolved.to_ascii_lowercase().contains("tok_") {
                            continue;
                        }
                        if let Ok((_, js_body)) = fetch_live_url(&resolved, 1024 * 1024) {
                            ext_map.insert(resolved, js_body);
                            fetched_ext = fetched_ext.saturating_add(1);
                        }
                    }
                }
                let tel = evaluate_site_corpus(
                    (spec.id, &eff_url),
                    (&html, ""),
                    ext_map,
                    BTreeMap::new(),
                    "live_200".to_string(),
                    &mut acc,
                );
                sites.push(tel);
            }
            Err(err) => {
                acc.record("K5-Net", sanitize_ascii(&err, 64), spec.id);
                sites.push(SiteTelemetry {
                    site_id: spec.id.to_string(),
                    url: spec.url.to_string(),
                    fetch_status: sanitize_ascii(&err, 48),
                    html_bytes: 0,
                    inline_total: 0,
                    inline_iso_ok: 0,
                    external_total: 0,
                    external_fetched: 0,
                    external_iso_ok: 0,
                    tab_seq_ok: 0,
                    tab_seq_total: 0,
                    traps_non_sec: 0,
                    traps_security: 0,
                    paint_cmds: 0,
                    agent_nodes: 0,
                    dom_nodes: 0,
                    fuel_used: 0,
                });
            }
        }
    }
    finalize_scoreboard("live", sites, acc)
}

fn compare_waves(prev: &Scoreboard, next: &Scoreboard) -> WaveDelta {
    let non_sec_trap_delta =
        (next.total_non_sec_traps as i64) - (prev.total_non_sec_traps as i64);
    let iso_pass_delta =
        (next.passed_scripts_iso as i64) - (prev.passed_scripts_iso as i64);
    let seq_pass_delta =
        (next.passed_scripts_seq as i64) - (prev.passed_scripts_seq as i64);
    let contracted_strictly = non_sec_trap_delta < 0
        || (non_sec_trap_delta == 0 && (iso_pass_delta > 0 || seq_pass_delta > 0));
    WaveDelta {
        non_sec_trap_delta,
        iso_pass_delta,
        seq_pass_delta,
        contracted_strictly,
    }
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len().saturating_add(4));
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_ascii() && !c.is_ascii_control() => out.push(c),
            _ => out.push('?'),
        }
    }
    out
}

fn render_scoreboard_json(sb: &Scoreboard) -> String {
    let mut out = String::new();
    out.push_str("{\n");
    out.push_str(&format!("  \"mode\": \"{}\",\n", json_escape(&sb.mode)));
    out.push_str(&format!(
        "  \"summary\": {{\"iso_ok\": {}, \"iso_total\": {}, \"seq_ok\": {}, \"seq_total\": {}, \"non_sec_traps\": {}, \"sec_traps\": {}}},\n",
        sb.passed_scripts_iso,
        sb.total_scripts_iso,
        sb.passed_scripts_seq,
        sb.total_scripts_seq,
        sb.total_non_sec_traps,
        sb.total_sec_traps
    ));
    out.push_str("  \"kernels\": {");
    for (idx, (k, v)) in sb.kernel_totals.iter().enumerate() {
        if idx > 0 {
            out.push_str(", ");
        }
        out.push_str(&format!("\"{}\": {}", json_escape(k), v));
    }
    out.push_str("},\n");
    out.push_str("  \"sites\": [\n");
    for (idx, s) in sb.sites.iter().enumerate() {
        let comma = if idx + 1 < sb.sites.len() { "," } else { "" };
        out.push_str(&format!(
            "    {{\"site\": \"{}\", \"url\": \"{}\", \"status\": \"{}\", \"html_bytes\": {}, \"inline_ok\": {}, \"inline_total\": {}, \"ext_ok\": {}, \"ext_fetched\": {}, \"ext_total\": {}, \"seq_ok\": {}, \"seq_total\": {}, \"traps_non_sec\": {}, \"traps_sec\": {}, \"paint_cmds\": {}, \"agent_nodes\": {}, \"dom_nodes\": {}, \"fuel\": {}}}{}\n",
            json_escape(&s.site_id),
            json_escape(&s.url),
            json_escape(&s.fetch_status),
            s.html_bytes,
            s.inline_iso_ok,
            s.inline_total,
            s.external_iso_ok,
            s.external_fetched,
            s.external_total,
            s.tab_seq_ok,
            s.tab_seq_total,
            s.traps_non_sec,
            s.traps_security,
            s.paint_cmds,
            s.agent_nodes,
            s.dom_nodes,
            s.fuel_used,
            comma
        ));
    }
    out.push_str("  ],\n");
    out.push_str("  \"buckets\": [\n");
    for (idx, b) in sb.buckets.iter().enumerate() {
        let comma = if idx + 1 < sb.buckets.len() { "," } else { "" };
        let sites_str = b
            .sites
            .iter()
            .map(|x| format!("\"{}\"", json_escape(x)))
            .collect::<Vec<_>>()
            .join(", ");
        out.push_str(&format!(
            "    {{\"kernel\": \"{}\", \"missing_op\": \"{}\", \"hits\": {}, \"sites\": [{}]}}{}\n",
            json_escape(b.kernel),
            json_escape(&b.missing_op),
            b.hit_count,
            sites_str,
            comma
        ));
    }
    out.push_str("  ]\n");
    out.push_str("}\n");
    out
}

fn render_scoreboard_markdown(sb: &Scoreboard) -> String {
    let mut out = String::new();
    out.push_str(&format!(
        "# BlindBrowser Top-10 Global Web Telemetry Scoreboard ({})\n\n",
        sb.mode
    ));
    out.push_str(&format!(
        "- Isolated Scripts Passed: `{}/{}`\n- Sequential Tab Scripts Passed: `{}/{}`\n- Non-Security Traps: `{}` | Security Fail-Closed Traps: `{}`\n\n",
        sb.passed_scripts_iso,
        sb.total_scripts_iso,
        sb.passed_scripts_seq,
        sb.total_scripts_seq,
        sb.total_non_sec_traps,
        sb.total_sec_traps
    ));
    out.push_str("## Per-Site Telemetry\n\n");
    out.push_str("| Site | Status | HTML B | Inline Iso | Ext Iso/Fetched/Tot | Tab Seq | Traps | Sec | Paint | Agent | Fuel |\n");
    out.push_str("| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |\n");
    for s in &sb.sites {
        out.push_str(&format!(
            "| {} | {} | {} | {}/{} | {}/{}/{} | {}/{} | {} | {} | {} | {} | {} |\n",
            s.site_id,
            s.fetch_status,
            s.html_bytes,
            s.inline_iso_ok,
            s.inline_total,
            s.external_iso_ok,
            s.external_fetched,
            s.external_total,
            s.tab_seq_ok,
            s.tab_seq_total,
            s.traps_non_sec,
            s.traps_security,
            s.paint_cmds,
            s.agent_nodes,
            s.fuel_used
        ));
    }
    out.push_str("\n## Kernel Rollup\n\n");
    out.push_str("| Kernel | Hits |\n| :--- | ---: |\n");
    for (k, v) in &sb.kernel_totals {
        out.push_str(&format!("| {} | {} |\n", k, v));
    }
    out.push_str("\n## Ranked (Kernel, MissingOp, HitCount)\n\n");
    out.push_str("| Rank | Kernel | MissingOp | Hits | Sites |\n");
    out.push_str("| ---: | :--- | :--- | ---: | :--- |\n");
    for (idx, b) in sb.buckets.iter().take(25).enumerate() {
        let op_cell = b.missing_op.replace('|', "/");
        out.push_str(&format!(
            "| {} | {} | `{}` | {} | {} |\n",
            idx + 1,
            b.kernel,
            op_cell,
            b.hit_count,
            b.sites.join(", ")
        ));
    }
    out
}

#[test]
fn offline_top10_corpus_is_deterministic_ascii_and_valid_json() {
    let specs = corpus_specs();
    assert_eq!(specs.len(), 12, "expected 10 global site classes (12 URLs with blindlabs.ai/*)");

    let sb_a = run_offline_scoreboard(&specs);
    let sb_b = run_offline_scoreboard(&specs);
    assert_eq!(sb_a, sb_b, "offline telemetry scoreboard must be 100% deterministic");
    assert_eq!(sb_a.total_non_sec_traps, 0, "baseline offline fixtures should pass cleanly: {sb_a:?}");
    assert_eq!(sb_a.passed_scripts_iso, sb_a.total_scripts_iso);
    assert_eq!(sb_a.passed_scripts_seq, sb_a.total_scripts_seq);
    assert!(sb_a.sites.iter().all(|s| s.paint_cmds > 0), "every site must emit paint commands");

    let json = render_scoreboard_json(&sb_a);
    let md = render_scoreboard_markdown(&sb_a);
    assert!(json.is_ascii(), "JSON scoreboard must be 100% 7-bit ASCII");
    assert!(md.is_ascii(), "Markdown scoreboard must be 100% 7-bit ASCII");
    assert!(md.contains("| youtube |"));
    assert!(md.contains("| blindlabs_dev |"));
    assert!(md.contains("| blindlabs_vpn |"));

    // Prove the emitted JSON parses cleanly through RegVm's own JSON.parse
    let mut vm = RegVm::new(telemetry_policy());
    let parse_src = format!(
        "const obj = JSON.parse({json:?}); obj.mode + ':' + obj.sites.length + ':' + obj.summary.iso_ok"
    );
    let val = vm.eval_ts(&parse_src).expect("emitted JSON must parse cleanly in RegVm");
    assert_eq!(
        vm.word_to_jsval(val),
        JsVal::Str(format!("offline:12:{}", sb_a.passed_scripts_iso))
    );
}

#[test]
fn counterfactual_trap_bucketing_and_monotonic_wave_contraction() {
    let clean_specs = corpus_specs();
    let wave_clean = run_offline_scoreboard(&clean_specs);

    // Inject known multi-kernel traps into a wave-N corpus snapshot
    let mut wave_n_specs = clean_specs.clone();
    wave_n_specs[0].offline_html = r#"<!doctype html><html><body>
      <div id="grid">YT</div>
      <script>const bad_lex = \u0041;</script>
      <script>function F() {} const x = new F();</script>
      <script>document.unknownDomOp("x");</script>
      <script>const o = {}; o["__proto__"] = 1;</script>
      <script>window.unknownWebApi();</script>
    </body></html>"#;

    let wave_n = run_offline_scoreboard(&wave_n_specs);
    assert!(wave_n.total_non_sec_traps >= 3, "expected injected non-security traps: {wave_n:?}");
    assert_eq!(wave_n.total_sec_traps, 1, "expected 1 security fail-closed trap");

    let kernels: BTreeSet<&'static str> = wave_n.buckets.iter().map(|b| b.kernel).collect();
    assert!(kernels.contains("K1-Lex"), "missing K1-Lex bucket: {:?}", wave_n.buckets);
    assert!(kernels.contains("K2-Dom"), "missing K2-Dom bucket: {:?}", wave_n.buckets);
    assert!(kernels.contains("K5-Security"), "missing K5-Security bucket: {:?}", wave_n.buckets);
    assert!(
        kernels.contains("K1-WebApi") || kernels.contains("K1-Vm"),
        "missing K1-WebApi/K1-Vm bucket: {:?}",
        wave_n.buckets
    );

    // Counterfactual: injected traps strictly mutate JSON and Markdown scoreboards
    assert_ne!(
        render_scoreboard_json(&wave_n),
        render_scoreboard_json(&wave_clean),
        "injected traps must mutate JSON scoreboard"
    );
    assert_ne!(
        render_scoreboard_markdown(&wave_n),
        render_scoreboard_markdown(&wave_clean),
        "injected traps must mutate Markdown scoreboard"
    );

    // Monotonic Wave Contraction Law: Wave N -> Wave Clean contracts strictly;
    // Wave Clean -> Wave N regresses (must NOT report contraction).
    let improving = compare_waves(&wave_n, &wave_clean);
    let regressing = compare_waves(&wave_clean, &wave_n);
    let stagnant = compare_waves(&wave_n, &wave_n);
    assert!(improving.contracted_strictly, "fixing traps must satisfy strict contraction: {improving:?}");
    assert!(improving.non_sec_trap_delta < 0);
    assert!(!regressing.contracted_strictly, "adding traps must fail contraction: {regressing:?}");
    assert!(!stagnant.contracted_strictly, "stagnant wave must fail strict contraction: {stagnant:?}");
    assert_ne!(improving.contracted_strictly, regressing.contracted_strictly);
}

#[test]
fn live_top10_global_web_telemetry_oracle() {
    if env::var("BLINDBROWSER_TELEMETRY").ok().as_deref() != Some("1") {
        return;
    }
    let specs = corpus_specs();
    let sb = run_live_scoreboard(&specs);
    let json = render_scoreboard_json(&sb);
    let md = render_scoreboard_markdown(&sb);
    assert!(json.is_ascii(), "live JSON scoreboard must be 100% 7-bit ASCII");
    assert!(md.is_ascii(), "live Markdown scoreboard must be 100% 7-bit ASCII");
    assert_eq!(sb.sites.len(), specs.len());
    assert!(
        sb.sites.iter().any(|s| s.fetch_status == "live_200" && s.html_bytes > 0),
        "expected at least one live site fetch to succeed: {md}"
    );

    let prefix = env::var("BLINDBROWSER_TELEMETRY_OUT")
        .unwrap_or_else(|_| "/tmp/blindbrowser_telemetry_scoreboard".to_string());
    let json_path = format!("{prefix}.json");
    let md_path = format!("{prefix}.md");
    fs::write(&json_path, &json).expect("write telemetry json");
    fs::write(&md_path, &md).expect("write telemetry md");
    println!("{md}");
    println!("ARTIFACTS: json={json_path} md={md_path}");
}
