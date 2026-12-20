//! Wave H22b Lane 4 counterfactual laws for shared `util_sort::stable_sort_indices`:
//! - Exact ES2019 stability across randomized sizes 0, 1, 2, 15, 16, 17, 100, 1000
//! - Exact cycle-permutation correctness (all 6 3-perms, all 24 4-perms)
//! - Array.prototype.sort default string sort, sparse holes, undefined, trap propagation,
//!   and non-transitive comparator safety
//! - TypedArray.prototype.sort (-0 before +0, NaN at end, custom comparator, trap)
//! - URLSearchParams.sort stability, Unicode NFD/NFC CCC order, CSS cascade stability

#![forbid(unsafe_code)]

use blindbrowser::agent_dom::BrowserTab;
use blindbrowser::css_cascade::MediaEnv;
use blindbrowser::css_grid_table::layout_document_v2;
use blindbrowser::html5_tree::parse_html5;
use blindbrowser::{JsPolicy, JsVal};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn new_tab() -> BrowserTab {
    let mut tab = BrowserTab::new(1280, 720);
    let mut pol = JsPolicy::browser_default();
    pol.max_fuel = 100_000_000;
    pol.max_heap_objects = 65_536;
    tab.load_page(
        "https://example.test/",
        "<!doctype html><html><body>ok</body></html>",
        "",
        pol.clone(),
    )
    .expect("load base html");
    tab.vm_mut().policy = pol;
    tab
}

fn eval_str(tab: &mut BrowserTab, code: &str) -> String {
    match tab.eval_zerojs(code) {
        Ok(JsVal::Str(s)) => s,
        other => panic!("expected string from `{code}`, got {other:?}"),
    }
}

#[test]
fn law_exact_stability_across_sizes_and_counterfactual_reversal() {
    let mut tab = new_tab();
    let mut rng = 0x4832_3262_534F_5254_u64;
    let sizes = [0usize, 1, 2, 15, 16, 17, 100, 1000];

    for &n in &sizes {
        let mut keys = Vec::with_capacity(n);
        let bucket_mod = if n <= 2 { 2 } else { 7 };
        for _ in 0..n {
            keys.push((splitmix64(&mut rng) % bucket_mod) as i32);
        }
        let mut expected_asc: Vec<(i32, usize)> =
            keys.iter().copied().enumerate().map(|(i, k)| (k, i)).collect();
        expected_asc.sort_by_key(|&(k, i)| (k, i));

        let mut expected_desc: Vec<(i32, usize)> =
            keys.iter().copied().enumerate().map(|(i, k)| (k, i)).collect();
        expected_desc.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));

        let items_js: Vec<String> = keys
            .iter()
            .enumerate()
            .map(|(i, k)| format!("{{k:{k},i:{i}}}"))
            .collect();
        let arr_lit = format!("[{}]", items_js.join(","));

        let js_asc = format!(
            "const a={arr_lit};a.sort(function(x,y){{return x.k-y.k;}});a.map(function(o){{return o.k+':'+o.i;}}).join(',');"
        );
        let js_desc = format!(
            "const b={arr_lit};b.sort(function(x,y){{return y.k-x.k;}});b.map(function(o){{return o.k+':'+o.i;}}).join(',');"
        );
        let js_orig = format!(
            "const c={arr_lit};c.map(function(o){{return o.k+':'+o.i;}}).join(',');"
        );

        let got_asc = eval_str(&mut tab, &js_asc);
        let got_desc = eval_str(&mut tab, &js_desc);
        let got_orig = eval_str(&mut tab, &js_orig);

        let want_asc = expected_asc
            .iter()
            .map(|(k, i)| format!("{k}:{i}"))
            .collect::<Vec<_>>()
            .join(",");
        let want_desc = expected_desc
            .iter()
            .map(|(k, i)| format!("{k}:{i}"))
            .collect::<Vec<_>>()
            .join(",");

        assert_eq!(got_asc, want_asc, "ascending stability mismatch at n={n}");
        assert_eq!(got_desc, want_desc, "descending stability mismatch at n={n}");
        if n >= 15 {
            assert_ne!(got_asc, got_orig, "unsorted input must differ from sorted at n={n}");
            assert_ne!(got_asc, got_desc, "ascending and descending must differ at n={n}");
        }
    }
}

#[test]
fn law_all_3_and_4_element_cycle_permutations() {
    let mut tab = new_tab();
    let perms3 = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    for p in perms3 {
        let code = format!(
            "const a=[{},{},{}];a.sort(function(x,y){{return x-y;}});a.join(',');",
            p[0], p[1], p[2]
        );
        assert_eq!(eval_str(&mut tab, &code), "0,1,2", "3-perm {p:?} failed");
    }

    let mut p4 = [0i32, 1, 2, 3];
    let mut seen = 0usize;
    for a in 0..4 {
        for b in 0..4 {
            if b == a { continue; }
            for c in 0..4 {
                if c == a || c == b { continue; }
                let d = 6 - a - b - c;
                p4[0] = a;
                p4[1] = b;
                p4[2] = c;
                p4[3] = d;
                let code = format!(
                    "const x=[{},{},{},{}];x.sort(function(u,v){{return u-v;}});x.join(',');",
                    p4[0], p4[1], p4[2], p4[3]
                );
                assert_eq!(eval_str(&mut tab, &code), "0,1,2,3", "4-perm {p4:?} failed");
                seen += 1;
            }
        }
    }
    assert_eq!(seen, 24);
}

#[test]
fn law_array_sort_default_holes_undefined_trap_and_nontransitive() {
    let mut tab = new_tab();
    assert_eq!(
        eval_str(&mut tab, "[10,2,1,20].sort().join(',')"),
        "1,10,2,20"
    );
    assert_eq!(
        eval_str(
            &mut tab,
            "const a=[3,undefined,1,,2,undefined];a.sort();a.length+':'+a.map(function(v){return v===undefined?'U':String(v);}).join(',')+':'+(5 in a);"
        ),
        "6:1,2,3,U,U,:false"
    );
    let trap_res = tab.eval_zerojs(
        "let hit=0;let out='no';try{[5,4,3,2,1].sort(function(){hit++;if(hit===2){throw new RangeError('boom');}return -1;});}catch(e){out=e.name+':'+e.message;}out;"
    );
    assert_eq!(trap_res, Ok(JsVal::Str("RangeError:boom".to_string())));

    // Non-transitive rock-paper-scissors comparator must terminate without panic
    // and retain exact multiset of elements.
    let nt = eval_str(
        &mut tab,
        "const r=[0,1,2,0,1,2,0,1,2,0,1,2,0,1,2,0,1,2,0,1,2];r.sort(function(a,b){return a===b?0:((a+1)%3===b?-1:1);});let c=[0,0,0];for(let i=0;i<r.length;i++){c[r[i]]++;}c.join(',');"
    );
    assert_eq!(nt, "7,7,7");
}

#[test]
fn law_typed_array_sort_neg_zero_nan_comparator_and_trap() {
    let mut tab = new_tab();
    let f64_def = eval_str(
        &mut tab,
        "const f=new Float64Array([NaN,3,-0,0,-2,NaN,1]);f.sort();Array.from(f).map(function(v){return Number.isNaN(v)?'NaN':(Object.is(v,-0)?'-0':String(v));}).join(',');"
    );
    assert_eq!(f64_def, "-2,-0,0,1,3,NaN,NaN");

    let asc = eval_str(
        &mut tab,
        "const a=new Int32Array([40,-5,10,0,2]);a.sort(function(x,y){return x-y;});Array.from(a).join(',');"
    );
    let desc = eval_str(
        &mut tab,
        "const b=new Int32Array([40,-5,10,0,2]);b.sort(function(x,y){return y-x;});Array.from(b).join(',');"
    );
    assert_eq!(asc, "-5,0,2,10,40");
    assert_eq!(desc, "40,10,2,0,-5");
    assert_ne!(asc, desc);

    let ta_trap = tab.eval_zerojs(
        "const t=new Int32Array([9,8,7,6,5]);let r='no';try{t.sort(function(){throw new TypeError('ta_stop');});}catch(e){r=e.name+':'+e.message;}r;"
    );
    assert_eq!(ta_trap, Ok(JsVal::Str("TypeError:ta_stop".to_string())));
}

#[test]
fn law_urlsearchparams_unicode_ccc_and_css_cascade_stability() {
    let mut tab = new_tab();
    let usp = eval_str(
        &mut tab,
        "const p=new URLSearchParams('b=1&a=first&b=2&a=second&c=9&a=third');p.sort();p.toString();"
    );
    assert_eq!(usp, "a=first&a=second&a=third&b=1&b=2&c=9");

    // Unicode NFD/NFC canonical combining class reordering:
    // U+0301 (acute, ccc=230) followed by U+0323 (dot below, ccc=220) must reorder to 220 then 230.
    let norm = eval_str(
        &mut tab,
        "const s='a\\u0301\\u0323'.normalize('NFD');s.charCodeAt(1)+','+s.charCodeAt(2);"
    );
    assert_eq!(norm, "803,769");

    // CSS cascade equal specificity: later rule wins over earlier rule.
    let html = concat!(
        "<!doctype html><html><head><style>",
        ".box { width: 120px; height: 20px; }",
        ".box { width: 240px; }",
        "</style></head><body><div id='t' class='box'>x</div></body></html>"
    );
    let doc = parse_html5(html);
    let scene = layout_document_v2(&doc, "", &MediaEnv::new(800, 600));
    let (_, _, w, _) = scene
        .signed_bounds_of(doc.get_element_by_id("t").unwrap())
        .expect("div#t bounds");
    assert!((w - 240.0).abs() < 0.5, "expected later rule width=240, got {w}");
    assert!((w - 120.0).abs() > 1.0, "earlier rule must not override later rule");
}
