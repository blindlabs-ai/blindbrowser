//! Counterfactual laws for ES6 lexer escapes, Symbol["iterator"], 3-tier ProtoTier
//! + Object.getOwnPropertyDescriptor / Reflect.set, W^X Function non-invocability,
//! register-spill non-overflow on large scopes/literals/deep calls, and zero startup heap.

#![forbid(unsafe_code)]

use blindbrowser::{parse_html_sanitized, JsPolicy, JsTrap, JsWord, RegVm};
use std::time::Instant;

fn new_vm() -> RegVm {
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    vm
}

#[test]
fn startup_zero_heap_and_wx_function_non_invocable_counterfactual() {
    let bare = RegVm::new(JsPolicy::default());
    assert_eq!(bare.heap_len(), 0);

    let mut vm = new_vm();
    let ok = vm
        .eval_ts(
            r#"
            function sample(x) { return x + 1; }
            const arrow = (x) => x * 2;
            [sample instanceof Function, arrow instanceof Function, typeof Function, sample(4), arrow(5)].join("|")
        "#,
        )
        .expect("instanceof Function and call");
    assert_eq!(vm.format_word(ok), "true|true|function|5|10");
    assert_ne!(vm.format_word(ok), "false|false|undefined|0|0");

    for bad in [
        r#"Function("return 1")();"#,
        r#"new Function("a", "return a + 1")(2);"#,
        r#"(function(){}).constructor("return 42")();"#,
        r#"eval("1 + 1");"#,
    ] {
        let res = vm.eval_ts(bad);
        assert_ne!(res, Ok(JsWord::from_int(1)), "must forbid dynamic code: {bad}");
        assert!(
            matches!(res, Err(JsTrap::DynamicCodeForbidden)),
            "expected DynamicCodeForbidden for {bad}, got {res:?}"
        );
    }
}

#[test]
fn es6_unicode_escapes_and_private_fields_counterfactual() {
    let mut vm = new_vm();
    let ok = vm
        .eval_ts(
            r#"
            const \u0061 = 10;
            const \u{62} = 32;
            class Box {
                #\u0076 = 7;
                read() { return this.#v + a + b; }
            }
            const box = new Box();
            [a, b, box.read()].join("|")
        "#,
        )
        .expect("es6 unicode escapes");
    assert_eq!(vm.format_word(ok), "10|32|49");
    assert_ne!(vm.format_word(ok), "0|0|0");

    for bad in [r#"const bad = \uZZZZ;"#, r#"const bad2 = \u{110000};"#] {
        let res = vm.eval_ts(bad);
        assert!(
            matches!(res, Err(JsTrap::ParseError(_))),
            "expected ParseError for {bad}, got {res:?}"
        );
    }
}

#[test]
fn symbol_iterator_bracket_vs_dot_parity_counterfactual() {
    let mut vm = new_vm();
    let res = vm
        .eval_ts(
            r#"
            const custom = {
                items: [3, 5, 8],
                [Symbol["iterator"]]() {
                    let i = 0;
                    const arr = this.items;
                    return {
                        next() {
                            return i < arr.length ? { value: arr[i++], done: false } : { value: undefined, done: true };
                        }
                    };
                }
            };
            const out = [];
            for (const v of custom) { out.push(v); }
            const viaDot = typeof custom[Symbol.iterator];
            const viaBracket = typeof custom[Symbol["iterator"]];
            const arrIter = [1, 2][Symbol["iterator"]]().next().value;
            [Symbol.iterator === Symbol["iterator"], viaDot === viaBracket, out.join(","), arrIter].join("|")
        "#,
        )
        .expect("Symbol['iterator'] parity");
    assert_eq!(vm.format_word(res), "true|true|3,5,8|1");
    assert_ne!(vm.format_word(res), "false|false||0");

    let non_iter = vm.eval_ts("let s = 0; for (const x of 123) { s += x; } s");
    assert!(
        matches!(non_iter, Err(JsTrap::TypeError(_))),
        "expected TypeError for non-iterable, got {non_iter:?}"
    );
}

#[test]
fn proto_tier_get_own_property_descriptor_reflect_and_signal2_counterfactual() {
    let mut vm = new_vm();
    let mut doc = parse_html_sanitized("<!doctype html><html><head></head><body></body></html>");
    let before = vm
        .eval_ts_with_doc(
            r#"
            function SubFrag() {}
            Object.getPrototypeOf(SubFrag.prototype) === Object.prototype
        "#,
            Some(&mut doc),
        )
        .expect("before proto");
    assert_eq!(vm.format_word(before), "true");

    let after = vm
        .eval_ts_with_doc(
            r#"
            const dEvt = Object.getOwnPropertyDescriptor(EventTarget.prototype, "addEventListener");
            const dNode = Object.getOwnPropertyDescriptor(Node.prototype, "appendChild");
            const dArr = Object.getOwnPropertyDescriptor(Array.prototype, "slice");
            function SubFrag() {}
            SubFrag.prototype.__proto__ = DocumentFragment.prototype;
            function SubEvt() {}
            const reflected = Reflect.set(SubEvt.prototype, "__proto__", Event.prototype);
            [
                typeof dEvt.value, dEvt.writable, dEvt.enumerable, dEvt.configurable,
                typeof dNode.value, dNode.configurable,
                typeof dArr.value, dArr.writable, dArr.configurable,
                Object.getPrototypeOf(SubFrag.prototype) === DocumentFragment.prototype,
                reflected,
                Object.getPrototypeOf(SubEvt.prototype) === Event.prototype
            ].join("|")
        "#,
            Some(&mut doc),
        )
        .expect("WebIdlIface descriptors and UserCtor subclassing");
    // WebIDL Sec. 3.7.4: regular operations on interface prototype objects are enumerable: true.
    assert_eq!(
        vm.format_word(after),
        "function|true|true|true|function|true|function|false|false|true|true|true"
    );
    assert_ne!(vm.format_word(before), vm.format_word(after));

    for attack in [
        "const g = globalThis; g.__proto__ = {};",
        "Object.prototype.x = 1;",
        "Element.prototype.polluted = 1;",
        "window.__proto__ = {};",
        "Reflect.set(Object.prototype, 'pwn', 1);",
        "Reflect.set(Element.prototype, '__proto__', {});",
    ] {
        let res = vm.eval_ts_with_doc(attack, Some(&mut doc));
        assert!(
            matches!(res, Err(JsTrap::PrototypePollutionBlocked)),
            "expected PrototypePollutionBlocked for {attack}, got {res:?}"
        );
    }
}

#[test]
fn large_scope_literals_and_deep_nested_calls_no_register_overflow() {
    let mut parts = Vec::new();
    for i in 0..280 {
        parts.push(format!("let v{i} = {i};"));
    }
    let locals_sum = (0..280).map(|i| format!("v{i}")).collect::<Vec<_>>().join(" + ");
    let arr_lit = (0..260).map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    let obj_lit = (0..260).map(|i| format!("k{i}:{i}")).collect::<Vec<_>>().join(",");
    let mut deep_call = "1".to_string();
    for _ in 0..55 {
        deep_call = format!("X.step({deep_call}, 1, 2, 3, 4)");
    }
    let script = format!(
        r#"
        function bigScope() {{
            {locals}
            return {locals_sum};
        }}
        const bigArr = [{arr_lit}];
        const bigObj = {{{obj_lit}}};
        const X = {{ step(a, b, c, d, e) {{ return a + b + c - d - e + 1; }} }};
        function deepNested() {{
            const f = 1;
            return {deep_call};
        }}
        [bigScope(), bigArr.length, bigArr[259], bigObj.k259, deepNested()].join("|")
    "#,
        locals = parts.join("\n")
    );
    let mut vm = new_vm();
    let out = vm.eval_ts(&script).expect("large scope/literal/deep call");
    assert_eq!(vm.format_word(out), "39060|260|259|259|-164");
    assert_ne!(vm.format_word(out), "0|0|0|0|0");
}

#[test]
fn es2020_bigint_class_static_accessors_and_builtin_iterators_counterfactual() {
    let mut vm = new_vm();
    let bi_out = vm
        .eval_ts(
            r#"
            const minSafe = BigInt(Number.MIN_SAFE_INTEGER);
            const u64 = BigInt.asUintN(64, -1n);
            const i8 = BigInt.asIntN(8, 255n);
            const arith = (123n + 0x1an) * 0b101n - 0o77n;
            [
                typeof 1n,
                minSafe.toString(),
                u64.toString(),
                i8.toString(),
                arith.toString(),
                1n === 1n,
                1n == 1,
                1n === 1,
                Boolean(0n),
                Boolean(1n)
            ].join("|")
        "#,
        )
        .expect("es2020 BigInt laws");
    assert_eq!(
        vm.format_word(bi_out),
        "bigint|-9007199254740991|18446744073709551615|-1|682|true|true|false|false|true"
    );
    assert_ne!(vm.format_word(bi_out), "number|0|0|0|0|false|false|true|true|false");

    assert!(
        matches!(vm.eval_ts("1n / 0n;"), Err(JsTrap::RuntimeError(_))),
        "BigInt division by zero must trap"
    );
    assert!(
        matches!(vm.eval_ts("1 + 1n;"), Err(JsTrap::TypeError(_))),
        "Mixed Number + BigInt addition must throw TypeError"
    );

    let acc_out = vm
        .eval_ts(
            r#"
            let backing = 10;
            class PolymerLike {
                constructor(v) { this._v = v; }
                static get is() { return "yt-player"; }
                static get count() { return backing; }
                static set count(v) { backing = v * 2; }
                get val() { return this._v + 1; }
                set val(x) { this._v = x * 3; }
            }
            PolymerLike.count = 21;
            const inst = new PolymerLike(5);
            const before = inst.val;
            inst.val = 9;
            [PolymerLike.is, PolymerLike.count, before, inst.val].join("|")
        "#,
        )
        .expect("class static and instance accessors");
    assert_eq!(vm.format_word(acc_out), "yt-player|42|6|28");
    assert_ne!(vm.format_word(acc_out), "undefined|10|5|9");

    let iter_out = vm
        .eval_ts(
            r#"
            const drain = (it) => {
                const out = [];
                while (true) {
                    const step = it.next();
                    if (step.done) break;
                    out.push(step.value);
                }
                return out;
            };
            const aIt = [10, 20][Symbol.iterator]();
            const aSelf = aIt[Symbol.iterator]() === aIt;
            const aVals = drain(aIt).join(",");
            const sVals = drain("ab"[Symbol.iterator]()).join(",");
            const m = new Map([["k", 7], ["m", 9]]);
            const mVals = drain(m[Symbol.iterator]()).map((p) => p[0] + ":" + p[1]).join(",");
            const st = new Set(["x", "y"]);
            const stVals = drain(st[Symbol.iterator]()).join(",");
            const u8 = new Uint8Array([4, 8, 15]);
            const uVals = drain(u8[Symbol.iterator]()).join(",");
            const protoCall = drain(Array.prototype[Symbol.iterator].call({ 0: "p", 1: "q", length: 2 })).join(",");
            const forOfArr = [];
            for (const x of m) { forOfArr.push(x[0] + "=" + x[1]); }
            for (const x of st) { forOfArr.push(x); }
            for (const x of u8) { forOfArr.push(x); }
            for (const x of "hi") { forOfArr.push(x); }
            [
                typeof [][Symbol.iterator],
                typeof ""[Symbol.iterator],
                typeof m[Symbol.iterator],
                typeof st[Symbol.iterator],
                typeof u8[Symbol.iterator],
                aSelf,
                aVals,
                sVals,
                mVals,
                stVals,
                uVals,
                protoCall,
                forOfArr.join(",")
            ].join("|")
        "#,
        )
        .expect("builtin Symbol.iterator across Array, String, Map, Set, Uint8Array");
    assert_eq!(
        vm.format_word(iter_out),
        "function|function|function|function|function|true|10,20|a,b|k:7,m:9|x,y|4,8,15|p,q|k=7,m=9,x,y,4,8,15,h,i"
    );
    assert_ne!(
        vm.format_word(iter_out),
        "undefined|undefined|undefined|undefined|undefined|false|||||||"
    );

    for bad_call in [
        "const u = undefined; u.call(1);",
        "const n = null; n.call(1);",
        "(123).call(1);",
        "({}).call(1);",
        "Function.prototype.call.call(123, 1);",
    ] {
        let res = vm.eval_ts(bad_call);
        assert!(
            matches!(res, Err(JsTrap::TypeError(ref msg)) if msg.starts_with("not callable:")),
            "expected not callable TypeError for {bad_call}, got {res:?}"
        );
    }
}

#[test]
fn kevlar_ecma_accessors_ce_proto_and_signal2_counterfactual_laws() {
    let mut vm = new_vm();
    let mut doc = parse_html_sanitized(
        "<!doctype html><html><body><x-dialog id='d'></x-dialog></body></html>",
    );
    let out = vm
        .eval_ts_with_doc(
            r#"
            // 1. Object-literal get/set merge + mixed data + computed key
            const sym = "dynAcc";
            const acc = {
                _v: 10,
                get x() { return this._v; },
                set x(v) { this._v = v * 2; },
                get [sym]() { return this._v + 1; },
                tail: 5
            };
            const beforeX = acc.x;
            acc.x = 7;
            const afterX = acc.x;
            const dynX = acc[sym];

            // 2. Tagged template .raw + empty segments + hasOwnProperty on expandos
            function tag(s) {
                return [
                    s.length,
                    s[0],
                    s[1],
                    s.raw[0],
                    s.raw[1],
                    Object.prototype.hasOwnProperty.call(s, "raw"),
                    Object.hasOwn(s, "raw"),
                    !!Object.getOwnPropertyDescriptor(s, "raw"),
                    Object.getOwnPropertyDescriptor(s, "length").value
                ].join(",");
            }
            const tplRes = tag`\n${1}`;
            const fnExp = function() {};
            fnExp.tag = 42;
            const fnOwn = [
                Object.prototype.hasOwnProperty.call(fnExp, "tag"),
                Object.hasOwn(fnExp, "tag")
            ].join(",");

            // 3. Object.seal / preventExtensions + native WeakMap/WeakSet keys
            const sealed = Object.seal({ a: 1 });
            sealed.a = 2;
            sealed.extra = 99;
            const nonExt = Object.preventExtensions({ b: 3 });
            nonExt.extra = 99;
            const frozen = Object.freeze({ c: 4 });
            const arrKey = [1, 2];
            const wm = new WeakMap();
            wm.set(sealed, "s").set(frozen, "f").set(arrKey, "a").set(fnExp, "fn");
            const ws = new WeakSet();
            ws.add(sealed).add(frozen).add(arrKey).add(fnExp);
            const sealRes = [
                Object.isSealed(sealed),
                sealed.a,
                sealed.extra === undefined,
                !Object.isExtensible(nonExt),
                nonExt.extra === undefined,
                wm.get(sealed), wm.get(frozen), wm.get(arrKey), wm.get(fnExp),
                ws.has(sealed), ws.has(frozen), ws.has(arrKey), ws.has(fnExp)
            ].join(",");

            // 4. Stale last_exc clear across parameterless try/catch
            function tryFallback() {
                try {
                    document.createElement("object");
                } catch {
                    return "ok";
                }
                return "created";
            }
            const excRes = tryFallback();

            // 5. Map/Set iterators + Array.from
            const m = new Map([["k", 3], ["m", 4]]);
            const s = new Set([5, 6]);
            const iterRes = [
                Array.from(m.keys()).join("+"),
                Array.from(m.values()).join("+"),
                Array.from(s.values(), (x) => x * 10).join("+")
            ].join(",");

            // 6. Custom element prototype getter/setter/method/slot on ElemId
            class XBase extends HTMLElement {
                get baseVal() { return 100; }
            }
            class XDialog extends XBase {
                get scrollTarget() { return this._target || "inner"; }
                set scrollTarget(v) { this._target = "set:" + v; }
                ping() { return this.scrollTarget + ":" + this.baseVal; }
            }
            Object.defineProperty(XDialog.prototype, "mixed", {
                get() { return this.scrollTarget + "!"; },
                configurable: true
            });
            XDialog.prototype.protoFlag = "yes";
            customElements.define("x-dialog", XDialog);
            const el = document.getElementById("d");
            const ceBefore = el.scrollTarget;
            el.scrollTarget = "scroller";
            const ceRes = [
                ceBefore,
                el.scrollTarget,
                el.mixed,
                el.protoFlag,
                el.baseVal,
                el.ping(),
                el.__proto__ !== undefined
            ].join(",");

            // 7. Safe dot .__proto__ on userland class / object
            class Child extends XBase {}
            const safeDotProto = Object.getPrototypeOf(new Child()) === Child.prototype;

            [beforeX, afterX, dynX, acc.tail, tplRes, fnOwn, sealRes, excRes, iterRes, ceRes, safeDotProto].join(" | ")
        "#,
            Some(&mut doc),
        )
        .expect("kevlar ecma accessors + CE proto + Signal-2 safe paths");

    assert_eq!(
        vm.format_word(out),
        "10 | 14 | 15 | 5 | 2,\n,,\\n,,true,true,true,2 | true,true | true,2,true,true,true,s,f,a,fn,true,true,true,true | ok | k+m,3+4,50+60 | inner,set:scroller,set:scroller!,yes,100,set:scroller:100,true | true"
    );
    assert_ne!(
        vm.format_word(out),
        "10 | 10 | 11 | 5 | 1,\n,undefined,\\n,undefined,false,false,false,1"
    );

    // Signal-2 locks must all remain strictly blocked
    for attack in [
        "Object.prototype.polluted = 1;",
        "Element.prototype.polluted = 1;",
        "({}).__proto__.polluted = 1;",
        "Object.setPrototypeOf(Object.prototype, {});",
        "Object.defineProperty(Object.prototype, 'polluted', { value: 1 });",
        "Object.defineProperty(Element.prototype, '__proto__', { value: 1 });",
    ] {
        let res = vm.eval_ts_with_doc(attack, Some(&mut doc));
        assert!(res.is_err(), "Signal-2 attack must fail closed: {attack}, got {res:?}");
    }
    let json_proto = vm
        .eval_ts(
            r#"
            const jp = JSON.parse('{"__proto__":{"polluted":1}}');
            Object.hasOwn(jp, "__proto__")
                && jp["__proto__"].polluted === 1
                && Object.getPrototypeOf(jp) === Object.prototype
                && typeof ({}).polluted === "undefined";
            "#,
        )
        .expect("JSON.parse __proto__ creates own data slot without pollution");
    assert_eq!(json_proto, JsWord::TRUE);
    assert_eq!(vm.eval_ts("({}).polluted === undefined"), Ok(JsWord::TRUE));
}

#[test]
fn make_class_dynamic_factory_isolation_counterfactual_laws() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    let mut doc = parse_html_sanitized("<!doctype html><html><body></body></html>");
    let out = vm
        .eval_ts_with_doc(
            r#"
            class BaseOne { ping() { return "base1"; } }
            class BaseTwo { ping() { return "base2"; } }
            function mix(Base, tag) {
                return class extends Base {
                    static get is() { return tag; }
                    label() { return tag + ":" + super.ping(); }
                };
            }
            const A = mix(HTMLElement, "x-a");
            const B = mix(HTMLElement, "x-b");
            A.prototype.kind = "kind-a";
            B.prototype.kind = "kind-b";
            customElements.define(A.is, A);
            customElements.define(B.is, B);
            const elA = document.createElement("x-a");
            const elB = document.createElement("x-b");
            const C1 = mix(BaseOne, "c1");
            const C2 = mix(BaseTwo, "c2");
            const i1 = new C1();
            const i2 = new C2();
            [
                A !== B,
                A.prototype !== B.prototype,
                A.is,
                B.is,
                elA.kind,
                elB.kind,
                elA instanceof A,
                elA instanceof B,
                elB instanceof B,
                elB instanceof A,
                i1.label(),
                i2.label(),
                i1 instanceof BaseOne,
                i1 instanceof BaseTwo
            ].join("|")
        "#,
            Some(&mut doc),
        )
        .expect("dynamic MakeClass mixin factory isolation");
    let s = vm.format_word(out);
    assert_eq!(s, "true|true|x-a|x-b|kind-a|kind-b|true|false|true|false|c1:base1|c2:base2|true|false");
    assert_ne!(s, "false|false|x-b|x-b|kind-b|kind-b|true|true|true|true|c2:base2|c2:base2|false|true");
}

#[test]
fn ce_three_level_mixin_super_and_reflect_construct_laws() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let mut vm = RegVm::new(JsPolicy::default());
    vm.install_web_apis();
    let mut doc = parse_html_sanitized("<!doctype html><html><body></body></html>");
    let out = vm
        .eval_ts_with_doc(
            r#"
            const log = [];
            const MixB = (Base) => class extends Base {
                connectedCallback() {
                    if (super.connectedCallback) super.connectedCallback();
                    super.connectedCallback && super.connectedCallback();
                    log.push("B:conn");
                }
                disconnectedCallback() {
                    super.disconnectedCallback();
                    log.push("B:disc");
                }
                attributeChangedCallback(n, o, v) {
                    super.attributeChangedCallback(n, o, v);
                    log.push("B:attr:" + n + "=" + v);
                }
            };
            const MixA = (Base) => class extends Base {
                connectedCallback() {
                    super.connectedCallback();
                    log.push("A:conn");
                }
                adoptedCallback() {
                    super.adoptedCallback();
                    log.push("A:adopt");
                }
            };
            class MyEl extends MixA(MixB(HTMLElement)) {
                static get observedAttributes() { return ["data-k"]; }
                connectedCallback() {
                    super.connectedCallback();
                    log.push("MyEl:conn");
                }
            }
            customElements.define("my-ce", MyEl);
            const el = document.createElement("my-ce");
            document.body.appendChild(el);
            el.setAttribute("data-k", "42");
            el.adoptedCallback();
            document.body.removeChild(el);

            class PlainEl extends HTMLElement {
                hasSuperConn() { return typeof super.connectedCallback; }
                callSuperConn() { super.connectedCallback(); return "ok"; }
            }
            customElements.define("plain-ce", PlainEl);
            const pel = document.createElement("plain-ce");

            function classCallCheck(inst, ctor) {
                if (!(inst instanceof ctor)) throw new TypeError("Cannot call a class as a function");
            }
            function SuperCtor(v) {
                classCallCheck(this, SuperCtor);
                this.v = v;
            }
            SuperCtor.prototype.tag = function() { return "S:" + this.v; };
            function SubCtor(v) {
                classCallCheck(this, SubCtor);
                const self = Reflect.construct(SuperCtor, [v], SubCtor);
                return self;
            }
            SubCtor.prototype = Object.create(SuperCtor.prototype);
            SubCtor.prototype.constructor = SubCtor;
            const sub = new SubCtor(7);
            const boolCheck = !Boolean.prototype.valueOf.call(Reflect.construct(Boolean, [], function() {}));
            [
                log.join(","),
                pel.hasSuperConn(),
                pel.callSuperConn(),
                sub instanceof SubCtor,
                sub instanceof SuperCtor,
                sub.tag(),
                boolCheck
            ].join("|")
            "#,
            Some(&mut doc),
        )
        .expect("3-level CE mixin super + Reflect.construct");
    let s = vm.format_word(out);
    assert_eq!(
        s,
        "B:conn,A:conn,MyEl:conn,B:attr:data-k=42,A:adopt,B:disc|undefined|ok|true|true|S:7|true"
    );
    assert_ne!(s, "B:conn,A:conn,MyEl:conn|function|err|false|true|S:7|false");
}

#[test]
fn wide_call_args_and_deep_chained_expr_laws() {
    assert_eq!(RegVm::new(JsPolicy::default()).heap_len(), 0);
    let args_src: String = (1..=320).map(|i| i.to_string()).collect::<Vec<_>>().join(",");
    let expected_sum: i64 = (1..=320).sum();
    let mut elseif_src = String::from("let hit = -1; if (x === 0) { hit = 0; }");
    for i in 1..120 {
        elseif_src.push_str(&format!(" else if (x === {i}) {{ hit = {i}; }}"));
    }
    let or_chain: String = (0..120).map(|i| if i == 119 { "42" } else { "0" }).collect::<Vec<_>>().join(" || ");
    let and_chain: String = (0..120).map(|i| if i == 119 { "9" } else { "1" }).collect::<Vec<_>>().join(" && ");
    let add_chain: String = (0..120).map(|_| "1").collect::<Vec<_>>().join(" + ");
    let tern_chain: String = (0..100).map(|_| "false ? 0 : ").collect::<String>() + "77";
    let src = format!(
        r#"
        function sumAll() {{
            let s = 0;
            for (let i = 0; i < arguments.length; i++) s += arguments[i];
            return s;
        }}
        const box = {{ sumAll }};
        class Acc {{
            constructor() {{
                let s = 0;
                for (let i = 0; i < arguments.length; i++) s += arguments[i];
                this.s = s;
            }}
        }}
        const s1 = sumAll({args_src});
        const s2 = box.sumAll({args_src});
        const s3 = new Acc({args_src}).s;
        const x = 115;
        {elseif_src}
        const o = {or_chain};
        const a = {and_chain};
        const p = {add_chain};
        const t = {tern_chain};
        [s1, s2, s3, hit, o, a, p, t].join("|")
        "#
    );
    let mut vm = RegVm::new(JsPolicy::default());
    let out = vm.eval_ts(&src).expect("wide call args + deep chains");
    let s = vm.format_word(out);
    assert_eq!(s, format!("{expected_sum}|{expected_sum}|{expected_sum}|115|42|9|120|77"));
    assert_ne!(s, "0|0|0|-1|0|0|0|0");
}

#[test]
fn live_youtube_bundle_probe_when_opted_in() {
    if std::env::var_os("BLINDBROWSER_LIVE_YT").is_none() {
        return;
    }
    for path in ["/tmp/w4p_youtube_external_0.js", "/tmp/yt_kevlar.js"] {
        let Ok(src) = std::fs::read_to_string(path) else {
            panic!("missing {path}");
        };
        let policy = JsPolicy {
            max_fuel: 20_000_000,
            max_heap_objects: 65_536,
            ..JsPolicy::default()
        };
        let mut vm = RegVm::new(policy);
        vm.install_web_apis();
        let mut doc = parse_html_sanitized("<!doctype html><html><head></head><body></body></html>");
        let t0 = Instant::now();
        let res = vm.eval_ts_with_doc(&src, Some(&mut doc));
        let elapsed_ms = t0.elapsed().as_millis();
        println!(
            "LIVE_PROBE path={path} bytes={} elapsed_ms={} heap={} res={:?}",
            src.len(),
            elapsed_ms,
            vm.heap_len(),
            res.as_ref().map(|w| vm.format_word(*w))
        );
    }
}
