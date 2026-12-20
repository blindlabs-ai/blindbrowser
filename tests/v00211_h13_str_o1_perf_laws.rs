//! O(1) ASCII/UTF-16 string indexing, zero-clone fast path, and exact
//! surrogate-pair / lone-surrogate counterfactual laws (`H13` Lane E).

use std::time::Instant;

use blindbrowser::reg_vm::RegVm;
use blindbrowser::zero_js_ast::JsPolicy;

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn new_perf_vm() -> RegVm {
    let mut policy = JsPolicy::browser_default();
    policy.max_fuel = policy.max_fuel.max(50_000_000);
    let mut vm = RegVm::new(policy);
    vm.install_web_apis();
    vm
}

#[test]
fn ascii_char_code_at_65k_and_200k_are_o1_and_exact() {
    let mut rng = 0x13E0_0001_5EED_CAFEu64;
    let code_a = 65 + (splitmix64(&mut rng) % 26) as u8;
    let code_b = 97 + (splitmix64(&mut rng) % 26) as u8;
    let ch_a = char::from(code_a);
    let ch_b = char::from(code_b);
    assert_ne!(code_a, code_b);

    let mut vm = new_perf_vm();
    let t0 = Instant::now();
    let r65 = vm
        .eval_ts(&format!(
            r#"
            const s = "{ch_a}".repeat(65000);
            let acc = 0;
            for (let i = 0; i < s.length; i++) acc += s.charCodeAt(i);
            acc;
            "#
        ))
        .expect("65k charCodeAt");
    let dt65 = t0.elapsed();
    let exp65 = 65000u64 * u64::from(code_a);
    assert_eq!(vm.format_word(r65), exp65.to_string());
    assert!(
        dt65.as_millis() < 250,
        "65k ASCII charCodeAt took {} ms (expected < 250 ms)",
        dt65.as_millis()
    );

    let seed = format!("{ch_a}{ch_b}{ch_a}{ch_b}Z");
    let expected_200k: u64 = (0..200_000)
        .map(|i| u64::from(seed.as_bytes()[i % seed.len()]))
        .sum();
    let mut vm2 = new_perf_vm();
    let t1 = Instant::now();
    let r200 = vm2
        .eval_ts(&format!(
            r#"
            let s = "{seed}";
            while (s.length < 200000) s += s;
            s = s.slice(0, 200000);
            let acc = 0;
            for (let i = 0; i < s.length; i++) acc += s.charCodeAt(i);
            const c0 = s.charAt(0);
            const cLast = s.charAt(199999);
            const sl = s.slice(12345, 12350);
            const sub = s.substring(12350, 12345);
            const sbr = s.substr(12345, 5);
            const idx = s.indexOf("Z", 10);
            const lidx = s.lastIndexOf("Z", 100);
            const sw = s.startsWith("{ch_b}", 1);
            const ew = s.endsWith("{seed}", 5);
            const inc = s.includes("Z", 199990);
            const br = s[12349];
            JSON.stringify([acc, s.length, c0, cLast, sl, sub, sbr, idx, lidx, sw, ew, inc, br]);
            "#
        ))
        .expect("200k concat + charCodeAt");
    let dt200 = t1.elapsed();
    let expected_json = format!(
        r#"[{expected_200k},200000,"{ch_a}","Z","{seed}","{seed}","{seed}",14,99,true,true,true,"Z"]"#
    );
    assert_eq!(vm2.format_word(r200), expected_json);
    assert!(
        dt200.as_millis() < 250,
        "200k ASCII concat+charCodeAt took {} ms (expected < 250 ms)",
        dt200.as_millis()
    );
}

#[test]
fn ascii_vs_non_ascii_utf16_surrogate_and_lone_surrogate_parity() {
    let mut rng = 0x13E0_0002_BEEF_1234u64;
    let lead = char::from(b'a' + (splitmix64(&mut rng) % 10) as u8);
    let tail = char::from(b'k' + (splitmix64(&mut rng) % 10) as u8);
    let lead_code = u32::from(lead);
    let tail_code = u32::from(tail);
    assert_ne!(lead, tail);

    let mut vm = new_perf_vm();
    let got = vm
        .eval_ts(&format!(
            r#"
            const ascii = "{lead}XYZ{tail}";
            const s = "{lead}\u{{1F600}}{tail}";
            const hi = s.slice(1, 2);
            const lo = s.slice(2, 3);
            JSON.stringify([
                ascii.length,
                ascii.charCodeAt(0),
                ascii.codePointAt(4),
                ascii[1],
                ascii.at(-1),
                s.length,
                s.charCodeAt(0),
                s.charCodeAt(1),
                s.charCodeAt(2),
                s.charCodeAt(3),
                s.codePointAt(1),
                s.codePointAt(2),
                s.charAt(1).charCodeAt(0),
                s.charAt(2).charCodeAt(0),
                s[1].charCodeAt(0),
                s[2].charCodeAt(0),
                s.at(-1),
                s.at(-2).charCodeAt(0),
                hi.length,
                hi.charCodeAt(0),
                lo.length,
                lo.charCodeAt(0),
                s.isWellFormed(),
                hi.isWellFormed(),
                lo.isWellFormed(),
                s.indexOf("{tail}"),
                s.lastIndexOf("{tail}"),
                s.startsWith("{tail}", 3),
                s.endsWith("{lead}", 1),
                s.includes("{tail}", 3),
                s.substring(3, 1).length,
                s.substr(1, 2) === "\u{{1F600}}"
            ]);
            "#
        ))
        .expect("utf16 surrogate parity");
    let expected = format!(
        r#"[5,{lead_code},{tail_code},"X","{tail}",4,{lead_code},55357,56832, {tail_code},128512,56832,55357,56832,55357,56832,"{tail}",56832,1,55357,1,56832,true,false,false,3,3,true,true,true,2,true]"#
    )
    .replace(", ", ",");
    assert_eq!(vm.format_word(got), expected);
}

#[test]
fn const_and_runtime_strings_share_consistent_utf16_meta() {
    let mut vm = new_perf_vm();
    let got = vm
        .eval_ts(
            r#"
            const lit = "ab\u{1F600}c";
            const dyn = "ab" + "\u{1F600}" + "c";
            const empty = "";
            const asc = "hello_world";
            JSON.stringify([
                lit.length,
                dyn.length,
                lit === dyn,
                lit.charCodeAt(2),
                dyn.charCodeAt(3),
                empty.length,
                isNaN(empty.charCodeAt(0)),
                empty.charAt(0),
                asc.length,
                asc.charCodeAt(5),
                asc[10]
            ]);
            "#,
        )
        .expect("const and runtime utf16 meta");
    assert_eq!(
        vm.format_word(got),
        r#"[5,5,true,55357,56832,0,true,"",11,95,"d"]"#
    );
}
