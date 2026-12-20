//! Wave H18 Lane V3: ECMA-262 Sec 22.2.2.9 RegExp numeric backreferences (`ReOp::BackRef`)
//! and named backreferences (`\k<name>`) counterfactual laws.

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

fn rand_ident(rng: &mut u64, len: usize) -> String {
    let mut out = String::with_capacity(len);
    for _ in 0..len {
        let ch = (b'a' + (splitmix64(rng) % 26) as u8) as char;
        out.push(ch);
    }
    out
}

#[test]
fn html_tag_pair_and_case_insensitive_backref_counterfactual() {
    let mut rng = 0xBACE_4EF1_0000_0001_u64;
    let re_lit = r#"/<([a-z]+)([^<]*)(?:>(.*?)<\/\1>|\s*\/>)/i"#;
    assert_eq!(eval_str(&format!("{re_lit}.test(\"<code>--filename</code> (-f)\")")), "true");
    assert_eq!(eval_str(&format!("{re_lit}.test(\"<code>--filename</span> (-f)\")")), "false");

    for _ in 0..32 {
        let tag_a = rand_ident(&mut rng, 4);
        let mut tag_b = rand_ident(&mut rng, 4);
        if tag_a == tag_b {
            tag_b.push('z');
        }
        let payload = rand_ident(&mut rng, 5);
        let tag_a_upper = tag_a.to_ascii_uppercase();
        let code = format!(
            r#"
            const re = /<([a-z]+)([^<]*)(?:>(.*?)<\/\1>|\s*\/>)/i;
            const ok = re.test("<{tag_a}>{payload}</{tag_a}>");
            const okCase = re.test("<{tag_a}>{payload}</{tag_a_upper}>");
            const bad = re.test("<{tag_a}>{payload}</{tag_b}>");
            const selfClose = re.test("<{tag_a} />");
            const m = "<{tag_a} id='x'>{payload}</{tag_a_upper}>".match(re);
            const rep = "{tag_a}-{tag_a} {tag_a}-{tag_b}".replace(/\b([a-z]+)-\1\b/gi, "[$1]");
            JSON.stringify([ok, okCase, bad, selfClose, m[1], m[3], rep]);
            "#
        );
        let got = eval_str(&code);
        let expected = format!(
            "[true,true,false,true,\"{tag_a}\",\"{payload}\",\"[{tag_a}] {tag_a}-{tag_b}\"]"
        );
        assert_eq!(got, expected);
        assert_ne!(
            eval_str(&format!("{re_lit}.test(\"<{tag_a}>{payload}</{tag_a}>\")")),
            eval_str(&format!("{re_lit}.test(\"<{tag_a}>{payload}</{tag_b}>\")")),
        );
    }
}

#[test]
fn unset_capture_quantifier_forward_ref_and_lookaround_laws() {
    let mut rng = 0xBACE_4EF1_0000_0002_u64;
    let c = (b'a' + (splitmix64(&mut rng) % 10) as u8) as char;
    let d = (b'm' + (splitmix64(&mut rng) % 10) as u8) as char;
    assert_ne!(c, d);

    let code = format!(
        r#"
        const unsetEmpty = /(a)?\1/.test("");
        const unsetAnchor = /^(a)?\1$/.test("x");
        const unsetQuant = /^(a)?\1+$/.test("");
        const unsetExec = /(a)?\1/.exec("");
        const qPlus = /([a-z])\1+/.exec("x{c}{c}{c}y");
        const qPlusMiss = /^([a-z])\1+$/.test("{c}{d}");
        const qStar = /^([a-z])\1*$/.exec("{c}");
        const qOpt = /^([a-z])\1?$/.exec("{c}{c}");
        const qBrace = /^([a-z])\1{{2,3}}$/.test("{c}{c}{c}");
        const qBraceMiss = /^([a-z])\1{{2,3}}$/.test("{c}{c}");
        const fwdSelf = /(?:\1a|(b))+/.exec("bba");
        const fwdTwo = /(?:\2a|(b)(c))+/.exec("bcca");
        const fwdOutOfRange = /(?:\2a|(b))+/.exec("b2a");
        const laPosHit = /^([a-z])(?=\1)/.exec("{c}{c}");
        const laPosMiss = /^([a-z])(?=\1)/.test("{c}{d}");
        const laNegHit = /^([a-z])(?!\1)/.test("{c}{d}");
        const laNegMiss = /^([a-z])(?!\1)/.test("{c}{c}");
        const lbPosHit = /^([a-z])([a-z])(?<=\1)$/.test("{c}{c}");
        const lbPosMiss = /^([a-z])([a-z])(?<=\1)$/.test("{c}{d}");
        const reentry = /^(a|b\1)+$/.exec("abab");
        const fwdNamed = /^(?:\k<x>a|(?<x>b))+$/.exec("bba");
        JSON.stringify([
            unsetEmpty,
            unsetAnchor,
            unsetQuant,
            unsetExec[0],
            unsetExec[1] === undefined,
            qPlus[0],
            qPlus[1],
            qPlusMiss,
            qStar[0],
            qOpt[0],
            qBrace,
            qBraceMiss,
            fwdSelf[0],
            fwdTwo[0],
            fwdOutOfRange[0],
            laPosHit !== null && laPosHit[0] === "{c}",
            laPosMiss,
            laNegHit,
            laNegMiss,
            lbPosHit,
            lbPosMiss,
            reentry[0],
            fwdNamed[0]
        ]);
        "#
    );
    let expected = format!(
        concat!(
            "[true,false,true,\"\",true,\"{c}{c}{c}\",\"{c}\",false,\"{c}\",\"{c}{c}\",",
            "true,false,\"bba\",\"bcca\",\"b2a\",true,false,true,false,true,false,\"abab\",\"bba\"]"
        ),
        c = c
    );
    assert_eq!(eval_str(&code), expected);
}

#[test]
fn class_escape_multidigit_nul_named_and_paren_prescan_laws() {
    let mut rng = 0xBACE_4EF1_0000_0003_u64;
    let w1 = rand_ident(&mut rng, 3);
    let mut w2 = rand_ident(&mut rng, 3);
    if w1 == w2 {
        w2.push('q');
    }

    let code = format!(
        r#"
        const inClassCtrl = /(a)[\1]/.test("a\x01");
        const inClassDigit1 = /(a)[\1]/.test("a1");
        const inClassNoBref = /(a)[\1]/.test("aa");
        const inClassNul = /[\0]/.test("\0") && !/[\0]/.test("0");
        const inClassOct377 = /^[\377]$/.test("\u00ff") && !/^[\377]$/.test("7");
        const inClassOct400 = /^[\400]$/.test(" ") && /^[\400]$/.test("0") && !/^[\400]$/.test("\u0100");
        const inClassEsc89 = /^[\8]$/.test("8") && /^[\9]$/.test("9");
        const nulOk = /\0/.test("\0");
        const nulMiss = /\0/.test("0");
        const tenCapsOk = /(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)\10/.test("abcdefghijj");
        const tenCapsMiss = /(a)(b)(c)(d)(e)(f)(g)(h)(i)(j)\10/.test("abcdefghija");
        const elevenFallback = /(a)\10/.test("a10");
        const elevenNoBref = /(a)\10/.test("aa0");
        const parenInClass = /[a(b)](x)\1/.test("ax x".replace(" ", ""));
        const parenInClassMiss = /[a(b)](x)\1/.test("axx") && !/[a(b)](x)\1/.test("axy");
        const escParen = /\(a\)(x)\1/.test("(a)xx");
        const nonCapSkip = /(?:a)(?=b)b(x)\1/.test("abxx");
        const vNested = /^[[a-z]&&[^aeiou]](x)\1$/v.test("bxx");
        const namedOk = /^(?<tok>[a-z]+)=\k<tok>$/.test("{w1}={w1}");
        const namedMiss = /^(?<tok>[a-z]+)=\k<tok>$/.test("{w1}={w2}");
        const namedNum = /^(?<tok>[a-z]+)=\1$/.test("{w1}={w1}");
        const hugeEsc = /(a)\99999999999999999999999999/.test("a99999999999999999999999999");
        JSON.stringify([
            inClassCtrl,
            inClassDigit1,
            inClassNoBref,
            inClassNul,
            inClassOct377,
            inClassOct400,
            inClassEsc89,
            nulOk,
            nulMiss,
            tenCapsOk,
            tenCapsMiss,
            elevenFallback,
            elevenNoBref,
            parenInClass,
            parenInClassMiss,
            escParen,
            nonCapSkip,
            vNested,
            namedOk,
            namedMiss,
            namedNum,
            hugeEsc
        ]);
        "#
    );
    assert_eq!(
        eval_str(&code),
        "[true,false,false,true,true,true,true,true,false,true,false,true,false,true,true,true,true,true,true,false,true,true]"
    );
}

#[test]
fn redos_backref_step_budget_totality() {
    assert_eq!(REGEX_MAX_OPS, 4_096);
    assert_eq!(REGEX_MAX_STEPS, 50_000);

    let code = r#"
        const s = "a".repeat(32) + "!";
        const r1 = /^(.+)(?:\1)+$/.test(s);
        const r2 = /^(a+)+\1$/.test("a".repeat(28) + "!");
        const r3 = /^((a+)+)\1+$/.test("a".repeat(24) + "!");
        const r4 = new RegExp("(a)\\1{999}").test("a".repeat(10));
        const r5 = new RegExp("([a-z]+)-\\1", "i").exec("foo-FOO");
        JSON.stringify([r1, r2, r3, r4, r5 !== null && r5[0] === "foo-FOO"]);
    "#;
    let t0 = Instant::now();
    let got = eval_str(code);
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(got, "[false,false,false,false,true]");
    assert!(elapsed_ms < 200.0, "ReDoS backref test exceeded budget: {elapsed_ms:.2} ms");
}
