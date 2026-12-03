use blindbrowser::compiler::reg_compiler::measure_compile;
use blindbrowser::{strip_typescript, JsPolicy, JsTrap, JsWord, RegVm};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

fn eval_str(src: &str) -> String {
    let mut vm = RegVm::new(JsPolicy::default());
    let w = vm.eval_ts(src).expect("eval_ts should succeed");
    vm.format_word(w)
}

fn eval_err(src: &str) -> JsTrap {
    let mut vm = RegVm::new(JsPolicy::default());
    vm.eval_ts(src).expect_err("malformed input must fail closed")
}

#[test]
fn law1_nested_template_depth_1_to_4_counterfactual() {
    let mut rng = 0x7630_3032_3902_0001u64;
    let a = (splitmix64(&mut rng) % 900) + 10;
    let b = (splitmix64(&mut rng) % 900) + 1010;
    assert_ne!(a, b);

    let run = |seed: u64| -> String {
        let js = format!(
            "const f = (n) => `L1(${{n}}:${{\
                `L2(${{n+1}}:${{\
                    `L3(${{n+2}}:${{\
                        `L4(${{n+3}})`\
                    }})`\
                }})`\
            }})`;\
            f({seed});"
        );
        let stripped = strip_typescript(&js).expect("strip nested template");
        assert_eq!(stripped, js, "pure JS nested templates must stay identical");
        let stats = measure_compile(&stripped, true).expect("compile nested template");
        assert!(stats.protos >= 1 && stats.ops >= 1);
        eval_str(&js)
    };

    let r1 = run(a);
    let r2 = run(b);
    let exp = |n: u64| format!("L1({n}:L2({}:L3({}:L4({}))))", n + 1, n + 2, n + 3);
    assert_eq!(r1, exp(a));
    assert_eq!(r2, exp(b));
    assert_ne!(r1, r2);
}

#[test]
fn law2_regex_vs_division_inside_template_expr_counterfactual() {
    let mut rng = 0x7630_3032_3902_0002u64;
    let a = ((splitmix64(&mut rng) & 0xFF) + 10) * 2;
    let b = ((splitmix64(&mut rng) & 0xFF) + 510) * 2;
    assert_ne!(a, b);

    let run = |seed: u64| -> String {
        let js = format!(
            "let x = {seed}; let y = {seed} + 4;\
             const s1 = `${{x++ / 2}}` + `|${{y-- / 2}}`;\
             const s2 = `${{1. / 2}}` + `|${{3. / 2}}`;\
             const s3 = `${{(() => {{ return /a{{1,2}}\\//.test('a/'); }})()}}`;\
             const s4 = `${{(() => {{ if (true) return /\\}}/.test('}}'); }})()}}`;\
             const s5 = `${{(() => {{ const o = {{k: x}}; return ({{a:1}} / 2) + ''; }})()}}`;\
             const s6 = `${{(() => {{ if (false) {{}} return /z/.test('z'); }})()}}`;\
             [s1, s2, s3, s4, s5, s6].join(':');"
        );
        let stripped = strip_typescript(&js).expect("strip regex-vs-div in template");
        assert_eq!(stripped, js, "pure JS regex-vs-div must stay byte-identical");
        eval_str(&js)
    };

    let r1 = run(a);
    let r2 = run(b);
    let exp = |n: u64| {
        let s1 = format!("{}|{}", (n as f64) / 2.0, ((n + 4) as f64) / 2.0);
        format!("{s1}:0.5|1.5:true:true:NaN:true")
    };
    assert_eq!(r1, exp(a));
    assert_eq!(r2, exp(b));
    assert_ne!(r1, r2);
}

#[test]
fn law3_object_literals_and_braces_inside_template_expr_counterfactual() {
    let mut rng = 0x7630_3032_3902_0003u64;
    let a = (splitmix64(&mut rng) & 0x3FF) + 1;
    let b = (splitmix64(&mut rng) & 0x3FF) + 2048;
    assert_ne!(a, b);

    let run = |seed: u64| -> String {
        let js = format!(
            "const k = 'dyn';\
             const out = `${{({{ a: {seed}, [k]: {{ nested: {seed} + 7 }}, \
             m() {{ return '{{braces}}'; }} }}).a}}|${{({{k: {seed}}}).k}}`;\
             const deep = `${{(() => {{ const o = {{ x: {{ y: {seed} * 3 }} }}; \
             return o.x.y + '{{}}'; }})()}}`;\
             out + '|' + deep;"
        );
        assert_eq!(strip_typescript(&js).expect("strip obj in tpl"), js);
        eval_str(&js)
    };

    let r1 = run(a);
    let r2 = run(b);
    let exp = |n: u64| format!("{n}|{n}|{}{}", n * 3, "{}");
    assert_eq!(r1, exp(a));
    assert_eq!(r2, exp(b));
    assert_ne!(r1, r2);
}

#[test]
fn law4_escaped_quotes_backticks_continuations_and_tagged_templates() {
    let mut rng = 0x7630_3032_3902_0004u64;
    let a = (splitmix64(&mut rng) & 0xFF) + 3;
    let b = (splitmix64(&mut rng) & 0xFF) + 503;
    assert_ne!(a, b);

    let run = |seed: u64| -> String {
        let ls = '\u{2028}';
        let ps = '\u{2029}';
        let js = format!(
            "const tag = (strs, ...vals) => strs.raw.join('#') + '==' + strs.join('#')\
               + '::' + vals.join(',');\
             const esc = `\\`q\\`:\\${{no}}\\\\${{{seed}}}`;\
             const cont = 'A\\\r\nB\\{ls}C\\{ps}D';\
             const t1 = tag`h\\n${{`in:${{{seed}}}`}}\\t${{/\\x2f/.test('/')}}`;\
             [esc, cont, t1].join('||');"
        );
        let stripped = strip_typescript(&js).expect("strip escaped tpl");
        assert_eq!(stripped, js);
        eval_str(&js)
    };

    let r1 = run(a);
    let r2 = run(b);
    let exp = |n: u64| {
        format!(
            "`q`:${{no}}\\{n}||ABCD||h\\n#\\t#==h\n#\t#::in:{n},true"
        )
    };
    assert_eq!(r1, exp(a));
    assert_eq!(r2, exp(b));
    assert_ne!(r1, r2);
}

#[test]
fn law5_ts_strip_regex_div_generics_and_quoted_type_safety() {
    let mut rng = 0x7630_3032_3902_0005u64;
    let a = ((splitmix64(&mut rng) & 0xFF) + 12) * 2;
    let b = ((splitmix64(&mut rng) & 0xFF) + 412) * 2;
    assert_ne!(a, b);

    let run = |seed: u64| -> String {
        let ts = format!(
            "const f = (n: number): string => {{\n\
               let x = {seed};\n\
               const d1 = x++ / 2 + 'a/b';\n\
               const d2 = 1. / 2 + 'c/d';\n\
               const cond = 1 < 2 ? (v => v + 1) : (v => v + 2);\n\
               const cm = (x: number /* ) */): /* ; */ number => x + 1;\n\
               const g = (1 < 2 ? cond({seed}) : 0);\n\
               const s: 'p,q;r' | 'x)y' = 'p,q;r';\n\
               let rx = false; if (true) /\"ok\"/.test('\"ok\"') && (rx = true);\n\
               return [d1, d2, g, cm({seed}), s, rx].join('|');\n\
             }};\n\
             // comment with cr\r\
             f({seed});"
        );
        let stripped = strip_typescript(&ts).expect("strip ts edge cases");
        assert_ne!(stripped, ts, "TS annotations must be stripped");
        assert!(!stripped.contains(": 'p,q;r'"));
        let mut vm = RegVm::new(JsPolicy::default());
        let w = vm.eval_ts(&ts).expect("eval ts edge cases");
        vm.format_word(w)
    };

    let r1 = run(a);
    let r2 = run(b);
    let exp = |n: u64| {
        format!("{}a/b|0.5c/d|{}|{}|p,q;r|true", (n as f64) / 2.0, n + 1, n + 1)
    };
    assert_eq!(r1, exp(a));
    assert_eq!(r2, exp(b));
    assert_ne!(r1, r2);
}

#[test]
fn law6_malformed_literals_fail_closed_counterfactual() {
    let valid = "const ok = `hello ${1 + 2}`; ok;";
    assert_eq!(eval_str(valid), "hello 3");

    let malformed = [
        "const s = 'unterminated;",
        "const s = \"unterminated\n\";",
        "const t = `unterminated;",
        "const t = `open ${1 + 2;",
        "const r = /unterminated;",
        "const r = `${/unterminated}`",
        "const t = `a${`${1}`",
    ];
    for bad in malformed {
        let err = eval_err(bad);
        assert!(
            matches!(err, JsTrap::ParseError(_)),
            "expected ParseError for `{bad}`, got {err:?}"
        );
    }

    let mut deep = String::new();
    for _ in 0..70 {
        deep.push_str("`${");
    }
    deep.push('1');
    for _ in 0..70 {
        deep.push_str("}`");
    }
    let mut vm = RegVm::new(JsPolicy::default());
    let deep_res = vm.eval_ts(&deep);
    assert_ne!(deep_res, Ok(JsWord::from_int(1)), "depth > 64 must fail closed");
    assert!(matches!(deep_res, Err(JsTrap::ParseError(_))));
}

#[test]
fn law7_class_extends_contextual_as_and_asi_counterfactual() {
    let mut rng = 0x7630_3032_3902_0007u64;
    let a = (splitmix64(&mut rng) & 0x3FF) + 17;
    let b = (splitmix64(&mut rng) & 0x3FF) + 2017;
    assert_ne!(a, b);

    let run = |seed: u64| -> String {
        let js = format!(
            "class as {{ constructor(v) {{ this.base = v; }} }}\n\
             var Rs = class extends as {{\n\
               constructor(v) {{ super(v); this.tag = v + 5; }}\n\
             }};\n\
             as.inc = (n) => n + 1;\n\
             let k = {seed}\n\
             as.inc(k);\n\
             let hit = false; if (true) as.mark = {seed} + 2;\n\
             if (false) {{}} else as.alt = {seed} + 3;\n\
             const r = new Rs({seed});\n\
             [r.base, r.tag, as.inc({seed}), as.mark, as.alt].join('|');"
        );
        let stripped = strip_typescript(&js).expect("strip contextual as");
        assert_eq!(stripped, js, "pure JS contextual `as` must stay byte-identical");
        let stats = measure_compile(&stripped, true).expect("compile contextual as");
        assert!(stats.protos >= 1 && stats.ops >= 1);
        eval_str(&js)
    };

    let r1 = run(a);
    let r2 = run(b);
    let exp = |n: u64| format!("{n}|{}|{}|{}|{}", n + 5, n + 1, n + 2, n + 3);
    assert_eq!(r1, exp(a));
    assert_eq!(r2, exp(b));
    assert_ne!(r1, r2);

    let ts = format!("const cast = (({a} as number) + 1); cast;");
    let stripped_ts = strip_typescript(&ts).expect("strip real TS as-cast");
    assert_ne!(stripped_ts, ts, "real TS `as number` must still be stripped");
    assert!(!stripped_ts.contains("as number"));
    assert_eq!(eval_str(&ts), format!("{}", a + 1));
}

#[test]
fn law8_block_func_decl_annex_b_and_strict_counterfactual() {
    let mut rng = 0x7630_3032_3902_0008u64;
    let a = (splitmix64(&mut rng) & 0x3FF) + 23;
    let b = (splitmix64(&mut rng) & 0x3FF) + 3023;
    assert_ne!(a, b);

    let run = |seed: u64| -> String {
        let js = format!(
            "const r_pmr = (function(){{\n\
               var k = ({{}}).hasOwnProperty;\n\
               return (function(){{\n\
                 if (true) {{\n\
                   var l = {{ pmr: function() {{ return k(); }} }};\n\
                   function k() {{ return {seed}; }}\n\
                   return l.pmr();\n\
                 }}\n\
               }})();\n\
             }})();\n\
             const r_if_false = (function(){{\n\
               var k = {seed} + 1;\n\
               if (false) {{ function k() {{ return {seed} + 99; }} }}\n\
               return k;\n\
             }})();\n\
             const r_let = (function(){{\n\
               let k = {seed} + 2;\n\
               if (true) {{ function k() {{ return {seed} + 99; }} }}\n\
               return k;\n\
             }})();\n\
             const r_strict = (function(){{\n\
               'use strict';\n\
               var k = {seed} + 3;\n\
               var f;\n\
               if (true) {{\n\
                 f = function() {{ return k(); }};\n\
                 function k() {{ return {seed} + 4; }}\n\
               }}\n\
               return k + ':' + f();\n\
             }})();\n\
             const r_switch = (function(){{\n\
               var k = {seed} + 5;\n\
               var f;\n\
               switch (1) {{\n\
                 case 1: f = function() {{ return k(); }}; break;\n\
                 case 2: function k() {{ return {seed} + 6; }}\n\
               }}\n\
               return k + ':' + f();\n\
             }})();\n\
             [r_pmr, r_if_false, r_let, r_strict, r_switch].join('|');"
        );
        let stripped = strip_typescript(&js).expect("strip block funcdecl");
        assert_eq!(stripped, js, "pure JS block funcdecl must stay byte-identical");
        eval_str(&js)
    };

    let r1 = run(a);
    let r2 = run(b);
    let exp = |n: u64| {
        format!(
            "{n}|{}|{}|{}:{}|{}:{}",
            n + 1,
            n + 2,
            n + 3,
            n + 4,
            n + 5,
            n + 6
        )
    };
    assert_eq!(r1, exp(a));
    assert_eq!(r2, exp(b));
    assert_ne!(r1, r2);
}
