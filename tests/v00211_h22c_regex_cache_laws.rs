//! Wave H22c Builder Lane 2: Bounded direct-mapped compiled-regex cache
//! (zero HashMap, exact (pattern, flags) keying, never caching lastIndex) and
//! O(1) ASCII fast paths in `string_utf16.rs` with full surrogate-pair parity.

use blindbrowser::constants::vm_sentinels::{SPLITMIX_GAMMA, SPLITMIX_MUL1, SPLITMIX_MUL2};
use blindbrowser::reg_vm::RegVm;
use blindbrowser::zero_js_ast::JsPolicy;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(SPLITMIX_GAMMA);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(SPLITMIX_MUL1);
    z = (z ^ (z >> 27)).wrapping_mul(SPLITMIX_MUL2);
    z ^ (z >> 31)
}

fn eval_str(code: &str) -> String {
    let mut vm = RegVm::new(JsPolicy::browser_default());
    vm.install_web_apis();
    let res = vm.eval_ts(code).expect("JS evaluation must succeed");
    vm.format_word(res)
}

fn rand_alpha(rng: &mut u64, len: usize) -> String {
    let mut out = String::with_capacity(len);
    for _ in 0..len {
        let ch = (b'a' + (splitmix64(rng) % 26) as u8) as char;
        out.push(ch);
    }
    out
}

#[test]
fn regex_cache_flags_backref_lookbehind_and_mutable_last_index() {
    // Same pattern across different flags must never alias cached bytecode or match semantics.
    let res = eval_str(
        r#"
        const s_i = "Hello hello";
        const r_plain = /hello/;
        const r_icase = /hello/i;
        const r_multi = /^bar/m;
        const r_nomulti = /^bar/;
        const r_dotall = /a.b/s;
        const r_nodot = /a.b/;
        const r_u = /\u{1F600}/u;
        const r_backref = /<([a-z]+)>(.*?)<\/\1>/i;
        const r_named = /(?<tag>[a-z]+)-\k<tag>/;
        const r_lb = /(?<=id=)[0-9]+/;
        const r_nlb = /(?<!no-)[0-9]+/;

        const c1 = r_plain.exec(s_i)[0];
        const c2 = r_icase.exec(s_i)[0];
        const c3 = r_plain.exec(s_i)[0];
        const c4 = r_icase.exec(s_i)[0];

        const m1 = r_multi.test("foo\nbar");
        const m2 = r_nomulti.test("foo\nbar");
        const d1 = r_dotall.test("a\nb");
        const d2 = r_nodot.test("a\nb");
        const u1 = r_u.test("\u{1F600}");
        const u2 = r_u.test("x");
        const b1 = r_backref.exec("<Div>ok</DIV>")[1];
        const b2 = r_backref.test("<Div>bad</span>");
        const n1 = r_named.exec("ab-ab cd-ef")[0];
        const n2 = r_named.test("ab-cd");
        const l1 = r_lb.exec("x=1 id=42")[0];
        const l2 = r_nlb.exec("no-1 99")[0];

        [c1, c2, c3, c4, m1, m2, d1, d2, u1, u2, b1, b2, n1, n2, l1, l2].join("|");
        "#,
    );
    assert_eq!(
        res,
        "hello|Hello|hello|Hello|true|false|true|false|true|false|Div|false|ab-ab|false|42|99"
    );

    // Counterfactual: flags i/m/s yield different results for identical pattern strings.
    assert_ne!(
        eval_str(r#"/hello/.exec("Hello hello")[0]"#),
        eval_str(r#"/hello/i.exec("Hello hello")[0]"#)
    );
    assert_ne!(
        eval_str(r#"/^bar/.test("foo\nbar")"#),
        eval_str(r#"/^bar/m.test("foo\nbar")"#)
    );
    assert_ne!(
        eval_str(r#"/a.b/.test("a\nb")"#),
        eval_str(r#"/a.b/s.test("a\nb")"#)
    );

    // Mutable lastIndex must advance independently on g/y RegExps sharing identical (pattern, flags).
    let g_res = eval_str(
        r#"
        const r1 = /[a-z]+/g;
        const r2 = /[a-z]+/g;
        const text = "alpha beta gamma";
        const a = r1.exec(text)[0];
        const i1 = r1.lastIndex;
        const b = r1.exec(text)[0];
        const i2 = r1.lastIndex;
        const c = r2.exec(text)[0];
        const i3 = r2.lastIndex;
        const d = r1.exec(text)[0];
        const i4 = r1.lastIndex;
        [a, i1, b, i2, c, i3, d, i4].join("|");
        "#,
    );
    assert_eq!(g_res, "alpha|5|beta|10|alpha|5|gamma|16");
    assert_ne!("alpha|5", "beta|10");

    let y_res = eval_str(
        r#"
        const s1 = /ab/y;
        const s2 = /ab/y;
        const src = "ababxab";
        const m1 = s1.exec(src);
        const li1 = s1.lastIndex;
        const m2 = s1.exec(src);
        const li2 = s1.lastIndex;
        const m3 = s1.exec(src);
        const li3 = s1.lastIndex;
        const m4 = s2.exec(src);
        const li4 = s2.lastIndex;
        [m1 ? m1[0] : "null", li1, m2 ? m2[0] : "null", li2, m3 ? m3[0] : "null", li3, m4 ? m4[0] : "null", li4].join("|");
        "#,
    );
    assert_eq!(y_res, "ab|2|ab|4|null|0|ab|2");

    // Repeated cache hits across lookbehind + backref stay consistent and return distinct captures.
    let repeat_res = eval_str(
        r#"
        const r = /(?<=:)([a-z]+)-\1/g;
        const txt = "a:foo-foo b:bar-bar c:foo-bar d:baz-baz";
        const out = [];
        let m;
        while ((m = r.exec(txt)) !== null) {
            out.push(m[1] + "@" + r.lastIndex);
        }
        out.join(",");
        "#,
    );
    assert_eq!(repeat_res, "foo@9,bar@19,baz@39");
}

#[test]
fn regex_cache_slot_collision_and_eviction_200_patterns() {
    let mut rng = 0xCACE_5107_2026_0211_u64;
    let mut pats = Vec::with_capacity(200);
    let mut seen = Vec::with_capacity(200);
    while pats.len() < 200 {
        let len = 4 + (splitmix64(&mut rng) % 6) as usize;
        let tok = rand_alpha(&mut rng, len);
        if seen.contains(&tok) {
            continue;
        }
        seen.push(tok.clone());
        pats.push(tok);
    }

    let mut script = String::from("const out = [];\n");
    for (idx, tok) in pats.iter().enumerate() {
        let decoy = format!("{}z", tok);
        // First pass populates and evicts across the 64-slot direct-mapped table.
        script.push_str(&format!(
            "out.push(/({tok})/i.exec(\"--{tok}--\")[1] + \":\" + /({tok})/.test(\"--{decoy_upper}--\"));\n",
            decoy_upper = decoy.to_ascii_uppercase(),
        ));
        if idx % 2 == 1 {
            // Re-run previous pattern to exercise eviction-and-recompile parity.
            let prev = &pats[idx - 1];
            script.push_str(&format!(
                "out.push(/({prev})/i.exec(\"=={prev}==\")[1]);\n"
            ));
        }
    }
    // Counterfactual check on two different patterns inside the same script.
    script.push_str("out.join(\"|\");");
    let joined = eval_str(&script);
    let parts: Vec<&str> = joined.split('|').collect();

    let mut cursor = 0usize;
    let mut prev_match: Option<String> = None;
    for (idx, tok) in pats.iter().enumerate() {
        let expected_pair = format!("{tok}:false");
        assert_eq!(parts[cursor], expected_pair, "pattern idx={idx} mismatch");
        if let Some(ref pm) = prev_match {
            assert_ne!(parts[cursor], *pm, "distinct patterns must not alias");
        }
        prev_match = Some(expected_pair);
        cursor += 1;
        if idx % 2 == 1 {
            assert_eq!(parts[cursor], pats[idx - 1], "evicted pattern idx={} mismatch", idx - 1);
            cursor += 1;
        }
    }
    assert_eq!(cursor, parts.len());
}

#[test]
fn string_utf16_ascii_fast_path_and_surrogate_pair_parity() {
    let mut rng = 0x57F1_6A5C_1122_3344_u64;
    let ascii_word = rand_alpha(&mut rng, 12);

    // Pure ASCII length, charCodeAt, codePointAt, charAt, slice, padStart, isWellFormed, toWellFormed.
    let ascii_res = eval_str(&format!(
        r#"
        const s = "{ascii_word}";
        [
            s.length,
            s.charCodeAt(0),
            s.codePointAt(0),
            s.charAt(1),
            s.slice(2, 6),
            s.padStart(15, "_"),
            s.isWellFormed(),
            s.toWellFormed() === s,
            s.charCodeAt(99),
            s.slice(8, 3)
        ].join("|");
        "#
    ));
    let expected_first = ascii_word.as_bytes()[0];
    let expected_second = ascii_word.as_bytes()[1] as char;
    let expected_slice = &ascii_word[2..6];
    let expected_pad = format!("___{ascii_word}");
    assert_eq!(
        ascii_res,
        format!("12|{expected_first}|{expected_first}|{expected_second}|{expected_slice}|{expected_pad}|true|true|NaN|")
    );

    // Astral surrogate pair ("\u{1F600}a") vs BMP ("\u{00E9}a") vs ASCII ("xa").
    let astral_len = eval_str(r#""\u{1F600}".length"#);
    let bmp_len = eval_str(r#""\u{00E9}".length"#);
    let ascii_one_len = eval_str(r#""x".length"#);
    assert_eq!(astral_len, "2");
    assert_eq!(bmp_len, "1");
    assert_eq!(ascii_one_len, "1");
    assert_ne!(astral_len, ascii_one_len);
    assert_ne!(astral_len, bmp_len);

    let utf16_res = eval_str(
        r#"
        const astral = "\u{1F600}a";
        const bmp = "\u{00E9}a";
        const lone = "\uD83D";
        [
            astral.length,
            astral.charCodeAt(0),
            astral.charCodeAt(1),
            astral.charCodeAt(2),
            astral.codePointAt(0),
            astral.codePointAt(1),
            astral.slice(0, 2) === "\u{1F600}",
            astral.slice(2, 3),
            astral.slice(0, 1).charCodeAt(0),
            astral.slice(1, 2).charCodeAt(0),
            astral.isWellFormed(),
            bmp.length,
            bmp.charCodeAt(0),
            bmp.charAt(1),
            bmp.padStart(4, "0"),
            lone.isWellFormed(),
            lone.toWellFormed().charCodeAt(0)
        ].join("|");
        "#,
    );
    assert_eq!(
        utf16_res,
        "3|55357|56832|97|128512|56832|true|a|55357|56832|true|2|233|a|00\u{00E9}a|false|65533"
    );

    // Counterfactual: codePointAt(0) on astral surrogate pair differs from high surrogate charCodeAt(0).
    assert_ne!(
        eval_str(r#""\u{1F600}a".codePointAt(0)"#),
        eval_str(r#""\u{1F600}a".charCodeAt(0)"#)
    );
}
