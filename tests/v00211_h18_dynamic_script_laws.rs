//! Counterfactual and SplitMix64 security laws for Wave H18 Lane J3:
//! - HTML5 Sec 4.12.1.1 exact dynamic `<script>` preparation triggers (`src` only; mutating
//!   `type`/`language` on an already-connected `<script>` never prepares/executes it, and
//!   initial parser-created executable scripts are monotonically marked `already_started`).
//! - W^X cryptographic static-document script provenance (server-delivered non-executable
//!   `*-javascript` / `*-ecmascript` inline `<script>` bodies are SHA-256 attested with
//!   1-to-1 multiplicity conservation; JS-synthesized, 1-byte-tampered, and data-block bodies
//!   stay 100% inert).
//! - Attested inline scripts execute when `script_loader` is `None`, never hit egress gating,
//!   do not fire `"load"`, and interleave in strict FIFO order with external script chunks.

use blindbrowser::reg_vm::FetchHook;
use blindbrowser::{BrowserTab, JsPolicy, JsTrap, JsVal, NetCapability, PaintCmd};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn count_text_runs(tab: &BrowserTab) -> usize {
    tab.layout()
        .paint_cmds
        .iter()
        .filter(|c| matches!(c, PaintCmd::TextRun { .. }))
        .count()
}

fn policy_for(host: &str) -> JsPolicy {
    let mut net = NetCapability::default();
    net.allowed_hosts = vec![host.to_string()];
    let mut policy = JsPolicy::default();
    policy.net = net;
    policy
}

#[test]
fn law_html5_type_language_mutation_does_not_prepare_script() {
    // Counterfactual A: mutating type/language on an already-connected <script src=...> runs 0 times.
    let mut tab_mut = BrowserTab::new(800, 600);
    tab_mut.set_script_loader(FetchHook::new(|url| {
        if url.ends_with("/a.js") {
            Ok("window.__runs = (window.__runs || 0) + 1;".to_string())
        } else {
            Err(format!("unexpected:{url}"))
        }
    }));
    let html_mut = r#"<!doctype html><html><body>
        <script id="init" src="https://repro.example/init.js"></script>
        <script>
            window.__runs = 0;
            const s = document.createElement('script');
            s.setAttribute('type', 'nonce-text/javascript');
            s.setAttribute('src', 'https://repro.example/a.js');
            document.body.appendChild(s);
            s.setAttribute('type', 'text/javascript');
            s.setAttribute('language', 'javascript');
        </script>
    </body></html>"#;
    tab_mut
        .load_page("https://repro.example/", html_mut, "", policy_for("repro.example"))
        .expect("load html_mut");
    let _ = tab_mut.tick_event_loop(1, 800.0, 600.0, 0);
    let runs_after_type_mut = tab_mut.eval_zerojs("window.__runs").expect("runs mut");

    // Re-inserting or mutating src/type on the initial parser-created <script id="init">
    // must never re-execute it because it is already marked already_started.
    let init_id = tab_mut.document().get_element_by_id("init").expect("init script");
    assert!(tab_mut.document().is_js_created_script(init_id) == false);
    tab_mut
        .eval_zerojs(
            r#"
            const init = document.getElementById('init');
            init.setAttribute('type', 'text/javascript');
            init.setAttribute('src', 'https://repro.example/a.js');
            document.head.appendChild(init);
            "#,
        )
        .expect("mutate init script");
    let _ = tab_mut.tick_event_loop(2, 800.0, 600.0, 0);
    let runs_after_init_mut = tab_mut.eval_zerojs("window.__runs").expect("runs init");

    // Counterfactual B: newly inserted executable <script type="text/javascript" src=...> runs 1 time.
    let mut tab_new = BrowserTab::new(800, 600);
    tab_new.set_script_loader(FetchHook::new(|url| {
        if url.ends_with("/a.js") {
            Ok("window.__runs = (window.__runs || 0) + 1;".to_string())
        } else {
            Err(format!("unexpected:{url}"))
        }
    }));
    let html_new = r#"<!doctype html><html><body>
        <script>
            window.__runs = 0;
            const s = document.createElement('script');
            s.setAttribute('type', 'text/javascript');
            s.setAttribute('src', 'https://repro.example/a.js');
            document.body.appendChild(s);
        </script>
    </body></html>"#;
    tab_new
        .load_page("https://repro.example/", html_new, "", policy_for("repro.example"))
        .expect("load html_new");
    let _ = tab_new.tick_event_loop(1, 800.0, 600.0, 0);
    let runs_new_insert = tab_new.eval_zerojs("window.__runs").expect("runs new");

    assert_eq!(runs_after_type_mut, JsVal::Num(0.0));
    assert_eq!(runs_after_init_mut, JsVal::Num(0.0));
    assert_eq!(runs_new_insert, JsVal::Num(1.0));
    assert_ne!(runs_after_type_mut, runs_new_insert);
}

#[test]
fn law_attested_server_deferred_inline_script_reveals_theme_both_orders() {
    let html = r#"<!doctype html><html>
        <head>
            <style>html{visibility:hidden}html[data-theme]{visibility:visible}</style>
            <script id="d1" type="56bb597d2f8e1dade653d9b7-text/javascript">document.documentElement.setAttribute('data-theme','light');window.__d1=(window.__d1||0)+1;</script>
            <script id="d2" type="56bb597d2f8e1dade653d9b7-text/ecmascript">window.__d2=(window.__d2||0)+1;</script>
            <script id="d3" type="aa11bb22-application/javascript; charset=utf-8">window.__d3=(window.__d3||0)+1;</script>
            <script id="d4" type="cc33dd44-text/javascript">window.__d4=(window.__d4||0)+1;</script>
        </head>
        <body><p>VISIBLE_PAYLOAD</p></body>
    </html>"#;

    let mut tab = BrowserTab::new(800, 600);
    tab.load_page("https://docs.example.test/", html, "", policy_for("docs.example.test"))
        .expect("load theme page");

    let text_runs_before = count_text_runs(&tab);
    let paint_cmds_before = tab.layout().paint_cmds.len();
    assert_eq!(text_runs_before, 0);

    tab.eval_zerojs(
        r#"
        window.__inlineLoadHits = 0;

        // Order 1: textContent BEFORE appendChild (reveals html[data-theme]).
        const s1 = document.createElement('script');
        s1.onload = function() { window.__inlineLoadHits += 1; };
        s1.addEventListener('load', function() { window.__inlineLoadHits += 1; });
        s1.textContent = document.getElementById('d1').textContent;
        document.head.appendChild(s1);

        // Order 2: appendChild empty <script> THEN textContent.
        const s2 = document.createElement('script');
        document.head.appendChild(s2);
        s2.textContent = document.getElementById('d2').textContent;

        // Order 3: appendChild empty <script> THEN appendChild(TextNode).
        const s3 = document.createElement('script');
        document.head.appendChild(s3);
        s3.appendChild(document.createTextNode(document.getElementById('d3').textContent));

        // Order 4: cloneNode(true) on deferred server script, flip type, then insert.
        const s4 = document.getElementById('d4').cloneNode(true);
        s4.setAttribute('type', 'text/javascript');
        document.head.appendChild(s4);
        "#,
    )
    .expect("activate deferred scripts");

    let _ = tab.tick_event_loop(1, 800.0, 600.0, 0);
    let text_runs_after = count_text_runs(&tab);
    let paint_cmds_after = tab.layout().paint_cmds.len();

    assert_eq!(
        tab.eval_zerojs("document.documentElement.getAttribute('data-theme')")
            .expect("data-theme"),
        JsVal::Str("light".to_string())
    );
    assert_eq!(tab.eval_zerojs("window.__d1").expect("d1"), JsVal::Num(1.0));
    assert_eq!(tab.eval_zerojs("window.__d2").expect("d2"), JsVal::Num(1.0));
    assert_eq!(tab.eval_zerojs("window.__d3").expect("d3"), JsVal::Num(1.0));
    assert_eq!(tab.eval_zerojs("window.__d4").expect("d4"), JsVal::Num(1.0));
    assert_eq!(
        tab.eval_zerojs("window.__inlineLoadHits").expect("no load event"),
        JsVal::Num(0.0)
    );
    assert!(tab.egress_attempts().is_empty());
    assert_ne!(text_runs_before, text_runs_after);
    assert!(text_runs_after >= 1);
    assert!(paint_cmds_after > paint_cmds_before);
}

#[test]
fn law_unattested_and_tampered_inline_scripts_stay_inert_splitmix64() {
    let base_body = "window.__attested = (window.__attested || 0) + 1;";
    let html = format!(
        r#"<!doctype html><html><head>
            <script id="srv" type="56bb597d-text/javascript">{base_body}</script>
            <script id="ev" type="56bb597d-text/javascript">eval('window.__pwn = 99');</script>
        </head><body><p>ok</p></body></html>"#
    );

    let mut tab = BrowserTab::new(800, 600);
    tab.load_page("https://wx.example.test/", &html, "", policy_for("wx.example.test"))
        .expect("load wx page");

    let mut seed: u64 = 0xD1B5_4A32_D192_ED03;
    for trial in 0..16u64 {
        let r = splitmix64(&mut seed);
        let idx = (r as usize) % base_body.len();
        let mut bytes = base_body.as_bytes().to_vec();
        // Flip one byte deterministically so every trial is a 1-byte tamper of the real body.
        if bytes[idx] == b' ' {
            bytes[idx] = b'\t';
        } else if bytes[idx] == b';' {
            bytes[idx] = b' ';
        } else {
            bytes.push(b' ');
        }
        let tampered = String::from_utf8(bytes).expect("utf8 tamper");
        let synth = format!("window.__pwn = {};", (r % 10_000) + 1 + trial);
        let js = format!(
            "const a = document.createElement('script'); a.textContent = {tampered:?}; document.head.appendChild(a);\
             const b = document.createElement('script'); b.textContent = {synth:?}; document.head.appendChild(b);"
        );
        tab.eval_zerojs(&js).expect("insert tampered/synth");
    }
    let _ = tab.tick_event_loop(1, 800.0, 600.0, 0);

    assert_eq!(
        tab.eval_zerojs("typeof window.__pwn").expect("pwn undefined"),
        JsVal::Str("undefined".to_string())
    );
    assert_eq!(
        tab.eval_zerojs("typeof window.__attested").expect("unconsumed"),
        JsVal::Str("undefined".to_string())
    );

    // Positive counterfactual: exact untampered server body executes once.
    tab.eval_zerojs(
        r#"
        const ok = document.createElement('script');
        ok.textContent = document.getElementById('srv').textContent;
        document.head.appendChild(ok);
        "#,
    )
    .expect("insert exact server body");
    let _ = tab.tick_event_loop(2, 800.0, 600.0, 0);
    let attested = tab.eval_zerojs("window.__attested").expect("attested");
    assert_eq!(attested, JsVal::Num(1.0));
    assert_ne!(attested, JsVal::Null);

    // W^X counterfactual: even an attested server script calling eval() traps DynamicCodeForbidden.
    tab.eval_zerojs(
        r#"
        const ev = document.createElement('script');
        ev.textContent = document.getElementById('ev').textContent;
        document.head.appendChild(ev);
        "#,
    )
    .expect("insert eval server script");
    let _ = tab.tick_event_loop(3, 800.0, 600.0, 0);
    assert_eq!(
        tab.eval_zerojs("typeof window.__pwn").expect("pwn still undefined"),
        JsVal::Str("undefined".to_string())
    );
    assert!(tab
        .blocked_traps()
        .iter()
        .any(|t| matches!(t, JsTrap::DynamicCodeForbidden)));
}

#[test]
fn law_data_block_script_bodies_excluded_from_attestation() {
    let html = r#"<!doctype html><html><head>
        <script id="j1" type="application/json">window.__data = 1;</script>
        <script id="j2" type="application/ld+json">window.__data = 2;</script>
        <script id="j3" type="importmap">window.__data = 3;</script>
        <script id="j4" type="speculationrules">window.__data = 4;</script>
        <script id="j5" type="text/html">window.__data = 5;</script>
        <script id="j6" type="text/template">window.__data = 6;</script>
        <script id="ok" type="56bb597d-text/javascript">window.__ok = 1;</script>
    </head><body></body></html>"#;

    let mut tab = BrowserTab::new(800, 600);
    tab.load_page("https://data.example.test/", html, "", policy_for("data.example.test"))
        .expect("load data blocks page");

    tab.eval_zerojs(
        r#"
        for (const id of ['j1', 'j2', 'j3', 'j4', 'j5', 'j6']) {
            const s = document.createElement('script');
            s.textContent = document.getElementById(id).textContent;
            document.head.appendChild(s);
        }
        "#,
    )
    .expect("copy data blocks");
    let _ = tab.tick_event_loop(1, 800.0, 600.0, 0);
    let data_val = tab.eval_zerojs("typeof window.__data").expect("data val");
    assert_eq!(data_val, JsVal::Str("undefined".to_string()));
    assert!(tab.blocked_traps().is_empty());

    tab.eval_zerojs(
        r#"
        const s = document.createElement('script');
        s.textContent = document.getElementById('ok').textContent;
        document.head.appendChild(s);
        "#,
    )
    .expect("copy attested");
    let _ = tab.tick_event_loop(2, 800.0, 600.0, 0);
    let ok_val = tab.eval_zerojs("window.__ok").expect("ok val");
    assert_eq!(ok_val, JsVal::Num(1.0));
    assert_ne!(data_val, ok_val);
}

#[test]
fn law_attested_inline_script_hash_consumed_one_to_one() {
    // Multiplicity 1: cloning/inserting 3 times executes exactly 1 time.
    let html_one = r#"<!doctype html><html><head>
        <script id="once" type="56bb597d-text/javascript">window.__once = (window.__once || 0) + 1;</script>
    </head><body></body></html>"#;
    let mut tab_one = BrowserTab::new(800, 600);
    tab_one
        .load_page("https://once.example.test/", html_one, "", policy_for("once.example.test"))
        .expect("load html_one");
    tab_one
        .eval_zerojs(
            r#"
            window.__once = 0;
            const body = document.getElementById('once').textContent;
            for (let i = 0; i < 3; i++) {
                const s = document.createElement('script');
                s.textContent = body;
                document.head.appendChild(s);
            }
            "#,
        )
        .expect("insert 3 copies");
    let _ = tab_one.tick_event_loop(1, 800.0, 600.0, 0);
    let once_runs = tab_one.eval_zerojs("window.__once").expect("once runs");
    assert_eq!(once_runs, JsVal::Num(1.0));
    assert_ne!(once_runs, JsVal::Num(3.0));

    // Multiplicity 2: two identical server scripts allow 2 executions and block the 3rd.
    let html_two = r#"<!doctype html><html><head>
        <script id="dup" type="11aa-text/javascript">window.__dup = (window.__dup || 0) + 1;</script>
        <script type="22bb-text/javascript">window.__dup = (window.__dup || 0) + 1;</script>
    </head><body></body></html>"#;
    let mut tab_two = BrowserTab::new(800, 600);
    tab_two
        .load_page("https://two.example.test/", html_two, "", policy_for("two.example.test"))
        .expect("load html_two");
    tab_two
        .eval_zerojs(
            r#"
            window.__dup = 0;
            const body = document.getElementById('dup').textContent;
            for (let i = 0; i < 3; i++) {
                const s = document.createElement('script');
                s.textContent = body;
                document.head.appendChild(s);
            }
            "#,
        )
        .expect("insert 3 copies of dup");
    let _ = tab_two.tick_event_loop(1, 800.0, 600.0, 0);
    let dup_runs = tab_two.eval_zerojs("window.__dup").expect("dup runs");
    assert_eq!(dup_runs, JsVal::Num(2.0));
    assert_ne!(dup_runs, once_runs);
}

#[test]
fn law_inline_executes_without_loader_and_fifo_interleaves_with_external() {
    // Part A: script_loader == None still executes attested inline chunks.
    let html_no_loader = r#"<!doctype html><html><head>
        <script id="a0" type="56bb597d-text/javascript">window.__noLoader = 42;</script>
    </head><body></body></html>"#;
    let mut tab_a = BrowserTab::new(800, 600);
    tab_a
        .load_page(
            "https://noload.example.test/",
            html_no_loader,
            "",
            policy_for("noload.example.test"),
        )
        .expect("load no loader");
    tab_a
        .eval_zerojs(
            r#"
            window.__noLoaderLoad = 0;
            const s = document.createElement('script');
            s.onload = function() { window.__noLoaderLoad += 1; };
            s.textContent = document.getElementById('a0').textContent;
            document.head.appendChild(s);
            "#,
        )
        .expect("enqueue inline without loader");
    let _ = tab_a.tick_event_loop(1, 800.0, 600.0, 0);
    assert_eq!(
        tab_a.eval_zerojs("window.__noLoader").expect("noLoader"),
        JsVal::Num(42.0)
    );
    assert_eq!(
        tab_a.eval_zerojs("window.__noLoaderLoad").expect("noLoaderLoad"),
        JsVal::Num(0.0)
    );
    assert!(tab_a.egress_attempts().is_empty());

    // Part B: FIFO interleaving across attested inline and external script chunks.
    let html_fifo = r#"<!doctype html><html><head>
        <script id="inl1" type="56bb597d-text/javascript">window.__order.push('A');</script>
        <script id="inl2" type="56bb597d-text/javascript">window.__order.push('C');</script>
    </head><body></body></html>"#;
    let mut tab_b = BrowserTab::new(800, 600);
    tab_b.set_script_loader(FetchHook::new(|url| {
        if url.ends_with("/runtime.js") {
            Ok("window.__order.push('B');".to_string())
        } else if url.ends_with("/main.js") {
            Ok("window.__order.push('D');".to_string())
        } else {
            Err(format!("unexpected:{url}"))
        }
    }));
    tab_b
        .load_page(
            "https://fifo.example.test/",
            html_fifo,
            "",
            policy_for("fifo.example.test"),
        )
        .expect("load fifo");
    tab_b
        .eval_zerojs(
            r#"
            window.__order = [];
            window.__inlLoad = 0;
            window.__extLoad = 0;

            const sA = document.createElement('script');
            sA.onload = function() { window.__inlLoad += 1; };
            sA.textContent = document.getElementById('inl1').textContent;
            document.head.appendChild(sA);

            const sB = document.createElement('script');
            sB.onload = function() { window.__extLoad += 1; };
            sB.src = 'https://fifo.example.test/runtime.js';
            document.head.appendChild(sB);

            const sC = document.createElement('script');
            sC.onload = function() { window.__inlLoad += 1; };
            sC.textContent = document.getElementById('inl2').textContent;
            document.head.appendChild(sC);

            const sD = document.createElement('script');
            sD.onload = function() { window.__extLoad += 1; };
            sD.src = 'https://fifo.example.test/main.js';
            document.head.appendChild(sD);
            "#,
        )
        .expect("enqueue interleaved");
    let _ = tab_b.tick_event_loop(1, 800.0, 600.0, 0);
    assert_eq!(
        tab_b.eval_zerojs("window.__order.join(',')").expect("order"),
        JsVal::Str("A,B,C,D".to_string())
    );
    assert_eq!(
        tab_b.eval_zerojs("window.__inlLoad").expect("inlLoad"),
        JsVal::Num(0.0)
    );
    assert_eq!(
        tab_b.eval_zerojs("window.__extLoad").expect("extLoad"),
        JsVal::Num(2.0)
    );
    assert_eq!(tab_b.egress_attempts().len(), 2);
}
