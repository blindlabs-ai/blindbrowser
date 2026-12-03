//! Counterfactual Anti-NOP Dynamic Work-Weighted Semantic Gate laws for v0.0.2.9:
//! stub/missing sensitivity vs plain JS probes, zero-overhead disabled invariance,
//! JSON roundtrip + p10 floor catching a 40% stub-stuffed tail at median 0.95,
//! and real WHATWG DOM mutations + security trap accounting.

#![forbid(unsafe_code)]

use blindbrowser::html5_tree::parse_html5;
use blindbrowser::vm::use_counter::UseCounter;
use blindbrowser::{Document, JsPolicy, JsTrap, RegVm};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn gen_tag(state: &mut u64, prefix: &str) -> String {
    format!("{prefix}_{:016x}", splitmix64(state))
}

fn extract_json_u64(json: &str, key: &str) -> u64 {
    let pat = format!("\"{key}\": ");
    let idx = json
        .find(&pat)
        .unwrap_or_else(|| panic!("missing key {key} in {json}"));
    let rest = &json[idx + pat.len()..];
    let end = rest
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(rest.len());
    rest[..end]
        .parse::<u64>()
        .unwrap_or_else(|e| panic!("bad u64 for {key}: {e}"))
}

fn extract_json_f64(json: &str, key: &str) -> f64 {
    let pat = format!("\"{key}\": ");
    let idx = json
        .find(&pat)
        .unwrap_or_else(|| panic!("missing key {key} in {json}"));
    let rest = &json[idx + pat.len()..];
    let end = rest
        .find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')))
        .unwrap_or(rest.len());
    rest[..end]
        .parse::<f64>()
        .unwrap_or_else(|e| panic!("bad f64 for {key}: {e}"))
}

fn quantile_sorted(sorted: &[f64], q: f64) -> f64 {
    if sorted.is_empty() {
        return 1.0;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let pos = q * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = (lo + 1).min(sorted.len() - 1);
    let frac = pos - lo as f64;
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

#[test]
fn law1_counterfactual_stub_sensitivity_and_plain_js_isolation() {
    let mut seed = 0x1357_9BDF_2468_ACE0u64;
    let tag1 = gen_tag(&mut seed, "domA");
    let tag2 = gen_tag(&mut seed, "domB");
    assert_ne!(tag1, tag2);

    let run_real = |tag: &str| -> String {
        let mut vm = RegVm::new(JsPolicy::default());
        vm.enable_use_counter();
        let mut doc = parse_html5("<!doctype html><html><body><div id='root'></div></body></html>");
        let script = format!(
            "const root = document.getElementById('root');\
             let acc = 0;\
             for (let i = 0; i < 8; i++) {{\
               const el = document.createElement('span');\
               el.setAttribute('data-tag', '{tag}_' + i);\
               root.appendChild(el);\
               el.insertAdjacentHTML('beforeend', '<b>' + i + '</b>');\
               acc += el.compareDocumentPosition(root);\
             }}\
             acc;"
        );
        let res = vm
            .eval_ts_with_doc(&script, Some(&mut doc))
            .expect("real script");
        assert_eq!(vm.format_word(res), "80");
        vm.take_use_counter_json().expect("json")
    };

    let json_r1 = run_real(&tag1);
    let json_r2 = run_real(&tag2);
    let ratio_real = extract_json_f64(&json_r1, "dynamic_native_ratio");
    let host_real = extract_json_u64(&json_r1, "host_real_calls");
    let stubs_real = extract_json_u64(&json_r1, "host_stub_noops");
    assert!(ratio_real > 0.95, "expected ratio_real > 0.95, got {ratio_real}");
    assert!(host_real > 0, "expected host_real_calls > 0");
    assert_eq!(stubs_real, 0);
    assert!(extract_json_f64(&json_r2, "dynamic_native_ratio") > 0.95);

    let mut vm_miss = RegVm::new(JsPolicy::default());
    vm_miss.enable_use_counter();
    let mut doc_miss = parse_html5(
        "<!doctype html><html><body><div id='root'></div></body></html>",
    );
    let miss_script = format!(
        "const root = document.getElementById('root');\
         let hits = 0;\
         for (let i = 0; i < 12; i++) {{\
           if (window.missingWin_{tag1} === undefined) hits += 1;\
           if (root.missingElem_{tag2} === undefined) hits += 1;\
           document.write('stub_{tag1}');\
         }}\
         hits;"
    );
    let _ = vm_miss
        .eval_ts_with_doc(&miss_script, Some(&mut doc_miss))
        .expect("missing script");
    let json_miss = vm_miss.take_use_counter_json().expect("miss json");
    let ratio_missing = extract_json_f64(&json_miss, "dynamic_native_ratio");
    let stubs_missing = extract_json_u64(&json_miss, "host_stub_noops");
    assert!(stubs_missing >= 36, "expected >= 36 host stubs, got {stubs_missing}");
    assert!(
        ratio_real > ratio_missing,
        "expected ratio_real ({ratio_real}) > ratio_missing ({ratio_missing})"
    );

    let mut vm_js = RegVm::new(JsPolicy::default());
    vm_js.enable_use_counter();
    let js_probe = format!(
        "const obj = {{ present: 42 }};\
         let count = 0;\
         for (let i = 0; i < 10; i++) {{\
           if (obj.optionalProbe_{tag1} === undefined) count += 1;\
         }}\
         count;"
    );
    let _ = vm_js.eval_ts(&js_probe).expect("js probe");
    let json_js = vm_js.take_use_counter_json().expect("js json");
    assert_eq!(extract_json_u64(&json_js, "host_stub_noops"), 0);
    assert!((extract_json_f64(&json_js, "dynamic_native_ratio") - 1.0).abs() < 1e-9);
}

#[test]
fn law2_zero_overhead_disabled_invariance() {
    let mut seed = 0x9E37_79B9_7F4A_7C15u64;
    let t1 = gen_tag(&mut seed, "inv1");
    let t2 = gen_tag(&mut seed, "inv2");
    assert_ne!(t1, t2);

    for tag in [&t1, &t2] {
        let html = "<!doctype html><html><body><div id='host'></div></body></html>";
        let script = format!(
            "const h = document.getElementById('host');\
             const c = document.createElement('p');\
             c.setAttribute('data-k', '{tag}');\
             h.appendChild(c);\
             c.insertAdjacentHTML('beforeend', '<em>{tag}</em>');\
             c.insertAdjacentText('afterbegin', 'pre_');\
             const missing = window.probe_{tag};\
             const pos = h.compareDocumentPosition(c);\
             h.innerHTML + '|' + pos + '|' + (missing === undefined);"
        );

        let mut doc_dis = parse_html5(html);
        let mut vm_dis = RegVm::new(JsPolicy::default());
        let res_dis = vm_dis
            .eval_ts_with_doc(&script, Some(&mut doc_dis))
            .expect("disabled eval");
        let eval_disabled = vm_dis.format_word(res_dis);
        assert!(vm_dis.take_use_counter_json().is_none());

        let mut doc_en = parse_html5(html);
        let mut vm_en = RegVm::new(JsPolicy::default());
        vm_en.enable_use_counter();
        let res_en = vm_en
            .eval_ts_with_doc(&script, Some(&mut doc_en))
            .expect("enabled eval");
        let eval_enabled = vm_en.format_word(res_en);
        assert_eq!(eval_disabled, eval_enabled);
        assert_eq!(doc_dis.get_inner_html(doc_dis.root), doc_en.get_inner_html(doc_en.root));
        assert!(vm_en.take_use_counter_json().is_some());
    }
}

#[test]
fn law3_json_roundtrip_and_p10_floor_catches_stub_stuffed_corpus() {
    let mut seed = 0x517C_C1B7_2722_0A95u64;
    let s1 = splitmix64(&mut seed);
    let s2 = splitmix64(&mut seed);
    assert_ne!(s1, s2);

    let mut uc = UseCounter::new();
    uc.native_ops = 900 + (s1 % 100);
    uc.host_real_calls = 120 + (s2 % 50);
    uc.host_stub_noops = 15 + (s1 % 10);
    uc.security_traps = 2;
    let expected_ratio = uc.dynamic_native_ratio();
    let json = uc.to_json();

    assert_eq!(extract_json_u64(&json, "native_ops"), uc.native_ops);
    assert_eq!(extract_json_u64(&json, "host_real_calls"), uc.host_real_calls);
    assert_eq!(extract_json_u64(&json, "host_stub_noops"), uc.host_stub_noops);
    assert_eq!(extract_json_u64(&json, "security_traps"), uc.security_traps);
    let parsed_ratio = extract_json_f64(&json, "dynamic_native_ratio");
    assert!((parsed_ratio - expected_ratio).abs() < 1e-9);

    // Build an unpruned 20-site corpus: 8 sites (40%) are stub-stuffed,
    // 12 sites (60%) are >= 0.95 native work. Median passes 0.95, p10 catches tail!
    let mut ratios = Vec::with_capacity(20);
    for idx in 0..20 {
        let r = splitmix64(&mut seed);
        let mut site = UseCounter::new();
        if idx < 8 {
            site.native_ops = 20 + (r % 10);
            site.host_real_calls = 5;
            site.host_stub_noops = 120 + (r % 40);
        } else {
            site.native_ops = 950 + (r % 50);
            site.host_real_calls = 50;
            site.host_stub_noops = 5 + (r % 15);
        }
        let site_json = site.to_json();
        ratios.push(extract_json_f64(&site_json, "dynamic_native_ratio"));
    }
    ratios.sort_by(|a, b| a.total_cmp(b));
    let median = quantile_sorted(&ratios, 0.50);
    let p10 = quantile_sorted(&ratios, 0.10);
    assert!(median >= 0.95, "expected median >= 0.95, got {median}");
    assert!(p10 < 0.35, "expected p10 floor < 0.35 on 40% stub tail, got {p10}");
}

#[test]
fn law4_real_whatwg_dom_mutations_and_security_trap_accounting() {
    let mut seed = 0xD1B5_4A32_D192_ED03u64;
    let p1 = gen_tag(&mut seed, "pay1");
    let p2 = gen_tag(&mut seed, "pay2");
    assert_ne!(p1, p2);

    for payload in [&p1, &p2] {
        let mut doc = parse_html5(
            "<!doctype html><html><body><div id='wrap'><span id='mid'>M</span></div></body></html>",
        );
        let before_html = doc.get_inner_html(doc.root);
        let mut vm = RegVm::new(JsPolicy::default());
        vm.enable_use_counter();
        let script = format!(
            "const wrap = document.getElementById('wrap');\
             const mid = document.getElementById('mid');\
             mid.insertAdjacentHTML('beforebegin', '<i id=\"b_{payload}\">B</i>');\
             mid.insertAdjacentHTML('afterbegin', '<u>A</u>');\
             mid.insertAdjacentText('beforeend', '_Z');\
             mid.insertAdjacentHTML('afterend', '<b id=\"e_{payload}\">E</b>');\
             const insEl = document.createElement('em');\
             insEl.setAttribute('data-v', '{payload}');\
             const retEl = mid.insertAdjacentElement('afterend', insEl);\
             let invalidErr = '';\
             try {{ mid.insertAdjacentHTML('bad_pos', '<p>x</p>'); }} \
             catch (e) {{ invalidErr = e.name || String(e); }}\
             const bEl = document.getElementById('b_{payload}');\
             const eEl = document.getElementById('e_{payload}');\
             const orphan = document.createElement('div');\
             let fired = 0;\
             wrap.addEventListener('ping', () => {{ fired += 1; }});\
             wrap.dispatchEvent(new CustomEvent('ping'));\
             const nsDesc = Object.getOwnPropertyDescriptor(Element.prototype, 'namespaceURI');\
             const ns = nsDesc && nsDesc.get ? nsDesc.get.call(mid) : '';\
             const selfPos = mid.compareDocumentPosition(mid);\
             const wrapToMid = wrap.compareDocumentPosition(mid);\
             const midToWrap = mid.compareDocumentPosition(wrap);\
             const bToE = bEl.compareDocumentPosition(eEl);\
             const eToB = eEl.compareDocumentPosition(bEl);\
             const disc = mid.compareDocumentPosition(orphan);\
             [wrap.innerHTML, retEl === insEl, invalidErr.includes('SyntaxError'), fired,\
              ns, selfPos, wrapToMid, midToWrap, bToE, eToB,\
              (disc & Node.DOCUMENT_POSITION_DISCONNECTED) === 1,\
              (disc & Node.DOCUMENT_POSITION_IMPLEMENTATION_SPECIFIC) === 32].join('|');"
        );
        let out = vm
            .eval_ts_with_doc(&script, Some(&mut doc))
            .expect("dom mutation script");
        let out_s = vm.format_word(out);
        let after_html = doc.get_inner_html(doc.root);
        assert_ne!(before_html, after_html);
        assert!(
            out_s.contains(&format!("data-v=\"{payload}\"")),
            "expected inserted element attr in {out_s}"
        );
        assert!(
            out_s.ends_with(
                "|true|true|1|http://www.w3.org/1999/xhtml|0|20|10|4|2|true|true"
            ),
            "unexpected WHATWG check output: {out_s}"
        );
    }

    let mut vm_sec = RegVm::new(JsPolicy::default());
    vm_sec.enable_use_counter();
    let mut doc_sec = Document::empty();
    let err = vm_sec.eval_ts_with_doc(
        "Object.prototype.polluted_v29 = 1;",
        Some(&mut doc_sec),
    );
    assert!(matches!(err, Err(JsTrap::PrototypePollutionBlocked)));
    let json_sec = vm_sec.take_use_counter_json().expect("sec json");
    assert!(
        extract_json_u64(&json_sec, "security_traps") >= 1,
        "expected security_traps >= 1 in {json_sec}"
    );
}
