use blindbrowser::reg_vm::RegVm;
use blindbrowser::zero_js_ast::{JsPolicy, JsTrap};

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn eval_str(js: &str) -> String {
    let mut vm = RegVm::new(JsPolicy::default());
    let w = vm.eval_ts(js).expect("js eval");
    vm.format_word(w)
}

#[test]
fn h14_function_has_instance_descriptor_and_call() {
    let out = eval_str(
        r#"
        const hi = Function.prototype[Symbol.hasInstance];
        const shi = Symbol[Symbol.hasInstance];
        const desc = Object.getOwnPropertyDescriptor(Function.prototype, Symbol.hasInstance);
        class Box {}
        const b = new Box();
        [
            typeof hi,
            typeof shi,
            Symbol.hasInstance in Function.prototype,
            !!desc,
            desc.writable,
            desc.enumerable,
            desc.configurable,
            hi.call(Array, []),
            hi.call(Array, {}),
            hi.call(Box, b),
            hi.call(Box, {}),
            hi.call(Object, 42),
            shi.call(Array, []),
            shi.call(Array, {}),
        ].join("|")
        "#,
    );
    assert_eq!(
        out,
        "function|function|true|true|false|false|false|true|false|true|false|false|true|false"
    );
    let mut seed = 0x14A0_0001u64;
    for _ in 0..8 {
        let tag = (splitmix64(&mut seed) % 10_000) + 1;
        let out_p = eval_str(&format!(
            "function C{tag}(){{}} const a = new C{tag}(); const b = {{}}; \
             [Function.prototype[Symbol.hasInstance].call(C{tag}, a), \
              Function.prototype[Symbol.hasInstance].call(C{tag}, b)].join('|')"
        ));
        assert_eq!(out_p, "true|false");
    }
}

#[test]
fn h14_regexp_symbol_match_all_and_non_global_error() {
    let out = eval_str(
        r#"
        const has = Symbol.matchAll in RegExp.prototype;
        const fnType = typeof RegExp.prototype[Symbol.matchAll];
        const it = /(\d+)/g[Symbol.matchAll]("a12b345c6");
        const first = it.next();
        const rest = Array.from(it, m => m[1]);
        let caughtNonGlobal = false;
        try {
            /a/[Symbol.matchAll]("abc");
        } catch (e) {
            caughtNonGlobal = e instanceof TypeError;
        }
        const custom = { [Symbol.matchAll](s) { return "C:" + s; } };
        [has, fnType, first.done, first.value[1], rest.join(","), caughtNonGlobal, "xy".matchAll(custom)].join("|")
        "#,
    );
    assert_eq!(out, "true|function|false|12|345,6|true|C:xy");
}

#[test]
fn h14_regexp_ctor_symbol_match_identity_and_flags() {
    let out = eval_str(
        r#"
        const m = /a/g;
        const b = /a/g;
        b[Symbol.match] = false;
        const sameM = RegExp(m) === m;
        const diffB = RegExp(b) !== b;
        const newFromM = new RegExp(m) !== m;
        const reFlags = String(RegExp(/a/g, "i"));
        const custom = { [Symbol.match]: true, source: "xyz", flags: "im", constructor: RegExp };
        const sameCustom = RegExp(custom) === custom;
        const customFlags = String(RegExp(custom, "g"));
        function Sub() {}
        const c = /z/;
        c.constructor = Sub;
        const diffCtor = RegExp(c) !== c;
        [sameM, diffB, newFromM, reFlags, sameCustom, customFlags, diffCtor].join("|")
        "#,
    );
    assert_eq!(out, "true|true|true|/a/i|true|/xyz/g|true");
}

#[test]
fn h14_regexp_test_delegates_to_exec() {
    let out = eval_str(
        r#"
        let seen = "";
        let calls = 0;
        const o = {
            exec(s) {
                calls += 1;
                seen = s;
                return s === "hit" ? [s] : null;
            }
        };
        const r1 = RegExp.prototype.test.call(o, "hit");
        const r2 = RegExp.prototype.test.call(o, "miss");
        let threwBadExec = false;
        try {
            RegExp.prototype.test.call({ exec() { return 123; } }, "abc");
        } catch (e) {
            threwBadExec = e instanceof TypeError;
        }
        let threwNonObj = false;
        try {
            RegExp.prototype.test.call(7, "abc");
        } catch (e) {
            threwNonObj = e instanceof TypeError;
        }
        [r1, r2, calls, seen, threwBadExec, threwNonObj, /foo/.test("xfooy"), /foo/.test("bar")].join("|")
        "#,
    );
    assert_eq!(out, "true|false|2|miss|true|true|true|false");
}

#[test]
fn h14_string_includes_starts_ends_is_regexp_guard() {
    let out = eval_str(
        r#"
        function throwsTE(fn) {
            try { fn(); return false; } catch (e) { return e instanceof TypeError; }
        }
        const tInc = throwsTE(() => "/./".includes(/./));
        const tSta = throwsTE(() => "/./".startsWith(/./));
        const tEnd = throwsTE(() => "/./".endsWith(/./));
        const tSym = throwsTE(() => "abc".includes({ [Symbol.match]: true }));
        const r = /./;
        r[Symbol.match] = false;
        const okInc = "/./".includes(r);
        const okSta = "/./abc".startsWith(r);
        const okEnd = "abc/./".endsWith(r);
        const okIdx = "/./".indexOf(/./);
        [tInc, tSta, tEnd, tSym, okInc, okSta, okEnd, okIdx].join("|")
        "#,
    );
    assert_eq!(out, "true|true|true|true|true|true|true|-1");
}

#[test]
fn h14_string_trim_exact_ecma_whitespace() {
    let out = eval_str(
        r#"
        const esWs = "\u0009\u000B\u000C\u0020\u00A0\uFEFF\u000A\u000D\u2028\u2029\u1680\u2000\u200A\u202F\u205F\u3000";
        const trimmed = (esWs + "ok" + esWs).trim();
        const nel = "\u0085x\u0085";
        const zwsp = "\u200Bx\u200B";
        const mvs = "\u180Ex\u180E";
        const tStart = " \u0085x ".trimStart();
        const tEnd = " x\u200B ".trimEnd();
        [
            trimmed,
            nel.trim().length,
            nel.trim() === nel,
            zwsp.trim().length,
            zwsp.trim() === zwsp,
            mvs.trim().length,
            mvs.trim() === mvs,
            tStart.length,
            tEnd.length,
        ].join("|")
        "#,
    );
    assert_eq!(out, "ok|3|true|3|true|3|true|3|3");
}

#[test]
fn h14_annex_b_define_lookup_accessor_and_policy_a() {
    let out = eval_str(
        r#"
        const o = { _v: 10 };
        const getter = function() { return this._v * 2; };
        const setter = function(x) { this._v = x + 1; };
        o.__defineGetter__("val", getter);
        o.__defineSetter__("val", setter);
        const before = o.val;
        o.val = 20;
        const after = o.val;
        const child = Object.create(o);
        const lg = child.__lookupGetter__("val") === getter;
        const ls = child.__lookupSetter__("val") === setter;
        let badRecv = false;
        try { Object.prototype.__defineGetter__.call(null, "a", getter); } catch (e) { badRecv = e instanceof TypeError; }
        let badUndef = false;
        try { Object.prototype.__lookupGetter__.call(undefined, "a"); } catch (e) { badUndef = e instanceof TypeError; }
        let badFn = false;
        try { o.__defineGetter__("b", 42); } catch (e) { badFn = e instanceof TypeError; }
        [before, after, lg, ls, badRecv, badUndef, badFn].join("|")
        "#,
    );
    assert_eq!(out, "20|42|true|true|true|true|true");

    for bad in [
        "Object.prototype.__defineGetter__('pwn', () => 1);",
        "Object.prototype.__defineSetter__('pwn', () => {});",
        "Object.prototype.__defineGetter__.call(Array.prototype, 'pwn', () => 1);",
        "Object.prototype.__defineGetter__.call(Function.prototype, 'pwn', () => 1);",
    ] {
        let mut vm = RegVm::new(JsPolicy::default());
        let res = vm.eval_ts(bad);
        assert!(
            matches!(res, Err(JsTrap::PrototypePollutionBlocked)),
            "expected PrototypePollutionBlocked for {bad}, got {res:?}"
        );
    }
}
