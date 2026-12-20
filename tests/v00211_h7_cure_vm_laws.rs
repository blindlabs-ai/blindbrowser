use blindbrowser::{parse_html5, JsPolicy, JsTrap, JsWord, RegVm};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn new_vm() -> RegVm {
    let mut vm = RegVm::new(JsPolicy {
        max_fuel: 500_000,
        max_heap_objects: 64_000,
        ..JsPolicy::default()
    });
    vm.install_web_apis();
    vm
}

#[test]
fn unicode_id_continue_combining_marks_counterfactual() {
    let mut rng = 0x5630_3032_3131_0001u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 17;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 80_017;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "const g = {seed};\n\
             const tbl = {{\n\
                 \u{0B87}\u{0BA8}\u{0BCD}\u{0BA4}\u{0BBF}\u{0BAF}\u{0BBE}: g,\n\
                 \u{0C2D}\u{0C3E}\u{0C30}\u{0C24}\u{0C4D}: g + 1,\n\
                 \u{092D}\u{093E}\u{0930}\u{0924}: g + 2,\n\
                 \u{0E44}\u{0E17}\u{0E22}\u{0E4C}: g + 3,\n\
                 id\u{203F}pc: g + 4\n\
             }};\n\
             const \u{0B87}\u{0BA8}\u{0BCD}\u{0BA4}\u{0BBF}\u{0BAF}\u{0BBE} = \
              tbl[\"\u{0B87}\u{0BA8}\u{0BCD}\u{0BA4}\u{0BBF}\u{0BAF}\u{0BBE}\"];\n\
             [\u{0B87}\u{0BA8}\u{0BCD}\u{0BA4}\u{0BBF}\u{0BAF}\u{0BBE}, \
              tbl[\"\u{0C2D}\u{0C3E}\u{0C30}\u{0C24}\u{0C4D}\"], \
              tbl[\"\u{092D}\u{093E}\u{0930}\u{0924}\"], \
              tbl[\"\u{0E44}\u{0E17}\u{0E22}\u{0E4C}\"], \
              tbl.id\u{203F}pc].join(\"|\");"
        );
        let out = vm.eval_ts(&src).expect("unicode ID_Continue combining marks");
        assert!(matches!(
            vm.eval_ts("const \\u0BCDbad = 1;"),
            Err(JsTrap::ParseError(_))
        ));
        vm.format_word(out)
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    assert_eq!(r1, format!("{x1}|{}|{}|{}|{}", x1 + 1, x1 + 2, x1 + 3, x1 + 4));
    assert_eq!(r2, format!("{x2}|{}|{}|{}|{}", x2 + 1, x2 + 2, x2 + 3, x2 + 4));
    assert_ne!(r1, r2);
}

#[test]
fn current_script_node_seam_counterfactual() {
    let mut rng = 0x5630_3032_3131_0002u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 23;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 90_023;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let html = format!(
            "<!doctype html><html><head>\
             <script src=\"/a.js\"></script>\
             <script src=\"/b.js\" data-project-id=\"proj-{seed}\"></script>\
             </head><body></body></html>"
        );
        let mut doc = parse_html5(&html);
        let scripts = doc.query_selector_all("script");
        assert_eq!(scripts.len(), 2);

        let mut vm = new_vm();
        let w_default = vm
            .eval_ts_with_doc(
                "document.currentScript \
                 ? document.currentScript.getAttribute('data-project-id') : 'none'",
                Some(&mut doc),
            )
            .expect("default currentScript");
        vm.set_current_script_node(Some(scripts[1]));
        let w_second = vm
            .eval_ts_with_doc(
                "document.currentScript \
                 ? document.currentScript.getAttribute('data-project-id') : 'none'",
                Some(&mut doc),
            )
            .expect("targeted currentScript");
        vm.set_current_script_node(None);
        let w_reset = vm
            .eval_ts_with_doc(
                "document.currentScript ? document.currentScript.getAttribute('src') : 'none'",
                Some(&mut doc),
            )
            .expect("reset currentScript");
        let _ = JsWord::UNDEFINED;
        format!(
            "{}|{}|{}",
            vm.format_word(w_default),
            vm.format_word(w_second),
            vm.format_word(w_reset)
        )
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    assert_eq!(r1, format!("null|proj-{x1}|/a.js"));
    assert_eq!(r2, format!("null|proj-{x2}|/a.js"));
    assert_ne!(r1, r2);
}

#[test]
fn class_static_field_binding_order_counterfactual() {
    let mut rng = 0x5630_3032_3131_0003u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 31;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 70_031;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "class TopCls {{\n\
                 _name;\n\
                 constructor(t = \"root-{seed}\") {{ this._name = t; }}\n\
                 static ROOT = new TopCls();\n\
                 static SUB = new TopCls(\"sub-{seed}\");\n\
             }}\n\
             function makeScoped() {{\n\
                 const k = \"k_{seed}\";\n\
                 class ScopedCls {{\n\
                     val;\n\
                     constructor(v) {{ this.val = v; }}\n\
                     [k]() {{ return {seed} + 1; }}\n\
                     static INST = new ScopedCls({seed} + 2);\n\
                     static MTH = new ScopedCls(0)[k]();\n\
                 }}\n\
                 return ScopedCls;\n\
             }}\n\
             const ExprCls = class InnerName {{\n\
                 static SELF = new InnerName();\n\
                 static BLOCK_VAL;\n\
                 static {{ InnerName.BLOCK_VAL = {seed} + 3; }}\n\
                 getId() {{ return {seed} + 4; }}\n\
             }};\n\
             const S = makeScoped();\n\
             [TopCls.ROOT._name, TopCls.SUB._name, S.INST.val, S.MTH,\n\
              ExprCls.SELF.getId(), ExprCls.BLOCK_VAL].join(\"|\");"
        );
        let out = vm.eval_ts(&src).expect("class static field binding order");
        vm.format_word(out)
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    let exp = |s: u64| {
        format!(
            "root-{s}|sub-{s}|{}|{}|{}|{}",
            s + 2, s + 1, s + 4, s + 3
        )
    };
    assert_eq!(r1, exp(x1));
    assert_eq!(r2, exp(x2));
    assert_ne!(r1, r2);
}

#[test]
fn array_holes_sparse_devalue_and_webpack_counterfactual() {
    let mut rng = 0x5630_3032_3131_0004u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 41;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 60_041;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "const a = Array(5);\n\
             const h0 = (0 in a);\n\
             const o0 = Object.hasOwn(a, 0);\n\
             const k0 = Object.keys(a).length;\n\
             a[3] = {seed};\n\
             const h3 = (3 in a);\n\
             const e = {{ 0: () => {seed}, 1: () => {seed} + 1 }};\n\
             const chunk = [, , , , () => {seed} + 4];\n\
             for (const f in chunk) {{\n\
                 if (Object.prototype.hasOwnProperty.call(chunk, f)) {{ e[f] = chunk[f]; }}\n\
             }}\n\
             const visited = [];\n\
             chunk.forEach((v, i) => visited.push(i + ':' + v()));\n\
             const mapped = chunk.map(v => v());\n\
             const mh0 = (0 in mapped);\n\
             const mh4 = (4 in mapped);\n\
             delete mapped[4];\n\
             const d4 = (4 in mapped);\n\
             [h0, o0, k0, h3, e[0](), e[1](), e[4](), visited.join(','), mh0, mh4, d4].join('|');"
        );
        let out = vm.eval_ts(&src).expect("array_holes sparse semantics");
        vm.format_word(out)
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    let exp = |s: u64| {
        format!("false|false|0|true|{s}|{}|{}|4:{}|false|true|false", s + 1, s + 4, s + 4)
    };
    assert_eq!(r1, exp(x1));
    assert_eq!(r2, exp(x2));
    assert_ne!(r1, r2);
}

#[test]
fn lexical_extends_and_depth10_counterfactual() {
    let mut rng = 0x5630_3032_3131_0005u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 53;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 50_053;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "function makeSub(delta) {{\n\
                 class LocalBase {{ constructor(v) {{ this.v = v + delta; }} }}\n\
                 class LocalSub extends LocalBase {{\n\
                     constructor(v) {{ super(v); this.v += 1; }}\n\
                 }}\n\
                 const ExprSub = class extends (() => LocalSub)() {{\n\
                     constructor(v) {{ super(v); }}\n\
                 }};\n\
                 return new ExprSub({seed}).v;\n\
             }}\n\
             class C0 {{ constructor(x) {{ this.x = x; }} }}\n\
             class C1 extends C0 {{ constructor(x) {{ super(x + 1); }} }}\n\
             class C2 extends C1 {{ constructor(x) {{ super(x + 1); }} }}\n\
             class C3 extends C2 {{ constructor(x) {{ super(x + 1); }} }}\n\
             class C4 extends C3 {{ constructor(x) {{ super(x + 1); }} }}\n\
             class C5 extends C4 {{ constructor(x) {{ super(x + 1); }} }}\n\
             class C6 extends C5 {{ constructor(x) {{ super(x + 1); }} }}\n\
             class C7 extends C6 {{ constructor(x) {{ super(x + 1); }} }}\n\
             class C8 extends C7 {{ constructor(x) {{ super(x + 1); }} }}\n\
             class C9 extends C8 {{ constructor(x) {{ super(x + 1); }} }}\n\
             class C10 extends C9 {{ constructor(x) {{ super(x + 1); }} }}\n\
             [makeSub(10), new C10({seed}).x].join('|');"
        );
        let out = vm.eval_ts(&src).expect("lexical and depth-10 extends");
        vm.format_word(out)
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    assert_eq!(r1, format!("{}|{}", x1 + 11, x1 + 10));
    assert_eq!(r2, format!("{}|{}", x2 + 11, x2 + 10));
    assert_ne!(r1, r2);
}

#[test]
fn iterator_close_for_of_and_array_from_counterfactual() {
    let mut rng = 0x5630_3032_3131_0006u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 61;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 40_061;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "let closed = 0;\n\
             function mkIter(throwOnReturn) {{\n\
                 let i = 0;\n\
                 return {{\n\
                     [Symbol.iterator]() {{ return this; }},\n\
                     next() {{ return i < 3 ? {{ value: {seed} + i++, done: false }} : {{ done: true }}; }},\n\
                     return() {{ closed++; if (throwOnReturn) throw new Error('ret'); return {{ done: true }}; }}\n\
                 }};\n\
             }}\n\
             for (const v of mkIter(false)) {{ if (v === {seed}) break; }}\n\
             const c1 = closed;\n\
             for (const v of mkIter(false)) {{ void v; }}\n\
             const c2 = closed;\n\
             let caught = '';\n\
             try {{ for (const v of mkIter(true)) {{ throw new Error('body-' + v); }} }} catch (e) {{ caught = e.message; }}\n\
             const c3 = closed;\n\
             let caughtFrom = '';\n\
             try {{ Array.from(mkIter(false), v => {{ if (v === {seed} + 1) throw new Error('map-' + v); return v; }}); }} catch (e) {{ caughtFrom = e.message; }}\n\
             const c4 = closed;\n\
             [c1, c2, c3, caught, c4, caughtFrom].join('|');"
        );
        let out = vm.eval_ts(&src).expect("IteratorClose");
        vm.format_word(out)
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    assert_eq!(r1, format!("1|1|2|body-{x1}|3|map-{}", x1 + 1));
    assert_eq!(r2, format!("1|1|2|body-{x2}|3|map-{}", x2 + 1));
    assert_ne!(r1, r2);
}

#[test]
fn regex_unicode_property_escape_counterfactual() {
    let mut rng = 0x5630_3032_3131_0007u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 71;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 30_071;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "const a = /^\\p{{L}}+$/u.test('caf\\u00e9');\n\
             const b = /^\\p{{L}}+$/u.test('\\u6f22\\u5b57');\n\
             const c = /\\p{{L}}/u.test('{seed}');\n\
             const d = /^\\P{{L}}+$/u.test('{seed}');\n\
             const e = /^[\\p{{L}}\\p{{Nd}}]+$/u.test('k{seed}');\n\
             [a, b, c, d, e, '{seed}'].join('|');"
        );
        let out = vm.eval_ts(&src).expect("unicode property escapes");
        vm.format_word(out)
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    assert_eq!(r1, format!("true|true|false|true|true|{x1}"));
    assert_eq!(r2, format!("true|true|false|true|true|{x2}"));
    assert_ne!(r1, r2);
}

#[test]
fn primordial_capability_lattice_counterfactual() {
    let mut rng = 0x5630_3032_3131_0008u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 83;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 20_083;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "class Foo {{ m() {{ return {seed}; }} }}\n\
             const protoOk = (new Foo()).__proto__ === Foo.prototype;\n\
             const parsed = JSON.parse('{{\"__proto__\":{{\"polluted\":{seed}}}}}');\n\
             const jsonOk = parsed['__proto__'].polluted === {seed} \
                 && !('polluted' in Object.prototype);\n\
             [protoOk, jsonOk, {seed}].join('|');"
        );
        let out = vm.eval_ts(&src).expect("primordial lattice");
        assert!(matches!(
            vm.eval_ts("Array.prototype.push = 1;"),
            Err(JsTrap::PrototypePollutionBlocked)
        ));
        assert!(matches!(
            vm.eval_ts("(function() { 'use strict'; Array.prototype.push = 1; })();"),
            Err(JsTrap::PrototypePollutionBlocked)
        ));
        assert!(matches!(
            vm.eval_ts(&format!("(new Foo()).__proto__.__proto__.pwn_{seed} = 1;")),
            Err(JsTrap::PrototypePollutionBlocked)
        ));
        assert!(matches!(
            vm.eval_ts(&format!("Array.prototype.pwn_{seed} = 1;")),
            Err(JsTrap::PrototypePollutionBlocked)
        ));
        vm.format_word(out)
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    assert_eq!(r1, format!("true|true|{x1}"));
    assert_eq!(r2, format!("true|true|{x2}"));
    assert_ne!(r1, r2);
}

#[test]
fn host_callable_prototype_and_computed_proto_counterfactual() {
    let mut rng = 0x5630_3032_3131_0009u64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 101;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 30_101;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "setTimeout.prototype = setTimeout.prototype || {{}};\n\
             setTimeout.prototype.tag = 'st_{seed}';\n\
             const wrapFn = document.addEventListener;\n\
             wrapFn.prototype = wrapFn.prototype || {{}};\n\
             wrapFn.prototype.tag = 'fn_{seed}';\n\
             const k = '__proto__';\n\
             const lit = {{ [k]: {seed}, ok: true }};\n\
             const defObj = {{}};\n\
             Object.defineProperty(defObj, '__proto__', {{\n\
                 value: {seed} + 1, writable: true, enumerable: true, configurable: true\n\
             }});\n\
             const errProtoLit = {{ __proto__: Error.prototype, code: {seed} }};\n\
             [\n\
                 setTimeout.prototype.tag,\n\
                 wrapFn.prototype.tag,\n\
                 Object.hasOwn(lit, '__proto__'),\n\
                 lit['__proto__'],\n\
                 Object.getPrototypeOf(lit) === Object.prototype,\n\
                 Object.hasOwn(defObj, '__proto__'),\n\
                 defObj['__proto__'],\n\
                 errProtoLit instanceof Error,\n\
                 errProtoLit.code\n\
             ].join('|');"
        );
        let out = vm.eval_ts(&src).expect("host callable + computed proto");
        for atk in [
            format!("setTimeout.__proto__ = {{ pwn: {seed} }};"),
            "setTimeout.constructor = 1;".to_string(),
            format!("document.addEventListener.__proto__ = {{ pwn: {seed} }};"),
            "document.addEventListener.constructor = 1;".to_string(),
            format!("Object.prototype.pwn_{seed} = {seed};"),
            format!("Array.prototype.pwn_{seed} = {seed};"),
            format!("Object.defineProperty(String.prototype, 'toHex', {{ value: () => '{seed}' }});"),
            "'constructor' in window;".to_string(),
            "const o = {}; o.__proto__ = 1;".to_string(),
            "Object.setPrototypeOf(Object.prototype, {});".to_string(),
        ] {
            assert!(
                matches!(vm.eval_ts(&atk), Err(JsTrap::PrototypePollutionBlocked)),
                "expected PrototypePollutionBlocked for `{atk}`"
            );
        }
        vm.format_word(out)
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    assert_eq!(r1, format!("st_{x1}|fn_{x1}|true|{x1}|true|true|{}|true|{x1}", x1 + 1));
    assert_eq!(r2, format!("st_{x2}|fn_{x2}|true|{x2}|true|true|{}|true|{x2}", x2 + 1));
    assert_ne!(r1, r2);
}

#[test]
fn iterator_protocol_array_destructuring_counterfactual() {
    let mut rng = 0x5630_3032_3131_000Au64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 211;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 40_211;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "let closed = 0;\n\
             function mkIter() {{\n\
                 let i = 0;\n\
                 return {{\n\
                     [Symbol.iterator]() {{ return this; }},\n\
                     next() {{ return i < 3 ? {{ value: {seed} + i++, done: false }} : {{ done: true }}; }},\n\
                     return() {{ closed++; return {{ done: true }}; }}\n\
                 }};\n\
             }}\n\
             const [a, b] = mkIter();\n\
             const afterClose = closed;\n\
             const [x, , y = {seed} + 9, ...rest] = (function*() {{ yield {seed} + 3; yield {seed} + 4; yield undefined; yield {seed} + 5; }})();\n\
             let p = {seed}, q = {seed} + 1;\n\
             [p, q] = [q, p];\n\
             let notIterThrew = false;\n\
             try {{ const [z] = null; }} catch (e) {{ notIterThrew = true; }}\n\
             [a, b, afterClose, x, y, rest.join(','), p, q, notIterThrew].join('|');"
        );
        let out = vm.eval_ts(&src).expect("iterator array destructuring");
        vm.format_word(out)
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    assert_eq!(
        r1,
        format!("{x1}|{}|1|{}|{}|{}|{}|{x1}|true", x1 + 1, x1 + 3, x1 + 9, x1 + 5, x1 + 1)
    );
    assert_eq!(
        r2,
        format!("{x2}|{}|1|{}|{}|{}|{}|{x2}|true", x2 + 1, x2 + 3, x2 + 9, x2 + 5, x2 + 1)
    );
    assert_ne!(r1, r2);
}

#[test]
fn generator_return_try_finally_unwind_counterfactual() {
    let mut rng = 0x5630_3032_3131_000Bu64;
    let d1 = (splitmix64(&mut rng) & 0x3FFF) + 11;
    let d2 = (splitmix64(&mut rng) & 0x3FFF) + 20_011;
    assert_ne!(d1, d2);

    let run_case = |delta: u64| -> (u64, u64, String) {
        let mut vm = new_vm();
        let src = format!(
            "let closed = 0;\n\
             function* gen() {{\n\
                 try {{ for (let i = 0; i < 4; i++) yield 15 + i; }}\n\
                 finally {{ closed += {delta}; }}\n\
             }}\n\
             const [a, b] = gen();\n\
             const c1 = closed;\n\
             for (const x of gen()) {{ if (x === 15) break; }}\n\
             const c2 = closed;\n\
             let log = [];\n\
             function* nested() {{\n\
                 try {{\n\
                     try {{ yield 1; yield 2; }}\n\
                     catch (e) {{ log.push('catch'); }}\n\
                     finally {{ log.push('inner'); }}\n\
                 }} finally {{ log.push('outer'); }}\n\
             }}\n\
             const g = nested();\n\
             const s1 = g.next();\n\
             const s2 = g.return({delta} + 7);\n\
             const s3 = g.next();\n\
             function* yieldFin() {{\n\
                 try {{ yield 1; }} finally {{ yield 2; closed += {delta}; }}\n\
             }}\n\
             const yf = yieldFin();\n\
             const y1 = yf.next();\n\
             const y2 = yf.return({delta} + 99);\n\
             const y3 = yf.next();\n\
             const c3 = closed;\n\
             [a, b, c1, c2, log.join(','), s1.value, s1.done, s2.value, s2.done, s3.done,\n\
              y1.value, y2.value, y2.done, y3.value, y3.done, c3].join('|');"
        );
        let out = vm.eval_ts(&src).expect("generator return try/finally");
        let closed1 = vm.eval_ts("c1").expect("c1").as_int().unwrap_or(0) as u64;
        let closed2 = vm.eval_ts("c2").expect("c2").as_int().unwrap_or(0) as u64;
        (closed1, closed2, vm.format_word(out))
    };

    let (c1_a, c2_a, r1) = run_case(d1);
    let (c1_b, c2_b, r2) = run_case(d2);
    assert_eq!(c1_a, d1);
    assert_eq!(c2_a, d1 * 2);
    assert_ne!(c1_a, c1_b);
    assert_ne!(c2_a, c2_b);
    assert_eq!(
        r1,
        format!(
            "15|16|{d1}|{}|inner,outer|1|false|{}|true|true|1|2|false|{}|true|{}",
            d1 * 2, d1 + 7, d1 + 99, d1 * 3
        )
    );
    assert_eq!(
        r2,
        format!(
            "15|16|{d2}|{}|inner,outer|1|false|{}|true|true|1|2|false|{}|true|{}",
            d2 * 2, d2 + 7, d2 + 99, d2 * 3
        )
    );
    assert_ne!(r1, r2);
}

#[test]
fn for_in_lexical_per_iteration_closure_counterfactual() {
    let mut rng = 0x5630_3032_3131_000Cu64;
    let x1 = (splitmix64(&mut rng) & 0xFFFF) + 313;
    let x2 = (splitmix64(&mut rng) & 0xFFFF) + 50_313;
    assert_ne!(x1, x2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "function buildRoute(src) {{\n\
                 const dst = {{}};\n\
                 for (let k in src) {{\n\
                     Object.defineProperty(dst, k, {{ get: () => src[k], enumerable: true }});\n\
                 }}\n\
                 return dst;\n\
             }}\n\
             const route = buildRoute({{ path: '/p/{seed}', name: 'n_{seed}', redirectedFrom: undefined }});\n\
             const topFns = [];\n\
             for (let tk in {{ a: 1, b: 2, c: 3 }}) {{ topFns.push(() => tk + ':{seed}'); }}\n\
             const varFns = [];\n\
             for (var vk in {{ a: 1, b: 2 }}) {{ varFns.push(() => vk); }}\n\
             [route.path, route.name, String(route.redirectedFrom),\n\
              topFns.map(f => f()).join(','), varFns.map(f => f()).join(',')].join('|');"
        );
        let out = vm.eval_ts(&src).expect("for..in lexical closure");
        vm.format_word(out)
    };

    let r1 = run_case(x1);
    let r2 = run_case(x2);
    assert_eq!(r1, format!("/p/{x1}|n_{x1}|undefined|a:{x1},b:{x1},c:{x1}|b,b"));
    assert_eq!(r2, format!("/p/{x2}|n_{x2}|undefined|a:{x2},b:{x2},c:{x2}|b,b"));
    assert_ne!(r1, r2);
}

#[test]
fn proxy_reflect_collection_dispatch_and_to_string_tag_counterfactual() {
    let mut rng = 0x5630_3032_3131_000Du64;
    let v1_a = (splitmix64(&mut rng) & 0xFFFF) + 101;
    let v2_a = (splitmix64(&mut rng) & 0xFFFF) + 20_101;
    let v1_b = (splitmix64(&mut rng) & 0xFFFF) + 40_101;
    let v2_b = (splitmix64(&mut rng) & 0xFFFF) + 60_101;
    assert_ne!(v1_a, v2_a);
    assert_ne!(v1_b, v2_b);

    let run_case = |va: u64, vb: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "const m = new Map();\n\
             const pm = new Proxy(m, {{ get(t, k, r) {{ return Reflect.get(t, k, t); }} }});\n\
             pm.set('k_{va}', {va}).set('k_{vb}', {vb});\n\
             const mGetA = pm.get('k_{va}');\n\
             const mGetB = pm.get('k_{vb}');\n\
             const mHasBefore = pm.has('k_{va}');\n\
             const mDel = pm.delete('k_{va}');\n\
             const mHasAfter = pm.has('k_{va}');\n\
             const mSize = pm.size;\n\
             let feSum = 0;\n\
             pm.forEach((v) => {{ feSum += v; }});\n\
             const keysCount = Array.from(pm.keys()).length;\n\
             const valsFirst = Array.from(pm.values())[0];\n\
             const entFirst = Array.from(pm.entries())[0].join(':');\n\
             const pmCall = new Proxy(new Map(), {{ get(t, k, r) {{ return Reflect.get(t, k, r); }} }});\n\
             pmCall.set.call(pmCall, 'c_{va}', {va} + 1);\n\
             Map.prototype.set.apply(pmCall, ['c_{vb}', {vb} + 2]);\n\
             const pmCallRes = [pmCall.get('c_{va}'), pmCall.get('c_{vb}')].join(',');\n\
             pm.clear();\n\
             const s = new Set();\n\
             const ps = new Proxy(s, {{ get(t, k, r) {{ return Reflect.get(t, k, t); }} }});\n\
             ps.add({va}).add({vb});\n\
             const sHasBefore = ps.has({va});\n\
             const sDel = ps.delete({va});\n\
             const sHasAfter = ps.has({va});\n\
             const sSize = ps.size;\n\
             const wm = new WeakMap();\n\
             const pwm = new Proxy(wm, {{ get(t, k, r) {{ return Reflect.get(t, k, t); }} }});\n\
             const wk1 = {{ id: {va} }}; const wk2 = {{ id: {vb} }};\n\
             pwm.set(wk1, {va} + 10).set(wk2, {vb} + 20);\n\
             const wmOut = [pwm.get(wk1), pwm.get(wk2), pwm.has(wk1), pwm.delete(wk1), pwm.has(wk1)].join(',');\n\
             const ws = new WeakSet();\n\
             const pws = new Proxy(ws, {{ get(t, k, r) {{ return Reflect.get(t, k, t); }} }});\n\
             pws.add(wk1).add(wk2);\n\
             const wsOut = [pws.has(wk1), pws.has(wk2), pws.delete(wk1), pws.has(wk1)].join(',');\n\
             const tags = [\n\
                 Map.prototype[Symbol.toStringTag],\n\
                 Set.prototype[Symbol.toStringTag],\n\
                 WeakMap.prototype[Symbol.toStringTag],\n\
                 WeakSet.prototype[Symbol.toStringTag],\n\
                 Promise.prototype[Symbol.toStringTag],\n\
                 Math[Symbol.toStringTag],\n\
                 JSON[Symbol.toStringTag],\n\
                 Reflect[Symbol.toStringTag],\n\
                 (function*(){{}})()[Symbol.toStringTag],\n\
                 Object.prototype.toString.call(pm),\n\
                 Object.prototype.toString.call(ps),\n\
                 Object.prototype.toString.call(pwm),\n\
                 Object.prototype.toString.call(pws),\n\
             ].join('|');\n\
             const inOps = ['set' in m, 'add' in s, 'size' in m, Reflect.has(m, 'delete')].join(',');\n\
             [mGetA, mGetB, mHasBefore, mDel, mHasAfter, mSize, feSum, keysCount, valsFirst,\n\
              entFirst, pmCallRes, pm.size, sHasBefore, sDel, sHasAfter, sSize,\n\
              wmOut, wsOut, inOps, tags].join('|');"
        );
        let out = vm.eval_ts(&src).expect("proxy collection + toStringTag");
        vm.format_word(out)
    };

    let r1 = run_case(v1_a, v2_a);
    let r2 = run_case(v1_b, v2_b);
    let expected_tags = "Map|Set|WeakMap|WeakSet|Promise|Math|JSON|Reflect|Generator|[object Map]|[object Set]|[object WeakMap]|[object WeakSet]";
    assert_eq!(
        r1,
        format!(
            "{v1_a}|{v2_a}|true|true|false|1|{v2_a}|1|{v2_a}|k_{v2_a}:{v2_a}|{},{}|0|true|true|false|1|{},{},true,true,false|true,true,true,false|true,true,true,true|{expected_tags}",
            v1_a + 1, v2_a + 2, v1_a + 10, v2_a + 20
        )
    );
    assert_eq!(
        r2,
        format!(
            "{v1_b}|{v2_b}|true|true|false|1|{v2_b}|1|{v2_b}|k_{v2_b}:{v2_b}|{},{}|0|true|true|false|1|{},{},true,true,false|true,true,true,false|true,true,true,true|{expected_tags}",
            v1_b + 1, v2_b + 2, v1_b + 10, v2_b + 20
        )
    );
    assert_ne!(r1, r2);
}

#[test]
fn webidl_prototype_in_operator_and_window_guard_counterfactual() {
    let mut rng = 0x5630_3032_3131_000Eu64;
    let k1 = splitmix64(&mut rng);
    let k2 = splitmix64(&mut rng);
    let v1 = (splitmix64(&mut rng) & 0xFFFF) + 71;
    let v2 = (splitmix64(&mut rng) & 0xFFFF) + 70_071;
    assert_ne!(k1, k2);
    assert_ne!(v1, v2);

    let run_case = |miss_seed: u64, exp_val: u64| -> String {
        let mut vm = new_vm();
        let miss_key = format!("__missing_{miss_seed:016x}");
        let exp_key = format!("__exp_{exp_val}");
        let src = format!(
            "const el = document.createElement('div');\n\
             const txt = document.createTextNode('hi');\n\
             el['{exp_key}'] = {exp_val};\n\
             const elIn = [\n\
                 'namespaceURI' in el,\n\
                 'prefix' in el,\n\
                 'localName' in el,\n\
                 'hasAttributes' in el,\n\
                 'getAttributeNS' in el,\n\
                 'ELEMENT_NODE' in el,\n\
                 'hasOwnProperty' in el,\n\
                 '{exp_key}' in el,\n\
                 '{miss_key}' in el,\n\
                 el['{exp_key}']\n\
             ].join(',');\n\
             const txtIn = [\n\
                 'data' in txt,\n\
                 'splitText' in txt,\n\
                 'tagName' in txt,\n\
                 '{miss_key}' in txt\n\
             ].join(',');\n\
             const docIn = [\n\
                 'hasOwnProperty' in document,\n\
                 'getElementById' in document,\n\
                 'body' in document,\n\
                 'addEventListener' in document,\n\
                 'ELEMENT_NODE' in document,\n\
                 '{miss_key}' in document\n\
             ].join(',');\n\
             [elIn, txtIn, docIn].join('|');"
        );
        let out = vm.eval_ts(&src).expect("webidl prototype in operator");
        assert_eq!(
            vm.eval_ts("'constructor' in window"),
            Err(JsTrap::PrototypePollutionBlocked),
            "'constructor' in window must still trap PrototypePollutionBlocked"
        );
        assert_eq!(
            vm.eval_ts("'__proto__' in window"),
            Err(JsTrap::PrototypePollutionBlocked),
            "'__proto__' in window must still trap PrototypePollutionBlocked"
        );
        vm.format_word(out)
    };

    let r1 = run_case(k1, v1);
    let r2 = run_case(k2, v2);
    let expected_prefix = "true,true,true,true,true,true,true,true,false";
    let expected_tail = "true,true,false,false|true,true,true,true,true,false";
    assert_eq!(r1, format!("{expected_prefix},{v1}|{expected_tail}"));
    assert_eq!(r2, format!("{expected_prefix},{v2}|{expected_tail}"));
    assert_ne!(r1, r2);
}

#[test]
fn create_element_ns_svg_mathml_case_preserving_counterfactual() {
    let mut rng = 0x5630_3032_3131_000Fu64;
    let s1 = splitmix64(&mut rng) & 0xFFFF;
    let s2 = splitmix64(&mut rng) & 0xFFFF;
    let m1 = splitmix64(&mut rng) & 0xFFFF;
    let m2 = splitmix64(&mut rng) & 0xFFFF;
    assert_ne!(s1, s2);
    assert_ne!(m1, m2);

    let run_case = |svg_id: u64, math_id: u64| -> String {
        let mut vm = new_vm();
        let svg_tag = format!("foreignObject{svg_id}");
        let math_tag = format!("mGlyph{math_id}");
        let src = format!(
            "const svgEl = document.createElementNS('http://www.w3.org/2000/svg', '{svg_tag}');\n\
             const svgPfx = document.createElementNS('http://www.w3.org/2000/svg', 'svg:path');\n\
             const mathEl =\n\
               document.createElementNS('http://www.w3.org/1998/Math/MathML', '{math_tag}');\n\
             const htmlEl = document.createElementNS('http://www.w3.org/1999/xhtml', 'div');\n\
             const sub = document.implementation.createHTMLDocument('sub');\n\
             const subSvg =\n\
               sub.createElementNS('http://www.w3.org/2000/svg', 'clipPath{svg_id}');\n\
             [svgEl.namespaceURI, svgEl.tagName, svgEl.localName,\n\
              svgPfx.namespaceURI, svgPfx.tagName,\n\
              mathEl.namespaceURI, mathEl.tagName, mathEl.localName,\n\
              htmlEl.namespaceURI, htmlEl.tagName,\n\
              subSvg.namespaceURI, subSvg.tagName].join('|');"
        );
        let out = vm.eval_ts(&src).expect("createElementNS counterfactual");
        vm.format_word(out)
    };

    let expect_ns = |sid: u64, mid: u64| -> String {
        [
            "http://www.w3.org/2000/svg".to_string(),
            format!("foreignObject{sid}"),
            format!("foreignObject{sid}"),
            "http://www.w3.org/2000/svg".to_string(),
            "path".to_string(),
            "http://www.w3.org/1998/Math/MathML".to_string(),
            format!("mGlyph{mid}"),
            format!("mGlyph{mid}"),
            "http://www.w3.org/1999/xhtml".to_string(),
            "DIV".to_string(),
            "http://www.w3.org/2000/svg".to_string(),
            format!("clipPath{sid}"),
        ]
        .join("|")
    };
    let r1 = run_case(s1, m1);
    let r2 = run_case(s2, m2);
    assert_eq!(r1, expect_ns(s1, m1));
    assert_eq!(r2, expect_ns(s2, m2));
    assert_ne!(r1, r2);
}

#[test]
fn proxy_get_own_property_and_has_own_counterfactual() {
    let mut rng = 0x5630_3032_3131_0010u64;
    let a1 = (splitmix64(&mut rng) & 0xFFFF) + 11;
    let a2 = (splitmix64(&mut rng) & 0xFFFF) + 10_011;
    let b1 = (splitmix64(&mut rng) & 0xFFFF) + 23;
    let b2 = (splitmix64(&mut rng) & 0xFFFF) + 20_023;
    assert_ne!(a1, a2);
    assert_ne!(b1, b2);

    let run_case = |va: u64, vb: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "const target = {{ k_{va}: {va}, secret_{vb}: {vb} }};\n\
             const p = new Proxy(target, {{}});\n\
             const nested = new Proxy(p, {{}});\n\
             const trapped = new Proxy(target, {{\n\
                 getOwnPropertyDescriptor(t, k) {{\n\
                     if (k === 'secret_{vb}') return undefined;\n\
                     if (k === 'virt_{va}') return {{\n\
                         value: {va} + 5, writable: true, enumerable: true, configurable: true\n\
                     }};\n\
                     return Object.getOwnPropertyDescriptor(t, k);\n\
                 }}\n\
             }});\n\
             const rev = Proxy.revocable({{ x: {va} }}, {{}});\n\
             rev.revoke();\n\
             let revErr = 'ok';\n\
             try {{ Object.hasOwn(rev.proxy, 'x'); }}\n\
             catch (e) {{ revErr = String(e).startsWith('TypeError') ? 'TypeError' : String(e); }}\n\
             let nonObjErr = 'ok';\n\
             const bad = new Proxy({{}}, {{ getOwnPropertyDescriptor() {{ return 42; }} }});\n\
             try {{ Object.getOwnPropertyDescriptor(bad, 'x'); }}\n\
             catch (e) {{ nonObjErr = String(e).startsWith('TypeError') ? 'TypeError' : String(e); }}\n\
             const spread = {{ ...p }};\n\
             const ds = Object.getOwnPropertyDescriptors(p);\n\
             const d1 = Object.getOwnPropertyDescriptor(p, 'k_{va}');\n\
             const d2 = Reflect.getOwnPropertyDescriptor(nested, 'secret_{vb}');\n\
             [Object.hasOwn(p, 'k_{va}'),\n\
              Object.hasOwn(p, 'missing'),\n\
              Object.prototype.hasOwnProperty.call(p, 'k_{va}'),\n\
              nested.hasOwnProperty('secret_{vb}'),\n\
              p.propertyIsEnumerable('k_{va}'),\n\
              d1 && d1.value,\n\
              d2 && d2.value,\n\
              ds['k_{va}'] && ds['k_{va}'].value,\n\
              spread['k_{va}'],\n\
              Object.entries(p).length,\n\
              Object.hasOwn(trapped, 'virt_{va}'),\n\
              Object.hasOwn(trapped, 'secret_{vb}'),\n\
              Object.getOwnPropertyDescriptor(trapped, 'virt_{va}').value,\n\
              revErr,\n\
              nonObjErr].join('|');"
        );
        let out = vm.eval_ts(&src).expect("proxy getOwnProperty counterfactual");
        vm.format_word(out)
    };

    let r1 = run_case(a1, b1);
    let r2 = run_case(a2, b2);
    let exp = |va: u64, vb: u64| -> String {
        format!(
            "true|false|true|true|true|{va}|{vb}|{va}|{va}|2|true|false|{}|TypeError|TypeError",
            va + 5
        )
    };
    assert_eq!(r1, exp(a1, b1));
    assert_eq!(r2, exp(a2, b2));
    assert_ne!(r1, r2);
}

#[test]
fn user_fn_set_prototype_of_obj_and_es_ctors_counterfactual() {
    let mut rng = 0x5630_3032_3131_0011u64;
    let r1 = (splitmix64(&mut rng) & 0xFFFF) + 313;
    let r2 = (splitmix64(&mut rng) & 0xFFFF) + 70_313;
    assert_ne!(r1, r2);

    let run_case = |seed: u64| -> String {
        let mut vm = new_vm();
        let src = format!(
            "function F1() {{}}\n\
             Object.setPrototypeOf(F1, {{ tag: {seed} }});\n\
             function F2() {{}}\n\
             F2.__proto__ = {{ tag: {seed} + 1 }};\n\
             function CtorHost() {{}}\n\
             CtorHost.prototype.mark = 'm_{seed}';\n\
             function GenFn() {{}}\n\
             new (function() {{ Object.setPrototypeOf(GenFn, CtorHost.prototype); }})();\n\
             const ctors = [Error, TypeError, RangeError, SyntaxError, ReferenceError,\n\
               URIError, EvalError, AggregateError, Function, Function.prototype,\n\
               Object, Array, Promise, Map, Set, Uint8Array, Date, RegExp];\n\
             let ctorOk = true;\n\
             for (let i = 0; i < ctors.length; i++) {{\n\
               function Sub() {{}}\n\
               if (Object.setPrototypeOf(Sub, ctors[i]) !== Sub) ctorOk = false;\n\
               if (Object.getPrototypeOf(Sub) !== ctors[i]) ctorOk = false;\n\
             }}\n\
             function SubErr(m) {{ this.message = m; }}\n\
             SubErr.prototype = Object.create(Error.prototype);\n\
             SubErr.prototype.constructor = SubErr;\n\
             Object.setPrototypeOf(SubErr, Error);\n\
             function SubArr() {{}}\n\
             Object.setPrototypeOf(SubArr, Array);\n\
             [F1.tag, F2.tag, GenFn.mark, ctorOk,\n\
              new SubErr('e_{seed}') instanceof Error,\n\
              Object.getPrototypeOf(SubErr) === Error,\n\
              SubArr.isArray([1, 2])].join('|');"
        );
        let out = vm.eval_ts(&src).expect("user fn setPrototypeOf counterfactual");
        for atk in [
            format!("Error.prototype.pwn_{seed} = 1;"),
            format!("Function.prototype.pwn_{seed} = 1;"),
            format!("Object.prototype.pwn_{seed} = 1;"),
            format!("Array.prototype.pwn_{seed} = 1;"),
            "Object.setPrototypeOf(Error.prototype, {});".to_string(),
            "Object.setPrototypeOf(Function.prototype, {});".to_string(),
            "Object.setPrototypeOf(Object.prototype, {});".to_string(),
            "Object.setPrototypeOf(Array.prototype, {});".to_string(),
            "function G(){} Object.setPrototypeOf(G, window);".to_string(),
            "function G(){} G.__proto__ = window;".to_string(),
            "function G(){} Object.setPrototypeOf(G, new Proxy({}, {}));".to_string(),
            "function G(){} G.__proto__ = 1;".to_string(),
            "Object.setPrototypeOf(Error, {});".to_string(),
            "Object.setPrototypeOf(Object, {});".to_string(),
        ] {
            assert!(
                matches!(vm.eval_ts(&atk), Err(JsTrap::PrototypePollutionBlocked)),
                "must block primordial/forbidden proto write `{atk}`"
            );
        }
        vm.format_word(out)
    };

    let out1 = run_case(r1);
    let out2 = run_case(r2);
    assert_eq!(out1, format!("{r1}|{}|m_{r1}|true|true|true|true", r1 + 1));
    assert_eq!(out2, format!("{r2}|{}|m_{r2}|true|true|true|true", r2 + 1));
    assert_ne!(out1, out2);
}
