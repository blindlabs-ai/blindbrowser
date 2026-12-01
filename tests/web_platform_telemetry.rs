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

use blindbrowser::agent_dom::{decode_data_js_url, resolve_script_url};
use blindbrowser::{
    parse_html5, BrowserTab, FetchHook, JsPolicy, JsTrap, JsVal, RegVm, ScriptTag,
};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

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

const MAX_EXT_PER_SITE: usize = 3;

fn is_http_or_https(url: &str) -> bool {
    url.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("http://"))
        || url.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://"))
}

fn is_data_url(url: &str) -> bool {
    url.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:"))
}

fn is_allowed_external_script_mime(mime: &str) -> bool {
    let essence = mime.split(';').next().unwrap_or("").trim();
    if essence.is_empty() {
        return true;
    }
    essence.eq_ignore_ascii_case("text/javascript")
        || essence.eq_ignore_ascii_case("application/javascript")
        || essence.eq_ignore_ascii_case("application/ecmascript")
        || essence.eq_ignore_ascii_case("text/ecmascript")
        || essence.eq_ignore_ascii_case("application/x-javascript")
        || essence.eq_ignore_ascii_case("text/x-javascript")
        || essence.eq_ignore_ascii_case("text/zerojs")
}

struct JsonPayloadScanner<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonPayloadScanner<'a> {
    fn new(raw: &'a str) -> Self {
        let trimmed = raw.trim_start_matches('\u{feff}').trim();
        Self { bytes: trimmed.as_bytes(), pos: 0 }
    }

    fn skip_ws(&mut self) {
        while let Some(&b) = self.bytes.get(self.pos) {
            if matches!(b, b' ' | b'\t' | b'\r' | b'\n') {
                self.pos = self.pos.saturating_add(1);
            } else {
                break;
            }
        }
    }

    fn scan_string(&mut self) -> bool {
        if self.bytes.get(self.pos) != Some(&b'"') {
            return false;
        }
        self.pos = self.pos.saturating_add(1);
        while let Some(&b) = self.bytes.get(self.pos) {
            self.pos = self.pos.saturating_add(1);
            if b == b'"' {
                return true;
            }
            if b == b'\\' {
                let Some(&esc) = self.bytes.get(self.pos) else { return false; };
                self.pos = self.pos.saturating_add(1);
                if esc == b'u' {
                    for _ in 0..4 {
                        let Some(&hex) = self.bytes.get(self.pos) else { return false; };
                        if !hex.is_ascii_hexdigit() {
                            return false;
                        }
                        self.pos = self.pos.saturating_add(1);
                    }
                } else if !matches!(esc, b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't') {
                    return false;
                }
            } else if b < 0x20 {
                return false;
            }
        }
        false
    }

    fn scan_number(&mut self) -> bool {
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos = self.pos.saturating_add(1);
        }
        match self.bytes.get(self.pos).copied() {
            Some(b'0') => self.pos = self.pos.saturating_add(1),
            Some(b'1'..=b'9') => {
                while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                    self.pos = self.pos.saturating_add(1);
                }
            }
            _ => return false,
        }
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos = self.pos.saturating_add(1);
            if !self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                return false;
            }
            while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                self.pos = self.pos.saturating_add(1);
            }
        }
        if matches!(self.bytes.get(self.pos), Some(b'e' | b'E')) {
            self.pos = self.pos.saturating_add(1);
            if matches!(self.bytes.get(self.pos), Some(b'+' | b'-')) {
                self.pos = self.pos.saturating_add(1);
            }
            if !self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                return false;
            }
            while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                self.pos = self.pos.saturating_add(1);
            }
        }
        true
    }

    fn scan_value(&mut self, depth: usize) -> bool {
        if depth > 64 {
            return false;
        }
        self.skip_ws();
        match self.bytes.get(self.pos).copied() {
            Some(b'"') => self.scan_string(),
            Some(b'{') => self.scan_object(depth.saturating_add(1)),
            Some(b'[') => self.scan_array(depth.saturating_add(1)),
            Some(b't') => self.consume_lit(b"true"),
            Some(b'f') => self.consume_lit(b"false"),
            Some(b'n') => self.consume_lit(b"null"),
            Some(b'-' | b'0'..=b'9') => self.scan_number(),
            _ => false,
        }
    }

    fn consume_lit(&mut self, lit: &[u8]) -> bool {
        if self.bytes.get(self.pos..self.pos.saturating_add(lit.len())) == Some(lit) {
            self.pos = self.pos.saturating_add(lit.len());
            true
        } else {
            false
        }
    }

    fn scan_array(&mut self, depth: usize) -> bool {
        if self.bytes.get(self.pos) != Some(&b'[') {
            return false;
        }
        self.pos = self.pos.saturating_add(1);
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b']') {
            self.pos = self.pos.saturating_add(1);
            return true;
        }
        loop {
            if !self.scan_value(depth) {
                return false;
            }
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(&b',') => self.pos = self.pos.saturating_add(1),
                Some(&b']') => {
                    self.pos = self.pos.saturating_add(1);
                    return true;
                }
                _ => return false,
            }
        }
    }

    fn scan_object(&mut self, depth: usize) -> bool {
        if self.bytes.get(self.pos) != Some(&b'{') {
            return false;
        }
        self.pos = self.pos.saturating_add(1);
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b'}') {
            self.pos = self.pos.saturating_add(1);
            return true;
        }
        loop {
            self.skip_ws();
            if !self.scan_string() {
                return false;
            }
            self.skip_ws();
            if self.bytes.get(self.pos) != Some(&b':') {
                return false;
            }
            self.pos = self.pos.saturating_add(1);
            if !self.scan_value(depth) {
                return false;
            }
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(&b',') => self.pos = self.pos.saturating_add(1),
                Some(&b'}') => {
                    self.pos = self.pos.saturating_add(1);
                    return true;
                }
                _ => return false,
            }
        }
    }
}

fn is_strict_json_object_payload(raw: &str) -> bool {
    let mut scanner = JsonPayloadScanner::new(raw);
    if !scanner.bytes.starts_with(b"{") || !scanner.scan_object(0) {
        return false;
    }
    scanner.skip_ws();
    scanner.pos == scanner.bytes.len()
}

fn is_non_js_html_payload(raw: &str) -> bool {
    let trimmed = raw.trim_start_matches('\u{feff}').trim_start();
    let head = trimmed.get(..16).unwrap_or(trimmed).to_ascii_lowercase();
    head.starts_with("<!doctype")
        || head.starts_with("<html")
        || head.starts_with("<?xml")
        || head.starts_with("<head")
        || head.starts_with("<body")
}

fn is_non_js_external_payload(body: &str) -> bool {
    is_strict_json_object_payload(body) || is_non_js_html_payload(body)
}

fn collect_external_scripts_mime_capped<F>(
    base_url: &str,
    tags: &[ScriptTag],
    mut fetch_http: F,
) -> BTreeMap<String, String>
where
    F: FnMut(&str) -> Result<(Option<String>, String), String>,
{
    let mut ext_map = BTreeMap::new();
    let mut fetched_ext = 0usize;
    for tag in tags {
        if fetched_ext >= MAX_EXT_PER_SITE {
            break;
        }
        if let ScriptTag::External(src) = tag {
            let resolved = resolve_script_url(base_url, src);
            if !is_http_or_https(&resolved) || ext_map.contains_key(&resolved) {
                continue;
            }
            let low = resolved.to_ascii_lowercase();
            if resolved.contains("..") || low.contains("%2e%2e") || low.contains("tok_") {
                continue;
            }
            if let Ok((mime_opt, js_body)) = fetch_http(&resolved) {
                if mime_opt.as_deref().is_some_and(|m| !is_allowed_external_script_mime(m))
                    || is_non_js_external_payload(&js_body)
                {
                    continue;
                }
                ext_map.insert(resolved, js_body);
                fetched_ext = fetched_ext.saturating_add(1);
            }
        }
    }
    for tag in tags {
        if fetched_ext >= MAX_EXT_PER_SITE {
            break;
        }
        if let ScriptTag::External(src) = tag {
            let resolved = resolve_script_url(base_url, src);
            if !is_data_url(&resolved) || ext_map.contains_key(&resolved) {
                continue;
            }
            if let Ok(Some(js_body)) = decode_data_js_url(&resolved) {
                ext_map.insert(resolved, js_body);
                fetched_ext = fetched_ext.saturating_add(1);
            }
        }
    }
    ext_map
}

fn collect_external_scripts_capped<F>(
    base_url: &str,
    tags: &[ScriptTag],
    mut fetch_http: F,
) -> BTreeMap<String, String>
where
    F: FnMut(&str) -> Result<String, String>,
{
    collect_external_scripts_mime_capped(base_url, tags, |u| {
        fetch_http(u).map(|body| (None, body))
    })
}

const DEFAULT_AIRLOCK_SOCK: &str = "/tmp/.cosmic_ctrl/fetch.sock";

fn decode_airlock_response(raw: &[u8], fallback_url: &str, max_bytes: usize) -> Result<(String, String), String> {
    if raw.len() >= 9 && raw[0] <= 9 {
        let ulen = u32::from_le_bytes([raw[1], raw[2], raw[3], raw[4]]) as usize;
        if ulen <= 4096 && raw.len() >= 9usize.saturating_add(ulen) {
            let bpos = 5 + ulen;
            let blen = u32::from_le_bytes([raw[bpos], raw[bpos + 1], raw[bpos + 2], raw[bpos + 3]]) as usize;
            if bpos + 4 + blen == raw.len() {
                if blen > max_bytes { return Err("airlock_body_exceeded".into()); }
                let (u, body) = (String::from_utf8_lossy(&raw[5..bpos]).into_owned(), String::from_utf8_lossy(&raw[bpos + 4..]).into_owned());
                return if raw[0] == 0 {
                    Ok((if u.is_empty() { fallback_url.into() } else { u }, body))
                } else { Err(format!("airlock_{}:{}", raw[0], sanitize_ascii(&body, 64))) };
            }
        }
    }
    let (text, marker) = (String::from_utf8_lossy(raw), "\n__BLIND_STATUS__:");
    let Some(pos) = text.rfind(marker) else { return Err("airlock_malformed_frame".into()); };
    let body = text.get(..pos).unwrap_or("");
    if body.len() > max_bytes { return Err("airlock_body_exceeded".into()); }
    let mut parts = text.get(pos.saturating_add(marker.len())..).unwrap_or("").trim().splitn(2, ' ');
    let code = parts.next().unwrap_or("0").parse::<u16>().unwrap_or(0);
    if !(200..400).contains(&code) { return Err(format!("http_{code}")); }
    Ok((parts.next().unwrap_or(fallback_url).trim().into(), body.into()))
}

fn fetch_via_airlock_sock(sock_path: &str, kind: &str, url: &str, max_bytes: usize) -> Result<(String, String), String> {
    let mut stream = UnixStream::connect(sock_path).map_err(|e| format!("airlock_connect:{e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(12)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    stream.write_all(format!("{kind} {url}\n").as_bytes()).map_err(|e| format!("airlock_write:{e}"))?;
    let _ = stream.shutdown(Shutdown::Write);
    let (cap, mut raw) = (max_bytes.saturating_add(4128), Vec::new());
    stream.take((cap as u64).saturating_add(1)).read_to_end(&mut raw).map_err(|e| format!("airlock_read:{e}"))?;
    if raw.len() > cap { return Err("airlock_body_exceeded".into()); }
    decode_airlock_response(&raw, url, max_bytes)
}

fn fetch_live_url(kind: &str, url: &str, max_bytes: usize) -> Result<(String, String), String> {
    if let Some(sock) = env::var("BLINDBROWSER_AIRLOCK_SOCK").ok().filter(|s| !s.trim().is_empty()) {
        return fetch_via_airlock_sock(&sock, kind, url, max_bytes);
    } else if Path::new(DEFAULT_AIRLOCK_SOCK).exists() {
        return fetch_via_airlock_sock(DEFAULT_AIRLOCK_SOCK, kind, url, max_bytes);
    }
    let bin = env::var("BLINDBROWSER_COSMIC_BRIDGE_BIN").ok().filter(|s| !s.trim().is_empty()).map(PathBuf::from)
        .unwrap_or_else(|| {
            let rel = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../firmware/blindos/cosmic_bridge/target/release/cosmic_bridge");
            if rel.exists() { rel } else { PathBuf::from("cosmic_bridge") }
        });
    let out = Command::new(bin).args(["--fetch-once", kind, url]).output().map_err(|e| format!("bridge_spawn:{e}"))?;
    if out.stdout.is_empty() && !out.status.success() {
        return Err(format!("bridge_exit:{}", sanitize_ascii(&String::from_utf8_lossy(&out.stderr), 80)));
    }
    decode_airlock_response(&out.stdout, url, max_bytes)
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

    let data_budget = ext_map.keys().filter(|u| is_data_url(u)).count();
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
    tab.set_max_data_scripts(Some(data_budget));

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
        match fetch_live_url("HTML", spec.url, 4 * 1024 * 1024) {
            Ok((eff_url, html)) => {
                let parsed = parse_html5(&html);
                let ext_map = collect_external_scripts_capped(&eff_url, &parsed.script_tags, |u| {
                    fetch_live_url("JS", u, 1024 * 1024).map(|(_, body)| body)
                });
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
      <script>const bad_lex = \uZZZZ;</script>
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
fn airlock_socket_and_decoder_reject_oversize_without_external_fetcher() {
    use std::os::unix::net::UnixListener;
    let sock = format!("/tmp/bb_telemetry_airlock_{}.sock", std::process::id());
    let _ = fs::remove_file(&sock);
    let listener = UnixListener::bind(&sock).expect("bind mock airlock sock");
    let srv = std::thread::spawn(move || {
        for (st, u, b) in [(0u8, "https://blindlabs.ai/final", "<html>ok</html>"), (2u8, "", "ssrf_blocked")] {
            let (mut s, mut req) = (listener.accept().expect("accept").0, String::new());
            s.read_to_string(&mut req).expect("read req");
            assert!(req.starts_with("HTML https://blindlabs.ai/"), "unexpected req: {req}");
            let mut f = vec![st];
            f.extend_from_slice(&(u.len() as u32).to_le_bytes()); f.extend_from_slice(u.as_bytes());
            f.extend_from_slice(&(b.len() as u32).to_le_bytes()); f.extend_from_slice(b.as_bytes());
            s.write_all(&f).expect("write frame");
        }
    });
    let (eff, body) = fetch_via_airlock_sock(&sock, "HTML", "https://blindlabs.ai/", 1024).expect("ok frame");
    assert_eq!((eff.as_str(), body.as_str()), ("https://blindlabs.ai/final", "<html>ok</html>"));
    let err = fetch_via_airlock_sock(&sock, "HTML", "https://blindlabs.ai/ssrf", 1024).unwrap_err();
    assert!(err.starts_with("airlock_2:") && body != err, "expected status 2 err, got {err}");
    srv.join().expect("server thread");
    let _ = fs::remove_file(&sock);
    let mut big = vec![0u8; 9 + 64];
    big[5..9].copy_from_slice(&64u32.to_le_bytes());
    assert!(decode_airlock_response(&big, "https://blindlabs.ai/", 16).is_err());
    assert_eq!(decode_airlock_response(b"body\n__BLIND_STATUS__:200 https://blindlabs.ai/", "u", 64).expect("text").1, "body");
}

#[test]
fn external_cap_shared_across_http_and_data_js_with_airlock() {
    let fb_html = concat!(
        r#"<script src="data:application/x-javascript; charset=utf-8;base64,dmFyIHMxID0gMTs="></script>"#,
        r#"<script src="data:text/javascript,var%20s2%20%3D%202%3B"></script>"#,
        r#"<script src="data:application/javascript,var%20s3%20%3D%203%3B"></script>"#,
        r#"<script src="data:text/javascript,var%20s4%20%3D%204%3B"></script>"#,
        r#"<script src="data:text/javascript,var%20s5%20%3D%205%3B"></script>"#,
        r#"<script src="data:text/javascript,var%20s6%20%3D%206%3B"></script>"#,
    );
    let fb_parsed = parse_html5(fb_html);
    let mut http_calls: Vec<String> = Vec::new();
    let fb_ext = collect_external_scripts_capped(
        "https://www.facebook.com/",
        &fb_parsed.script_tags,
        |u| {
            http_calls.push(u.to_string());
            Ok("var unused = 0;".to_string())
        },
    );
    assert!(http_calls.is_empty(), "data: scripts must never trigger HTTP fetch: {http_calls:?}");
    assert_eq!(fb_ext.len(), MAX_EXT_PER_SITE);
    let mut acc = BucketAccumulator::new();
    let fb_tel = evaluate_site_corpus(
        ("fb_test", "https://www.facebook.com/"),
        (fb_html, ""),
        fb_ext,
        BTreeMap::new(),
        "offline_fixture".to_string(),
        &mut acc,
    );
    assert_eq!((fb_tel.external_total, fb_tel.external_fetched, fb_tel.external_iso_ok), (6, 3, 3));
    assert_eq!((fb_tel.tab_seq_total, fb_tel.tab_seq_ok), (3, 3));

    let mixed_html = concat!(
        r#"<script src="data:text/html,%3Cb%3Ebad%3C%2Fb%3E"></script>"#,
        r#"<script src="data:application/json,%7B%7D"></script>"#,
        r#"<script src="javascript:alert(1)"></script>"#,
        r#"<script src="../escape.js"></script>"#,
        r#"<script src="./secret.js?k=tok_123"></script>"#,
        r#"<script src="./studio.bundle.js"></script>"#,
        r#"<script src="data:text/javascript,var%20d1%20%3D%2010%3B"></script>"#,
        r#"<script src="data:text/javascript,var%20d2%20%3D%2020%3B"></script>"#,
        r#"<script src="data:text/javascript,var%20d3%20%3D%2030%3B"></script>"#,
    );
    let mixed_parsed = parse_html5(mixed_html);
    let mut mixed_calls: Vec<String> = Vec::new();
    let mixed_ext = collect_external_scripts_capped(
        "https://blindlabs.ai/developers/",
        &mixed_parsed.script_tags,
        |u| {
            mixed_calls.push(u.to_string());
            Ok("var studio_ok = 1;".to_string())
        },
    );
    assert_eq!(mixed_calls, vec!["https://blindlabs.ai/developers/studio.bundle.js".to_string()]);
    assert_eq!(mixed_ext.len(), MAX_EXT_PER_SITE);
    let mixed_tel = evaluate_site_corpus(
        ("mixed_test", "https://blindlabs.ai/developers/"),
        (mixed_html, ""),
        mixed_ext,
        BTreeMap::new(),
        "offline_fixture".to_string(),
        &mut acc,
    );
    assert_eq!((mixed_tel.external_fetched, mixed_tel.external_iso_ok), (3, 3));
    assert_eq!((mixed_tel.tab_seq_total, mixed_tel.tab_seq_ok), (3, 3));
}

#[test]
fn external_non_js_mime_and_raw_json_gating_preserve_signal2() {
    let json_payload = r#"{"country":"US","state":"TX","stateName":"Texas","continent":"NA"}"#;
    let html_payload = "<!DOCTYPE html><html><body>soft 404</body></html>";
    let mut raw_vm = RegVm::new(telemetry_policy());
    assert!(
        raw_vm.eval_ts(json_payload).is_err(),
        "raw JSON object must fail JS parse if not gated"
    );
    assert!(!is_allowed_external_script_mime("application/json; charset=utf-8"));
    assert!(!is_allowed_external_script_mime("application/ld+json"));
    assert!(!is_allowed_external_script_mime("text/html"));
    assert!(is_allowed_external_script_mime("text/javascript; charset=utf-8"));
    assert!(is_allowed_external_script_mime("application/javascript"));
    assert!(is_strict_json_object_payload(json_payload));
    assert!(is_non_js_external_payload(html_payload));
    assert!(!is_strict_json_object_payload("{ var jsBlock = 1; }"));
    assert!(!is_strict_json_object_payload("{ foo: bar(); }"));
    assert!(!is_strict_json_object_payload("{\"k\":1}; window.x = 2;"));

    let gitlab_like_html = concat!(
        r#"<script id="geo" src="https://geolocation.onetrust.com/cookieconsentpub/v1/geo/location/geofeed" type="text/javascript"></script>"#,
        r#"<script src="/assets/data.js"></script>"#,
        r#"<script src="/assets/boot.js"></script>"#,
        r#"<script src="/assets/evil_proto.js"></script>"#,
    );
    let parsed = parse_html5(gitlab_like_html);
    let gated = collect_external_scripts_mime_capped("https://about.gitlab.com/", &parsed.script_tags, |u| {
        if u.contains("geofeed") {
            Ok((None, json_payload.to_string()))
        } else if u.ends_with("/data.js") {
            Ok((Some("application/json; charset=utf-8".to_string()), "var shadowed = 1;".to_string()))
        } else if u.ends_with("/boot.js") {
            Ok((Some("text/javascript; charset=utf-8".to_string()), "var boot_ok = 1;".to_string()))
        } else {
            Ok((Some("application/javascript".to_string()), "Object.prototype.pwn = 1;".to_string()))
        }
    });
    assert!(!gated.contains_key("https://geolocation.onetrust.com/cookieconsentpub/v1/geo/location/geofeed"));
    assert!(!gated.contains_key("https://about.gitlab.com/assets/data.js"));
    assert_eq!(gated.get("https://about.gitlab.com/assets/boot.js").map(String::as_str), Some("var boot_ok = 1;"));
    assert!(gated.contains_key("https://about.gitlab.com/assets/evil_proto.js"));

    let mut acc = BucketAccumulator::new();
    let (seq_ok, seq_tot, seq_non_sec, seq_sec) = eval_site_sequential_traps(
        "gitlab_mime_gate",
        "https://about.gitlab.com/",
        gitlab_like_html,
        &gated,
        &mut acc,
    );
    assert_eq!((seq_ok, seq_tot, seq_non_sec, seq_sec), (1, 2, 0, 1));
    assert_ne!(
        seq_non_sec,
        1,
        "counterfactual: ungated geofeed raw JSON causes 1 K1-Parse Colon trap whereas gated produces 0"
    );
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

const TOP100_CORPUS: &[(&str, &str, &str)] = &[
    ("google", "search", "https://www.google.com/"),
    ("bing", "search", "https://www.bing.com/"),
    ("duckduckgo", "search", "https://duckduckgo.com/"),
    ("yahoo", "search", "https://www.yahoo.com/"),
    ("brave_search", "search", "https://search.brave.com/"),
    ("ecosia", "search", "https://www.ecosia.org/"),
    ("startpage", "search", "https://www.startpage.com/"),
    ("yandex", "search", "https://yandex.com/"),
    ("baidu", "search", "https://www.baidu.com/"),
    ("naver", "search", "https://www.naver.com/"),
    ("facebook", "social", "https://www.facebook.com/"),
    ("instagram", "social", "https://www.instagram.com/"),
    ("x", "social", "https://x.com/"),
    ("reddit", "social", "https://www.reddit.com/"),
    ("linkedin", "social", "https://www.linkedin.com/"),
    ("pinterest", "social", "https://www.pinterest.com/"),
    ("tumblr", "social", "https://www.tumblr.com/"),
    ("discord", "social", "https://discord.com/"),
    ("hackernews", "social", "https://news.ycombinator.com/"),
    ("mastodon", "social", "https://mastodon.social/"),
    ("youtube", "video", "https://www.youtube.com/"),
    ("twitch", "video", "https://www.twitch.tv/"),
    ("vimeo", "video", "https://vimeo.com/"),
    ("dailymotion", "video", "https://www.dailymotion.com/"),
    ("netflix", "video", "https://www.netflix.com/"),
    ("spotify", "video", "https://open.spotify.com/"),
    ("soundcloud", "video", "https://soundcloud.com/"),
    ("tiktok", "video", "https://www.tiktok.com/"),
    ("imdb", "video", "https://www.imdb.com/"),
    ("rottentomatoes", "video", "https://www.rottentomatoes.com/"),
    ("bbc", "news", "https://www.bbc.com/"),
    ("cnn", "news", "https://www.cnn.com/"),
    ("nytimes", "news", "https://www.nytimes.com/"),
    ("theguardian", "news", "https://www.theguardian.com/"),
    ("reuters", "news", "https://www.reuters.com/"),
    ("apnews", "news", "https://apnews.com/"),
    ("npr", "news", "https://www.npr.org/"),
    ("bloomberg", "news", "https://www.bloomberg.com/"),
    ("forbes", "news", "https://www.forbes.com/"),
    ("techcrunch", "news", "https://techcrunch.com/"),
    ("github", "dev", "https://github.com/"),
    ("gitlab", "dev", "https://gitlab.com/"),
    ("stackoverflow", "dev", "https://stackoverflow.com/"),
    ("npmjs", "dev", "https://www.npmjs.com/"),
    ("crates_io", "dev", "https://crates.io/"),
    ("pypi", "dev", "https://pypi.org/"),
    ("rust_lang", "dev", "https://www.rust-lang.org/"),
    ("python_org", "dev", "https://www.python.org/"),
    ("nodejs", "dev", "https://nodejs.org/"),
    ("codepen", "dev", "https://codepen.io/"),
    ("wikipedia", "docs", "https://en.wikipedia.org/wiki/Rust_(programming_language)"),
    ("mdn", "docs", "https://developer.mozilla.org/en-US/"),
    ("docs_rs", "docs", "https://docs.rs/"),
    ("ms_learn", "docs", "https://learn.microsoft.com/en-us/"),
    ("react_dev", "docs", "https://react.dev/"),
    ("vuejs", "docs", "https://vuejs.org/"),
    ("archlinux", "docs", "https://archlinux.org/"),
    ("kernel_org", "docs", "https://www.kernel.org/"),
    ("w3_org", "docs", "https://www.w3.org/"),
    ("arxiv", "docs", "https://arxiv.org/"),
    ("amazon", "commerce", "https://www.amazon.com/"),
    ("ebay", "commerce", "https://www.ebay.com/"),
    ("walmart", "commerce", "https://www.walmart.com/"),
    ("etsy", "commerce", "https://www.etsy.com/"),
    ("shopify", "commerce", "https://www.shopify.com/"),
    ("target", "commerce", "https://www.target.com/"),
    ("bestbuy", "commerce", "https://www.bestbuy.com/"),
    ("apple", "commerce", "https://www.apple.com/"),
    ("craigslist", "commerce", "https://www.craigslist.org/"),
    ("booking", "commerce", "https://www.booking.com/"),
    ("openai", "ai", "https://openai.com/"),
    ("anthropic", "ai", "https://www.anthropic.com/"),
    ("huggingface", "ai", "https://huggingface.co/"),
    ("deepmind", "ai", "https://deepmind.google/"),
    ("perplexity", "ai", "https://www.perplexity.ai/"),
    ("mistral", "ai", "https://mistral.ai/"),
    ("cohere", "ai", "https://cohere.com/"),
    ("kaggle", "ai", "https://www.kaggle.com/"),
    ("pytorch", "ai", "https://pytorch.org/"),
    ("blindlabs", "ai", "https://blindlabs.ai/"),
    ("aws", "cloud", "https://aws.amazon.com/"),
    ("gcloud", "cloud", "https://cloud.google.com/"),
    ("azure", "cloud", "https://azure.microsoft.com/"),
    ("cloudflare", "cloud", "https://www.cloudflare.com/"),
    ("vercel", "cloud", "https://vercel.com/"),
    ("netlify", "cloud", "https://www.netlify.com/"),
    ("digitalocean", "cloud", "https://www.digitalocean.com/"),
    ("hetzner", "cloud", "https://www.hetzner.com/"),
    ("oracle", "cloud", "https://www.oracle.com/"),
    ("ibm", "cloud", "https://www.ibm.com/"),
    ("paypal", "finance", "https://www.paypal.com/"),
    ("stripe", "finance", "https://stripe.com/"),
    ("coinbase", "finance", "https://www.coinbase.com/"),
    ("yahoo_finance", "finance", "https://finance.yahoo.com/"),
    ("tradingview", "finance", "https://www.tradingview.com/"),
    ("wise", "finance", "https://wise.com/"),
    ("notion", "finance", "https://www.notion.so/"),
    ("figma", "finance", "https://www.figma.com/"),
    ("trello", "finance", "https://trello.com/"),
    ("dropbox", "finance", "https://www.dropbox.com/"),
];

fn is_signal2_tag_block(missing_op: &str) -> bool {
    missing_op == "disallowed element tag: script"
        || missing_op == "disallowed element tag: iframe"
        || missing_op == "disallowed element tag: style"
}

fn eval_site_sequential_traps(
    site_id: &str,
    url: &str,
    html: &str,
    ext_map: &BTreeMap<String, String>,
    acc: &mut BucketAccumulator,
) -> (usize, usize, usize, usize) {
    let parsed = parse_html5(html);
    let mut seq_doc = parsed.clone();
    let mut seq_vm = RegVm::new(telemetry_policy());
    seq_vm.set_page_url(url);
    let empty_fetch = Arc::new(BTreeMap::<String, String>::new());
    let fr = Arc::clone(&empty_fetch);
    seq_vm.set_fetch_hook(Some(FetchHook::new(move |u: &str| {
        fr.get(u).cloned().ok_or_else(|| format!("unfetched:{u}"))
    })));
    let mut seen_ext = BTreeSet::new();
    let (mut ok, mut tot, mut non_sec, mut sec) = (0usize, 0usize, 0usize, 0usize);
    for tag in &parsed.script_tags {
        let src = match tag {
            ScriptTag::Inline(s) => s.as_str(),
            ScriptTag::External(u) => {
                let r = resolve_script_url(url, u);
                if !seen_ext.insert(r.clone()) {
                    continue;
                }
                match ext_map.get(&r) {
                    Some(b) => b.as_str(),
                    None => continue,
                }
            }
        };
        tot = tot.saturating_add(1);
        match seq_vm.eval_ts_with_doc(src, Some(&mut seq_doc)) {
            Ok(_) => ok = ok.saturating_add(1),
            Err(trap) => {
                let (k, op) = classify_trap(&trap);
                if k == "K5-Security" || is_signal2_tag_block(&op) {
                    sec = sec.saturating_add(1);
                    acc.record("K5-Security", op, site_id);
                } else {
                    non_sec = non_sec.saturating_add(1);
                    acc.record(k, op, site_id);
                }
            }
        }
    }
    (ok, tot, non_sec, sec)
}

#[test]
fn offline_top100_corpus_gate_and_pareto_invariants() {
    assert_eq!(TOP100_CORPUS.len(), 100, "Top-100 corpus must contain 100 sites");
    let mut ids = BTreeSet::new();
    let mut urls = BTreeSet::new();
    let mut cats: BTreeMap<&str, usize> = BTreeMap::new();
    for &(id, cat, url) in TOP100_CORPUS {
        assert!(id.is_ascii() && cat.is_ascii() && url.is_ascii());
        assert!(url.starts_with("https://"), "corpus must use https: {url}");
        assert!(ids.insert(id), "duplicate site id: {id}");
        assert!(urls.insert(url), "duplicate site url: {url}");
        *cats.entry(cat).or_insert(0) += 1;
    }
    assert_eq!(cats.len(), 10, "expected 10 site categories");
    assert!(cats.values().all(|&n| n == 10), "expected 10 sites per category: {cats:?}");

    let wave1_specs = vec![
        SiteSpec {
            id: "top100_parse_vm",
            url: "https://example.org/",
            offline_html: concat!(
                "<!doctype html><html><body><div id='app'>boot</div>",
                "<script><!-- legacy html comment\n",
                "var e = Math.random; var f = function e(n) { return n <= 1 ? 1 : n * e(n - 1); };\n",
                "let i = 0; let pre = i++; let dot = 1..toString();\n",
                "const obj = { v: 7, read(k) { return this.v + k; } };\n",
                "const out = [f(4), pre, i, dot, obj['read'](5)].join(':');\n",
                "</script>",
                "<script>const el = document.getElementById('app'); el.toggleAttribute('data-ok');\n",
                "const u = new URL('/path', location); const buf = new Uint8Array(4); crypto.getRandomValues(buf);\n",
                "el.textContent = (el instanceof EventTarget && el instanceof Node && el instanceof Element) + ':' + el.hasAttribute('data-ok') + ':' + u.pathname;\n",
                "</script></body></html>",
            ),
            offline_css: "#app{color:#0f172a;}",
            offline_scripts: &[],
            offline_fetches: &[],
        },
        SiteSpec {
            id: "top100_signal2_lock",
            url: "https://secure.example.org/",
            offline_html: concat!(
                "<!doctype html><html><body><div id='sec'>ok</div>",
                "<script>document.createElement('script');</script>",
                "<script>document.createElement('style');</script>",
                "<script>Element.prototype.polluted = 1;</script>",
                "<script>window.import('https://evil.example/x.js');</script>",
                "</body></html>",
            ),
            offline_css: "#sec{color:#111111;}",
            offline_scripts: &[],
            offline_fetches: &[],
        },
    ];
    let sb_wave1 = run_offline_scoreboard(&wave1_specs[..1]);
    assert_eq!(sb_wave1.total_non_sec_traps, 0, "Wave-1 Pareto laws must pass: {sb_wave1:?}");
    assert_eq!(sb_wave1.passed_scripts_seq, 2);

    let mut acc_sec = BucketAccumulator::new();
    let (_, tot_sec, non_sec_cnt, sec_cnt) = eval_site_sequential_traps(
        "top100_signal2_lock",
        "https://secure.example.org/",
        wave1_specs[1].offline_html,
        &BTreeMap::new(),
        &mut acc_sec,
    );
    assert_eq!((tot_sec, non_sec_cnt, sec_cnt), (4, 0, 4), "all 4 Signal-2 vectors must fail closed");
    let sb_sec = run_offline_scoreboard(&wave1_specs);
    let delta = compare_waves(&sb_sec, &sb_wave1);
    assert!(delta.contracted_strictly, "Wave-1 must contract strictly over failing wave");
}

#[test]
fn live_top100_global_web_telemetry_gate() {
    if env::var("BLINDBROWSER_TOP100").ok().as_deref() != Some("1") {
        return;
    }
    use std::sync::Mutex;
    let queue = Arc::new(Mutex::new(0usize));
    let out_rows = Arc::new(Mutex::new(Vec::<(usize, SiteTelemetry, Vec<(&'static str, String)>)>::new()));
    let mut workers = Vec::new();
    for _ in 0..12 {
        let q = Arc::clone(&queue);
        let rows = Arc::clone(&out_rows);
        workers.push(std::thread::spawn(move || loop {
            let idx = {
                let mut g = q.lock().expect("queue lock");
                if *g >= TOP100_CORPUS.len() {
                    break;
                }
                let cur = *g;
                *g = g.saturating_add(1);
                cur
            };
            let (id, _, url) = TOP100_CORPUS[idx];
            let mut local_acc = BucketAccumulator::new();
            let tel = match fetch_live_url("HTML", url, 4 * 1024 * 1024) {
                Ok((eff_url, html)) => {
                    let parsed = parse_html5(&html);
                    let ext_map = collect_external_scripts_capped(&eff_url, &parsed.script_tags, |u| {
                        fetch_live_url("JS", u, 1024 * 1024).map(|(_, body)| body)
                    });
                    let mut site_tel = evaluate_site_corpus(
                        (id, &eff_url),
                        (&html, ""),
                        ext_map.clone(),
                        BTreeMap::new(),
                        "live_200".to_string(),
                        &mut BucketAccumulator::new(),
                    );
                    let (seq_ok, seq_tot, seq_non_sec, seq_sec) =
                        eval_site_sequential_traps(id, &eff_url, &html, &ext_map, &mut local_acc);
                    site_tel.tab_seq_ok = seq_ok;
                    site_tel.tab_seq_total = seq_tot;
                    site_tel.traps_non_sec = seq_non_sec;
                    site_tel.traps_security = seq_sec;
                    site_tel
                }
                Err(err) => SiteTelemetry {
                    site_id: id.to_string(),
                    url: url.to_string(),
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
                },
            };
            let site_buckets: Vec<(&'static str, String)> = local_acc
                .into_sorted_buckets()
                .into_iter()
                .flat_map(|b| std::iter::repeat((b.kernel, b.missing_op)).take(b.hit_count))
                .collect();
            rows.lock().expect("rows lock").push((idx, tel, site_buckets));
        }));
    }
    for w in workers {
        w.join().expect("worker join");
    }
    let mut sorted = out_rows.lock().expect("rows lock").drain(..).collect::<Vec<_>>();
    sorted.sort_by_key(|(idx, _, _)| *idx);
    let mut acc = BucketAccumulator::new();
    let mut sites = Vec::with_capacity(sorted.len());
    for (_, tel, buckets) in sorted {
        for (k, op) in buckets {
            acc.record(k, op, &tel.site_id);
        }
        sites.push(tel);
    }
    let sb = finalize_scoreboard("live_top100", sites, acc);
    let live_200 = sb.sites.iter().filter(|s| s.fetch_status == "live_200").count();
    let non_sec_tot = sb.total_scripts_seq.saturating_sub(sb.total_sec_traps);
    let permille = if non_sec_tot > 0 { (sb.passed_scripts_seq * 1000) / non_sec_tot } else { 0 };
    let compile_hits = sb.kernel_totals.get("K1-Compile").copied().unwrap_or(0);
    let parse_hits = sb.kernel_totals.get("K1-Parse").copied().unwrap_or(0);

    let json = render_scoreboard_json(&sb);
    let md = render_scoreboard_markdown(&sb);
    assert!(json.is_ascii() && md.is_ascii(), "Top-100 artifacts must be 7-bit ASCII");
    let prefix = env::var("BLINDBROWSER_TOP100_OUT")
        .unwrap_or_else(|_| "/tmp/blindbrowser_top100_scoreboard".to_string());
    fs::write(format!("{prefix}.json"), &json).expect("write top100 json");
    fs::write(format!("{prefix}.md"), &md).expect("write top100 md");

    assert!(live_200 >= 75, "expected >= 75 live_200 sites, got {live_200}");
    assert!(sb.total_sec_traps >= 1, "expected live Signal-2 security enforcement");
    assert_eq!(compile_hits, 0, "K1-Compile traps must be 0: {md}");
    assert!(parse_hits <= 3, "K1-Parse traps exceeded 3: {parse_hits}");
    assert!(permille >= 900, "Top-100 true non-sec permille {permille} < 900 ({}/{non_sec_tot})", sb.passed_scripts_seq);
    println!("TOP100_GATE_OK live_200={live_200}/100 seq_non_sec={}/{non_sec_tot} ({permille} permille) sec_traps={}", sb.passed_scripts_seq, sb.total_sec_traps);
}
