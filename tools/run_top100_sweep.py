#!/usr/bin/env python3
"""Canonical Top-100 Real-World Full-Bundle Hydration Sweep Harness.

Fetches HTML + ALL external <script src> up to 16 MiB (zero silent truncation)
for a canonical 100-origin real-world corpus into /tmp/top100_cache/, runs the
compiled blindbrowser release engine (BrowserTab + RegVm + zerorun check), and
writes /tmp/top100_full_report.json plus a ranked Zipfian failure histogram.
"""

from __future__ import annotations

import argparse
from collections import Counter, defaultdict
from concurrent.futures import ThreadPoolExecutor, as_completed
import json
import os
from pathlib import Path
import subprocess
import sys
import time
from typing import Dict, List, Optional, Tuple

REPO_ROOT = Path(
    os.environ.get("BLINDBROWSER_ROOT") or Path(__file__).resolve().parent.parent
)
DEFAULT_CACHE_DIR = Path("/tmp/top100_cache")
DEFAULT_TARGET_DIR = Path("/tmp/bb_target_frontier")
DEFAULT_REPORT_PATH = Path("/tmp/top100_full_report.json")

MAX_HTML_BYTES = 16 * 1024 * 1024
MAX_JS_BYTES = 16 * 1024 * 1024
USER_AGENT = (
    "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 "
    "(KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36"
)

# Canonical 100-origin real-world Top-100 corpus across 10 categories,
# including React/Next/Polymer/Angular/Vue/Lit SPAs and zero login-wall-only
# dead endpoints where a public landing page exists.
TOP100_SITES: List[Tuple[str, str, str]] = [
    # Search (10)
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
    # Social & Community (10)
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
    # Video, Audio & Media (10)
    ("youtube", "video", "https://www.youtube.com/"),
    ("twitch", "video", "https://www.twitch.tv/"),
    ("vimeo", "video", "https://vimeo.com/watch-home?lohp=1"),
    ("dailymotion", "video", "https://www.dailymotion.com/"),
    ("netflix", "video", "https://www.netflix.com/"),
    ("spotify", "video", "https://open.spotify.com/"),
    ("soundcloud", "video", "https://soundcloud.com/"),
    ("tiktok", "video", "https://www.tiktok.com/"),
    ("rottentomatoes", "video", "https://www.rottentomatoes.com/"),
    ("patreon", "video", "https://www.patreon.com/"),
    # News & Publishing (10)
    ("bbc", "news", "https://www.bbc.com/"),
    ("cnn", "news", "https://www.cnn.com/"),
    ("nytimes", "news", "https://www.nytimes.com/"),
    ("theguardian", "news", "https://www.theguardian.com/us"),
    ("apnews", "news", "https://apnews.com/"),
    ("npr", "news", "https://www.npr.org/"),
    ("techcrunch", "news", "https://techcrunch.com/"),
    ("aljazeera", "news", "https://www.aljazeera.com/"),
    ("cbc", "news", "https://www.cbc.ca/"),
    ("dw", "news", "https://www.dw.com/en/top-stories/s-9097"),
    # Code & Developer Platforms (10)
    ("github", "dev", "https://github.com/"),
    ("gitlab", "dev", "https://about.gitlab.com/"),
    ("npmjs", "dev", "https://www.npmjs.com/"),
    ("crates_io", "dev", "https://crates.io/"),
    ("pypi", "dev", "https://pypi.org/"),
    ("rust_lang", "dev", "https://rust-lang.org/"),
    ("python_org", "dev", "https://www.python.org/"),
    ("nodejs", "dev", "https://nodejs.org/en"),
    ("codepen", "dev", "https://codepen.io/"),
    ("dev_to", "dev", "https://dev.to/"),
    # Docs, Reference & Modern SPA Frameworks (12)
    ("wikipedia", "docs", "https://en.wikipedia.org/wiki/Rust_(programming_language)"),
    ("mdn", "docs", "https://developer.mozilla.org/en-US/"),
    ("docs_rs", "docs", "https://docs.rs/"),
    ("ms_learn", "docs", "https://learn.microsoft.com/en-us/"),
    ("react_dev", "docs", "https://react.dev/"),
    ("vuejs", "docs", "https://vuejs.org/"),
    ("angular", "docs", "https://angular.dev/"),
    ("polymer", "docs", "https://polymer-library.polymer-project.org/"),
    ("lit", "docs", "https://lit.dev/"),
    ("nextjs", "docs", "https://nextjs.org/"),
    ("archlinux", "docs", "https://archlinux.org/"),
    ("arxiv", "docs", "https://arxiv.org/"),
    # Commerce & Retail (8)
    ("walmart", "commerce", "https://www.walmart.com/"),
    ("etsy", "commerce", "https://www.etsy.com/"),
    ("shopify", "commerce", "https://www.shopify.com/"),
    ("target", "commerce", "https://www.target.com/"),
    ("bestbuy", "commerce", "https://www.bestbuy.com/"),
    ("apple", "commerce", "https://www.apple.com/"),
    ("ikea", "commerce", "https://www.ikea.com/us/en/"),
    ("nike", "commerce", "https://www.nike.com/"),
    # AI & Research (10)
    ("openai", "ai", "https://openai.com/"),
    ("anthropic", "ai", "https://www.anthropic.com/"),
    ("huggingface", "ai", "https://huggingface.co/"),
    ("deepmind", "ai", "https://deepmind.google/"),
    ("perplexity", "ai", "https://www.perplexity.ai/"),
    ("mistral", "ai", "https://mistral.ai/"),
    ("cohere", "ai", "https://cohere.com/"),
    ("kaggle", "ai", "https://www.kaggle.com/"),
    ("pytorch", "ai", "https://pytorch.org/"),
    ("blindlabs", "ai", "https://blindlabs.ai/os/"),
    # Cloud & Infrastructure (10)
    ("aws", "cloud", "https://aws.amazon.com/"),
    ("gcloud", "cloud", "https://cloud.google.com/"),
    ("azure", "cloud", "https://azure.microsoft.com/en-us/"),
    ("cloudflare", "cloud", "https://www.cloudflare.com/"),
    ("vercel", "cloud", "https://vercel.com/"),
    ("netlify", "cloud", "https://www.netlify.com/"),
    ("digitalocean", "cloud", "https://www.digitalocean.com/"),
    ("hetzner", "cloud", "https://www.hetzner.com/"),
    ("supabase", "cloud", "https://supabase.com/"),
    ("ibm", "cloud", "https://www.ibm.com/us-en"),
    # Finance & Productivity (10)
    ("paypal", "finance", "https://www.paypal.com/us/home"),
    ("stripe", "finance", "https://stripe.com/"),
    ("coinbase", "finance", "https://www.coinbase.com/"),
    ("yahoo_finance", "finance", "https://finance.yahoo.com/"),
    ("tradingview", "finance", "https://www.tradingview.com/"),
    ("wise", "finance", "https://wise.com/"),
    ("notion", "finance", "https://www.notion.com/"),
    ("figma", "finance", "https://www.figma.com/"),
    ("trello", "finance", "https://trello.com/"),
    ("dropbox", "finance", "https://www.dropbox.com/"),
]

PROBE_RS_SOURCE = r"""#![forbid(unsafe_code)]

use blindbrowser::agent_dom::{decode_data_js_url, resolve_script_url};
use blindbrowser::{
    layout_document_v2, parse_html5, BrowserTab, FetchHook, JsPolicy, JsTrap, LayoutScene,
    MediaEnv, PaintCmd, RegVm, ScriptTag,
};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

const MAX_JS_BYTES: usize = 16 * 1024 * 1024;

fn oracle_policy() -> JsPolicy {
    JsPolicy {
        max_fuel: 2_000_000,
        max_heap_objects: 262_144,
        max_call_depth: 96,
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

fn classify_trap(trap: &JsTrap) -> (&'static str, String) {
    match trap {
        JsTrap::ParseError(msg) => {
            if msg.contains("compile:") || msg.contains("too many") || msg.contains("register") {
                ("K1-Compile", normalize_detail(msg))
            } else {
                ("K1-Parse", normalize_detail(msg))
            }
        }
        JsTrap::PrototypePollutionBlocked => {
            ("K5-Security", "PrototypePollutionBlocked".to_string())
        }
        JsTrap::DynamicCodeForbidden => ("K5-Security", "DynamicCodeForbidden".to_string()),
        JsTrap::EgressBlocked(reason) => (
            "K5-Security",
            format!("EgressBlocked:{}", sanitize_ascii(reason, 80)),
        ),
        JsTrap::FuelExhausted => ("K1-Vm", "FuelExhausted".to_string()),
        JsTrap::HeapLimitExceeded => ("K2-Runtime", "HeapLimitExceeded".to_string()),
        JsTrap::CallDepthExceeded => ("K2-Runtime", "CallDepthExceeded".to_string()),
        JsTrap::TypeError(msg) => (
            "K2-Runtime",
            format!("TypeError:{}", normalize_detail(msg)),
        ),
        JsTrap::RuntimeError(msg) => (
            "K2-Runtime",
            format!("RuntimeError:{}", normalize_detail(msg)),
        ),
    }
}

fn detect_bot_wall(html: &str) -> Option<&'static str> {
    if html.contains("awsWafCookieDomainList") || html.contains("window.gokuProps") {
        return Some("aws_waf_challenge");
    }
    if html.contains("cf-chl-bypass")
        || html.contains("Just a moment...")
        || html.contains("Enable JavaScript and cookies to continue")
    {
        return Some("cloudflare_challenge");
    }
    if html.contains("Pardon Our Interruption") {
        return Some("bot_wall_interruption");
    }
    None
}

fn list_scripts(html_path: &str, base_url: &str) {
    let bytes = fs::read(html_path).expect("read html");
    let html = String::from_utf8_lossy(&bytes);
    let parsed = parse_html5(&html);
    let mut seen = BTreeSet::new();
    for tag in &parsed.script_tags {
        if let ScriptTag::External(src) = tag {
            let resolved = resolve_script_url(base_url, src);
            let clean = resolved.replace('\n', "").replace('\r', "").replace('\t', "");
            if (clean.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("http://"))
                || clean.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("https://")))
                && seen.insert(clean.clone())
            {
                println!("{clean}");
            }
        }
    }
}

fn collect_paint_metrics(scene: &LayoutScene) -> (usize, usize, usize, usize, String) {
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
    (text_runs, non_skeleton_text_chars, draw_images, fill_rects, preview)
}

fn eval_site(site_id: &str, site_dir_str: &str) {
    let t0 = Instant::now();
    let site_dir = Path::new(site_dir_str);
    let eff_url = fs::read_to_string(site_dir.join("eff_url.txt"))
        .unwrap_or_default()
        .trim()
        .to_string();
    let html_bytes_raw = fs::read(site_dir.join("index.html")).unwrap_or_default();
    let html = String::from_utf8_lossy(&html_bytes_raw).into_owned();
    let mut faults: Vec<(&'static str, String)> = Vec::new();
    let mut bot_walled = false;

    if let Some(wall) = detect_bot_wall(&html) {
        bot_walled = true;
        faults.push(("K0-BotWall", wall.to_string()));
    }

    let manifest_txt = fs::read_to_string(site_dir.join("manifest.tsv")).unwrap_or_default();
    let mut ext_map: BTreeMap<String, String> = BTreeMap::new();
    let mut ext_fetch_faults: BTreeMap<String, (&'static str, String)> = BTreeMap::new();
    let mut external_total_bytes = 0usize;

    for line in manifest_txt.lines() {
        let mut parts = line.splitn(4, '\t');
        let Some(status) = parts.next() else { continue };
        let Some(_sz_s) = parts.next() else { continue };
        let Some(rel_path) = parts.next() else { continue };
        let Some(url) = parts.next() else { continue };
        if status == "ok" {
            if let Ok(raw) = fs::read(site_dir.join(rel_path)) {
                if raw.len() > MAX_JS_BYTES {
                    ext_fetch_faults.insert(
                        url.to_string(),
                        ("K0-Fetch", format!("exceeded_max_bytes:{MAX_JS_BYTES}")),
                    );
                } else {
                    external_total_bytes = external_total_bytes.saturating_add(raw.len());
                    ext_map.insert(
                        url.to_string(),
                        String::from_utf8_lossy(&raw).into_owned(),
                    );
                }
            } else {
                ext_fetch_faults.insert(url.to_string(), ("K0-Fetch", "cache_read_error".to_string()));
            }
        } else {
            let kernel = if status.starts_with("bot_wall") || status.starts_with("http_403") || status.starts_with("http_401") {
                "K0-BotWall"
            } else {
                "K0-Fetch"
            };
            ext_fetch_faults.insert(url.to_string(), (kernel, status.to_string()));
        }
    }

    let parsed = parse_html5(&html);
    let mut inline_count = 0usize;
    let mut external_declared = 0usize;
    let mut external_fetched = 0usize;
    let mut iso_ok = 0usize;
    let mut iso_total = 0usize;
    let mut seen_ext = BTreeSet::new();

    for tag in &parsed.script_tags {
        match tag {
            ScriptTag::Inline(src) => {
                inline_count = inline_count.saturating_add(1);
                if bot_walled {
                    continue;
                }
                iso_total = iso_total.saturating_add(1);
                let mut d = parsed.clone();
                let mut vm = RegVm::new(oracle_policy());
                vm.set_page_url(&eff_url);
                if vm.eval_ts_with_doc(src, Some(&mut d)).is_ok() {
                    iso_ok = iso_ok.saturating_add(1);
                }
            }
            ScriptTag::External(src) => {
                let resolved = resolve_script_url(&eff_url, src);
                if !seen_ext.insert(resolved.clone()) {
                    continue;
                }
                external_declared = external_declared.saturating_add(1);
                if resolved.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")) {
                    match decode_data_js_url(&resolved) {
                        Ok(Some(body)) => {
                            if body.len() > MAX_JS_BYTES {
                                faults.push(("K0-Fetch", format!("exceeded_max_bytes:{MAX_JS_BYTES}")));
                            } else {
                                external_fetched = external_fetched.saturating_add(1);
                                external_total_bytes = external_total_bytes.saturating_add(body.len());
                                ext_map.insert(resolved.clone(), body);
                            }
                        }
                        Ok(None) => {}
                        Err(t) => faults.push(classify_trap(&t)),
                    }
                    continue;
                }
                if let Some((k, r)) = ext_fetch_faults.get(&resolved) {
                    faults.push((k, r.clone()));
                } else if let Some(js) = ext_map.get(&resolved) {
                    external_fetched = external_fetched.saturating_add(1);
                    if !bot_walled {
                        iso_total = iso_total.saturating_add(1);
                        let mut d = parsed.clone();
                        let mut vm = RegVm::new(oracle_policy());
                        vm.set_page_url(&eff_url);
                        if vm.eval_ts_with_doc(js, Some(&mut d)).is_ok() {
                            iso_ok = iso_ok.saturating_add(1);
                        }
                    }
                } else {
                    faults.push(("K0-Fetch", "missing_from_manifest".to_string()));
                }
            }
        }
    }

    let env_off = MediaEnv::new(1280, 720);
    let scene_off = layout_document_v2(&parsed, "", &env_off);
    let (text_runs_off, non_skel_off, draw_images_off, _fill_rects_off, _) =
        collect_paint_metrics(&scene_off);
    let dom_nodes_off = parsed.nodes.len();
    let paint_cmds_off = scene_off.paint_cmds.len();
    let ssr_readable = !bot_walled && (non_skel_off > 0 || draw_images_off > 0);

    let data_budget = ext_map
        .keys()
        .filter(|u| u.get(..5).is_some_and(|p| p.eq_ignore_ascii_case("data:")))
        .count();
    let ext_arc = Arc::new(ext_map);
    let mut tab = BrowserTab::new(1280, 720);
    let ext_reader = Arc::clone(&ext_arc);
    tab.set_cooperative_event_loop(true);
    tab.set_script_loader(FetchHook::new(move |u: &str| {
        ext_reader
            .get(u)
            .cloned()
            .ok_or_else(|| format!("unfetched:{u}"))
    }));
    tab.set_max_data_scripts(Some(data_budget));

    let seq_executed = if bot_walled {
        0
    } else {
        match tab.load_page(&eff_url, &html, "", oracle_policy()) {
            Ok(report) => {
                for trap in &report.blocked_traps {
                    faults.push(classify_trap(trap));
                }
                let _ = tab.tick_event_loop(0, 1280.0, 720.0, 20_000);
                let _ = tab.tick_event_loop(16, 1280.0, 720.0, 20_000);
                let _ = tab.tick_event_loop(32, 1280.0, 720.0, 20_000);
                report.scripts_executed
            }
            Err(e) => {
                faults.push(("K2-Runtime", format!("load_page:{e:?}")));
                0
            }
        }
    };

    for hf in tab.hydration_faults() {
        let kernel = if hf.contains("PrototypePollutionBlocked")
            || hf.contains("DynamicCodeForbidden")
            || hf.contains("EgressBlocked")
        {
            "K5-Security"
        } else if hf.starts_with("script_chunk_fetch_failed:") {
            "K0-Fetch"
        } else if hf.contains("FuelExhausted") {
            "K1-Vm"
        } else {
            "K2-Runtime"
        };
        faults.push((kernel, normalize_detail(hf)));
    }

    let scene = tab.layout();
    let (text_runs, non_skeleton_text_chars, draw_images, fill_rects, preview) =
        collect_paint_metrics(scene);
    let snap = tab.agent_snapshot();
    let dom_nodes = tab.document().nodes.len();
    let paint_cmds = scene.paint_cmds.len();
    let delta_dom_nodes = (dom_nodes as isize) - (dom_nodes_off as isize);
    let delta_paint_cmds = (paint_cmds as isize) - (paint_cmds_off as isize);
    let delta_text_runs = (text_runs as isize) - (text_runs_off as isize);
    let delta_draw_images = (draw_images as isize) - (draw_images_off as isize);
    let js_causal_delta = !bot_walled
        && (dom_nodes != dom_nodes_off
            || paint_cmds != paint_cmds_off
            || text_runs != text_runs_off
            || draw_images != draw_images_off);
    if !bot_walled && dom_nodes > 2 && non_skeleton_text_chars == 0 && draw_images == 0 {
        faults.push(("K3-Hydration", "ZeroNonSkeletonPaint".to_string()));
    }
    let hydrated = !bot_walled && (non_skeleton_text_chars > 0 || draw_images > 0);
    let faults_json: Vec<String> = faults
        .iter()
        .map(|(k, r)| format!("{{\"kernel\":{},\"reason\":{}}}", json_escape(k), json_escape(r)))
        .collect();

    println!(
        "{{\"site_id\":{},\"url\":{},\"bot_walled\":{},\"hydrated\":{},\"ssr_readable\":{},\"js_causal_delta\":{},\"html_bytes\":{},\"inline_count\":{},\"external_declared\":{},\"external_fetched\":{},\"external_total_bytes\":{},\"iso_ok\":{},\"iso_total\":{},\"seq_executed\":{},\"dom_nodes_off\":{},\"paint_cmds_off\":{},\"text_runs_off\":{},\"non_skeleton_text_chars_off\":{},\"draw_images_off\":{},\"dom_nodes\":{},\"paint_cmds\":{},\"text_runs\":{},\"non_skeleton_text_chars\":{},\"draw_images\":{},\"delta_dom_nodes\":{},\"delta_paint_cmds\":{},\"delta_text_runs\":{},\"delta_draw_images\":{},\"fill_rects\":{},\"agent_nodes\":{},\"elapsed_ms\":{},\"preview\":{},\"faults\":[{}]}}",
        json_escape(site_id),
        json_escape(&eff_url),
        if bot_walled { "true" } else { "false" },
        if hydrated { "true" } else { "false" },
        if ssr_readable { "true" } else { "false" },
        if js_causal_delta { "true" } else { "false" },
        html_bytes_raw.len(),
        inline_count,
        external_declared,
        external_fetched,
        external_total_bytes,
        iso_ok,
        iso_total,
        seq_executed,
        dom_nodes_off,
        paint_cmds_off,
        text_runs_off,
        non_skel_off,
        draw_images_off,
        dom_nodes,
        paint_cmds,
        text_runs,
        non_skeleton_text_chars,
        draw_images,
        delta_dom_nodes,
        delta_paint_cmds,
        delta_text_runs,
        delta_draw_images,
        fill_rects,
        snap.nodes.len(),
        t0.elapsed().as_millis(),
        json_escape(&preview),
        faults_json.join(",")
    );
}

fn main() {
    let args: Vec<String> = env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("--list-scripts") => {
            let html_path = args.get(2).expect("html path");
            let base_url = args.get(3).expect("base url");
            list_scripts(html_path, base_url);
        }
        Some("--eval-site") => {
            let site_id = args.get(2).expect("site_id");
            let site_dir = args.get(3).expect("site_dir");
            eval_site(site_id, site_dir);
        }
        _ => {
            eprintln!("usage: _bb_sweep_driver --list-scripts <html_path> <base_url> | --eval-site <site_id> <site_dir>");
            std::process::exit(2);
        }
    }
}
"""


def build_engine_and_probe(target_dir: Path, cache_dir: Path, skip_build: bool) -> Tuple[Path, Path]:
    env = dict(os.environ)
    env.pop("RUSTFLAGS", None)
    env["CARGO_TARGET_DIR"] = str(target_dir)

    if not skip_build:
        t0 = time.monotonic()
        res = subprocess.run(
            ["cargo", "build", "--release", "--offline", "--lib", "--bin", "zerorun"],
            cwd=str(REPO_ROOT),
            env=env,
            capture_output=True,
            text=True,
        )
        if res.returncode != 0:
            raise RuntimeError(f"cargo build failed:\n{res.stderr}\n{res.stdout}")
        print(f"[build] cargo release lib + zerorun ready in {time.monotonic() - t0:.2f}s")

    rlib = target_dir / "release" / "libblindbrowser.rlib"
    zerorun_bin = target_dir / "release" / "zerorun"
    if not rlib.is_file() or not zerorun_bin.is_file():
        raise RuntimeError(f"missing compiled artifacts in {target_dir / 'release'}")

    # Quick zerorun binary sanity check
    zr = subprocess.run([str(zerorun_bin), "eval", "1 + 2"], capture_output=True, text=True, timeout=5)
    if zr.returncode != 0 or zr.stdout.strip() != "3":
        raise RuntimeError(f"zerorun sanity check failed: rc={zr.returncode} out={zr.stdout!r} err={zr.stderr!r}")

    cache_dir.mkdir(parents=True, exist_ok=True)
    probe_rs = cache_dir / "_bb_sweep_driver.rs"
    probe_bin = cache_dir / "_bb_sweep_driver"
    src_changed = not probe_rs.is_file() or probe_rs.read_text(encoding="utf-8") != PROBE_RS_SOURCE
    rlib_newer = not probe_bin.is_file() or rlib.stat().st_mtime > probe_bin.stat().st_mtime
    if src_changed or rlib_newer:
        probe_rs.write_text(PROBE_RS_SOURCE, encoding="utf-8")
        t0 = time.monotonic()
        rc = subprocess.run(
            [
                "rustc",
                "--edition",
                "2021",
                "-O",
                "-L",
                str(target_dir / "release" / "deps"),
                "--extern",
                f"blindbrowser={rlib}",
                "-o",
                str(probe_bin),
                str(probe_rs),
            ],
            env=env,
            capture_output=True,
            text=True,
        )
        if rc.returncode != 0:
            raise RuntimeError(f"probe rustc compile failed:\n{rc.stderr}")
        print(f"[build] compiled _bb_sweep_driver against libblindbrowser.rlib in {time.monotonic() - t0:.2f}s")
    return probe_bin, zerorun_bin


def curl_fetch(url: str, max_bytes: int, timeout_s: int = 12) -> Tuple[str, Optional[str], bytes]:
    """Fetch URL via curl with browser UA and zero silent truncation."""
    marker = b"\n__BB_CURL_META__:"
    proc = subprocess.run(
        [
            "curl",
            "-sSL",
            "--compressed",
            "--max-time",
            str(timeout_s),
            "--max-filesize",
            str(max_bytes + 1),
            "-A",
            USER_AGENT,
            "-H",
            "Accept: text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8",
            "-H",
            "Accept-Language: en-US,en;q=0.9",
            "-H",
            "Sec-Fetch-Dest: document",
            "-H",
            "Sec-Fetch-Mode: navigate",
            "-H",
            "Sec-Fetch-Site: none",
            "-H",
            "Upgrade-Insecure-Requests: 1",
            "-w",
            "\n__BB_CURL_META__:%{http_code} %{url_effective}",
            url,
        ],
        capture_output=True,
    )
    raw = proc.stdout
    idx = raw.rfind(marker)
    if idx < 0:
        if proc.returncode == 63:
            return (f"exceeded_max_bytes:{max_bytes}", None, b"")
        err_s = proc.stderr.decode("ascii", errors="replace").strip().replace("\n", " ")[:96]
        return (f"curl_rc_{proc.returncode}:{err_s}", None, b"")

    body = raw[:idx]
    meta = raw[idx + len(marker) :].decode("utf-8", errors="replace").strip()
    parts = meta.split(" ", 1)
    try:
        code = int(parts[0])
    except ValueError:
        code = 0
    eff_url = parts[1].strip() if len(parts) > 1 else url

    if len(body) > max_bytes or proc.returncode == 63:
        return (f"exceeded_max_bytes:{max_bytes}", eff_url, b"")
    if proc.returncode != 0 and code == 0:
        err_s = proc.stderr.decode("ascii", errors="replace").strip().replace("\n", " ")[:96]
        return (f"curl_rc_{proc.returncode}:{err_s}", eff_url, b"")
    if code < 200 or code >= 400:
        return (f"http_{code}", eff_url, body)
    return ("ok", eff_url, body)


def looks_like_html_payload(body: bytes) -> bool:
    head = body[:128].lstrip(b"\xef\xbb\xbf \t\r\n").lower()
    return (
        head.startswith(b"<!doctype")
        or head.startswith(b"<html")
        or head.startswith(b"<?xml")
        or head.startswith(b"<head")
        or head.startswith(b"<body")
    )


def fetch_site_bundle(
    site_id: str,
    cat: str,
    url: str,
    cache_dir: Path,
    probe_bin: Path,
    refresh: bool,
) -> dict:
    sdir = cache_dir / site_id
    manifest_json_path = sdir / "manifest.json"
    manifest_tsv_path = sdir / "manifest.tsv"
    html_path = sdir / "index.html"
    eff_path = sdir / "eff_url.txt"
    ext_dir = sdir / "ext"

    if (
        not refresh
        and manifest_json_path.is_file()
        and manifest_tsv_path.is_file()
        and html_path.is_file()
        and eff_path.is_file()
    ):
        try:
            m = json.loads(manifest_json_path.read_text(encoding="utf-8"))
            if m.get("schema_version") == 2 and m.get("zero_truncation") is True:
                return {"site_id": site_id, "cached": True, **m}
        except Exception:
            pass

    sdir.mkdir(parents=True, exist_ok=True)
    ext_dir.mkdir(parents=True, exist_ok=True)
    # Clean stale ext/*.js so old truncated caches never linger
    for old_js in ext_dir.glob("*.js"):
        old_js.unlink(missing_ok=True)

    status, eff_url, html_bytes = curl_fetch(url, MAX_HTML_BYTES, timeout_s=12)
    final_url = eff_url or url
    eff_path.write_text(final_url, encoding="utf-8")

    if status != "ok":
        html_path.write_bytes(b"")
        manifest_tsv_path.write_text("", encoding="utf-8")
        meta = {
            "schema_version": 2,
            "zero_truncation": True,
            "site_id": site_id,
            "category": cat,
            "url": url,
            "eff_url": final_url,
            "fetch_status": status,
            "html_bytes": 0,
            "external_urls": 0,
            "external_ok": 0,
            "external_failed": 0,
        }
        manifest_json_path.write_text(json.dumps(meta, indent=2), encoding="utf-8")
        return {"site_id": site_id, "cached": False, **meta}

    html_path.write_bytes(html_bytes)

    ls_proc = subprocess.run(
        [str(probe_bin), "--list-scripts", str(html_path), final_url],
        capture_output=True,
        text=True,
        timeout=10,
    )
    script_urls = [ln.strip() for ln in ls_proc.stdout.splitlines() if ln.strip()]

    tsv_lines: List[str] = []
    ext_ok = 0
    ext_fail = 0
    manifest_entries: List[dict] = []

    def fetch_one_script(idx_url: Tuple[int, str]) -> Tuple[int, str, str, bytes]:
        idx, su = idx_url
        st, _u, body = curl_fetch(su, MAX_JS_BYTES, timeout_s=12)
        if st == "ok" and looks_like_html_payload(body):
            st = "non_js_html_payload"
            body = b""
        return (idx, su, st, body)

    results_map: Dict[int, Tuple[str, str, bytes]] = {}
    if script_urls:
        with ThreadPoolExecutor(max_workers=min(8, len(script_urls))) as ex:
            futs = [ex.submit(fetch_one_script, (i, su)) for i, su in enumerate(script_urls)]
            for fut in as_completed(futs):
                idx, su, st, body = fut.result()
                results_map[idx] = (su, st, body)

    for idx in range(len(script_urls)):
        su, st, body = results_map[idx]
        rel = ""
        sz = len(body)
        if st == "ok":
            rel = f"ext/{idx}.js"
            (sdir / rel).write_bytes(body)
            ext_ok += 1
        else:
            ext_fail += 1
        clean_su = su.replace("\t", "").replace("\n", "").replace("\r", "")
        clean_st = st.replace("\t", " ").replace("\n", " ").replace("\r", " ")
        tsv_lines.append(f"{clean_st}\t{sz}\t{rel}\t{clean_su}")
        manifest_entries.append({"idx": idx, "status": clean_st, "bytes": sz, "rel": rel, "url": clean_su})

    manifest_tsv_path.write_text("\n".join(tsv_lines) + ("\n" if tsv_lines else ""), encoding="utf-8")
    meta = {
        "schema_version": 2,
        "zero_truncation": True,
        "site_id": site_id,
        "category": cat,
        "url": url,
        "eff_url": final_url,
        "fetch_status": "ok",
        "html_bytes": len(html_bytes),
        "external_urls": len(script_urls),
        "external_ok": ext_ok,
        "external_failed": ext_fail,
        "scripts": manifest_entries,
    }
    manifest_json_path.write_text(json.dumps(meta, indent=2), encoding="utf-8")
    return {"site_id": site_id, "cached": False, **meta}


def _fallback_eval_record(
    site_id: str,
    cat: str,
    url: str,
    fetch_status: str,
    bot_walled: bool,
    html_bytes: int,
    external_declared: int,
    external_fetched: int,
    elapsed_ms: int,
    faults: List[dict],
) -> dict:
    return {
        "site_id": site_id,
        "category": cat,
        "url": url,
        "fetch_status": fetch_status,
        "bot_walled": bot_walled,
        "hydrated": False,
        "ssr_readable": False,
        "js_causal_delta": False,
        "html_bytes": html_bytes,
        "inline_count": 0,
        "external_declared": external_declared,
        "external_fetched": external_fetched,
        "external_total_bytes": 0,
        "iso_ok": 0,
        "iso_total": 0,
        "seq_executed": 0,
        "dom_nodes_off": 0,
        "paint_cmds_off": 0,
        "text_runs_off": 0,
        "non_skeleton_text_chars_off": 0,
        "draw_images_off": 0,
        "dom_nodes": 0,
        "paint_cmds": 0,
        "text_runs": 0,
        "non_skeleton_text_chars": 0,
        "draw_images": 0,
        "delta_dom_nodes": 0,
        "delta_paint_cmds": 0,
        "delta_text_runs": 0,
        "delta_draw_images": 0,
        "fill_rects": 0,
        "agent_nodes": 0,
        "elapsed_ms": elapsed_ms,
        "preview": "",
        "faults": faults,
    }


def eval_cached_site(
    site_id: str,
    cat: str,
    url: str,
    fetch_meta: dict,
    cache_dir: Path,
    probe_bin: Path,
    site_timeout_s: int,
) -> dict:
    sdir = cache_dir / site_id
    fstatus = fetch_meta.get("fetch_status", "unknown")
    if fstatus != "ok":
        kernel = "K0-BotWall" if fstatus in ("http_401", "http_403") else "K0-Fetch"
        return _fallback_eval_record(
            site_id, cat, url, fstatus, kernel == "K0-BotWall",
            0, 0, 0, 0, [{"kernel": kernel, "reason": fstatus}],
        )

    try:
        proc = subprocess.run(
            [str(probe_bin), "--eval-site", site_id, str(sdir)],
            capture_output=True,
            text=True,
            timeout=site_timeout_s,
        )
        if proc.returncode != 0 or not proc.stdout.strip():
            err_s = (proc.stderr or "").strip().replace("\n", " ")[:120]
            return _fallback_eval_record(
                site_id, cat, url, "ok", False,
                fetch_meta.get("html_bytes", 0),
                fetch_meta.get("external_urls", 0),
                fetch_meta.get("external_ok", 0),
                0,
                [{"kernel": "K1-Vm", "reason": f"driver_rc_{proc.returncode}:{err_s}"}],
            )
        rec = json.loads(proc.stdout.strip())
        rec["category"] = cat
        rec["fetch_status"] = "ok"
        return rec
    except subprocess.TimeoutExpired:
        return _fallback_eval_record(
            site_id, cat, url, "ok", False,
            fetch_meta.get("html_bytes", 0),
            fetch_meta.get("external_urls", 0),
            fetch_meta.get("external_ok", 0),
            site_timeout_s * 1000,
            [{"kernel": "K1-Vm", "reason": f"driver_timeout_{site_timeout_s}s"}],
        )


def build_zipf_histogram(results: List[dict]) -> List[dict]:
    counts: Counter[Tuple[str, str]] = Counter()
    sites_by_key: Dict[Tuple[str, str], set] = defaultdict(set)
    for r in results:
        sid = r["site_id"]
        for f in r.get("faults", []):
            key = (f["kernel"], f["reason"])
            counts[key] += 1
            sites_by_key[key].add(sid)
    ordered = sorted(counts.items(), key=lambda kv: (-kv[1], kv[0][0], kv[0][1]))
    hist = []
    for rank, ((kernel, reason), hits) in enumerate(ordered, 1):
        hist.append(
            {
                "rank": rank,
                "kernel": kernel,
                "reason": reason,
                "hits": hits,
                "sites": sorted(sites_by_key[(kernel, reason)]),
            }
        )
    return hist


def main() -> int:
    ap = argparse.ArgumentParser(description="Run full Top-100 zero-truncation hydration sweep.")
    ap.add_argument("--cache-dir", type=Path, default=DEFAULT_CACHE_DIR)
    ap.add_argument("--target-dir", type=Path, default=DEFAULT_TARGET_DIR)
    ap.add_argument("--out", type=Path, default=DEFAULT_REPORT_PATH)
    ap.add_argument("--refresh", action="store_true", help="Re-fetch all 100 origins and external scripts")
    ap.add_argument("--fetch-only", action="store_true", help="Populate /tmp/top100_cache only without running sweep")
    ap.add_argument("--no-build", action="store_true", help="Reuse existing cargo release build")
    ap.add_argument("--workers", type=int, default=12, help="Parallel fetch/eval workers")
    ap.add_argument("--site-timeout", type=int, default=25, help="Per-site eval timeout seconds")
    args = ap.parse_args()

    assert len(TOP100_SITES) == 100, f"expected 100 sites, got {len(TOP100_SITES)}"

    t_start = time.monotonic()
    skip_build = args.no_build or args.fetch_only
    probe_bin, _zerorun_bin = build_engine_and_probe(args.target_dir, args.cache_dir, skip_build)

    # Phase 1: Fetch / verify zero-truncation cache
    t_fetch = time.monotonic()
    fetch_metas: Dict[str, dict] = {}
    with ThreadPoolExecutor(max_workers=args.workers) as ex:
        fut_map = {
            ex.submit(fetch_site_bundle, sid, cat, url, args.cache_dir, probe_bin, args.refresh): sid
            for sid, cat, url in TOP100_SITES
        }
        for fut in as_completed(fut_map):
            m = fut.result()
            fetch_metas[m["site_id"]] = m
    fetch_sec = time.monotonic() - t_fetch
    live_cached = sum(1 for m in fetch_metas.values() if m.get("fetch_status") == "ok")
    total_ext_ok = sum(m.get("external_ok", 0) for m in fetch_metas.values())
    total_ext_urls = sum(m.get("external_urls", 0) for m in fetch_metas.values())
    print(
        f"[cache] {live_cached}/100 HTML OK | ext={total_ext_ok}/{total_ext_urls} fetched "
        f"in {fetch_sec:.2f}s -> {args.cache_dir}"
    )

    if args.fetch_only:
        return 0

    # Phase 2: Evaluate all 100 origins through compiled blindbrowser release engine
    t_eval = time.monotonic()
    eval_results: Dict[str, dict] = {}
    with ThreadPoolExecutor(max_workers=min(args.workers, os.cpu_count() or 8)) as ex:
        fut_map = {
            ex.submit(
                eval_cached_site,
                sid,
                cat,
                url,
                fetch_metas[sid],
                args.cache_dir,
                probe_bin,
                args.site_timeout,
            ): sid
            for sid, cat, url in TOP100_SITES
        }
        for fut in as_completed(fut_map):
            r = fut.result()
            eval_results[r["site_id"]] = r

    ordered_results = [eval_results[sid] for sid, _, _ in TOP100_SITES]
    histogram = build_zipf_histogram(ordered_results)
    eval_sec = time.monotonic() - t_eval

    live_200 = sum(1 for r in ordered_results if r["fetch_status"] == "ok" and not r["bot_walled"])
    bot_walled = sum(1 for r in ordered_results if r["bot_walled"])
    fetch_failed = sum(1 for r in ordered_results if r["fetch_status"] != "ok" and not r["bot_walled"])
    def has_fatal_trap(r: dict) -> bool:
        return any(
            f["kernel"] in ("K1-Parse", "K1-Compile", "K1-Vm", "K2-Runtime")
            for f in r.get("faults", [])
        )

    hydrated_sites = sum(1 for r in ordered_results if r["hydrated"])
    hydrated_clean = sum(
        1
        for r in ordered_results
        if r["hydrated"] and not any(f["kernel"] != "K5-Security" for f in r["faults"])
    )
    ssr_readable_sites = sum(1 for r in ordered_results if r.get("ssr_readable"))
    js_causal_delta_sites = sum(1 for r in ordered_results if r.get("js_causal_delta"))
    js_causally_mutated_sites = sum(
        1 for r in ordered_results if r.get("js_causal_delta") and not has_fatal_trap(r)
    )
    js_causally_hydrated_sites = sum(
        1
        for r in ordered_results
        if r.get("hydrated") and r.get("js_causal_delta") and not has_fatal_trap(r)
    )
    ssr_only_sites = sum(
        1 for r in ordered_results if r.get("ssr_readable") and not r.get("js_causal_delta")
    )
    delta_dom_nodes_total = sum(r.get("delta_dom_nodes", 0) for r in ordered_results)
    delta_paint_cmds_total = sum(r.get("delta_paint_cmds", 0) for r in ordered_results)
    delta_text_runs_total = sum(r.get("delta_text_runs", 0) for r in ordered_results)
    delta_draw_images_total = sum(r.get("delta_draw_images", 0) for r in ordered_results)
    ext_declared = sum(r["external_declared"] for r in ordered_results)
    ext_fetched = sum(r["external_fetched"] for r in ordered_results)
    ext_bytes = sum(r["external_total_bytes"] for r in ordered_results)
    iso_ok = sum(r["iso_ok"] for r in ordered_results)
    iso_total = sum(r["iso_total"] for r in ordered_results)
    seq_executed = sum(r["seq_executed"] for r in ordered_results)
    non_sec_faults = sum(
        1 for r in ordered_results for f in r["faults"] if f["kernel"] != "K5-Security"
    )
    sec_faults = sum(
        1 for r in ordered_results for f in r["faults"] if f["kernel"] == "K5-Security"
    )

    kernel_counts: Counter[str] = Counter()
    for r in ordered_results:
        for f in r["faults"]:
            kernel_counts[f["kernel"]] += 1

    report = {
        "summary": {
            "sites_total": len(ordered_results),
            "live_200_unblocked": live_200,
            "bot_walled": bot_walled,
            "fetch_failed": fetch_failed,
            "non_skeleton_hydrated_sites": hydrated_sites,
            "non_skeleton_hydrated_clean_sites": hydrated_clean,
            "ssr_readable_sites": ssr_readable_sites,
            "ssr_only_sites": ssr_only_sites,
            "js_causal_delta_sites": js_causal_delta_sites,
            "js_causally_mutated_sites": js_causally_mutated_sites,
            "js_causally_hydrated_sites": js_causally_hydrated_sites,
            "delta_dom_nodes_total": delta_dom_nodes_total,
            "delta_paint_cmds_total": delta_paint_cmds_total,
            "delta_text_runs_total": delta_text_runs_total,
            "delta_draw_images_total": delta_draw_images_total,
            "external_declared": ext_declared,
            "external_fetched": ext_fetched,
            "external_total_bytes": ext_bytes,
            "iso_ok": iso_ok,
            "iso_total": iso_total,
            "seq_executed": seq_executed,
            "total_non_sec_faults": non_sec_faults,
            "total_sec_faults": sec_faults,
            "kernel_totals": dict(sorted(kernel_counts.items())),
            "eval_sec": round(eval_sec, 3),
            "total_sec": round(time.monotonic() - t_start, 3),
        },
        "zipf_histogram": histogram,
        "sites": ordered_results,
    }
    args.out.write_text(json.dumps(report, indent=2), encoding="utf-8")

    print("\n=== FULL TOP-100 ZERO-TRUNCATION HYDRATION SCOREBOARD ===")
    print(
        f"sites={len(ordered_results)} live_200={live_200} bot_walled={bot_walled} "
        f"fetch_failed={fetch_failed} | NON_SKELETON_HYDRATED={hydrated_sites}/100 "
        f"(zero_non_sec_fault_hydrated={hydrated_clean}/100)"
    )
    print(
        "=== COUNTERFACTUAL JS=OFF vs JS=ON SCORECARD ===\n"
        f"  SSR_Readable (JS=OFF)       : {ssr_readable_sites}/100 (ssr_only={ssr_only_sites}/100)\n"
        f"  JS_Causally_Mutated (0 trap): {js_causally_mutated_sites}/100 "
        f"(raw_delta={js_causal_delta_sites}/100, causally_hydrated={js_causally_hydrated_sites}/100)\n"
        f"  Delta Totals (ON - OFF)     : dom_nodes={delta_dom_nodes_total:+d} "
        f"paint_cmds={delta_paint_cmds_total:+d} text_runs={delta_text_runs_total:+d} "
        f"draw_images={delta_draw_images_total:+d}"
    )
    print(
        f"ext_scripts={ext_fetched}/{ext_declared} ({ext_bytes / 1_048_576:.2f} MiB) | "
        f"iso={iso_ok}/{iso_total} | seq_executed={seq_executed} | "
        f"non_sec_faults={non_sec_faults} | sec_locks={sec_faults} | eval={eval_sec:.2f}s"
    )
    print(f"kernel_totals={dict(sorted(kernel_counts.items()))}")
    print("\n=== ZIPFIAN FAILURE HISTOGRAM (TOP 30) ===")
    for b in histogram[:30]:
        sites_preview = ",".join(b["sites"][:8]) + ("..." if len(b["sites"]) > 8 else "")
        print(
            f"  #{b['rank']:02d} {b['kernel']:12s} hits={b['hits']:4d} "
            f"reason={b['reason']} [{sites_preview}]"
        )
    print(f"\nReport written to {args.out}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
