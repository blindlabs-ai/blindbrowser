#![forbid(unsafe_code)]

//! L0 Anti-Goodhart Top-100 Full-Bundle Hydration Oracle & Live Oscilloscope.
//!
//! Offline mode (default):
//!   `CARGO_TARGET_DIR=/tmp/bb_target_oracle env -u RUSTFLAGS cargo test --release --offline --test top100_hydration_oracle`
//!   Verifies counterfactual DOM hydration knockouts, typed `HydrationFault` accounting
//!   (no silent drops or truncation masquerading as 200 OK), and Zipfian histogram ranking.
//!
//! Live mode (`BLINDBROWSER_LIVE_HYDRATION=1`):
//!   Fetches live Top-20 sites (including all external `<script src>` up to 16 MiB, zero
//!   silent truncation), executes through `BrowserTab` and isolated `RegVm` diagnostics,
//!   pinpoints exact trap statements/receivers, computes non-skeleton painted pixels/text,
//!   writes `/tmp/top100_hydration_report.json`, and prints the Zipfian failure histogram.

use blindbrowser::agent_dom::{decode_data_js_url, resolve_script_url};
use blindbrowser::{
    parse_html5, BrowserTab, FetchHook, JsPolicy, JsTrap, PaintCmd, RegVm, ScriptTag,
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
use std::time::{Duration, Instant};

const MAX_LIVE_JS_BYTES: usize = 16 * 1024 * 1024;
const MAX_LIVE_HTML_BYTES: usize = 8 * 1024 * 1024;
const DEFAULT_AIRLOCK_SOCK: &str = "/tmp/.cosmic_ctrl/fetch.sock";
const REPORT_OUT_PATH: &str = "/tmp/top100_hydration_report.json";

#[derive(Clone, Debug, PartialEq, Eq)]
enum HydrationFault {
    AirlockFetchError { url: String, reason: String },
    AirlockTruncated { url: String, cap_bytes: usize, actual_bytes: usize },
    FetchLimitExceeded { url: String, limit_bytes: usize },
    NonJsPayload { url: String, reason: String },
    DataUrlDecodeError { url: String, reason: String },
    JsParseTrap { script_label: String, detail: String },
    JsCompileTrap { script_label: String, detail: String },
    JsSecurityTrap { script_label: String, detail: String },
    JsRuntimeTrap { script_label: String, detail: String },
    JsFuelExhausted { script_label: String, fuel_used: u64 },
    ZeroNonSkeletonPaint { dom_nodes: usize, paint_cmds: usize },
}

impl HydrationFault {
    fn bucket_key(&self) -> (&'static str, String) {
        match self {
            Self::AirlockFetchError { reason, .. } => {
                ("K0-Airlock", format!("fetch_error:{}", normalize_detail(reason)))
            }
            Self::AirlockTruncated { cap_bytes, .. } => {
                ("K0-Airlock", format!("airlock_cap_truncated:{cap_bytes}"))
            }
            Self::FetchLimitExceeded { limit_bytes, .. } => {
                ("K0-Airlock", format!("exceeded_max_bytes:{limit_bytes}"))
            }
            Self::NonJsPayload { reason, .. } => {
                ("K0-Airlock", format!("non_js_payload:{}", normalize_detail(reason)))
            }
            Self::DataUrlDecodeError { reason, .. } => {
                ("K0-Airlock", format!("data_url_error:{}", normalize_detail(reason)))
            }
            Self::JsParseTrap { detail, .. } => ("K1-Parse", normalize_detail(detail)),
            Self::JsCompileTrap { detail, .. } => ("K1-Compile", normalize_detail(detail)),
            Self::JsSecurityTrap { detail, .. } => ("K5-Security", normalize_detail(detail)),
            Self::JsRuntimeTrap { detail, .. } => ("K2-Runtime", normalize_detail(detail)),
            Self::JsFuelExhausted { .. } => ("K1-Vm", "FuelExhausted".to_string()),
            Self::ZeroNonSkeletonPaint { .. } => {
                ("K3-Hydration", "ZeroNonSkeletonPaint".to_string())
            }
        }
    }

    fn fault_kind(&self) -> &'static str {
        match self {
            Self::AirlockFetchError { .. } => "AirlockFetchError",
            Self::AirlockTruncated { .. } => "AirlockTruncated",
            Self::FetchLimitExceeded { .. } => "FetchLimitExceeded",
            Self::NonJsPayload { .. } => "NonJsPayload",
            Self::DataUrlDecodeError { .. } => "DataUrlDecodeError",
            Self::JsParseTrap { .. } => "JsParseTrap",
            Self::JsCompileTrap { .. } => "JsCompileTrap",
            Self::JsSecurityTrap { .. } => "JsSecurityTrap",
            Self::JsRuntimeTrap { .. } => "JsRuntimeTrap",
            Self::JsFuelExhausted { .. } => "JsFuelExhausted",
            Self::ZeroNonSkeletonPaint { .. } => "ZeroNonSkeletonPaint",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PaintMetrics {
    paint_cmds: usize,
    text_runs: usize,
    non_skeleton_text_chars: usize,
    draw_images: usize,
    fill_rects: usize,
    agent_nodes: usize,
    link_nodes: usize,
    dom_nodes: usize,
    sample_text_preview: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ScriptExecTrace {
    index: usize,
    kind: &'static str,
    label: String,
    bytes: usize,
    iso_ok: bool,
    fuel_used: u64,
    elapsed_ms: u64,
    error: Option<String>,
    diagnostic_pinpoint: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SiteHydrationResult {
    site_id: String,
    url: String,
    html_bytes: usize,
    inline_count: usize,
    external_declared: usize,
    external_fetched: usize,
    external_total_bytes: usize,
    iso_passed: usize,
    seq_executed: usize,
    paint: PaintMetrics,
    faults: Vec<HydrationFault>,
    scripts: Vec<ScriptExecTrace>,
    elapsed_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ZipfBucket {
    kernel: &'static str,
    reason: String,
    hits: usize,
    sites: Vec<String>,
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

fn normalize_detail(msg: &str) -> String {
    let mut out = String::with_capacity(msg.len().min(96));
    let bytes = msg.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() && out.len() < 96 {
        let rest = msg.get(i..).unwrap_or("");
        let mut matched = None;
        for tag in ["Ident(", "Str(", "Num(", "Template("] {
            if rest.starts_with(tag) {
                matched = Some(tag);
                break;
            }
        }
        if let Some(tag) = matched {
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

fn oracle_policy() -> JsPolicy {
    JsPolicy {
        max_fuel: 2_000_000,
        max_heap_objects: 262_144,
        max_call_depth: 96,
        ..JsPolicy::default()
    }
}

fn classify_js_trap_to_fault(script_label: &str, trap: &JsTrap, fuel_used: u64) -> HydrationFault {
    let label = script_label.to_string();
    match trap {
        JsTrap::ParseError(msg) => {
            if msg.contains("compile:") || msg.contains("too many") || msg.contains("register") {
                HydrationFault::JsCompileTrap {
                    script_label: label,
                    detail: sanitize_ascii(msg, 120),
                }
            } else {
                HydrationFault::JsParseTrap {
                    script_label: label,
                    detail: sanitize_ascii(msg, 120),
                }
            }
        }
        JsTrap::PrototypePollutionBlocked => HydrationFault::JsSecurityTrap {
            script_label: label,
            detail: "PrototypePollutionBlocked".to_string(),
        },
        JsTrap::DynamicCodeForbidden => HydrationFault::JsSecurityTrap {
            script_label: label,
            detail: "DynamicCodeForbidden".to_string(),
        },
        JsTrap::EgressBlocked(reason) => HydrationFault::JsSecurityTrap {
            script_label: label,
            detail: format!("EgressBlocked:{}", sanitize_ascii(reason, 96)),
        },
        JsTrap::FuelExhausted => HydrationFault::JsFuelExhausted {
            script_label: label,
            fuel_used,
        },
        JsTrap::HeapLimitExceeded => HydrationFault::JsRuntimeTrap {
            script_label: label,
            detail: "HeapLimitExceeded".to_string(),
        },
        JsTrap::CallDepthExceeded => HydrationFault::JsRuntimeTrap {
            script_label: label,
            detail: "CallDepthExceeded".to_string(),
        },
        JsTrap::TypeError(msg) => HydrationFault::JsRuntimeTrap {
            script_label: label,
            detail: format!("TypeError:{}", sanitize_ascii(msg, 96)),
        },
        JsTrap::RuntimeError(msg) => HydrationFault::JsRuntimeTrap {
            script_label: label,
            detail: format!("RuntimeError:{}", sanitize_ascii(msg, 96)),
        },
    }
}

fn measure_paint_metrics(tab: &BrowserTab) -> PaintMetrics {
    let scene = tab.layout();
    let mut text_runs = 0usize;
    let mut non_skeleton_text_chars = 0usize;
    let mut draw_images = 0usize;
    let mut fill_rects = 0usize;
    let mut preview = String::new();
    for cmd in &scene.paint_cmds {
        match cmd {
            PaintCmd::TextRun { text, .. } => {
                text_runs = text_runs.saturating_add(1);
                let trimmed = text.trim();
                let chars = trimmed.chars().filter(|c| !c.is_whitespace()).count();
                non_skeleton_text_chars = non_skeleton_text_chars.saturating_add(chars);
                if preview.len() < 120 && !trimmed.is_empty() {
                    if !preview.is_empty() {
                        preview.push_str(" | ");
                    }
                    let take = 120usize.saturating_sub(preview.len());
                    preview.push_str(&sanitize_ascii(trimmed, take));
                }
            }
            PaintCmd::DrawImage { .. } => {
                draw_images = draw_images.saturating_add(1);
            }
            PaintCmd::FillRect { .. } => {
                fill_rects = fill_rects.saturating_add(1);
            }
            PaintCmd::StrokeRect { .. } => {}
        }
    }
    let snap = tab.agent_snapshot();
    let link_nodes = snap
        .nodes
        .iter()
        .filter(|n| matches!(n.role, blindbrowser::AgentRole::Link))
        .count();
    PaintMetrics {
        paint_cmds: scene.paint_cmds.len(),
        text_runs,
        non_skeleton_text_chars,
        draw_images,
        fill_rects,
        agent_nodes: snap.nodes.len(),
        link_nodes,
        dom_nodes: tab.document().nodes.len(),
        sample_text_preview: preview,
    }
}

fn build_zipf_histogram(results: &[SiteHydrationResult]) -> Vec<ZipfBucket> {
    let mut map: BTreeMap<(&'static str, String), (usize, BTreeSet<String>)> = BTreeMap::new();
    for site in results {
        for fault in &site.faults {
            let (k, r) = fault.bucket_key();
            let entry = map.entry((k, r)).or_insert_with(|| (0, BTreeSet::new()));
            entry.0 = entry.0.saturating_add(1);
            entry.1.insert(site.site_id.clone());
        }
    }
    let mut out: Vec<ZipfBucket> = map
        .into_iter()
        .map(|((kernel, reason), (hits, sites))| ZipfBucket {
            kernel,
            reason,
            hits,
            sites: sites.into_iter().collect(),
        })
        .collect();
    out.sort_by(|a, b| {
        b.hits
            .cmp(&a.hits)
            .then_with(|| a.kernel.cmp(b.kernel))
            .then_with(|| a.reason.cmp(&b.reason))
    });
    out
}

fn is_http_or_https(url: &str) -> bool {
    url.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("http://"))
        || url.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://"))
}

fn is_data_url(url: &str) -> bool {
    url.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:"))
}

fn is_non_js_html_payload(raw: &str) -> bool {
    let trimmed = raw.trim_start_matches('\u{feff}').trim_start();
    let head = trimmed.get(..24).unwrap_or(trimmed).to_ascii_lowercase();
    head.starts_with("<!doctype")
        || head.starts_with("<html")
        || head.starts_with("<?xml")
        || head.starts_with("<head")
        || head.starts_with("<body")
}

/// Evaluates a page through `BrowserTab` with zero silent script truncation.
/// Every missing script, capped fetch, JS trap, or zero-pixel skeleton emits an explicit
/// `HydrationFault`.
fn hydrate_with_oracle<F>(
    site_id: &str,
    url: &str,
    html: &str,
    css: &str,
    max_js_bytes: usize,
    mut fetch_ext: F,
) -> SiteHydrationResult
where
    F: FnMut(&str, usize) -> Result<String, HydrationFault>,
{
    let t0 = Instant::now();
    let parsed = parse_html5(html);
    let mut faults: Vec<HydrationFault> = Vec::new();
    let mut ext_map: BTreeMap<String, String> = BTreeMap::new();
    let mut inline_count = 0usize;
    let mut external_declared = 0usize;
    let mut external_fetched = 0usize;
    let mut external_total_bytes = 0usize;
    let mut seen_ext: BTreeSet<String> = BTreeSet::new();

    for tag in &parsed.script_tags {
        match tag {
            ScriptTag::Inline(_) => inline_count = inline_count.saturating_add(1),
            ScriptTag::External(src) => {
                external_declared = external_declared.saturating_add(1);
                let resolved = resolve_script_url(url, src);
                if !seen_ext.insert(resolved.clone()) {
                    continue;
                }
                if is_data_url(&resolved) {
                    match decode_data_js_url(&resolved) {
                        Ok(Some(body)) => {
                            if body.len() > max_js_bytes {
                                faults.push(HydrationFault::FetchLimitExceeded {
                                    url: resolved,
                                    limit_bytes: max_js_bytes,
                                });
                            } else {
                                external_fetched = external_fetched.saturating_add(1);
                                external_total_bytes = external_total_bytes.saturating_add(body.len());
                                ext_map.insert(resolved, body);
                            }
                        }
                        Ok(None) => {}
                        Err(trap) => {
                            faults.push(HydrationFault::DataUrlDecodeError {
                                url: resolved,
                                reason: format!("{trap:?}"),
                            });
                        }
                    }
                    continue;
                }
                if !is_http_or_https(&resolved) {
                    faults.push(HydrationFault::AirlockFetchError {
                        url: resolved,
                        reason: "unsupported_scheme".to_string(),
                    });
                    continue;
                }
                match fetch_ext(&resolved, max_js_bytes) {
                    Ok(body) => {
                        if body.len() > max_js_bytes {
                            faults.push(HydrationFault::FetchLimitExceeded {
                                url: resolved,
                                limit_bytes: max_js_bytes,
                            });
                        } else if is_non_js_html_payload(&body) {
                            faults.push(HydrationFault::NonJsPayload {
                                url: resolved,
                                reason: "html_payload_returned_for_script".to_string(),
                            });
                        } else {
                            external_fetched = external_fetched.saturating_add(1);
                            external_total_bytes = external_total_bytes.saturating_add(body.len());
                            ext_map.insert(resolved, body);
                        }
                    }
                    Err(f) => faults.push(f),
                }
            }
        }
    }

    let mut iso_faults: Vec<HydrationFault> = Vec::new();
    let mut scripts: Vec<ScriptExecTrace> = Vec::new();
    let mut iso_passed = 0usize;
    let mut seen_exec: BTreeSet<String> = BTreeSet::new();
    for (idx, tag) in parsed.script_tags.iter().enumerate() {
        match tag {
            ScriptTag::Inline(src) => {
                let st = Instant::now();
                let mut d = parsed.clone();
                let mut vm = RegVm::new(oracle_policy());
                vm.set_page_url(url);
                let label = format!("INL#{idx}");
                match vm.eval_ts_with_doc(src, Some(&mut d)) {
                    Ok(_) => {
                        iso_passed = iso_passed.saturating_add(1);
                        scripts.push(ScriptExecTrace {
                            index: idx,
                            kind: "inline",
                            label,
                            bytes: src.len(),
                            iso_ok: true,
                            fuel_used: vm.fuel_used(),
                            elapsed_ms: st.elapsed().as_millis() as u64,
                            error: None,
                            diagnostic_pinpoint: None,
                        });
                    }
                    Err(trap) => {
                        let diag = pinpoint_trap_in_source(url, src, &trap, vm.fuel_used());
                        iso_faults.push(classify_js_trap_to_fault(&label, &trap, vm.fuel_used()));
                        scripts.push(ScriptExecTrace {
                            index: idx,
                            kind: "inline",
                            label,
                            bytes: src.len(),
                            iso_ok: false,
                            fuel_used: vm.fuel_used(),
                            elapsed_ms: st.elapsed().as_millis() as u64,
                            error: Some(format!("{trap:?}")),
                            diagnostic_pinpoint: diag,
                        });
                    }
                }
            }
            ScriptTag::External(src_url) => {
                let resolved = resolve_script_url(url, src_url);
                if !seen_exec.insert(resolved.clone()) {
                    continue;
                }
                let Some(js) = ext_map.get(&resolved) else {
                    continue;
                };
                let st = Instant::now();
                let mut d = parsed.clone();
                let mut vm = RegVm::new(oracle_policy());
                vm.set_page_url(url);
                let short_name = resolved
                    .rsplit('/')
                    .next()
                    .unwrap_or(&resolved)
                    .split('?')
                    .next()
                    .unwrap_or(&resolved);
                let label = format!("EXT#{idx}:{}", sanitize_ascii(short_name, 48));
                match vm.eval_ts_with_doc(js, Some(&mut d)) {
                    Ok(_) => {
                        iso_passed = iso_passed.saturating_add(1);
                        scripts.push(ScriptExecTrace {
                            index: idx,
                            kind: "external",
                            label,
                            bytes: js.len(),
                            iso_ok: true,
                            fuel_used: vm.fuel_used(),
                            elapsed_ms: st.elapsed().as_millis() as u64,
                            error: None,
                            diagnostic_pinpoint: None,
                        });
                    }
                    Err(trap) => {
                        let diag = pinpoint_trap_in_source(url, js, &trap, vm.fuel_used());
                        iso_faults.push(classify_js_trap_to_fault(&label, &trap, vm.fuel_used()));
                        scripts.push(ScriptExecTrace {
                            index: idx,
                            kind: "external",
                            label,
                            bytes: js.len(),
                            iso_ok: false,
                            fuel_used: vm.fuel_used(),
                            elapsed_ms: st.elapsed().as_millis() as u64,
                            error: Some(format!("{trap:?}")),
                            diagnostic_pinpoint: diag,
                        });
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
    tab.set_max_data_scripts(Some(data_budget));
    let seq_executed = match tab.load_page(url, html, css, oracle_policy()) {
        Ok(report) => {
            for (ti, trap) in report.blocked_traps.iter().enumerate() {
                faults.push(classify_js_trap_to_fault(
                    &format!("SEQ_TRAP#{ti}"),
                    trap,
                    report.fuel_used,
                ));
            }
            report.scripts_executed
        }
        Err(e) => {
            faults.push(HydrationFault::JsRuntimeTrap {
                script_label: "BrowserTab::load_page".to_string(),
                detail: format!("{e:?}"),
            });
            0
        }
    };
    let _ = iso_faults;

    let paint = measure_paint_metrics(&tab);
    if paint.dom_nodes > 2 && paint.non_skeleton_text_chars == 0 && paint.draw_images == 0 {
        faults.push(HydrationFault::ZeroNonSkeletonPaint {
            dom_nodes: paint.dom_nodes,
            paint_cmds: paint.paint_cmds,
        });
    }

    SiteHydrationResult {
        site_id: site_id.to_string(),
        url: url.to_string(),
        html_bytes: html.len(),
        inline_count,
        external_declared,
        external_fetched,
        external_total_bytes,
        iso_passed,
        seq_executed,
        paint,
        faults,
        scripts,
        elapsed_ms: t0.elapsed().as_millis() as u64,
    }
}

fn line_col_at(src: &str, byte_idx: usize) -> (usize, usize) {
    let clamped = byte_idx.min(src.len());
    let prefix = &src.as_bytes()[..clamped];
    let mut line = 1usize;
    let mut last_nl = 0usize;
    for (idx, &b) in prefix.iter().enumerate() {
        if b == b'\n' {
            line = line.saturating_add(1);
            last_nl = idx.saturating_add(1);
        }
    }
    (line, clamped.saturating_sub(last_nl).saturating_add(1))
}

fn snippet_around(src: &str, byte_idx: usize, radius: usize) -> String {
    let mut start = byte_idx.saturating_sub(radius);
    while start > 0 && !src.is_char_boundary(start) {
        start = start.saturating_sub(1);
    }
    let mut end = byte_idx.saturating_add(radius).min(src.len());
    while end < src.len() && !src.is_char_boundary(end) {
        end = end.saturating_add(1);
    }
    sanitize_ascii(src.get(start..end).unwrap_or(""), 160)
}

fn collect_proto_candidates(stmt: &str) -> String {
    let mut found = Vec::new();
    for pat in [
        ".prototype",
        "__proto__",
        ".constructor",
        "setPrototypeOf",
        "defineProperty",
        "defineProperties",
        "Object.assign",
        "Reflect.",
    ] {
        if let Some(pos) = stmt.find(pat) {
            let ctx = snippet_around(stmt, pos, 36);
            found.push(format!("{pat}=>`{ctx}`"));
        }
    }
    found.join("; ")
}

fn pinpoint_line_in_iife(url: &str, src: &str) -> Option<String> {
    let lines: Vec<&str> = src.lines().collect();
    if lines.len() <= 2 || lines.len() > 400 {
        return None;
    }
    let tail = if src.contains("}).call(this)") {
        "\n}).call(this);"
    } else {
        "\n})();"
    };
    let mut last_ok_line = 0usize;
    for (li, line) in lines.iter().enumerate() {
        if li < 2 {
            continue;
        }
        let mut prefix = String::new();
        for p in &lines[..=li] {
            prefix.push_str(p);
            prefix.push('\n');
        }
        prefix.push_str(tail);
        let mut lvm = RegVm::new(oracle_policy());
        lvm.set_page_url(url);
        match lvm.eval_ts(&prefix) {
            Ok(_) => last_ok_line = li + 1,
            Err(JsTrap::PrototypePollutionBlocked) => {
                return Some(format!(
                    "last_ok_line={last_ok_line}, trap_line={} stmt=`{}`",
                    li + 1,
                    sanitize_ascii(line, 220)
                ));
            }
            Err(_) => {}
        }
    }
    None
}

fn pinpoint_trap_in_source(url: &str, src: &str, trap: &JsTrap, fuel_used: u64) -> Option<String> {
    match trap {
        JsTrap::PrototypePollutionBlocked => {
            if let Some(line_hit) = pinpoint_line_in_iife(url, src) {
                return Some(format!("fuel={fuel_used} {line_hit}"));
            }
            let cands = collect_proto_candidates(src);
            if cands.is_empty() {
                Some(format!("fuel={fuel_used} (no static match)"))
            } else {
                Some(format!("fuel={fuel_used} static_matches=[{cands}]"))
            }
        }
        JsTrap::ParseError(msg) => {
            if src.contains("\\u0") {
                if let Some(idx) = src.find(".\\u").or_else(|| src.find("\\u0275")) {
                    let (l, c) = line_col_at(src, idx);
                    return Some(format!(
                        "@line={l}:col={c} ident_unicode_escape=`{}`",
                        snippet_around(src, idx, 40)
                    ));
                }
            }
            Some(format!("parse_msg={}", sanitize_ascii(msg, 120)))
        }
        _ => Some(format!("fuel={fuel_used}")),
    }
}

fn decode_airlock_response(raw: &[u8], fallback_url: &str, max_bytes: usize) -> Result<(String, String), String> {
    if raw.len() >= 9 && raw[0] <= 9 {
        let ulen = u32::from_le_bytes([raw[1], raw[2], raw[3], raw[4]]) as usize;
        if ulen <= 4096 && raw.len() >= 9usize.saturating_add(ulen) {
            let bpos = 5 + ulen;
            let blen = u32::from_le_bytes([raw[bpos], raw[bpos + 1], raw[bpos + 2], raw[bpos + 3]]) as usize;
            if bpos + 4 + blen == raw.len() {
                if blen > max_bytes {
                    return Err(format!("airlock_body_exceeded:{blen}>{max_bytes}"));
                }
                let u = String::from_utf8_lossy(&raw[5..bpos]).into_owned();
                let body = String::from_utf8_lossy(&raw[bpos + 4..]).into_owned();
                return if raw[0] == 0 {
                    Ok((if u.is_empty() { fallback_url.into() } else { u }, body))
                } else {
                    Err(format!("airlock_{}:{}", raw[0], sanitize_ascii(&body, 64)))
                };
            }
        }
    }
    let text = String::from_utf8_lossy(raw);
    let marker = "\n__BLIND_STATUS__:";
    let Some(pos) = text.rfind(marker) else {
        return Err("airlock_malformed_frame".to_string());
    };
    let body = text.get(..pos).unwrap_or("");
    if body.len() > max_bytes {
        return Err(format!("airlock_body_exceeded:{}>{max_bytes}", body.len()));
    }
    let mut parts = text.get(pos.saturating_add(marker.len())..).unwrap_or("").trim().splitn(2, ' ');
    let code = parts.next().unwrap_or("0").parse::<u16>().unwrap_or(0);
    if !(200..400).contains(&code) {
        return Err(format!("http_{code}"));
    }
    Ok((parts.next().unwrap_or(fallback_url).trim().into(), body.into()))
}

fn fetch_via_airlock(kind: &str, url: &str, max_bytes: usize) -> Result<(String, String), String> {
    if let Some(sock) = env::var("BLINDBROWSER_AIRLOCK_SOCK").ok().filter(|s| !s.trim().is_empty()) {
        return fetch_via_sock(&sock, kind, url, max_bytes);
    }
    if Path::new(DEFAULT_AIRLOCK_SOCK).exists() {
        return fetch_via_sock(DEFAULT_AIRLOCK_SOCK, kind, url, max_bytes);
    }
    let bin = env::var("BLINDBROWSER_COSMIC_BRIDGE_BIN")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            let rel = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../firmware/blindos/cosmic_bridge/target/release/cosmic_bridge");
            if rel.exists() {
                rel
            } else if Path::new("/tmp/fg5_x/cosmic_bridge").exists() {
                PathBuf::from("/tmp/fg5_x/cosmic_bridge")
            } else {
                PathBuf::from("cosmic_bridge")
            }
        });
    let out = Command::new(bin)
        .args(["--fetch-once", kind, url])
        .output()
        .map_err(|e| format!("bridge_spawn:{e}"))?;
    if out.stdout.is_empty() && !out.status.success() {
        return Err(format!(
            "bridge_exit:{}",
            sanitize_ascii(&String::from_utf8_lossy(&out.stderr), 80)
        ));
    }
    decode_airlock_response(&out.stdout, url, max_bytes)
}

fn fetch_via_sock(sock_path: &str, kind: &str, url: &str, max_bytes: usize) -> Result<(String, String), String> {
    let mut stream = UnixStream::connect(sock_path).map_err(|e| format!("airlock_connect:{e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(15)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    stream
        .write_all(format!("{kind} {url}\n").as_bytes())
        .map_err(|e| format!("airlock_write:{e}"))?;
    let _ = stream.shutdown(Shutdown::Write);
    let cap = max_bytes.saturating_add(4128);
    let mut raw = Vec::new();
    stream
        .take((cap as u64).saturating_add(1))
        .read_to_end(&mut raw)
        .map_err(|e| format!("airlock_read:{e}"))?;
    if raw.len() > cap {
        return Err(format!("airlock_body_exceeded:>{max_bytes}"));
    }
    decode_airlock_response(&raw, url, max_bytes)
}

fn fetch_with_curl_fallback(url: &str, max_bytes: usize) -> Result<String, String> {
    let out = Command::new("curl")
        .args([
            "-sSL",
            "--max-time",
            "15",
            "--max-filesize",
            &max_bytes.to_string(),
            "-A",
            "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
            url,
        ])
        .output()
        .map_err(|e| format!("curl_spawn:{e}"))?;
    if !out.status.success() {
        return Err(format!("curl_status:{}", out.status));
    }
    if out.stdout.len() > max_bytes {
        return Err(format!("curl_exceeded:{}>{max_bytes}", out.stdout.len()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len().saturating_add(8));
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || !c.is_ascii() => {
                out.push_str(&format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn format_report_json(results: &[SiteHydrationResult], histogram: &[ZipfBucket]) -> String {
    let mut out = String::new();
    out.push_str("{\n  \"summary\": {\n");
    let total_sites = results.len();
    let total_declared: usize = results.iter().map(|r| r.external_declared).sum();
    let total_fetched: usize = results.iter().map(|r| r.external_fetched).sum();
    let total_faults: usize = results.iter().map(|r| r.faults.len()).sum();
    let total_non_skel_sites = results
        .iter()
        .filter(|r| r.paint.non_skeleton_text_chars > 0 || r.paint.draw_images > 0)
        .count();
    out.push_str(&format!("    \"sites\": {total_sites},\n"));
    out.push_str(&format!("    \"external_declared\": {total_declared},\n"));
    out.push_str(&format!("    \"external_fetched\": {total_fetched},\n"));
    out.push_str(&format!("    \"total_faults\": {total_faults},\n"));
    out.push_str(&format!("    \"sites_with_non_skeleton_paint\": {total_non_skel_sites}\n  }},\n"));

    out.push_str("  \"zipf_histogram\": [\n");
    for (idx, b) in histogram.iter().enumerate() {
        let sites_json: Vec<String> = b.sites.iter().map(|s| json_escape(s)).collect();
        let comma = if idx + 1 < histogram.len() { "," } else { "" };
        out.push_str(&format!(
            "    {{\"rank\": {}, \"kernel\": {}, \"reason\": {}, \"hits\": {}, \"sites\": [{}]}}{}\n",
            idx + 1,
            json_escape(b.kernel),
            json_escape(&b.reason),
            b.hits,
            sites_json.join(", "),
            comma
        ));
    }
    out.push_str("  ],\n  \"sites\": [\n");
    for (idx, r) in results.iter().enumerate() {
        let comma = if idx + 1 < results.len() { "," } else { "" };
        let faults_json: Vec<String> = r
            .faults
            .iter()
            .map(|f| {
                let (k, reason) = f.bucket_key();
                format!(
                    "{{\"kind\": {}, \"kernel\": {}, \"detail\": {}}}",
                    json_escape(f.fault_kind()),
                    json_escape(k),
                    json_escape(&reason)
                )
            })
            .collect();
        out.push_str(&format!(
            concat!(
                "    {{\n",
                "      \"site_id\": {}, \"url\": {}, \"html_bytes\": {},\n",
                "      \"inline_count\": {}, \"external_declared\": {}, \"external_fetched\": {},\n",
                "      \"external_total_bytes\": {}, \"iso_passed\": {}, \"seq_executed\": {},\n",
                "      \"paint_cmds\": {}, \"text_runs\": {}, \"non_skeleton_text_chars\": {},\n",
                "      \"draw_images\": {}, \"agent_nodes\": {}, \"link_nodes\": {}, \"dom_nodes\": {},\n",
                "      \"elapsed_ms\": {}, \"faults\": [{}]\n",
                "    }}{}\n"
            ),
            json_escape(&r.site_id),
            json_escape(&r.url),
            r.html_bytes,
            r.inline_count,
            r.external_declared,
            r.external_fetched,
            r.external_total_bytes,
            r.iso_passed,
            r.seq_executed,
            r.paint.paint_cmds,
            r.paint.text_runs,
            r.paint.non_skeleton_text_chars,
            r.paint.draw_images,
            r.paint.agent_nodes,
            r.paint.link_nodes,
            r.paint.dom_nodes,
            r.elapsed_ms,
            faults_json.join(", "),
            comma
        ));
    }
    out.push_str("  ]\n}\n");
    out
}

#[test]
fn offline_wc_shadow_hydration_counterfactual_knockout() {
    let html = concat!(
        r#"<!doctype html><html><body>"#,
        r#"<template id="card-tpl"><section><span>Hydrated Live Card</span><slot name="badge">Fallback</slot></section></template>"#,
        r#"<ytd-card id="host"><span slot="badge">Projected Badge</span><span>Skeleton</span></ytd-card>"#,
        r#"<script src="https://ex.test/wc_app.js"></script>"#,
        r#"</body></html>"#
    );
    let wc_js = r#"
        class YtdCard extends HTMLElement {
            connectedCallback() {
                if (!this.shadowRoot) {
                    const sr = this.attachShadow({ mode: "open" });
                    const tpl = document.getElementById("card-tpl");
                    sr.appendChild(tpl.content.cloneNode(true));
                }
            }
        }
        customElements.define("ytd-card", YtdCard);
    "#;

    let res_on = hydrate_with_oracle("wc_on", "https://ex.test/", html, "", MAX_LIVE_JS_BYTES, |_, _| {
        Ok(wc_js.to_string())
    });
    let res_off = hydrate_with_oracle("wc_off", "https://ex.test/", html, "", MAX_LIVE_JS_BYTES, |_, _| {
        Err(HydrationFault::AirlockFetchError {
            url: "https://ex.test/wc_app.js".to_string(),
            reason: "js_disabled".to_string(),
        })
    });

    assert_eq!(res_on.iso_passed, 1);
    assert_eq!(res_on.seq_executed, 1);
    assert!(res_on.faults.is_empty(), "expected 0 faults: {:?}", res_on.faults);
    assert!(res_off.faults.iter().any(|f| matches!(f, HydrationFault::AirlockFetchError { .. })));
    assert_ne!(
        res_on.paint.sample_text_preview, res_off.paint.sample_text_preview,
        "counterfactual knockout: JS-on paint must differ from JS-off skeleton"
    );
    assert!(
        res_on.paint.sample_text_preview.contains("Hydrated Live Card"),
        "expected ShadowRoot template text in PaintCmd::TextRun, got: {}",
        res_on.paint.sample_text_preview
    );
    assert!(
        res_on.paint.sample_text_preview.contains("Projected Badge"),
        "expected <slot> projected light-DOM text in PaintCmd::TextRun, got: {}",
        res_on.paint.sample_text_preview
    );
    assert!(
        !res_on.paint.sample_text_preview.contains("Skeleton"),
        "unslotted light-DOM skeleton must be hidden behind shadow root, got: {}",
        res_on.paint.sample_text_preview
    );
    assert!(
        !res_off.paint.sample_text_preview.contains("Hydrated Live Card"),
        "inert <template> must not paint when JS is off, got: {}",
        res_off.paint.sample_text_preview
    );
    assert!(res_off.paint.sample_text_preview.contains("Skeleton"));
}

#[test]
fn truncation_emits_fault_never_ok() {
    let html = concat!(
        r#"<!doctype html><html><body><p>Shell</p>"#,
        r#"<script src="https://cdn.example/s1.js"></script>"#,
        r#"<script src="https://cdn.example/s2.js"></script>"#,
        r#"<script src="https://cdn.example/s3.js"></script>"#,
        r#"<script src="https://cdn.example/heavy_bundle.js"></script>"#,
        r#"</body></html>"#
    );
    let big_bundle = format!("var x = \"{}\";", "a".repeat(2048));
    let res = hydrate_with_oracle("cap_test", "https://cdn.example/", html, "", 1024, |u, cap| {
        if u.ends_with("heavy_bundle.js") {
            Ok(big_bundle.clone())
        } else if u.ends_with("s2.js") {
            Err(HydrationFault::AirlockTruncated {
                url: u.to_string(),
                cap_bytes: cap,
                actual_bytes: 9_860_000,
            })
        } else {
            Ok("var ok = 1;".to_string())
        }
    });

    assert_eq!(res.external_declared, 4);
    assert_eq!(res.external_fetched, 2);
    assert!(res.faults.iter().any(|f| matches!(f, HydrationFault::FetchLimitExceeded { .. })));
    assert!(res.faults.iter().any(|f| matches!(f, HydrationFault::AirlockTruncated { .. })));
    let hist = build_zipf_histogram(&[res]);
    assert!(hist.iter().any(|b| b.kernel == "K0-Airlock"));
}

#[test]
fn live_top20_hydration_oscilloscope() {
    if env::var("BLINDBROWSER_LIVE_HYDRATION").as_deref() != Ok("1") {
        return;
    }

    let sites: &[(&str, &str)] = &[
        ("youtube", "https://www.youtube.com/"),
        ("wikipedia", "https://en.wikipedia.org/wiki/Main_Page"),
        ("github", "https://github.com/"),
        ("reddit", "https://www.reddit.com/"),
        ("hackernews", "https://news.ycombinator.com/"),
        ("x", "https://x.com/"),
        ("amazon", "https://www.amazon.com/"),
        ("google", "https://www.google.com/"),
        ("bbc", "https://www.bbc.com/"),
        ("stackoverflow", "https://stackoverflow.com/"),
        ("mdn", "https://developer.mozilla.org/en-US/"),
        ("cloudflare", "https://www.cloudflare.com/"),
        ("nytimes", "https://www.nytimes.com/"),
        ("apple", "https://www.apple.com/"),
        ("microsoft", "https://www.microsoft.com/en-us/"),
        ("duckduckgo", "https://duckduckgo.com/"),
        ("react", "https://react.dev/"),
        ("angular", "https://angular.dev/"),
        ("polymer", "https://polymer-library.polymer-project.org/"),
        ("blindlabs", "https://blindlabs.ai/os/"),
    ];

    let mut results = Vec::new();
    for &(site_id, url) in sites {
        if env::var("BLINDBROWSER_YT_ONLY").as_deref() == Ok("1") && site_id != "youtube" {
            continue;
        }
        let html_res = fetch_via_airlock("html", url, MAX_LIVE_HTML_BYTES)
            .map(|(_, body)| body)
            .or_else(|_| fetch_with_curl_fallback(url, MAX_LIVE_HTML_BYTES));
        let html = match html_res {
            Ok(h) => h,
            Err(reason) => {
                results.push(SiteHydrationResult {
                    site_id: site_id.to_string(),
                    url: url.to_string(),
                    html_bytes: 0,
                    inline_count: 0,
                    external_declared: 0,
                    external_fetched: 0,
                    external_total_bytes: 0,
                    iso_passed: 0,
                    seq_executed: 0,
                    paint: PaintMetrics {
                        paint_cmds: 0,
                        text_runs: 0,
                        non_skeleton_text_chars: 0,
                        draw_images: 0,
                        fill_rects: 0,
                        agent_nodes: 0,
                        link_nodes: 0,
                        dom_nodes: 0,
                        sample_text_preview: String::new(),
                    },
                    faults: vec![HydrationFault::AirlockFetchError {
                        url: url.to_string(),
                        reason,
                    }],
                    scripts: Vec::new(),
                    elapsed_ms: 0,
                });
                continue;
            }
        };

        let mut airlock_caps: Vec<HydrationFault> = Vec::new();
        let mut res = hydrate_with_oracle(site_id, url, &html, "", MAX_LIVE_JS_BYTES, |script_url, cap| {
            match fetch_via_airlock("js", script_url, cap) {
                Ok((_, body)) => Ok(body),
                Err(airlock_err) => {
                    if airlock_err.contains("exceeded memory cap") || airlock_err.contains("body_exceeded") {
                        airlock_caps.push(HydrationFault::AirlockTruncated {
                            url: script_url.to_string(),
                            cap_bytes: 2 * 1024 * 1024,
                            actual_bytes: 0,
                        });
                    }
                    fetch_with_curl_fallback(script_url, cap).map_err(|curl_err| {
                        HydrationFault::AirlockFetchError {
                            url: script_url.to_string(),
                            reason: format!("{airlock_err}|{curl_err}"),
                        }
                    })
                }
            }
        });
        res.faults.extend(airlock_caps);
        results.push(res);
    }

    let histogram = build_zipf_histogram(&results);
    let json = format_report_json(&results, &histogram);
    fs::write(REPORT_OUT_PATH, &json).expect("write /tmp/top100_hydration_report.json");

    println!("=== TOP-20 FULL-BUNDLE HYDRATION OSCILLOSCOPE ===");
    for r in &results {
        println!(
            "SITE {:14} html={:7}B ext={}/{} ({:8}B) iso={}/{} seq={} dom={} paint={} text_chars={} imgs={} links={} faults={} ({}ms)",
            r.site_id,
            r.html_bytes,
            r.external_fetched,
            r.external_declared,
            r.external_total_bytes,
            r.iso_passed,
            r.scripts.len(),
            r.seq_executed,
            r.paint.dom_nodes,
            r.paint.paint_cmds,
            r.paint.non_skeleton_text_chars,
            r.paint.draw_images,
            r.paint.link_nodes,
            r.faults.len(),
            r.elapsed_ms,
        );
        if r.site_id == "youtube" || env::var("BLINDBROWSER_TRACE_ALL").as_deref() == Ok("1") {
            for s in &r.scripts {
                if !s.iso_ok || s.bytes > 10_000 {
                    println!(
                        "  [{}] {} ({} B) ok={} fuel={} ms={} err={:?} diag={:?}",
                        s.index, s.label, s.bytes, s.iso_ok, s.fuel_used, s.elapsed_ms, s.error, s.diagnostic_pinpoint
                    );
                }
            }
        }
    }
    println!("=== ZIPFIAN FAILURE HISTOGRAM (TOP 25) ===");
    for (idx, b) in histogram.iter().take(25).enumerate() {
        println!(
            "  #{:02} {:12} hits={:3} reason={} sites={:?}",
            idx + 1,
            b.kernel,
            b.hits,
            b.reason,
            b.sites
        );
    }
}

#[test]
fn turn0_youtube_pinpoint_probe() {
    if env::var("BLINDBROWSER_TURN0_PROBE").as_deref() != Ok("1") {
        return;
    }
    for (tag, expr) in [
        ("typeof_Symbol_iterator", "typeof Symbol.iterator"),
        ("defProp_Array_proto_sym", "var s=Symbol('Symbol.iterator'); Object.defineProperty(Array.prototype, s, {configurable:true,writable:true,value:function(){}});"),
        ("defProp_Symbol_iterator", "var s=Symbol('Symbol.iterator'); Object.defineProperty(Symbol, 'iterator', {configurable:true,writable:true,value:s});"),
        ("set_b_proto_Event", "function b(){} b.__proto__ = Event;"),
        ("set_b_prototype_Event_proto", "function b(){} b.prototype = Event.prototype;"),
    ] {
        let mut vm = RegVm::new(oracle_policy());
        println!("MICRO {tag} => {:?}", vm.eval_ts(expr));
    }
    if let Ok(kdiag) = fs::read_to_string("/tmp/yt_kevlar_diag.js") {
        let lines: Vec<&str> = kdiag.lines().collect();
        println!("KEVLAR_DIAG total lines={}", lines.len());
        let suffix = "\n}catch(e){}}).call(this,this.default_kevlar_base);";
        // Binary search the first prefix (lines[0..end]) that fails to parse/compile/run
        let mut lo = 10usize;
        let mut hi = lines.len().saturating_sub(2);
        let mut first_err: Option<(usize, String)> = None;
        while lo <= hi {
            let mid = lo + (hi - lo) / 2;
            let mut buf = lines[..mid].join("\n");
            buf.push_str(suffix);
            let mut vm = RegVm::new(oracle_policy());
            vm.set_page_url("https://www.youtube.com/");
            match vm.eval_ts(&buf) {
                Ok(_) => lo = mid.saturating_add(1),
                Err(JsTrap::ParseError(_)) => {
                    // might have split inside multiline block; nudge forward up to 30 lines
                    let mut found_clean_ok = false;
                    for d in 1..=30 {
                        if mid + d <= hi {
                            let mut b2 = lines[..mid + d].join("\n");
                            b2.push_str(suffix);
                            let mut vm2 = RegVm::new(oracle_policy());
                            if vm2.eval_ts(&b2).is_ok() {
                                lo = mid + d + 1;
                                found_clean_ok = true;
                                break;
                            }
                        }
                    }
                    if !found_clean_ok {
                        let mut b0 = lines[..mid].join("\n");
                        b0.push_str(suffix);
                        let mut vm0 = RegVm::new(oracle_policy());
                        let e = vm0.eval_ts(&b0);
                        first_err = Some((mid, format!("{e:?}")));
                        hi = mid.saturating_sub(1);
                    }
                }
                Err(e) => {
                    first_err = Some((mid, format!("{e:?} fuel={}", vm.fuel_used())));
                    hi = mid.saturating_sub(1);
                }
            }
        }
        println!("KEVLAR_FIRST_PREFIX_ERR={first_err:?}");
        if let Some((err_line, _)) = first_err {
            let ctx_start = err_line.saturating_sub(3);
            let ctx_end = (err_line + 3).min(lines.len());
            for lno in ctx_start..ctx_end {
                println!("  L{}: {}", lno + 1, sanitize_ascii(lines[lno], 220));
            }
        }
        // Also check parse+compile of 50k, 100k, 500k, 1M, 2M, 4M, 9.8M prefixes to locate register file overflow
        for frac in [100usize, 500, 1000, 2000, 5000, 10000, 20000, 32785] {
            let end = frac.min(lines.len().saturating_sub(2));
            let mut buf = lines[..end].join("\n");
            buf.push_str(suffix);
            let mut vm = RegVm::new(oracle_policy());
            vm.set_page_url("https://www.youtube.com/");
            let res = vm.eval_ts(&buf);
            println!("  KEVLAR_PREFIX lines=1..{end} ({}B) -> {:?} fuel={}", buf.len(), res, vm.fuel_used());
        }
    }
}
