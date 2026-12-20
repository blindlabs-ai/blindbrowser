use super::*;
use crate::nanbox::JsWord;
use crate::zero_js_ast::JsTrap;
use crate::zero_js_dom::JsPolicy;

pub(crate) fn eval_ts_str(src: &str) -> String {
    let mut vm = RegVm::new(JsPolicy::default());
    let w = vm.eval_ts(src).expect("eval_ts should succeed");
    vm.format_word(w)
}

fn eval_str(src: &str) -> String {
    eval_ts_str(src)
}

#[test]
fn test_blocker1_closure_ctor_date_error_fn_methods() {
    let mut vm = RegVm::new(JsPolicy::default());
    let res = vm
        .eval_ts(
            r#"
        function Pair(a, b) {
            this.a = a;
            this.b = b;
            this.argc = arguments.length;
        }
        function Override(v) {
            this.v = v;
            return { custom: v * 10 };
        }
        let p = new Pair(3, 4, 5);
        let o = new Override(7);
        function add(x, y) { return this.base + x + y; }
        let ctx = { base: 100 };
        let c1 = add.call(ctx, 2, 3);
        let c2 = add.apply(ctx, [4, 5]);
        let bfn = add.bind(ctx, 6);
        let c3 = bfn(7);
        let d0 = new Date(123456);
        let dnow = Date.now();
        let err = new TypeError("bad_arg");
        [
            p.a + p.b,
            p.argc,
            o.custom,
            o.v === undefined,
            c1,
            c2,
            c3,
            d0.getTime(),
            dnow > 0,
            err.name,
            err.message,
            err instanceof Error,
            err instanceof TypeError,
            parseInt("0xff", 16),
            parseFloat("3.25px"),
            encodeURIComponent("a b&c"),
            decodeURIComponent("a%20b%26c"),
            isNaN("xyz"),
            isFinite(42),
            String(99),
            Number("12"),
            Boolean(0)
        ].join("|")
    "#,
        )
        .expect("blocker1");
    let out = vm.format_word(res);
    assert_ne!(out, "");
    assert_ne!(out, "undefined");
    assert_eq!(
        out,
        concat!(
            "7|3|70|true|105|109|113|123456|true|TypeError|bad_arg|",
            "true|true|255|3.25|a%20b%26c|a b&c|true|true|99|12|false"
        )
    );
}

#[test]
fn test_blocker2_regex_escapes_and_redos_cap() {
    let mut vm = RegVm::new(JsPolicy::default());
    let ok_w = vm
        .eval_ts(
            r#"
        let re = /^https?:\/\/[^/]+\//i;
        let hit = re.test("HTTPS://Example.com/watch?v=1");
        let miss = re.test("ftp://example.com/file");
        let g = new RegExp("a(\\d+)b", "g");
        let m1 = g.exec("xxa42byya99b");
        let m2 = g.exec("xxa42byya99b");
        let esc = "\x3d" + "|" + "\u003d" + "|" + "\u{1F600}".length;
        let redos = /(a+)+$/.test("aaaaaaaaaaaaaaaaaaaaaaaaaaaa!");
        [hit, miss, m1[0], m1[1], m2[0], m2[1], esc, redos].join(",")
    "#,
        )
        .expect("blocker2");
    let out = vm.format_word(ok_w);
    let parts: Vec<&str> = out.split(',').collect();
    assert_eq!(parts.first().copied(), Some("true"));
    assert_eq!(parts.get(1).copied(), Some("false"));
    assert_ne!(parts.first(), parts.get(1));
    assert_eq!(parts.get(2).copied(), Some("a42b"));
    assert_eq!(parts.get(3).copied(), Some("42"));
    assert_eq!(parts.get(4).copied(), Some("a99b"));
    assert_eq!(parts.get(5).copied(), Some("99"));
    assert_eq!(parts.get(6).copied(), Some("=|=|2"));
    assert_eq!(parts.get(7).copied(), Some("false"));
}

#[test]
fn test_blocker3_comma_for_in_void_delete_instanceof_labels() {
    let out = eval_str(
        r#"
        import { foo } from "./ignored.js";
        let comma = (1, 2, 3);
        let sum = 0;
        for (let i = 0, j = 10; i < 3; i++, j--) {
            sum += i + j;
        }
        let o = { a: 1, b: 2, c: 3 };
        let before = "b" in o;
        delete o.b;
        let after = "b" in o;
        let keys = [];
        for (let k in o) {
            keys.push(k);
        }
        let v0 = (void 0) === undefined;
        let stopped = 0;
        outer: for (let x = 0; x < 5; x++) {
            stopped = x + 1;
            break outer;
        }
        let arr_ok = [1, 2] instanceof Array;
        [comma, sum, before, after, keys.join("+"), v0, stopped, arr_ok].join("|")
    "#,
    );
    assert_ne!(out, "1|0|false|true||false|99|false");
    assert_eq!(out, "3|30|true|false|a+c|true|1|true");
}

#[test]
fn test_blocker4_private_class_isolation_and_inheritance() {
    let out = eval_str(
        r##"
        class BoxA {
            #x = 10;
            #double() { return this.#x * 2; }
            read() { return this.#double(); }
        }
        class BoxB {
            #x = 77;
            read() { return this.#x; }
        }
        class SubA extends BoxA {
            #y = 5;
            constructor() {
                super();
                this.#y += 1;
            }
            total() { return this.read() + this.#y; }
        }
        let a = new BoxA();
        let b = new BoxB();
        let s = new SubA();
        let leaked = a["#x"] === undefined;
        let pub_keys = [];
        for (let k in a) { pub_keys.push(k); }
        [
            a.read(), b.read(), s.total(), leaked, pub_keys.length,
            s instanceof BoxA, s instanceof SubA
        ].join("|")
    "##,
    );
    let parts: Vec<&str> = out.split('|').collect();
    assert_ne!(parts.first(), parts.get(1));
    assert_eq!(out, "20|77|26|true|0|true|true");
}

#[test]
fn test_blocker5_wide_prop_sites_and_large_array() {
    let mut src = String::from("let o = {};\n");
    for i in 0..310 {
        src.push_str(&format!("o.k{i} = {i};\n"));
    }
    src.push_str("let sum = o.k0 + o.k255 + o.k256 + o.k309;\n");
    src.push_str("let big = [");
    for i in 0..76 {
        if i > 0 {
            src.push(',');
        }
        src.push_str(&i.to_string());
    }
    src.push_str("];\n[sum, big.length, big[75]].join('|')");
    let out = eval_str(&src);
    assert_ne!(out, "0|0|0");
    assert_eq!(out, "820|76|75");
}

#[test]
fn test_t1_t2_startup_heap_zero_and_web_apis() {
    let mut vm = RegVm::new(JsPolicy::default());
    assert_eq!(vm.heap_len(), 0);
    let out_w = vm
        .eval_ts(
            r#"
        document.cookie = "sid=abc123";
        localStorage.setItem("theme", "dark");
        let u = new URL("https://blindlabs.ai/developers/?v=2");
        let p = performance.now();
        let id = requestAnimationFrame(() => {});
        cancelAnimationFrame(id);
        [document.cookie, localStorage.getItem("theme"), u.hostname, p >= 0].join("|")
    "#,
        )
        .expect("web_apis");
    let out = vm.format_word(out_w);
    assert_ne!(out, "|||false");
    assert_eq!(out, "sid=abc123|dark|blindlabs.ai|true");
}

#[test]
fn test_w3_t2_k1_closure_security_o1_dom_regex_perf_counterfactual() {
    let mut vm = RegVm::new(JsPolicy {
        max_fuel: 5_000_000,
        max_heap_objects: 65_536,
        ..JsPolicy::default()
    });
    assert_eq!(vm.heap_len(), 0);
    let bag = vm
        .eval_ts(
            r#"function f(){return 1;} f.x=7; f.saveReferrer=()=>42;
        let ks=Object.keys(f).join(","), h0="x" in f; delete f.x;
        [f.saveReferrer(), ks, h0, "x" in f].join("|")"#,
        )
        .expect("callable bag");
    assert_ne!(vm.format_word(bag), "0||false|true");
    assert_eq!(vm.format_word(bag), "42|x,saveReferrer|true|false");
    let fn_proto_ok = vm
        .eval_ts(
            "function g1(){} const p1 = { tag: 11 }; g1.__proto__ = p1; \
             function g2(){} const p2 = { tag: 22 }; g2['__proto__'] = p2; \
             [g1.tag, g2.tag, ({}).tag === undefined].join('|')",
        )
        .expect("user fn __proto__ mutation allowed without primordial pollution");
    assert_eq!(vm.format_word(fn_proto_ok), "11|22|true");
    for bad in [
        "Object.__proto__={};",
        "Function.prototype.__proto__={};",
        "function g(){} g.__proto__=1;",
    ] {
        let r = vm.eval_ts(bad);
        assert_ne!(r, Ok(JsWord::UNDEFINED));
        assert!(matches!(r, Err(JsTrap::PrototypePollutionBlocked)));
    }
    assert!(vm.eval_ts("(1).x = 2;").is_ok());
    assert!(matches!(
        vm.eval_ts("'use strict'; (1).x = 2;"),
        Err(JsTrap::TypeError(_))
    ));
    assert!(matches!(
        vm.eval_ts("null.x = 2;"),
        Err(JsTrap::TypeError(_))
    ));
    let coll = vm
        .eval_ts(
            r#"let m=new Map([[1,"a"],[2,"b"],[3,"c"]]);
        m.set(-0.0,"z"); m.set(NaN,"n"); m.delete(2);
        let ks=[]; m.forEach((v,k)=>ks.push(k+"="+v));
        let s=new Set([-0.0,0,NaN,NaN,"x","y"]); s.delete("x");
        let u=new URLSearchParams(new Map([["q","a b"]])); u.set("p","2");
        let bm=new Map(), bs=new Set();
        for (let i=0; i<5000; i++) { bm.set("k"+i, i); bs.add(i); }
        [m.get(0), m.get(NaN), m.size, ks.join(","), s.size, Array.from(s).length, u.toString(),
         bm.get("k4999"), bm.size, bs.has(4999), bs.size].join("|")"#,
        )
        .expect("o1 map/set");
    assert_ne!(vm.format_word(coll), "");
    assert_eq!(
        vm.format_word(coll),
        "z|n|4|1=a,3=c,0=z,NaN=n|3|3|q=a+b&p=2|4999|5000|true|5000"
    );
    let mut doc = crate::html_dom::parse_html_sanitized(
        "<div id='r'><span class='a'>hi</span><video id='v'></video><b id='d'>x</b></div>",
    );
    let dom = vm.eval_ts_with_doc(r##"
        let r=document.getElementById("r"), sp=r.querySelector("span");
        sp.classList.add("b"); let tg=sp.classList.toggle("a"); r.querySelector("#d").remove();
        let v=document.getElementById("v"); v.load(); HTMLMediaElement.load(); v.onclick=()=>9;
        localStorage.setItem("k","1"); localStorage.removeItem("k");
        let it={ next(){ return {value:1,done:false}; } }, r1=it.return(99), r2=it.next();
        performance.mark("s"); performance.measure("m","s");
        let C={ __new__:(x)=>({v:x+1}) };
        [sp.classList.contains("b"), tg, document.getElementsByTagName("b").length,
         r.querySelectorAll("span").length,
         localStorage.getItem("k")===null, v.canPlayType("video/mp4"), r1.value, r1.done, r2.done,
         "a1b2".replace(/(\d)/g,"$1!"), "aba".replaceAll("a","Z"), "x1y2".match(/\d/g).join(","),
         "x1y2".matchAll(/(\d)/g).length, performance.getEntriesByName("m").length,
         (new C(41)).v].join("|")"##, Some(&mut doc)).expect("dom");
    assert_ne!(vm.format_word(dom), "");
    assert_eq!(
        vm.format_word(dom),
        "true|false|0|1|true|maybe|99|true|true|a1!b2!|ZbZ|1,2|2|1|42"
    );
    assert!(vm.listeners.iter().any(|l| l.event == "click"));
    assert!(matches!(
        vm.eval_ts("\"ab\".matchAll(/a/)"),
        Err(JsTrap::TypeError(_))
    ));
    assert!(matches!(
        vm.eval_ts("\"ab\".replaceAll(/a/, \"x\")"),
        Err(JsTrap::TypeError(_))
    ));
}

#[test]
fn test_w4_signal1_signal2_proto_airlock_and_top_level_this() {
    let mut vm = RegVm::new(JsPolicy::default());
    assert_eq!(vm.heap_len(), 0);
    // Signal-1: dead polyfill branch must NOT trap at compile time; top-level this === globalThis.
    let ok = vm
        .eval_ts(
            r#"
        let dead = false && (({}).__proto__ = 1);
        this.gbar_ = { v: 42 };
        function F() { this.a = 10; }
        F.prototype.m = function() { return this.a + 7; };
        let f = new F();
        function G() {}
        G.prototype = { k: 9 };
        let g = new G();
        let sliced = Array.prototype.slice.call([10, 20, 30], 1).join(",");
        let has_a = Object.prototype.hasOwnProperty.call({ a: 1 }, "a");
        let has_ts = Object.prototype.hasOwnProperty.call({ a: 1 }, "toString");
        [dead, gbar_.v, f.m(), f instanceof F, f.constructor === F,
         F.prototype.constructor === F, g.k, sliced, has_a, has_ts,
         "slice" in Array.prototype, "hasOwnProperty" in Object.prototype].join("|")
    "#,
        )
        .expect("signal1/2 positive");
    assert_ne!(vm.format_word(ok), "");
    assert_eq!(
        vm.format_word(ok),
        "false|42|17|true|true|true|9|20,30|true|false|true|true"
    );
    // Signal-2 traps: built-in prototype mutation/delete + `{}.constructor` + live `__proto__`.
    for bad in [
        "delete Array.prototype.entries;",
        "Object.prototype.x = 1;",
        "({}.constructor.prototype.pwn = 1);",
        "Object.freeze(Object.prototype); Object.prototype.x = 1;",
        "let o = {}; o.__proto__.pwn = 1;",
        "Object.prototype.__proto__ = {};",
        "Array.prototype = {};",
        "window.constructor = 1;",
    ] {
        let r = vm.eval_ts(bad);
        assert_ne!(r, Ok(JsWord::UNDEFINED), "must trap: {bad}");
        assert!(
            matches!(r, Err(JsTrap::PrototypePollutionBlocked)),
            "unexpected trap for {bad}: {r:?}"
        );
    }
    // DOM static descriptor table + elem_expandos (`scrollLeft` non-negative via .max(0.0)).
    let mut doc = crate::html_dom::parse_html_sanitized("<div id='box'></div>");
    let dom = vm
        .eval_ts_with_doc(
            r#"
        let b = document.getElementById("box");
        b.scrollLeft = -15;
        let s0 = b.scrollLeft;
        b.scrollLeft = 24;
        b.nonce = "n1";
        b._custom = 99;
        [s0, b.scrollLeft, b.getAttribute("nonce"), b._custom].join("|")
    "#,
            Some(&mut doc),
        )
        .expect("dom expandos");
    assert_eq!(vm.format_word(dom), "0|24|n1|99");
}

#[test]
fn test_w6_arr_len_expandos_symbol_and_closure_inherits() {
    let mut vm = RegVm::new(JsPolicy {
        max_fuel: 5_000_000,
        max_heap_objects: 65_536,
        ..JsPolicy::default()
    });
    let res = vm.eval_ts(r#"
        let a = [1, 2, 3];
        a.length = 1;
        let len1 = a.length;
        a.length = 4;
        let len2 = a.length;
        let hole = a[2];
        a.foo = "bar";
        a.length = 0;
        let s = new Set([1, 2]); s.tag = "s1"; s.size = 99;
        let m = new Map([["k", 7]]); m.tag = "m1"; m.size = 99;
        let u = new Uint8Array([9, 8]); u.tag = "u1"; u.length = 99;
        let del_ok = delete a.foo;
        let after_del = a.foo;
        [len1, len2, typeof hole, a.length, s.tag, s.size, m.tag, m.size,
         u.tag, u.length, del_ok, typeof after_del].join("|")
    "#).expect("arr len & container expandos");
    assert_eq!(
        vm.format_word(res),
        "1|4|undefined|0|s1|2|m1|1|u1|2|true|undefined"
    );

    for bad_len in [
        "let x=[]; x.length=-1;",
        "let x=[]; x.length=NaN;",
        "let x=[]; x.length=1.5;",
    ] {
        assert!(
            matches!(vm.eval_ts(bad_len), Err(JsTrap::TypeError(_))),
            "bad length must trap: {bad_len}"
        );
    }
    assert!(matches!(
        vm.eval_ts("let x=[]; x.length=2000000;"),
        Err(JsTrap::TypeError(_) | JsTrap::HeapLimitExceeded)
    ));

    let sym_res = vm
        .eval_ts(
            r#"
        let s1 = Symbol("b"), s2 = Symbol("b");
        let g1 = Symbol.for("k"), g2 = Symbol.for("k");
        let obj = {};
        obj[s1] = 11;
        obj[Symbol.iterator] = 22;
        obj[Symbol.dispose] = 33;
        [typeof Symbol, typeof s1, s1 === s2, g1 === g2, Symbol.keyFor(g1),
         typeof Symbol.keyFor(s1), s1.description, s1.toString(), String(s1),
         obj[s1], obj[Symbol.iterator], obj[Symbol.dispose],
         typeof Symbol.asyncIterator, typeof Symbol.toStringTag].join("|")
    "#,
        )
        .expect("symbol global");
    assert_eq!(
        vm.format_word(sym_res),
        "function|symbol|false|true|k|undefined|b|Symbol(b)|Symbol(b)|11|22|33|symbol|symbol"
    );
    let new_sym = vm.eval_ts("new Symbol('x');");
    assert!(
        matches!(new_sym, Err(JsTrap::TypeError(_))),
        "new Symbol returned: {new_sym:?}"
    );

    let inh = vm.eval_ts(r#"
        function CustomErr(msg) { this.message = msg; }
        function C() {}
        C.prototype = Error.prototype;
        CustomErr.prototype = new C();
        CustomErr.prototype.constructor = CustomErr;
        let e = new CustomErr("boom");
        [e instanceof Error, e instanceof CustomErr,
         e.constructor === CustomErr, e.message].join("|")
    "#).expect("goog.inherits Error");
    assert_eq!(vm.format_word(inh), "true|true|true|boom");

    for bad in [
        "function C(){} C.prototype = Error.prototype; C.prototype.pwn = 1;",
        "function C(){} C.prototype = Error.prototype; delete C.prototype.toString;",
        "Error.prototype.pwn = 1;",
        "function C(){} C.prototype = Error.prototype; (new C()).__proto__.pwn = 1;",
        "Array.prototype = {};",
        "({}.constructor.prototype.pwn = 1);",
    ] {
        assert!(
            matches!(vm.eval_ts(bad), Err(JsTrap::PrototypePollutionBlocked)),
            "signal2 must trap: {bad}"
        );
    }
}

#[test]
fn test_w6_class_method_tearoff_and_prom_expando() {
    let mut vm = RegVm::new(JsPolicy {
        max_fuel: 5_000_000,
        max_heap_objects: 65_536,
        ..JsPolicy::default()
    });
    let res = vm.eval_ts(r#"
        class Foo {
            constructor(v) { this.v = v; this.b = this.m.bind(this); }
            m() { return this.v; }
        }
        class Sub extends Foo {
            constructor(v) { super(v); }
            s() { let f = this.m; return f.call(this) + 10; }
        }
        let f = new Foo(7);
        let sub = new Sub(5);
        let subBind = sub.m.bind(sub);
        let objProtoSub = Object.create(sub);
        let prom = new Promise(function() {});
        prom.expando = 99;
        let hadBefore = "expando" in prom;
        let valBefore = prom.expando;
        let delOk = delete prom.expando;
        let hadAfter = "expando" in prom;
        [f.b(), sub.b(), sub.s(), subBind(), objProtoSub.m.call(sub),
         hadBefore, valBefore, delOk, hadAfter, typeof prom.expando].join("|")
    "#).expect("class method tearoff and prom expando");
    assert_eq!(
        vm.format_word(res),
        "7|5|15|5|5|true|99|true|false|undefined"
    );

    let proto_ok = vm
        .eval_ts("class Foo { m() { return 1; } } (new Foo()).__proto__ === Foo.prototype;")
        .expect("user class instance __proto__ read must succeed");
    assert_eq!(proto_ok, JsWord::TRUE);

    for bad in [
        "class Foo { m() { return 1; } } (new Foo()).__proto__.__proto__.pwn = 1;",
        "({}.constructor.prototype.pwn = 1);",
    ] {
        assert!(
            matches!(vm.eval_ts(bad), Err(JsTrap::PrototypePollutionBlocked)),
            "signal2 must trap: {bad}"
        );
    }
}

#[test]
fn test_w6b_class_upval_capture_and_safe_int() {
    let mut vm = RegVm::new(JsPolicy {
        max_fuel: 5_000_000,
        max_heap_objects: 65_536,
        ..JsPolicy::default()
    });
    let res = vm
        .eval_ts(
            r#"
        (function() {
            var sentinel = ["Google Sans", [400, 500]];
            return function() { return sentinel[0]; };
        })();
        var out = (function() {
            var secret = 41;
            var pa = class {
                constructor(a) { this.x = a + secret; }
                read() { return this.x + secret; }
            };
            var wa = class {
                constructor(a) {
                    this.a = new pa(a);
                    this.f = this.m.bind(this);
                }
                m() { return this.a.read() + secret; }
            };
            var w = new wa(1);
            var torn = w.m;
            return [
                typeof pa,
                w.a.x,
                w.a.read(),
                w.m(),
                w.f(),
                torn.call(w),
                Number.isSafeInteger(9007199254740991),
                Number.isSafeInteger(-9007199254740991),
                Number.isSafeInteger(9007199254740992),
                Number.isSafeInteger(1.5),
                Number.isSafeInteger("5")
            ].join("|");
        })();
        out
    "#,
        )
        .expect("class upval capture and isSafeInteger");
    assert_eq!(
        vm.format_word(res),
        "function|42|83|124|124|124|true|true|false|false|false"
    );
}

#[test]
fn test_w6b_class_upval_mutation_and_safe_int_tearoff_parity() {
    let mut vm = RegVm::new(JsPolicy {
        max_fuel: 5_000_000,
        max_heap_objects: 65_536,
        ..JsPolicy::default()
    });
    let res = vm
        .eval_ts(
            r#"
        (function() {
            var outer = 10;
            var readOuter = function() { return outer; };
            class Counter {
                constructor(delta) { outer += delta; }
                bump(d) { outer += d; return outer; }
            }
            var c = new Counter(5);
            var afterCtor = outer;
            var mRet = c.bump(7);
            var afterMethod = outer;
            var boundBump = c.bump.bind(c);
            var bRet = boundBump(3);
            var tornBump = c.bump;
            var tRet = tornBump.call(c, 4);
            var siblingBefore = readOuter();
            outer = 100;
            var afterOuterWrite = c.bump(1);
            var tear = Number.isSafeInteger;
            var inputs = [
                9007199254740991, -9007199254740991,
                9007199254740992, -9007199254740992,
                0, -0, 1.5, "5", NaN, Infinity, null, undefined
            ];
            var parity = true;
            for (var i = 0; i < inputs.length; i++) {
                if (Number.isSafeInteger(inputs[i]) !== tear(inputs[i])) {
                    parity = false;
                }
            }
            return [
                afterCtor, mRet, afterMethod, bRet, tRet,
                siblingBefore, afterOuterWrite, readOuter(), outer,
                parity, tear(9007199254740991), tear(9007199254740992)
            ].join("|");
        })()
    "#,
        )
        .expect("class upval mutation and tearoff parity");
    assert_eq!(
        vm.format_word(res),
        "15|22|22|25|29|29|101|101|101|true|true|false"
    );
}

#[test]
fn counterfactual_top100_vm_pareto_and_signal2_locks() {
    let mut vm = RegVm::new(JsPolicy::default());
    assert_eq!(vm.heap_len(), 0);

    let uuid_w = vm
        .eval_ts(
            r#"
        ([1e7] + -1e3 + -4e3 + -8e3 + -1e11).replace(/[018]/g, c =>
            (c ^ 4 & 15 >> c / 4).toString(16)
        )
    "#,
        )
        .expect("ToPrimitive array + concat");
    let uuid_s = vm.format_word(uuid_w);
    assert_eq!(uuid_s.len(), 36);
    assert_ne!(uuid_s, "NaN");

    let prim_w = vm.eval_ts(r#"
        const o1 = { valueOf() { return 10; } };
        const o2 = { toString() { return "hi"; } };
        (o1 + 5) + "|" + (o2 + 1) + "|" + Object({ a: 7 }).a
            + "|" + Array(3).length + "|" + Array(4, 5).join(",")
    "#).expect("ToPrimitive custom valueOf/toString and callable Object/Array");
    assert_eq!(vm.format_word(prim_w), "15|hi1|7|3|4,5");

    let fn_w = vm
        .eval_ts(
            r#"
        function add(x, y) { return this.b + x + y; }
        const ctx = { b: 100 };
        const bound = add.bind(ctx, 2);
        const logFn = console.log.bind(console);
        logFn("console_bind_ok");
        const st = setTimeout.bind(window);
        let fired = 0;
        const badId = st(() => { fired = -999; }, 0);
        clearTimeout(badId);
        st((a, b) => { fired = a + b; }, 0, 19, 23);
        st(() => { throw new TypeError("isolated_timer"); }, 0);
        const tags = [
            Object.prototype.toString.call(new Date(0)),
            Object.prototype.toString.call(new TypeError("x")),
            Object.prototype.toString.call(Reflect),
        ].join(",");
        bound(3) + "|" + fired + "|" + tags
    "#,
        )
        .expect("bind/console/timer isolation/toString tags");
    assert_eq!(
        vm.format_word(fn_w),
        "105|0|[object Date],[object Error],[object Reflect]"
    );
    assert_eq!(vm.eval_ts("fired").unwrap(), JsWord::from_int(42));
    assert!(matches!(
        vm.eval_ts("Function('return 1')"),
        Err(JsTrap::DynamicCodeForbidden)
    ));
    assert!(matches!(
        vm.eval_ts("new Function('x', 'return x')"),
        Err(JsTrap::DynamicCodeForbidden)
    ));
    assert!(matches!(
        vm.eval_ts("(() => {}).constructor('return 1')"),
        Err(JsTrap::DynamicCodeForbidden)
    ));
    assert!(matches!(
        vm.eval_ts("Function.prototype.pwn = 1;"),
        Err(JsTrap::PrototypePollutionBlocked)
    ));
    assert_eq!(
        vm.eval_ts("typeof Function === 'function' && ((() => {}) instanceof Function)")
            .unwrap(),
        JsWord::TRUE
    );
    assert_eq!(vm.eval_ts("1 + 1").unwrap(), JsWord::from_int(2));
    assert!(vm
        .console_logs()
        .iter()
        .any(|l| l.contains("console_bind_ok")));
    assert!(matches!(
        vm.eval_ts("setTimeout('1+1', 0)"),
        Err(JsTrap::DynamicCodeForbidden)
    ));

    assert!(matches!(
        vm.eval_ts("setTimeout(undefined, 0); Object.prototype.pwn = 1;"),
        Err(JsTrap::PrototypePollutionBlocked)
    ));
    assert_eq!(vm.eval_ts("40 + 2").unwrap(), JsWord::from_int(42));

    let const_w = vm
        .eval_ts(
            r#"
        const PAGE_DATA = { v: 7 };
        window.PAGE_DATA = PAGE_DATA;
        window.PAGE_DATA.v
    "#,
        )
        .expect("window explicit property write over top-level const");
    assert_eq!(vm.format_word(const_w), "7");
    assert!(matches!(
        vm.eval_ts("PAGE_DATA = 9;"),
        Err(JsTrap::TypeError(_))
    ));
    assert!(matches!(
        vm.eval_ts("window.eval = 1;"),
        Err(JsTrap::DynamicCodeForbidden)
    ));
    assert!(matches!(
        vm.eval_ts("window.__proto__ = {};"),
        Err(JsTrap::PrototypePollutionBlocked)
    ));

    let date_re_w = vm
        .eval_ts(
            r#"
        const d = new Date("2025-01-15T12:30:00Z");
        const utc = Date.UTC(2025, 0, 15, 12, 30, 0);
        const re = /(?<yr>\d{4})-(?<mo>\d{2})/y;
        const m = re.exec("2026-11");
        const uri = "https://a.com/q?x=1 2#h";
        const enc = encodeURI(uri);
        class CustomErr extends Error {}
        const ce = new CustomErr("boom");
        [
            d.getTime() === utc,
            d.getTimezoneOffset(),
            d.getUTCFullYear(),
            d.getUTCMonth(),
            d.getUTCDate(),
            re.sticky,
            re instanceof RegExp,
            m.groups.yr,
            m.groups.mo,
            m.index,
            re.lastIndex,
            decodeURI(enc) === uri && enc.includes("https://"),
            ce instanceof Error && ce instanceof CustomErr,
            ce.toString(),
            (204 >> -6),
            ((-1) >>> 0),
            (2147483648 | 0)
        ].join("|")
    "#,
        )
        .expect("Date/RegExp/URI/Error/ToInt32");
    assert_eq!(
        vm.format_word(date_re_w),
        "true|0|2025|0|15|true|true|2026|11|0|7|true|true|Error: boom|0|4294967295|-2147483648"
    );
    let thrown = vm.eval_ts("throw new TypeError('bad_input');").unwrap_err();
    assert_eq!(
        format!("{thrown:?}"),
        "RuntimeError(\"TypeError: bad_input\")"
    );

    let proxy_w = vm
        .eval_ts(
            r#"
        const log = [];
        const target = { a: 1, b: 2 };
        const p = new Proxy(target, {
            get(t, k, r) { log.push("get:" + k); return Reflect.get(t, k, r); },
            set(t, k, v, r) { log.push("set:" + k); return Reflect.set(t, k, v, r); },
            has(t, k) { return k === "secret" || Reflect.has(t, k); },
            deleteProperty(t, k) { return Reflect.deleteProperty(t, k); }
        });
        p.c = 3;
        const hasSec = ("secret" in p) && ("a" in p);
        delete p.b;
        const fnP = new Proxy(function(x) { return x + 1; }, {
            apply(t, th, a) { return Reflect.apply(t, th, a) * 2; }
        });
        class Box { constructor(v) { this.v = v; } }
        const boxP = Reflect.construct(Box, [21]);
        const rev = Proxy.revocable({ k: 9 }, {});
        const beforeRev = rev.proxy.k;
        rev.revoke();
        let revThrew = false;
        try { rev.proxy.k; } catch (e) { revThrew = true; }
        [
            typeof Reflect,
            p.a,
            p.c,
            p.b === undefined,
            hasSec,
            fnP(5),
            boxP.v,
            beforeRev,
            revThrew,
            log.join(",")
        ].join("|")
    "#,
        )
        .expect("Proxy and Reflect traps");
    assert_eq!(
        vm.format_word(proxy_w),
        "object|1|3|true|true|12|21|9|true|set:c,get:a,get:c,get:b"
    );
    assert!(matches!(
        vm.eval_ts("const xp = new Proxy({}, {}); xp.__proto__ = {};"),
        Err(JsTrap::PrototypePollutionBlocked)
    ));
    assert!(matches!(
        vm.eval_ts("Reflect.set(Object.prototype, 'pwn', 1);"),
        Err(JsTrap::PrototypePollutionBlocked)
    ));
    assert!(matches!(
        vm.eval_ts("Reflect.setPrototypeOf(Object.prototype, {});"),
        Err(JsTrap::PrototypePollutionBlocked)
    ));
}

#[test]
fn cold_fuel_exhaust_trace_nonempty_vs_finite_loop() {
    let mut inf_vm = RegVm::new(JsPolicy {
        max_fuel: 200_000,
        max_heap_objects: 65_536,
        ..JsPolicy::default()
    });
    assert_eq!(inf_vm.heap_len(), 0);
    let inf_res = inf_vm.eval_ts("while (true) {}");
    assert_eq!(inf_res, Err(JsTrap::FuelExhausted));
    assert_eq!(inf_vm.fuel_used(), 200_000);
    let trace = inf_vm
        .fuel_trace()
        .expect("cold FuelExhaustTrace must be populated");
    assert_ne!(trace.loop_summary, "");
    assert_ne!(trace.hot_op_tag, 0);

    let mut ok_vm = RegVm::new(JsPolicy {
        max_fuel: 200_000,
        max_heap_objects: 65_536,
        ..JsPolicy::default()
    });
    let ok_res = ok_vm.eval_ts("let acc = 0; for (let i = 0; i < 1000; i++) { acc += i; } acc;");
    assert_ne!(ok_res.is_ok(), inf_res.is_ok());
    assert_eq!(ok_res.unwrap().as_int(), Some(499_500));
    assert!(ok_vm.fuel_trace().is_none());
    assert!(ok_vm.fuel_used() < 200_000);
}

#[test]
fn per_script_fuel_isolation_and_fn_expando_memoization() {
    let mut vm = RegVm::new(JsPolicy {
        max_fuel: 200_000,
        max_heap_objects: 65_536,
        ..JsPolicy::default()
    });
    let s1 = vm.eval_ts("while (true) {}");
    assert_eq!(s1, Err(JsTrap::FuelExhausted));
    assert_eq!(vm.fuel_used(), 200_000);
    assert!(vm.fuel_trace().is_some());

    let s2 = vm.eval_ts(r#"
        function decode(k, tag) {
            if (decode.cache === undefined) { decode.cache = {}; }
            const key = k + ":" + tag;
            if (!decode.cache[key]) {
                let s = [];
                for (let i = 0; i < 16; i++) { s.push((i + k) % 26); }
                decode.cache[key] = String.fromCharCode(65 + s[0]) + tag;
            }
            return decode.cache[key];
        }
        const arr = [1, 2, 3, 4];
        let rot = 0;
        while (arr[0] !== 3 && rot < 8) { arr.push(arr.shift()); rot++; }
        decode(2, "ok") + "|" + rot + "|" + Object.keys(decode.cache).length
            + "|" + decode(2, "ok");
    "#);
    assert_ne!(s2, Err(JsTrap::FuelExhausted));
    assert_eq!(vm.format_word(s2.unwrap()), "Cok|2|1|Cok");
    assert!(vm.fuel_trace().is_none());
    assert!(vm.fuel_used() > 200_000);

    let mut zero_vm = RegVm::new(JsPolicy {
        max_fuel: 0,
        ..JsPolicy::default()
    });
    assert_eq!(zero_vm.eval_ts("1 + 1"), Err(JsTrap::FuelExhausted));
}

#[test]
fn comment_and_text_data_node_value_ic_coherence_with_react_expando() {
    let mut vm = RegVm::new(JsPolicy {
        max_fuel: 200_000,
        max_heap_objects: 65_536,
        ..JsPolicy::default()
    });
    let mut doc =
        crate::html5_tree::parse_html5("<div id=\"root\"><!--empty--><span>hi</span></div>");
    let before = vm
        .eval_ts_with_doc(
            r#"
        const root = document.getElementById("root");
        const c = root.firstChild;
        const t = root.lastChild.firstChild;
        const prevC = c.data;
        const prevT = t.data;
        c._react = 1;
        c.data = "$";
        const afterDollar = c.data + "|" + c.nodeValue + "|" + c.textContent + "|" + c._react;
        c.nodeValue = "!";
        const afterBang = c.data + "|" + c.nodeValue + "|" + c.textContent + "|" + c._react;
        t.data = "bye";
        t.nodeValue = "ok";
        const afterText = t.data + "|" + t.nodeValue + "|" + t.textContent;
        [prevC, prevT, afterDollar, afterBang, afterText].join("::");
    "#,
            Some(&mut doc),
        )
        .expect("comment and text coherence");
    let out = vm.format_word(before);
    let parts: Vec<&str> = out.split("::").collect();
    assert_eq!(parts.len(), 5);
    assert_ne!(parts[0], "$");
    assert_eq!(parts[2], "$|$|$|1");
    assert_ne!(parts[3], parts[2]);
    assert_eq!(parts[3], "!|!|!|1");
    assert_ne!(parts[1], "ok");
    assert_eq!(parts[4], "ok|ok|ok");
}

#[test]
fn accessor_seam_get_set_method_reflect_and_shadowing() {
    let mut vm = RegVm::new(JsPolicy {
        max_fuel: 200_000,
        max_heap_objects: 65_536,
        ..JsPolicy::default()
    });
    let base_w = vm.eval_ts("const base = { _x: 10 }; base;").expect("base");
    let base_oid = base_w.as_obj_id().expect("base oid");
    let get_fn = vm
        .eval_ts("(function() { return this._x * 2; })")
        .expect("get fn");
    let set_fn = vm
        .eval_ts("(function(v) { this._x = v + 1; })")
        .expect("set fn");
    let sym_x = vm.syms.intern("x");
    vm.set_accessor(base_oid, sym_x, get_fn, set_fn);
    let m_get = vm
        .eval_ts("(function() { return () => this._x + 5; })")
        .expect("m get");
    let sym_m = vm.syms.intern("m");
    vm.set_accessor(base_oid, sym_m, m_get, JsWord::UNDEFINED);

    let before = vm.eval_ts("base.x").expect("getter");
    assert_eq!(before.as_int(), Some(20));
    let res = vm.eval_ts(r#"
        base.x = 7;
        const afterSet = base["x"];
        const viaMethod = base.m();
        const viaReflectGet = Reflect.get(base, "x");
        Reflect.set(base, "x", 3);
        const afterReflect = base.x;
        const child = Object.create(base);
        child._x = 100;
        const protoAcc = child.x;
        delete base.x;
        [afterSet, viaMethod, viaReflectGet, afterReflect,
         protoAcc, base.x === undefined].join("|");
    "#).expect("accessor ops");
    let out = vm.format_word(res);
    assert_ne!(out, "20|13|20|20|20|false");
    assert_eq!(out, "16|13|16|8|200|true");
}

#[test]
fn extends_ctor_hoisted_class_and_arrow_lexical_this_knockouts() {
    let mut vm = RegVm::new(JsPolicy {
        max_fuel: 200_000,
        ..JsPolicy::default()
    });
    assert_eq!(vm.heap_len(), 0);

    let ok = vm
        .eval_ts(
            r#"
        function Base(a, b) { this.sum = a + b; }
        Base.prototype.mul = function(k) { return this.sum * k; };
        const Bound = Base.bind(null, 10);
        class SubBound extends Bound { extra() { return this.sum + 1; } }
        const sb = new SubBound(5);

        class SubErr extends TypeError { tag() { return "E:" + this.message; } }
        const se = new SubErr("boom");

        class SubRe extends RegExp { has(s) { return this.test(s); } }
        const sr = new SubRe("ab+", "i");

        class SubUrl extends URL { path() { return this.pathname; } }
        const su = new SubUrl("https://example.com/ok");

        class SubNum extends Number { doubled() { return this.valueOf() * 2; } }
        const sn = new SubNum(21);

        let g;
        const hoistedRes = (function() {
            g = () => B;
            class B { v() { return 7; } }
            class S extends (g()) {}
            return new S().v();
        })();

        const a = new (class {
            constructor() {
                this.x = 0;
                this.fn = () => { this.x = 1; };
                this.deep = () => () => { this.x = 42; };
                this.reg = function() { return this; };
                this.arr = () => this;
            }
        })();
        const f = a.fn;
        f();
        const afterF = a.x;
        const df = a.deep();
        df();
        const afterDeep = a.x;
        const rf = a.reg;
        const af = a.arr;
        const regMatch = (rf() === a);
        const arrMatch = (af() === a);

        [
            sb.mul(2), sb.extra(), se.tag(), sr.has("xABBB"),
            su.path(), sn.doubled(), hoistedRes, afterF, afterDeep,
            regMatch, arrMatch
        ].join("|");
    "#,
        )
        .expect("extends and arrow lexical this");
    let out = vm.format_word(ok);
    assert_ne!(out, "0|0|E:|false||0|0|0|0|true|false");
    assert_eq!(out, "30|16|E:boom|true|/ok|42|7|1|42|false|true");

    for bad_src in [
        "class Bad extends ({}) {} new Bad();",
        "class Bad2 extends 123 {} new Bad2();",
        "class Bad3 extends Math {} new Bad3();",
    ] {
        let mut bad_vm = RegVm::new(JsPolicy {
            max_fuel: 200_000,
            ..JsPolicy::default()
        });
        assert_eq!(
            bad_vm.eval_ts(bad_src),
            Err(JsTrap::TypeError("parent is not a constructor".to_string())),
            "must trap on {bad_src}"
        );
    }

    let mut inf_vm = RegVm::new(JsPolicy {
        max_fuel: 200_000,
        ..JsPolicy::default()
    });
    assert_eq!(
        inf_vm.eval_ts("while (true) {}"),
        Err(JsTrap::FuelExhausted)
    );
    assert_eq!(inf_vm.fuel_used(), 200_000);
}
