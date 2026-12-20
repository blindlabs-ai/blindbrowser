//! Wave H22 Lane 5: Incremental ModuleGraph revision caching, lazy preseed promotion,
//! and bounded script-chunk / event-loop scheduling counterfactual laws.

use blindbrowser::{BrowserTab, FetchHook, JsPolicy, JsVal};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Instant;

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

fn synth_decoy_script(tag: u64, repeat: usize) -> String {
    let mut out = String::with_capacity(repeat * 64 + 64);
    for i in 0..repeat {
        out.push_str(&format!(
            "/* import {{ d{i} }} from './never_{tag}_{i}.js'; */\n"
        ));
    }
    out.push_str(&format!("window.__decoy_{tag} = {tag};\n"));
    out
}

#[test]
fn lazy_preseed_classic_vs_module_import_counterfactual() {
    let mut rng = SplitMix64(0x4822_0500_0001u64);
    let salt_classic = rng.next_u64() & 0xFFFF;
    let salt_mod = rng.next_u64() & 0xFFFF;
    assert_ne!(salt_classic, salt_mod);

    let decoy_base = "https://h22.blindlabs.test/assets/classic_";
    let entry_url = "https://h22.blindlabs.test/esm/entry.js";
    let dep_url = "https://h22.blindlabs.test/esm/dep.js";

    let mut classic_tab = BrowserTab::new(1024, 720);
    classic_tab.set_cooperative_event_loop(true);
    let mut mod_tab = BrowserTab::new(1024, 720);
    mod_tab.set_cooperative_event_loop(true);

    for i in 0..10u64 {
        let u = format!("{decoy_base}{i}.js");
        let src = synth_decoy_script(salt_classic.wrapping_add(i), 256);
        classic_tab.preseed_module_source(&u, &src);
        mod_tab.preseed_module_source(&u, &src);
    }
    let entry_src = format!(
        "import {{ depTag }} from './dep.js'; export const boot = 'MOD_' + depTag + '_{salt_mod}';"
    );
    let dep_src = format!("export const depTag = 'DEP_{salt_mod}';");
    classic_tab.preseed_module_source(entry_url, &entry_src);
    classic_tab.preseed_module_source(dep_url, &dep_src);
    mod_tab.preseed_module_source(entry_url, &entry_src);
    mod_tab.preseed_module_source(dep_url, &dep_src);

    let classic_html = "<!doctype html><html><body><p id='out'>classic</p></body></html>";
    let mod_html = r#"<!doctype html><html><body>
      <p id="out">initial</p>
      <script type="module">
        import { boot } from "/esm/entry.js";
        document.getElementById("out").textContent = boot;
        window.__boot = boot;
      </script>
    </body></html>"#;

    let t0 = Instant::now();
    classic_tab
        .load_page("https://h22.blindlabs.test/", classic_html, "", JsPolicy::default())
        .expect("classic load");
    for t in 0..4u64 {
        let _ = classic_tab.tick_event_loop(t, 1024.0, 720.0, 50_000);
    }
    let classic_ms = t0.elapsed().as_millis();
    assert!(classic_ms < 2_000, "classic preseeded load took {classic_ms} ms");
    assert_eq!(classic_tab.module_scripts_executed(), 0);
    assert_eq!(classic_tab.module_record_state(&format!("{decoy_base}0.js")), None);
    assert_eq!(classic_tab.module_record_state(entry_url), None);

    mod_tab
        .load_page("https://h22.blindlabs.test/", mod_html, "", JsPolicy::default())
        .expect("module load");
    for t in 0..4u64 {
        let _ = mod_tab.tick_event_loop(t, 1024.0, 720.0, 50_000);
    }
    assert_eq!(mod_tab.module_record_state(entry_url), Some("evaluated"));
    assert_eq!(mod_tab.module_record_state(dep_url), Some("evaluated"));
    assert_eq!(
        mod_tab.module_record_state(&format!("{decoy_base}0.js")),
        None,
        "untouched preseeded classic script must stay out of module_graph"
    );
    let expected = format!("MOD_DEP_{salt_mod}_{salt_mod}");
    assert_eq!(
        mod_tab.eval_zerojs("window.__boot").expect("boot val"),
        JsVal::Str(expected.clone())
    );
    let classic_txt = classic_tab
        .eval_zerojs("document.getElementById('out').textContent")
        .expect("classic text");
    let mod_txt = mod_tab
        .eval_zerojs("document.getElementById('out').textContent")
        .expect("mod text");
    assert_ne!(classic_txt, mod_txt);
    assert_eq!(mod_txt, JsVal::Str(expected));
}

#[test]
fn incremental_module_graph_rev_and_cached_specifiers_o1() {
    let mut rng = SplitMix64(0x2026_1220_0055_AA01);
    let salt = rng.next_u64() & 0xFFFF;
    let mut tab = BrowserTab::new(1024, 720);
    tab.set_cooperative_event_loop(true);

    let html = r#"<!doctype html><html><body>
      <script>
        window.__dyn = "pending";
        function fetchLate() {
          import("/esm/late.js").then(
            (m) => { window.__dyn = m.val; },
            () => { window.__dyn = "rejected"; }
          );
        }
      </script>
    </body></html>"#;
    tab.load_page("https://rev.blindlabs.test/", html, "", JsPolicy::default())
        .expect("load");

    for i in 0..12u64 {
        let u = format!("https://rev.blindlabs.test/esm/bulk_{i}.js");
        let src = synth_decoy_script(salt.wrapping_add(i), 512);
        tab.deliver_module_source(&u, &src);
    }

    let t_steady = Instant::now();
    for t in 1..=100u64 {
        let _ = tab.tick_event_loop(t, 1024.0, 720.0, 50_000);
    }
    let steady_ms = t_steady.elapsed().as_millis();
    assert!(
        steady_ms < 1_000,
        "100 settled ticks with bulk modules took {steady_ms} ms (expected O(1) revision skip)"
    );

    let late_url = "https://rev.blindlabs.test/esm/late.js";
    let _ = tab.eval_zerojs("fetchLate()").expect("call fetchLate");
    let _ = tab.tick_event_loop(101, 1024.0, 720.0, 50_000);
    let before = tab.module_record_state(late_url);
    let late_val = format!("LATE_{salt}");
    tab.deliver_module_source(late_url, &format!("export const val = '{late_val}';"));
    let _ = tab.eval_zerojs("fetchLate()").expect("retry fetchLate");
    let _ = tab.tick_event_loop(102, 1024.0, 720.0, 50_000);
    let after = tab.module_record_state(late_url);
    assert_ne!(before, after);
    assert_eq!(after, Some("evaluated"));
    assert_eq!(
        tab.eval_zerojs("window.__dyn").expect("dyn val"),
        JsVal::Str(late_val)
    );
}

#[test]
fn chunk_budget_defers_without_dropping_and_matches_unbounded() {
    let mut rng = SplitMix64(0xCAFE_BABE_0000_0005);
    let n_chunks = 8usize;
    let mut map = BTreeMap::new();
    let mut expected = Vec::with_capacity(n_chunks);
    for i in 0..n_chunks {
        let tok = format!("c{i}_{:x}", rng.next_u64() & 0xFFFF);
        let url = format!("https://chunk.blindlabs.test/c{i}.js");
        let body = format!(
            "var s=0;for(var k=0;k<40000;k++){{s=(s+k)|0;}}\
             window.__chunks.push('{tok}');\
             var p=document.createElement('p');p.textContent='{tok}:'+s;\
             document.body.appendChild(p);"
        );
        map.insert(url, body);
        expected.push(tok);
    }
    let expected_joined = expected.join(",");
    let map_arc = Arc::new(map);
    let fetches_bounded = Arc::new(Mutex::new(0usize));

    let loader_html = r#"<!doctype html><html><head></head><body><script>
      window.__chunks = [];
      for (var i = 0; i < 8; i++) {
        var el = document.createElement('script');
        el.src = '/c' + i + '.js';
        document.head.appendChild(el);
      }
    </script></body></html>"#;

    let mut unbounded = BrowserTab::new(1024, 720);
    unbounded.set_cooperative_event_loop(true);
    let m1 = Arc::clone(&map_arc);
    unbounded.set_script_loader(FetchHook(Arc::new(move |u| {
        m1.get(u).cloned().ok_or_else(|| "missing".to_string())
    })));
    unbounded
        .load_page(
            "https://chunk.blindlabs.test/",
            loader_html,
            "",
            JsPolicy::browser_default(),
        )
        .expect("unbounded load");
    let _ = unbounded.tick_event_loop(0, 1024.0, 720.0, 0);
    assert_eq!(
        unbounded.eval_zerojs("window.__chunks.join(',')").expect("unbounded chunks"),
        JsVal::Str(expected_joined.clone())
    );

    let mut bounded = BrowserTab::new(1024, 720);
    bounded.set_cooperative_event_loop(true);
    let m2 = Arc::clone(&map_arc);
    let f2 = Arc::clone(&fetches_bounded);
    bounded.set_script_loader(FetchHook(Arc::new(move |u| {
        if let Ok(mut g) = f2.lock() {
            *g += 1;
        }
        m2.get(u).cloned().ok_or_else(|| "missing".to_string())
    })));
    bounded
        .load_page(
            "https://chunk.blindlabs.test/",
            loader_html,
            "",
            JsPolicy::browser_default(),
        )
        .expect("bounded load");
    let tick0 = bounded.tick_event_loop(0, 1024.0, 720.0, 1);
    assert!(tick0.tasks_ran >= 1, "must make forward progress on tick 0");
    let after_t0 = bounded
        .eval_zerojs("window.__chunks.length")
        .expect("len after t0");
    assert_ne!(
        after_t0,
        JsVal::Num(n_chunks as f64),
        "1us budget must defer excess chunks instead of running all {n_chunks}"
    );
    for t in 1..=16u64 {
        let _ = bounded.tick_event_loop(t, 1024.0, 720.0, 1);
        if bounded.eval_zerojs("window.__chunks.length").ok()
            == Some(JsVal::Num(n_chunks as f64))
        {
            break;
        }
    }
    let after_drain = bounded
        .eval_zerojs("window.__chunks.join(',')")
        .expect("bounded drained");
    assert_eq!(after_drain, JsVal::Str(expected_joined));
    assert_eq!(*fetches_bounded.lock().expect("lock"), n_chunks);
}

#[test]
fn bounded_timer_tick_defers_excess_work_without_dropping() {
    let mut rng = SplitMix64(0xDEAD_BEEF_1234_5678);
    let salt = rng.next_u64() & 0xFFFF;
    let total = 24usize;
    let html = format!(
        r#"<!doctype html><html><body><script>
          window.__tlog = [];
          for (var i = 0; i < {total}; i++) {{
            (function(idx) {{
              setTimeout(function() {{
                var s = 0;
                for (var k = 0; k < 25000; k++) {{ s = (s + k) | 0; }}
                window.__tlog.push('t{salt}_' + idx + ':' + (s & 1));
              }}, 0);
            }})(i);
          }}
        </script></body></html>"#
    );

    let mut tab = BrowserTab::new(1024, 720);
    tab.set_cooperative_event_loop(true);
    tab.load_page(
        "https://timer.blindlabs.test/",
        &html,
        "",
        JsPolicy::browser_default(),
    )
    .expect("load timer page");

    let t0 = tab.tick_event_loop(0, 1024.0, 720.0, 1);
    assert!(t0.tasks_ran >= 1, "forward progress required");
    assert!(
        t0.timers_pending > 0,
        "1us budget must defer remaining timers instead of starving loop"
    );
    let len0 = tab.eval_zerojs("window.__tlog.length").expect("len0");
    for t in 1..=40u64 {
        let tk = tab.tick_event_loop(t, 1024.0, 720.0, 1);
        if tk.timers_pending == 0 {
            break;
        }
    }
    let len_end = tab.eval_zerojs("window.__tlog.length").expect("len_end");
    assert_ne!(len0, len_end);
    assert_eq!(len_end, JsVal::Num(total as f64));
}
