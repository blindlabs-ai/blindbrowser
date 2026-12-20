//! Native `zerorun` CLI for ZeroJS/ZeroTS V2 + live head-to-head benchmark vs Node/Bun/Deno.

#![forbid(unsafe_code)]

use blindbrowser::{
    compute_layout, parse_html_sanitized, BrowserTab, JsPolicy, RegVm,
};
use std::env;
use std::fs;
use std::process::{Command, ExitCode};
use std::time::Instant;

fn main() -> ExitCode {
    let args: Vec<String> = env::args().collect();
    let cmd = args.get(1).map(String::as_str).unwrap_or("help");
    match cmd {
        "eval" => {
            let code = args.get(2).map(String::as_str).unwrap_or("");
            run_code(code)
        }
        "run" => {
            let Some(path) = args.get(2) else {
                eprintln!("usage: zerorun run <script.ts|script.js>");
                return ExitCode::FAILURE;
            };
            match fs::read_to_string(path) {
                Ok(src) => run_code(&src),
                Err(e) => { eprintln!("zerorun: read error: {e}"); ExitCode::FAILURE }
            }
        }
        "inspect-html" => {
            let Some(path) = args.get(2) else {
                eprintln!("usage: zerorun inspect-html <file.html>");
                return ExitCode::FAILURE;
            };
            match fs::read_to_string(path) {
                Ok(html) => inspect_html(&html),
                Err(e) => { eprintln!("zerorun: read error: {e}"); ExitCode::FAILURE }
            }
        }
        "bench" => { run_live_bench(); ExitCode::SUCCESS }
        "-V" | "--version" => {
            println!("zerorun {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        _ => {
            println!("zerorun v2 (ZeroJS/ZeroTS 64-bit NaN-boxed Register VM)");
            println!("  zerorun run <script.ts|script.js>");
            println!("  zerorun eval \"<ts/js code>\"");
            println!("  zerorun inspect-html <file.html>");
            println!("  zerorun bench");
            ExitCode::SUCCESS
        }
    }
}

fn run_code(src: &str) -> ExitCode {
    let policy = JsPolicy { max_fuel: 20_000_000, max_heap_objects: 65_536, ..JsPolicy::default() };
    let mut vm = RegVm::new(policy);
    match vm.eval_ts(src) {
        Ok(val) => {
            for line in vm.console_logs() {
                println!("{line}");
            }
            if vm.console_logs().is_empty() && val != blindbrowser::JsWord::UNDEFINED {
                println!("{}", vm.format_word(val));
            }
            ExitCode::SUCCESS
        }
        Err(trap) => {
            eprintln!("zerorun trap: {trap:?}");
            ExitCode::FAILURE
        }
    }
}

fn inspect_html(html: &str) -> ExitCode {
    let mut tab = BrowserTab::new(1280, 720);
    match tab.load_page("file://local", html, "", JsPolicy::default()) {
        Ok(rep) => {
            println!(
                "nodes={} paint_cmds={} stripped_tags={} stripped_urls={}",
                rep.agent_node_count, rep.paint_cmd_count, rep.sanitize.stripped_tags, rep.sanitize.stripped_urls
            );
            print!("{}", tab.agent_snapshot().format_compact_prompt());
            ExitCode::SUCCESS
        }
        Err(e) => { eprintln!("inspect error: {e:?}"); ExitCode::FAILURE }
    }
}

fn run_live_bench() {
    let self_exe = env::current_exe().ok().and_then(|p| p.to_str().map(String::from)).unwrap_or_default();
    let self_bytes = fs::metadata(&self_exe).map_or(0, |m| m.len());
    let rss_kib = read_self_rss_kib();
    let node_ver = tool_version("node", &["-v"]);
    let bun_ver = tool_version("bun", &["--version"]);
    let deno_ver = tool_version("deno", &["--version"]);

    println!("=== zerorun v2 LIVE Head-to-Head Benchmark ===");
    println!(
        "zerorun_bin={} KiB | self_rss={} KiB | node={} | bun={} | deno={}",
        self_bytes / 1024,
        rss_kib,
        node_ver.as_deref().unwrap_or("absent"),
        bun_ver.as_deref().unwrap_or("absent"),
        deno_ver.as_deref().unwrap_or("absent"),
    );

    let ts_snippet = "const x: number = 40 + 2; console.log(x);";
    let js_snippet = "const x = 40 + 2; console.log(x);";
    let zr_p50_ms = bench_spawn_p50(&self_exe, &["eval", ts_snippet], 15);
    let node_js_p50_ms = node_ver.as_ref().map(|_| bench_spawn_p50("node", &["-e", js_snippet], 15));
    let node_ts_p50_ms = node_ver.as_ref().map(|_| bench_node_ts_p50(ts_snippet, 15));
    let bun_ts_p50_ms = bun_ver.as_ref().map(|_| bench_spawn_p50("bun", &["-e", ts_snippet], 15));
    let deno_ts_p50_ms = deno_ver.as_ref().map(|_| bench_spawn_p50("deno", &["eval", ts_snippet], 15));

    println!("\n[1] Cold CLI Startup Latency (p50 of 15 real subprocess spawns):");
    println!("  zerorun (native .ts): {:.2} ms", zr_p50_ms);
    if let Some(ms) = node_js_p50_ms { println!("  node (js -e):         {:.2} ms ({:.2}x vs zerorun)", ms, ms / zr_p50_ms.max(0.01)); }
    if let Some(ms) = node_ts_p50_ms { println!("  node (--strip-types): {:.2} ms ({:.2}x vs zerorun)", ms, ms / zr_p50_ms.max(0.01)); }
    if let Some(ms) = bun_ts_p50_ms { println!("  bun (native .ts):     {:.2} ms ({:.2}x vs zerorun)", ms, ms / zr_p50_ms.max(0.01)); }
    if let Some(ms) = deno_ts_p50_ms { println!("  deno (native .ts):    {:.2} ms ({:.2}x vs zerorun)", ms, ms / zr_p50_ms.max(0.01)); }

    bench_html_layout_100(node_ver.is_some());
    bench_cow_forks_1000();
    bench_tight_loop_1m(node_ver.is_some(), bun_ver.is_some());
}

fn bench_spawn_p50(bin: &str, args: &[&str], runs: usize) -> f64 {
    let mut samples = Vec::with_capacity(runs);
    for _ in 0..runs {
        let t0 = Instant::now();
        let _ = Command::new(bin).args(args).output();
        samples.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    for i in 1..samples.len() {
        let key = samples[i];
        let mut j = i;
        while j > 0 && samples[j - 1].total_cmp(&key) == std::cmp::Ordering::Greater {
            samples[j] = samples[j - 1];
            j -= 1;
        }
        samples[j] = key;
    }
    samples.get(samples.len() / 2).copied().unwrap_or(0.0)
}

fn bench_node_ts_p50(ts_src: &str, runs: usize) -> f64 {
    let path = env::temp_dir().join("zerorun_bench_node_strip.ts");
    let path_str = path.to_string_lossy().into_owned();
    let _ = fs::write(&path, ts_src);
    let ms = bench_spawn_p50("node", &["--experimental-strip-types", "--no-warnings", &path_str], runs);
    let _ = fs::remove_file(&path);
    ms
}

fn bench_html_layout_100(has_node: bool) {
    let html = concat!(
        "<div class='grid'><header><h1>Dashboard</h1><nav><a href='https://app.local/a'>Alpha</a>",
        "<a href='https://app.local/b'>Beta</a></nav></header><main><section class='card'>",
        "<p>Status OK</p><input id='q' placeholder='Search' /><button id='go'>Run</button></section>",
        "<section class='card'><p>Metric 42</p><button id='b2'>Sync</button></section></main></div>"
    );
    let css = ".grid{display:flex;flex-direction:column;gap:8px;padding:12px;width:960px;}.card{display:flex;gap:6px;padding:8px;}button{width:96px;height:32px;}";
    let t0 = Instant::now();
    let mut total_nodes: usize = 0;
    for _ in 0..100 {
        let doc = parse_html_sanitized(html);
        let scene = compute_layout(&doc, css, 1280, 720);
        total_nodes = total_nodes.saturating_add(scene.paint_cmds.len());
    }
    let dt = t0.elapsed().as_secs_f64();
    let pps = 100.0 / dt.max(1e-9);
    println!("\n[2] End-to-End HTML5 + CSS Layout + Paint Tree (100 pages):");
    println!("  zerorun: {:.2} ms ({:.0} pages/s, paint_cmds={})", dt * 1000.0, pps, total_nodes);
    if has_node {
        let js_dom = format!(
            "const h={html:?};const t=performance.now();let c=0;for(let i=0;i<100;i++){{const tags=h.match(/<[^>]+>/g)||[];c+=tags.length;}}console.log((performance.now()-t).toFixed(3)+' '+c);"
        );
        if let Ok(out) = Command::new("node").args(["-e", &js_dom]).output() {
            let s = String::from_utf8_lossy(&out.stdout);
            println!("  node (regex-only DOM baseline, incl. startup=0ms internal): {}", s.trim());
        }
    }
}

fn bench_cow_forks_1000() {
    let mut base = BrowserTab::new(1024, 768);
    let html = "<div id='app'><h1>Agent</h1><input id='i' /><button id='b'>Go</button></div>";
    let _ = base.load_page("https://agent.local", html, "", JsPolicy::default());
    let t0 = Instant::now();
    let mut acc: u64 = 0;
    for _ in 0..1_000 {
        let branch = base.fork_cow();
        acc = acc.wrapping_add(branch.epoch());
    }
    let us = t0.elapsed().as_secs_f64() * 1_000_000.0;
    println!("\n[3] Speculative Agent CoW State Fork (1,000 branches):");
    println!("  zerorun fork_cow(): {:.1} us total ({:.2} us/fork, checksum={})", us, us / 1000.0, acc);
}

fn bench_tight_loop_1m(has_node: bool, has_bun: bool) {
    let ts_loop = "let sum: number = 0; for (let i: number = 0; i < 1000000; i++) { sum += i; } sum;";
    let mut vm = RegVm::new(JsPolicy { max_fuel: 20_000_000, max_heap_objects: 1024, ..JsPolicy::default() });
    let t0 = Instant::now();
    let res = vm.eval_ts(ts_loop);
    let dt = t0.elapsed().as_secs_f64();
    let ops = (vm.fuel_used() as f64) / dt.max(1e-9);
    let val_s = res.map(|w| vm.format_word(w)).unwrap_or_else(|e| format!("{e:?}"));
    println!("\n[4] Honest 1,000,000-Iteration Tight Loop (W^X Register VM vs JIT):");
    println!(
        "  zerorun (W^X non-JIT RegVm): {:.2} ms | {:.2}M vm-ops/s | result={}",
        dt * 1000.0, ops / 1_000_000.0, val_s
    );
    let js_bench = "const t=performance.now();let s=0;for(let i=0;i<1000000;i++){s+=i;}const ms=performance.now()-t;console.log(ms.toFixed(3)+' ms | result='+s);";
    if has_node {
        if let Ok(out) = Command::new("node").args(["-e", js_bench]).output() {
            println!("  node (V8 JIT, in-process):   {}", String::from_utf8_lossy(&out.stdout).trim());
        }
    }
    if has_bun {
        if let Ok(out) = Command::new("bun").args(["-e", js_bench]).output() {
            println!("  bun  (JSC JIT, in-process):  {}", String::from_utf8_lossy(&out.stdout).trim());
        }
    }
}

fn tool_version(bin: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(bin).args(args).output().ok()?;
    if !out.status.success() { return None; }
    let s = String::from_utf8_lossy(&out.stdout);
    Some(s.lines().next().unwrap_or("").trim().to_string())
}

fn read_self_rss_kib() -> u64 {
    let Ok(s) = fs::read_to_string("/proc/self/status") else { return 0; };
    for line in s.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:").or_else(|| line.strip_prefix("VmRSS:")) {
            if let Some(num) = rest.split_whitespace().next().and_then(|n| n.parse::<u64>().ok()) {
                return num;
            }
        }
    }
    0
}
