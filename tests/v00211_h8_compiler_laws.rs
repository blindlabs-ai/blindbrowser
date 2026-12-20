#![forbid(unsafe_code)]

use blindbrowser::compiler::reg_compiler::measure_compile;
use blindbrowser::compiler::reg_lex::{
    decode_lone_surrogate, encode_lone_surrogate, lex_reg, RegTok, TplPiece, LONE_SURROGATE_BASE,
};
use blindbrowser::reg_bytecode::RegOp;
use blindbrowser::{JsPolicy, JsTrap, RegVm};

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
    vm.eval_ts(src).expect_err("invalid assignment target must fail closed")
}

#[test]
fn law1_super_setter_override_and_data_fallback_counterfactual() {
    let mut rng = 0x7630_3032_3131_0801u64;
    let s1 = (splitmix64(&mut rng) % 900) + 10;
    let s2 = (splitmix64(&mut rng) % 900) + 1010;
    assert_ne!(s1, s2);

    let run = |seed: u64| -> String {
        let js = format!(
            "class Base {{\
                set current(v) {{ this._cur = v + 10; }}\
                get current() {{ return this._cur; }}\
             }}\
             class Sub extends Base {{\
                set current(v) {{ super.current = v; this._tag = 'sub:' + v; }}\
                get current() {{ return super.current; }}\
             }}\
             class PlainBase {{}}\
             class PlainSub extends PlainBase {{\
                set val(v) {{ super.val = v + 1; }}\
                get val() {{ return this.val === undefined ? -1 : 99; }}\
                readOwn() {{ return Object.getOwnPropertyDescriptor(this, 'val').value; }}\
             }}\
             const a = new Sub();\
             const ret1 = (a.current = {seed});\
             const b = new PlainSub();\
             b.val = {seed};\
             [ret1, a.current, a._tag, b.readOwn()].join('|');"
        );
        eval_str(&js)
    };

    let r1 = run(s1);
    let r2 = run(s2);
    assert_eq!(r1, format!("{s1}|{}|sub:{s1}|{}", s1 + 10, s1 + 1));
    assert_eq!(r2, format!("{s2}|{}|sub:{s2}|{}", s2 + 10, s2 + 1));
    assert_ne!(r1, r2);
}

#[test]
fn law2_super_compound_logical_update_and_bracket_counterfactual() {
    let mut rng = 0x7630_3032_3131_0802u64;
    let s1 = (splitmix64(&mut rng) % 500) + 5;
    let s2 = (splitmix64(&mut rng) % 500) + 600;
    assert_ne!(s1, s2);

    let run = |seed: u64| -> String {
        let js = format!(
            "class Base {{\
                constructor() {{ this._n = {seed}; this._q = null; }}\
                get n() {{ return this._n; }}\
                set n(v) {{ this._n = v; }}\
                get q() {{ return this._q; }}\
                set q(v) {{ this._q = v; }}\
                calc(k) {{ return this._n + k; }}\
             }}\
             class Child extends Base {{\
                run() {{\
                    super.n += 3;\
                    const post = super.n++;\
                    const pre = ++super.n;\
                    super.q ??= {seed} * 2;\
                    super['n'] += 4;\
                    const m = super['calc'](1);\
                    return [post, pre, super.n, super.q, m].join(':');\
                }}\
             }}\
             new Child().run();"
        );
        eval_str(&js)
    };

    let r1 = run(s1);
    let r2 = run(s2);
    let exp = |n: u64| format!("{}:{}:{}:{}:{}", n + 3, n + 5, n + 9, n * 2, n + 10);
    assert_eq!(r1, exp(s1));
    assert_eq!(r2, exp(s2));
    assert_ne!(r1, r2);
}

#[test]
fn law3_parenthesized_destructuring_and_for_lhs_targets_counterfactual() {
    let mut rng = 0x7630_3032_3131_0803u64;
    let s1 = (splitmix64(&mut rng) % 400) + 3;
    let s2 = (splitmix64(&mut rng) % 400) + 500;
    assert_ne!(s1, s2);

    let run = |seed: u64| -> String {
        let js = format!(
            "class B {{ set z(v) {{ this._z = v * 2; }} get z() {{ return this._z; }} }}\
             class D extends B {{\
                run() {{\
                    let x = 0, y = 0;\
                    const o = {{ p: 0, q: 0 }};\
                    (x) = {seed};\
                    (o.p) = {seed} + 1;\
                    (o.p)++;\
                    ++(o['q']);\
                    ({{ a: (y), b: o.q, c: super.z }} = {{ a: {seed} + 2, b: {seed} + 3, c: {seed} }});\
                    let last = 0;\
                    const holder = {{}};\
                    for (super.z of [{seed} + 4, {seed} + 5]) {{ last = super.z; }}\
                    for ({{ k: holder.k = 7 }} in {{ a: 1 }}) {{}}\
                    for ((o.p) of [{seed} + 6]) {{}}\
                    return [x, y, o.p, o.q, last, holder.k].join(',');\
                }}\
             }}\
             new D().run();"
        );
        eval_str(&js)
    };

    let r1 = run(s1);
    let r2 = run(s2);
    let exp = |n: u64| format!("{n},{},{},{},{},7", n + 2, n + 6, n + 3, (n + 5) * 2);
    assert_eq!(r1, exp(s1));
    assert_eq!(r2, exp(s2));
    assert_ne!(r1, r2);
}

#[test]
fn law4_invalid_assignment_targets_fail_closed_and_biome_toc_compiles() {
    let invalid_cases = [
        "1 = 2;",
        "(a + b) = 3;",
        "a?.b = 1;",
        "(a?.b) = 1;",
        "a?.b += 1;",
        "a?.b++;",
        "++a?.b;",
        "this = 1;",
        "f() = 1;",
        "class A {} class B extends A { m() { super.m() = 1; } }",
        "class A {} class B extends A { m() { super = 1; } }",
    ];
    for case in invalid_cases {
        let err = eval_err(case);
        assert!(
            matches!(err, JsTrap::ParseError(_)),
            "expected ParseError for `{case}`, got {err:?}"
        );
    }

    let biome_toc = "import{t as e}from\"./starlight-toc.D4UDIxQL.js\";\
        var t=class extends e{set current(e){super.current=e;\
        let t=this.querySelector(`.display-current`);t&&(t.textContent=e.textContent)}\
        constructor(){super();let e=this.querySelector(`details`);if(!e)return;}};\
        customElements.define(`mobile-starlight-toc`,t);";
    let stats = measure_compile(biome_toc, true).expect("biome toc must compile cleanly");
    assert!(stats.protos >= 1 && stats.ops >= 1);
}

#[test]
fn law5_strict_dup_params_and_private_brand_in_counterfactual() {
    let mut rng = 0x7630_3032_3131_0805u64;
    let s1 = (splitmix64(&mut rng) % 400) + 11;
    let s2 = (splitmix64(&mut rng) % 400) + 511;
    assert_ne!(s1, s2);

    let strict_cases = [
        "function bad(a, a) { 'use strict'; return a; }",
        "const f = function(a, a) { 'use strict'; return a; };",
        "function outer() { 'use strict'; function inner(x, x) { return x; } }",
        "'use strict'; function top(x, x) { return x; }",
        "const g = (a, a) => a;",
        "class C { m(a, a) { return a; } }",
        "const o = { m(a, a) { return a; } };",
        "function f(a, { a }) { return a; }",
        "function f(a = 1) { 'use strict'; return a; }",
    ];
    for src in strict_cases {
        let err = eval_err(src);
        assert!(
            matches!(err, JsTrap::ParseError(_)),
            "expected SyntaxError/ParseError for `{src}`, got {err:?}"
        );
    }

    let sloppy_ok = eval_str(&format!(
        "function ok(a, a) {{ return a + {s1}; }} ok(1, 2);"
    ));
    assert_eq!(sloppy_ok, format!("{}", 2 + s1));

    let run_brand = |seed: u64| -> String {
        let js = format!(
            "(() => {{\
                class P {{\
                    #v = {seed};\
                    static #s = {seed} + 5;\
                    static {{ this.init = {seed} * 2; }}\
                    #mul(k) {{ return (this.#v + P.#s) * k; }}\
                    calc(k) {{ return this.#mul(k); }}\
                    static hasV(o) {{ return #v in o; }}\
                }}\
                const p = new P();\
                return [p.calc(2), P.init, P.hasV(p), P.hasV({{}})].join('|');\
            }})()"
        );
        eval_str(&js)
    };
    let b1 = run_brand(s1);
    let b2 = run_brand(s2);
    assert_eq!(b1, format!("{}|{}|true|false", (2 * s1 + 5) * 2, s1 * 2));
    assert_eq!(b2, format!("{}|{}|true|false", (2 * s2 + 5) * 2, s2 * 2));
    assert_ne!(b1, b2);
}

#[test]
fn law6_super_own_desc_ordinary_set_counterfactual() {
    let mut rng = 0x7630_3032_3131_0806u64;
    let s1 = (splitmix64(&mut rng) % 300) + 17;
    let s2 = (splitmix64(&mut rng) % 300) + 417;
    assert_ne!(s1, s2);

    let run = |seed: u64| -> String {
        let js = format!(
            "(() => {{\
                class B {{}}\
                class D extends B {{\
                    f() {{\
                        Object.defineProperty(this, 'x', {{\
                            value: 1, writable: true, enumerable: false, configurable: false\
                        }});\
                        super.x = {seed};\
                        const d = Object.getOwnPropertyDescriptor(this, 'x');\
                        return [this.x, d.enumerable, d.configurable].join('|');\
                    }}\
                }}\
                return new D().f();\
            }})()"
        );
        eval_str(&js)
    };
    let r1 = run(s1);
    let r2 = run(s2);
    assert_eq!(r1, format!("{s1}|false|false"));
    assert_eq!(r2, format!("{s2}|false|false"));
    assert_ne!(r1, r2);
}

#[test]
fn law7_lone_surrogate_plane15_bijection_counterfactual() {
    assert_eq!(LONE_SURROGATE_BASE, 0xF0000);
    let mut rng = 0x7630_3032_3131_0807u64;
    let u1 = 0xD800_u32 + (splitmix64(&mut rng) % 0x400) as u32;
    let mut u2 = 0xDC00_u32 + (splitmix64(&mut rng) % 0x400) as u32;
    if u1 == u2 {
        u2 = 0xDFFF;
    }
    assert_ne!(u1, u2);

    let lex_one = |src: &str| -> String {
        let (toks, _) = lex_reg(src).expect("lex_reg must succeed");
        match toks.first() {
            Some(RegTok::Str(s)) => s.clone(),
            other => panic!("expected RegTok::Str, got {other:?}"),
        }
    };

    let s_fffd = lex_one("'\\uFFFD'");
    let s_fffd_braced = lex_one("'\\u{FFFD}'");
    assert_eq!(s_fffd, "\u{FFFD}");
    assert_eq!(s_fffd_braced, "\u{FFFD}");
    assert_eq!(decode_lone_surrogate('\u{FFFD}'), None);

    let s_d800 = lex_one("'\\uD800'");
    let s_d800_braced = lex_one("'\\u{D800}'");
    assert_ne!(s_d800, s_fffd);
    assert_eq!(s_d800, s_d800_braced);
    assert_eq!(s_d800.chars().next(), Some(char::from_u32(0xF0000).expect("plane15")));
    assert_eq!(decode_lone_surrogate(s_d800.chars().next().expect("ch")), Some(0xD800));

    let s_u1 = lex_one(&format!("'a\\u{:04X}b'", u1));
    let s_u2 = lex_one(&format!("'a\\u{{{:X}}}b'", u2));
    assert_ne!(s_u1, s_u2);
    assert_ne!(s_u1, lex_one("'a\\uFFFDb'"));
    assert_eq!(s_u1.chars().nth(1), Some(encode_lone_surrogate(u1)));
    assert_eq!(decode_lone_surrogate(s_u1.chars().nth(1).expect("u1")), Some(u1 as u16));
    assert_eq!(decode_lone_surrogate(s_u2.chars().nth(1).expect("u2")), Some(u2 as u16));

    let pair_4 = lex_one("'\\uD83D\\uDE00'");
    let pair_braced = lex_one("'\\u{D83D}\\u{DE00}'");
    assert_eq!(pair_4, "\u{1F600}");
    assert_eq!(pair_braced, "\u{1F600}");

    let (tpl_toks, _) = lex_reg(&format!("`x\\u{:04X}y`", u1)).expect("template lex");
    match tpl_toks.first() {
        Some(RegTok::Template(pieces)) => match pieces.first() {
            Some(TplPiece::Lit { cooked, raw }) => {
                assert_eq!(cooked.chars().nth(1), Some(encode_lone_surrogate(u1)));
                assert_eq!(raw, &format!("x\\u{:04X}y", u1));
            }
            other => panic!("expected TplPiece::Lit, got {other:?}"),
        },
        other => panic!("expected RegTok::Template, got {other:?}"),
    }
}

#[test]
fn law8_for_loop_range_sound_licm_and_hot_literal_counterfactual() {
    let mut rng = 0x7630_3032_3131_0808u64;
    let s1 = (splitmix64(&mut rng) % 40) + 10;
    let s2 = (splitmix64(&mut rng) % 40) + 60;
    assert_ne!(s1, s2);

    // (a) Shrinking array `.splice(e, 1); e--` deduplication (mermaid_live normalizeArr pattern)
    let run_dedup = |seed: u64| -> String {
        let js = format!(
            "(() => {{\
                class Pt {{\
                    constructor(v) {{ this.v = v; }}\
                    equals(o) {{ return this.v === o.v; }}\
                }}\
                const a = [\
                    new Pt({seed}), new Pt({seed}), new Pt({seed} + 1),\
                    new Pt({seed} + 1), new Pt({seed} + 1), new Pt({seed} + 2)\
                ];\
                for (let e = 1; e < a.length; e++) {{\
                    a[e - 1].equals(a[e]) && (a.splice(e, 1), e--);\
                }}\
                return a.map(p => p.v).join(',');\
            }})()"
        );
        eval_str(&js)
    };
    let d1 = run_dedup(s1);
    let d2 = run_dedup(s2);
    assert_eq!(d1, format!("{},{},{}", s1, s1 + 1, s1 + 2));
    assert_eq!(d2, format!("{},{},{}", s2, s2 + 1, s2 + 2));
    assert_ne!(d1, d2);

    // (b) Growing BFS queue loop `for (let i = 0; i < q.length; i++) q.push(...)`
    let run_bfs = |seed: u64| -> String {
        let js = format!(
            "(() => {{\
                const q = [{seed}];\
                for (let i = 0; i < q.length; i++) {{\
                    if (q[i] < {seed} + 4) q.push(q[i] + 1);\
                }}\
                return q.join(',');\
            }})()"
        );
        eval_str(&js)
    };
    let b1 = run_bfs(s1);
    let b2 = run_bfs(s2);
    assert_eq!(
        b1,
        format!("{},{},{},{},{}", s1, s1 + 1, s1 + 2, s1 + 3, s1 + 4)
    );
    assert_eq!(
        b2,
        format!("{},{},{},{},{}", s2, s2 + 1, s2 + 2, s2 + 3, s2 + 4)
    );
    assert_ne!(b1, b2);

    // (c) Mutated bound local (`lim = ...` directly and via hoisted closure) + mutated idx
    let mut_res = eval_str(
        "(() => {\
            let lim = 5, c1 = 0;\
            for (let i = 0; i < lim; i++) { c1 += i + 1; if (i === 1) lim = 2; }\
            let lim2 = 6, c2 = 0;\
            for (let i = 0; i < lim2; i++) { c2++; if (i === 1) shrink(); }\
            function shrink() { lim2 = 2; }\
            let c3 = 0, did = false;\
            for (let i = 0; i < 4; i++) {\
                c3++;\
                if (i === 1 && !did) { did = true; i = 2147483647; }\
            }\
            return [c1, c2, c3].join('|');\
        })()",
    );
    assert_eq!(mut_res, "3|2|2");

    // (d) Hot literal & provably-invariant const-local loops still emit ForLoopRange cleanly
    let mut vm = RegVm::new(JsPolicy::default());
    let hot = vm
        .eval_ts(
            "function hotLit() { let s = 0; for (let i = 0; i < 100; i++) { s += i; } return s; }\
             function hotConst() { const n = 100; let s = 0; for (let i = 0; i < n; i++) { s += i; } return s; }\
             hotLit() + '|' + hotConst();",
        )
        .expect("hot loops");
    assert_eq!(vm.format_word(hot), "4950|4950");
    let lit_has_range = vm.protos.iter().any(|p| {
        p.code.ops.iter().any(|op| op.op_u8() == RegOp::ForLoopRange as u8)
    });
    assert!(lit_has_range, "literal and const-local loops must still emit ForLoopRange");
    let range_proto_count = vm
        .protos
        .iter()
        .filter(|p| p.code.ops.iter().any(|op| op.op_u8() == RegOp::ForLoopRange as u8))
        .count();
    assert_eq!(
        range_proto_count, 2,
        "both hotLit() and hotConst() must emit ForLoopRange"
    );

    // Counterfactual: non-invariant `.length` loop must NOT emit ForLoopRange
    let mut vm_dyn = RegVm::new(JsPolicy::default());
    let dyn_w = vm_dyn
        .eval_ts("function f(a) { for (let i = 0; i < a.length; i++) { if (i === 1) a.pop(); } return a.length; } f([1, 2, 3]);")
        .expect("dyn loop");
    assert_eq!(vm_dyn.format_word(dyn_w), "2");
    assert!(
        !vm_dyn
            .protos
            .iter()
            .any(|p| p.code.ops.iter().any(|op| op.op_u8() == RegOp::ForLoopRange as u8)),
        ".length bound must never emit ForLoopRange"
    );
}

#[test]
fn law9_template_context_threading_yield_strict_depth_counterfactual() {
    let mut rng = 0x7630_3032_3131_0809u64;
    let s1 = (splitmix64(&mut rng) % 400) + 10;
    let s2 = (splitmix64(&mut rng) % 400) + 500;
    assert_ne!(s1, s2);

    let run_gen = |seed: u64| -> String {
        let js = format!(
            "(() => {{\
                function evalToken(g, e) {{ return g + e; }}\
                function tag(ss, ...vs) {{ return ss.raw.join(':') + '|' + vs.join(','); }}\
                function* gen(x) {{\
                    const a = `cycle:${{yield evalToken(x, 1)}}:`;\
                    const b = tag`p:${{yield evalToken(x, 2)}}:q`;\
                    const c = `o:${{`i:${{yield evalToken(x, 3)}}`}}:z`;\
                    let u = 0, v = 0, w = 0, y = 0;\
                    [u, v] = [x, x + 1];\
                    const d = `${{([w, y] = [u + 2, v + 3], w + y)}}`;\
                    [u, v] = [x + 10, x + 20];\
                    return [a, b, c, d, u, v, w, y].join('#');\
                }}\
                const it = gen({seed});\
                const y1 = it.next().value;\
                const y2 = it.next(y1 + 5).value;\
                const y3 = it.next(y2 + 6).value;\
                const fin = it.next(y3 + 7);\
                return [y1, y2, y3, fin.value, fin.done].join('/');\
            }})()"
        );
        eval_str(&js)
    };

    let r1 = run_gen(s1);
    let r2 = run_gen(s2);
    let expected = |s: u64| -> String {
        let y1 = s + 1;
        let y2 = s + 2;
        let y3 = s + 3;
        let d = (s + 2) + (s + 4);
        format!(
            "{y1}/{y2}/{y3}/cycle:{}:#p:::q|{}#o:i:{}:z#{}#{}#{}#{}#{}/true",
            y1 + 5,
            y2 + 6,
            y3 + 7,
            d,
            s + 10,
            s + 20,
            s + 2,
            s + 4
        )
    };
    assert_eq!(r1, expected(s1));
    assert_eq!(r2, expected(s2));
    assert_ne!(r1, r2);

    // Async/await inside regular and tagged template literals
    let run_async = |seed: u64| -> String {
        let mut vm = RegVm::new(JsPolicy::default());
        let js = format!(
            "async function runA() {{\
                function tag(ss, ...vs) {{ return ss.raw.join(':') + '|' + vs.join(','); }}\
                const a = `a:${{await Promise.resolve({seed} + 3)}}:b`;\
                const b = tag`x:${{await Promise.resolve({seed} + 9)}}:y`;\
                return a + '#' + b;\
            }}\
            runA().then((v) => {{ globalThis.__out = v; }});"
        );
        let _ = vm.eval_ts(&js).expect("async template eval_ts");
        let out = vm.eval_ts("globalThis.__out").expect("read __out");
        vm.format_word(out)
    };
    let a1 = run_async(s1);
    let a2 = run_async(s2);
    assert_eq!(a1, format!("a:{}:b#x:::y|{}", s1 + 3, s1 + 9));
    assert_eq!(a2, format!("a:{}:b#x:::y|{}", s2 + 3, s2 + 9));
    assert_ne!(a1, a2);

    // Strict mode context must propagate into ${...} (counterfactual vs sloppy mode)
    let strict_err = eval_err("'use strict'; `${function(a, a) { return a; }}`;");
    assert!(matches!(strict_err, JsTrap::ParseError(_)), "expected ParseError, got {strict_err:?}");
    let sloppy_ok = eval_str(&format!("`${{(function(a, a) {{ return a; }})({s1}, {s2})}}`;"));
    assert_eq!(sloppy_ok, format!("{s2}"));

    // Adversarial deeply nested template literal must fail closed at MAX_PARSE_DEPTH without stack overflow
    let mut deep = format!("{s1}");
    for _ in 0..600 {
        deep = format!("`${{{deep}}}`");
    }
    let deep_err = eval_err(&deep);
    assert!(matches!(deep_err, JsTrap::ParseError(_)), "expected depth ParseError, got {deep_err:?}");
}

#[test]
fn law10_linear_prescan_deep_nested_non_destr_non_arrow_under_50ms() {
    let mut rng = 0x7630_3032_3131_0810u64;
    let s1 = (splitmix64(&mut rng) % 400) + 11;
    let s2 = (splitmix64(&mut rng) % 400) + 511;
    assert_ne!(s1, s2);

    let wrap_parens = |depth: usize, inner: &str| -> String {
        format!("{}{inner}{}", "(".repeat(depth), ")".repeat(depth))
    };
    let wrap_arrays = |depth: usize, inner: &str| -> String {
        let mut s = format!("{}{inner}{}", "[".repeat(depth), "]".repeat(depth));
        for _ in 0..depth {
            s.push_str("[0]");
        }
        s
    };
    let wrap_objects = |depth: usize, inner: &str| -> String {
        let mut s = inner.to_string();
        let mut tail = String::new();
        for _ in 0..depth {
            s = format!("{{k:{s}}}");
            tail.push_str(".k");
        }
        format!("({s}){tail}")
    };

    for depth in [28usize, 200usize] {
        let run = |seed: u64| -> (String, u128) {
            let p_expr = wrap_parens(depth, &format!("{seed} + 1"));
            let a_expr = wrap_arrays(depth, &format!("{seed} + 2"));
            let o_expr = wrap_objects(depth, &format!("{seed} + 3"));
            let t_expr = format!("false ? 0 : {p_expr}");
            let js = format!(
                "(() => {{\
                    const asyncFn = (v) => v + 4;\
                    const a = {p_expr};\
                    const b = {a_expr};\
                    const c = {o_expr};\
                    const d = asyncFn({t_expr});\
                    return [a, b, c, d].join('|');\
                }})();"
            );
            std::thread::Builder::new()
                .stack_size(8 * 1024 * 1024)
                .spawn(move || {
                    let t0 = std::time::Instant::now();
                    let res = eval_str(&js);
                    let ms = t0.elapsed().as_millis();
                    (res, ms)
                })
                .expect("spawn prescan stack")
                .join()
                .expect("join prescan thread")
        };
        let (r1, ms1) = run(s1);
        let (r2, ms2) = run(s2);
        assert!(ms1 < 50, "depth-{depth} prescan exceeded 50 ms budget: {ms1} ms");
        assert!(ms2 < 50, "depth-{depth} prescan exceeded 50 ms budget: {ms2} ms");
        assert_eq!(r1, format!("{}|{}|{}|{}", s1 + 1, s1 + 2, s1 + 3, s1 + 5));
        assert_eq!(r2, format!("{}|{}|{}|{}", s2 + 1, s2 + 2, s2 + 3, s2 + 5));
        assert_ne!(r1, r2);
    }

    // Counterfactual: genuine arrow & destructuring assignment remain intact
    let valid_1 = eval_str(&format!(
        "(() => {{ const fn1 = ((x) => x + {s1}); let u = 0, v = 0, w = 0;\
         [u, v] = [{s1}, {s2}]; ({{ w }} = {{ w: {s1} + 7 }});\
         return [fn1(2), u, v, w].join('|'); }})()"
    ));
    let valid_2 = eval_str(&format!(
        "(() => {{ const fn1 = ((x) => x + {s2}); let u = 0, v = 0, w = 0;\
         [u, v] = [{s2}, {s1}]; ({{ w }} = {{ w: {s2} + 7 }});\
         return [fn1(2), u, v, w].join('|'); }})()"
    ));
    assert_eq!(valid_1, format!("{}|{s1}|{s2}|{}", s1 + 2, s1 + 7));
    assert_eq!(valid_2, format!("{}|{s2}|{s1}|{}", s2 + 2, s2 + 7));
    assert_ne!(valid_1, valid_2);
}

#[test]
fn law11_ecma262_in_reset_basis_inside_for_init_counterfactual() {
    let mut rng = 0x7630_3032_3131_0811u64;
    let s1 = (splitmix64(&mut rng) % 300) + 13;
    let s2 = (splitmix64(&mut rng) % 300) + 413;
    assert_ne!(s1, s2);

    let run = |seed: u64, has_key: bool| -> String {
        let obj_lit = if has_key {
            format!("{{ k_{seed}: {seed} }}")
        } else {
            "{ other: 1 }".to_string()
        };
        let js = format!(
            "(() => {{\
                const k = 'k_{seed}';\
                const o = {obj_lit};\
                let r_fn = 0, r_arr1 = 0, r_arr2 = 0, r_cls1 = 0, r_cls2 = 0;\
                for (function() {{ if (k in o) r_fn = {seed}; else r_fn = -1; }}(); false;) {{}}\
                for (let f = (x = (k in o) ? {seed} + 1 : -2) => x; false;) {{ r_arr1 = 99; }}\
                for (let g = ((x = k in o ? {seed} + 2 : -3) => x)(); false;) {{}}\
                for ((x = k in o ? {seed} + 3 : -4) => (r_arr2 += x); false;) {{}}\
                for (let C = class {{ x = k in o ? {seed} + 4 : -5; static {{ r_cls1 = (k in o) ? 1 : 0; }} }}; false;) {{}}\
                for (r_cls2 = new (class {{ x = k in o ? {seed} + 5 : -6; static {{ if (k in o) r_arr1 += 10; else r_arr1 += 20; }} }})().x; false;) {{}}\
                let f_val = 0;\
                for (r_arr2 = ((x = k in o ? {seed} + 6 : -7) => x)(); false;) {{}}\
                for (f_val = function() {{ return (k in o) ? {seed} + 7 : -8; }}(); false;) {{}}\
                return [r_fn, r_arr1, r_arr2, r_cls2, f_val].join('|');\
            }})()"
        );
        eval_str(&js)
    };

    let t1 = run(s1, true);
    let f1 = run(s1, false);
    let t2 = run(s2, true);
    let f2 = run(s2, false);
    assert_eq!(t1, format!("{s1}|10|{}|{}|{}", s1 + 6, s1 + 5, s1 + 7));
    assert_eq!(f1, "-1|20|-7|-6|-8");
    assert_eq!(t2, format!("{s2}|10|{}|{}|{}", s2 + 6, s2 + 5, s2 + 7));
    assert_eq!(f2, "-1|20|-7|-6|-8");
    assert_ne!(t1, f1);
    assert_ne!(t1, t2);
}

#[test]
fn law12_rest_param_array_prototype_slice_commutativity_counterfactual() {
    let mut rng = 0x7630_3032_3131_0812u64;
    let s1 = (splitmix64(&mut rng) % 300) + 17;
    let s2 = (splitmix64(&mut rng) % 300) + 417;
    assert_ne!(s1, s2);

    let run = |a: u64, b: u64| -> String {
        let js = format!(
            "(() => {{\
                function fnRest(x, ...rest) {{\
                    return [Array.isArray(rest), rest.length, x, rest.join(',')].join(':');\
                }}\
                const arrowRest = (x, ...rest) => [Array.isArray(rest), rest.length, x, rest.join(',')].join(':');\
                function destrRest(x, ...[p, q = {a}]) {{\
                    return [x, p, q].join(':');\
                }}\
                const obj = {{ m(x, ...r) {{ return Array.isArray(r) + ':' + r.length + ':' + (x + (r[0] || 0)); }} }};\
                return [\
                    fnRest({a}),\
                    fnRest({a}, {b}, {a} + {b}),\
                    arrowRest({a}, {b}),\
                    destrRest({a}, {b}),\
                    obj.m({a}, {b})\
                ].join('|');\
            }})()"
        );
        eval_str(&js)
    };

    let r1 = run(s1, s2);
    let r2 = run(s2, s1);
    assert_eq!(
        r1,
        format!(
            "true:0:{s1}:|true:2:{s1}:{s2},{}|true:1:{s1}:{s2}|{s1}:{s2}:{s1}|true:1:{}",
            s1 + s2,
            s1 + s2
        )
    );
    assert_eq!(
        r2,
        format!(
            "true:0:{s2}:|true:2:{s2}:{s1},{}|true:1:{s2}:{s1}|{s2}:{s1}:{s2}|true:1:{}",
            s2 + s1,
            s2 + s1
        )
    );
    assert_ne!(r1, r2);
}
