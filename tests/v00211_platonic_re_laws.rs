//! v0.0.2.11 Platonic RegExp (`ReOp::Lit`, O(N) `parse_alt`, `/d`, lookbehind, `/v`)
//! and Plane-15 lone-surrogate UTF-16 counterfactual laws.

use std::time::Instant;

use blindbrowser::constants::vm_sentinels::{
    REGEX_MAX_OPS, REGEX_MAX_STEPS, SPLITMIX_GAMMA, SPLITMIX_MUL1, SPLITMIX_MUL2,
};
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

#[test]
fn emotion_500_branch_alternation_and_quantifier_non_coalesce_counterfactual() {
    assert_eq!(REGEX_MAX_OPS, 4_096);
    assert_eq!(REGEX_MAX_STEPS, 50_000);

    let mut rng = 0xE307_1040_0000_0500_u64;
    let mut branches = Vec::with_capacity(500);
    for i in 0..500 {
        let tag = splitmix64(&mut rng) & 0xFFFF_FFFF;
        branches.push(format!("prop_{i:03}_{tag:08x}"));
    }
    let pat = format!("^(?:{})$", branches.join("|"));
    assert!(pat.len() > 5_000, "pattern must exceed 5,000 chars: {}", pat.len());

    let s1 = &branches[17];
    let s2 = &branches[499];
    assert_ne!(s1, s2);

    let code = format!(
        r#"
        const re = new RegExp({pat:?});
        const t1 = re.test({s1:?});
        const t2 = re.test({s2:?});
        const tMiss = re.test("notEmotionProp");
        const q1 = /^ab+$/.test("abb");
        const q2 = /^ab+$/.test("abab");
        const redos = /(a+)+$/.test("aaaaaaaaaaaaaaaaaaaaaaaa!");
        JSON.stringify([t1, t2, tMiss, q1, q2, redos]);
        "#
    );

    let t0 = Instant::now();
    let got = eval_str(&code);
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(got, "[true,true,false,true,false,false]");
    assert!(elapsed_ms < 50.0, "500-branch VM eval too slow: {elapsed_ms:.2} ms");
}

#[test]
fn plane15_lone_surrogate_well_formed_and_utf16_indexing_counterfactual() {
    let mut rng = 0xD800_DC00_F000_0001_u64;
    let c1 = (b'a' + (splitmix64(&mut rng) % 10) as u8) as char;
    let c2 = (b'm' + (splitmix64(&mut rng) % 10) as u8) as char;
    assert_ne!(c1, c2);

    let code = format!(
        r#"
        const s1 = "{c1}\uD800{c2}";
        const s2 = "{c2}\uDC00{c1}";
        const fffd = "\uFFFD";
        const paired = "\uD800" + "\uDC00";
        JSON.stringify([
            fffd.isWellFormed(),
            "\uD800".isWellFormed(),
            s1.length,
            s1.charCodeAt(1),
            s1.codePointAt(1),
            s1.slice(1, 2).charCodeAt(0),
            s1.substring(1, 2).charCodeAt(0),
            s1.indexOf("{c2}"),
            s1.isWellFormed(),
            s1.toWellFormed() === "{c1}\uFFFD{c2}",
            s1.toWellFormed().isWellFormed(),
            s2.isWellFormed(),
            s2.toWellFormed() === "{c2}\uFFFD{c1}",
            paired.isWellFormed(),
            s1 === s2
        ]);
        "#
    );
    assert_eq!(
        eval_str(&code),
        "[true,false,3,55296,55296,55296,55296,2,false,true,true,false,true,true,false]"
    );
}

#[test]
fn regexp_indices_lookbehind_and_unicode_sets_counterfactual() {
    let mut rng = 0x0D0E_0F01_BEEF_1234_u64;
    let n1 = 10 + (splitmix64(&mut rng) % 40);
    let n2 = 50 + (splitmix64(&mut rng) % 40);
    assert_ne!(n1, n2);

    let code = format!(
        r#"
        const reD = /(?<pfx>[a-z]+)(?<num>\d+)(?<opt>z)?/d;
        const m1 = reD.exec("__ab{n1}yy");
        const m2 = reD.exec("cd{n2}");
        const lb1 = /(?<=\$)\d+/.exec("${n1}")[0];
        const lb2 = /(?<!\$)\d+/.exec("${n1} {n2}")[0];
        const lbCap = /(?<=([a-z]))\d+/.exec("k{n2}")[1];
        const vSub = /^[\p{{ASCII}}--[0-9]]+$/v;
        const vInt = /^[\p{{ASCII}}&&[a-z]]+$/v;
        const vNested = /^[[a-z]&&[^aeiou]]+$/v;
        JSON.stringify([
            m1.indices[0],
            m1.indices[1],
            m1.indices[2],
            m1.indices[3] === undefined,
            m1.indices.groups.pfx,
            m1.indices.groups.num,
            m1.indices.groups.opt === undefined,
            m2.indices[0],
            lb1,
            lb2,
            lbCap,
            vSub.test("abc"),
            vSub.test("123"),
            vInt.test("abc"),
            vInt.test("A1"),
            vNested.test("bcdfg"),
            vNested.test("ba"),
            m1[0] !== m2[0]
        ]);
        "#
    );
    let got = eval_str(&code);
    let expected = format!(
        concat!(
            "[[2,6],[2,4],[4,6],true,[2,4],[4,6],true,[0,4],",
            "\"{}\",\"{}\",\"k\",true,false,true,false,true,false,true]"
        ),
        n1,
        n1 % 10
    );
    assert_eq!(got, expected);
}
